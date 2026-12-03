//! AC EVO content browser (#109, phase 1): what cars and tracks EVO has, which
//! are built in and which come from mods, read without touching the game.
//!
//! EVO ships everything in one encrypted 65 GB `content.kspkg`, so the list of
//! built-in content comes from the table the game executable carries (car ids
//! `ks_*` followed by track names), the cars and tracks actually driven come
//! from EVO's own logs and session results, and mods from the places a mod can
//! live outside that package: `Saved Games/ACE/mods` (where the EVO SDK's
//! packed `.kspkg` car mods go), external liveries, and, in case they are used
//! later, the Steam Workshop folder, a `mods` folder or extra `.kspkg` beside
//! the game. See
//! docs/evo-launcher.md. Everything here only reads.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

pub const APP_ID: &str = "3058630";
const EXE: &str = "AssettoCorsaEVO.exe";
const PACKAGE: &str = "content.kspkg";
/// Names in the exe's track table that are menus, not tracks.
const NOT_TRACKS: [&str; 3] = ["Dealership", "Garage", "Startup"];

/// The Steam library's `steamapps` folder that holds AC EVO: LAPTRACE_STEAM_LIBRARY
/// (the same variable deploy.sh reads), else the library Steam lists it in.
pub fn steamapps_dir() -> PathBuf {
    std::env::var_os("LAPTRACE_STEAM_LIBRARY").map(PathBuf::from).unwrap_or_else(|| {
        let app = crate::platform::steam_app_dir("Assetto Corsa EVO");
        app.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default()
    })
}

#[derive(Clone, Debug)]
pub struct Paths {
    /// The game folder (steamapps/common/Assetto Corsa EVO).
    pub install: PathBuf,
    /// EVO's documents folder in the Proton prefix (Saved Games/ACE).
    pub saved: PathBuf,
    /// steamapps/workshop/content/3058630.
    pub workshop: PathBuf,
    /// Steam's own folder (for userdata/*/config/localconfig.vdf).
    pub steam: PathBuf,
}

