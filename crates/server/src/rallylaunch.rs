//! Assetto Corsa Rally in the launcher (#76, #151): pick a stage and a car,
//! press Drive, and AC Rally starts through Steam (app 3917090).
//!
//! **Catalogue.** AC Rally keeps everything in IoStore paks (`acr/Content/Paks`)
//! whose data is Oodle-compressed (not encrypted: carpics.rs reads the car
//! pictures out of them; no data table is parsed here). What the
//! install does show, read-only, is `Manifest_UFSFiles_Win64.txt` in the game's
//! root: the packager's list of every file inside the paks, one path a line.
//! From it:
//! - **stages**: each location is a level (`acr/Content/Levels/<Level>.umap`);
//!   its stage variants are the game's own lobby pictures,
//!   `Data/UITextures/Tracks/LobbyImages/SingleStage/<Folder>/T_<variant>_Lobby`
//!   (`Vargasen_C1F` = cut 1, forward; `PeiraCava` = a named stage). The
//!   location table below ties a level to its picture folder and adds the rally
//!   and surface (the real event's; replaced by what the game's road materials say, rallysurface.rs);
//! - **cars**: one folder per car, `acr/Content/Vehicles/<Group>/<Car>/`. The
//!   names below are laptrace's (the game's are in a pak); a folder not in the
//!   table is listed under its own name split into words.
//!
//! Without the manifest the static tables are listed as they are.
//!
//! **No pre-select.** AC Rally has no save or config yet on the game PC (never
//! started: its Proton prefix holds only Wine's defaults), and its event setup
//! lives in the save game, not a text file. So Drive starts the game to its
//! menu and says which stage and car to pick there; nothing is written.
//!
//! **Recent.** Stage runs laptrace recorded (game `rally`, one lap a run),
//! matched to the catalogue by name where the names agree.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

pub const APP_ID: &str = "3917090";
const ROOT_ENV: &str = "LAPTRACE_RALLY_ROOT";
pub const MANIFEST: &str = "Manifest_UFSFiles_Win64.txt";
const EXE: &str = "acr/Binaries/Win64/acr.exe";
const LOBBY: &str = "acr/Content/Data/UITextures/Tracks/LobbyImages/SingleStage/";
const LEVELS: &str = "acr/Content/Levels/";
const VEHICLES: &str = "acr/Content/Vehicles/";

// ------------------------------------------------------------------ catalogue

