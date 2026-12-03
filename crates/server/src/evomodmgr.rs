//! AC EVO mod manager (#109, phase 3): install, turn on and off, and remove mods.
//!
//! EVO reads packed car mods (`.kspkg`) from `Saved Games/ACE/mods` and external
//! liveries from `Saved Games/ACE/ExternalLiveries`. Those two folders are the
//! only places in the game's tree this writes to, and there only files it put
//! there itself. Everything else it finds is listed as added by hand and left
//! alone. Tracks are never installed (they need `content.kspkg` edited).
//!
//! laptrace's own side is `evo-mods/` beside the database, one folder per mod:
//! `meta.json` (names, sizes, sha256) and, while the mod is off, `files/`.
//! Removed mods go to `evo-mods-removed/<unix ms>-<id>` and can be put back.
//!
//! The store and the game are on different disks, so a move is: copy beside the
//! destination, sync, check the sha256, rename, then delete the source. Nothing
//! is deleted before every file of the mod has been copied, and nothing in the
//! game's folder is ever overwritten. A crash in between leaves state `moving`,
//! which turning the mod on or off again finishes.

use crate::evoguard;
use crate::evolaunch;
use crate::evomods::{self, Paths};
use crate::Shared;
use axum::body::{Body, HttpBody};
use axum::extract::{Query, State as AppState};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

const MODS: &str = "mods";
const LIVERIES: &str = "ExternalLiveries";
const TMP: &str = ".laptrace-tmp";
/// Upload, download and unpacked size limit.
const MAX_BYTES: u64 = 20 << 30;
const DAY_MS: u64 = 24 * 3600 * 1000;
/// Never copied out of a download.
const PROGRAMS: [&str; 12] = ["exe", "dll", "bat", "cmd", "com", "ps1", "vbs", "msi", "scr", "lnk", "reg", "sh"];

// ------------------------------------------------------------------ types

#[derive(Clone, Debug)]
pub struct Dirs {
    /// Saved Games/ACE.
    pub saved: PathBuf,
    /// The game's folder: only looked at.
    pub install: PathBuf,
    pub store: PathBuf,
    pub removed: PathBuf,
    pub uploads: PathBuf,
}

