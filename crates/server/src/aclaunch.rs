//! Assetto Corsa in the launcher (#148): pick car, skin, track, session, AI,
//! weather and time, write them into `Documents/Assetto Corsa/cfg/race.ini`
//! the way Content Manager (CM) does, and start the race through Steam.
//!
//! **Content** is read from the game folder (`content/cars`, `content/tracks`,
//! `content/weather`): the `ui_*.json` files, skin previews and track outlines.
//! Nothing there is ever written. The JSON files in the wild have raw line
//! breaks inside strings, trailing commas and broken encodings; `lenient`
//! takes them the way CM does.
//!
//! **race.ini** follows CM's own writer (gro-ove/actools,
//! `AcTools/Processes/Game.Properties.cs`): load the file, switch off
//! replay/online/benchmark, drop `CAR_1…`, `SESSION_*` and `CONDITION_*`, then
//! set the race. Every section and key CM wrote that we do not touch is kept.
//! `testdata/ac/race-cm.ini` is a file CM wrote on the game PC; the tests compare with it.
//!
//! **Starting**: on the game PC AC's `AssettoCorsa.exe` *is* CM, started by Steam in
//! Proton, and CM starts `acs.exe`. So laptrace asks Steam for AppID 244210
//! with CM's own URI `acmanager://race/config?configFile=<race.ini>`: CM reads
//! the file and starts `acs.exe` as it does for its own Drive button, with
//! the player's assists, control presets and weather. No Steam launch option has
//! to change, and `acs.exe` run outside Steam hangs on the game PC.

use crate::evolaunch::{self, Written};
use crate::evostats::{self, CarStats};
use axum::extract::{Path as UrlPath, State};
use axum::http::{header, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub const APP_ID: &str = "244210";
pub(crate) const DOCS_ENV: &str = "LAPTRACE_AC_DOCS";
pub(crate) const RACE_INI: &str = "cfg/race.ini";
/// Content is read again after this long (or when a content folder changes).
const CONTENT_TTL: Duration = Duration::from_secs(600);

// ------------------------------------------------------------------ race.ini

/// An ini file as CM reads and writes it: sections in order, keys in order,
/// comments dropped, CRLF, one blank line after each section.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ini {
    pub sections: Vec<(String, Vec<(String, String)>)>,
}

impl Ini {
    pub fn parse(text: &str) -> Ini {
        let mut ini = Ini::default();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.split(';').next().unwrap_or("").trim();
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
                if ini.section(name).is_none() {
                    ini.sections.push((name.to_string(), vec![]));
                }
                // a repeated section continues the first one
                let at = ini.sections.iter().position(|(n, _)| n == name).unwrap();
                let s = ini.sections.remove(at);
                ini.sections.push(s);
            } else if let (Some((k, v)), Some((_, keys))) = (line.split_once('='), ini.sections.last_mut()) {
                let (k, v) = (k.trim().to_string(), v.trim().to_string());
                match keys.iter_mut().find(|(x, _)| *x == k) {
                    Some(e) => e.1 = v,
                    None => keys.push((k, v)),
                }
            }
        }
        ini
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for (name, keys) in &self.sections {
            out.push_str(&format!("[{name}]\r\n"));
            for (k, v) in keys {
                out.push_str(&format!("{k}={v}\r\n"));
            }
            out.push_str("\r\n");
        }
        out
    }

    pub fn section(&self, name: &str) -> Option<&Vec<(String, String)>> {
        self.sections.iter().find(|(n, _)| n == name).map(|(_, k)| k)
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.section(section)?.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn num<T: std::str::FromStr>(&self, section: &str, key: &str) -> Option<T> {
        self.get(section, key)?.parse().ok()
    }

    fn keys(&mut self, section: &str) -> &mut Vec<(String, String)> {
        if let Some(i) = self.sections.iter().position(|(n, _)| n == section) {
            return &mut self.sections[i].1;
        }
        self.sections.push((section.to_string(), vec![]));
        &mut self.sections.last_mut().unwrap().1
    }

    pub fn set(&mut self, section: &str, key: &str, value: impl ToString) {
        let keys = self.keys(section);
        match keys.iter_mut().find(|(k, _)| k == key) {
            Some(e) => e.1 = value.to_string(),
            None => keys.push((key.to_string(), value.to_string())),
        }
    }

    /// Set only when the key is missing (what CM leaves to the file).
    pub(crate) fn keep_or(&mut self, section: &str, key: &str, value: impl ToString) {
        if self.get(section, key).is_none() {
            self.set(section, key, value);
        }
    }

    fn remove(&mut self, section: &str, key: &str) {
        if let Some((_, keys)) = self.sections.iter_mut().find(|(n, _)| n == section) {
            keys.retain(|(k, _)| k != key);
        }
    }

    /// Replace a section's keys, where it stands (or at the end).
    pub(crate) fn replace(&mut self, section: &str, keys: &[(&str, String)]) {
        *self.keys(section) = keys.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    }

    /// Drop the numbered sections `<prefix>_<n>` with n >= from.
    fn drop_numbered(&mut self, prefix: &str, from: u32) {
        self.sections.retain(|(n, _)| n.strip_prefix(prefix).and_then(|r| r.strip_prefix('_')).and_then(|r| r.parse::<u32>().ok()).is_none_or(|i| i < from));
    }
}

/// Seconds after midnight -> CM's SUN_ANGLE (13:00 is 0, 16 degrees an hour).
pub fn sun_angle(seconds: f64) -> f64 {
    16.0 * (seconds - 46_800.0) / 3_600.0
}

pub fn sun_seconds(angle: f64) -> f64 {
    angle * 3_600.0 / 16.0 + 46_800.0
}

/// CM's road temperature, from its source: time of day, air temperature and
/// the weather's TEMPERATURE_COEFF. Outside 8:00-18:00 it goes linearly
/// between those two ends through the night.
pub fn road_temperature(seconds: f64, ambient: f64, coef: f64) -> f64 {
    const MIN: f64 = 8.0 * 3_600.0;
    const MAX: f64 = 18.0 * 3_600.0;
    if !(MIN..=MAX).contains(&seconds) {
        let (a, b) = (road_temperature(MIN, ambient, coef), road_temperature(MAX, ambient, coef));
        let end = MAX - 86_400.0;
        let s = if seconds > MAX { seconds - 86_400.0 } else { seconds };
        return a + (b - a) * (s - MIN) / (end - MIN);
    }
    let t = (seconds / 3_600.0 - 7.0) * 0.04167;
    let c = if coef == 0.0 { 1.0 } else { coef };
    ambient * (1.0 + 5.33332 * c * (1.0 - t) * ((-6.0 * t).exp() * (6.0 * t).sin() + 0.25) * (0.9 * t).sin())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Practice,
    Race,
    /// Session types of #143 (sessiontypes.rs writes them all).
    Hotlap,
    Qualify,
    Weekend,
}

impl Mode {
    /// AI cars on track: a race, a qualifying, a race weekend.
    pub fn has_ai(self) -> bool {
        matches!(self, Mode::Race | Mode::Qualify | Mode::Weekend)
    }
}

/// What the Drive panel sends. Anything left out stays as race.ini has it.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Pick {
    pub mode: Option<Mode>,
    pub car: Option<String>,
    pub skin: Option<String>,
    /// "<track>|<layout>"
    pub track: Option<String>,
    pub laps: Option<u32>,
    /// Race length in minutes (race by time); 0 = by laps (#143).
    pub minutes: Option<u32>,
    /// Race weekend: practice and qualifying length, minutes (0 = left out); also a lone qualifying.
    pub practice_minutes: Option<u32>,
    pub qualify_minutes: Option<u32>,
    pub ai: Option<u32>,
    pub ai_level: Option<u32>,
    pub aggression: Option<u32>,
    pub start: Option<u32>,
    pub weather: Option<String>,
    /// "HH:MM"
    pub time: Option<String>,
    pub ambient: Option<i32>,
}

/// One AI car on the grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Bot {
    pub skin: String,
    pub driver: String,
    pub nationality: String,
    pub code: String,
}

/// A pick checked against the content, ready to write.
#[derive(Clone, Debug, PartialEq)]
pub struct Race {
    pub mode: Mode,
    pub car: String,
    pub skin: String,
    pub track: String,
    pub layout: String,
    pub geo: Option<(f64, f64)>,
    pub laps: u32,
    /// Race by time when > 0 (then `laps` is 0).
    pub minutes: u32,
    pub practice_minutes: u32,
    pub qualify_minutes: u32,
    pub ai_level: u32,
    pub aggression: u32,
    pub start: u32,
    pub bots: Vec<Bot>,
    /// Weather folder, CM's type number and TEMPERATURE_COEFF; None = as in the file.
    pub weather: Option<(String, Option<i32>)>,
    pub seconds: Option<f64>,
    pub ambient: Option<f64>,
    /// Air and road temperature are recalculated when set.
    pub road: Option<f64>,
}

