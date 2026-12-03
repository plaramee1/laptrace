//! Settings → Video: "Set up OBS for me" (#267).
//!
//! Does by itself what docs/video.md asks by hand, by editing OBS's own
//! config files while OBS is closed:
//!
//! - obs-websocket on (port kept, 4455 by default) with a password laptrace
//!   also stores: OBS's own password when it has one, else laptrace's, else a
//!   new random one;
//! - the recording folder = laptrace's recording folder, in both the Simple
//!   and Advanced output modes;
//! - a seek-friendly, crash-safe format: Hybrid MP4 (OBS 30.2+), fragmented
//!   MP4 (OBS 30.0–30.1), MKV (older);
//! - automatic file splitting off (laptrace times one start per file);
//! - a "laptrace" profile and a scene with a screen capture when OBS has none
//!   (never started), so it records the game's monitor out of the box.
//!
//! Every file it changes is copied first to `<obs dir>/laptrace-backup/<time>/`
//! with its path under the OBS folder; a file whose contents would not change
//! is left alone, so pressing the button twice changes nothing the second time.
//!
//! OBS writes its config on exit, so edits made while it runs would be lost:
//! the button refuses then, and "Apply through OBS" sets folder, format and
//! splitting over obs-websocket instead (the websocket itself cannot be turned
//! on over the websocket).
//!
//! Where OBS keeps its config: `~/.config/obs-studio` (or `$XDG_CONFIG_HOME`),
//! the Flatpak's `~/.var/app/com.obsproject.Studio/config/obs-studio`, and
//! `%APPDATA%\obs-studio` on Windows. `LAPTRACE_OBS_DIR` replaces all of them
//! (test servers must set it: they never touch the real config).

use crate::{platform, store, video};
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

pub const DEFAULT_PORT: u16 = 4455;
const FLATPAK_REL: &str = ".var/app/com.obsproject.Studio/config/obs-studio";
const WS_REL: &str = "plugin_config/obs-websocket/config.json";
const BACKUP_DIR: &str = "laptrace-backup";
const NEW_NAME: &str = "laptrace";

/// Real OBS config may be edited (the server on the default port, or
/// LAPTRACE_OBS_DIR given). Set once from main.
static LIVE_SERVER: AtomicBool = AtomicBool::new(false);

pub fn init(default_port: bool) {
    LIVE_SERVER.store(default_port, Ordering::Relaxed);
}

// ------------------------------------------------------------------ where OBS is

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    Linux,
    Flatpak,
    Windows,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Install {
    pub layout: Layout,
    pub dir: PathBuf,
}

/// Every place OBS may keep its config on this OS, most likely first.
pub fn candidates(windows: bool, home: Option<&Path>, xdg_config: Option<&Path>, appdata: Option<&Path>) -> Vec<Install> {
    if windows {
        let base = appdata.map(Path::to_path_buf).or_else(|| home.map(|h| h.join("AppData").join("Roaming")));
        return base.map(|b| Install { layout: Layout::Windows, dir: b.join("obs-studio") }).into_iter().collect();
    }
    let mut v = Vec::new();
    if let Some(c) = xdg_config.map(Path::to_path_buf).or_else(|| home.map(|h| h.join(".config"))) {
        v.push(Install { layout: Layout::Linux, dir: c.join("obs-studio") });
    }
    if let Some(h) = home {
        v.push(Install { layout: Layout::Flatpak, dir: h.join(FLATPAK_REL) });
    }
    v
}

/// The installs to configure: those that exist, else the first candidate (OBS
/// installed but never started). LAPTRACE_OBS_DIR replaces the search.
fn installs() -> Vec<Install> {
    let native = if cfg!(windows) { Layout::Windows } else { Layout::Linux };
    if let Some(d) = std::env::var_os("LAPTRACE_OBS_DIR").filter(|d| !d.is_empty()) {
        let layout = match std::env::var("LAPTRACE_OBS_LAYOUT").as_deref() {
            Ok("flatpak") => Layout::Flatpak,
            Ok("windows") => Layout::Windows,
            Ok("linux") => Layout::Linux,
            _ => native,
        };
        return vec![Install { layout, dir: PathBuf::from(d) }];
    }
    let xdg = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()).map(PathBuf::from);
    let appdata = std::env::var_os("APPDATA").filter(|d| !d.is_empty()).map(PathBuf::from);
    let all = candidates(cfg!(windows), platform::home_dir().as_deref(), xdg.as_deref(), appdata.as_deref());
    let found: Vec<Install> = all.iter().filter(|i| i.dir.is_dir()).cloned().collect();
    if found.is_empty() {
        all.into_iter().take(1).collect()
    } else {
        found
    }
}

/// OBS's process: `obs` on Linux (Flatpak too), `obs64.exe` on Windows.
pub fn is_obs(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(n.as_str(), "obs" | "obs64.exe" | "obs32.exe" | "obs.exe" | "obs-studio")
}

fn obs_running() -> bool {
    platform::processes().iter().any(|p| is_obs(&p.name) || is_obs(Path::new(p.arg0()).file_name().and_then(|f| f.to_str()).unwrap_or("")))
}

// ------------------------------------------------------------------ ini

/// An OBS .ini, edited in place: lines, order, comments, BOM and line endings
/// kept; a missing key is added at the end of its section.
#[derive(Clone, Debug, Default)]
pub struct Ini {
    bom: bool,
    crlf: bool,
    lines: Vec<String>,
}

impl Ini {
    pub fn parse(text: &str) -> Ini {
        let bom = text.starts_with('\u{feff}');
        let t = text.trim_start_matches('\u{feff}');
        Ini { bom, crlf: t.contains("\r\n"), lines: t.lines().map(|l| l.trim_end_matches('\r').to_string()).collect() }
    }

    fn section_of(line: &str) -> Option<&str> {
        let l = line.trim();
        (l.starts_with('[') && l.ends_with(']')).then(|| &l[1..l.len() - 1])
    }

    fn find(&self, section: &str, key: &str) -> (Option<usize>, Option<usize>) {
        // (line of the key, last line of the section)
        let mut inside = false;
        let mut end = None;
        for (i, l) in self.lines.iter().enumerate() {
            if let Some(s) = Self::section_of(l) {
                inside = s == section;
                if inside {
                    end = Some(i);
                }
                continue;
            }
            if inside {
                if !l.trim().is_empty() {
                    end = Some(i);
                }
                if l.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
                    return (Some(i), end);
                }
            }
        }
        (None, end)
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.find(section, key).0.and_then(|i| self.lines[i].split_once('=')).map(|(_, v)| v)
    }

    pub fn set(&mut self, section: &str, key: &str, value: &str) {
        let line = format!("{key}={value}");
        match self.find(section, key) {
            (Some(i), _) => self.lines[i] = line,
            (None, Some(end)) => self.lines.insert(end + 1, line),
            (None, None) => {
                if self.lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    self.lines.push(String::new());
                }
                self.lines.push(format!("[{section}]"));
                self.lines.push(line);
            }
        }
    }

    pub fn render(&self) -> String {
        let nl = if self.crlf { "\r\n" } else { "\n" };
        let mut s = if self.bom { "\u{feff}".to_string() } else { String::new() };
        for l in &self.lines {
            s.push_str(l);
            s.push_str(nl);
        }
        s
    }
}

