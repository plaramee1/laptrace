//! Assetto Corsa Competizione in the launcher (#148, ACC half): pick car,
//! track and session, pre-select the car and track in ACC's own config file,
//! and start ACC through Steam (app 805550).
//!
//! **Catalogue.** ACC keeps its cars and tracks inside one encrypted pak, so
//! nothing there can be listed. What the install does show, read-only:
//! - tracks: one folder per track under `AC2/Content/Cache/<track id>` (each
//!   holds the AI line, `fastlane.ai`); the folder name is the id ACC uses in
//!   its config, setups folders and server `event.json`;
//! - cars: the game binary (`AC2/Binaries/Win64/AC2-Win64-Shipping.exe`)
//!   carries ACC's `ECarModelType::<Name>` enum in id order. The ids, setup
//!   folder names and display names below are ACC's documented `carModel`
//!   values (server handbook); a car is listed when its enum name is in the
//!   binary, so a build without it does not show it.
//!   No car or track image exists outside the pak: the cards show initials.
//!
//! **Pre-select.** `Documents/Assetto Corsa Competizione/Config/seasonEntity.json`
//! is ACC's single-player event: the binary reads it at start ("No
//! SeasonEntity.json found. Using Location 1") and ACC Results Companion reads
//! the track, car and session from it. Its keys come from the binary's own
//! serializer (`trackName`, `cars[].carModelType`, `drivers[].playerID`, …);
//! the file's exact shape has never been seen on the game PC (ACC was never started),
//! so the writer changes only values that are already in the file, in place,
//! byte for byte around them, in the file's own encoding (UTF-8 or UTF-16LE,
//! with or without BOM), after a backup. Anything it cannot find it says so and
//! leaves alone.

use crate::accsession;
use crate::evolaunch::{self, Written};
use crate::evostats::{self, CarStats};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

pub const APP_ID: &str = "805550";
const ROOT_ENV: &str = "LAPTRACE_ACC_ROOT";
const DOCS_ENV: &str = "LAPTRACE_ACC_DOCS";
pub const SEASON: &str = "Config/seasonEntity.json";
const EXE: &str = "AC2/Binaries/Win64/AC2-Win64-Shipping.exe";

// ------------------------------------------------------------------ catalogue

/// (carModel id, binary enum name, setup folder / shared-memory name, name, class, year)
type CarRow = (u32, &'static str, &'static str, &'static str, &'static str, u32);