impl Paths {
    /// Defaults from the Steam library (`steamapps_dir`), each overridable:
    /// LAPTRACE_EVO_DIR, LAPTRACE_EVO_SAVED, LAPTRACE_STEAM_DIR.
    pub fn from_env() -> Paths {
        let install = std::env::var_os("LAPTRACE_EVO_DIR").map(PathBuf::from).unwrap_or_else(|| steamapps_dir().join("common/Assetto Corsa EVO"));
        let steamapps = install.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default();
        let saved = std::env::var_os("LAPTRACE_EVO_SAVED").map(PathBuf::from).unwrap_or_else(|| {
            crate::platform::game_user_dir(steamapps.parent().unwrap_or(Path::new("")), APP_ID, "Saved Games", "ACE")
        });
        let steam = crate::platform::steam_roots().into_iter().next().unwrap_or_default();
        Paths { workshop: steamapps.join("workshop/content").join(APP_ID), install, saved, steam }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// In the game's own content table.
    Builtin,
    /// Found in a mod location.
    Mod,
    /// Seen in a log but in neither: most likely a car inside a packed .kspkg
    /// mod (its contents are encrypted), or one since removed.
    Unknown,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Item {
    /// Folder id inside content/cars or content/tracks, when known.
    pub id: Option<String>,
    pub name: String,
    pub origin: Origin,
    /// Loaded by EVO in a session on this PC (from its logs or results).
    pub driven: bool,
    /// Track layouts seen in session results.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layouts: Vec<String>,
    /// The mod this came from (its folder or file name).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Mod {
    pub name: String,
    /// workshop | package | folder | livery
    pub kind: &'static str,
    pub path: String,
    pub bytes: u64,
    pub cars: Vec<String>,
    pub tracks: Vec<String>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Install {
    pub dir: String,
    pub found: bool,
    pub build_id: Option<String>,
    pub package_bytes: Option<u64>,
    pub saved_dir: String,
    pub saved_found: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct Launch {
    /// What phase 2 would run.
    pub command: String,
    /// Steam's launch options for EVO, as set in the Steam client.
    pub options: Option<String>,
    /// Those options start laptrace-bridge.
    pub bridge: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct Content {
    pub install: Install,
    pub launch: Launch,
    pub cars: Vec<Item>,
    pub tracks: Vec<Item>,
    pub mods: Vec<Mod>,
    /// Mod locations looked at, and whether each exists.
    pub looked_in: Vec<(String, bool)>,
}

// ------------------------------------------------------------------ exe table

/// Printable ASCII runs of at least `min` bytes, like `strings`.
pub fn strings(bytes: &[u8], min: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, &b) in bytes.iter().enumerate() {
        let printable = (0x20..0x7f).contains(&b);
        match (printable, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s >= min {
                    out.push(std::str::from_utf8(&bytes[s..i]).unwrap_or_default());
                }
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        if bytes.len() - s >= min {
            out.push(std::str::from_utf8(&bytes[s..]).unwrap_or_default());
        }
    }
    out
}

fn is_car_id(s: &str) -> bool {
    s.len() > 4 && s.starts_with("ks_") && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_track_name(s: &str) -> bool {
    s.len() >= 3 && s.as_bytes()[0].is_ascii_uppercase() && s.bytes().all(|b| b.is_ascii_alphabetic() || b == b' ')
}

/// The built-in content table: the longest run of consecutive `ks_*` car ids,
/// then the track names that follow it (menu scenes dropped).
pub fn exe_table(strs: &[&str]) -> (Vec<String>, Vec<String>) {
    let (mut best, mut best_len) = (0, 0);
    let mut i = 0;
    while i < strs.len() {
        if is_car_id(strs[i]) {
            let j = (i..strs.len()).find(|&j| !is_car_id(strs[j])).unwrap_or(strs.len());
            if j - i > best_len {
                (best, best_len) = (i, j - i);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    if best_len < 5 {
        return (Vec::new(), Vec::new());
    }
    let cars: Vec<String> = strs[best..best + best_len].iter().map(|s| s.to_string()).collect();
    let tracks = strs[best + best_len..]
        .iter()
        .take_while(|s| is_track_name(s))
        .filter(|s| !NOT_TRACKS.contains(s))
        .map(|s| s.to_string())
        .collect();
    (cars, tracks)
}

// ------------------------------------------------------------------ names

const BRANDS: [(&str, &str); 6] = [
    ("alfa_romeo", "Alfa Romeo"),
    ("mercedes_amg", "Mercedes-AMG"),
    ("ktm_x_bow", "KTM X-Bow"),
    ("bmw", "BMW"),
    ("ktm", "KTM"),
    ("mini", "Mini"),
];
const UPPER: [&str; 35] = [
    "gt", "gtb", "gto", "gta", "gtam", "gti", "rs", "csl", "cs", "nsx", "lms", "lm", "evo", "ii", "iii", "iv", "mr", "hf", "jcs", "sf", "sp3",
    "na", "nd", "fd", "hb", "csr", "sto", "st", "amg", "mx5", "zl1", "ae86", "gr86", "f2004", "mkiv",
];

/// "ks_ferrari_296_gt3" -> "Ferrari 296 GT3".
pub fn car_name(id: &str) -> String {
    let rest = id.strip_prefix("ks_").unwrap_or(id);
    let (brand, model) = BRANDS
        .iter()
        .find(|(k, _)| rest == *k || rest.starts_with(&format!("{k}_")))
        .map(|(k, v)| (v.to_string(), rest[k.len()..].trim_start_matches('_')))
        .unwrap_or_else(|| {
            let (b, m) = rest.split_once('_').unwrap_or((rest, ""));
            (title(b), m)
        });
    let words: Vec<String> = model
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| if UPPER.contains(&w) || (w.len() <= 5 && w.bytes().any(|b| b.is_ascii_digit())) { w.to_uppercase() } else { title(w) })
        .collect();
    if words.is_empty() { brand } else { format!("{brand} {}", words.join(" ")) }
}

fn title(w: &str) -> String {
    let mut c = w.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// "Laguna Seca" -> "laguna_seca", the folder id the logs use.
pub fn track_id(name: &str) -> String {
    name.to_lowercase().replace(' ', "_")
}

// ------------------------------------------------------------------ logs and results

/// Car and track folder ids EVO loaded, from `content\cars\<id>` and
/// `content\tracks\<id>` in its log lines.
pub fn log_ids(text: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let (mut cars, mut tracks) = (BTreeSet::new(), BTreeSet::new());
    for (pat, set) in [("content\\cars\\", &mut cars), ("content\\tracks\\", &mut tracks)] {
        for (at, _) in text.match_indices(pat) {
            let id: String = text[at + pat.len()..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if !id.is_empty() && id != "common_assets" && id != "interns" {
                set.insert(id);
            }
        }
    }
    (cars, tracks)
}

/// From a `*.sessionresults.json`: (track, layout, car names).
pub fn result_combo(json: &str) -> Option<(String, String, Vec<String>)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let track = v.get("track")?.as_str()?.to_string();
    let layout = v.get("layout").and_then(|l| l.as_str()).unwrap_or("").to_string();
    let cars = v
        .get("drivers")
        .and_then(|d| d.as_array())
        .map(|d| d.iter().filter_map(|x| x.get("car_name")?.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    Some((track, layout, cars))
}

/// The LaunchOptions Steam stores for `app` in a localconfig.vdf.
pub fn launch_options(vdf: &str, app: &str) -> Option<String> {
    let start = vdf.find(&format!("\"{app}\""))?;
    let block = &vdf[start..];
    // The app's block ends at its closing brace at the same depth.
    let mut depth = 0i32;
    let mut end = block.len();
    for (i, c) in block.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = i;
                    break;
                }
            }
            _ => {}
        }
    }
    let block = &block[..end];
    let at = block.find("\"LaunchOptions\"")? + "\"LaunchOptions\"".len();
    let rest = block[at..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            '"' => return Some(out),
            c => out.push(c),
        }
    }
    None
}

// ------------------------------------------------------------------ mods

fn dir_size(p: &Path) -> u64 {
    let Ok(md) = std::fs::symlink_metadata(p) else { return 0 };
    if md.is_file() {
        return md.len();
    }
    if !md.is_dir() {
        return 0;
    }
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| dir_size(&e.path())).sum()).unwrap_or(0)
}

/// Car and track ids inside a mod folder: any `cars/<id>` or `tracks/<id>`
/// folder up to four levels down.
pub fn mod_contents(root: &Path) -> (Vec<String>, Vec<String>) {
    let (mut cars, mut tracks) = (BTreeSet::new(), BTreeSet::new());
    fn walk(p: &Path, depth: usize, cars: &mut BTreeSet<String>, tracks: &mut BTreeSet<String>) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            let into = match name.as_str() {
                "cars" => Some(&mut *cars),
                "tracks" => Some(&mut *tracks),
                _ => None,
            };
            if let Some(set) = into {
                for c in std::fs::read_dir(e.path()).into_iter().flatten().flatten() {
                    let id = c.file_name().to_string_lossy().to_string();
                    if c.file_type().map(|t| t.is_dir()).unwrap_or(false) && id != "common_assets" {
                        set.insert(id);
                    }
                }
            } else if depth < 4 {
                walk(&e.path(), depth + 1, cars, tracks);
            }
        }
    }
    walk(root, 0, &mut cars, &mut tracks);
    (cars.into_iter().collect(), tracks.into_iter().collect())
}

fn entries(dir: &Path) -> Vec<std::fs::DirEntry> {
    let mut v: Vec<_> = std::fs::read_dir(dir).map(|rd| rd.flatten().collect()).unwrap_or_default();
    v.sort_by_key(|e| e.file_name());
    v
}

pub fn find_mods(p: &Paths) -> (Vec<Mod>, Vec<(String, bool)>) {
    let mut mods = Vec::new();
    let mut looked = Vec::new();
    let mut folder_mods = |dir: PathBuf, kind: &'static str, mods: &mut Vec<Mod>| {
        looked.push((dir.display().to_string(), dir.is_dir()));
        for e in entries(&dir) {
            let path = e.path();
            let (cars, tracks) = if path.is_dir() { mod_contents(&path) } else { (Vec::new(), Vec::new()) };
            let name = e.file_name().to_string_lossy().to_string();
            // A packed mod (the SDK's output) is one encrypted .kspkg.
            let kind = if path.is_file() && name.to_lowercase().ends_with(".kspkg") { "package" } else { kind };
            mods.push(Mod {
                name,
                kind,
                path: path.display().to_string(),
                bytes: dir_size(&path),
                cars,
                tracks,
            });
        }
    };
    // Where the EVO SDK's packed car mods go (Saved Games/ACE/mods/<name>.kspkg).
    folder_mods(p.saved.join("mods"), "folder", &mut mods);
    folder_mods(p.workshop.clone(), "workshop", &mut mods);
    folder_mods(p.install.join("mods"), "folder", &mut mods);
    folder_mods(p.saved.join("ExternalLiveries"), "livery", &mut mods);
    // Any package beside the game other than its own content.kspkg.
    looked.push((format!("{}/*.kspkg", p.install.display()), p.install.is_dir()));
    for e in entries(&p.install) {
        let name = e.file_name().to_string_lossy().to_string();
        if name.to_lowercase().ends_with(".kspkg") && name != PACKAGE {
            mods.push(Mod { name, kind: "package", path: e.path().display().to_string(), bytes: dir_size(&e.path()), cars: vec![], tracks: vec![] });
        }
    }
    (mods, looked)
}

// ------------------------------------------------------------------ scan

/// The exe table, cached by the exe's size and mtime (it is ~100 MB).
fn cached_table(exe: &Path) -> (Vec<String>, Vec<String>) {
    type Key = (u64, Option<SystemTime>);
    static CACHE: Mutex<Option<(Key, (Vec<String>, Vec<String>))>> = Mutex::new(None);
    let Ok(md) = std::fs::metadata(exe) else { return (Vec::new(), Vec::new()) };
    let key = (md.len(), md.modified().ok());
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((k, t)) = c.as_ref() {
        if *k == key {
            return t.clone();
        }
    }
    let table = std::fs::read(exe).map(|b| exe_table(&strings(&b, 4))).unwrap_or_default();
    *c = Some((key, table.clone()));
    table
}

pub fn build_id(install: &Path) -> Option<String> {
    let acf = install.parent()?.parent()?.join(format!("appmanifest_{APP_ID}.acf"));
    let text = std::fs::read_to_string(acf).ok()?;
    let at = text.find("\"buildid\"")? + "\"buildid\"".len();
    Some(text[at..].split('"').nth(1)?.to_string())
}

fn read_launch(p: &Paths) -> Launch {
    let mut options = None;
    for e in entries(&p.steam.join("userdata")) {
        if let Ok(vdf) = std::fs::read_to_string(e.path().join("config/localconfig.vdf")) {
            if let Some(o) = launch_options(&vdf, APP_ID) {
                options = Some(o);
                break;
            }
        }
    }
    let bridge = options.as_deref().is_some_and(|o| o.contains("laptrace-bridge"));
    Launch { command: format!("steam -applaunch {APP_ID}"), options, bridge }
}

pub fn scan(p: &Paths) -> Content {
    let (exe_cars, exe_tracks) = cached_table(&p.install.join(EXE));

    let (mut driven_cars, mut driven_tracks) = (BTreeSet::new(), BTreeSet::new());
    for e in entries(&p.saved.join("Logs")) {
        if let Ok(b) = std::fs::read(e.path()) {
            let (c, t) = log_ids(&String::from_utf8_lossy(&b));
            driven_cars.extend(c);
            driven_tracks.extend(t);
        }
    }
    let mut layouts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut result_cars = BTreeSet::new();
    for e in entries(&p.saved.join("Results")) {
        if let Some((track, layout, cars)) = std::fs::read_to_string(e.path()).ok().as_deref().and_then(result_combo) {
            driven_tracks.insert(track_id(&track));
            if !layout.is_empty() {
                layouts.entry(track_id(&track)).or_default().insert(layout);
            }
            result_cars.extend(cars);
        }
    }

    let (mods, looked_in) = find_mods(p);
    let mod_car: BTreeMap<&str, &str> = mods.iter().flat_map(|m| m.cars.iter().map(move |c| (c.as_str(), m.name.as_str()))).collect();
    let mod_track: BTreeMap<&str, &str> = mods.iter().flat_map(|m| m.tracks.iter().map(move |t| (t.as_str(), m.name.as_str()))).collect();

    let mut cars: Vec<Item> = Vec::new();
    let mut seen = BTreeSet::new();
    let ids = exe_cars.iter().cloned().chain(mod_car.keys().map(|s| s.to_string())).chain(driven_cars.iter().cloned());
    for id in ids {
        if !seen.insert(id.clone()) {
            continue;
        }
        let name = car_name(&id);
        let (origin, source) = if exe_cars.contains(&id) {
            (Origin::Builtin, None)
        } else if let Some(m) = mod_car.get(id.as_str()) {
            (Origin::Mod, Some(m.to_string()))
        } else {
            (Origin::Unknown, None)
        };
        let driven = driven_cars.contains(&id) || result_cars.contains(&name);
        cars.push(Item { id: Some(id), name, origin, driven, layouts: vec![], source });
    }

    let mut tracks: Vec<Item> = Vec::new();
    let mut seen = BTreeSet::new();
    for name in &exe_tracks {
        let id = track_id(name);
        seen.insert(id.clone());
        let lay = layouts.get(&id).map(|s| s.iter().cloned().collect()).unwrap_or_default();
        tracks.push(Item { driven: driven_tracks.contains(&id), id: Some(id), name: name.clone(), origin: Origin::Builtin, layouts: lay, source: None });
    }
    for id in mod_track.keys().map(|s| s.to_string()).chain(driven_tracks.iter().cloned()) {
        if !seen.insert(id.clone()) {
            continue;
        }
        let source = mod_track.get(id.as_str()).map(|s| s.to_string());
        let origin = if source.is_some() { Origin::Mod } else { Origin::Unknown };
        let lay = layouts.get(&id).map(|s| s.iter().cloned().collect()).unwrap_or_default();
        let name = id.split('_').map(title).collect::<Vec<_>>().join(" ");
        tracks.push(Item { driven: driven_tracks.contains(&id), id: Some(id), name, origin, layouts: lay, source });
    }
    cars.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    tracks.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    let package = p.install.join(PACKAGE);
    Content {
        install: Install {
            dir: p.install.display().to_string(),
            found: p.install.join(EXE).is_file(),
            build_id: build_id(&p.install),
            package_bytes: std::fs::metadata(&package).ok().map(|m| m.len()),
            saved_dir: p.saved.display().to_string(),
            saved_found: p.saved.is_dir(),
        },
        launch: read_launch(p),
        cars,
        tracks,
        mods,
        looked_in,
    }
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/evo/content", get(content_http))
}

async fn content_http(State(_): State<crate::Shared>) -> Result<Json<Content>, StatusCode> {
    tokio::task::spawn_blocking(|| Json(scan(&Paths::from_env()))).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_splits_on_binary() {
        let b = b"\x00\x01ks_bmw_m4_gt3\x00ab\x00Monza\xff";
        assert_eq!(strings(b, 4), vec!["ks_bmw_m4_gt3", "Monza"]);
    }

    #[test]
    fn table_takes_longest_car_run_then_tracks() {
        let s = vec![
            "ks_basecolor", "junk", "ks_abarth_695_biposto", "ks_bmw_m4_gt3", "ks_ferrari_296_gt3", "ks_honda_nsx_r", "ks_mazda_mx5_na",
            "Brands Hatch", "Dealership", "Laguna Seca", "Startup", "+ %d laps", "Monza",
        ];
        let (cars, tracks) = exe_table(&s);
        assert_eq!(cars.len(), 5);
        assert_eq!(cars[0], "ks_abarth_695_biposto");
        assert_eq!(tracks, vec!["Brands Hatch", "Laguna Seca"]);
    }

    #[test]
    fn no_table_when_too_short() {
        assert_eq!(exe_table(&["ks_a1", "ks_b2", "Monza"]), (vec![], vec![]));
    }

    #[test]
    fn car_names() {
        assert_eq!(car_name("ks_ferrari_296_gt3"), "Ferrari 296 GT3");
        assert_eq!(car_name("ks_alfa_romeo_giulia_gtam"), "Alfa Romeo Giulia GTAM");
        assert_eq!(car_name("ks_bmw_m3_e30_evo_iii"), "BMW M3 E30 EVO III");
        assert_eq!(car_name("ks_ktm_x_bow_gt2"), "KTM X-Bow GT2");
        assert_eq!(car_name("ks_ford_mustang_gt3"), "Ford Mustang GT3");
        assert_eq!(car_name("ks_porsche_992_gt3_r_rennsport"), "Porsche 992 GT3 R Rennsport");
        assert_eq!(car_name("my_mod_car"), "My Mod Car");
    }

    #[test]
    fn log_ids_skip_shared_folders() {
        let log = r"Set new car x content\cars\ks_ferrari_296_gt3\presets\a.mechanicalcarpreset
            content\cars\common_assets\parts content\tracks\interns\car_dealership\x.scene
            Loading started: content\tracks\kyalami\kyalami.scene";
        let (c, t) = log_ids(log);
        assert_eq!(c.into_iter().collect::<Vec<_>>(), vec!["ks_ferrari_296_gt3"]);
        assert_eq!(t.into_iter().collect::<Vec<_>>(), vec!["kyalami"]);
    }

    #[test]
    fn results_give_track_layout_cars() {
        let j = r#"{"track":"Kyalami","layout":"GP Race","drivers":[{"car_name":"Ferrari 296 GT3"},{"car_name":"Ford Mustang GT3"}]}"#;
        let (t, l, c) = result_combo(j).unwrap();
        assert_eq!((t.as_str(), l.as_str()), ("Kyalami", "GP Race"));
        assert_eq!(c, vec!["Ferrari 296 GT3", "Ford Mustang GT3"]);
        assert_eq!(track_id("Laguna Seca"), "laguna_seca");
    }

    #[test]
    fn launch_options_from_vdf() {
        let vdf = r#""apps" { "244210" { "LaunchOptions" "other" } "3058630" { "LastPlayed" "1" "LaunchOptions" "A=\"x y\" laptrace-bridge.exe %command%" } }"#;
        assert_eq!(launch_options(vdf, "3058630").unwrap(), r#"A="x y" laptrace-bridge.exe %command%"#);
        assert_eq!(launch_options(r#""3058630" { "LastPlayed" "1" } "9" { "LaunchOptions" "no" }"#, "3058630"), None);
    }

    #[test]
    fn scan_marks_builtin_mod_and_driven() {
        let root = std::env::temp_dir().join(format!("evomods-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let install = root.join("steamapps/common/Assetto Corsa EVO");
        std::fs::create_dir_all(&install).unwrap();
        let mut exe = b"\x00".to_vec();
        for s in ["ks_abarth_695_biposto", "ks_bmw_m4_gt3", "ks_ferrari_296_gt3", "ks_honda_nsx_r", "ks_mazda_mx5_na", "Kyalami", "Monza", "+ x"] {
            exe.extend_from_slice(s.as_bytes());
            exe.push(0);
        }
        std::fs::write(install.join(EXE), exe).unwrap();
        std::fs::write(install.join(PACKAGE), b"pkg").unwrap();
        std::fs::write(install.join("extra.kspkg"), b"modpkg").unwrap();
        std::fs::write(root.join("steamapps/appmanifest_3058630.acf"), "\"AppState\" { \"buildid\" \"25170311\" }").unwrap();
        let ws = root.join("steamapps/workshop/content/3058630/123/content/cars/my_car");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("a.bin"), b"12345").unwrap();
        let saved = root.join("ACE");
        std::fs::create_dir_all(saved.join("Logs")).unwrap();
        std::fs::create_dir_all(saved.join("Results")).unwrap();
        std::fs::create_dir_all(saved.join("mods/uiresources")).unwrap();
        std::fs::write(saved.join("mods/zz_car.kspkg"), b"1234").unwrap();
        std::fs::write(saved.join("Logs/log-1.txt"), b"content\\cars\\ks_ferrari_296_gt3\\x content\\tracks\\kyalami\\k.scene \xff").unwrap();
        std::fs::write(saved.join("Results/r.sessionresults.json"), r#"{"track":"Kyalami","layout":"GP Race","drivers":[]}"#).unwrap();
        let steam = root.join("Steam");
        std::fs::create_dir_all(steam.join("userdata/1/config")).unwrap();
        std::fs::write(steam.join("userdata/1/config/localconfig.vdf"), r#""3058630" { "LaunchOptions" "laptrace-bridge.exe %command%" }"#).unwrap();

        let p = Paths { workshop: root.join("steamapps/workshop/content/3058630"), install, saved, steam };
        let c = scan(&p);
        assert!(c.install.found);
        assert_eq!(c.install.build_id.as_deref(), Some("25170311"));
        assert_eq!(c.install.package_bytes, Some(3));
        assert!(c.launch.bridge);
        assert_eq!(c.cars.len(), 6);
        let ferrari = c.cars.iter().find(|i| i.id.as_deref() == Some("ks_ferrari_296_gt3")).unwrap();
        assert!(ferrari.driven && ferrari.origin == Origin::Builtin);
        let m = c.cars.iter().find(|i| i.id.as_deref() == Some("my_car")).unwrap();
        assert_eq!((m.origin.clone(), m.source.as_deref()), (Origin::Mod, Some("123")));
        let kya = c.tracks.iter().find(|t| t.name == "Kyalami").unwrap();
        assert!(kya.driven);
        assert_eq!(kya.layouts, vec!["GP Race"]);
        assert!(!c.tracks.iter().find(|t| t.name == "Monza").unwrap().driven);
        let kinds: Vec<_> = c.mods.iter().map(|m| (m.kind, m.name.as_str(), m.bytes)).collect();
        assert_eq!(kinds, vec![("folder", "uiresources", 0), ("package", "zz_car.kspkg", 4), ("workshop", "123", 5), ("package", "extra.kspkg", 6)]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