// ------------------------------------------------------------------ plan

/// OBS's `LastVersion` (major << 24 | minor << 16 | patch) → (major, minor).
pub fn parse_version(v: &str) -> Option<(u32, u32)> {
    let n: u64 = v.trim().parse().ok()?;
    (n > 0).then_some(((n >> 24) as u32, ((n >> 16) & 0xff) as u32))
}

/// The recording format for this OBS: (RecFormat2, label). None = unknown
/// (never started): the current OBS's.
pub fn format_for(version: Option<(u32, u32)>) -> (&'static str, &'static str) {
    match version {
        Some(v) if v < (30, 0) => ("mkv", "MKV"),
        Some(v) if v < (30, 2) => ("fragmented_mp4", "Fragmented MP4"),
        _ => ("hybrid_mp4", "Hybrid MP4"),
    }
}

/// What laptrace wants OBS to look like.
#[derive(Clone, Debug)]
pub struct Wanted {
    /// laptrace's recording folder.
    pub rec_dir: String,
    /// laptrace's stored obs-websocket password, if any.
    pub password: Option<String>,
    /// Record the microphone: when false the microphone inputs are muted.
    pub record_mic: bool,
    /// Recording frame rate: 30 or 60.
    pub fps: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Item {
    pub key: &'static str,
    pub label: String,
    pub ok: bool,
    pub detail: String,
}

/// Everything found in one OBS folder, and the files that would change.
#[derive(Clone, Debug)]
pub struct Plan {
    pub items: Vec<Item>,
    /// Path under the OBS folder → (old contents, new contents); only files that change.
    pub edits: BTreeMap<PathBuf, (Option<String>, String)>,
    pub port: u16,
    pub password: String,
    pub obs_version: Option<(u32, u32)>,
}

fn read(dir: &Path, rel: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join(rel)).ok()
}

fn first_entry(dir: &Path, ext: Option<&str>) -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| match ext {
            Some(x) => e.path().extension().is_some_and(|e| e == x) && e.path().is_file(),
            None => e.path().is_dir(),
        })
        .filter_map(|e| e.path().file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    names.sort();
    names.into_iter().next()
}

/// OBS's own default canvas, for a profile without a video size.
const DEFAULT_CANVAS: (u32, u32) = (1920, 1080);