pub const CARS: &[CarRow] = &[
    (0, "Porsche_991_GT3_R", "porsche_991_gt3_r", "Porsche 911 GT3 R", "GT3", 2018),
    (1, "Mercedes_AMG_GT3", "mercedes_amg_gt3", "Mercedes-AMG GT3", "GT3", 2015),
    (2, "Ferrari_488_GT3", "ferrari_488_gt3", "Ferrari 488 GT3", "GT3", 2018),
    (3, "Audi_R8_LMS", "audi_r8_lms", "Audi R8 LMS", "GT3", 2015),
    (4, "Lamborghini_Huracan_GT3", "lamborghini_huracan_gt3", "Lamborghini Huracán GT3", "GT3", 2015),
    (5, "Mclaren_650s_GT3", "mclaren_650s_gt3", "McLaren 650S GT3", "GT3", 2015),
    (6, "Nissan_GT_R_Nismo_GT3_2018", "nissan_gt_r_gt3_2018", "Nissan GT-R Nismo GT3 2018", "GT3", 2018),
    (7, "BMW_M6_GT3", "bmw_m6_gt3", "BMW M6 GT3", "GT3", 2017),
    (8, "Bentley_Continental_GT3_2018", "bentley_continental_gt3_2018", "Bentley Continental GT3 2018", "GT3", 2018),
    (9, "Porsche_991II_GT3_Cup", "porsche_991ii_gt3_cup", "Porsche 911 II GT3 Cup", "Cup", 2017),
    (10, "Nissan_GT_R_Nismo_GT3_2017", "nissan_gt_r_gt3_2017", "Nissan GT-R Nismo GT3 2015", "GT3", 2015),
    (11, "Bentley_Continental_GT3_2016", "bentley_continental_gt3_2016", "Bentley Continental GT3 2015", "GT3", 2015),
    (12, "Aston_Martin_Vantage_V12_GT3", "amr_v12_vantage_gt3", "Aston Martin V12 Vantage GT3", "GT3", 2013),
    (13, "Lamborghini_Gallardo_R_EX", "lamborghini_gallardo_rex", "Reiter Engineering R-EX GT3", "GT3", 2017),
    (14, "Jaguar_G3", "jaguar_g3", "Emil Frey Jaguar G3", "GT3", 2012),
    (15, "Lexus_RC_F_GT3", "lexus_rc_f_gt3", "Lexus RC F GT3", "GT3", 2016),
    (16, "Lamborghini_Huracan_GT3_Evo", "lamborghini_huracan_gt3_evo", "Lamborghini Huracán GT3 Evo", "GT3", 2019),
    (17, "Honda_NSX_GT3", "honda_nsx_gt3", "Honda NSX GT3", "GT3", 2017),
    (18, "Lamborghini_Huracan_SuperTrofeo", "lamborghini_huracan_st", "Lamborghini Huracán Super Trofeo", "ST", 2015),
    (19, "Audi_R8_LMS_Evo", "audi_r8_lms_evo", "Audi R8 LMS Evo", "GT3", 2019),
    (20, "Aston_Martin_Vantage_V8_GT3", "amr_v8_vantage_gt3", "Aston Martin V8 Vantage GT3", "GT3", 2019),
    (21, "Honda_NSX_GT3_Evo", "honda_nsx_gt3_evo", "Honda NSX GT3 Evo", "GT3", 2019),
    (22, "Mclaren_720s_GT3", "mclaren_720s_gt3", "McLaren 720S GT3", "GT3", 2019),
    (23, "Porsche_991II_GT3_R", "porsche_991ii_gt3_r", "Porsche 911 II GT3 R", "GT3", 2019),
    (24, "Ferrari_488_GT3_Evo", "ferrari_488_gt3_evo", "Ferrari 488 GT3 Evo", "GT3", 2020),
    (25, "Mercedes_AMG_GT3_Evo", "mercedes_amg_gt3_evo", "Mercedes-AMG GT3 Evo", "GT3", 2020),
    (26, "Ferrari_488_Challenge_Evo", "ferrari_488_challenge_evo", "Ferrari 488 Challenge Evo", "CHL", 2020),
    (27, "BMW_M2_CS_Racing", "bmw_m2_cs_racing", "BMW M2 CS Racing", "TCX", 2020),
    (28, "Porsche_992_GT3_Cup", "porsche_992_gt3_cup", "Porsche 992 GT3 Cup", "Cup", 2021),
    (29, "Lamborghini_Huracan_SuperTrofeo_Evo2", "lamborghini_huracan_st_evo2", "Lamborghini Huracán Super Trofeo Evo2", "ST", 2021),
    (30, "BMW_M4_GT3", "bmw_m4_gt3", "BMW M4 GT3", "GT3", 2021),
    (31, "Audi_R8_LMS_Evo_II", "audi_r8_lms_evo_ii", "Audi R8 LMS Evo II", "GT3", 2022),
    (32, "Ferrari_296_GT3", "ferrari_296_gt3", "Ferrari 296 GT3", "GT3", 2023),
    (33, "Lamborghini_Huracan_GT3_Evo2", "lamborghini_huracan_gt3_evo2", "Lamborghini Huracán GT3 Evo2", "GT3", 2023),
    (34, "Porsche_992_GT3_R", "porsche_992_gt3_r", "Porsche 992 GT3 R", "GT3", 2023),
    (35, "Mclaren_720s_GT3_Evo", "mclaren_720s_gt3_evo", "McLaren 720S GT3 Evo", "GT3", 2023),
    (36, "Ford_Mustang_GT3", "ford_mustang_gt3", "Ford Mustang GT3", "GT3", 2024),
    (50, "Alpine_A110_GT4", "alpine_a110_gt4", "Alpine A110 GT4", "GT4", 2018),
    (51, "Aston_Martin_Vantage_GT4", "amr_v8_vantage_gt4", "Aston Martin Vantage GT4", "GT4", 2018),
    (52, "Audi_R8_lms_GT4", "audi_r8_gt4", "Audi R8 LMS GT4", "GT4", 2018),
    (53, "BMW_M4_GT4", "bmw_m4_gt4", "BMW M4 GT4", "GT4", 2018),
    (55, "Chevrolet_Camaro_GT4", "chevrolet_camaro_gt4r", "Chevrolet Camaro GT4.R", "GT4", 2017),
    (56, "Ginetta_G55_GT4", "ginetta_g55_gt4", "Ginetta G55 GT4", "GT4", 2012),
    (57, "Ktm_Xbow_GT4", "ktm_xbow_gt4", "KTM X-Bow GT4", "GT4", 2016),
    (58, "Maserati_MC_GT4", "maserati_mc_gt4", "Maserati MC GT4", "GT4", 2016),
    (59, "Mclaren_570s_GT4", "mclaren_570s_gt4", "McLaren 570S GT4", "GT4", 2016),
    (60, "Mercedes_AMG_GT4", "mercedes_amg_gt4", "Mercedes-AMG GT4", "GT4", 2016),
    (61, "Porsche_718_Cayman_GT4_MR", "porsche_718_cayman_gt4_mr", "Porsche 718 Cayman GT4 MR", "GT4", 2019),
    (80, "Audi_R8_LMS_GT2", "audi_r8_lms_gt2", "Audi R8 LMS GT2", "GT2", 2021),
    (82, "Ktm_Xbow_GT2", "ktm_xbow_gt2", "KTM X-Bow GT2", "GT2", 2021),
    (83, "Maserati_MC20_GT2", "maserati_mc20_gt2", "Maserati MC20 GT2", "GT2", 2023),
    (84, "Mercedes_AMG_GT2", "mercedes_amg_gt2", "Mercedes-AMG GT2", "GT2", 2023),
    (85, "Porsche_991_GT2_RS_MR", "porsche_991_gt2_rs_mr", "Porsche 911 GT2 RS CS Evo", "GT2", 2023),
    (86, "Porsche_935", "porsche_935", "Porsche 935", "GT2", 2019),
];