/// (level, rally, stage, lobby picture folder, surface). A location with no
/// level (Col du Charbonnier has pictures but no level of its own in build
/// 26756580) is listed when its pictures are.
pub type LocRow = (Option<&'static str>, &'static str, &'static str, &'static str, &'static str);

pub const LOCATIONS: &[LocRow] = &[
    (Some("MonteCarloS1Bollene"), "Monte Carlo", "La Bollène", "LaBollene", "tarmac"),
    (Some("MonteCarloS2Sisteron"), "Monte Carlo", "Sisteron", "Sisteron", "tarmac"),
    (Some("AlsaceS2Munster"), "Alsace", "Munster", "Munster", "tarmac"),
    (Some("AlsaceS4Saverne"), "Alsace", "Saverne", "Saverne", "tarmac"),
    (None, "Alsace", "Col du Charbonnier", "ColCharbonnier", "tarmac"),
    (Some("GreeceS3Elatia"), "Greece", "Elatia", "Elatia", "gravel"),
    (Some("GreeceS4Loutraki"), "Greece", "Loutraki", "Loutraki", "gravel"),
    (Some("SwedenS1Vargasen"), "Sweden", "Värgåsen", "Vargasen", "snow"),
    (Some("SwedenS3Fredriksberg"), "Sweden", "Fredriksberg", "Fredriksberg", "snow"),
    (Some("WalesS3HafrenNorth"), "Wales", "Hafren North", "HafrenNorth", "gravel"),
    (Some("WalesS4HafrenSouth"), "Wales", "Hafren South", "Wales", "gravel"),
    (Some("LivignoIceDrivingSchool"), "Livigno", "Ice driving school", "Livigno", "ice"),
];

/// (folder, name, group folder). Group order is the cars' era, oldest first.
type CarRow = (&'static str, &'static str, &'static str);

pub const CARS: &[CarRow] = &[
    ("AlfaRomeoGiuliaGTA1300Junior", "Alfa Romeo Giulia GTA 1300 Junior", "Group2"),
    ("MiniCooperS1275", "Mini Cooper S 1275", "Group2"),
    ("AlpineA110", "Alpine A110", "Group4"),
    ("AudiQuattro", "Audi Quattro", "Group4"),
    ("Fiat124Abarth", "Fiat 124 Abarth", "Group4"),
    ("Fiat131Abarth", "Fiat 131 Abarth", "Group4"),
    ("LanciaFulviaCoupeHF", "Lancia Fulvia Coupé HF", "Group4"),
    ("LanciaStratos", "Lancia Stratos HF", "Group4"),
    ("Porsche911ST", "Porsche 911 ST", "Group4"),
    ("LanciaDeltaS4", "Lancia Delta S4", "GroupB"),
    ("LanciaRally037Evo2", "Lancia 037 Rally Evo 2", "GroupB"),
    ("LanciaDeltaS4Evo2", "Lancia Delta S4 Evo 2", "GroupS"),
    ("LanciaDeltaIntegraleEvo", "Lancia Delta HF Integrale Evo", "GroupA"),
    ("SubaruImprezaS3", "Subaru Impreza", "GroupA"),
    ("ToyotaCelicaGT-4ST165", "Toyota Celica GT-Four ST165", "GroupA"),
    ("Peugeot306IIMaxi", "Peugeot 306 Maxi", "K11"),
    ("CitroenXsara", "Citroën Xsara WRC", "WRC"),
    ("Peugeot206", "Peugeot 206 WRC", "WRC"),
    ("VWPoloGTI", "Volkswagen Polo GTI R5", "R5"),
    ("HyundaiI20", "Hyundai i20 N Rally2", "Rally2"),
    ("SkodaFabiaRS", "Škoda Fabia RS Rally2", "Rally2"),
    ("Peugeot208", "Peugeot 208 Rally4", "Rally4"),
];

const GROUPS: &[(&str, &str)] = &[
    ("Group2", "Group 2"),
    ("Group4", "Group 4"),
    ("GroupB", "Group B"),
    ("GroupS", "Group S"),
    ("GroupA", "Group A"),
    ("K11", "Kit car"),
    ("WRC", "WRC"),
    ("R5", "R5"),
    ("Rally2", "Rally2"),
    ("Rally4", "Rally4"),
];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stage {
    /// `<level or folder>/<variant key>`: stable, what the Drive panel sends.
    pub id: String,
    /// The location's key (its level, or picture folder).
    pub location: String,
    pub rally: String,
    /// The location's stage name ("Sisteron").
    pub name: String,
    /// "Cut 1, forward", "Peira Cava", or "" for a location with no variants.
    pub variant: String,
    pub surface: String,
    /// The second surface of a mixed stage (rallysurface.rs).
    pub surface_mix: Option<String>,
    /// "game" (read from the manifest) or "table" (laptrace's own).
    pub surface_from: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Car {
    /// The game's car folder.
    pub id: String,
    pub name: String,
    /// "Group B", "Rally2"…
    pub group: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Catalogue {
    pub stages: Vec<Stage>,
    pub cars: Vec<Car>,
    /// Read from the game's manifest (else the static tables).
    pub from_manifest: bool,
}

/// "ColDuPetitBallon" → "Col du Petit Ballon", "PraDAlart" → "Pra d'Alart".
pub fn words(camel: &str) -> String {
    let c: Vec<char> = camel.chars().collect();
    let mut parts: Vec<String> = Vec::new();
    for (i, &ch) in c.iter().enumerate() {
        let prev = i.checked_sub(1).map(|j| c[j]);
        let next = c.get(i + 1).copied();
        let split = match prev {
            None => true,
            Some(p) if p == '_' || p == ' ' => true,
            Some(p) => {
                (ch.is_uppercase() && (p.is_lowercase() || p.is_ascii_digit() || next.is_some_and(|n| n.is_lowercase())))
                    || (ch.is_ascii_digit() && p.is_alphabetic() && !p.is_uppercase())
            }
        };
        if ch == '_' || ch == ' ' {
            continue;
        }
        if split || parts.is_empty() {
            parts.push(String::new());
        }
        parts.last_mut().unwrap().push(ch);
    }
    let mut out = String::new();
    let mut i = 0;
    while i < parts.len() {
        let w = &parts[i];
        if i > 0 && w == "D" && parts.get(i + 1).is_some_and(|n| n.starts_with(['A', 'E', 'I', 'O', 'U'])) {
            out.push_str(" d'");
            out.push_str(&parts[i + 1]);
            i += 2;
            continue;
        }
        if i > 0 {
            out.push(' ');
        }
        let lower = w.to_lowercase();
        if i > 0 && ["de", "du", "la", "le", "les", "des"].contains(&lower.as_str()) {
            out.push_str(&lower);
        } else {
            out.push_str(w);
        }
        i += 1;
    }
    out
}

/// A lobby picture's name without `T_` and `_Lobby`.
fn variant_key(file: &str) -> Option<&str> {
    let base = file.split('.').next()?;
    base.strip_prefix("T_")?.strip_suffix("_Lobby")
}

/// (sort rank, label) of a variant key. Coded ones (full / cut N, forward /
/// reverse) come first, in the game's order; named stages after, by name.
pub fn variant_name(key: &str) -> (u32, String) {
    // "vVariant6_C2R", "Variant1_FF": the numbering is the order, the code the name
    let k = key.trim_start_matches('v');
    let k = match k.strip_prefix("Variant") {
        Some(r) => r.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches('_'),
        None => k,
    };
    let dir = |c: char| if c == 'F' { "forward" } else { "reverse" };
    // FF / FR / C1F / C2R, alone or after the last '_'
    let tail = k.rsplit('_').next().unwrap_or(k);
    match *tail.as_bytes() {
        [b'F', d @ (b'F' | b'R')] => return (u32::from(d == b'R'), format!("Full, {}", dir(d as char))),
        [b'C', n @ b'1'..=b'9', d @ (b'F' | b'R')] => {
            let n = u32::from(n - b'0');
            return (n * 2 + u32::from(d == b'R'), format!("Cut {n}, {}", dir(d as char)));
        }
        _ => {}
    }
    // ...FullForward / ...Cut2Reverse at the end of a longer name
    for (word, d) in [("Forward", 'F'), ("Reverse", 'R')] {
        if let Some(head) = k.strip_suffix(word) {
            if head.ends_with("Full") {
                return (u32::from(d == 'R'), format!("Full, {}", dir(d)));
            }
            let digits = head.len() - head.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            let n_at = head.len() - digits;
            if digits > 0 && head[..n_at].ends_with("Cut") {
                let n: u32 = head[n_at..].parse().unwrap_or(0);
                return (n * 2 + u32::from(d == 'R'), format!("Cut {n}, {}", dir(d)));
            }
        }
    }
    (1000, words(k))
}

fn group_label(folder: &str) -> String {
    GROUPS.iter().find(|g| g.0 == folder).map_or_else(|| words(folder), |g| g.1.to_string())
}

fn group_rank(folder: &str) -> usize {
    GROUPS.iter().position(|g| g.0 == folder).unwrap_or(GROUPS.len())
}

fn stage_of(loc: &LocRow, key: &str, label: String) -> Stage {
    let lkey = loc.0.unwrap_or(loc.3);
    Stage {
        id: if key.is_empty() { lkey.to_string() } else { format!("{lkey}/{key}") },
        location: lkey.into(),
        rally: loc.1.into(),
        name: loc.2.into(),
        variant: label,
        surface: loc.4.into(),
        surface_mix: None,
        surface_from: "table".into(),
    }
}

/// The catalogue from the manifest's text; the static tables for None.
pub fn catalogue_from(manifest: Option<&str>) -> Catalogue {
    let Some(text) = manifest else {
        return Catalogue {
            stages: LOCATIONS.iter().map(|l| stage_of(l, "", String::new())).collect(), // surface: the table
            cars: CARS.iter().map(|c| Car { id: c.0.into(), name: c.1.into(), group: group_label(c.2) }).collect(),
            from_manifest: false,
        };
    };
    let paths = text.lines().map(|l| l.split('\t').next().unwrap_or("").trim()).filter(|p| !p.is_empty());
    let mut levels: Vec<&str> = Vec::new();
    let mut lobby: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut cars: Vec<(&str, &str)> = Vec::new();
    for p in paths {
        if let Some(l) = p.strip_prefix(LEVELS).and_then(|r| r.strip_suffix(".umap")).filter(|l| !l.contains('/')) {
            levels.push(l);
        } else if let Some((folder, file)) = p.strip_prefix(LOBBY).and_then(|r| r.split_once('/')) {
            if let Some(k) = variant_key(file) {
                let v = lobby.entry(folder).or_default();
                if !v.contains(&k) {
                    v.push(k);
                }
            }
        } else if let Some(r) = p.strip_prefix(VEHICLES) {
            let mut it = r.split('/');
            if let (Some(g), Some(c), Some(_)) = (it.next(), it.next(), it.next()) {
                if g != "ControlRig" && !cars.contains(&(g, c)) {
                    cars.push((g, c));
                }
            }
        }
    }
    let mut stages = Vec::new();
    for loc in LOCATIONS {
        let pics = lobby.get(loc.3);
        let listed = match loc.0 {
            Some(level) => levels.contains(&level),
            None => pics.is_some(),
        };
        if !listed {
            continue;
        }
        let mut vs: Vec<(u32, String, &str)> = pics.map(|v| v.iter().map(|k| (variant_name(k), *k)).map(|((r, n), k)| (r, n, k)).collect()).unwrap_or_default();
        vs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        if vs.is_empty() {
            stages.push(stage_of(loc, "", String::new()));
        }
        for (_, name, key) in vs {
            stages.push(stage_of(loc, key, name));
        }
    }
    let mut out: Vec<Car> = cars
        .iter()
        .map(|&(g, c)| {
            let name = CARS.iter().find(|r| r.0 == c).map_or_else(|| words(c), |r| r.1.to_string());
            Car { id: c.into(), name, group: group_label(g) }
        })
        .collect();
    let rank = |c: &Car| {
        let g = cars.iter().find(|x| x.1 == c.id).map_or("", |x| x.0);
        (group_rank(g), CARS.iter().position(|r| r.0 == c.id).unwrap_or(usize::MAX), c.name.clone())
    };
    out.sort_by_key(rank);
    crate::rallysurface::apply(&mut stages, Some(text)); // surface from the road materials (#76)
    Catalogue { stages, cars: out, from_manifest: true }
}

static CATALOGUE: Mutex<Option<(PathBuf, Option<SystemTime>, Catalogue)>> = Mutex::new(None);

/// Read once per install and manifest version (the manifest is 10 MB).
pub fn catalogue(root: &Path) -> Catalogue {
    let path = root.join(MANIFEST);
    let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let mut c = CATALOGUE.lock().unwrap();
    if let Some((r, s, v)) = c.as_ref() {
        if r == root && *s == stamp {
            return v.clone();
        }
    }
    let text = std::fs::read(&path).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    let v = catalogue_from(text.as_deref());
    *c = Some((root.to_path_buf(), stamp, v.clone()));
    v
}

// ------------------------------------------------------------------ matching

/// Lower-case letters and digits, accents dropped: "La Bollène" → "labollene".
pub fn norm(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ä' | 'å' | 'ã' => 'a',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' | 'ø' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'š' => 's',
            'ñ' => 'n',
            c => c,
        })
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

/// The location a recorded stage name stands for: the one whose stage name,
/// or the place in its level name, is in it (the longest wins).
pub fn match_location(track: &str) -> Option<&'static LocRow> {
    let t = norm(track);
    LOCATIONS
        .iter()
        .filter_map(|l| {
            let place = l.0.map(|lv| lv.rsplit_once(|c: char| c.is_ascii_digit()).map_or(lv, |(_, p)| p)).unwrap_or(l.3);
            [norm(l.2), norm(place), norm(l.3)].into_iter().filter(|k| k.len() >= 4 && t.contains(k.as_str())).map(|k| k.len()).max().map(|n| (n, l))
        })
        .max_by_key(|(n, _)| *n)
        .map(|(_, l)| l)
}

/// The catalogue stage a recorded stage name stands for: a named variant in
/// the name (any location), or the location's only stage. Cut / full variants cannot be told
/// apart from the name alone: None (the location still matches).
pub fn match_stage<'a>(track: &str, stages: &'a [Stage]) -> Option<&'a Stage> {
    let t = norm(track);
    let named = stages
        .iter()
        .map(|s| (s, norm(&s.variant)))
        .filter(|(s, v)| !s.variant.contains(',') && v.len() >= 4 && t.contains(v.as_str()))
        .max_by_key(|(_, v)| v.len());
    if let Some((s, _)) = named {
        return Some(s);
    }
    let loc = match_location(track)?;
    let lkey = loc.0.unwrap_or(loc.3);
    match stages.iter().filter(|s| s.location == lkey).collect::<Vec<_>>().as_slice() {
        [only] => Some(only),
        _ => None,
    }
}