/// race.ini with this race in it, written the way CM does.
pub fn edit(old: &Ini, r: &Race) -> Ini {
    let mut f = old.clone();
    // CM: ClearUpIniFile
    for s in ["BENCHMARK", "REPLAY", "REMOTE", "RESTART", "__PREVIEW_GENERATION"] {
        f.set(s, "ACTIVE", 0);
    }
    for k in ["__FEATURES", "__CM_EXTENDED"] {
        f.remove("REMOTE", k);
    }
    for k in ["__CM_DATE", "__CM_DATE_USE_TIME", "__CM_WEATHER_HUMIDITY", "__CM_WEATHER_PRESSURE"] {
        f.remove("LIGHTING", k);
    }
    f.remove("RACE", "__CM_CUSTOM_MODE");
    f.remove("OPTIONS", "__BACKGROUND_IMAGE");
    f.drop_numbered("CAR", 1);
    f.drop_numbered("SESSION", 0);
    f.drop_numbered("CONDITION", 0);
    f.sections.retain(|(n, _)| n != "EVENT" && n != "SPECIAL_EVENT");
    // CM: SetDefaultProperties
    f.set("HEADER", "VERSION", 2);
    f.set("HEADER", "__CM_FEATURE_SET", 2);
    f.set("LAP_INVALIDATOR", "ALLOWED_TYRES_OUT", -1);

    // CM: BasicProperties
    let moved = !f.get("RACE", "TRACK").unwrap_or("").eq_ignore_ascii_case(&r.track) || !f.get("RACE", "CONFIG_TRACK").unwrap_or("").eq_ignore_ascii_case(&r.layout);
    let skin = r.skin.to_lowercase();
    f.set("RACE", "MODEL", r.car.to_lowercase());
    f.set("RACE", "MODEL_CONFIG", "");
    f.set("RACE", "SKIN", &skin);
    f.set("RACE", "TRACK", r.track.to_lowercase());
    f.set("RACE", "CONFIG_TRACK", r.layout.to_lowercase());
    f.keep_or("RACE", "AI_LEVEL", 100);
    let driver = |k: &str| f.get("CAR_0", k).unwrap_or("").to_string();
    let (name, nationality, code) = (driver("DRIVER_NAME"), driver("NATIONALITY"), driver("NATION_CODE"));
    f.replace(
        "CAR_0",
        &[
            ("SETUP", String::new()),
            ("SKIN", skin),
            ("MODEL", "-".into()),
            ("MODEL_CONFIG", String::new()),
            ("BALLAST", "0".into()),
            ("RESTRICTOR", "0".into()),
            ("DRIVER_NAME", name),
            ("NATIONALITY", nationality),
            ("NATION_CODE", code),
        ],
    );
    f.keep_or("OPTIONS", "USE_MPH", 0);

    // CM: PracticeProperties / RaceProperties
    for (k, v) in [("RECORDING", "0"), ("PLAYING", "0"), ("LOAD", "0"), ("FILE", ""), ("ENABLED", "0")] {
        f.set("GHOST_CAR", k, v);
    }
    f.keep_or("GHOST_CAR", "SECONDS_ADVANTAGE", 0);
    f.replace("GROOVE", &[("VIRTUAL_LAPS", "10".into()), ("MAX_LAPS", "30".into()), ("STARTING_LAPS", "0".into())]);
    f.set("RACE", "CARS", r.bots.len() + 1);
    f.set("RACE", "DRIFT_MODE", 0);
    f.keep_or("RACE", "FIXED_SETUP", 0);
    f.keep_or("RACE", "PENALTIES", 1);
    f.keep_or("RACE", "JUMP_START_PENALTY", 0);

    // CM: ConditionProperties, WeatherDetails, TrackDetails
    if let Some(s) = r.seconds {
        f.remove("LIGHTING", "__CM_UNCLAMPED_SUN_ANGLE");
        f.set("LIGHTING", "SUN_ANGLE", format!("{:.2}", sun_angle(s)));
    }
    f.keep_or("LIGHTING", "SUN_ANGLE", "0.00");
    f.keep_or("LIGHTING", "TIME_MULT", "1.0");
    f.keep_or("LIGHTING", "CLOUD_SPEED", "0.200");
    if let Some((id, kind)) = &r.weather {
        f.set("WEATHER", "NAME", id.to_lowercase());
        f.set("LIGHTING", "__CM_WEATHER_TYPE", kind.unwrap_or(-1));
    }
    if let Some(a) = r.ambient {
        f.set("TEMPERATURE", "AMBIENT", format!("{a:.0}"));
    }
    if let Some(t) = r.road {
        f.set("TEMPERATURE", "ROAD", format!("{t:.0}"));
    }
    if moved {
        // CM fills in the time zone itself when it starts the race
        for k in ["__TRACK_GEOTAG_LAT", "__TRACK_GEOTAG_LONG", "__TRACK_TIMEZONE_BASE_OFFSET", "__TRACK_TIMEZONE_OFFSET", "__TRACK_TIMEZONE_DTS"] {
            f.remove("LIGHTING", k);
        }
        if let Some((lat, long)) = r.geo {
            f.set("LIGHTING", "__TRACK_GEOTAG_LAT", lat);
            f.set("LIGHTING", "__TRACK_GEOTAG_LONG", long);
        }
    }
    for (k, v) in [("SPEED_KMH_MIN", 0), ("SPEED_KMH_MAX", 0), ("DIRECTION_DEG", 0)] {
        f.keep_or("WIND", k, v);
    }
    for (k, v) in [("SESSION_START", 100), ("RANDOMNESS", 0), ("LAP_GAIN", 1), ("SESSION_TRANSFER", 100)] {
        f.keep_or("DYNAMIC_TRACK", k, v);
    }

    crate::sessiontypes::ac_sessions(&mut f, r); // #143: every session type
    for (i, b) in r.bots.iter().enumerate() {
        f.replace(
            &format!("CAR_{}", i + 1),
            &[
                ("MODEL", r.car.to_lowercase()),
                ("SKIN", b.skin.to_lowercase()),
                ("SETUP", String::new()),
                ("MODEL_CONFIG", String::new()),
                ("AI_LEVEL", r.ai_level.to_string()),
                ("AI_AGGRESSION", r.aggression.to_string()),
                ("DRIVER_NAME", b.driver.clone()),
                ("BALLAST", "0".into()),
                ("RESTRICTOR", "0".into()),
                ("NATION_CODE", b.code.clone()),
                ("NATIONALITY", b.nationality.clone()),
            ],
        );
    }
    f
}

/// What race.ini holds now: the last race set up, here or in CM.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Current {
    pub mode: Option<Mode>,
    pub car: Option<String>,
    pub skin: Option<String>,
    pub track: Option<String>,
    pub laps: Option<u32>,
    pub minutes: Option<u32>,
    pub practice_minutes: Option<u32>,
    pub qualify_minutes: Option<u32>,
    pub ai: Option<u32>,
    pub ai_level: Option<u32>,
    pub aggression: Option<u32>,
    pub start: Option<u32>,
    pub weather: Option<String>,
    pub time: Option<String>,
    pub ambient: Option<i32>,
}

pub fn current(f: &Ini) -> Current {
    let text = |s: &str, k: &str| f.get(s, k).filter(|v| !v.is_empty()).map(str::to_string);
    let st = crate::sessiontypes::ac_current(f);
    Current {
        mode: st.mode,
        minutes: st.minutes,
        practice_minutes: st.practice_minutes,
        qualify_minutes: st.qualify_minutes,
        car: text("RACE", "MODEL"),
        skin: text("RACE", "SKIN"),
        track: text("RACE", "TRACK").map(|t| format!("{t}|{}", f.get("RACE", "CONFIG_TRACK").unwrap_or(""))),
        laps: f.num("RACE", "RACE_LAPS").filter(|l| *l > 0),
        ai: f.num::<u32>("RACE", "CARS").map(|c| c.saturating_sub(1)),
        ai_level: f.num("CAR_1", "AI_LEVEL"),
        aggression: f.num("CAR_1", "AI_AGGRESSION"),
        start: f.num(&st.race_section, "STARTING_POSITION"),
        weather: text("WEATHER", "NAME"),
        time: f.num::<f64>("LIGHTING", "SUN_ANGLE").map(|a| {
            let m = (sun_seconds(a).rem_euclid(86_400.0) / 60.0).floor() as u32;
            format!("{:02}:{:02}", m / 60, m % 60)
        }),
        ambient: f.num::<f64>("TEMPERATURE", "AMBIENT").map(|a| a.round() as i32),
    }
}

// ------------------------------------------------------------------ content