/// (id, name, country, length m, pit boxes): ACC's documented track list.
type TrackRow = (&'static str, &'static str, &'static str, u32, u32);

pub const TRACKS: &[TrackRow] = &[
    ("barcelona", "Barcelona", "Spain", 4655, 29),
    ("brands_hatch", "Brands Hatch", "Great Britain", 3908, 32),
    ("cota", "Circuit of the Americas", "USA", 5513, 30),
    ("donington", "Donington Park", "Great Britain", 4020, 37),
    ("hungaroring", "Hungaroring", "Hungary", 4381, 27),
    ("imola", "Imola", "Italy", 4959, 30),
    ("indianapolis", "Indianapolis", "USA", 4167, 30),
    ("kyalami", "Kyalami", "South Africa", 4522, 40),
    ("laguna_seca", "Laguna Seca", "USA", 3602, 30),
    ("misano", "Misano", "Italy", 4226, 30),
    ("monza", "Monza", "Italy", 5793, 29),
    ("mount_panorama", "Mount Panorama", "Australia", 6213, 36),
    ("nurburgring", "Nürburgring", "Germany", 5137, 30),
    ("nurburgring_24h", "Nürburgring 24h", "Germany", 25378, 50),
    ("oulton_park", "Oulton Park", "Great Britain", 4307, 28),
    ("paul_ricard", "Paul Ricard", "France", 5770, 33),
    ("red_bull_ring", "Red Bull Ring", "Austria", 4318, 50),
    ("silverstone", "Silverstone", "Great Britain", 5891, 36),
    ("snetterton", "Snetterton", "Great Britain", 4779, 26),
    ("spa", "Spa-Francorchamps", "Belgium", 7004, 82),
    ("suzuka", "Suzuka", "Japan", 5807, 51),
    ("valencia", "Valencia", "Spain", 4005, 29),
    ("watkins_glen", "Watkins Glen", "USA", 5552, 30),
    ("zandvoort", "Zandvoort", "Netherlands", 4259, 25),
    ("zolder", "Zolder", "Belgium", 4011, 34),
];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Car {
    /// ACC's carModel number (what seasonEntity.json holds).
    pub model: u32,
    /// Setup folder / shared-memory name; laps are recorded under it.
    pub id: String,
    pub name: String,
    pub class: String,
    pub year: u32,
    pub stats: CarStats,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Track {
    pub id: String,
    pub name: String,
    pub country: String,
    pub length_m: Option<u32>,
    pub pits: Option<u32>,
}

/// Cars whose enum name is in the binary (all of them when it cannot be read).
pub fn cars_in(exe: Option<&[u8]>) -> Vec<Car> {
    let has = |name: &str| exe.is_none_or(|b| contains(b, format!("ECarModelType::{name}").as_bytes()));
    CARS.iter()
        .filter(|r| has(r.1))
        .map(|&(model, _, id, name, class, year)| Car { model, id: id.into(), name: name.into(), class: class.into(), year, stats: CarStats::default() })
        .collect()
}

/// An enum name followed by anything but another name character ("Porsche_935"
/// must not match inside "Porsche_935X").
fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).enumerate().any(|(i, w)| w == needle && hay.get(i + needle.len()).is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_')))
}

/// The tracks with a folder in `AC2/Content/Cache`; a folder not in the table
/// is listed under its own name.
pub fn tracks_in(folders: &[String]) -> Vec<Track> {
    let mut v: Vec<Track> = folders
        .iter()
        .map(|f| match TRACKS.iter().find(|t| t.0.eq_ignore_ascii_case(f)) {
            Some(&(id, name, country, len, pits)) => Track { id: id.into(), name: name.into(), country: country.into(), length_m: Some(len), pits: Some(pits) },
            None => Track { id: f.clone(), name: f.replace('_', " "), country: String::new(), length_m: None, pits: None },
        })
        .collect();
    v.sort_by_key(|t| t.name.to_lowercase());
    v
}

fn dirs(p: &Path) -> Vec<String> {
    std::fs::read_dir(p).map(|r| r.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

type Catalogue = (Vec<Car>, Vec<Track>);
static CATALOGUE: Mutex<Option<(PathBuf, Option<SystemTime>, Catalogue)>> = Mutex::new(None);

/// Read once per install and binary version (the binary is 88 MB).
pub fn catalogue(root: &Path) -> Catalogue {
    let stamp = std::fs::metadata(root.join(EXE)).and_then(|m| m.modified()).ok();
    let mut c = CATALOGUE.lock().unwrap();
    if let Some((r, s, v)) = c.as_ref() {
        if r == root && *s == stamp {
            return v.clone();
        }
    }
    let exe = std::fs::read(root.join(EXE)).ok();
    let v = (cars_in(exe.as_deref()), tracks_in(&dirs(&root.join("AC2/Content/Cache"))));
    *c = Some((root.to_path_buf(), stamp, v.clone()));
    v
}

// ------------------------------------------------------------------ the file

/// The text encodings ACC's JSON files come in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enc {
    Utf8,
    Utf8Bom,
    Utf16,
    Utf16Bom,
}

pub fn decode(b: &[u8]) -> Option<(String, Enc)> {
    let utf16 = |b: &[u8]| -> Option<String> {
        if b.len() % 2 != 0 {
            return None;
        }
        String::from_utf16(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).ok()
    };
    if let Some(r) = b.strip_prefix(&[0xFF, 0xFE]) {
        return Some((utf16(r)?, Enc::Utf16Bom));
    }
    if let Some(r) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Some((String::from_utf8(r.to_vec()).ok()?, Enc::Utf8Bom));
    }
    // "{\0" : UTF-16LE without a BOM
    if b.len() >= 2 && b[1] == 0 && b[0] != 0 {
        return Some((utf16(b)?, Enc::Utf16));
    }
    Some((String::from_utf8(b.to_vec()).ok()?, Enc::Utf8))
}

pub fn encode(s: &str, e: Enc) -> Vec<u8> {
    let u16s = |s: &str| s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
    match e {
        Enc::Utf8 => s.as_bytes().to_vec(),
        Enc::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], s.as_bytes()].concat(),
        Enc::Utf16 => u16s(s),
        Enc::Utf16Bom => [vec![0xFF, 0xFE], u16s(s)].concat(),
    }
}

/// A JSON value with where it stands in the text (byte offsets).
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Obj(Vec<(String, Node)>, (usize, usize)),
    Arr(Vec<Node>, (usize, usize)),
    Str(String, (usize, usize)),
    Num(f64, (usize, usize)),
    Lit((usize, usize)),
}