/// The catalogue car a recorded car name stands for (the longest name that
/// holds it, or that it holds).
pub fn match_car<'a>(name: &str, cars: &'a [Car]) -> Option<&'a Car> {
    let n = norm(name);
    if n.len() < 3 {
        return None;
    }
    cars.iter()
        .filter(|c| {
            let (cn, cf) = (norm(&c.name), norm(&c.id));
            cn.contains(&n) || n.contains(&cn) || n.contains(&cf)
        })
        .min_by_key(|c| norm(&c.name).len().abs_diff(n.len()))
}

// ------------------------------------------------------------------ recent runs

/// A stage + car laptrace recorded, newest first.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Recent {
    pub track: String,
    pub layout: String,
    pub car: String,
    pub runs: usize,
    pub best_ms: Option<i32>,
    pub last: i64,
    pub length_m: f32,
    /// The catalogue's stage / location / car, where the names match.
    pub stage: Option<String>,
    pub location: Option<String>,
    pub car_id: Option<String>,
}

/// (track, layout, car, lap_ms, valid, length, recorded_at)
pub type RunRow = (String, String, String, i32, bool, f32, i64);

pub fn recent_from(rows: &[RunRow], cat: &Catalogue) -> Vec<Recent> {
    let mut out: Vec<Recent> = Vec::new();
    for (track, layout, car, ms, valid, len, at) in rows {
        let i = match out.iter().position(|r| &r.track == track && &r.layout == layout && &r.car == car) {
            Some(i) => i,
            None => {
                out.push(Recent {
                    track: track.clone(),
                    layout: layout.clone(),
                    car: car.clone(),
                    runs: 0,
                    best_ms: None,
                    last: *at,
                    length_m: *len,
                    stage: match_stage(track, &cat.stages).map(|s| s.id.clone()),
                    location: match_stage(track, &cat.stages).map(|s| s.location.clone()).or_else(|| match_location(track).map(|l| l.0.unwrap_or(l.3).to_string())),
                    car_id: match_car(car, &cat.cars).map(|c| c.id.clone()),
                });
                out.len() - 1
            }
        };
        let r = &mut out[i];
        r.runs += 1;
        if *at > r.last {
            r.last = *at;
            r.length_m = *len;
        }
        if *valid && r.best_ms.is_none_or(|b| *ms < b) {
            r.best_ms = Some(*ms);
        }
    }
    out.sort_by(|a, b| b.last.cmp(&a.last));
    out
}