impl Dirs {
    /// `LAPTRACE_EVO_SAVED` (see `Paths::from_env`) points the game side somewhere
    /// else; the store follows the database.
    pub fn new(db: &Path, p: &Paths) -> Dirs {
        let data = db.parent().map(Path::to_path_buf).unwrap_or_default();
        Dirs {
            saved: p.saved.clone(),
            install: p.install.clone(),
            store: data.join("evo-mods"),
            removed: data.join("evo-mods-removed"),
            uploads: data.join("evo-mods-uploads"),
        }
    }
    fn live(&self, f: &File) -> PathBuf {
        self.saved.join(&f.root).join(&f.path)
    }
    fn kept(&self, id: &str, f: &File) -> PathBuf {
        self.store.join(id).join("files").join(&f.root).join(&f.path)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct File {
    /// `mods` or `ExternalLiveries`.
    pub root: String,
    /// Below the root, with `/`.
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

impl File {
    /// What the game sees: Wine paths do not tell upper from lower case.
    fn key(&self) -> String {
        format!("{}/{}", self.root, self.path).to_lowercase()
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Off,
    On,
    /// Cut short between the two; the store still has every file.
    Moving,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Meta {
    pub id: String,
    pub name: String,
    /// The URL or the file it came from.
    pub source: String,
    pub added_ms: u64,
    pub state: State,
    pub files: Vec<File>,
    /// Files in the download that were not installed (readme, pictures…).
    #[serde(default)]
    pub left_out: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Conflict {
    pub with: String,
    pub files: Vec<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct ModView {
    #[serde(flatten)]
    pub meta: Meta,
    pub bytes: u64,
    pub conflicts: Vec<Conflict>,
    pub problems: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ByHand {
    pub name: String,
    pub root: String,
    pub path: String,
    pub bytes: u64,
    /// Looks like a track (EvoForge and the like).
    pub track: bool,
    #[serde(skip)]
    keys: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Removed {
    pub key: String,
    pub name: String,
    pub at_ms: u64,
    pub bytes: u64,
}

#[derive(Serialize, Clone, Debug)]
pub struct View {
    pub mods_dir: String,
    pub liveries_dir: String,
    pub store_dir: String,
    pub removed_dir: String,
    /// Why nothing may be changed right now.
    pub blocked: Option<String>,
    pub busy: Option<String>,
    pub mods: Vec<ModView>,
    pub by_hand: Vec<ByHand>,
    pub removed: Vec<Removed>,
}

/// Err with the reason when EVO's folders must not be changed right now.
pub type Gate<'a> = &'a dyn Fn() -> Result<(), String>;

/// Only that EVO is closed and Steam is done with it. Unlike the save writers,
/// a build whose saves laptrace has not checked is no reason to refuse: a mod
/// that breaks on a new build must still be possible to turn off.
fn gate(install: &Path) -> Result<(), String> {
    let m = evoguard::manifest(install);
    if m.build.is_none() {
        return Err("Could not read EVO's build number from Steam, so laptrace leaves the mods alone.".into());
    }
    if evoguard::updating(&m) {
        return Err("Steam has an EVO update waiting or under way. Mods can be changed once it is done.".into());
    }
    if evolaunch::evo_running() {
        return Err("EVO is running. Close it to change mods.".into());
    }
    Ok(())
}

// ------------------------------------------------------------------ paths and files

/// A relative path that stays where it is put, on Linux and in Wine.
pub fn safe_rel(p: &str) -> bool {
    !p.is_empty()
        && p.len() < 400
        && p.split('/').all(|c| {
            !c.is_empty()
                && c != "."
                && c != ".."
                && !c.ends_with(['.', ' '])
                && !c.chars().any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
        })
}

fn ext(p: &str) -> String {
    Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Every file below `root` as a relative path. Anything but plain files and
/// folders (a symlink, say) is an error when `strict`, else left out.
fn tree(root: &Path, strict: bool) -> Result<Vec<(String, u64)>, String> {
    fn walk(dir: &Path, rel: &str, strict: bool, out: &mut Vec<(String, u64)>) -> Result<(), String> {
        let rd = match fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && rel.is_empty() => return Ok(()),
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        let mut es: Vec<_> = rd.flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let name = e.file_name().to_string_lossy().to_string();
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let md = fs::symlink_metadata(e.path()).map_err(|x| format!("{path}: {x}"))?;
            if md.is_dir() {
                walk(&e.path(), &path, strict, out)?;
            } else if !md.is_file() {
                if strict {
                    return Err(format!("{path} is a link or a special file; not installed."));
                }
            } else if strict && !safe_rel(&path) {
                return Err(format!("The download has a file name EVO cannot use: {path}"));
            } else {
                out.push((path, md.len()));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, "", strict, &mut out)?;
    Ok(out)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha_file(p: &Path) -> Result<String, String> {
    let mut f = fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let (mut h, mut buf) = (Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        match f.read(&mut buf).map_err(|e| format!("{}: {e}", p.display()))? {
            0 => return Ok(hex(&h.finalize())),
            n => h.update(&buf[..n]),
        }
    }
}

/// Copy to a new file beside `to`, synced and read back; returns (temp file, sha256, size).
fn copy_tmp(from: &Path, to: &Path) -> Result<(PathBuf, String, u64), String> {
    let err = |e: std::io::Error| format!("Could not copy {} to {}: {e}", from.display(), to.display());
    let dir = to.parent().ok_or("no folder")?;
    fs::create_dir_all(dir).map_err(err)?;
    let mut name = to.file_name().ok_or("no file name")?.to_os_string();
    name.push(TMP);
    let tmp = dir.join(name);
    let _ = fs::remove_file(&tmp);
    let run = || -> Result<(String, u64), String> {
        let mut r = fs::File::open(from).map_err(err)?;
        let mut w = fs::OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(err)?;
        let (mut h, mut buf, mut n) = (Sha256::new(), vec![0u8; 1 << 20], 0u64);
        loop {
            let k = r.read(&mut buf).map_err(err)?;
            if k == 0 {
                break;
            }
            h.update(&buf[..k]);
            w.write_all(&buf[..k]).map_err(err)?;
            n += k as u64;
        }
        w.sync_all().map_err(err)?;
        drop(w);
        let sha = hex(&h.finalize());
        if sha_file(&tmp)? != sha {
            return Err(format!("{} did not copy correctly.", from.display()));
        }
        Ok((sha, n))
    };
    match run() {
        Ok((sha, n)) => Ok((tmp, sha, n)),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Remove folders left empty, from `p`'s parent up to (not including) `top`.
fn prune(p: &Path, top: &Path) {
    let mut d = p.parent();
    while let Some(x) = d {
        if x == top || !x.starts_with(top) || fs::remove_dir(x).is_err() {
            return;
        }
        d = x.parent();
    }
}

/// A folder between the root and the file that is a symlink would lead elsewhere.
fn no_links(root: &Path, rel: &str) -> Result<(), String> {
    let mut p = root.to_path_buf();
    for c in rel.split('/') {
        p.push(c);
        if fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a link; laptrace leaves it alone.", p.display()));
        }
    }
    Ok(())
}

/// Wine would see only one of `Mods` and `mods`.
fn same_case(saved: &Path, rel: &str) -> Result<(), String> {
    let mut p = saved.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for c in &parts[..parts.len() - 1] {
        let other = fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).find(|n| n != c && n.to_lowercase() == c.to_lowercase());
        if let Some(o) = other {
            return Err(format!("EVO's folder has {o} where this mod needs {c}. Rename it first."));
        }
        p.push(c);
    }
    Ok(())
}

// ------------------------------------------------------------------ the store

fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() < 100 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn slug(name: &str) -> String {
    let s: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    let s: String = s.chars().take(40).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() { "mod".into() } else { s }
}

fn read_meta(dir: &Path) -> Option<Meta> {
    let m: Meta = serde_json::from_slice(&fs::read(dir.join("meta.json")).ok()?).ok()?;
    let files_ok = m.files.iter().all(|f| (f.root == MODS || f.root == LIVERIES) && safe_rel(&f.path));
    (files_ok && id_ok(&m.id)).then_some(m)
}

fn write_meta(dir: &Path, m: &Meta) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", dir.display());
    let tmp = dir.join("meta.json.tmp");
    let mut f = fs::File::create(&tmp).map_err(err)?;
    f.write_all(&serde_json::to_vec_pretty(m).unwrap()).map_err(err)?;
    f.sync_all().map_err(err)?;
    fs::rename(&tmp, dir.join("meta.json")).map_err(err)
}

/// Every installed mod, by name.
pub fn installed(d: &Dirs) -> Vec<Meta> {
    let mut v: Vec<Meta> = fs::read_dir(&d.store)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| read_meta(&e.path()).filter(|m| *m.id == *e.file_name().to_string_lossy()))
        .collect();
    v.sort_by_key(|m| (m.name.to_lowercase(), m.added_ms));
    v
}

fn find(d: &Dirs, id: &str) -> Result<Meta, String> {
    if !id_ok(id) {
        return Err("No such mod.".into());
    }
    read_meta(&d.store.join(id)).filter(|m| m.id == id).ok_or_else(|| "No such mod.".into())
}

// ------------------------------------------------------------------ what a download holds

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// (path in the download, root, path below the root)
    pub files: Vec<(String, &'static str, String)>,
    pub left_out: Vec<String>,
}

/// A livery is JSON naming the car and replacement textures (the exe's ExternalLiveryData).
fn is_livery_json(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.len() < 1 << 20)
        && fs::read(p).is_ok_and(|b| {
            let t = String::from_utf8_lossy(&b).to_lowercase();
            t.contains("replacement_texture_path") || t.contains("replacementtexturepath")
        })
}

/// Which files of an unpacked download go where. A car as distributed (one
/// `.kspkg`, at any depth, beside a readme or pictures, perhaps with a
/// `uiresources` folder) or liveries.
pub fn plan(root: &Path) -> Result<Plan, String> {
    let junk = |p: &str| p.split('/').any(|c| c == "__MACOSX" || c.starts_with("._") || c == ".DS_Store" || c.eq_ignore_ascii_case("thumbs.db"));
    let all: Vec<String> = tree(root, true)?.into_iter().map(|f| f.0).filter(|p| !junk(p)).collect();
    let dirs_of = |p: &str| p.split('/').rev().skip(1).map(str::to_lowercase).collect::<Vec<_>>();
    let leaf = |p: &str| p.rsplit('/').next().unwrap().to_string();

    if all.iter().any(|p| leaf(p).eq_ignore_ascii_case("content.kspkg")) {
        return Err("This holds a content.kspkg, the game's own package. laptrace never replaces it.".into());
    }
    if all.iter().any(|p| ext(p) == "scene" || dirs_of(p).iter().any(|d| d == "tracks")) {
        return Err("This is a track. EVO does not load tracks from its mods folder, and adding one means changing the game's own package, so laptrace does not install tracks. EvoForge does.".into());
    }
    if all.iter().any(|p| ext(p) == "kn5") {
        return Err("This is a mod for the first Assetto Corsa (.kn5 files). It does not work in EVO.".into());
    }
    let mut out = Plan::default();
    let mut used = BTreeSet::new();
    let livery_dirs: BTreeSet<String> = all
        .iter()
        .filter(|p| ext(p) == "json" && is_livery_json(&root.join(p)))
        .map(|p| p.rsplit_once('/').map_or(String::new(), |x| x.0.to_string()))
        .collect();
    for p in &all {
        if PROGRAMS.contains(&ext(p).as_str()) {
            out.left_out.push(p.clone());
            continue;
        }
        // After a folder of that name, whatever is above it in the archive.
        let after = |name: &str| {
            let parts: Vec<&str> = p.split('/').collect();
            parts[..parts.len() - 1].iter().position(|c| c.eq_ignore_ascii_case(name)).map(|i| parts[i + 1..].join("/"))
        };
        let in_livery = livery_dirs.iter().filter(|d| d.is_empty() || p.starts_with(&format!("{d}/"))).min_by_key(|d| d.len());
        if ext(p) == "kspkg" {
            out.files.push((p.clone(), MODS, leaf(p)));
        } else if let Some(rest) = after("uiresources") {
            out.files.push((p.clone(), MODS, format!("uiresources/{rest}")));
        } else if let Some(rest) = after(LIVERIES) {
            out.files.push((p.clone(), LIVERIES, rest));
        } else if let Some(dir) = in_livery.filter(|d| !d.is_empty() || all.iter().all(|f| ext(f) != "kspkg")) {
            // Keep the livery's own folder name; drop the ones above it.
            let top = dir.rsplit_once('/').map_or(0, |x| x.0.len() + 1);
            out.files.push((p.clone(), LIVERIES, p[top..].to_string()));
        } else {
            out.left_out.push(p.clone());
        }
    }
    let only_ui = out.files.iter().all(|f| f.1 == MODS && f.2.starts_with("uiresources/"));
    if out.files.is_empty() || only_ui {
        return Err(if all.iter().any(|p| ["zip", "7z", "rar"].contains(&ext(p).as_str())) {
            "The download holds another archive. Unpack it and install the one inside.".into()
        } else if all.iter().any(|p| dirs_of(p).iter().any(|d| d == "cars")) {
            "This is a loose car folder. EVO only loads packed cars (.kspkg).".into()
        } else {
            "No EVO mod found in this: no .kspkg package and no livery.".to_string()
        });
    }
    for (p, root, rel) in &out.files {
        if !used.insert(format!("{root}/{rel}").to_lowercase()) {
            return Err(format!("The download has two files called {} (it may offer variants). Unpack it and install one. Second: {p}", leaf(rel)));
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ looking

/// What is in the game's two folders that laptrace did not put there, plus
/// loose tracks beside the game.
pub fn by_hand(d: &Dirs, mods: &[Meta]) -> Vec<ByHand> {
    let ours: BTreeSet<String> = mods.iter().filter(|m| m.state != State::Off).flat_map(|m| m.files.iter().map(File::key)).collect();
    let mut out: BTreeMap<(String, String), ByHand> = BTreeMap::new();
    for root in [MODS, LIVERIES] {
        let dir = d.saved.join(root);
        for (rel, bytes) in tree(&dir, false).unwrap_or_default() {
            let key = format!("{root}/{rel}").to_lowercase();
            if ours.contains(&key) || rel.ends_with(TMP) {
                continue;
            }
            let top = rel.split('/').next().unwrap().to_string();
            let e = out.entry((root.into(), top.clone())).or_insert_with(|| ByHand {
                path: dir.join(&top).display().to_string(),
                name: top,
                root: root.into(),
                bytes: 0,
                track: false,
                keys: vec![],
            });
            e.bytes += bytes;
            e.track |= ext(&rel) == "scene" || rel.to_lowercase().split('/').rev().skip(1).any(|c| c == "tracks");
            e.keys.push(key);
        }
    }
    let mut v: Vec<ByHand> = out.into_values().collect();
    for dir in ["content/tracks", "mods"].map(|x| d.install.join(x)) {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let bytes = tree(&e.path(), false).unwrap_or_default().iter().map(|f| f.1).sum();
            let track = dir.ends_with("tracks") || !evomods::mod_contents(&e.path()).1.is_empty();
            v.push(ByHand { name: e.file_name().to_string_lossy().into(), root: "game".into(), path: e.path().display().to_string(), bytes, track, keys: vec![] });
        }
    }
    v
}

/// Same file, or one's file where the other has a folder.
fn clash(a: &str, b: &str) -> bool {
    a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('/')) || b.strip_prefix(a).is_some_and(|r| r.starts_with('/'))
}

fn overlap(m: &Meta, keys: &[String]) -> Vec<String> {
    m.files.iter().filter(|f| keys.iter().any(|k| clash(&f.key(), k))).map(|f| f.path.clone()).collect()
}

/// Files this mod shares with other mods (on or off) and with files added by hand.
pub fn conflicts(m: &Meta, mods: &[Meta], hand: &[ByHand]) -> Vec<Conflict> {
    let others = mods.iter().filter(|o| o.id != m.id).map(|o| (o.name.clone(), o.files.iter().map(File::key).collect::<Vec<_>>()));
    let hand = hand.iter().map(|h| (format!("{} (added by hand)", h.name), h.keys.clone()));
    others.chain(hand).map(|(with, keys)| Conflict { files: overlap(m, &keys), with }).filter(|c| !c.files.is_empty()).collect()
}

fn problems(d: &Dirs, m: &Meta) -> Vec<String> {
    if m.state == State::Moving {
        return vec!["The last change was cut short. Turn it on or off to finish.".into()];
    }
    let mut out = Vec::new();
    for f in &m.files {
        let (p, at) = match m.state {
            State::On => (d.live(f), "EVO's folder"),
            _ => (d.kept(&m.id, f), "laptrace's folder"),
        };
        match fs::symlink_metadata(&p) {
            Err(_) => out.push(format!("{} is missing from {at}", f.path)),
            Ok(md) if md.len() != f.bytes => out.push(format!("{} was changed outside laptrace", f.path)),
            _ => {}
        }
    }
    out
}

fn dir_bytes(p: &Path) -> u64 {
    tree(p, false).unwrap_or_default().iter().map(|f| f.1).sum()
}

pub fn removed(d: &Dirs) -> Vec<Removed> {
    let mut v: Vec<Removed> = fs::read_dir(&d.removed)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let key = e.file_name().to_string_lossy().to_string();
            let at_ms = key.split('-').next()?.parse().ok()?;
            Some(Removed { name: read_meta(&e.path())?.name, bytes: dir_bytes(&e.path().join("files")), key, at_ms })
        })
        .collect();
    v.sort_by_key(|r| std::cmp::Reverse(r.at_ms));
    v
}

pub fn view(d: &Dirs, blocked: Option<String>) -> View {
    let mods = installed(d);
    let hand = by_hand(d, &mods);
    View {
        mods_dir: d.saved.join(MODS).display().to_string(),
        liveries_dir: d.saved.join(LIVERIES).display().to_string(),
        store_dir: d.store.display().to_string(),
        removed_dir: d.removed.display().to_string(),
        blocked,
        busy: BUSY.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        mods: mods
            .iter()
            .map(|m| ModView {
                bytes: m.files.iter().map(|f| f.bytes).sum(),
                conflicts: conflicts(m, &mods, &hand),
                problems: problems(d, m),
                meta: m.clone(),
            })
            .collect(),
        by_hand: hand,
        removed: removed(d),
    }
}

// ------------------------------------------------------------------ changing

/// Put an unpacked download in the store, off. Returns the new mod's id.
pub fn add(d: &Dirs, root: &Path, name: &str, source: &str, now_ms: u64) -> Result<String, String> {
    let plan = plan(root)?;
    let name = name.trim();
    let name: String = if name.is_empty() { "Mod".into() } else { name.chars().take(120).collect() };
    let id = format!("{}-{now_ms}", slug(&name));
    let dir = d.store.join(&id);
    if dir.exists() {
        return Err("Already installed.".into());
    }
    let mut m = Meta { id: id.clone(), name, source: source.into(), added_ms: now_ms, state: State::Off, files: vec![], left_out: plan.left_out };
    let run = |m: &mut Meta| -> Result<(), String> {
        for (from, r, rel) in &plan.files {
            let mut f = File { root: (*r).into(), path: rel.clone(), bytes: 0, sha256: String::new() };
            let to = d.kept(&id, &f);
            let (tmp, sha, n) = copy_tmp(&root.join(from), &to)?;
            fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
            (f.sha256, f.bytes) = (sha, n);
            m.files.push(f);
        }
        let set = |m: &Meta| m.files.iter().map(|f| (f.key(), f.sha256.clone())).collect::<BTreeSet<_>>();
        if let Some(same) = installed(d).iter().find(|o| set(o) == set(m)) {
            return Err(format!("Already installed as {}.", same.name));
        }
        write_meta(&dir, m)
    };
    match run(&mut m) {
        Ok(()) => Ok(id),
        Err(e) => {
            let _ = fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

/// Turn a mod on: its files go into EVO's folders. Refused when any would land
/// on another mod's file or one added by hand.
pub fn enable(d: &Dirs, id: &str, gate: Gate) -> Result<(), String> {
    gate()?;
    let mut m = find(d, id)?;
    if m.state == State::On {
        return Ok(());
    }
    let dir = d.store.join(id);
    let resumed = m.state == State::Moving;
    let mods = installed(d);
    // EVO's folders as they are, whatever their case.
    let live: Vec<String> = [MODS, LIVERIES]
        .iter()
        .flat_map(|r| tree(&d.saved.join(r), false).unwrap_or_default().into_iter().map(move |f| format!("{r}/{}", f.0)))
        .filter(|p| !p.ends_with(TMP))
        .collect();
    let on: Vec<&Meta> = mods.iter().filter(|o| o.id != m.id && o.state != State::Off).collect();
    let mut todo = Vec::new();
    for f in &m.files {
        no_links(&d.saved.join(&f.root), &f.path)?;
        same_case(&d.saved, &format!("{}/{}", f.root, f.path))?;
        if let Some(o) = on.iter().find(|o| !overlap(o, &[f.key()]).is_empty()) {
            return Err(format!("{} is also in {}. Turn that off first.", f.path, o.name));
        }
        if let Some(p) = live.iter().find(|p| clash(&p.to_lowercase(), &f.key())) {
            if resumed && d.live(f).is_file() && sha_file(&d.live(f))? == f.sha256 {
                continue;
            }
            return Err(format!("{p} is already in EVO's folder and laptrace did not put it there."));
        }
        if !d.kept(id, f).is_file() {
            return Err(format!("{} is missing. Remove this mod and install it again.", f.path));
        }
        todo.push(f.clone());
    }
    let mut tmps: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::new();
    let mut run = || -> Result<(), String> {
        for f in &todo {
            let to = d.live(f);
            let (tmp, sha, _) = copy_tmp(&d.kept(id, f), &to)?;
            tmps.push((tmp, to, d.saved.join(&f.root)));
            if sha != f.sha256 {
                return Err(format!("{} was changed outside laptrace. Remove this mod and install it again.", f.path));
            }
        }
        // Copying can take a while.
        gate()
    };
    if let Err(e) = run() {
        for (tmp, _, top) in &tmps {
            let _ = fs::remove_file(tmp);
            prune(tmp, top);
        }
        return Err(e);
    }
    let was = m.state;
    m.state = State::Moving;
    let mut placed = 0;
    let mut place = || -> Result<(), String> {
        write_meta(&dir, &m)?;
        for (tmp, to, _) in &tmps {
            // Unlike rename, a hard link never replaces a file.
            match fs::hard_link(tmp, to) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(format!("{}: {e}", to.display())),
                // a filesystem without hard links
                Err(_) if fs::symlink_metadata(to).is_err() => fs::rename(tmp, to).map_err(|e| format!("{}: {e}", to.display()))?,
                Err(e) => return Err(format!("{}: {e}", to.display())),
            }
            placed += 1;
        }
        Ok(())
    };
    let r = place();
    for (tmp, _, _) in &tmps {
        let _ = fs::remove_file(tmp);
    }
    if let Err(e) = r {
        for (_, to, _) in &tmps[..placed] {
            let _ = fs::remove_file(to);
        }
        for (_, to, top) in &tmps {
            prune(to, top);
        }
        m.state = was;
        let _ = write_meta(&dir, &m);
        return Err(e);
    }
    m.state = State::On;
    write_meta(&dir, &m)?;
    let _ = fs::remove_dir_all(dir.join("files"));
    Ok(())
}

/// Turn a mod off: its files go back to the store and EVO's folders are as they
/// were. A file changed since is kept as it is now; a missing one is noted.
pub fn disable(d: &Dirs, id: &str, gate: Gate) -> Result<(), String> {
    gate()?;
    let mut m = find(d, id)?;
    if m.state == State::Off {
        return Ok(());
    }
    let dir = d.store.join(id);
    for f in &m.files {
        no_links(&d.saved.join(&f.root), &f.path)?;
    }
    let mut gone = Vec::new();
    if m.state == State::Moving {
        // The store has everything; only a file that is still ours may go.
        for f in &m.files {
            let p = d.live(f);
            if p.is_file() && d.kept(id, f).is_file() && sha_file(&p)? == f.sha256 {
                gone.push(f.clone());
            }
        }
    } else {
        for f in &mut m.files {
            let from = d.live(f);
            if !from.is_file() {
                continue;
            }
            let to = d.store.join(id).join("files").join(&f.root).join(&f.path);
            let (tmp, sha, n) = copy_tmp(&from, &to)?;
            fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
            (f.sha256, f.bytes) = (sha, n);
            gone.push(f.clone());
        }
        gate()?;
        m.state = State::Moving;
        write_meta(&dir, &m)?;
    }
    for f in &gone {
        let p = d.live(f);
        fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        prune(&p, &d.saved.join(&f.root));
    }
    m.state = State::Off;
    write_meta(&dir, &m)
}

/// Turn it off and move it to the removed folder.
pub fn remove(d: &Dirs, id: &str, now_ms: u64, gate: Gate) -> Result<(), String> {
    gate()?;
    disable(d, id, gate)?;
    fs::create_dir_all(&d.removed).map_err(|e| e.to_string())?;
    fs::rename(d.store.join(id), d.removed.join(format!("{now_ms}-{id}"))).map_err(|e| e.to_string())
}

/// Put a removed mod back, off.
pub fn put_back(d: &Dirs, key: &str) -> Result<(), String> {
    let from = d.removed.join(key);
    let m = Some(key).filter(|k| id_ok(k)).and_then(|_| read_meta(&from)).ok_or("No such removed mod.")?;
    let to = d.store.join(&m.id);
    if to.exists() {
        return Err(format!("{} is installed already.", m.name));
    }
    fs::create_dir_all(&d.store).map_err(|e| e.to_string())?;
    fs::rename(from, to).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ getting a mod

fn is_archive(p: &Path) -> bool {
    let mut b = [0u8; 6];
    let n = fs::File::open(p).and_then(|mut f| f.read(&mut b)).unwrap_or(0);
    let b = &b[..n];
    b.starts_with(b"PK\x03\x04") || b.starts_with(b"7z\xBC\xAF\x27\x1C") || b.starts_with(b"Rar!")
}

/// Unpack with bsdtar (libarchive: zip, 7z, rar), stopping past the size limit.
fn unpack(archive: &Path, into: &Path, max: u64) -> Result<(), String> {
    fs::create_dir_all(into).map_err(|e| e.to_string())?;
    let log = into.with_extension("log");
    let err = fs::File::create(&log).map_err(|e| e.to_string())?;
    let mut c = Command::new("bsdtar")
        // a wrong passphrase rather than a prompt nobody sees
        .args(["--no-same-owner", "--no-same-permissions", "--passphrase", "-", "-xf"])
        .arg(archive)
        .arg("-C")
        .arg(into)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(err)
        .spawn()
        .map_err(|e| format!("Could not run bsdtar: {e}"))?;
    let status = loop {
        let done = c.try_wait().map_err(|e| e.to_string())?;
        if dir_bytes(into) > max {
            let _ = c.kill();
            let _ = c.wait();
            return Err(format!("Unpacks to more than {} GB; stopped.", max >> 30));
        }
        if let Some(s) = done {
            break s;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        let text = fs::read_to_string(&log).unwrap_or_default();
        let last = text.lines().filter(|l| !l.contains("exit delayed")).next_back().unwrap_or("unknown error");
        return Err(format!("Could not unpack it: {last}"));
    }
    Ok(())
}

/// What an upload or a download came as -> a folder of files, unpacked when it is one archive.
fn opened(dir: &Path, work: &Path) -> Result<PathBuf, String> {
    let all = tree(dir, true)?;
    match &all[..] {
        [] => Err("Nothing was uploaded.".into()),
        [(one, _)] if is_archive(&dir.join(one)) => {
            let x = work.join("unpacked");
            unpack(&dir.join(one), &x, MAX_BYTES)?;
            Ok(x)
        }
        _ => Ok(dir.to_path_buf()),
    }
}

/// `Ferrari_365-v1.2.zip` -> `Ferrari 365-v1.2`.
pub fn mod_name(file: &str) -> String {
    let f = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let stem = match f.rsplit_once('.') {
        Some((s, e)) if ["zip", "7z", "rar", "kspkg"].contains(&e.to_lowercase().as_str()) => s,
        _ => f,
    };
    stem.replace('_', " ").trim().to_string()
}

fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file's name: Content-Disposition's, else the URL's last part.
pub fn url_file(disposition: &str, url: &str) -> String {
    let star = disposition.split(';').map(str::trim).find_map(|p| p.strip_prefix("filename*=")).and_then(|v| v.rsplit("''").next()).map(unescape);
    let plain = disposition.split(';').map(str::trim).find_map(|p| p.strip_prefix("filename=")).map(|v| v.trim_matches('"').to_string());
    let path = url.split(['?', '#']).next().unwrap_or("").split("://").nth(1).unwrap_or("");
    let from_url = path.split_once('/').and_then(|x| x.1.rsplit('/').next()).map(unescape);
    let name = [star, plain, from_url].into_iter().flatten().find(|n| !n.trim().is_empty()).unwrap_or_else(|| "mod".into());
    let name: String = name.rsplit(['/', '\\']).next().unwrap_or("mod").to_string();
    if safe_rel(&name) { name } else { "mod".into() }
}

pub fn url_ok(u: &str) -> bool {
    let l = u.to_lowercase();
    (l.starts_with("https://") || l.starts_with("http://")) && !u.chars().any(|c| c.is_control() || c == ' ') && u.len() < 4000
}

fn download(url: &str, dir: &Path) -> Result<String, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let part = dir.join("download");
    let out = Command::new("curl")
        .args(["-q", "-sS", "-L", "--globoff", "--max-redirs", "10", "--proto", "=http,https", "--proto-redir", "=http,https"])
        .args(["--connect-timeout", "20", "--speed-limit", "1000", "--speed-time", "60", "--max-filesize"])
        .arg(MAX_BYTES.to_string())
        .args(["-w", "%{http_code}\n%{content_type}\n%header{content-disposition}\n%{url_effective}", "-o"])
        .arg(&part)
        .arg("--url")
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Could not run curl: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut l = text.lines();
    let mut next = || l.next().unwrap_or("").to_string();
    let (code, kind, disp, last) = (next(), next(), next(), next());
    if !out.status.success() {
        return Err(format!("Download failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    if code == "401" || code == "403" {
        return Err(format!("The site refused the download ({code}); it may need you to be signed in. Download it in your browser and drop the file here."));
    }
    if !code.starts_with('2') {
        return Err(format!("Download failed: the site answered {code}."));
    }
    if !is_archive(&part) && kind.to_lowercase().starts_with("text/html") {
        return Err("That link is a web page, not a file. Download it in your browser and drop the file here.".into());
    }
    let name = url_file(&disp, if last.is_empty() { url } else { &last });
    fs::rename(&part, dir.join(&name)).map_err(|e| e.to_string())?;
    Ok(name)
}

#[derive(Deserialize, Default)]
struct InstallReq {
    /// An upload id, or…
    upload: Option<String>,
    /// …a link.
    url: Option<String>,
    #[serde(default)]
    name: String,
}

/// Returns why the new mod stayed off, if it did.
fn install(d: &Dirs, r: &InstallReq, now_ms: u64, gate: Gate) -> Result<Option<String>, String> {
    gate()?;
    let work = match (&r.upload, &r.url) {
        (Some(u), None) if upload_ok(u) => d.uploads.join(u),
        (None, Some(u)) if url_ok(u.trim()) => d.uploads.join(format!("url{now_ms}")),
        (None, Some(_)) => return Err("Not a web link.".into()),
        _ => return Err("Nothing to install.".into()),
    };
    let run = || -> Result<Option<String>, String> {
        let files = work.join("files");
        let mut name = r.name.trim().to_string();
        let source = match &r.url {
            Some(u) => {
                busy("Downloading…");
                let f = download(u.trim(), &files)?;
                if name.is_empty() {
                    name = mod_name(&f);
                }
                u.trim().to_string()
            }
            None => {
                let s = name.clone();
                name = mod_name(&name);
                s
            }
        };
        busy("Unpacking…");
        let root = opened(&files, &work)?;
        let id = add(d, &root, &name, &source, now_ms)?;
        busy("Turning it on…");
        Ok(enable(d, &id, gate).err())
    };
    let r = run();
    let _ = fs::remove_dir_all(&work);
    r
}

// ------------------------------------------------------------------ http

/// One change at a time.
static ONE: Mutex<()> = Mutex::new(());
static BUSY: Mutex<Option<String>> = Mutex::new(None);

fn busy(s: &str) {
    *BUSY.lock().unwrap_or_else(|e| e.into_inner()) = Some(s.into());
}

struct Turn(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Turn {
    fn take(what: &str) -> Result<Turn, String> {
        let g = match ONE.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return Err("Another mod change is under way. Wait for it to finish.".into()),
        };
        busy(what);
        Ok(Turn(g))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *BUSY.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

type Reply = Result<Json<serde_json::Value>, (StatusCode, String)>;

fn upload_ok(id: &str) -> bool {
    (8..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, (StatusCode, String)> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::CONFLICT, e))
}

/// Run one change and answer with the new list (and a note, when there is one).
async fn change(app: Shared, what: &'static str, f: impl FnOnce(&Dirs, Gate) -> Result<Option<String>, String> + Send + 'static) -> Reply {
    let db = app.db_path.clone();
    blocking(move || {
        let d = Dirs::new(&db, &Paths::from_env());
        let g = || gate(&d.install);
        let note = {
            let _turn = Turn::take(what)?;
            f(&d, &g)?
        };
        Ok(Json(serde_json::json!({ "note": note, "view": view(&d, g().err()) })))
    })
    .await
}

async fn list_http(AppState(app): AppState<Shared>) -> Result<Json<View>, (StatusCode, String)> {
    let db = app.db_path.clone();
    blocking(move || {
        let d = Dirs::new(&db, &Paths::from_env());
        let blocked = gate(&d.install).err();
        Ok(Json(view(&d, blocked)))
    })
    .await
}

async fn install_http(AppState(app): AppState<Shared>, Json(r): Json<InstallReq>) -> Reply {
    change(app, "Installing…", move |d, g| install(d, &r, evolaunch::now_ms(), g)).await
}

#[derive(Deserialize)]
struct SetReq {
    id: String,
    on: bool,
}

async fn set_http(AppState(app): AppState<Shared>, Json(r): Json<SetReq>) -> Reply {
    let what = if r.on { "Turning it on…" } else { "Turning it off…" };
    change(app, what, move |d, g| if r.on { enable(d, &r.id, g) } else { disable(d, &r.id, g) }.map(|_| None)).await
}

#[derive(Deserialize)]
struct IdReq {
    id: String,
}

async fn remove_http(AppState(app): AppState<Shared>, Json(r): Json<IdReq>) -> Reply {
    change(app, "Removing…", move |d, g| remove(d, &r.id, evolaunch::now_ms(), g).map(|_| None)).await
}

async fn put_back_http(AppState(app): AppState<Shared>, Json(r): Json<IdReq>) -> Reply {
    change(app, "Putting it back…", move |d, _| put_back(d, &r.id).map(|_| None)).await
}

#[derive(Deserialize)]
struct UploadReq {
    upload: String,
    path: String,
}

/// Uploads nobody installed, after a day.
fn sweep(d: &Dirs, now_ms: u64) {
    for e in fs::read_dir(&d.uploads).into_iter().flatten().flatten() {
        let at = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        if at.is_some_and(|t| t.as_millis() as u64 + DAY_MS < now_ms) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}

/// One file of an upload, as the raw body.
async fn upload_http(AppState(app): AppState<Shared>, Query(q): Query<UploadReq>, body: Body) -> Result<StatusCode, (StatusCode, String)> {
    let bad = |e: &str| (StatusCode::BAD_REQUEST, e.to_string());
    if !upload_ok(&q.upload) {
        return Err(bad("bad upload id"));
    }
    if !safe_rel(&q.path) {
        return Err((StatusCode::BAD_REQUEST, format!("EVO cannot use this file name: {}", q.path)));
    }
    let db = app.db_path.clone();
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let write = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let d = Dirs::new(&db, &Paths::from_env());
        gate(&d.install)?;
        sweep(&d, evolaunch::now_ms());
        let top = d.uploads.join(&q.upload).join("files");
        let p = top.join(&q.path);
        let err = |e: std::io::Error| format!("{}: {e}", q.path);
        fs::create_dir_all(p.parent().unwrap()).map_err(err)?;
        let already = dir_bytes(&top);
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&p).map_err(err)?;
        let mut n = 0u64;
        let r = loop {
            match rx.blocking_recv() {
                // the browser went away: not a whole file
                None => break Err("The upload was cut short.".to_string()),
                Some(None) => break f.flush().map_err(err),
                Some(Some(b)) => {
                    let b: axum::body::Bytes = b;
                    n += b.len() as u64;
                    if already + n > MAX_BYTES {
                        break Err(format!("More than {} GB.", MAX_BYTES >> 30));
                    }
                    if let Err(e) = f.write_all(&b) {
                        break Err(err(e));
                    }
                }
            }
        };
        if r.is_err() {
            let _ = fs::remove_file(&p);
        }
        r
    });
    let mut body = std::pin::pin!(body);
    let mut whole = true;
    while let Some(frame) = std::future::poll_fn(|cx| body.as_mut().poll_frame(cx)).await {
        let Ok(frame) = frame else {
            whole = false;
            break;
        };
        if let Ok(b) = frame.into_data() {
            if tx.send(Some(b)).await.is_err() {
                break;
            }
        }
    }
    if whole {
        let _ = tx.send(None).await;
    }
    drop(tx);
    write
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::CONFLICT, e))?;
    Ok(StatusCode::NO_CONTENT)
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/evo/mods", get(list_http))
        .route("/api/evo/mods/upload", post(upload_http))
        .route("/api/evo/mods/install", post(install_http))
        .route("/api/evo/mods/set", post(set_http))
        .route("/api/evo/mods/remove", post(remove_http))
        .route("/api/evo/mods/put-back", post(put_back_http))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Scratch {
        fn new(name: &str) -> (Scratch, Dirs) {
            let top = std::env::temp_dir().join(format!("laptrace-evomodmgr-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&top);
            let d = Dirs {
                saved: top.join("ACE"),
                install: top.join("game"),
                store: top.join("data/evo-mods"),
                removed: top.join("data/evo-mods-removed"),
                uploads: top.join("data/evo-mods-uploads"),
            };
            fs::create_dir_all(&d.saved).unwrap();
            (Scratch(top), d)
        }
        /// A folder of files, as if unpacked.
        fn pack(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
            let root = self.0.join("packs").join(name);
            for (p, text) in files {
                put(&root.join(p), text);
            }
            root
        }
    }
    fn put(p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn text(p: PathBuf) -> String {
        fs::read_to_string(p).unwrap()
    }
    fn ok() -> Result<(), String> {
        Ok(())
    }
    fn closed() -> Result<(), String> {
        Err("EVO is running.".into())
    }
    fn files(p: &Path) -> Vec<String> {
        tree(p, false).unwrap().into_iter().map(|f| f.0).collect()
    }
    /// As OverTake hands out an SDK car: folder, package, readme, pictures.
    const CAR: &[(&str, &str)] = &[
        ("Ferrari 365/pes_ferrari_365.kspkg", "packed car"),
        ("Ferrari 365/README.txt", "hi"),
        ("Ferrari 365/preview.jpg", "pic"),
        ("Ferrari 365/install.exe", "no"),
        ("__MACOSX/Ferrari 365/._pes_ferrari_365.kspkg", "junk"),
    ];

    #[test]
    fn plans_car_packages() {
        let (s, _d) = Scratch::new("plan");
        let p = plan(&s.pack("a", CAR)).unwrap();
        assert_eq!(p.files, vec![("Ferrari 365/pes_ferrari_365.kspkg".into(), MODS, "pes_ferrari_365.kspkg".into())]);
        assert_eq!(p.left_out.len(), 3);
        let p = plan(&s.pack("b", &[("Saved Games/ACE/mods/x.kspkg", "x"), ("Saved Games/ACE/mods/uiresources/img/x.png", "p")])).unwrap();
        assert_eq!(p.files.iter().map(|f| f.2.as_str()).collect::<Vec<_>>(), ["uiresources/img/x.png", "x.kspkg"]);
        let p = plan(&s.pack("c", &[("x.KSPKG", "x")])).unwrap();
        assert_eq!(p.files[0].2, "x.KSPKG");
    }

    #[test]
    fn plans_liveries() {
        let (s, _d) = Scratch::new("livery");
        let j = r#"{"car_guid":"1","slots":[{"base_color_replacement_texture_path":"a.png"}]}"#;
        let p = plan(&s.pack("a", &[("pack/Gulf/livery.json", j), ("pack/Gulf/a.png", "p"), ("readme.txt", "r")])).unwrap();
        assert_eq!(p.files.iter().map(|f| (f.1, f.2.as_str())).collect::<Vec<_>>(), [(LIVERIES, "Gulf/a.png"), (LIVERIES, "Gulf/livery.json")]);
        let p = plan(&s.pack("b", &[("ACE/ExternalLiveries/Gulf/a.png", "p")])).unwrap();
        assert_eq!(p.files[0].2, "Gulf/a.png");
        // other JSON is no livery
        assert!(plan(&s.pack("c", &[("a.json", "{}")])).is_err());
    }

    #[test]
    #[cfg(unix)] // symlinks
    fn refuses_what_it_must() {
        let (s, _d) = Scratch::new("refuse");
        let why = |name: &str, f: &[(&str, &str)]| plan(&s.pack(name, f)).unwrap_err();
        assert!(why("own", &[("a/Content.kspkg", "x")]).contains("content.kspkg"));
        assert!(why("track", &[("content/tracks/monza/monza.scene", "x"), ("a.kspkg", "x")]).contains("track"));
        assert!(why("scene", &[("monza.scene", "x")]).contains("track"));
        assert!(why("ac1", &[("content/cars/x/x.kn5", "x")]).contains("first Assetto Corsa"));
        assert!(why("loose", &[("content/cars/x/data.bin", "x")]).contains("loose car"));
        assert!(why("nest", &[("inner.zip", "x")]).contains("another archive"));
        assert!(why("empty", &[("readme.txt", "x")]).contains("No EVO mod"));
        assert!(why("twice", &[("A/x.kspkg", "1"), ("B/X.kspkg", "2")]).contains("two files"));
        let l = s.pack("link", &[("x.kspkg", "x")]);
        std::os::unix::fs::symlink("/etc/passwd", l.join("y.kspkg")).unwrap();
        assert!(plan(&l).unwrap_err().contains("link"));
    }

    #[test]
    fn paths() {
        for p in ["a", "a/b.kspkg", "Ferrari 365 GTB4/x.kspkg", "é.png"] {
            assert!(safe_rel(p), "{p}");
        }
        for p in ["", "/a", "a//b", "../a", "a/../b", "a\\b", "C:/x", "a.", "a\u{0}", "a/./b"] {
            assert!(!safe_rel(p), "{p}");
        }
        assert!(clash("mods/a", "mods/a/b") && clash("mods/a", "mods/a") && !clash("mods/a", "mods/ab"));
        assert!(url_ok("https://x.y/z.zip") && !url_ok("file:///etc/passwd") && !url_ok("-o x"));
        assert!(id_ok("ferrari-1") && !id_ok("../x") && !id_ok(""));
        assert!(upload_ok("0123abcd") && !upload_ok("../../aa") && !upload_ok("ab"));
    }

    #[test]
    fn names() {
        assert_eq!(mod_name("Ferrari_365_v1.2.zip"), "Ferrari 365 v1.2");
        assert_eq!(mod_name("x.kspkg"), "x");
        assert_eq!(url_file("", "https://h/a/Car%20One.zip?x=1"), "Car One.zip");
        assert_eq!(url_file("attachment; filename=\"b.7z\"", "https://h/a"), "b.7z");
        assert_eq!(url_file("attachment; filename*=UTF-8''c%20d.zip; filename=e.zip", "https://h"), "c d.zip");
        assert_eq!(url_file("attachment; filename=\"../../x\"", "https://h"), "x");
        assert_eq!(url_file("", "https://h"), "mod");
        assert_eq!(slug("Ferrari 365 GTB/4 “Daytona”"), "ferrari-365-gtb-4-daytona");
    }

    #[test]
    fn install_off_on_remove_put_back() {
        let (s, d) = Scratch::new("cycle");
        let id = add(&d, &s.pack("a", CAR), "Ferrari 365", "a.zip", 1).unwrap();
        // stored, not in the game yet
        assert_eq!(find(&d, &id).unwrap().state, State::Off);
        assert!(!d.saved.join(MODS).exists());
        enable(&d, &id, &ok).unwrap();
        assert_eq!(text(d.saved.join("mods/pes_ferrari_365.kspkg")), "packed car");
        assert_eq!(files(&d.saved), ["mods/pes_ferrari_365.kspkg"]);
        assert!(!d.store.join(&id).join("files").exists());
        assert!(add(&d, &s.pack("a", CAR), "Again", "a.zip", 2).unwrap_err().contains("Already installed as Ferrari 365"));
        assert_eq!(installed(&d).len(), 1);
        disable(&d, &id, &ok).unwrap();
        assert!(files(&d.saved).is_empty());
        assert_eq!(view(&d, None).mods[0].problems, Vec::<String>::new());
        enable(&d, &id, &ok).unwrap();
        remove(&d, &id, 99, &ok).unwrap();
        assert!(files(&d.saved).is_empty() && installed(&d).is_empty());
        let r = removed(&d);
        assert_eq!((r[0].name.as_str(), r[0].at_ms, r[0].bytes), ("Ferrari 365", 99, 10));
        put_back(&d, &r[0].key).unwrap();
        enable(&d, &id, &ok).unwrap();
        assert_eq!(text(d.saved.join("mods/pes_ferrari_365.kspkg")), "packed car");
        assert!(put_back(&d, "../evil").is_err() && enable(&d, "../evil", &ok).is_err());
    }

    #[test]
    fn nothing_changes_while_blocked() {
        let (s, d) = Scratch::new("gate");
        let id = add(&d, &s.pack("a", CAR), "A", "", 1).unwrap();
        assert!(enable(&d, &id, &closed).is_err());
        assert!(install(&d, &InstallReq::default(), 5, &closed).unwrap_err().contains("running"));
        // EVO started while copying: undone
        let n = std::cell::Cell::new(0);
        let later = || {
            n.set(n.get() + 1);
            if n.get() > 1 { closed() } else { ok() }
        };
        assert!(enable(&d, &id, &later).is_err());
        assert!(files(&d.saved).is_empty());
        assert_eq!(find(&d, &id).unwrap().state, State::Off);
        enable(&d, &id, &ok).unwrap();
        n.set(0);
        assert!(disable(&d, &id, &later).is_err());
        assert!(disable(&d, &id, &closed).is_err() && remove(&d, &id, 9, &closed).is_err());
        assert_eq!(files(&d.saved), ["mods/pes_ferrari_365.kspkg"]);
        assert_eq!(find(&d, &id).unwrap().state, State::On);
    }

    #[test]
    fn steam_gate() {
        let (_s, d) = Scratch::new("steam");
        let game = d.install.join("steamapps/common/EVO");
        assert!(gate(&game).unwrap_err().contains("build number"));
        put(&evoguard::manifest_path(&game).unwrap(), "\"AppState\"\n{\n\"StateFlags\" \"1026\"\n\"buildid\" \"1\"\n}");
        assert!(gate(&game).unwrap_err().contains("update"));
    }

    #[test]
    fn conflicts_between_mods() {
        let (s, d) = Scratch::new("conflict");
        let a = add(&d, &s.pack("a", &[("x.kspkg", "1"), ("uiresources/i.png", "1")]), "A", "", 1).unwrap();
        let b = add(&d, &s.pack("b", &[("X.kspkg", "2")]), "B", "", 2).unwrap();
        enable(&d, &a, &ok).unwrap();
        let v = view(&d, None);
        assert_eq!(v.mods[0].conflicts, vec![Conflict { with: "B".into(), files: vec!["x.kspkg".into()] }]);
        assert_eq!(v.mods[1].conflicts[0].with, "A");
        assert!(enable(&d, &b, &ok).unwrap_err().contains("Turn that off first"));
        assert_eq!(files(&d.saved.join(MODS)), ["uiresources/i.png", "x.kspkg"]);
        disable(&d, &a, &ok).unwrap();
        enable(&d, &b, &ok).unwrap();
        assert_eq!(text(d.saved.join("mods/X.kspkg")), "2");
    }

    #[test]
    fn leaves_files_added_by_hand_alone() {
        let (s, d) = Scratch::new("hand");
        put(&d.saved.join("mods/x.KSPKG"), "mine");
        put(&d.saved.join("mods/Spa/content/tracks/spa/spa.scene"), "track");
        put(&d.install.join("content/tracks/nords/a.bin"), "t");
        let id = add(&d, &s.pack("a", &[("x.kspkg", "1"), ("y.kspkg", "2")]), "A", "", 1).unwrap();
        let v = view(&d, None);
        assert_eq!(v.by_hand.iter().map(|h| (h.name.as_str(), h.track)).collect::<Vec<_>>(), [("Spa", true), ("x.KSPKG", false), ("nords", true)]);
        assert_eq!(v.mods[0].conflicts[0].with, "x.KSPKG (added by hand)");
        assert!(enable(&d, &id, &ok).unwrap_err().contains("did not put it there"));
        assert!(remove(&d, &id, 3, &ok).is_ok());
        assert_eq!(text(d.saved.join("mods/x.KSPKG")), "mine");
        assert_eq!(files(&d.saved).len(), 2);
    }

    #[test]
    fn changed_and_missing_files() {
        let (s, d) = Scratch::new("changed");
        let id = add(&d, &s.pack("a", &[("x.kspkg", "1"), ("y.kspkg", "2")]), "A", "", 1).unwrap();
        enable(&d, &id, &ok).unwrap();
        put(&d.saved.join("mods/x.kspkg"), "newer");
        fs::remove_file(d.saved.join("mods/y.kspkg")).unwrap();
        assert_eq!(view(&d, None).mods[0].problems.len(), 2);
        disable(&d, &id, &ok).unwrap();
        // what was there is kept
        assert_eq!(text(d.store.join(&id).join("files/mods/x.kspkg")), "newer");
        assert!(enable(&d, &id, &ok).unwrap_err().contains("y.kspkg is missing"));
        assert!(files(&d.saved).is_empty());
        // changed in the store, same size: caught by the checksum
        let id = add(&d, &s.pack("b", &[("z.kspkg", "1")]), "Z", "", 2).unwrap();
        put(&d.store.join(&id).join("files/mods/z.kspkg"), "9");
        assert!(enable(&d, &id, &ok).unwrap_err().contains("changed outside"));
        assert!(files(&d.saved).is_empty());
    }

    #[test]
    fn finishes_a_change_cut_short() {
        let (s, d) = Scratch::new("cut");
        let id = add(&d, &s.pack("a", &[("x.kspkg", "1"), ("y.kspkg", "2")]), "A", "", 1).unwrap();
        let cut = || {
            let mut m = find(&d, &id).unwrap();
            m.state = State::Moving;
            write_meta(&d.store.join(&id), &m).unwrap();
            put(&d.saved.join("mods/x.kspkg"), "1");
        };
        cut();
        assert!(view(&d, None).mods[0].problems[0].contains("cut short"));
        enable(&d, &id, &ok).unwrap();
        assert_eq!(files(&d.saved), ["mods/x.kspkg", "mods/y.kspkg"]);
        disable(&d, &id, &ok).unwrap();
        cut();
        // not ours: stays
        put(&d.saved.join("mods/y.kspkg"), "other");
        disable(&d, &id, &ok).unwrap();
        assert_eq!(files(&d.saved), ["mods/y.kspkg"]);
        assert_eq!(files(&d.store.join(&id).join("files")).len(), 2);
    }

    #[test]
    #[cfg(unix)] // symlinks
    fn folder_case_and_links() {
        let (s, d) = Scratch::new("case");
        let id = add(&d, &s.pack("a", &[("x.kspkg", "1")]), "A", "", 1).unwrap();
        fs::create_dir_all(d.saved.join("Mods")).unwrap();
        assert!(enable(&d, &id, &ok).unwrap_err().contains("Rename it first"));
        fs::remove_dir(d.saved.join("Mods")).unwrap();
        let id = add(&d, &s.pack("b", &[("x.kspkg", "3"), ("uiresources/i.png", "1")]), "B", "", 2).unwrap();
        fs::create_dir_all(d.saved.join("mods")).unwrap();
        fs::create_dir_all(s.0.join("else")).unwrap();
        std::os::unix::fs::symlink(s.0.join("else"), d.saved.join("mods/uiresources")).unwrap();
        assert!(enable(&d, &id, &ok).unwrap_err().contains("is a link"));
        assert!(files(&s.0.join("else")).is_empty());
    }

    /// Needs bsdtar, as the server does.
    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: needs bsdtar (#256)")]
    fn installs_from_archives() {
        let (s, d) = Scratch::new("archive");
        let root = s.pack("a", CAR);
        for (n, format) in ["zip", "7zip"].iter().enumerate() {
            let up = format!("0000000{n}");
            let dir = d.uploads.join(&up).join("files");
            fs::create_dir_all(&dir).unwrap();
            let st = Command::new("bsdtar").args(["--format", format, "-cf"]).arg(dir.join("Ferrari_365.bin")).arg("-C").arg(&root).arg("Ferrari 365").status().unwrap();
            assert!(st.success());
            let r = InstallReq { upload: Some(up), url: None, name: "Ferrari_365.zip".into() };
            assert_eq!(install(&d, &r, 10 + n as u64, &ok).unwrap(), None);
            let m = installed(&d).remove(0);
            assert_eq!((m.name.as_str(), m.source.as_str(), m.state), ("Ferrari 365", "Ferrari_365.zip", State::On));
            assert_eq!(files(&d.saved), ["mods/pes_ferrari_365.kspkg"]);
            assert!(files(&d.uploads).is_empty());
            remove(&d, &m.id, 20 + n as u64, &ok).unwrap();
        }
        // a broken one says so and leaves nothing behind
        put(&d.uploads.join("00000009/files/x.zip"), "PK\u{3}\u{4}broken");
        let r = InstallReq { upload: Some("00000009".into()), url: None, name: "x.zip".into() };
        assert!(install(&d, &r, 50, &ok).unwrap_err().contains("unpack"));
        assert!(installed(&d).is_empty() && files(&d.uploads).is_empty());
        // too big once unpacked
        let big = s.pack("big", &[("x.kspkg", &"0".repeat(3 << 20))]);
        let z = s.0.join("big.zip");
        assert!(Command::new("bsdtar").args(["--format", "zip", "-cf"]).arg(&z).arg("-C").arg(&big).arg(".").status().unwrap().success());
        assert!(unpack(&z, &s.0.join("small"), 1 << 20).unwrap_err().contains("stopped"));
    }

    #[test]
    fn installs_a_bare_package_and_stays_off_on_conflict() {
        let (_s, d) = Scratch::new("bare");
        put(&d.saved.join("mods/x.kspkg"), "mine");
        put(&d.uploads.join("0000000a/files/x.kspkg"), "new");
        let r = InstallReq { upload: Some("0000000a".into()), url: None, name: "x.kspkg".into() };
        assert!(install(&d, &r, 1, &ok).unwrap().unwrap().contains("did not put it there"));
        assert_eq!(installed(&d)[0].state, State::Off);
        assert_eq!(text(d.saved.join("mods/x.kspkg")), "mine");
        let bad = InstallReq { url: Some("file:///etc/passwd".into()), ..Default::default() };
        assert!(install(&d, &bad, 2, &ok).is_err());
    }
}