/// Parse a `ui_*.json` the way CM does: UTF-8 or Latin-1, raw control
/// characters in strings, unknown escapes and trailing commas accepted.
pub fn lenient(bytes: &[u8]) -> Option<Value> {
    let text = match std::str::from_utf8(bytes) {
        Ok(s) => s.trim_start_matches('\u{feff}').to_string(),
        Err(_) => bytes.iter().map(|b| *b as char).collect(),
    };
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut in_str = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            match c {
                '\\' => {
                    match chars.get(i + 1) {
                        Some(n @ ('"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' | 'u')) => {
                            out.push('\\');
                            out.push(*n);
                            i += 1;
                        }
                        _ => out.push(' '),
                    };
                }
                '"' => {
                    in_str = false;
                    out.push(c);
                }
                c if c.is_control() => out.push(' '),
                c => out.push(c),
            }
        } else if c == ',' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}' | ']') | None) {
                out.push(c);
            }
        } else {
            in_str = c == '"';
            out.push(c);
        }
        i += 1;
    }
    serde_json::from_str(&out).ok()
}

fn text(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.split_whitespace().collect::<Vec<_>>().join(" "),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// The first whole number in a text ("24", " 4", "24 pits").
fn first_int(s: &str) -> Option<u32> {
    let d: String = s.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    d.parse().ok()
}

/// A track length as people write it: "5793", "5,793 m", "4.5 km", "20.832m".
pub fn length_m(s: &str) -> Option<u32> {
    let num: String = s.trim().chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    let n: f64 = match num.replace(',', ".").parse() {
        Ok(n) => n,
        Err(_) => num.replace([',', '.'], "").parse().ok()?,
    };
    // anything under 100 is kilometres (or "20.832" with a thousands dot)
    let m = if n < 100.0 { n * 1000.0 } else { n };
    (m > 0.0).then(|| m.round() as u32)
}

/// "50.3356° N", "6.9475 W", "45.6" -> degrees; None for anything else.
fn degrees(s: &str) -> Option<f64> {
    let s = s.trim();
    let end = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(s.len());
    let n: f64 = s[..end].parse().ok()?;
    let rest = &s[end..];
    if rest.contains(['\'', '"', '′', '″']) || rest.chars().any(|c| c.is_ascii_digit()) {
        return None; // degrees, minutes, seconds
    }
    Some(if rest.contains(['S', 'W']) { -n } else { n })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Car {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub class: String,
    pub year: Option<u32>,
    pub power: String,
    pub weight: String,
    /// First skin (its preview is the car's picture) and how many there are.
    pub skin: String,
    pub skins: usize,
    pub stats: CarStats,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Skin {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub country: String,
    pub number: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Track {
    /// "<track>|<layout>"
    pub key: String,
    pub id: String,
    pub layout: String,
    pub name: String,
    pub country: String,
    pub length_m: Option<u32>,
    pub pits: Option<u32>,
    /// The layout has a line for AI cars to follow.
    pub ai: bool,
    pub preview: bool,
    pub outline: bool,
    #[serde(skip)]
    pub geo: Option<(f64, f64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Weather {
    pub id: String,
    pub name: String,
    /// CM's weather type number (what CSP's weather script reads).
    pub kind: Option<i32>,
    #[serde(skip)]
    pub coef: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    pub cars: Vec<Car>,
    pub tracks: Vec<Track>,
    pub weather: Vec<Weather>,
}

fn dirs(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p)
        .map(|r| r.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

fn json(p: &Path) -> Option<Value> {
    lenient(&std::fs::read(p).ok()?)
}

fn skin_ids(root: &Path, car: &str) -> Vec<String> {
    dirs(&root.join("content/cars").join(car).join("skins"))
}

pub fn read_cars(root: &Path) -> Vec<Car> {
    let base = root.join("content/cars");
    dirs(&base)
        .into_iter()
        .filter(|id| base.join(id).join("ui/ui_car.json").is_file())
        .filter_map(|id| {
            let v = json(&base.join(&id).join("ui/ui_car.json")).unwrap_or(Value::Null);
            let skins = skin_ids(root, &id);
            let name = Some(text(&v, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
            // "--" is how the game writes "not given"
            let spec = |k: &str| Some(text(&v["specs"], k)).filter(|s| s.chars().any(|c| c.is_ascii_digit())).unwrap_or_default();
            Some(Car {
                name,
                brand: text(&v, "brand"),
                class: text(&v, "class").to_lowercase(),
                year: first_int(&text(&v, "year")),
                power: spec("bhp"),
                weight: spec("weight"),
                skin: skins.first()?.clone(),
                skins: skins.len(),
                stats: CarStats::default(),
                id,
            })
        })
        .collect()
}

pub fn read_skins(root: &Path, car: &str) -> Vec<Skin> {
    skin_ids(root, car)
        .into_iter()
        .map(|id| {
            let v = json(&root.join("content/cars").join(car).join("skins").join(&id).join("ui_skin.json")).unwrap_or(Value::Null);
            Skin {
                name: Some(text(&v, "skinname")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone()),
                driver: text(&v, "drivername"),
                country: text(&v, "country"),
                number: text(&v, "number"),
                id,
            }
        })
        .collect()
}

pub fn read_tracks(root: &Path) -> Vec<Track> {
    let base = root.join("content/tracks");
    let mut out = Vec::new();
    for id in dirs(&base) {
        let t = base.join(&id);
        let ui = t.join("ui");
        for layout in std::iter::once(String::new()).chain(dirs(&ui)) {
            let d = ui.join(&layout);
            let Some(v) = d.join("ui_track.json").is_file().then(|| json(&d.join("ui_track.json")).unwrap_or(Value::Null)) else { continue };
            // a layout the game cannot load (no model list, no model)
            let model = if layout.is_empty() { t.join("models.ini").is_file() || t.join(format!("{id}.kn5")).is_file() } else { t.join(format!("models_{layout}.ini")).is_file() };
            if !model {
                continue;
            }
            let geo = v["geotags"].as_array().and_then(|g| Some((degrees(g.first()?.as_str()?)?, degrees(g.get(1)?.as_str()?)?)));
            out.push(Track {
                key: format!("{id}|{layout}"),
                name: Some(text(&v, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone()),
                country: text(&v, "country"),
                length_m: length_m(&text(&v, "length")),
                pits: first_int(&text(&v, "pitboxes")),
                ai: t.join(&layout).join("ai/fast_lane.ai").is_file(),
                preview: d.join("preview.png").is_file(),
                outline: d.join("outline.png").is_file(),
                geo,
                id: id.clone(),
                layout,
            });
        }
    }
    out
}

/// CM's guess of the weather type from a folder name, for folders that do not
/// say it (WeatherObject.TryToDetectWeatherTypeById).
pub fn weather_kind(id: &str) -> Option<i32> {
    let l = id.to_lowercase();
    let has = |s: &str| l.contains(s);
    let by = |light: i32, heavy: i32, mid: i32| if has("light") { light } else if has("heavy") { heavy } else { mid };
    Some(if has("fog") {
        if has("light") { 21 } else { 20 }
    } else if has("drizzle") {
        by(3, 5, 4)
    } else if has("rain") {
        by(6, 8, 7)
    } else if has("snow") {
        by(9, 11, 10)
    } else if has("clouds") {
        by(17, 19, if has("mid") || has("few") { 16 } else { 18 })
    } else if has("few") {
        16
    } else if has("overcast") {
        19
    } else if has("scattered") {
        17
    } else if has("cold") {
        29
    } else if has("hot") {
        30
    } else if has("clear") {
        if has("mid") { 16 } else { 15 }
    } else {
        return None;
    })
}

pub fn read_weather(root: &Path) -> Vec<Weather> {
    let base = root.join("content/weather");
    dirs(&base)
        .into_iter()
        .filter_map(|id| {
            let f = Ini::parse(&String::from_utf8_lossy(&std::fs::read(base.join(&id).join("weather.ini")).ok()?));
            Some(Weather {
                name: f.get("LAUNCHER", "NAME").filter(|n| !n.is_empty()).unwrap_or(&id).to_string(),
                kind: f.num("__LAUNCHER_CM", "WEATHER_TYPE").or_else(|| weather_kind(&id)),
                coef: f.num("LAUNCHER", "TEMPERATURE_COEFF").unwrap_or(0.0),
                id,
            })
        })
        .collect()
}

pub fn read_content(root: &Path) -> Content {
    Content { cars: read_cars(root), tracks: read_tracks(root), weather: read_weather(root) }
}

type Key = (PathBuf, Vec<Option<SystemTime>>);
static CONTENT: Mutex<Option<(Key, Instant, Arc<Content>)>> = Mutex::new(None);

/// The content, read once and kept until a content folder changes.
pub(crate) fn content(root: &Path) -> Arc<Content> {
    let stamp = ["cars", "tracks", "weather"].iter().map(|d| std::fs::metadata(root.join("content").join(d)).and_then(|m| m.modified()).ok()).collect();
    let key = (root.to_path_buf(), stamp);
    let mut c = CONTENT.lock().unwrap();
    if let Some((k, at, v)) = c.as_ref() {
        if *k == key && at.elapsed() < CONTENT_TTL {
            return v.clone();
        }
    }
    let v = Arc::new(read_content(root));
    *c = Some((key, Instant::now(), v.clone()));
    v
}

/// Read the content again on the next call (a skin was added: livery.rs).
pub(crate) fn forget_content() {
    *CONTENT.lock().unwrap() = None;
}

// ------------------------------------------------------------------ the grid

/// Names for AI cars whose skin names no driver. Invented people.
const NAMES: [(&str, &str, &str); 32] = [
    ("Marco Bellini", "Italy", "ITA"),
    ("Jonas Keller", "Germany", "DEU"),
    ("Tom Ashworth", "Great Britain", "GBR"),
    ("Luc Moreau", "France", "FRA"),
    ("Mateo Vidal", "Spain", "ESP"),
    ("Pieter de Graaf", "Netherlands", "NLD"),
    ("Erik Lindholm", "Sweden", "SWE"),
    ("Mika Salonen", "Finland", "FIN"),
    ("Ryan Calloway", "USA", "USA"),
    ("Kenji Moriyama", "Japan", "JPN"),
    ("Daniel Tremblay", "Canada", "CAN"),
    ("Rafael Monteiro", "Brazil", "BRA"),
    ("Jack Hollis", "Australia", "AUS"),
    ("Wout Claes", "Belgium", "BEL"),
    ("Reto Amstutz", "Switzerland", "CHE"),
    ("Pavel Dvorak", "Czech Republic", "CZE"),
    ("Adam Zielinski", "Poland", "POL"),
    ("Tiago Ferraz", "Portugal", "PRT"),
    ("Lars Nygaard", "Denmark", "DNK"),
    ("Henrik Solberg", "Norway", "NOR"),
    ("Luca Santoro", "Italy", "ITA"),
    ("Felix Brandt", "Germany", "DEU"),
    ("Oliver Penrose", "Great Britain", "GBR"),
    ("Hugo Lambert", "France", "FRA"),
    ("Diego Aranda", "Spain", "ESP"),
    ("Sem Vermeer", "Netherlands", "NLD"),
    ("Caleb Whitman", "USA", "USA"),
    ("Haruto Nakajima", "Japan", "JPN"),
    ("Lukas Gruber", "Austria", "AUT"),
    ("Balint Szalai", "Hungary", "HUN"),
    ("Connor Doyle", "Ireland", "IRL"),
    ("Liam Fraser", "New Zealand", "NZL"),
];

/// `n` AI cars: every other skin of the car in turn, then again.
pub fn grid(n: u32, skins: &[Skin], mine: &str) -> Vec<Bot> {
    let mut others: Vec<&Skin> = skins.iter().filter(|s| !s.id.eq_ignore_ascii_case(mine)).collect();
    if others.is_empty() {
        others = skins.iter().collect();
    }
    (0..n as usize)
        .filter_map(|i| {
            let s = others.get(i % others.len().max(1))?;
            let (name, nation, code) = NAMES[i % NAMES.len()];
            // a skin's own driver, once
            let own = i < others.len() && !s.driver.is_empty() && !others[..i].iter().any(|o| o.driver == s.driver);
            let known = NAMES.iter().find(|x| x.1.eq_ignore_ascii_case(&s.country));
            let (driver, nation, code) = match (own, known) {
                (true, Some(k)) => (s.driver.clone(), k.1, k.2),
                (true, None) => (s.driver.clone(), nation, code),
                (false, _) if i >= NAMES.len() => (format!("{name} {}", i / NAMES.len() + 1), nation, code),
                (false, _) => (name.to_string(), nation, code),
            };
            Some(Bot { skin: s.id.clone(), driver, nationality: nation.into(), code: code.into() })
        })
        .collect()
}

/// Check a pick against the content and fill the rest from race.ini.
pub fn resolve(p: &Pick, old: &Ini, c: &Content, skins_of: &dyn Fn(&str) -> Vec<Skin>) -> Result<Race, String> {
    let cur = current(old);
    let mode = p.mode.or(cur.mode).unwrap_or(Mode::Practice);
    let len = crate::sessiontypes::ac_lengths(p, &cur, mode)?;
    let car_id = p.car.clone().or(cur.car.clone()).ok_or("Pick a car first.")?;
    let car = c.cars.iter().find(|x| x.id.eq_ignore_ascii_case(&car_id)).ok_or(format!("The car {car_id} is not in AC."))?;
    let key = p.track.clone().or(cur.track.clone()).ok_or("Pick a track first.")?;
    let track = c.tracks.iter().find(|t| t.key.eq_ignore_ascii_case(&key)).ok_or(format!("The track {} is not in AC.", key.replace('|', " ")))?;

    let skins = skins_of(&car.id);
    let same_car = cur.car.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(&car.id));
    let skin = match &p.skin {
        Some(s) => skins.iter().find(|x| x.id.eq_ignore_ascii_case(s)).ok_or(format!("{} has no skin {s}.", car.name))?.id.clone(),
        None => cur.skin.filter(|_| same_car).and_then(|s| skins.iter().find(|x| x.id.eq_ignore_ascii_case(&s)).map(|x| x.id.clone())).unwrap_or_else(|| car.skin.clone()),
    };

    let max = track.pits.unwrap_or(1).saturating_sub(1);
    let (mut bots, mut laps, mut start, mut ai_level, mut aggression) = (vec![], 5, 1, 90, 0);
    if mode.has_ai() {
        let ai = match p.ai {
            Some(n) if n > max => return Err(format!("{n} AI cars: {} takes {}.", track.name, max + 1)),
            Some(n) => n,
            // carried over from the file: what the track takes
            None => cur.ai.unwrap_or(0).min(if track.ai { max } else { 0 }),
        };
        if ai > 0 && !track.ai {
            return Err(format!("{} {} has no AI line: AI cars cannot drive there.", track.name, track.layout));
        }
        laps = p.laps.or(cur.laps).unwrap_or(5);
        if !(1..=500).contains(&laps) {
            return Err(format!("{laps} laps: 1 to 500."));
        }
        if len.minutes > 0 {
            laps = 0; // race by time
        }
        ai_level = p.ai_level.or(cur.ai_level).unwrap_or(90);
        aggression = p.aggression.or(cur.aggression).unwrap_or(0);
        if ai_level > 100 || aggression > 100 {
            return Err("AI level and aggression go to 100.".into());
        }
        start = match p.start {
            Some(s) if s < 1 || s > ai + 1 => return Err(format!("Start position {s}: 1 to {}.", ai + 1)),
            Some(s) => s,
            None => cur.start.unwrap_or(ai + 1).clamp(1, ai + 1),
        };
        bots = grid(ai, &skins, &skin);
    }

    let seconds = match &p.time {
        Some(t) => Some(evolaunch::parse_time(t).map(|(h, m)| (h * 3600 + m * 60) as f64).ok_or(format!("Bad time {t}."))?),
        None => None,
    };
    let picked = match &p.weather {
        Some(id) => Some(c.weather.iter().find(|w| w.id.eq_ignore_ascii_case(id)).ok_or(format!("The weather {id} is not in AC."))?),
        None => None,
    };
    if p.ambient.is_some_and(|a| !(-20..=50).contains(&a)) {
        return Err("Air temperature: -20 to 50.".into());
    }
    let now = old.get("WEATHER", "NAME").and_then(|n| c.weather.iter().find(|w| w.id.eq_ignore_ascii_case(n)));
    let coef = picked.or(now).map(|w| w.coef);
    let ambient = p.ambient.map(f64::from).or_else(|| old.num("TEMPERATURE", "AMBIENT"));
    let road = (seconds.is_some() || picked.is_some() || p.ambient.is_some())
        .then(|| {
            let s = seconds.or_else(|| old.num("LIGHTING", "SUN_ANGLE").map(sun_seconds)).unwrap_or(46_800.0);
            Some(road_temperature(s, ambient.unwrap_or(20.0), coef?))
        })
        .flatten();
    Ok(Race {
        mode,
        car: car.id.clone(),
        skin,
        track: track.id.clone(),
        layout: track.layout.clone(),
        geo: track.geo,
        laps,
        minutes: len.minutes,
        practice_minutes: len.practice_minutes,
        qualify_minutes: len.qualify_minutes,
        ai_level,
        aggression,
        start,
        bots,
        weather: picked.map(|w| (w.id.clone(), w.kind)),
        seconds,
        ambient: p.ambient.map(f64::from),
        road,
    })
}

// ------------------------------------------------------------------ files

#[derive(Clone, Debug)]
pub struct Dirs {
    /// The game folder.
    pub root: PathBuf,
    /// `Documents/Assetto Corsa` in AC's Proton prefix (or LAPTRACE_AC_DOCS).
    pub docs: Option<PathBuf>,
    pub backups: PathBuf,
}

impl Dirs {
    pub(crate) fn new(app: &crate::Shared) -> Dirs {
        Dirs {
            root: app.ac_root.clone(),
            docs: crate::setupwrite::steam_documents(DOCS_ENV, APP_ID, "Assetto Corsa"),
            backups: app.db_path.parent().map(Path::to_path_buf).unwrap_or_default().join("ac-backups"),
        }
    }

    fn docs(&self) -> Result<&Path, String> {
        self.docs.as_deref().ok_or_else(|| "AC's Documents folder was not found: start AC once from Steam.".to_string())
    }

    fn evo(&self) -> Result<evolaunch::Dirs, String> {
        Ok(evolaunch::Dirs { saved: self.docs()?.to_path_buf(), backups: self.backups.clone(), since_ms: 0 })
    }
}

fn read_ini(docs: &Path) -> std::io::Result<Ini> {
    Ok(Ini::parse(&String::from_utf8_lossy(&std::fs::read(docs.join(RACE_INI))?)))
}

/// race.ini as it is, and as it would be. A missing file is an empty one.
fn plan(d: &Dirs, p: &Pick) -> Result<(Ini, Ini), String> {
    let old = match read_ini(d.docs()?) {
        Ok(i) => i,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ini::default(),
        Err(e) => return Err(format!("race.ini: {e}")),
    };
    let r = resolve(p, &old, &content(&d.root), &|car| read_skins(&d.root, car))?;
    let new = edit(&old, &r);
    Ok((old, new))
}

/// Back race.ini up, write the pick, read it back.
pub fn prepare(d: &Dirs, p: &Pick, running: bool) -> Result<Written, String> {
    if running {
        return Err("AC or Content Manager is running. Close it first.".into());
    }
    let (_, new) = plan(d, p)?;
    let path = d.docs()?.join(RACE_INI);
    let text = new.text();
    let before = std::fs::read(&path).ok();
    if before.as_deref() == Some(text.as_bytes()) {
        return Ok(Written { backup: None, changed: vec![] });
    }
    let mut backup = None;
    if let Some(b) = &before {
        let mut ts = now_ms();
        while d.backups.join(ts.to_string()).exists() {
            ts += 1;
        }
        let to = d.backups.join(ts.to_string()).join(RACE_INI);
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| format!("backup: {e}"))?;
        std::fs::write(&to, b).map_err(|e| format!("backup: {e}"))?;
        backup = Some(ts);
    }
    let tmp = path.with_extension("laptrace-tmp");
    std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| format!("write race.ini: {e}"))?;
    if read_ini(d.docs()?).ok().as_ref() != Some(&new) {
        return Err("race.ini did not read back as written; restore the backup.".into());
    }
    Ok(Written { backup, changed: vec![RACE_INI.into()] })
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The keys a write changes: "[RACE] TRACK: a -> b". AI cars are counted, not listed.
pub fn diff(old: &Ini, new: &Ini) -> Vec<String> {
    let bot = |n: &str| n.strip_prefix("CAR_").is_some_and(|i| i != "0");
    let mut out = Vec::new();
    let names: Vec<&String> = new.sections.iter().chain(&old.sections).map(|(n, _)| n).collect();
    let mut seen = std::collections::BTreeSet::new();
    for n in names {
        if bot(n) || !seen.insert(n) {
            continue;
        }
        let mut ks: Vec<&String> = new.section(n).into_iter().flatten().chain(old.section(n).into_iter().flatten()).map(|(k, _)| k).collect();
        let mut had = std::collections::BTreeSet::new();
        ks.retain(|k| had.insert(*k));
        for k in ks {
            let (a, b) = (old.get(n, k), new.get(n, k));
            if a != b {
                out.push(format!("[{n}] {k}: {} → {}", a.unwrap_or("not there"), b.unwrap_or("removed")));
            }
        }
    }
    let count = |i: &Ini| i.sections.iter().filter(|(n, _)| bot(n)).count();
    let cars = |i: &Ini| i.sections.iter().filter(|(n, _)| bot(n)).cloned().collect::<Vec<_>>();
    if cars(old) != cars(new) {
        out.push(format!("AI cars: {} → {}", count(old), count(new)));
    }
    out
}

/// Is AC, Content Manager or the Proton run around them up?
pub fn ac_running() -> bool {
    crate::platform::any_process(is_ac)
}

fn is_ac(cmdline: &str) -> bool {
    let c = cmdline.to_lowercase();
    c.contains("assettocorsa.exe") || c.contains("acs.exe")
}

// ------------------------------------------------------------------ launch

/// CM's URI to start the race in race.ini. `+` is a space in its query; no
/// space or percent sign has to survive Steam's command line.
pub const CM_URI: &str = "acmanager://race/config?configFile=C:/users/steamuser/Documents/Assetto+Corsa/cfg/race.ini";

pub fn launch_command(own: &dyn Fn(&str) -> Option<String>, manager: &BTreeMap<String, String>) -> Vec<String> {
    let mut cmd = evolaunch::launch_command(own, manager);
    cmd.pop();
    cmd.extend([APP_ID.to_string(), CM_URI.to_string()]);
    cmd
}

/// CM_URI for Windows: race.ini in the user's real Documents.
static CM_URI_WINDOWS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let ini = crate::platform::home_dir().unwrap_or_default().join("Documents/Assetto Corsa/cfg/race.ini");
    format!("acmanager://race/config?configFile={}", ini.display().to_string().replace('\\', "/").replace(' ', "+"))
});

static LAUNCHED: Mutex<Option<u64>> = Mutex::new(None);

pub(crate) fn launch() -> Result<u64, String> {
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
        &[CM_URI_WINDOWS.as_str()],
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

/// Per car (lower-case id): what laptrace recorded in AC.
pub fn car_stats(db: &Path) -> BTreeMap<String, CarStats> {
    let Ok(conn) = crate::store::open(db) else { return BTreeMap::new() };
    let measured: BTreeMap<(i64, String), f64> =
        crate::distance::measured(&conn).map(|v| v.into_iter().filter(|l| l.game == "ac").map(|l| ((l.recorded_at, l.car), l.m)).collect()).unwrap_or_default();
    let mut laps: BTreeMap<String, Vec<evostats::Lap>> = BTreeMap::new();
    let mut races: BTreeMap<String, Vec<evostats::LoggedRace>> = BTreeMap::new();
    if let Ok(mut st) = conn.prepare("SELECT car, track, layout, lap_ms, valid = 1 AND kind = 'timed' AND excluded = 0, recorded_at FROM laps WHERE game = 'ac' AND source = 'player'") {
        let rows = st.query_map([], |r| {
            Ok(evostats::Lap { car: r.get(0)?, track: r.get(1)?, layout: r.get(2)?, lap_ms: r.get(3)?, valid_timed: r.get::<_, i64>(4)? != 0, recorded_at: r.get(5)?, m: 0.0 })
        });
        for mut l in rows.into_iter().flatten().flatten() {
            l.m = measured.get(&(l.recorded_at, l.car.clone())).copied().unwrap_or(0.0);
            laps.entry(l.car.to_lowercase()).or_default().push(l);
        }
    }
    if let Ok(mut st) = conn.prepare("SELECT car, finish_position, finished, ended_at FROM races WHERE game = 'ac'") {
        let rows = st.query_map([], |r| Ok(evostats::LoggedRace { car: r.get(0)?, finish: r.get(1)?, finished: r.get::<_, i64>(2)? != 0, ended_at: r.get(3)? }));
        for l in rows.into_iter().flatten().flatten() {
            races.entry(l.car.to_lowercase()).or_default().push(l);
        }
    }
    let ids: std::collections::BTreeSet<String> = laps.keys().chain(races.keys()).cloned().collect();
    ids.into_iter()
        .map(|id| {
            // one car's laps only: evostats matches names loosely (MX5 / MX5 Cup)
            let s = evostats::stats(&id, laps.get(&id).map_or(&[], |v| v), &[], races.get(&id).map_or(&[], |v| v));
            (id, s)
        })
        .collect()
}

// ------------------------------------------------------------------ http

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    /// The game folder was found.
    pub found: bool,
    /// Why nothing can be written or launched, if so.
    pub note: Option<String>,
    pub running: bool,
    pub launched_at: Option<u64>,
    pub cars: Vec<Car>,
    pub tracks: Vec<Track>,
    pub weather: Vec<Weather>,
    pub current: Current,
    pub backups: Vec<u64>,
}

fn status(d: &Dirs, db: &Path) -> Status {
    let c = content(&d.root);
    let stats = car_stats(db);
    let mut cars = c.cars.clone();
    for x in &mut cars {
        if let Some(s) = stats.get(&x.id.to_lowercase()) {
            x.stats = s.clone();
        }
    }
    cars.sort_by(|a, b| b.stats.driven().cmp(&a.stats.driven()).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let mut tracks = c.tracks.clone();
    tracks.sort_by_key(|t| (t.name.to_lowercase(), t.layout.to_lowercase()));
    Status {
        found: d.root.join("content").is_dir(),
        note: d.docs().err(),
        running: ac_running(),
        launched_at: *LAUNCHED.lock().unwrap(),
        current: d.docs.as_deref().and_then(|p| read_ini(p).ok()).map(|i| current(&i)).unwrap_or_default(),
        cars,
        tracks,
        weather: c.weather.clone(),
        backups: evolaunch::backups(&d.backups),
    }
}

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/ac/launch", get(status_http).post(launch_http))
        .route("/api/ac/preview", post(preview_http))
        .route("/api/ac/restore", post(restore_http))
        .route("/api/ac/skins/{car}", get(skins_http))
        .route("/api/ac/image/car/{car}/{skin}", get(car_image_http))
        .route("/api/ac/image/track/{track}/{layout}/{what}", get(track_image_http))
}

type Err = (StatusCode, String);

fn err(e: String) -> Err {
    (StatusCode::CONFLICT, e)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<Json<T>, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| err(e.to_string()))?.map(Json).map_err(err)
}

async fn status_http(State(app): State<crate::Shared>) -> Result<Json<Status>, Err> {
    blocking(move || Ok(status(&Dirs::new(&app), &app.db_path))).await
}

/// What a launch would change in race.ini. Writes nothing.
async fn preview_http(State(app): State<crate::Shared>, Json(p): Json<Pick>) -> Result<Json<Vec<String>>, Err> {
    blocking(move || plan(&Dirs::new(&app), &p).map(|(old, new)| diff(&old, &new))).await
}

async fn restore_http(State(app): State<crate::Shared>) -> Result<Json<Written>, Err> {
    blocking(move || {
        if ac_running() {
            return Err("AC or Content Manager is running. Close it first.".into());
        }
        evolaunch::restore(&Dirs::new(&app).evo()?, false)
    })
    .await
}

#[derive(Clone, Debug, Serialize)]
struct Launched {
    launched_at: u64,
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
        if evolaunch::evo_running() {
            return Err("EVO is running. Close it first.".into());
        }
        let written = prepare(&Dirs::new(&app), &p, ac_running())?;
        // a test copy of the Documents folder: write there, never start the game
        if std::env::var_os(DOCS_ENV).is_some() {
            return Err(format!("{DOCS_ENV} is set, so race.ini was written there and AC was not started."));
        }
        Ok(Launched { launched_at: launch()?, written })
    })
    .await
}

async fn skins_http(State(app): State<crate::Shared>, UrlPath(car): UrlPath<String>) -> Result<Json<Vec<Skin>>, Err> {
    if !safe(&car) {
        return Err((StatusCode::NOT_FOUND, "no such car".into()));
    }
    blocking(move || Ok(read_skins(&app.ac_root, &car))).await
}

/// One folder name, nothing that leaves the folder.
fn safe(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0'])
}

type Image = ([(header::HeaderName, &'static str); 2], Vec<u8>);

async fn image(paths: Vec<PathBuf>) -> Result<Image, StatusCode> {
    tokio::task::spawn_blocking(move || {
        paths.into_iter().find_map(|p| {
            let kind = if p.extension().is_some_and(|e| e == "png") { "image/png" } else { "image/jpeg" };
            Some(([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "max-age=86400")], std::fs::read(p).ok()?))
        })
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)
}

async fn car_image_http(State(app): State<crate::Shared>, UrlPath((car, skin)): UrlPath<(String, String)>) -> Result<Image, StatusCode> {
    if !safe(&car) || !safe(&skin) {
        return Err(StatusCode::NOT_FOUND);
    }
    let d = app.ac_root.join("content/cars").join(car).join("skins").join(skin);
    image(vec![d.join("preview.jpg"), d.join("preview.png")]).await
}

/// `layout` is "-" for a track without layouts.
async fn track_image_http(State(app): State<crate::Shared>, UrlPath((track, layout, what)): UrlPath<(String, String, String)>) -> Result<Image, StatusCode> {
    if !safe(&track) || !safe(&layout) || !["preview", "outline"].contains(&what.as_str()) {
        return Err(StatusCode::NOT_FOUND);
    }
    let mut d = app.ac_root.join("content/tracks").join(track).join("ui");
    if layout != "-" {
        d = d.join(layout);
    }
    image(vec![d.join(format!("{what}.png"))]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written by Content Manager on the game PC (a 16-car MX5 Cup race at Road
    /// America); the Steam id, driver name and server address are replaced.
    const CM: &str = include_str!("../testdata/ac/race-cm.ini");

    fn skin(id: &str) -> Skin {
        Skin { id: id.into(), name: id.into(), driver: String::new(), country: String::new(), number: String::new() }
    }

    fn car(id: &str) -> Car {
        Car { id: id.into(), name: id.into(), brand: String::new(), class: "race".into(), year: None, power: String::new(), weight: String::new(), skin: "00_official".into(), skins: 3, stats: CarStats::default() }
    }

    fn track(id: &str, layout: &str, pits: u32, ai: bool) -> Track {
        Track { key: format!("{id}|{layout}"), id: id.into(), layout: layout.into(), name: id.into(), country: String::new(), length_m: None, pits: Some(pits), ai, preview: true, outline: true, geo: Some((50.5, -6.25)) }
    }

    fn weather(id: &str, kind: i32, coef: f64) -> Weather {
        Weather { id: id.into(), name: id.into(), kind: Some(kind), coef }
    }

    fn test_content() -> Content {
        Content {
            cars: vec![car("ks_mazda_mx5_cup"), car("ks_bmw_m4_GT3")],
            tracks: vec![track("lilski_road_america", "", 24, true), track("ks_nordschleife", "endurance", 24, true), track("la_canyons", "freeroam", 2, false)],
            weather: vec![weather("4_mid_clear", 16, 1.0), weather("sol_35_rain", 7, -0.5)],
        }
    }

    fn skins(_: &str) -> Vec<Skin> {
        ["00_official", "04_cup_29", "01_cup_07"].map(skin).into()
    }

    fn run(p: &Pick) -> Result<Ini, String> {
        let old = Ini::parse(CM);
        Ok(edit(&old, &resolve(p, &old, &test_content(), &skins)?))
    }

    fn names(i: &Ini) -> Vec<&str> {
        i.sections.iter().map(|(n, _)| n.as_str()).collect()
    }

    #[test]
    fn cm_file_round_trips_byte_for_byte() {
        assert!(CM.contains("\r\n"));
        assert_eq!(Ini::parse(CM).text(), CM);
    }

    #[test]
    fn same_race_gives_back_cms_file() {
        // nothing picked: the race CM set up, written by us
        let mut old = Ini::parse(CM);
        let new = run(&Pick::default()).unwrap();
        assert_eq!(names(&new), names(&old), "same sections, same order");
        // the only key CM adds that depends on its own records
        old.remove("CAR_0", "__CM_DRIVEN_DISTANCE");
        for (n, keys) in &old.sections {
            let ours: Vec<&String> = new.section(n).unwrap().iter().map(|(k, _)| k).collect();
            assert_eq!(ours, keys.iter().map(|(k, _)| k).collect::<Vec<_>>(), "keys of [{n}]");
            if !n.starts_with("CAR_") || n == "CAR_0" {
                assert_eq!(new.section(n).unwrap(), keys, "values of [{n}]");
            }
        }
        assert_eq!(new.get("CAR_15", "AI_LEVEL"), Some("100"));
        assert_eq!(diff(&old, &new), ["AI cars: 15 → 15"], "only names and skins of the AI cars differ");
    }

    #[test]
    fn reads_cms_file() {
        assert_eq!(
            current(&Ini::parse(CM)),
            Current {
                mode: Some(Mode::Race),
                car: Some("ks_mazda_mx5_cup".into()),
                skin: Some("04_cup_29".into()),
                track: Some("lilski_road_america|".into()),
                laps: Some(5),
                minutes: Some(0),
                practice_minutes: None,
                qualify_minutes: None,
                ai: Some(15),
                ai_level: Some(100),
                aggression: Some(0),
                start: Some(7),
                weather: Some("4_mid_clear".into()),
                time: Some("14:25".into()),
                ambient: Some(21),
            }
        );
    }

    #[test]
    fn cms_numbers() {
        assert_eq!(sun_angle(46_800.0), 0.0);
        assert_eq!(sun_angle(8.0 * 3600.0), -80.0);
        assert!((sun_seconds(22.77) / 60.0 - 865.4).abs() < 0.1);
        // the file: 21 °C air, 4_mid_clear (1.0), 14:25 -> CM wrote ROAD=30
        assert_eq!(format!("{:.0}", road_temperature(sun_seconds(22.77), 21.0, 1.0)), "30");
        // continuous at both ends of the day, and through midnight
        for s in [8.0 * 3600.0, 18.0 * 3600.0] {
            assert!((road_temperature(s - 1.0, 21.0, 1.0) - road_temperature(s + 1.0, 21.0, 1.0)).abs() < 0.05);
        }
        assert!((road_temperature(86_399.0, 21.0, 1.0) - road_temperature(0.0, 21.0, 1.0)).abs() < 0.05);
    }

    #[test]
    fn practice_is_alone_from_the_pits() {
        let f = run(&Pick { mode: Some(Mode::Practice), laps: Some(9), ai: Some(5), ..Pick::default() }).unwrap();
        assert_eq!(f.section("SESSION_0").unwrap().iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>(), ["NAME=Practice", "TYPE=1", "DURATION_MINUTES=0", "SPAWN_SET=PIT"]);
        assert_eq!(f.get("RACE", "CARS"), Some("1"));
        assert!(f.section("CAR_1").is_none());
        assert!(f.section("SESSION_1").is_none());
        assert_eq!(current(&f).mode, Some(Mode::Practice));
    }

    #[test]
    fn a_new_race() {
        let p = Pick {
            mode: Some(Mode::Race),
            car: Some("ks_bmw_m4_gt3".into()),
            skin: Some("01_cup_07".into()),
            track: Some("ks_nordschleife|endurance".into()),
            laps: Some(3),
            minutes: None,
            practice_minutes: None,
            qualify_minutes: None,
            ai: Some(4),
            ai_level: Some(88),
            aggression: Some(20),
            start: Some(5),
            weather: Some("sol_35_rain".into()),
            time: Some("10:30".into()),
            ambient: Some(14),
        };
        let f = run(&p).unwrap();
        for (s, k, v) in [
            ("RACE", "MODEL", "ks_bmw_m4_gt3"),
            ("RACE", "SKIN", "01_cup_07"),
            ("CAR_0", "SKIN", "01_cup_07"),
            ("CAR_0", "DRIVER_NAME", "Test Driver"),
            ("RACE", "TRACK", "ks_nordschleife"),
            ("RACE", "CONFIG_TRACK", "endurance"),
            ("RACE", "CARS", "5"),
            ("RACE", "RACE_LAPS", "3"),
            ("RACE", "AI_LEVEL", "90"),
            ("SESSION_0", "LAPS", "3"),
            ("SESSION_0", "STARTING_POSITION", "5"),
            ("SESSION_0", "SPAWN_SET", "START"),
            ("CAR_4", "MODEL", "ks_bmw_m4_gt3"),
            ("CAR_4", "AI_LEVEL", "88"),
            ("CAR_4", "AI_AGGRESSION", "20"),
            ("WEATHER", "NAME", "sol_35_rain"),
            ("LIGHTING", "__CM_WEATHER_TYPE", "7"),
            ("LIGHTING", "__CM_WEATHER_CONTROLLER", "pureCtrl"),
            ("LIGHTING", "SUN_ANGLE", "-40.00"),
            ("LIGHTING", "__TRACK_GEOTAG_LAT", "50.5"),
            ("LIGHTING", "__TRACK_GEOTAG_LONG", "-6.25"),
            ("TEMPERATURE", "AMBIENT", "14"),
            ("REMOTE", "ACTIVE", "0"),
        ] {
            assert_eq!(f.get(s, k), Some(v), "[{s}] {k}");
        }
        assert!(f.section("CAR_5").is_none());
        assert_eq!(f.get("LIGHTING", "__TRACK_TIMEZONE_OFFSET"), None, "Road America's time zone is gone");
        let road: f64 = f.num("TEMPERATURE", "ROAD").unwrap();
        assert!(road < 14.0, "negative coefficient: road colder than air, got {road}");
        // an online, replayed or benchmarked file is switched back off
        let mut online = Ini::parse(CM);
        for (s, k) in [("REMOTE", "ACTIVE"), ("REPLAY", "ACTIVE"), ("BENCHMARK", "ACTIVE"), ("RESTART", "ACTIVE")] {
            online.set(s, k, 1);
        }
        online.set("REMOTE", "__CM_EXTENDED", 1);
        online.set("SPECIAL_EVENT", "GUID", "x");
        online.set("CONDITION_0", "TYPE", "TIME");
        let f = edit(&online, &resolve(&p, &online, &test_content(), &skins).unwrap());
        for s in ["REMOTE", "REPLAY", "BENCHMARK", "RESTART"] {
            assert_eq!(f.get(s, "ACTIVE"), Some("0"), "{s}");
        }
        assert_eq!(f.get("REMOTE", "__CM_EXTENDED"), None);
        assert!(f.section("SPECIAL_EVENT").is_none() && f.section("CONDITION_0").is_none());
    }

    #[test]
    fn an_empty_file_gets_a_whole_race() {
        let old = Ini::default();
        let p = Pick { mode: Some(Mode::Race), car: Some("ks_mazda_mx5_cup".into()), track: Some("lilski_road_america|".into()), ai: Some(2), ..Pick::default() };
        let f = edit(&old, &resolve(&p, &old, &test_content(), &skins).unwrap());
        let cm = Ini::parse(CM);
        for s in ["RACE", "SESSION_0", "CAR_1", "GHOST_CAR", "GROOVE", "DYNAMIC_TRACK", "WIND", "LAP_INVALIDATOR", "HEADER"] {
            let mut a: Vec<&String> = f.section(s).unwrap().iter().map(|(k, _)| k).collect();
            let mut b: Vec<&String> = cm.section(s).unwrap().iter().map(|(k, _)| k).collect();
            a.sort();
            b.sort();
            b.retain(|k| *k != "AI_CLASS"); // left over from the game's own launcher, CM never writes it
            assert_eq!(a, b, "keys of [{s}]");
        }
    }

    #[test]
    fn refuses_what_ac_cannot_do() {
        let race = |p: Pick| run(&Pick { mode: Some(Mode::Race), ..p }).unwrap_err();
        assert!(race(Pick { car: Some("nope".into()), ..Pick::default() }).contains("not in AC"));
        assert!(race(Pick { track: Some("nope|".into()), ..Pick::default() }).contains("not in AC"));
        assert!(race(Pick { skin: Some("nope".into()), ..Pick::default() }).contains("no skin"));
        assert!(race(Pick { weather: Some("nope".into()), ..Pick::default() }).contains("not in AC"));
        assert!(race(Pick { ai: Some(24), ..Pick::default() }).contains("takes 24"));
        assert!(race(Pick { ai: Some(4), start: Some(6), ..Pick::default() }).contains("1 to 5"));
        assert!(race(Pick { laps: Some(0), ..Pick::default() }).contains("1 to 500"));
        assert!(race(Pick { time: Some("25:00".into()), ..Pick::default() }).contains("Bad time"));
        assert!(race(Pick { track: Some("la_canyons|freeroam".into()), ai: Some(1), ..Pick::default() }).contains("no AI line"));
        // carried-over AI cars are cut to what the new track takes
        let f = run(&Pick { track: Some("la_canyons|freeroam".into()), ..Pick::default() }).unwrap();
        assert_eq!((f.get("RACE", "CARS"), f.get("SESSION_0", "STARTING_POSITION")), (Some("1"), Some("1")));
        // another car: its own first skin, not the old car's
        assert_eq!(run(&Pick { car: Some("ks_bmw_m4_gt3".into()), ..Pick::default() }).unwrap().get("RACE", "SKIN"), Some("00_official"));
    }

    #[test]
    fn grid_uses_every_other_skin_and_unique_names() {
        let s: Vec<Skin> = skins("");
        let g = grid(40, &s, "04_CUP_29");
        assert_eq!(g.len(), 40);
        assert!(g.iter().all(|b| b.skin != "04_cup_29"));
        assert_eq!((g[0].skin.as_str(), g[1].skin.as_str(), g[2].skin.as_str()), ("00_official", "01_cup_07", "00_official"));
        let names: std::collections::BTreeSet<&String> = g.iter().map(|b| &b.driver).collect();
        assert_eq!(names.len(), 40);
        assert_eq!(grid(2, &[skin("only")], "only").len(), 2, "one skin: shared");
        assert!(grid(3, &[], "x").is_empty());
        let mut d = skin("a");
        d.driver = "A. Nakaya".into();
        d.country = "japan".into();
        let g = grid(2, &[d], "x");
        assert_eq!((g[0].driver.as_str(), g[0].code.as_str()), ("A. Nakaya", "JPN"));
        assert_ne!(g[1].driver, "A. Nakaya", "named once");
    }

    #[test]
    fn lenient_json() {
        let v = lenient(b"\xef\xbb\xbf{\"name\": \"A\r\n\tB\", \"tags\": [\"x\", ], \"p\": \"c:\\q \\\"z\\\"\",\n}").unwrap();
        assert_eq!(text(&v, "name"), "A B");
        assert_eq!(v["tags"].as_array().unwrap().len(), 1);
        assert_eq!(text(&v, "p"), "c: q \"z\"");
        let v = lenient(b"{\"name\": \"N\xfcrburgring\"}").unwrap();
        assert_eq!(text(&v, "name"), "N\u{fc}rburgring");
        assert!(lenient(b"not json").is_none());
    }

    #[test]
    fn odd_ui_values() {
        for (s, m) in [("25378", Some(25378)), ("5,793 m", Some(5793)), ("4.5 km", Some(4500)), ("20.832m", Some(20832)), ("", None), ("unknown", None)] {
            assert_eq!(length_m(s), m, "{s}");
        }
        assert_eq!(first_int(" 4"), Some(4));
        assert_eq!(first_int("24 pits"), Some(24));
        assert_eq!(degrees("50.3356\u{b0} N"), Some(50.3356));
        assert_eq!(degrees("-118.1125072"), Some(-118.1125072));
        assert_eq!(degrees("73.4 W"), Some(-73.4));
        assert_eq!(degrees("41\u{b0}55\u{2032}41\u{2033}N"), None);
        assert_eq!(degrees("lat"), None);
    }

    #[test]
    fn weather_types_as_cm_guesses_them() {
        for (id, k) in [("1_heavy_fog", 20), ("2_light_fog", 21), ("3_clear", 15), ("4_mid_clear", 16), ("5_light_clouds", 17), ("6_mid_clouds", 16), ("7_heavy_clouds", 19)] {
            assert_eq!(weather_kind(id), Some(k), "{id}");
        }
        assert_eq!(weather_kind("8_alpine_custom"), None);
    }

    fn scratch(name: &str) -> Dirs {
        let top = std::env::temp_dir().join(format!("laptrace-aclaunch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let d = Dirs { root: top.join("game"), docs: Some(top.join("docs")), backups: top.join("data/ac-backups") };
        let put = |p: PathBuf, t: &[u8]| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        let c = d.root.join("content");
        put(c.join("cars/ks_mazda_mx5_cup/ui/ui_car.json"), b"{\"name\":\"Mazda MX5 Cup\",\"brand\":\"Mazda\",\"class\":\"Race\",\"specs\":{\"bhp\":\"160bhp\",\"weight\":\"--\"},}");
        for s in ["00_official", "04_cup_29"] {
            put(c.join("cars/ks_mazda_mx5_cup/skins").join(s).join("preview.jpg"), b"x");
        }
        put(c.join("cars/no_ui/skins/a/preview.jpg"), b"x");
        put(c.join("cars/no_skins/ui/ui_car.json"), b"{}");
        put(c.join("tracks/lilski_road_america/ui/ui_track.json"), b"{\"name\":\"Road America\",\"length\":\"6448\",\"pitboxes\":\"24\"}");
        put(c.join("tracks/lilski_road_america/lilski_road_america.kn5"), b"x");
        put(c.join("tracks/lilski_road_america/ai/fast_lane.ai"), b"x");
        put(c.join("tracks/ring/ui/gp/ui_track.json"), b"{\"name\":\"Ring GP\",\"pitboxes\":\" 4\"}");
        put(c.join("tracks/ring/ui/gp/outline.png"), b"x");
        put(c.join("tracks/ring/models_gp.ini"), b"x");
        put(c.join("tracks/ring/ui/ghost/ui_track.json"), b"{\"name\":\"no model file\"}");
        put(c.join("weather/4_mid_clear/weather.ini"), b"[LAUNCHER]\r\nNAME=Mid Clear ; shown in menus\r\nTEMPERATURE_COEFF=1 ; x\r\n");
        put(c.join("weather/sol_35_rain/weather.ini"), b"[LAUNCHER]\nNAME=Rain (Sol)\nTEMPERATURE_COEFF=-0.5\n[__LAUNCHER_CM]\nWEATHER_TYPE=7\n");
        put(d.docs().unwrap().join(RACE_INI), CM.as_bytes());
        d
    }

    #[test]
    fn reads_a_content_folder() {
        let d = scratch("content");
        let c = read_content(&d.root);
        assert_eq!(c.cars.len(), 1, "no ui file, or no skins: not listed");
        let m = &c.cars[0];
        assert_eq!((m.name.as_str(), m.class.as_str(), m.power.as_str(), m.weight.as_str(), m.skin.as_str(), m.skins), ("Mazda MX5 Cup", "race", "160bhp", "", "00_official", 2));
        let t: Vec<(&str, Option<u32>, bool, bool)> = c.tracks.iter().map(|t| (t.key.as_str(), t.pits, t.ai, t.outline)).collect();
        assert_eq!(t, [("lilski_road_america|", Some(24), true, false), ("ring|gp", Some(4), false, true)]);
        assert_eq!(c.weather.iter().map(|w| (w.name.as_str(), w.kind, w.coef)).collect::<Vec<_>>(), [("Mid Clear", Some(16), 1.0), ("Rain (Sol)", Some(7), -0.5)]);
        std::fs::remove_dir_all(d.root.parent().unwrap()).unwrap();
    }

    #[test]
    fn prepare_backs_up_writes_and_restores() {
        let d = scratch("prep");
        let ini = d.docs().unwrap().join(RACE_INI);
        let p = Pick { mode: Some(Mode::Practice), ..Pick::default() };
        assert!(prepare(&d, &p, true).is_err(), "refused while AC runs");
        assert!(prepare(&d, &Pick { car: Some("nope".into()), ..p.clone() }, false).is_err());
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), CM, "untouched after a refusal");
        assert!(evolaunch::backups(&d.backups).is_empty());

        let w = prepare(&d, &p, false).unwrap();
        assert_eq!(w.changed, [RACE_INI]);
        assert_eq!(std::fs::read_to_string(d.backups.join(w.backup.unwrap().to_string()).join(RACE_INI)).unwrap(), CM);
        let f = read_ini(d.docs().unwrap()).unwrap();
        assert_eq!((current(&f).mode, current(&f).ai), (Some(Mode::Practice), Some(0)));
        assert!(!ini.with_extension("laptrace-tmp").exists());
        assert_eq!(prepare(&d, &p, false).unwrap(), Written { backup: None, changed: vec![] }, "nothing to write the second time");

        evolaunch::restore(&d.evo().unwrap(), false).unwrap();
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), CM);
        std::fs::remove_dir_all(d.root.parent().unwrap()).unwrap();
    }

    #[test]
    fn launch_is_steam_with_cms_uri() {
        let mgr = evolaunch::parse_env("WAYLAND_DISPLAY=wayland-1");
        let c = launch_command(&|_| None, &mgr);
        assert!(c.contains(&"--setenv=WAYLAND_DISPLAY=wayland-1".to_string()));
        assert_eq!(&c[c.len() - 4..], ["steam", "-applaunch", "244210", CM_URI]);
        assert!(!CM_URI.contains([' ', '%', '\'', '"', '&']), "nothing a shell or Steam would change");
    }

    #[test]
    fn knows_its_processes() {
        assert!(is_ac("Z:\\games\\steamapps\\common\\assettocorsa\\AssettoCorsa.exe"));
        assert!(is_ac("C:\\x\\acs.exe"));
        assert!(!is_ac("Z:\\x\\AssettoCorsaEVO.exe"));
        assert!(!is_ac("laptrace-server"));
    }

    #[test]
    fn folder_names_only() {
        assert!(safe("ks_bmw_m4") && safe("simtraxx_karlstad_0.7") && safe("-"));
        for s in ["", ".", "..", "a/b", "a\\b"] {
            assert!(!safe(s), "{s}");
        }
    }

    /// The real install, read-only:
    /// `LAPTRACE_AC_ROOT=/…/assettocorsa cargo test -p laptrace-server aclaunch::tests::real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_install() {
        let root = PathBuf::from(std::env::var("LAPTRACE_AC_ROOT").expect("the game folder"));
        let t0 = Instant::now();
        let c = read_content(&root);
        let took = t0.elapsed();
        let folders: std::collections::BTreeSet<&String> = c.tracks.iter().map(|t| &t.id).collect();
        println!("{} cars, {} skins, {} tracks, {} layouts, {} weathers, in {took:?}", c.cars.len(), c.cars.iter().map(|x| x.skins).sum::<usize>(), folders.len(), c.tracks.len(), c.weather.len());
        println!("no length {}, no pits {}, no AI line {}, no preview {}, no outline {}", c.tracks.iter().filter(|t| t.length_m.is_none()).count(), c.tracks.iter().filter(|t| t.pits.is_none()).count(), c.tracks.iter().filter(|t| !t.ai).count(), c.tracks.iter().filter(|t| !t.preview).count(), c.tracks.iter().filter(|t| !t.outline).count());
        println!("cars named by their folder: {:?}", c.cars.iter().filter(|x| x.name == x.id).map(|x| &x.id).collect::<Vec<_>>());
        println!("longest {:?}", c.tracks.iter().max_by_key(|t| t.length_m).map(|t| (&t.key, t.length_m)));
        println!("weather without a type {:?}", c.weather.iter().filter(|w| w.kind.is_none()).map(|w| &w.id).collect::<Vec<_>>());
        assert!(!c.cars.is_empty() && !c.tracks.is_empty() && !c.weather.is_empty());
        if let Ok(docs) = std::env::var("LAPTRACE_AC_DOCS") {
            // the real race.ini, read only: what "race again" would change
            let old = read_ini(Path::new(&docs)).unwrap();
            let text = std::fs::read(Path::new(&docs).join(RACE_INI)).unwrap();
            assert_eq!(old.text().as_bytes(), text, "round trip");
            let new = edit(&old, &resolve(&Pick::default(), &old, &c, &|car| read_skins(&root, car)).unwrap());
            println!("same race again: {:?}", diff(&old, &new));
            let p = Pick { mode: Some(Mode::Practice), track: Some("spa|".into()), ..Pick::default() };
            println!("practice at Spa:\n{}", diff(&old, &edit(&old, &resolve(&p, &old, &c, &|car| read_skins(&root, car)).unwrap())).join("\n"));
        }
    }
}