impl Node {
    pub fn span(&self) -> (usize, usize) {
        match self {
            Node::Obj(_, s) | Node::Arr(_, s) | Node::Str(_, s) | Node::Num(_, s) | Node::Lit(s) => *s,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Node> {
        match self {
            Node::Obj(kv, _) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn str(&self) -> Option<&str> {
        match self {
            Node::Str(s, _) => Some(s),
            _ => None,
        }
    }

    fn num(&self) -> Option<f64> {
        match self {
            Node::Num(n, _) => Some(*n),
            _ => None,
        }
    }

    /// Any string under `key` anywhere in this value that is not empty.
    fn any_text(&self, key: &str) -> bool {
        match self {
            Node::Obj(kv, _) => kv.iter().any(|(k, v)| (k == key && v.str().is_some_and(|s| !s.trim().is_empty())) || v.any_text(key)),
            Node::Arr(v, _) => v.iter().any(|n| n.any_text(key)),
            _ => false,
        }
    }
}

/// Parse JSON keeping every value's byte span. Strict JSON, which is what
/// serde_json accepts too; None for anything else.
pub fn parse(text: &str) -> Option<Node> {
    let b = text.as_bytes();
    let mut i = 0;
    let n = value(text, b, &mut i)?;
    ws(b, &mut i);
    (i == b.len()).then_some(n)
}

fn ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn value(t: &str, b: &[u8], i: &mut usize) -> Option<Node> {
    ws(b, i);
    let start = *i;
    match *b.get(*i)? {
        b'{' => {
            *i += 1;
            let mut kv = Vec::new();
            ws(b, i);
            if b.get(*i) == Some(&b'}') {
                *i += 1;
                return Some(Node::Obj(kv, (start, *i)));
            }
            loop {
                ws(b, i);
                let Node::Str(k, _) = string(t, b, i)? else { return None };
                ws(b, i);
                (b.get(*i) == Some(&b':')).then_some(())?;
                *i += 1;
                kv.push((k, value(t, b, i)?));
                ws(b, i);
                match b.get(*i)? {
                    b',' => *i += 1,
                    b'}' => {
                        *i += 1;
                        return Some(Node::Obj(kv, (start, *i)));
                    }
                    _ => return None,
                }
            }
        }
        b'[' => {
            *i += 1;
            let mut v = Vec::new();
            ws(b, i);
            if b.get(*i) == Some(&b']') {
                *i += 1;
                return Some(Node::Arr(v, (start, *i)));
            }
            loop {
                v.push(value(t, b, i)?);
                ws(b, i);
                match b.get(*i)? {
                    b',' => *i += 1,
                    b']' => {
                        *i += 1;
                        return Some(Node::Arr(v, (start, *i)));
                    }
                    _ => return None,
                }
            }
        }
        b'"' => string(t, b, i),
        b't' | b'f' | b'n' => {
            let word = [&b"true"[..], b"false", b"null"].into_iter().find(|w| b[*i..].starts_with(w))?;
            *i += word.len();
            Some(Node::Lit((start, *i)))
        }
        _ => {
            while *i < b.len() && matches!(b[*i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                *i += 1;
            }
            let n: f64 = t.get(start..*i)?.parse().ok()?;
            Some(Node::Num(n, (start, *i)))
        }
    }
}

fn string(t: &str, b: &[u8], i: &mut usize) -> Option<Node> {
    let start = *i;
    (b.get(*i) == Some(&b'"')).then_some(())?;
    *i += 1;
    while *b.get(*i)? != b'"' {
        *i += if b[*i] == b'\\' { 2 } else { 1 };
    }
    *i += 1;
    let s: String = serde_json::from_str(t.get(start..*i)?).ok()?;
    Some(Node::Str(s, (start, *i)))
}

/// Where the pick goes in seasonEntity.json, as found in the file.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Found {
    /// Track id now in the file.
    pub track: Option<String>,
    /// carModel number of your car now in the file.
    pub car: Option<u32>,
    /// Why the car could not be found, if so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub car_note: Option<String>,
}

/// ACC's own file (seen on the game PC, 2026-12-04) holds one event, `events[0]`, with
/// the track and `carSet.cars`; older shapes have them at the top level.
fn event(root: &Node) -> &Node {
    match root.get("events") {
        Some(Node::Arr(v, _)) if !v.is_empty() => &v[0],
        _ => root,
    }
}

/// The track key: `trackName` (the binary's), else `track`.
fn track_node(root: &Node) -> Option<&Node> {
    let ev = event(root);
    ["trackName", "track"].iter().find_map(|k| ev.get(k).filter(|n| n.str().is_some()))
}

/// Your car's carModelType: the `cars` entry holding a non-empty `playerID`;
/// the only entry when there is one; otherwise none (it says why).
fn car_node(root: &Node) -> Result<&Node, String> {
    let ev = event(root);
    let Some(Node::Arr(cars, _)) = ev.get("cars").or_else(|| ev.get("carSet").and_then(|c| c.get("cars"))) else { return Err("seasonEntity.json has no car list".into()) };
    let mine: Vec<&Node> = cars.iter().filter(|c| c.any_text("playerID")).collect();
    let pick = match (mine.as_slice(), cars.as_slice()) {
        ([one], _) => *one,
        ([], [only]) => only,
        ([], _) => return Err(format!("none of the {} cars in seasonEntity.json is marked as yours", cars.len())),
        (more, _) => return Err(format!("{} cars in seasonEntity.json are marked as a player's", more.len())),
    };
    pick.get("carModelType").or_else(|| pick.get("info").and_then(|i| i.get("carModelType"))).filter(|n| n.num().is_some()).ok_or_else(|| "your car in seasonEntity.json has no carModelType".into())
}

pub fn found(text: &str) -> Found {
    let Some(root) = parse(text) else { return Found { car_note: Some("seasonEntity.json is not JSON laptrace can read".into()), ..Found::default() } };
    let (car, car_note) = match car_node(&root) {
        Ok(n) => (n.num().map(|v| v as u32), None),
        Err(e) => (None, Some(e)),
    };
    Found { track: track_node(&root).and_then(Node::str).map(str::to_string), car, car_note }
}

/// What the Drive panel sends.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Pick {
    pub car: Option<String>,
    pub track: Option<String>,
    /// "practice" / "race": which ACC menu to open; not written (see `edit`).
    #[serde(default)]
    #[allow(dead_code)]
    pub mode: Option<String>,
    /// Session type, lengths and AI (#143), written into menuSettings.json.
    #[serde(default)]
    pub session: Option<accsession::Session>,
}

/// The file with the pick in it. Only the two values change; every other byte
/// stays. Returns the new text and what changed ("Track: spa → monza").
pub fn edit(text: &str, track: Option<&str>, car: Option<u32>) -> Result<(String, Vec<String>), String> {
    let root = parse(text).ok_or("seasonEntity.json is not JSON laptrace can read; nothing was written")?;
    let mut cuts: Vec<((usize, usize), String)> = Vec::new();
    let mut changed = Vec::new();
    if let Some(t) = track {
        let n = track_node(&root).ok_or("seasonEntity.json has no trackName; pick the track in ACC")?;
        let old = n.str().unwrap_or_default();
        if old != t {
            cuts.push((n.span(), serde_json::to_string(t).unwrap()));
            changed.push(format!("Track: {old} → {t}"));
        }
    }
    if let Some(m) = car {
        let n = car_node(&root).map_err(|e| format!("{e}; pick the car in ACC"))?;
        let old = n.num().unwrap_or_default();
        if old != f64::from(m) {
            cuts.push((n.span(), m.to_string()));
            changed.push(format!("Car: {} → {}", model_name(old as u32), model_name(m)));
        }
    }
    cuts.sort_by_key(|(s, _)| std::cmp::Reverse(s.0));
    let mut out = text.to_string();
    for ((a, b), v) in cuts {
        out.replace_range(a..b, &v);
    }
    Ok((out, changed))
}

fn model_name(m: u32) -> String {
    CARS.iter().find(|r| r.0 == m).map_or_else(|| format!("car {m}"), |r| r.3.to_string())
}

// ------------------------------------------------------------------ files

#[derive(Clone, Debug)]
pub struct Dirs {
    pub root: PathBuf,
    /// `Documents/Assetto Corsa Competizione` in ACC's prefix, once ACC made it.
    pub docs: Option<PathBuf>,
    pub backups: PathBuf,
}

/// ACC's install folder: LAPTRACE_ACC_ROOT, else the first Steam library that has it.
fn find_root() -> PathBuf {
    if let Some(p) = std::env::var_os(ROOT_ENV) {
        return PathBuf::from(p);
    }
    crate::platform::steam_app_dir("Assetto Corsa Competizione")
}

impl Dirs {
    fn new(app: &crate::Shared) -> Dirs {
        Dirs {
            root: find_root(),
            docs: crate::setupwrite::steam_documents(DOCS_ENV, APP_ID, "Assetto Corsa Competizione"),
            backups: app.db_path.parent().map(Path::to_path_buf).unwrap_or_default().join("acc-backups"),
        }
    }

    /// Why pre-select cannot write, if so.
    pub fn blocked(&self) -> Option<String> {
        match &self.docs {
            None => Some("Start ACC once: its Documents folder does not exist yet, so laptrace cannot pre-select. Launch still starts ACC.".into()),
            Some(d) if !d.join(SEASON).is_file() => Some("Drive one session in ACC once: seasonEntity.json, where ACC keeps the last car and track, is written then.".into()),
            _ => None,
        }
    }
}

fn read_season(d: &Dirs) -> Option<(Vec<u8>, String, Enc)> {
    let b = std::fs::read(d.docs.as_ref()?.join(SEASON)).ok()?;
    let (t, e) = decode(&b)?;
    Some((b, t, e))
}

/// The pick checked against the catalogue: (track id, carModel).
fn resolve(p: &Pick, cat: &Catalogue) -> Result<(Option<String>, Option<u32>), String> {
    let car = match &p.car {
        Some(c) => Some(cat.0.iter().find(|x| x.id.eq_ignore_ascii_case(c)).ok_or(format!("The car {c} is not in ACC."))?.model),
        None => None,
    };
    let track = match &p.track {
        Some(t) => Some(cat.1.iter().find(|x| x.id.eq_ignore_ascii_case(t)).ok_or(format!("The track {t} is not in ACC."))?.id.clone()),
        None => None,
    };
    Ok((track, car))
}

/// What a launch would change. Writes nothing.
pub fn preview(d: &Dirs, p: &Pick) -> Result<Vec<String>, String> {
    if let Some(b) = d.blocked() {
        return Err(b);
    }
    let (track, car) = resolve(p, &catalogue(&d.root))?;
    let (_, text, _) = read_season(d).ok_or("seasonEntity.json could not be read")?;
    let mut lines = edit(&text, track.as_deref(), car)?.1;
    if let Some(se) = session_of(p, track.as_deref()) {
        let (_, text, _) = read_menu(d).ok_or("menuSettings.json could not be read")?;
        lines.extend(accsession::edit_menu(&text, &se, track.as_deref())?.1);
    }
    Ok(lines)
}

/// The pick's session, in ACC's limits for its track.
fn session_of(p: &Pick, track: Option<&str>) -> Option<accsession::Session> {
    let pits = track.and_then(|t| TRACKS.iter().find(|r| r.0.eq_ignore_ascii_case(t))).map(|r| r.4);
    p.session.as_ref().map(|s| s.clamped(pits))
}

fn read_menu(d: &Dirs) -> Option<(Vec<u8>, String, Enc)> {
    let b = std::fs::read(d.docs.as_ref()?.join(accsession::MENU)).ok()?;
    let (t, e) = decode(&b)?;
    Some((b, t, e))
}

/// Back the file up, write the pick, read it back.
pub fn prepare(d: &Dirs, cat: &Catalogue, p: &Pick, running: bool) -> Result<Written, String> {
    if running {
        return Err("ACC is running. Close it first.".into());
    }
    let (track, car) = resolve(p, cat)?;
    let (before, text, enc) = read_season(d).ok_or("seasonEntity.json could not be read")?;
    let (new, _) = edit(&text, track.as_deref(), car)?;
    // (file, old bytes, new bytes): both edits are worked out before anything is written
    let mut files: Vec<(&str, Vec<u8>, Vec<u8>)> = Vec::new();
    if new != text {
        files.push((SEASON, before, encode(&new, enc)));
    }
    let session = session_of(p, track.as_deref());
    if let Some(se) = &session {
        let (mb, mt, me) = read_menu(d).ok_or("menuSettings.json could not be read")?;
        let (mnew, _) = accsession::edit_menu(&mt, se, track.as_deref())?;
        if mnew != mt {
            files.push((accsession::MENU, mb, encode(&mnew, me)));
        }
    }
    if files.is_empty() {
        return Ok(Written { backup: None, changed: vec![] });
    }
    let mut ts = now_ms();
    while d.backups.join(ts.to_string()).exists() {
        ts += 1;
    }
    let dir = d.backups.join(ts.to_string());
    for (rel, old, _) in &files {
        let to = dir.join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).and_then(|_| std::fs::write(&to, old)).map_err(|e| format!("backup: {e}"))?;
    }
    for (rel, _, bytes) in &files {
        let path = d.docs.as_ref().unwrap().join(rel);
        let tmp = path.with_extension("laptrace-tmp");
        std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| format!("write {rel}: {e}"))?;
    }
    let back = read_season(d).map(|(_, t, _)| found(&t));
    let want = |f: &Found| track.as_ref().is_none_or(|t| f.track.as_ref() == Some(t)) && car.is_none_or(|c| f.car == Some(c));
    let menu_ok = session.as_ref().is_none_or(|se| read_menu(d).and_then(|(_, t, _)| accsession::menu_now(&t).session).is_some_and(|m| m.kind == se.kind));
    if !back.as_ref().is_some_and(want) || !menu_ok {
        return Err(format!("ACC's config did not read back as written; the old files are in {}", dir.display()));
    }
    Ok(Written { backup: Some(ts), changed: files.iter().map(|f| f.0.to_string()).collect() })
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn acc_running() -> bool {
    crate::platform::any_process(is_acc)
}

fn is_acc(cmdline: &str) -> bool {
    let c = cmdline.to_lowercase().replace('\\', "/");
    c.contains("ac2-win64-shipping.exe") || c.split(['\0', '/', ' ']).any(|p| p == "acc.exe")
}

// ------------------------------------------------------------------ launch

pub fn launch_command(own: &dyn Fn(&str) -> Option<String>, manager: &BTreeMap<String, String>) -> Vec<String> {
    let mut cmd = evolaunch::launch_command(own, manager);
    cmd.pop();
    cmd.push(APP_ID.to_string());
    cmd
}

static LAUNCHED: Mutex<Option<u64>> = Mutex::new(None);

fn launch() -> Result<u64, String> {
    let cmd = crate::platform::steam_applaunch(
        || {
            let manager = std::process::Command::new("systemctl")
                .args(["--user", "show-environment"])
                .output()
                .map(|o| evolaunch::parse_env(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default();
            launch_command(&|k| std::env::var(k).ok(), &manager)
        },
        APP_ID,
        &[],
    );
    let out = std::process::Command::new(&cmd[0]).args(&cmd[1..]).stdin(std::process::Stdio::null()).output().map_err(|e| format!("{}: {e}", cmd[0]))?;
    if !out.status.success() {
        return Err(format!("{} failed: {}", cmd.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    let t = now_ms();
    *LAUNCHED.lock().unwrap() = Some(t);
    Ok(t)
}

// ------------------------------------------------------------------ laps

/// Per car (lower-case setup name): what laptrace recorded in ACC.
pub fn car_stats(db: &Path) -> BTreeMap<String, CarStats> {
    let Ok(conn) = crate::store::open(db) else { return BTreeMap::new() };
    let mut laps: BTreeMap<String, Vec<evostats::Lap>> = BTreeMap::new();
    if let Ok(mut st) = conn.prepare("SELECT car, track, layout, lap_ms, valid = 1 AND kind = 'timed' AND excluded = 0, recorded_at FROM laps WHERE game = 'acc' AND source = 'player'") {
        let rows = st.query_map([], |r| {
            Ok(evostats::Lap { car: r.get(0)?, track: r.get(1)?, layout: r.get(2)?, lap_ms: r.get(3)?, valid_timed: r.get::<_, i64>(4)? != 0, recorded_at: r.get(5)?, m: 0.0 })
        });
        for l in rows.into_iter().flatten().flatten() {
            laps.entry(l.car.to_lowercase()).or_default().push(l);
        }
    }
    laps.into_iter().map(|(id, v)| (id.clone(), evostats::stats(&id, &v, &[], &[]))).collect()
}

// ------------------------------------------------------------------ http

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    /// The install was found (it has the Cache folder).
    pub found: bool,
    /// Pre-select can write.
    pub writable: bool,
    /// Why not, if so.
    pub note: Option<String>,
    pub running: bool,
    pub launched_at: Option<u64>,
    pub cars: Vec<Car>,
    pub tracks: Vec<Track>,
    /// What seasonEntity.json holds now.
    pub current: Found,
    pub backups: Vec<u64>,
    /// The session to show: the last one picked here, else the menu's.
    pub session: accsession::Session,
    /// What menuSettings.json holds now.
    pub menu: accsession::MenuNow,
}

fn status(d: &Dirs, db: &Path) -> Status {
    let (mut cars, tracks) = catalogue(&d.root);
    let stats = car_stats(db);
    for c in &mut cars {
        if let Some(s) = stats.get(&c.id) {
            c.stats = s.clone();
        }
    }
    cars.sort_by(|a, b| b.stats.driven().cmp(&a.stats.driven()).then_with(|| b.year.cmp(&a.year)).then_with(|| a.name.cmp(&b.name)));
    let note = d.blocked();
    let menu = read_menu(d).map(|(_, t, _)| accsession::menu_now(&t)).unwrap_or_default();
    Status {
        found: d.root.join("AC2/Content/Cache").is_dir(),
        writable: note.is_none(),
        note,
        running: acc_running(),
        launched_at: *LAUNCHED.lock().unwrap(),
        current: read_season(d).map(|(_, t, _)| found(&t)).unwrap_or_default(),
        cars,
        tracks,
        backups: evolaunch::backups(&d.backups),
        session: accsession::load_last(db).or_else(|| menu.session.clone()).unwrap_or_default(),
        menu,
    }
}

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/acc/launch", get(status_http).post(launch_http))
        .route("/api/acc/preview", post(preview_http))
        .route("/api/acc/restore", post(restore_http))
}

type Err = (StatusCode, String);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<Json<T>, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::CONFLICT, e.to_string()))?.map(Json).map_err(|e| (StatusCode::CONFLICT, e))
}

async fn status_http(State(app): State<crate::Shared>) -> Result<Json<Status>, Err> {
    blocking(move || Ok(status(&Dirs::new(&app), &app.db_path))).await
}

async fn preview_http(State(app): State<crate::Shared>, Json(p): Json<Pick>) -> Result<Json<Vec<String>>, Err> {
    blocking(move || preview(&Dirs::new(&app), &p)).await
}

async fn restore_http(State(app): State<crate::Shared>) -> Result<Json<Written>, Err> {
    blocking(move || {
        if acc_running() {
            return Err("ACC is running. Close it first.".into());
        }
        let d = Dirs::new(&app);
        let saved = d.docs.clone().ok_or("ACC's Documents folder does not exist yet.")?;
        evolaunch::restore(&evolaunch::Dirs { saved, backups: d.backups, since_ms: 0 }, false)
    })
    .await
}

#[derive(Clone, Debug, Serialize)]
struct Launched {
    launched_at: u64,
    /// The pick was written into seasonEntity.json.
    preselected: bool,
    note: Option<String>,
    #[serde(flatten)]
    written: Written,
}

async fn launch_http(State(app): State<crate::Shared>, Json(p): Json<Pick>) -> Result<Json<Launched>, Err> {
    let connected = {
        let l = app.live.lock().unwrap();
        l.game.is_some() && l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2))
    };
    blocking(move || {
        if connected {
            return Err("A game is already connected to laptrace.".into());
        }
        if acc_running() {
            return Err("ACC is running already.".into());
        }
        if evolaunch::evo_running() || crate::aclaunch::ac_running() {
            return Err("EVO or AC is running. Close it first.".into());
        }
        let d = Dirs::new(&app);
        let note = d.blocked();
        if let Some(se) = &p.session {
            accsession::save_last(&app.db_path, se);
        }
        let written = match &note {
            None => prepare(&d, &catalogue(&d.root), &p, false)?,
            Some(_) => Written { backup: None, changed: vec![] },
        };
        // a test copy of the Documents folder: write there, never start the game
        if std::env::var_os(DOCS_ENV).is_some() {
            return Err(format!("{DOCS_ENV} is set, so seasonEntity.json was written there and ACC was not started."));
        }
        Ok(Launched { launched_at: launch()?, preselected: note.is_none(), note, written })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic seasonEntity.json: the keys the binary's serializer names,
    /// in ACC's tab-indented, CRLF style. Not a file ACC wrote.
    const SEASON_JSON: &str = include_str!("../testdata/acc/seasonEntity.json");

    fn cat() -> Catalogue {
        (cars_in(None), tracks_in(&["spa".into(), "monza".into(), "nurburgring_24h".into(), "new_track".into()]))
    }

    #[test]
    fn ids_follow_the_binary_enum_order() {
        // the enum lists GT3 0.., GT4 from 50 and GT2 from 80 in id order,
        // with two unreleased cars (54 Ekris M4 GT4, 81 Brabham BT62) left out
        let ids: Vec<u32> = CARS.iter().map(|r| r.0).collect();
        let mut expect: Vec<u32> = (0..=36).chain(50..=61).chain(80..=86).collect();
        expect.retain(|i| *i != 54 && *i != 81);
        assert_eq!(ids, expect);
        let keys: std::collections::BTreeSet<_> = CARS.iter().map(|r| r.2).collect();
        assert_eq!(keys.len(), CARS.len());
    }

    #[test]
    fn cars_are_the_ones_the_binary_names() {
        let exe = b"..ECarModelType::Porsche_935\0ECarModelType::BMW_M4_GT3\0ECarModelType::BMW_M4_GT4X\0";
        let ids: Vec<u32> = cars_in(Some(exe)).iter().map(|c| c.model).collect();
        assert_eq!(ids, vec![30, 86]);
        assert_eq!(cars_in(None).len(), CARS.len());
    }

    #[test]
    fn tracks_come_from_the_cache_folders() {
        let t = cat().1;
        assert_eq!(t.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["monza", "new_track", "nurburgring_24h", "spa"]);
        assert_eq!(t[3].name, "Spa-Francorchamps");
        assert_eq!(t[3].pits, Some(82));
        assert_eq!((t[1].name.as_str(), t[1].pits), ("new track", None));
    }

    #[test]
    fn every_encoding_round_trips_byte_for_byte() {
        for e in [Enc::Utf8, Enc::Utf8Bom, Enc::Utf16, Enc::Utf16Bom] {
            let bytes = encode(SEASON_JSON, e);
            let (t, got) = decode(&bytes).unwrap();
            assert_eq!(got, e);
            assert_eq!(t, SEASON_JSON);
            assert_eq!(encode(&t, got), bytes);
        }
    }

    #[test]
    fn parser_agrees_with_serde_and_finds_the_values() {
        let n = parse(SEASON_JSON).unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(SEASON_JSON).is_ok());
        let f = found(SEASON_JSON);
        assert_eq!(f, Found { track: Some("misano".into()), car: Some(23), car_note: None });
        let (a, b) = n.get("trackName").unwrap().span();
        assert_eq!(&SEASON_JSON[a..b], "\"misano\"");
        assert!(parse("{\"a\": [1, 2,]}").is_none());
        assert!(parse("{\"a\": \"x\\\"y\", \"b\": -1.5e3, \"c\": [true, false, null, {}]}").is_some());
    }

    #[test]
    fn edit_changes_only_track_and_car() {
        let (new, changed) = edit(SEASON_JSON, Some("spa"), Some(34)).unwrap();
        assert_eq!(changed, ["Track: misano → spa", "Car: Porsche 911 II GT3 R → Porsche 992 GT3 R"]);
        assert_eq!(found(&new), Found { track: Some("spa".into()), car: Some(34), car_note: None });
        // the same file with those two values swapped by hand
        let want = SEASON_JSON.replacen("\"trackName\": \"misano\"", "\"trackName\": \"spa\"", 1).replacen("\"carModelType\": 23", "\"carModelType\": 34", 1);
        assert_eq!(new, want);
        // the AI car's model stays
        assert!(new.contains("\"carModelType\": 25"));
        // and back again is the original, byte for byte
        let (back, _) = edit(&new, Some("misano"), Some(23)).unwrap();
        assert_eq!(back, SEASON_JSON);
    }

    #[test]
    fn edit_in_utf16_keeps_the_encoding() {
        let bytes = encode(SEASON_JSON, Enc::Utf16Bom);
        let (t, e) = decode(&bytes).unwrap();
        let (new, _) = edit(&t, Some("monza"), None).unwrap();
        let out = encode(&new, e);
        assert_eq!(&out[..2], &[0xFF, 0xFE]);
        assert_eq!(found(&decode(&out).unwrap().0).track.as_deref(), Some("monza"));
    }

    #[test]
    fn same_pick_changes_nothing() {
        let (new, changed) = edit(SEASON_JSON, Some("misano"), Some(23)).unwrap();
        assert!(changed.is_empty());
        assert_eq!(new, SEASON_JSON);
    }

    #[test]
    fn missing_keys_are_refused_not_added() {
        let no_track = "{\"cars\": [{\"carModelType\": 1, \"drivers\": [{\"playerID\": \"S1\"}]}]}";
        assert!(edit(no_track, Some("spa"), None).unwrap_err().contains("no trackName"));
        assert_eq!(edit(no_track, None, Some(2)).unwrap().0, no_track.replace(": 1,", ": 2,"));
        let two = "{\"trackName\": \"spa\", \"cars\": [{\"carModelType\": 1}, {\"carModelType\": 2}]}";
        assert!(edit(two, None, Some(3)).unwrap_err().contains("none of the 2 cars"));
        let one = "{\"trackName\": \"spa\", \"cars\": [{\"carModelType\": 1}]}";
        assert_eq!(found(one).car, Some(1));
        assert!(edit("not json", Some("spa"), None).is_err());
    }

    #[test]
    fn resolve_checks_the_catalogue() {
        let c = cat();
        assert_eq!(resolve(&Pick { car: Some("porsche_992_gt3_r".into()), track: Some("SPA".into()), mode: None, session: None }, &c).unwrap(), (Some("spa".into()), Some(34)));
        assert!(resolve(&Pick { car: Some("nope".into()), ..Pick::default() }, &c).is_err());
        assert!(resolve(&Pick { track: Some("imola".into()), ..Pick::default() }, &c).is_err());
    }

    #[test]
    fn prepare_backs_up_writes_and_reads_back() {
        let tmp = std::env::temp_dir().join(format!("laptrace-acclaunch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let docs = tmp.join("docs");
        std::fs::create_dir_all(docs.join("Config")).unwrap();
        let original = encode(SEASON_JSON, Enc::Utf16Bom);
        std::fs::write(docs.join(SEASON), &original).unwrap();
        let d = Dirs { root: tmp.join("root"), docs: Some(docs.clone()), backups: tmp.join("backups") };
        assert!(d.blocked().is_none());
        let p = Pick { car: Some("bmw_m4_gt3".into()), track: Some("spa".into()), mode: Some("race".into()), session: None };
        assert!(prepare(&d, &cat(), &p, true).unwrap_err().contains("running"));
        let w = prepare(&d, &cat(), &p, false).unwrap();
        let ts = w.backup.unwrap();
        assert_eq!(std::fs::read(tmp.join("backups").join(ts.to_string()).join(SEASON)).unwrap(), original);
        let now = std::fs::read(docs.join(SEASON)).unwrap();
        assert_eq!(&now[..2], &[0xFF, 0xFE]);
        assert_eq!(found(&decode(&now).unwrap().0), Found { track: Some("spa".into()), car: Some(30), car_note: None });
        // again: nothing to do, no second backup
        assert_eq!(prepare(&d, &cat(), &p, false).unwrap().backup, None);
        // restore puts the original back
        evolaunch::restore(&evolaunch::Dirs { saved: docs.clone(), backups: d.backups.clone(), since_ms: 0 }, false).unwrap();
        assert_eq!(std::fs::read(docs.join(SEASON)).unwrap(), original);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// The seasonEntity.json ACC wrote on the game PC (2026-12-04): UTF-16LE without a
    /// BOM, one event at Zolder, the McLaren 720S GT3 Evo.
    const REAL_SEASON: &[u8] = include_bytes!("../testdata/acc/seasonEntity.real.json");
    const REAL_MENU: &[u8] = include_bytes!("../testdata/acc/menuSettings.json");

    #[test]
    fn finds_track_and_car_in_acc_own_file() {
        let (t, e) = decode(REAL_SEASON).unwrap();
        assert_eq!(e, Enc::Utf16);
        assert_eq!(found(&t), Found { track: Some("zolder".into()), car: Some(35), car_note: None });
        let (new, changed) = edit(&t, Some("spa"), Some(30)).unwrap();
        assert_eq!(changed, ["Track: zolder → spa", "Car: McLaren 720S GT3 Evo → BMW M4 GT3"]);
        let want = t.replacen("\"trackName\": \"zolder\"", "\"trackName\": \"spa\"", 1).replacen("\"carModelType\": 35", "\"carModelType\": 30", 1);
        assert_eq!(new, want);
        let (back, _) = edit(&new, Some("zolder"), Some(35)).unwrap();
        assert_eq!(encode(&back, e), REAL_SEASON);
    }

    #[test]
    fn prepare_writes_the_session_into_the_menu() {
        let tmp = std::env::temp_dir().join(format!("laptrace-acclaunch-s-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let docs = tmp.join("docs");
        std::fs::create_dir_all(docs.join("Config")).unwrap();
        std::fs::write(docs.join(SEASON), REAL_SEASON).unwrap();
        std::fs::write(docs.join(accsession::MENU), REAL_MENU).unwrap();
        let d = Dirs { root: tmp.join("root"), docs: Some(docs.clone()), backups: tmp.join("backups") };
        let se = accsession::Session { kind: accsession::Kind::Race, race_min: 30, opponents: 99, ..accsession::Session::default() };
        let p = Pick { car: None, track: Some("spa".into()), mode: None, session: Some(se) };
        // no install here, so preview's catalogue has no Spa; prepare is given `cat()`
        assert!(preview(&d, &p).unwrap_err().contains("spa"));
        let w = prepare(&d, &cat(), &p, false).unwrap();
        assert_eq!(w.changed, [SEASON, accsession::MENU]);
        let menu = std::fs::read_to_string(docs.join(accsession::MENU)).unwrap();
        let m = accsession::menu_now(&menu).session.unwrap();
        // Spa has 82 pits, so 99 opponents is cut to ACC's 49
        assert_eq!((m.kind, m.race_min, m.opponents), (accsession::Kind::Race, 30, 49));
        assert_eq!(found(&decode(&std::fs::read(docs.join(SEASON)).unwrap()).unwrap().0).track.as_deref(), Some("spa"));
        // one backup holds both files, and restore puts both back
        let ts = w.backup.unwrap();
        assert_eq!(std::fs::read(d.backups.join(ts.to_string()).join(accsession::MENU)).unwrap(), REAL_MENU);
        evolaunch::restore(&evolaunch::Dirs { saved: docs.clone(), backups: d.backups.clone(), since_ms: 0 }, false).unwrap();
        assert_eq!(std::fs::read(docs.join(accsession::MENU)).unwrap(), REAL_MENU);
        assert_eq!(std::fs::read(docs.join(SEASON)).unwrap(), REAL_SEASON);
        // no menu file: refused before anything is written
        std::fs::remove_file(docs.join(accsession::MENU)).unwrap();
        assert!(prepare(&d, &cat(), &p, false).unwrap_err().contains("menuSettings.json"));
        assert_eq!(std::fs::read(docs.join(SEASON)).unwrap(), REAL_SEASON);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn blocked_until_acc_made_its_files() {
        let tmp = std::env::temp_dir().join(format!("laptrace-acclaunch-b-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let d = Dirs { root: tmp.clone(), docs: None, backups: tmp.join("b") };
        assert!(d.blocked().unwrap().starts_with("Start ACC once"));
        std::fs::create_dir_all(&tmp).unwrap();
        let d = Dirs { docs: Some(tmp.clone()), ..d };
        assert!(d.blocked().unwrap().contains("seasonEntity.json"));
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn acc_processes_and_launch_command() {
        assert!(is_acc("Z:\\games\\SteamLibrary\\steamapps\\common\\Assetto Corsa Competizione\\AC2\\Binaries\\Win64\\AC2-Win64-Shipping.exe\0"));
        assert!(is_acc("C:/x/acc.exe\0-foo"));
        assert!(!is_acc("/usr/bin/vacc.exe2"));
        assert!(!is_acc("AssettoCorsaEVO.exe"));
        let cmd = launch_command(&|_| None, &BTreeMap::new());
        assert_eq!(&cmd[cmd.len() - 3..], ["steam", "-applaunch", "805550"]);
    }
}