fn recent(db: &Path, cat: &Catalogue) -> Vec<Recent> {
    let Ok(conn) = crate::store::open(db) else { return Vec::new() };
    let Ok(mut st) = conn.prepare(
        "SELECT track, layout, car, lap_ms, valid, track_length_m, recorded_at FROM laps
          WHERE game = 'rally' AND source = 'player' AND kind = 'timed' AND excluded = 0",
    ) else {
        return Vec::new();
    };
    let rows: Vec<RunRow> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
        .map(|it| it.flatten().collect())
        .unwrap_or_default();
    recent_from(&rows, cat)
}

// ------------------------------------------------------------------ launch

/// What the Drive panel sends: catalogue ids, or the names a recent run was
/// recorded under.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Pick {
    pub stage: Option<String>,
    pub car: Option<String>,
}

/// What to pick in the game's menu, said plainly.
pub fn hint(stage: Option<&Stage>, car: Option<&Car>) -> String {
    let s = stage.map(|s| {
        let v = if s.variant.is_empty() { String::new() } else { format!(", {}", s.variant) };
        format!("{} · {}{v}", s.rally, s.name)
    });
    match (s, car) {
        (Some(s), Some(c)) => format!("AC Rally opens at its menu: pick Single Stage, {s}, and the {}.", c.name),
        (Some(s), None) => format!("AC Rally opens at its menu: pick Single Stage, {s}, and a car."),
        (None, Some(c)) => format!("AC Rally opens at its menu: pick a stage and the {}.", c.name),
        (None, None) => "AC Rally opens at its menu: pick a stage and a car there.".into(),
    }
}