/// A scene collection with one scene holding a full-screen capture, scaled to
/// fit the `canvas` (a 4K screen on a 1080p canvas would otherwise show only
/// its top-left quarter), and a microphone source muted unless `record_mic`.
fn new_scene_collection(layout: Layout, canvas: (u32, u32), record_mic: bool) -> String {
    let (id, settings) = match layout {
        Layout::Windows => ("monitor_capture", json!({ "monitor": 0, "capture_cursor": false })),
        _ => ("pipewire-screen-capture-source", json!({ "ShowCursor": false })),
    };
    let mic_id = if layout == Layout::Windows { "wasapi_input_capture" } else { "pulse_input_capture" };
    let v = json!({
        "name": NEW_NAME,
        "current_scene": NEW_NAME,
        "current_program_scene": NEW_NAME,
        "scene_order": [{ "name": NEW_NAME }],
        "groups": [],
        "transitions": [],
        "current_transition": "Fade",
        "transition_duration": 300,
        "sources": [
            { "id": "scene", "versioned_id": "scene", "name": NEW_NAME, "enabled": true, "volume": 1.0, "mixers": 0,
              "settings": { "id_counter": 1, "custom_size": false,
                "items": [{ "name": "Screen", "id": 1, "visible": true, "locked": false, "rot": 0.0,
                  "pos": { "x": 0.0, "y": 0.0 }, "scale": { "x": 1.0, "y": 1.0 }, "align": 5,
                  "bounds_type": 2, "bounds_align": 0, "bounds": { "x": canvas.0 as f64, "y": canvas.1 as f64 } }] } },
            { "id": id, "versioned_id": id, "name": "Screen", "enabled": true, "volume": 1.0, "mixers": 0, "settings": settings },
            { "id": mic_id, "versioned_id": mic_id, "name": "Mic/Aux", "enabled": true, "muted": !record_mic, "volume": 1.0, "mixers": 255, "settings": { "device_id": "default" } }
        ],
        "AuxAudioDevice1": "Mic/Aux"
    });
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

/// A scene collection's text with every microphone source muted; None when
/// there is nothing to change (or the text is not a scene collection).
fn mute_mics(text: &str) -> Option<String> {
    let mut v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let mut changed = false;
    for src in v["sources"].as_array_mut()? {
        if src["id"].as_str().is_some_and(video::is_mic_kind) && src["muted"] != json!(true) {
            src["muted"] = json!(true);
            changed = true;
        }
    }
    changed.then(|| serde_json::to_string_pretty(&v).unwrap_or_default())
}

/// 20 random letters and digits (std's RandomState is seeded by the OS).
pub fn random_password() -> String {
    use std::hash::{BuildHasher, Hasher};
    const CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    (0..20)
        .map(|i| {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_usize(i);
            CHARS[(h.finish() % CHARS.len() as u64) as usize] as char
        })
        .collect()
}

/// Look at one OBS folder and work out what to change. `new_password` is used
/// only when neither OBS nor laptrace has one.
pub fn plan(inst: &Install, w: &Wanted, new_password: impl FnOnce() -> String) -> Plan {
    let dir = &inst.dir;
    let mut edits: BTreeMap<PathBuf, (Option<String>, String)> = BTreeMap::new();
    let mut items = Vec::new();

    // Which ini says which profile and scene collection is active: user.ini
    // since OBS 31, global.ini before.
    let user_rel = PathBuf::from("user.ini");
    let global_rel = PathBuf::from("global.ini");
    let user_txt = read(dir, &user_rel);
    let global_txt = read(dir, &global_rel);
    let ptr_rel = if user_txt.is_some() { user_rel.clone() } else { global_rel.clone() };
    let ptr_old = if user_txt.is_some() { user_txt.clone() } else { global_txt.clone() };
    let mut ptr = Ini::parse(ptr_old.as_deref().unwrap_or(""));
    let obs_version = [&user_txt, &global_txt].iter().filter_map(|t| t.as_deref()).find_map(|t| Ini::parse(t).get("General", "LastVersion").and_then(parse_version));
    let (format, format_label) = format_for(obs_version);

    // Profile.
    let profiles = dir.join("basic/profiles");
    let named = ptr.get("Basic", "ProfileDir").map(str::to_string).filter(|p| !p.is_empty() && profiles.join(p).is_dir());
    let (profile, made_profile) = match named.or_else(|| first_entry(&profiles, None)) {
        Some(p) => (p, false),
        None => (NEW_NAME.to_string(), true),
    };
    if ptr.get("Basic", "ProfileDir") != Some(&profile) {
        let name = if made_profile { NEW_NAME.to_string() } else { profile.clone() };
        ptr.set("Basic", "Profile", &name);
        ptr.set("Basic", "ProfileDir", &profile);
    }
    // Scene collection.
    let scenes = dir.join("basic/scenes");
    let named = ptr.get("Basic", "SceneCollectionFile").map(str::to_string).filter(|s| !s.is_empty() && scenes.join(format!("{s}.json")).is_file());
    let (scene, made_scene) = match named.or_else(|| first_entry(&scenes, Some("json"))) {
        Some(s) => (s, false),
        None => (NEW_NAME.to_string(), true),
    };
    if ptr.get("Basic", "SceneCollectionFile") != Some(&scene) {
        ptr.set("Basic", "SceneCollection", if made_scene { NEW_NAME } else { &scene });
        ptr.set("Basic", "SceneCollectionFile", &scene);
    }
    let scene_rel = PathBuf::from(format!("basic/scenes/{scene}.json"));
    items.push(Item {
        key: "profile",
        label: "Profile and scene".into(),
        ok: !made_profile && !made_scene,
        detail: match (made_profile, made_scene) {
            (false, false) => format!("profile \"{profile}\", scenes \"{scene}\""),
            (true, true) => "none yet: makes a \"laptrace\" profile and a scene that captures the screen".into(),
            (true, false) => "no profile yet: makes a \"laptrace\" profile".into(),
            (false, true) => "no scenes yet: makes a scene that captures the screen".into(),
        },
    });

    // WebSocket server.
    let ws_rel = PathBuf::from(WS_REL);
    let ws_old = read(dir, &ws_rel);
    let ws_old_v: Value = ws_old.as_deref().and_then(|t| serde_json::from_str(t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let obs_pw = ws_old_v["server_password"].as_str().filter(|p| !p.is_empty() && ws_old_v["auth_required"].as_bool() != Some(false)).map(str::to_string);
    let port = ws_old_v["server_port"].as_u64().filter(|p| (1..=65535).contains(p)).map_or(DEFAULT_PORT, |p| p as u16);
    let password = obs_pw.clone().or_else(|| w.password.clone().filter(|p| !p.is_empty())).unwrap_or_else(new_password);
    let mut ws_new = ws_old_v.clone();
    for (k, v) in [("server_enabled", json!(true)), ("server_port", json!(port)), ("auth_required", json!(true)), ("server_password", json!(password)), ("first_load", json!(false))] {
        ws_new[k] = v;
    }
    let ws_ok = ws_new == ws_old_v;
    if !ws_ok {
        edits.insert(ws_rel, (ws_old, serde_json::to_string_pretty(&ws_new).unwrap_or_default()));
    }
    // OBS 28/29 (websocket 5.0–5.2) kept it in global.ini.
    let mut global = Ini::parse(global_txt.as_deref().unwrap_or(""));
    let mut legacy_ok = true;
    if obs_version.is_some_and(|v| v < (30, 0)) {
        for (k, v) in [("FirstLoad", "false"), ("ServerEnabled", "true"), ("ServerPort", &port.to_string()), ("AuthRequired", "true"), ("ServerPassword", &password)] {
            if global.get("OBSWebSocket", k) != Some(v) {
                global.set("OBSWebSocket", k, v);
                legacy_ok = false;
            }
        }
    }
    let laptrace_has = w.password.as_deref() == Some(password.as_str());
    items.push(Item {
        key: "websocket",
        label: "WebSocket server".into(),
        ok: ws_ok && legacy_ok && laptrace_has,
        detail: if ws_ok && legacy_ok && laptrace_has {
            format!("on, port {port}, laptrace has the password")
        } else if obs_pw.is_some() && ws_old_v["server_enabled"] == json!(true) {
            format!("on, port {port}: laptrace takes OBS's password")
        } else {
            format!("turns it on, port {port}, with a password laptrace keeps")
        },
    });

    // Recording folder, format and splitting, in the active profile.
    let basic_rel = PathBuf::from(format!("basic/profiles/{profile}/basic.ini"));
    let basic_old = read(dir, &basic_rel);
    let mut basic = Ini::parse(basic_old.as_deref().unwrap_or(""));
    if made_profile || basic_old.is_none() {
        basic.set("General", "Name", if made_profile { NEW_NAME } else { &profile });
        basic.set("Output", "Mode", "Simple");
        basic.set("SimpleOutput", "RecQuality", "Small");
        // Canvas and output the same size (OBS's own default is a 720p output).
        for (k, v) in [("BaseCX", DEFAULT_CANVAS.0), ("BaseCY", DEFAULT_CANVAS.1), ("OutputCX", DEFAULT_CANVAS.0), ("OutputCY", DEFAULT_CANVAS.1)] {
            basic.set("Video", k, &v.to_string());
        }
    }
    // Frame rate: FPSType 0 is OBS's "common values" list, FPSCommon the pick.
    let fps = w.fps.to_string();
    let mut fps_ok = true;
    for (k, v) in [("FPSType", "0"), ("FPSCommon", fps.as_str())] {
        if basic.get("Video", k) != Some(v) {
            basic.set("Video", k, v);
            fps_ok = false;
        }
    }
    let size = |k: &str| basic.get("Video", k).and_then(|v| v.parse::<u32>().ok()).filter(|v| *v > 0);
    let canvas = size("BaseCX").zip(size("BaseCY")).unwrap_or(DEFAULT_CANVAS);
    // The microphone: a new scene gets a muted one; an existing scene's
    // microphone sources are muted unless laptrace records the microphone.
    let mut mic_item = None;
    if made_scene {
        edits.insert(scene_rel, (None, new_scene_collection(inst.layout, canvas, w.record_mic)));
    } else if !w.record_mic {
        if let Some(old) = read(dir, &scene_rel) {
            let new = mute_mics(&old);
            mic_item = Some(new.is_none());
            if let Some(new) = new {
                edits.insert(scene_rel, (Some(old), new));
            }
        }
    }
    if let Some(ok) = mic_item {
        items.push(Item { key: "mic", label: "Microphone".into(), ok, detail: if ok { "muted".into() } else { "unmutes → muted (Settings → Video: Record microphone)".into() } });
    }
    let rec_dir = if inst.layout == Layout::Windows { w.rec_dir.replace('\\', "/") } else { w.rec_dir.clone() };
    let mode_adv = basic.get("Output", "Mode") == Some("Advanced");
    let cur_dir = if mode_adv { basic.get("AdvOut", "RecFilePath") } else { basic.get("SimpleOutput", "FilePath") }.unwrap_or("").to_string();
    let cur_fmt = if mode_adv { basic.get("AdvOut", "RecFormat2") } else { basic.get("SimpleOutput", "RecFormat2") }.unwrap_or("").to_string();
    let mut folder_ok = true;
    let mut format_ok = true;
    for (sec, key) in [("SimpleOutput", "FilePath"), ("AdvOut", "RecFilePath")] {
        if basic.get(sec, key) != Some(&rec_dir) {
            basic.set(sec, key, &rec_dir);
            folder_ok = false;
        }
    }
    for sec in ["SimpleOutput", "AdvOut"] {
        if basic.get(sec, "RecFormat2") != Some(format) {
            basic.set(sec, "RecFormat2", format);
            format_ok = false;
        }
        // OBS before 30 reads RecFormat.
        if obs_version.is_some_and(|v| v < (30, 0)) && basic.get(sec, "RecFormat") != Some("mkv") {
            basic.set(sec, "RecFormat", "mkv");
            format_ok = false;
        }
    }
    let split_ok = basic.get("AdvOut", "RecSplitFile").is_none_or(|v| v != "true");
    if !split_ok {
        basic.set("AdvOut", "RecSplitFile", "false");
    }
    items.push(Item {
        key: "folder",
        label: "Recording folder".into(),
        ok: folder_ok,
        detail: if folder_ok || cur_dir.is_empty() { rec_dir.clone() } else { format!("{cur_dir} → {rec_dir}") },
    });
    items.push(Item {
        key: "format",
        label: "Recording format".into(),
        ok: format_ok,
        detail: if format_ok { format_label.to_string() } else if cur_fmt.is_empty() { format!("→ {format_label} (seeks well, survives a crash)") } else { format!("{cur_fmt} → {format_label} (seeks well, survives a crash)") },
    });
    items.push(Item { key: "fps", label: "Frame rate".into(), ok: fps_ok, detail: if fps_ok { format!("{} fps", w.fps) } else { format!("→ {} fps", w.fps) } });
    items.push(Item { key: "split", label: "File splitting".into(), ok: split_ok, detail: if split_ok { "off".into() } else { "on → off (laptrace times one start per file)".into() } });

    let mut put = |rel: PathBuf, old: Option<String>, new: String| {
        if old.as_deref() != Some(new.as_str()) {
            edits.insert(rel, (old, new));
        }
    };
    put(basic_rel, basic_old, basic.render());
    if ptr_rel == global_rel {
        // The pointer and the legacy websocket share global.ini.
        let mut merged = ptr.clone();
        if obs_version.is_some_and(|v| v < (30, 0)) {
            for k in ["FirstLoad", "ServerEnabled", "ServerPort", "AuthRequired", "ServerPassword"] {
                if let Some(v) = global.get("OBSWebSocket", k) {
                    merged.set("OBSWebSocket", k, v);
                }
            }
        }
        put(global_rel, global_txt, merged.render());
    } else {
        put(ptr_rel, ptr_old, ptr.render());
        if !legacy_ok {
            put(global_rel, global_txt, global.render());
        }
    }
    Plan { items, edits, port, password, obs_version }
}

/// Write a plan's edits: back up each existing file first, then write it
/// (through a temporary file, renamed into place). Returns the backup folder
/// when anything was backed up.
pub fn apply(dir: &Path, p: &Plan, stamp: &str) -> std::io::Result<Option<PathBuf>> {
    let backup = dir.join(BACKUP_DIR).join(stamp);
    let mut backed = false;
    for (rel, (old, new)) in &p.edits {
        let target = dir.join(rel);
        if old.is_some() && target.is_file() {
            let b = backup.join(rel);
            std::fs::create_dir_all(b.parent().unwrap_or(&backup))?;
            std::fs::copy(&target, &b)?;
            backed = true;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = target.with_extension("laptrace-tmp");
        std::fs::write(&tmp, new)?;
        std::fs::rename(&tmp, &target)?;
    }
    Ok(backed.then_some(backup))
}

fn stamp() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    match platform::local_time(now) {
        Some(t) => format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t.year, t.month, t.day, t.hour, t.min, t.sec),
        None => now.to_string(),
    }
}

// ------------------------------------------------------------------ obs-websocket

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn next_json(ws: &mut Ws) -> Result<Value, String> {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.map_err(|_| "OBS did not answer".to_string())? {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).map_err(|e| e.to_string()),
            Some(Ok(Message::Close(_))) | None => return Err("OBS closed the connection".into()),
            Some(Ok(_)) => continue,
            Some(Err(e)) => return Err(e.to_string()),
        }
    }
}

async fn send(ws: &mut Ws, v: Value) -> Result<(), String> {
    ws.send(Message::Text(v.to_string().into())).await.map_err(|e| e.to_string())
}

/// Connect and identify (no events). Returns the socket and the websocket version.
async fn connect(url: &str, password: Option<&str>) -> Result<(Ws, String), String> {
    if url.is_empty() {
        return Err("no OBS address set".into());
    }
    let (mut ws, _) = tokio::time::timeout(Duration::from_secs(5), tokio_tungstenite::connect_async(url))
        .await
        .map_err(|_| "OBS did not answer".to_string())?
        .map_err(|e| if e.to_string().contains("refused") { "OBS is not running, or its WebSocket server is off".to_string() } else { format!("OBS not reachable ({e})") })?;
    let hello = next_json(&mut ws).await?;
    let mut identify = json!({ "rpcVersion": 1, "eventSubscriptions": 0 });
    if let Some(auth) = hello["d"].get("authentication") {
        let pw = password.filter(|p| !p.is_empty()).ok_or("OBS wants a password")?;
        identify["authentication"] = json!(video::obs_auth(pw, auth["salt"].as_str().unwrap_or(""), auth["challenge"].as_str().unwrap_or("")));
    }
    send(&mut ws, json!({ "op": 1, "d": identify })).await?;
    if next_json(&mut ws).await?["op"] != 2 {
        return Err("OBS refused the connection (wrong password?)".into());
    }
    Ok((ws, hello["d"]["obsWebSocketVersion"].as_str().unwrap_or("").to_string()))
}

/// One request; Ok(responseData) or Err(OBS's comment).
async fn call(ws: &mut Ws, kind: &str, data: Value) -> Result<Value, String> {
    let id = format!("laptrace-{kind}");
    send(ws, json!({ "op": 6, "d": { "requestType": kind, "requestId": id, "requestData": data } })).await?;
    loop {
        let v = next_json(ws).await?;
        if v["op"] == 7 && v["d"]["requestId"] == id.as_str() {
            let st = &v["d"]["requestStatus"];
            return if st["result"] == true { Ok(v["d"]["responseData"].clone()) } else { Err(st["comment"].as_str().unwrap_or("refused").to_string()) };
        }
    }
}

/// "32.2.2" → (32, 2).
fn semver(v: &str) -> Option<(u32, u32)> {
    let mut it = v.split('.').map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next().flatten().unwrap_or(0)))
}

/// Input kinds that capture a whole screen.
fn is_screen_kind(kind: &str) -> bool {
    ["screen_capture", "monitor_capture", "display_capture", "pipewire-screen-capture", "xshm_input"].iter().any(|k| kind.contains(k))
}

/// The SetSceneItemTransform data that fits an item to the canvas, for an
/// item whose bounds type is none; None for one that already has bounds.
fn fit_transform(scene: &str, item_id: i64, transform: &Value, canvas: (f64, f64)) -> Option<Value> {
    if transform["boundsType"].as_str().is_some_and(|b| b != "OBS_BOUNDS_NONE") {
        return None;
    }
    Some(json!({ "sceneName": scene, "sceneItemId": item_id, "sceneItemTransform": {
        "boundsType": "OBS_BOUNDS_SCALE_INNER", "boundsWidth": canvas.0, "boundsHeight": canvas.1,
        "boundsAlignment": 0, "alignment": 5, "positionX": 0.0, "positionY": 0.0 } }))
}