/// What a launch may not run past.
#[derive(Clone, Debug, Default)]
pub struct Guard {
    /// A game is sending telemetry now.
    pub connected: bool,
    /// The game process found on the PC (rigbusy), if any.
    pub game: Option<&'static str>,
    /// LAPTRACE_RALLY_ROOT is set (a test copy): never start the game.
    pub dry: bool,
}

pub fn check(g: &Guard) -> Result<(), String> {
    match g.game {
        Some("rally") => return Err("AC Rally is running already.".into()),
        Some(other) => return Err(format!("{} is running. Close it first.", crate::rigbusy::label(other))),
        None => {}
    }
    if g.connected {
        return Err("A game is already connected to laptrace.".into());
    }
    if g.dry {
        return Err(format!("{ROOT_ENV} is set (a test copy), so AC Rally was not started."));
    }
    Ok(())
}

/// The same command as EVO's (systemd-run --user … steam -applaunch), for AC Rally.
pub fn launch_command(own: &dyn Fn(&str) -> Option<String>, manager: &BTreeMap<String, String>) -> Vec<String> {
    let mut cmd = crate::evolaunch::launch_command(own, manager);
    cmd.pop();
    cmd.push(APP_ID.to_string());
    cmd
}

static LAUNCHED: Mutex<Option<u64>> = Mutex::new(None);

/// Check, then run the command through `run` (the real one spawns it; tests pass a fake).
pub fn start(g: &Guard, cmd: &[String], run: &mut dyn FnMut(&[String]) -> Result<(), String>) -> Result<u64, String> {
    check(g)?;
    run(cmd)?;
    let t = now_ms();
    *LAUNCHED.lock().unwrap() = Some(t);
    Ok(t)
}