/// Fit the screen capture items of the current program scene to the canvas.
/// None when OBS would not tell; else how many items were changed.
async fn fit_screen_captures(ws: &mut Ws) -> Option<usize> {
    let scene = call(ws, "GetCurrentProgramScene", json!({})).await.ok()?;
    let scene = scene["currentProgramSceneName"].as_str().or(scene["sceneName"].as_str())?.to_string();
    let video = call(ws, "GetVideoSettings", json!({})).await.ok()?;
    let canvas = (video["baseWidth"].as_f64()?, video["baseHeight"].as_f64()?);
    let items = call(ws, "GetSceneItemList", json!({ "sceneName": scene })).await.ok()?;
    let mut n = 0;
    for it in items["sceneItems"].as_array()? {
        if !it["inputKind"].as_str().is_some_and(is_screen_kind) {
            continue;
        }
        let Some(id) = it["sceneItemId"].as_i64() else { continue };
        let Ok(t) = call(ws, "GetSceneItemTransform", json!({ "sceneName": scene, "sceneItemId": id })).await else { continue };
        if let Some(req) = fit_transform(&scene, id, &t["sceneItemTransform"], canvas) {
            if call(ws, "SetSceneItemTransform", req).await.is_ok() {
                n += 1;
            }
        }
    }
    Some(n)
}

/// Set folder, format and splitting in the running OBS. Returns what was done.
pub async fn apply_live(url: &str, password: Option<&str>, rec_dir: &str, record_mic: bool) -> Result<Vec<String>, String> {
    let (mut ws, _) = connect(url, password).await?;
    let ver = call(&mut ws, "GetVersion", json!({})).await?;
    let obs_version = ver["obsVersion"].as_str().and_then(semver);
    let (format, label) = format_for(obs_version);
    let mut done = Vec::new();
    // SetRecordDirectory (websocket 5.3+) applies to the current mode; the
    // profile parameters cover both modes and older OBS.
    let _ = call(&mut ws, "SetRecordDirectory", json!({ "recordDirectory": rec_dir })).await;
    for (cat, name, value) in [
        ("SimpleOutput", "FilePath", rec_dir),
        ("AdvOut", "RecFilePath", rec_dir),
        ("SimpleOutput", "RecFormat2", format),
        ("AdvOut", "RecFormat2", format),
        ("AdvOut", "RecSplitFile", "false"),
    ] {
        call(&mut ws, "SetProfileParameter", json!({ "parameterCategory": cat, "parameterName": name, "parameterValue": value })).await?;
    }
    done.push(format!("Recording folder: {rec_dir}"));
    done.push(format!("Recording format: {label}"));
    done.push("File splitting: off".into());
    // Microphones off unless laptrace records them.
    if !record_mic {
        if let Ok(list) = call(&mut ws, "GetInputList", json!({})).await {
            let mut n = 0;
            for r in video::mic_mute_requests(&list["inputs"], false, "x") {
                let d = r["d"]["requestData"].clone();
                if call(&mut ws, "SetInputMute", d).await.is_ok() {
                    n += 1;
                }
            }
            if n > 0 {
                done.push(format!("Microphone: muted ({n})"));
            }
        }
    }
    // A screen capture without bounds on a canvas smaller than the screen
    // shows only a corner of it: fit it to the canvas.
    if let Some(n) = fit_screen_captures(&mut ws).await {
        if n > 0 {
            done.push(format!("Screen capture: fitted to the canvas ({n})"));
        }
    }
    let _ = ws.close(None).await;
    Ok(done)
}

// ------------------------------------------------------------------ HTTP

type HttpErr = (StatusCode, String);

fn err500<E: std::fmt::Display>(e: E) -> HttpErr {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

fn load_settings(db: &Path) -> Result<video::Settings, HttpErr> {
    let conn = store::open(db).map_err(err500)?;
    video::create_table(&conn).map_err(err500)?;
    Ok(video::load(&conn))
}

fn wanted(s: &video::Settings) -> Wanted {
    Wanted { rec_dir: s.dir.clone(), password: s.obs_password.clone(), record_mic: s.record_mic, fps: s.fps }
}

fn may_edit() -> Result<(), HttpErr> {
    if LIVE_SERVER.load(Ordering::Relaxed) || std::env::var_os("LAPTRACE_OBS_DIR").is_some_and(|d| !d.is_empty()) {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, "test server: set LAPTRACE_OBS_DIR to a scratch copy of an OBS folder".into()))
    }
}

#[derive(Serialize)]
struct Found {
    layout: Layout,
    dir: String,
    exists: bool,
    /// "32.2" from OBS's last start, when known.
    obs_version: Option<String>,
    items: Vec<Item>,
}

fn survey(s: &video::Settings) -> Vec<Found> {
    installs()
        .into_iter()
        .map(|i| {
            let p = plan(&i, &wanted(s), || "(new)".into());
            Found { layout: i.layout, dir: i.dir.to_string_lossy().into_owned(), exists: i.dir.is_dir(), obs_version: p.obs_version.map(|(a, b)| format!("{a}.{b}")), items: p.items }
        })
        .collect()
}

/// GET /api/obs/setup: where OBS is, whether it runs, and the checklist.
pub async fn status_http(State(app): State<crate::Shared>) -> Result<Json<Value>, HttpErr> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let s = load_settings(&db)?;
        Ok(Json(json!({ "running": obs_running(), "installs": survey(&s), "rec_dir": s.dir, "obs_url": s.obs_url, "has_password": s.obs_password.as_ref().is_some_and(|p| !p.is_empty()) })))
    })
    .await
    .map_err(err500)?
}

/// POST /api/obs/setup: edit OBS's files (OBS closed), store port and
/// password in laptrace's video settings.
pub async fn setup_http(State(app): State<crate::Shared>) -> Result<Json<Value>, HttpErr> {
    may_edit()?;
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        if obs_running() {
            return Err((StatusCode::CONFLICT, "OBS is running. Close it and press again, or use Apply through OBS.".to_string()));
        }
        let conn = store::open(&db).map_err(err500)?;
        video::create_table(&conn).map_err(err500)?;
        let mut s = video::load(&conn);
        let stamp = stamp();
        let mut changed = Vec::new();
        let mut backups = Vec::new();
        let mut pw: Option<String> = None;
        let mut port = DEFAULT_PORT;
        for inst in installs() {
            // Every install gets the same password.
            let w = Wanted { rec_dir: s.dir.clone(), password: pw.clone().or(s.obs_password.clone()), record_mic: s.record_mic, fps: s.fps };
            let p = plan(&inst, &w, random_password);
            if let Some(b) = apply(&inst.dir, &p, &stamp).map_err(err500)? {
                backups.push(b.to_string_lossy().into_owned());
            }
            changed.extend(p.edits.keys().map(|k| inst.dir.join(k).to_string_lossy().into_owned()));
            pw.get_or_insert(p.password.clone());
            port = p.port;
        }
        if !s.dir.is_empty() {
            let _ = std::fs::create_dir_all(&s.dir);
        }
        let url = format!("ws://localhost:{port}");
        if s.obs_password != pw || s.obs_url != url {
            s.obs_password = pw;
            s.obs_url = url;
            video::save(&conn, &s).map_err(err500)?;
        }
        Ok(Json(json!({ "changed": changed, "backups": backups, "installs": survey(&s) })))
    })
    .await
    .map_err(err500)?
}

/// POST /api/obs/setup/live: OBS is running and reachable; set what can be
/// set over obs-websocket.
pub async fn live_http(State(app): State<crate::Shared>) -> Result<Json<Value>, HttpErr> {
    may_edit()?;
    let db = app.db_path.clone();
    let s = tokio::task::spawn_blocking(move || load_settings(&db)).await.map_err(err500)??;
    let done = apply_live(&s.obs_url, s.obs_password.as_deref(), &s.dir, s.record_mic).await.map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    if !s.dir.is_empty() {
        let _ = std::fs::create_dir_all(&s.dir);
    }
    Ok(Json(json!({ "done": done })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct TestReq {
    /// Try this address/password instead of the stored ones (not saved).
    pub url: Option<String>,
    pub password: Option<String>,
}

/// POST /api/obs/test: connect once with the stored (or given) address and password.
pub async fn test_http(State(app): State<crate::Shared>, body: Option<Json<TestReq>>) -> Result<Json<Value>, HttpErr> {
    let t = body.map(|b| b.0).unwrap_or_default();
    let db = app.db_path.clone();
    let s = tokio::task::spawn_blocking(move || load_settings(&db)).await.map_err(err500)??;
    let url = t.url.filter(|u| !u.is_empty()).unwrap_or(s.obs_url);
    let pw = t.password.filter(|p| !p.is_empty()).or(s.obs_password);
    Ok(Json(match connect(&url, pw.as_deref()).await {
        Ok((mut ws, wsv)) => {
            let ver = call(&mut ws, "GetVersion", json!({})).await.ok();
            let _ = ws.close(None).await;
            json!({ "ok": true, "obs_version": ver.and_then(|v| v["obsVersion"].as_str().map(String::from)), "websocket_version": wsv })
        }
        Err(e) => json!({ "ok": false, "error": e }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("laptrace-obssetup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn get(dir: &Path, rel: &str) -> String {
        std::fs::read_to_string(dir.join(rel)).unwrap()
    }

    /// OBS 32.2.2 after its first start: user.ini points at "Untitled".
    fn obs32_tree(dir: &Path) {
        put(dir, "global.ini", "[General]\nPre19Defaults=false\nPre21Defaults=false\n");
        put(dir, "user.ini", "[General]\nPre19Defaults=false\nLastVersion=537001986\n\n[Basic]\nProfile=Untitled\nProfileDir=Untitled\nSceneCollection=Untitled\nSceneCollectionFile=Untitled\n");
        put(dir, "basic/profiles/Untitled/basic.ini", "[General]\nName=Untitled\n\n[Output]\nMode=Simple\n\n[SimpleOutput]\nFilePath=/somewhere/else\nRecFormat2=mkv\n\n[Video]\nBaseCX=2560\n");
        put(dir, "basic/scenes/Untitled.json", "{\"name\":\"Untitled\",\"sources\":[]}");
        put(dir, WS_REL, "{\"alerts_enabled\":false,\"auth_required\":true,\"first_load\":true,\"server_enabled\":false,\"server_password\":\"\",\"server_port\":4455}");
    }

    fn by_key<'a>(p: &'a Plan, k: &str) -> &'a Item {
        p.items.iter().find(|i| i.key == k).unwrap()
    }

    #[test]
    fn candidate_folders_per_os() {
        let home = Path::new("/h/u");
        let linux = candidates(false, Some(home), None, None);
        assert_eq!(linux, vec![Install { layout: Layout::Linux, dir: home.join(".config/obs-studio") }, Install { layout: Layout::Flatpak, dir: home.join(".var/app/com.obsproject.Studio/config/obs-studio") }]);
        let xdg = candidates(false, Some(home), Some(Path::new("/x")), None);
        assert_eq!(xdg[0].dir, PathBuf::from("/x/obs-studio"));
        let win = candidates(true, Some(Path::new("C:/Profiles/u")), None, Some(Path::new("C:/Profiles/u/AppData/Roaming")));
        assert_eq!(win, vec![Install { layout: Layout::Windows, dir: PathBuf::from("C:/Profiles/u/AppData/Roaming/obs-studio") }]);
        assert_eq!(candidates(true, Some(Path::new("C:/Profiles/u")), None, None)[0].dir, PathBuf::from("C:/Profiles/u/AppData/Roaming/obs-studio"));
    }

    #[test]
    fn recognises_obs_processes() {
        assert!(is_obs("obs") && is_obs("obs64.exe") && is_obs("OBS64.EXE"));
        assert!(!is_obs("obsidian") && !is_obs("laptrace-server") && !is_obs(""));
    }

    #[test]
    fn versions_pick_the_format() {
        assert_eq!(parse_version("537001986"), Some((32, 2)));
        assert_eq!(parse_version("x"), None);
        assert_eq!(format_for(Some((32, 2))).0, "hybrid_mp4");
        assert_eq!(format_for(Some((30, 1))).0, "fragmented_mp4");
        assert_eq!(format_for(Some((29, 1))).0, "mkv");
        assert_eq!(format_for(None).0, "hybrid_mp4");
        assert_eq!(semver("32.2.2"), Some((32, 2)));
    }

    #[test]
    fn ini_edits_keep_everything_else() {
        let mut i = Ini::parse("\u{feff}; c\r\n[A]\r\nx=1\r\n\r\n[B]\r\ny=2\r\n");
        i.set("A", "x", "3");
        i.set("A", "z", "4");
        i.set("C", "w", "5");
        assert_eq!(i.render(), "\u{feff}; c\r\n[A]\r\nx=3\r\nz=4\r\n\r\n[B]\r\ny=2\r\n\r\n[C]\r\nw=5\r\n");
        assert_eq!(i.get("B", "y"), Some("2"));
        assert_eq!(i.get("B", "x"), None);
        assert_eq!(Ini::parse("[S]\nk=a=b\n").get("S", "k"), Some("a=b"));
    }

    #[test]
    fn linux_tree_is_configured_backed_up_and_idempotent() {
        let dir = tmp("linux");
        obs32_tree(&dir);
        let inst = Install { layout: Layout::Linux, dir: dir.clone() };
        let w = Wanted { rec_dir: "/v/Videos".into(), password: None, record_mic: false, fps: 60 };
        let p = plan(&inst, &w, || "NEWPW".into());
        assert!(by_key(&p, "profile").ok);
        assert!(!by_key(&p, "websocket").ok && !by_key(&p, "folder").ok && !by_key(&p, "format").ok);
        assert_eq!(p.password, "NEWPW");
        let backup = apply(&dir, &p, "t1").unwrap().expect("backed up");
        // Backups hold the old files, under their own paths.
        assert!(get(&backup, "basic/profiles/Untitled/basic.ini").contains("FilePath=/somewhere/else"));
        assert!(get(&backup, WS_REL).contains("\"server_enabled\":false"));
        let basic = Ini::parse(&get(&dir, "basic/profiles/Untitled/basic.ini"));
        assert_eq!(basic.get("SimpleOutput", "FilePath"), Some("/v/Videos"));
        assert_eq!(basic.get("AdvOut", "RecFilePath"), Some("/v/Videos"));
        assert_eq!(basic.get("SimpleOutput", "RecFormat2"), Some("hybrid_mp4"));
        assert_eq!(basic.get("Video", "BaseCX"), Some("2560"), "the rest is kept");
        let ws: Value = serde_json::from_str(&get(&dir, WS_REL)).unwrap();
        assert_eq!((ws["server_enabled"].as_bool(), ws["auth_required"].as_bool(), ws["first_load"].as_bool()), (Some(true), Some(true), Some(false)));
        assert_eq!(ws["server_password"], "NEWPW");
        assert_eq!(ws["server_port"], 4455);
        assert!(!p.edits.contains_key(Path::new("user.ini")), "pointer already right");

        // Second press with laptrace holding the password: nothing to do.
        let w2 = Wanted { password: Some("NEWPW".into()), ..w };
        let p2 = plan(&inst, &w2, || panic!("no new password"));
        assert!(p2.edits.is_empty(), "{:?}", p2.edits.keys());
        assert!(p2.items.iter().all(|i| i.ok), "{:?}", p2.items);
        assert_eq!(apply(&dir, &p2, "t2").unwrap(), None);
        assert!(!dir.join(BACKUP_DIR).join("t2").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keeps_obs_password_and_port() {
        let dir = tmp("pw");
        obs32_tree(&dir);
        put(&dir, WS_REL, "{\"auth_required\":true,\"first_load\":false,\"server_enabled\":true,\"server_password\":\"obsown\",\"server_port\":4466}");
        let p = plan(&Install { layout: Layout::Linux, dir: dir.clone() }, &Wanted { rec_dir: "/v".into(), password: Some("old".into()), record_mic: false, fps: 60 }, || panic!());
        assert_eq!((p.password.as_str(), p.port), ("obsown", 4466));
        assert!(!p.edits.contains_key(Path::new(WS_REL)), "OBS's websocket config already right");
        assert!(!by_key(&p, "websocket").ok, "laptrace does not have it yet");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn advanced_mode_splitting_is_turned_off() {
        let dir = tmp("adv");
        obs32_tree(&dir);
        put(&dir, "basic/profiles/Untitled/basic.ini", "[Output]\nMode=Advanced\n\n[AdvOut]\nRecFilePath=/old\nRecFormat2=mp4\nRecSplitFile=true\n");
        let inst = Install { layout: Layout::Linux, dir: dir.clone() };
        let p = plan(&inst, &Wanted { rec_dir: "/v".into(), password: None, record_mic: false, fps: 60 }, || "pw".into());
        assert!(!by_key(&p, "split").ok);
        assert_eq!(by_key(&p, "folder").detail, "/old → /v");
        apply(&dir, &p, "t").unwrap();
        let basic = Ini::parse(&get(&dir, "basic/profiles/Untitled/basic.ini"));
        assert_eq!(basic.get("AdvOut", "RecSplitFile"), Some("false"));
        assert_eq!(basic.get("AdvOut", "RecFormat2"), Some("hybrid_mp4"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn never_started_flatpak_gets_a_profile_and_scene() {
        let dir = tmp("flatpak").join(FLATPAK_REL);
        let inst = Install { layout: Layout::Flatpak, dir: dir.clone() };
        let p = plan(&inst, &Wanted { rec_dir: "/v/Videos".into(), password: Some("lp".into()), record_mic: false, fps: 60 }, || panic!());
        assert!(!by_key(&p, "profile").ok);
        assert_eq!(apply(&dir, &p, "t").unwrap(), None, "nothing existed to back up");
        let g = Ini::parse(&get(&dir, "global.ini"));
        assert_eq!(g.get("Basic", "ProfileDir"), Some("laptrace"));
        assert_eq!(g.get("Basic", "SceneCollectionFile"), Some("laptrace"));
        let basic = Ini::parse(&get(&dir, "basic/profiles/laptrace/basic.ini"));
        assert_eq!((basic.get("General", "Name"), basic.get("Output", "Mode")), (Some("laptrace"), Some("Simple")));
        let sc: Value = serde_json::from_str(&get(&dir, "basic/scenes/laptrace.json")).unwrap();
        assert_eq!(sc["sources"][1]["id"], "pipewire-screen-capture-source");
        assert_eq!(sc["current_scene"], "laptrace");
        let item = &sc["sources"][0]["settings"]["items"][0];
        assert_eq!((item["bounds_type"].as_i64(), item["align"].as_i64()), (Some(2), Some(5)), "fits the canvas");
        assert_eq!((item["bounds"]["x"].as_f64(), item["bounds"]["y"].as_f64()), (Some(1920.0), Some(1080.0)));
        assert_eq!((sc["sources"][2]["name"].as_str(), sc["sources"][2]["muted"].as_bool()), (Some("Mic/Aux"), Some(true)));
        assert_eq!((basic.get("Video", "FPSType"), basic.get("Video", "FPSCommon")), (Some("0"), Some("60")));
        assert_eq!((basic.get("Video", "OutputCX"), basic.get("Video", "OutputCY")), (Some("1920"), Some("1080")));
        let ws: Value = serde_json::from_str(&get(&dir, WS_REL)).unwrap();
        assert_eq!(ws["server_password"], "lp");
        let again = plan(&inst, &Wanted { rec_dir: "/v/Videos".into(), password: Some("lp".into()), record_mic: false, fps: 60 }, || panic!());
        assert!(again.edits.is_empty(), "{:?}", again.edits.keys());
        std::fs::remove_dir_all(dir.ancestors().nth(5).unwrap()).unwrap();
    }

    #[test]
    fn windows_tree_old_obs() {
        // OBS 29.1 on Windows: global.ini holds the pointer and the websocket.
        let dir = tmp("windows").join("obs-studio");
        put(&dir, "global.ini", "\u{feff}[General]\r\nLastVersion=486604800\r\n\r\n[Basic]\r\nProfile=Untitled\r\nProfileDir=Untitled\r\nSceneCollection=Untitled\r\nSceneCollectionFile=Untitled\r\n");
        put(&dir, "basic/profiles/Untitled/basic.ini", "\u{feff}[General]\r\nName=Untitled\r\n\r\n[SimpleOutput]\r\nFilePath=C:/Profiles/u/Videos\r\nRecFormat=mp4\r\n");
        put(&dir, "basic/scenes/Untitled.json", "{}");
        let inst = Install { layout: Layout::Windows, dir: dir.clone() };
        let w = Wanted { rec_dir: "D:\\Rec".into(), password: None, record_mic: false, fps: 60 };
        let p = plan(&inst, &w, || "pw".into());
        assert_eq!(p.obs_version, Some((29, 1)));
        apply(&dir, &p, "t").unwrap();
        let g = get(&dir, "global.ini");
        assert!(g.starts_with('\u{feff}') && g.contains("\r\n"), "BOM and CRLF kept");
        let g = Ini::parse(&g);
        assert_eq!(g.get("OBSWebSocket", "ServerEnabled"), Some("true"));
        assert_eq!(g.get("OBSWebSocket", "ServerPassword"), Some("pw"));
        assert_eq!(g.get("Basic", "ProfileDir"), Some("Untitled"));
        let basic = Ini::parse(&get(&dir, "basic/profiles/Untitled/basic.ini"));
        assert_eq!(basic.get("SimpleOutput", "FilePath"), Some("D:/Rec"));
        assert_eq!(basic.get("SimpleOutput", "RecFormat"), Some("mkv"));
        assert!(dir.join(BACKUP_DIR).join("t/global.ini").is_file());
        let again = plan(&inst, &Wanted { password: Some("pw".into()), ..w }, || panic!());
        assert!(again.edits.is_empty(), "{:?}", again.edits.keys());
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn windows_new_scene_uses_display_capture() {
        let v: Value = serde_json::from_str(&new_scene_collection(Layout::Windows, (1920, 1080), false)).unwrap();
        assert_eq!(v["sources"][1]["id"], "monitor_capture");
    }

    #[test]
    fn existing_scene_microphones_get_muted() {
        let dir = tmp("mic").join("obs-studio");
        put(&dir, "global.ini", "[Basic]\nProfile=P\nProfileDir=P\nSceneCollection=S\nSceneCollectionFile=S\n");
        put(&dir, "basic/profiles/P/basic.ini", "[General]\nName=P\n");
        put(&dir, "basic/scenes/S.json", r#"{"sources":[{"id":"alsa_input_capture","name":"Mic/Aux","muted":false},{"id":"pulse_output_capture","name":"Desktop Audio","muted":false}]}"#);
        let inst = Install { layout: Layout::Linux, dir: dir.clone() };
        let w = Wanted { rec_dir: "/v".into(), password: Some("p".into()), record_mic: false, fps: 60 };
        let p = plan(&inst, &w, || "pw".into());
        assert!(!by_key(&p, "mic").ok);
        apply(&dir, &p, "t").unwrap();
        let sc: Value = serde_json::from_str(&get(&dir, "basic/scenes/S.json")).unwrap();
        assert_eq!((sc["sources"][0]["muted"].as_bool(), sc["sources"][1]["muted"].as_bool()), (Some(true), Some(false)));
        assert!(plan(&inst, &Wanted { password: Some("pw".into()), ..w.clone() }, || panic!()).edits.is_empty());
        // Recording the microphone: the scene is left alone.
        put(&dir, "basic/scenes/S.json", r#"{"sources":[{"id":"alsa_input_capture","muted":false}]}"#);
        let p = plan(&inst, &Wanted { record_mic: true, password: Some("pw".into()), ..w }, || panic!());
        assert!(!p.edits.contains_key(Path::new("basic/scenes/S.json")));
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn screen_capture_without_bounds_is_fitted() {
        let none = json!({ "boundsType": "OBS_BOUNDS_NONE", "scaleX": 1.0 });
        let r = fit_transform("Scene", 3, &none, (1920.0, 1080.0)).unwrap();
        assert_eq!(r["sceneItemTransform"]["boundsType"], "OBS_BOUNDS_SCALE_INNER");
        assert_eq!((r["sceneItemTransform"]["boundsWidth"].as_f64(), r["sceneItemTransform"]["alignment"].as_i64()), (Some(1920.0), Some(5)));
        assert!(fit_transform("Scene", 3, &json!({ "boundsType": "OBS_BOUNDS_STRETCH" }), (1920.0, 1080.0)).is_none());
        assert!(is_screen_kind("pipewire-screen-capture-source") && is_screen_kind("monitor_capture") && !is_screen_kind("pulse_input_capture"));
    }

    #[test]
    fn passwords_are_random() {
        let (a, b) = (random_password(), random_password());
        assert_eq!(a.len(), 20);
        assert_ne!(a, b);
    }

    /// A fake OBS: the live apply authenticates and sets folder, format, splitting.
    #[tokio::test]
    async fn applies_through_a_fake_obs() {
        use tokio::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (sock, _) = l.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
            let (salt, challenge) = ("c2FsdA==", "Y2hhbGxlbmdl");
            ws.send(Message::Text(json!({"op":0,"d":{"obsWebSocketVersion":"5.6.3","rpcVersion":1,"authentication":{"salt":salt,"challenge":challenge}}}).to_string().into())).await.unwrap();
            let id: Value = match ws.next().await.unwrap().unwrap() { Message::Text(t) => serde_json::from_str(&t).unwrap(), m => panic!("{m:?}") };
            assert_eq!(id["d"]["authentication"], video::obs_auth("pw", salt, challenge));
            ws.send(Message::Text(json!({"op":2,"d":{"negotiatedRpcVersion":1}}).to_string().into())).await.unwrap();
            let mut params = Vec::new();
            let (mut muted, mut fitted) = (Vec::new(), Vec::<Value>::new());
            while let Some(Ok(Message::Text(t))) = ws.next().await {
                let v: Value = serde_json::from_str(&t).unwrap();
                let d = &v["d"];
                let data = match d["requestType"].as_str().unwrap() {
                    "GetVersion" => json!({"obsVersion":"30.1.2"}),
                    "GetInputList" => json!({"inputs":[{"inputName":"Mic","inputKind":"pulse_input_capture"},{"inputName":"Desktop","inputKind":"pulse_output_capture"}]}),
                    "SetInputMute" => { muted.push((d["requestData"]["inputName"].as_str().unwrap().to_string(), d["requestData"]["inputMuted"].as_bool().unwrap())); json!({}) }
                    "GetCurrentProgramScene" => json!({"currentProgramSceneName":"Scene"}),
                    "GetVideoSettings" => json!({"baseWidth":1920,"baseHeight":1080}),
                    "GetSceneItemList" => json!({"sceneItems":[{"sceneItemId":7,"inputKind":"pipewire-screen-capture-source"},{"sceneItemId":8,"inputKind":"image_source"}]}),
                    "GetSceneItemTransform" => json!({"sceneItemTransform":{"boundsType":"OBS_BOUNDS_NONE"}}),
                    "SetSceneItemTransform" => { fitted.push(d["requestData"].clone()); json!({}) }
                    "SetProfileParameter" => { params.push((d["requestData"]["parameterName"].as_str().unwrap().to_string(), d["requestData"]["parameterValue"].as_str().unwrap().to_string())); json!({}) }
                    _ => json!({}),
                };
                ws.send(Message::Text(json!({"op":7,"d":{"requestType":d["requestType"],"requestId":d["requestId"],"requestStatus":{"result":true,"code":100},"responseData":data}}).to_string().into())).await.unwrap();
            }
            (params, muted, fitted)
        });
        let done = apply_live(&format!("ws://127.0.0.1:{port}"), Some("pw"), "/v", false).await.unwrap();
        assert_eq!(done.len(), 5, "{done:?}");
        let (params, muted, fitted) = server.await.unwrap();
        assert_eq!(muted, [("Mic".to_string(), true)], "only the microphone");
        assert_eq!((fitted.len(), fitted[0]["sceneItemId"].as_i64(), fitted[0]["sceneItemTransform"]["boundsType"].as_str()), (1, Some(7), Some("OBS_BOUNDS_SCALE_INNER")));
        assert!(params.contains(&("RecFormat2".into(), "fragmented_mp4".into())));
        assert!(params.contains(&("FilePath".into(), "/v".into())));
        assert!(params.contains(&("RecSplitFile".into(), "false".into())));
        let bad = apply_live(&format!("ws://127.0.0.1:{port}"), Some("pw"), "/v", false).await;
        assert!(bad.is_err(), "nothing listening any more");
    }
}