fn real_command() -> Vec<String> {
    crate::platform::steam_applaunch(
        || {
            let manager = std::process::Command::new("systemctl")
                .args(["--user", "show-environment"])
                .output()
                .map(|o| crate::evolaunch::parse_env(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default();
            launch_command(&|k| std::env::var(k).ok(), &manager)
        },
        APP_ID,
        &[],
    )
}

fn run_real(cmd: &[String]) -> Result<(), String> {
    let out = std::process::Command::new(&cmd[0]).args(&cmd[1..]).stdin(std::process::Stdio::null()).output().map_err(|e| format!("{}: {e}", cmd[0]))?;
    if !out.status.success() {
        return Err(format!("{} failed: {}", cmd.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

// ------------------------------------------------------------------ http

pub(crate) fn find_root() -> PathBuf {
    if let Some(p) = std::env::var_os(ROOT_ENV) {
        return PathBuf::from(p);
    }
    crate::platform::steam_app_dir("Assetto Corsa Rally")
}

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    /// The install was found (the game binary or the manifest).
    pub found: bool,
    pub from_manifest: bool,
    pub running: bool,
    /// Another game running on the PC ("AC EVO"), if any.
    pub busy: Option<String>,
    pub launched_at: Option<u64>,
    pub stages: Vec<Stage>,
    pub cars: Vec<Car>,
    pub recent: Vec<Recent>,
}

fn status(root: &Path, db: &Path, game: Option<&'static str>) -> Status {
    let cat = catalogue(root);
    Status {
        found: root.join(EXE).is_file() || root.join(MANIFEST).is_file(),
        from_manifest: cat.from_manifest,
        running: game == Some("rally"),
        busy: game.filter(|g| *g != "rally").map(|g| crate::rigbusy::label(g).to_string()),
        launched_at: *LAUNCHED.lock().unwrap(),
        recent: recent(db, &cat),
        stages: cat.stages,
        cars: cat.cars,
    }
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/rally/launch", get(status_http).post(launch_http))
}

type Err = (StatusCode, String);

async fn status_http(State(app): State<crate::Shared>) -> Result<Json<Status>, Err> {
    tokio::task::spawn_blocking(move || Json(status(&find_root(), &app.db_path, crate::rigbusy::running().map(|g| g.game))))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[derive(Clone, Debug, Serialize)]
struct Launched {
    launched_at: u64,
    hint: String,
}

async fn launch_http(State(app): State<crate::Shared>, Json(p): Json<Pick>) -> Result<Json<Launched>, Err> {
    let connected = {
        let l = app.live.lock().unwrap();
        l.game.is_some() && l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2))
    };
    tokio::task::spawn_blocking(move || {
        let root = find_root();
        let cat = catalogue(&root);
        let stage = p.stage.as_deref().and_then(|s| cat.stages.iter().find(|x| x.id == s).or_else(|| match_stage(s, &cat.stages)));
        let car = p.car.as_deref().and_then(|c| cat.cars.iter().find(|x| x.id == c).or_else(|| match_car(c, &cat.cars)));
        let g = Guard { connected, game: crate::rigbusy::running().map(|g| g.game), dry: std::env::var_os(ROOT_ENV).is_some() };
        let at = start(&g, &real_command(), &mut run_real)?;
        Ok(Launched { launched_at: at, hint: hint(stage, car) })
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(Json)
    .map_err(|e: String| (StatusCode::CONFLICT, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines of AC Rally's real Manifest_UFSFiles_Win64.txt (build
    /// 26756580) that the catalogue reads: levels, lobby pictures, one file per car.
    const MANIFEST_TXT: &str = include_str!("../testdata/rally/Manifest_UFSFiles_Win64.txt");

    fn cat() -> Catalogue {
        catalogue_from(Some(MANIFEST_TXT))
    }

    #[test]
    fn names_from_camel_case() {
        assert_eq!(words("ColDuPetitBallon"), "Col du Petit Ballon");
        assert_eq!(words("PraDAlart"), "Pra d'Alart");
        assert_eq!(words("LaTraverseDeLaMossig"), "La Traverse de la Mossig");
        assert_eq!(words("ValleMunsterDescente"), "Valle Munster Descente");
        assert_eq!(words("Peugeot306IIMaxi"), "Peugeot 306 II Maxi");
        assert_eq!(words("Afon"), "Afon");
    }

    #[test]
    fn variant_codes_become_plain_words() {
        assert_eq!(variant_name("Vargasen_C1F").1, "Cut 1, forward");
        assert_eq!(variant_name("Vargasen_C3R").1, "Cut 3, reverse");
        assert_eq!(variant_name("Fredriksberg_FF").1, "Full, forward");
        assert_eq!(variant_name("Variant2_FR").1, "Full, reverse");
        assert_eq!(variant_name("vVariant6_C2R").1, "Cut 2, reverse");
        assert_eq!(variant_name("WelesS3HafrenNorthCut1Reverse").1, "Cut 1, reverse");
        assert_eq!(variant_name("WelesS3HafrenNorthFullForward").1, "Full, forward");
        assert_eq!(variant_name("LivignoFullReverse").1, "Full, reverse");
        assert_eq!(variant_name("PeiraCavaTurini").1, "Peira Cava Turini");
        // full before cuts, forward before reverse, named last
        let mut v = ["Vargasen_C2R", "Vargasen_FR", "Vargasen_C1F", "Vargasen_FF", "Vargasen_C1R"].map(variant_name);
        v.sort();
        assert_eq!(v.map(|x| x.1), ["Full, forward", "Full, reverse", "Cut 1, forward", "Cut 1, reverse", "Cut 2, reverse"]);
        assert!(variant_name("Afon").0 > variant_name("Vargasen_C3R").0);
    }

    #[test]
    fn stages_come_from_the_manifest() {
        let c = cat();
        assert!(c.from_manifest);
        // 64 lobby pictures, every one a stage; Col du Charbonnier has pictures only
        assert_eq!(c.stages.len(), 64);
        let of = |loc: &str| c.stages.iter().filter(|s| s.location == loc).map(|s| s.variant.as_str()).collect::<Vec<_>>();
        assert_eq!(of("SwedenS1Vargasen"), ["Full, forward", "Full, reverse", "Cut 1, forward", "Cut 1, reverse", "Cut 2, forward", "Cut 2, reverse", "Cut 3, forward", "Cut 3, reverse"]);
        assert_eq!(of("GreeceS3Elatia").len(), 6);
        assert_eq!(of("WalesS4HafrenSouth"), ["Afon", "Severne"]);
        assert_eq!(of("ColCharbonnier"), ["Auberge Charbonniere", "Breitenbach Bellefosse", "Depart de Bellefosee"]);
        assert!(of("MonteCarloS1Bollene").contains(&"Pra d'Alart"));
        let s = c.stages.iter().find(|s| s.id == "SwedenS1Vargasen/Vargasen_C1F").unwrap();
        assert_eq!((s.rally.as_str(), s.name.as_str(), s.surface.as_str()), ("Sweden", "Värgåsen", "snow"));
        // ids are unique
        let ids: std::collections::BTreeSet<_> = c.stages.iter().map(|s| &s.id).collect();
        assert_eq!(ids.len(), c.stages.len());
    }

    #[test]
    fn a_location_without_its_level_is_not_listed() {
        let m: String = MANIFEST_TXT.lines().filter(|l| !l.contains("Levels/SwedenS3Fredriksberg.umap")).map(|l| format!("{l}\n")).collect();
        let c = catalogue_from(Some(&m));
        assert!(!c.stages.iter().any(|s| s.location == "SwedenS3Fredriksberg"));
        assert!(c.stages.iter().any(|s| s.location == "SwedenS1Vargasen"));
    }

    #[test]
    fn cars_come_from_the_vehicle_folders() {
        let c = cat();
        assert_eq!(c.cars.len(), 22);
        assert_eq!(c.cars[0].name, "Alfa Romeo Giulia GTA 1300 Junior");
        assert_eq!(c.cars[0].group, "Group 2");
        assert_eq!(c.cars.last().unwrap().name, "Peugeot 208 Rally4");
        let stratos = c.cars.iter().find(|x| x.id == "LanciaStratos").unwrap();
        assert_eq!(stratos.group, "Group 4");
        // a new car folder shows under its own name
        let m = format!("{MANIFEST_TXT}acr/Content/Vehicles/GroupB/FordRS200/AB_X.uasset\t2026\n");
        assert!(catalogue_from(Some(&m)).cars.iter().any(|x| x.id == "FordRS200" && x.name == "Ford RS200" && x.group == "Group B"));
    }

    #[test]
    fn without_the_manifest_the_static_tables() {
        let c = catalogue_from(None);
        assert!(!c.from_manifest);
        assert_eq!(c.stages.len(), LOCATIONS.len());
        assert_eq!(c.cars.len(), CARS.len());
    }

    #[test]
    fn recorded_names_match_the_catalogue() {
        let c = cat();
        assert_eq!(norm("La Bollène"), "labollene");
        assert_eq!(match_location("Monte Carlo Sisteron").map(|l| l.2), Some("Sisteron"));
        assert_eq!(match_location("Sweden Värgåsen").map(|l| l.2), Some("Värgåsen"));
        assert_eq!(match_location("Wales Hafren North").map(|l| l.2), Some("Hafren North"));
        assert_eq!(match_location("Sardegna Monte Lerno"), None);
        // a named variant is found; a cut is not (the location still is)
        assert_eq!(match_stage("Monte Carlo Pra d'Alart", &c.stages).map(|s| s.id.as_str()), Some("MonteCarloS1Bollene/PraDAlart"));
        assert_eq!(match_stage("Sweden Vargasen", &c.stages), None);
        assert_eq!(match_car("Lancia Delta HF Integrale", &c.cars).map(|x| x.id.as_str()), Some("LanciaDeltaIntegraleEvo"));
        assert_eq!(match_car("Lancia Delta S4", &c.cars).map(|x| x.id.as_str()), Some("LanciaDeltaS4"));
        assert_eq!(match_car("Skoda Fabia RS Rally2", &c.cars).map(|x| x.id.as_str()), Some("SkodaFabiaRS"));
        assert_eq!(match_car("x", &c.cars), None);
    }

    #[test]
    fn recent_groups_stage_and_car_newest_first() {
        let c = cat();
        let r = |t: &str, car: &str, ms, valid, at| -> RunRow { (t.into(), String::new(), car.into(), ms, valid, 9000.0, at) };
        let rows = vec![
            r("Monte Carlo Sisteron", "Lancia Stratos HF", 400_000, true, 10),
            r("Monte Carlo Sisteron", "Lancia Stratos HF", 390_000, false, 20),
            r("Monte Carlo Sisteron", "Lancia Stratos HF", 395_000, true, 30),
            r("Sweden Vargasen", "Audi Quattro", 300_000, true, 25),
        ];
        let v = recent_from(&rows, &c);
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].track.as_str(), v[0].runs, v[0].best_ms, v[0].last), ("Monte Carlo Sisteron", 3, Some(395_000), 30));
        assert_eq!(v[0].car_id.as_deref(), Some("LanciaStratos"));
        assert_eq!(v[0].location.as_deref(), Some("MonteCarloS2Sisteron"));
        assert_eq!(v[0].stage, None);
        assert_eq!(v[1].car_id.as_deref(), Some("AudiQuattro"));
    }

    #[test]
    fn hint_names_what_to_pick() {
        let c = cat();
        let s = c.stages.iter().find(|s| s.id == "SwedenS1Vargasen/Vargasen_C1F");
        let car = c.cars.iter().find(|x| x.id == "AudiQuattro");
        assert_eq!(hint(s, car), "AC Rally opens at its menu: pick Single Stage, Sweden · Värgåsen, Cut 1, forward, and the Audi Quattro.");
        assert_eq!(hint(None, None), "AC Rally opens at its menu: pick a stage and a car there.");
    }

    #[test]
    fn launch_command_is_steam_applaunch_3917090() {
        let own = |k: &str| (k == "WAYLAND_DISPLAY").then(|| "wayland-1".to_string());
        let cmd = launch_command(&own, &BTreeMap::from([("DISPLAY".to_string(), ":0".to_string())]));
        assert_eq!(cmd[..4], ["systemd-run", "--user", "--collect", "--quiet"]);
        assert!(cmd.contains(&"--setenv=WAYLAND_DISPLAY=wayland-1".to_string()));
        assert!(cmd.contains(&"--setenv=DISPLAY=:0".to_string()));
        assert_eq!(cmd[cmd.len() - 3..], ["steam", "-applaunch", "3917090"]);
    }

    #[test]
    fn start_runs_the_command_only_when_the_rig_is_free() {
        let cmd: Vec<String> = ["steam", "-applaunch", APP_ID].map(String::from).to_vec();
        let mut ran: Vec<Vec<String>> = Vec::new();
        let mut fake = |c: &[String]| -> Result<(), String> {
            ran.push(c.to_vec());
            Ok(())
        };
        assert!(start(&Guard::default(), &cmd, &mut fake).is_ok());
        for (g, why) in [
            (Guard { game: Some("rally"), ..Guard::default() }, "AC Rally is running already."),
            (Guard { game: Some("evo"), ..Guard::default() }, "AC EVO is running. Close it first."),
            (Guard { connected: true, ..Guard::default() }, "A game is already connected to laptrace."),
        ] {
            assert_eq!(start(&g, &cmd, &mut fake), Err(why.to_string()));
        }
        assert!(start(&Guard { dry: true, ..Guard::default() }, &cmd, &mut fake).unwrap_err().contains("not started"));
        assert_eq!(ran, vec![cmd.clone()]);
        // a failing runner is reported, not counted as launched
        let mut bad = |_: &[String]| -> Result<(), String> { Err("steam: not found".into()) };
        assert_eq!(start(&Guard::default(), &cmd, &mut bad), Err("steam: not found".into()));
    }
}
