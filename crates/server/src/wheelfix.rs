//! Wheel health, step 3 (#309): what to change, with the reason, per car; for
//! AC, writing it on the user's click (backup first) and putting it back; and
//! the laps before and after a change, side by side.
//!
//! **Suggestions** (pure: [`suggestions`]):
//! - FFB gain, from the per-lap |finalFF| histogram (ffbhealth.rs): aim the
//!   99th percentile of the force at 90 % of the wheel's output. While it clips,
//!   the force above full output is not seen, so the tail is extrapolated
//!   linearly from the quantile 10 % below where clipping starts. AC: the car's
//!   own multiplier in `cfg/user_ff.ini` (`[car] VALUE=`, AC's per-car slider),
//!   so other cars keep theirs. Other games: advice only.
//! - FFB filter (`[STEER] FILTER_FF` above 0.15 → 0.05), min force
//!   (`[FF_TWEAKS] MIN_FF` → 0 on a direct-drive wheel, named in
//!   `[CONTROLLERS] CONn`), AC's steering filter (→ 0). These are global.
//! - Rotation: the car's own steering wheel turns `2 × STEER_LOCK` lock to lock
//!   (`car.ini` in the car's `data` folder, or its encrypted `data.acd`, read
//!   with Content Manager's key scheme). AC's `[STEER] LOCK` below that makes
//!   the steering quicker than the real car and ends at the wheel's stop; the
//!   suggestion is the car's rotation, rounded up to 10°, to set in the wheel's
//!   own software too. Above the car's lock is fine: AC soft-locks.
//! - Pedals: brake `MAX` so the hardest stop seen reads 100 %; throttle and
//!   brake `MIN` (a dead zone) so a pedal at rest reads 0. AC maps a raw axis
//!   value r to `((r - MIN) / (MAX - MIN))^GAMMA`, so the raw value behind a
//!   reading v is `MIN + v^(1/GAMMA) · (MAX - MIN)`. This assumes the brake and
//!   throttle laptrace records are after AC's gamma.
//!
//! **Apply / restore.** Only on a click, refused while AC or CM runs (AC reads
//! its controls when it starts). Each apply backs the files it changes up to
//! `<data>/wheel-backups/<ms>/before/` (a missing user_ff.ini as `.absent`) and
//! keeps what it wrote in `after/`; keys are set in place by
//! `acrl::set_keys`, so every other byte stays as it was. Restore puts the
//! newest not yet restored backup back, byte for byte, and refuses when a file
//! no longer holds what laptrace wrote (changed in CM since). Every apply is a
//! row of `wheel_changes` with the newest lap id at the time, which splits the
//! car's laps into before and after for the comparison card.
//!
//! Development never writes the real files: tests use copies
//! (testdata/ac/controls-cm.ini) and `LAPTRACE_AC_DOCS` points a test server
//! at a copied Documents folder.

use crate::aclaunch::{self, Ini};
use crate::ffbhealth::{self, LapFfb, LapInputs, HIST_BINS, HIST_STEP};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const CONTROLS_INI: &str = "cfg/controls.ini";
pub const USER_FF_INI: &str = "cfg/user_ff.ini";
const FILES: [&str; 2] = [CONTROLS_INI, USER_FF_INI];
const AC_RUNNING: &str = "AC or Content Manager is running. Close it first: AC reads its controls when it starts.";

// ------------------------------------------------------------------ suggestions

/// One key to set in one of AC's files.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Edit {
    pub file: &'static str,
    pub section: String,
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    /// ffb_gain | ffb_filter | min_ff | steer_filter | rotation | brake_max | brake_min | throttle_min
    pub key: &'static str,
    pub title: String,
    pub from: Option<String>,
    pub to: String,
    pub reason: String,
    /// Something to do by hand too (the wheel's own software).
    pub note: Option<String>,
    /// True when the setting is shared by every car.
    pub global: bool,
    /// What Apply writes (AC); empty: advice only.
    pub edits: Vec<Edit>,
}

/// What AC has for one car.
pub struct AcCar<'a> {
    pub car: &'a str,
    pub controls: &'a Ini,
    /// `[car] VALUE` in user_ff.ini (None: not there, AC uses 1).
    pub per_car_ff: Option<f32>,
    /// The car's steering wheel rotation lock to lock, degrees.
    pub car_lock: Option<f32>,
}

/// The FFB gain change that puts the force's 99th percentile at 90 % of the wheel.
#[derive(Clone, Debug, PartialEq)]
pub struct Gain {
    pub factor: f32,
    /// Share of driving time at full output.
    pub clip: f32,
    /// The 99th percentile of the force, measured or (while clipping) estimated.
    pub q99: Option<f32>,
}

/// Aim and limits of the gain suggestion.
const TARGET: f32 = 0.9;
const MIN_DRIVING_MS: u64 = 60_000;

fn quantile(hist: &[u64], total: u64, q: f32) -> f32 {
    let want = q as f64 * total as f64;
    let mut cum = 0.0;
    for (i, &h) in hist.iter().enumerate() {
        let next = cum + h as f64;
        if next >= want && h > 0 {
            return (i as f32 + ((want - cum) / h as f64) as f32) * HIST_STEP;
        }
        cum = next;
    }
    1.0
}

pub fn gain(ffb: &[LapFfb]) -> Option<Gain> {
    let with: Vec<&LapFfb> = ffb.iter().filter(|f| f.hist.len() == HIST_BINS).collect();
    let clip_at = HIST_BINS - 1;
    if !with.is_empty() {
        let mut hist = vec![0u64; HIST_BINS];
        for f in &with {
            for (h, v) in hist.iter_mut().zip(&f.hist) {
                *h += *v as u64;
            }
        }
        let total: u64 = hist.iter().sum();
        if total < MIN_DRIVING_MS {
            return None;
        }
        let clip = hist[clip_at] as f32 / total as f32;
        let q99 = if clip < 0.01 {
            quantile(&hist, total, 0.99)
        } else {
            // The force is not seen above full output: carry the slope of the
            // tail below the clipping point on to the 99th percentile.
            let t = 1.0 - clip;
            let a = (t - 0.10).max(0.5).min(t - 0.01);
            let va = quantile(&hist, total, a);
            let top = clip_at as f32 * HIST_STEP;
            top + (top - va) / (t - a) * (0.99 - t)
        };
        return Some(Gain { factor: (TARGET / q99.max(0.05)).clamp(0.5, 1.5), clip, q99: Some(q99) });
    }
    // Laps stored before the histogram: the 95th percentile and the clipped share.
    let moving: u64 = ffb.iter().map(|f| f.moving_ms as u64).sum();
    if moving < MIN_DRIVING_MS {
        return None;
    }
    let clip = ffb.iter().map(|f| f.clip_ms as u64).sum::<u64>() as f32 / moving as f32;
    let mut p95: Vec<f32> = ffb.iter().map(|f| f.p95).collect();
    p95.sort_by(f32::total_cmp);
    let p95 = p95[p95.len() / 2];
    if clip >= 0.05 {
        return Some(Gain { factor: 0.8, clip, q99: None });
    }
    let t = 1.0 - clip;
    let q99 = if p95 >= 0.97 || t <= 0.951 { 1.0 } else { p95 + (0.98 - p95) / (t - 0.95) * 0.04 };
    Some(Gain { factor: (TARGET / q99.max(0.05)).clamp(0.5, 1.5), clip, q99: Some(q99) })
}

fn pct(v: f32) -> String {
    let p = v * 100.0;
    if p > 0.0 && p < 1.0 {
        format!("{p:.1} %")
    } else {
        format!("{p:.0} %")
    }
}

/// A number as AC's files hold it: up to 3 decimals, no trailing zeros.
fn num(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Down / up to the hundredth, ignoring float noise (-0.91 stays -0.91).
fn floor2(v: f32) -> f32 {
    ((v * 100.0) + 1e-3).floor() / 100.0
}

fn ceil2(v: f32) -> f32 {
    ((v * 100.0) - 1e-3).ceil() / 100.0
}

fn get(ini: &Ini, s: &str, k: &str) -> Option<f32> {
    ini.get(s, k).and_then(|v| v.trim().parse().ok())
}

/// A pedal's calibration in controls.ini.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pedal {
    pub min: f32,
    pub max: f32,
    pub gamma: f32,
}

impl Pedal {
    pub fn of(ini: &Ini, section: &str) -> Pedal {
        Pedal {
            min: get(ini, section, "MIN").unwrap_or(-1.0),
            max: get(ini, section, "MAX").unwrap_or(1.0),
            gamma: get(ini, section, "GAMMA").filter(|g| *g > 0.05).unwrap_or(1.0),
        }
    }

    /// The raw axis value behind a reading.
    pub fn raw(&self, reading: f32) -> f32 {
        self.min + reading.clamp(0.0, 1.0).powf(1.0 / self.gamma) * (self.max - self.min)
    }
}

/// Wheels without a gear or belt: no dead zone at the centre for min force to fill.
const DIRECT_DRIVE: &[&str] = &["moza", "simucube", "simagic", "fanatec dd", "podium", "csl dd", "gt dd", "clubsport dd", "vrs", "asetek", "cammus", "accuforce", "direct drive", "t818", "rs50", "pro wheel base", "conspit"];

/// A device name as CM writes it (the game PC's ends in a stray control byte).
fn clean(v: &str) -> &str {
    v.trim_matches(|c: char| c.is_whitespace() || c.is_control())
}

/// The direct-drive wheel bound in controls.ini, if any.
pub fn direct_drive(ini: &Ini) -> Option<String> {
    let names = ini.section("CONTROLLERS")?;
    names
        .iter()
        .filter(|(k, _)| k.starts_with("CON"))
        .map(|(_, v)| clean(v))
        .find(|v| DIRECT_DRIVE.iter().any(|d| v.to_lowercase().contains(d)))
        .map(str::to_string)
}

fn ac_edit(file: &'static str, section: &str, key: &str, value: String) -> Edit {
    Edit { file, section: section.into(), key: key.into(), value }
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    (!v.is_empty()).then(|| v[v.len() / 2])
}

/// Every suggestion for one car. `ac`: AC's settings when the car is an AC car.
pub fn suggestions(laps: &[LapInputs], ffb: &[LapFfb], ac: Option<&AcCar>) -> Vec<Suggestion> {
    let mut out = Vec::new();
    let s = |key, title: &str, from: Option<String>, to: String, reason: String| Suggestion { key, title: title.into(), from, to, reason, note: None, global: false, edits: vec![] };

    // FFB gain.
    if let Some(g) = gain(ffb).filter(|g| (g.factor - 1.0).abs() >= 0.05) {
        let why = match (g.q99, g.clip >= 0.005) {
            (Some(q), true) => format!("Full force {} of the time; the force would peak near {} of the wheel's output.", pct(g.clip), pct(q)),
            (None, _) => format!("Full force {} of the time: start 20 % lower, drive, and check again.", pct(g.clip)),
            (Some(q), false) => format!("99 % of the time the force stays under {} of the wheel's output: there is room for more detail.", pct(q)),
        };
        let aim = if g.q99.is_some() { " This puts it at about 90 %, with room to spare." } else { "" };
        match ac {
            Some(a) => {
                let v = a.per_car_ff.unwrap_or(1.0);
                let new = ((v * g.factor * 100.0).round() / 100.0).clamp(0.1, 2.0);
                if (new - v).abs() >= 0.01 {
                    let mut x = s("ffb_gain", "FFB gain for this car", Some(pct(v)), pct(new), format!("{why}{aim}"));
                    x.note = Some("AC's per-car FFB (the in-game slider); other cars keep theirs.".into());
                    x.edits = vec![ac_edit(USER_FF_INI, a.car, "VALUE", format!("{new:.3}"))];
                    out.push(x);
                }
            }
            None => {
                let change = (g.factor - 1.0) * 100.0;
                out.push(s("ffb_gain", "FFB gain", None, format!("{change:+.0} %"), format!("{why}{aim} Change it in the game's FFB settings for this car.")));
            }
        }
    }
    let Some(a) = ac else {
        pedal_advice(laps, &mut out);
        return out;
    };
    let ini = a.controls;
    // FFB filter.
    if let Some(f) = get(ini, "STEER", "FILTER_FF").filter(|f| *f > 0.15) {
        let mut x = s("ffb_filter", "FFB filter", Some(num(f)), "0.05".into(), "The filter smooths the force but delays it. 0.05 takes the grain out without the lag.".into());
        x.global = true;
        x.edits = vec![ac_edit(CONTROLS_INI, "STEER", "FILTER_FF", "0.05".into())];
        out.push(x);
    }
    // Min force.
    if let (Some(m), Some(w)) = (get(ini, "FF_TWEAKS", "MIN_FF").filter(|m| *m > 0.005), direct_drive(ini)) {
        let mut x = s("min_ff", "Min force", Some(pct(m)), "0 %".into(), format!("The {w} is direct drive: there is no dead zone around the centre to overcome, so min force only adds a notch there."));
        x.global = true;
        x.edits = vec![ac_edit(CONTROLS_INI, "FF_TWEAKS", "MIN_FF", "0".into())];
        out.push(x);
    }
    // Steering filter (wheel input only).
    let wheel = ini.get("HEADER", "INPUT_METHOD").is_none_or(|m| m.trim().eq_ignore_ascii_case("WHEEL"));
    if let Some(f) = get(ini, "STEER", "STEER_FILTER").filter(|f| *f > 0.0 && wheel) {
        let mut x = s("steer_filter", "Steering filter", Some(num(f)), "0".into(), "It delays the steering. A wheel needs none.".into());
        x.global = true;
        x.edits = vec![ac_edit(CONTROLS_INI, "STEER", "STEER_FILTER", "0".into())];
        out.push(x);
    }
    // Rotation.
    if let (Some(car), Some(lock)) = (a.car_lock, get(ini, "STEER", "LOCK")) {
        if lock < car - 10.0 {
            let to = (car / 10.0).ceil() * 10.0;
            let full: u32 = laps.iter().map(|l| l.lock_frames).sum();
            let hit = if full > 0 { " Your laps reach full lock: there the wheel is at its stop." } else { "" };
            let mut x = s(
                "rotation",
                "Wheel rotation",
                Some(format!("{lock:.0}°")),
                format!("{to:.0}°"),
                format!("This car's steering wheel turns {car:.0}° lock to lock; at {lock:.0}° the steering is quicker than the real car and ends at the wheel's stop.{hit} AC stops the wheel at the car's lock by itself."),
            );
            let w = direct_drive(ini).or_else(|| ini.get("CONTROLLERS", "CON0").map(|s| clean(s).to_string())).filter(|s| !s.is_empty()).unwrap_or_else(|| "the wheel".into());
            x.note = Some(format!("Set {w} to {to:.0}° (or more) in its own software too: AC's rotation must match the wheel's."));
            x.global = true;
            x.edits = vec![ac_edit(CONTROLS_INI, "STEER", "LOCK", format!("{to:.0}"))];
            out.push(x);
        }
    }
    // Pedals.
    if laps.len() >= 3 {
        let brake = Pedal::of(ini, "BRAKES");
        let throttle = Pedal::of(ini, "THROTTLE");
        let best = laps.iter().map(|l| l.brake_max).fold(0.0, f32::max);
        if (0.3..0.97).contains(&best) {
            let to = floor2(brake.raw(best) - 0.01);
            if to > brake.min + 0.2 && to < brake.max {
                let mut x = s("brake_max", "Brake range", Some(num(brake.max)), num(to), format!("Your hardest stop read {}. With the brake's maximum at {} that stop reads 100 %.", pct(best), num(to)));
                x.global = true;
                x.edits = vec![ac_edit(CONTROLS_INI, "BRAKES", "MAX", num(to))];
                out.push(x);
            }
        }
        let floors: Vec<f32> = laps.iter().map(|l| l.gas_floor).collect();
        let stuck = floors.iter().filter(|f| **f > 0.02).count();
        if stuck * 2 > laps.len() {
            let f = median(floors).unwrap_or(0.0);
            let to = ceil2(throttle.raw(f) + 0.01);
            if to < throttle.max - 0.2 && to > throttle.min {
                let mut x = s("throttle_min", "Throttle dead zone", Some(num(throttle.min)), num(to), format!("Off the pedal the throttle still reads {}. A minimum of {} makes that 0.", pct(f), num(to)));
                x.global = true;
                x.edits = vec![ac_edit(CONTROLS_INI, "THROTTLE", "MIN", num(to))];
                out.push(x);
            }
        }
        if let Some(d) = median(laps.iter().filter_map(|l| l.brake_at_full_gas).collect()).filter(|d| *d > 0.03) {
            let to = ceil2(brake.raw(d) + 0.01);
            if to < brake.max - 0.2 && to > brake.min {
                let mut x = s("brake_min", "Brake dead zone", Some(num(brake.min)), num(to), format!("At full throttle the brake still reads {}. A minimum of {} makes a resting foot read 0.", pct(d), num(to)));
                x.global = true;
                x.edits = vec![ac_edit(CONTROLS_INI, "BRAKES", "MIN", num(to))];
                out.push(x);
            }
        }
    }
    out
}

/// Pedal advice for games laptrace does not write to.
fn pedal_advice(laps: &[LapInputs], out: &mut Vec<Suggestion>) {
    if laps.len() < 3 {
        return;
    }
    let adv = |key, title: &str, to: &str, reason: String| Suggestion { key, title: title.into(), from: None, to: to.into(), reason, note: None, global: true, edits: vec![] };
    let best = laps.iter().map(|l| l.brake_max).fold(0.0, f32::max);
    if (0.3..0.97).contains(&best) {
        out.push(adv("brake_max", "Brake range", "lower max", format!("Your hardest stop read {}. Lower the brake's maximum in the game's or the pedals' calibration so it reads 100 %.", pct(best))));
    }
    let floors: Vec<f32> = laps.iter().map(|l| l.gas_floor).collect();
    if floors.iter().filter(|f| **f > 0.02).count() * 2 > laps.len() {
        let f = median(floors).unwrap_or(0.0);
        out.push(adv("throttle_min", "Throttle dead zone", "add", format!("Off the pedal the throttle still reads {}. Add a dead zone of about {} at the bottom.", pct(f), pct(f + 0.01))));
    }
    if let Some(d) = median(laps.iter().filter_map(|l| l.brake_at_full_gas).collect()).filter(|d| *d > 0.03) {
        out.push(adv("brake_min", "Brake dead zone", "add", format!("At full throttle the brake still reads {}. Add a dead zone of about {} at the bottom.", pct(d), pct(d + 0.01))));
    }
}

// ------------------------------------------------------------------ the car's steering lock

/// Content Manager's key for a car's data.acd (AcTools' AcdEncryption), from the folder name.
pub fn acd_key(id: &str) -> Vec<u8> {
    let s: Vec<i32> = id.to_lowercase().chars().map(|c| c as i32).collect();
    let n = s.len();
    let k0: i32 = s.iter().fold(0i32, |a, c| a.wrapping_add(*c));
    let mut k1 = 0i32;
    let mut i = 0;
    while i + 1 < n {
        k1 = k1.wrapping_mul(s[i]).wrapping_sub(s[i + 1]);
        i += 2;
    }
    let mut k2 = 0i32;
    let mut i = 1;
    while i + 3 < n {
        k2 = k2.wrapping_mul(s[i]);
        k2 /= s[i + 1] + 0x1b;
        k2 = k2.wrapping_sub(0x1b).wrapping_sub(s[i - 1]);
        i += 3;
    }
    let mut k3 = 0x1683i32;
    for c in s.iter().skip(1) {
        k3 = k3.wrapping_sub(*c);
    }
    let mut k4 = 0x42i32;
    let mut i = 1;
    while i + 4 < n {
        k4 = (s[i] + 0xf).wrapping_mul(k4).wrapping_mul(s[i - 1] + 0xf).wrapping_add(0x16);
        i += 4;
    }
    let mut k5 = 0x65i32;
    let mut i = 0;
    while i + 2 < n {
        k5 = k5.wrapping_sub(s[i]);
        i += 2;
    }
    let mut k6 = 0xabi32;
    let mut i = 0;
    while i + 2 < n {
        k6 %= s[i];
        i += 2;
    }
    let mut k7 = 0xabi32;
    for i in 0..n.saturating_sub(1) {
        k7 = (k7 / s[i]).wrapping_add(s[i + 1]);
    }
    [k0, k1, k2, k3, k4, k5, k6, k7].iter().map(|k| (k & 0xff).to_string()).collect::<Vec<_>>().join("-").into_bytes()
}

/// One file out of a car's data.acd.
pub fn acd_file(bytes: &[u8], car: &str, name: &str) -> Option<Vec<u8>> {
    let key = acd_key(car);
    let i32_at = |o: usize| bytes.get(o..o + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut o = if i32_at(0)? == -1111 { 8 } else { 0 };
    while o < bytes.len() {
        let nl = usize::try_from(i32_at(o)?).ok()?;
        let n = bytes.get(o + 4..o + 4 + nl)?;
        o += 4 + nl;
        let size = usize::try_from(i32_at(o)?).ok()?;
        o += 4;
        let data = bytes.get(o..o + size * 4)?;
        o += size * 4;
        if n.eq_ignore_ascii_case(name.as_bytes()) {
            return Some((0..size).map(|i| data[i * 4].wrapping_sub(key[i % key.len()])).collect());
        }
    }
    None
}

/// `[CONTROLS] STEER_LOCK` (from centre to one side) × 2.
pub fn car_lock_of(car_ini: &str) -> Option<f32> {
    let v: f32 = Ini::parse(car_ini).get("CONTROLS", "STEER_LOCK")?.trim().parse().ok()?;
    (v > 30.0 && v < 1800.0).then_some(v * 2.0)
}

/// The car's rotation lock to lock: its data folder, else its data.acd. Cached.
pub fn car_lock(cars: &Path, car: &str) -> Option<f32> {
    static CACHE: OnceLock<Mutex<BTreeMap<PathBuf, Option<f32>>>> = OnceLock::new();
    let dir = cars.join(car);
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some(v) = cache.lock().unwrap().get(&dir) {
        return *v;
    }
    let v = std::fs::read(dir.join("data/car.ini"))
        .ok()
        .or_else(|| acd_file(&std::fs::read(dir.join("data.acd")).ok()?, car, "car.ini"))
        .and_then(|b| car_lock_of(&String::from_utf8_lossy(&b)));
    cache.lock().unwrap().insert(dir, v);
    v
}

// ------------------------------------------------------------------ files

#[derive(Clone, Debug)]
pub struct Dirs {
    /// `Documents/Assetto Corsa` (or LAPTRACE_AC_DOCS).
    pub docs: Option<PathBuf>,
    /// The game's `content/cars`.
    pub cars: PathBuf,
    pub backups: PathBuf,
}

impl Dirs {
    pub fn new(app: &crate::Shared) -> Dirs {
        let d = aclaunch::Dirs::new(app);
        Dirs { docs: d.docs, cars: d.root.join("content/cars"), backups: app.db_path.parent().map(Path::to_path_buf).unwrap_or_default().join("wheel-backups") }
    }

    fn docs(&self) -> Result<&Path, String> {
        self.docs.as_deref().ok_or_else(|| "AC's Documents folder was not found: start AC once from Steam.".to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Applied {
    /// The backup (unix ms).
    pub backup: u64,
    pub changed: Vec<String>,
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let tmp = path.with_extension("laptrace-tmp");
    std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("write {}: {e}", path.display()))?;
    if std::fs::read(path).ok().as_deref() != Some(bytes) {
        return Err(format!("{} did not read back as written; restore the backup.", path.display()));
    }
    Ok(())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The file's text with `edits` (those for `file`) set in place.
pub fn edited(text: &str, file: &str, edits: &[Edit]) -> String {
    edits.iter().filter(|e| e.file == file).fold(text.to_string(), |t, e| crate::acrl::set_keys(&t, &e.section, &[(e.key.as_str(), e.value.as_str())]))
}

/// Back the files up and write the edits.
pub fn apply(d: &Dirs, edits: &[Edit], running: bool) -> Result<Applied, String> {
    if running {
        return Err(AC_RUNNING.into());
    }
    let docs = d.docs()?;
    if !docs.join(CONTROLS_INI).is_file() {
        return Err("controls.ini not found: set up your wheel in AC or Content Manager first.".into());
    }
    let mut plan = Vec::new();
    for rel in FILES {
        if !edits.iter().any(|e| e.file == rel) {
            continue;
        }
        let old = match std::fs::read(docs.join(rel)) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("{rel}: {e}")),
        };
        let text = old.as_deref().map(String::from_utf8_lossy).unwrap_or_default();
        let new = edited(&text, rel, edits);
        if old.as_deref() != Some(new.as_bytes()) {
            plan.push((rel, old, new));
        }
    }
    if plan.is_empty() {
        return Err("AC already has these values.".into());
    }
    let mut ts = now_ms();
    while d.backups.join(ts.to_string()).exists() {
        ts += 1;
    }
    let dir = d.backups.join(ts.to_string());
    for (rel, old, _) in &plan {
        let r = match old {
            Some(b) => write_atomic(&dir.join("before").join(rel), b),
            None => write_atomic(&dir.join("before").join(format!("{rel}.absent")), b""),
        };
        r.map_err(|e| format!("backup: {e}"))?;
    }
    let mut changed = Vec::new();
    for (rel, _, new) in &plan {
        write_atomic(&docs.join(rel), new.as_bytes())?;
        write_atomic(&dir.join("after").join(rel), new.as_bytes())?;
        changed.push(rel.to_string());
    }
    Ok(Applied { backup: ts, changed })
}

/// Backups not restored yet, newest first.
pub fn open_backups(d: &Dirs) -> Vec<u64> {
    crate::evolaunch::backups(&d.backups).into_iter().filter(|ts| !d.backups.join(ts.to_string()).join("restored").exists()).collect()
}

/// Put a backup back (the newest not restored, when `ts` is None).
pub fn restore(d: &Dirs, ts: Option<u64>, running: bool) -> Result<Applied, String> {
    if running {
        return Err(AC_RUNNING.into());
    }
    let docs = d.docs()?;
    let ts = match ts {
        Some(t) => t,
        None => *open_backups(d).first().ok_or("Nothing to restore: no change applied from laptrace.")?,
    };
    let dir = d.backups.join(ts.to_string());
    if dir.join("restored").exists() {
        return Err("That change was restored already.".into());
    }
    let files: Vec<&str> = FILES.iter().copied().filter(|rel| dir.join("after").join(rel).is_file()).collect();
    if files.is_empty() {
        return Err(format!("Backup {ts} not found."));
    }
    for rel in &files {
        let after = std::fs::read(dir.join("after").join(rel)).map_err(|e| format!("backup {ts}: {e}"))?;
        if std::fs::read(docs.join(rel)).ok() != Some(after) {
            return Err(format!("{rel} changed since laptrace wrote it (in Content Manager?): nothing restored."));
        }
    }
    for rel in &files {
        let before = dir.join("before").join(rel);
        if before.is_file() {
            write_atomic(&docs.join(rel), &std::fs::read(&before).map_err(|e| format!("backup {ts}: {e}"))?)?;
        } else if dir.join("before").join(format!("{rel}.absent")).is_file() {
            std::fs::remove_file(docs.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
        } else {
            return Err(format!("backup {ts} has no copy of {rel}."));
        }
    }
    std::fs::write(dir.join("restored"), now_ms().to_string()).map_err(|e| format!("backup: {e}"))?;
    Ok(Applied { backup: ts, changed: files.iter().map(|s| s.to_string()).collect() })
}

// ------------------------------------------------------------------ changes and before/after

fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS wheel_changes (backup INTEGER PRIMARY KEY, at_ms INTEGER NOT NULL, game TEXT NOT NULL, car TEXT NOT NULL, lap_id INTEGER NOT NULL, summary TEXT NOT NULL, restored_ms INTEGER)",
    )
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub backup: u64,
    pub at_ms: u64,
    pub game: String,
    pub car: String,
    /// The newest lap when it was applied: laps after it are "after".
    pub lap_id: i64,
    /// "FFB gain for this car: 100 % → 82 %", …
    pub summary: Vec<String>,
    pub restored_ms: Option<u64>,
}

fn record(conn: &Connection, c: &Change) -> rusqlite::Result<()> {
    ensure(conn)?;
    conn.execute(
        "INSERT OR REPLACE INTO wheel_changes (backup, at_ms, game, car, lap_id, summary, restored_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
        params![c.backup as i64, c.at_ms as i64, c.game, c.car, c.lap_id, serde_json::to_string(&c.summary).unwrap_or_default()],
    )?;
    Ok(())
}

fn changes(conn: &Connection) -> Vec<Change> {
    let has = conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'wheel_changes'", [], |_| Ok(())).optional().ok().flatten().is_some();
    if !has {
        return vec![];
    }
    let rows = conn.prepare("SELECT backup, at_ms, game, car, lap_id, summary, restored_ms FROM wheel_changes ORDER BY backup DESC").and_then(|mut st| {
        st.query_map([], |r| {
            Ok(Change {
                backup: r.get::<_, i64>(0)? as u64,
                at_ms: r.get::<_, i64>(1)? as u64,
                game: r.get(2)?,
                car: r.get(3)?,
                lap_id: r.get(4)?,
                summary: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default(),
                restored_ms: r.get::<_, Option<i64>>(6)?.map(|v| v as u64),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()
    });
    rows.unwrap_or_default()
}

/// One side of the comparison.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Side {
    pub laps: usize,
    pub ffb_laps: usize,
    /// Share of driving time at full force.
    pub clip: Option<f32>,
    /// Median of the laps' 95th-percentile force.
    pub ffb_p95: Option<f32>,
    /// Share of driving time at full steering lock.
    pub full_lock: Option<f32>,
    /// Hardest stop, lowest throttle, brake at full throttle (medians).
    pub brake_max: Option<f32>,
    pub gas_floor: Option<f32>,
    pub brake_drag: Option<f32>,
}

pub fn side(laps: &[LapInputs], ffb: &[LapFfb]) -> Side {
    let moving: u64 = ffb.iter().map(|f| f.moving_ms as u64).sum();
    let mov: u32 = laps.iter().map(|l| l.moving).sum();
    Side {
        laps: laps.len(),
        ffb_laps: ffb.len(),
        clip: (moving > 0).then(|| ffb.iter().map(|f| f.clip_ms as u64).sum::<u64>() as f32 / moving as f32),
        ffb_p95: median(ffb.iter().map(|f| f.p95).collect()),
        full_lock: (mov > 0).then(|| laps.iter().map(|l| l.lock_frames).sum::<u32>() as f32 / mov as f32),
        brake_max: (!laps.is_empty()).then(|| laps.iter().map(|l| l.brake_max).fold(0.0, f32::max)),
        gas_floor: median(laps.iter().map(|l| l.gas_floor).collect()),
        brake_drag: median(laps.iter().filter_map(|l| l.brake_at_full_gas).collect()),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Compare {
    pub change: Change,
    pub before: Side,
    pub after: Side,
}

// ------------------------------------------------------------------ context for the health page

/// AC's files and the applied changes, read once per request.
pub struct Context {
    controls: Option<Ini>,
    user_ff: Ini,
    locks: BTreeMap<String, Option<f32>>,
    changes: Vec<Change>,
}

impl Context {
    pub fn load(conn: &Connection, d: &Dirs, laps: &[ffbhealth::Lap]) -> Context {
        let read = |rel: &str| d.docs.as_ref().and_then(|p| std::fs::read(p.join(rel)).ok()).map(|b| Ini::parse(&String::from_utf8_lossy(&b)));
        let mut locks = BTreeMap::new();
        for l in laps.iter().filter(|l| l.game == "ac") {
            if !locks.contains_key(&l.car) {
                locks.insert(l.car.clone(), car_lock(&d.cars, &l.car));
            }
        }
        Context { controls: read(CONTROLS_INI), user_ff: read(USER_FF_INI).unwrap_or_default(), locks, changes: changes(conn) }
    }

    pub fn suggest(&self, game: &str, car: &str, laps: &[LapInputs], ffb: &[LapFfb]) -> Vec<Suggestion> {
        let ac = self.controls.as_ref().filter(|_| game == "ac").map(|controls| AcCar { car, controls, per_car_ff: get(&self.user_ff, car, "VALUE"), car_lock: self.locks.get(car).copied().flatten() });
        suggestions(laps, ffb, ac.as_ref())
    }

    /// The newest change applied for this car and not restored, once it has laps after it.
    pub fn compare(&self, game: &str, car: &str, laps: &[&ffbhealth::Lap]) -> Option<Compare> {
        let c = self.changes.iter().find(|c| c.game == game && c.car == car && c.restored_ms.is_none())?;
        let split = |after: bool| {
            let ls: Vec<&&ffbhealth::Lap> = laps.iter().filter(|l| (l.id > c.lap_id) == after).take(ffbhealth::LAPS_PER_CAR).collect();
            let inputs: Vec<LapInputs> = ls.iter().filter_map(|l| ffbhealth::lap_inputs(&crate::recorder::decode_columns(&l.blob))).collect();
            let ffb: Vec<LapFfb> = ls.iter().filter_map(|l| l.ffb.clone()).collect();
            side(&inputs, &ffb)
        };
        let after = split(true);
        (after.laps > 0 || after.ffb_laps > 0).then(|| Compare { change: c.clone(), before: split(false), after })
    }
}

// ------------------------------------------------------------------ HTTP

#[derive(Deserialize)]
struct ApplyBody {
    game: String,
    car: String,
    keys: Vec<String>,
}

#[derive(Serialize)]
struct ApplyReply {
    applied: Applied,
    summary: Vec<String>,
}

#[derive(Deserialize, Default)]
struct RestoreBody {
    backup: Option<u64>,
}

#[derive(Serialize)]
pub struct Status {
    pub ac_running: bool,
    pub docs: bool,
    /// The newest change that Restore would put back.
    pub restorable: Option<Change>,
}

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/wheel/status", axum::routing::get(status_http))
        .route("/api/wheel/apply", post(apply_http))
        .route("/api/wheel/restore", post(restore_http))
}

type Err = (StatusCode, String);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<Json<T>, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map(Json).map_err(|e| (StatusCode::CONFLICT, e))
}

async fn status_http(State(app): State<crate::Shared>) -> Result<Json<Status>, Err> {
    blocking(move || {
        let d = Dirs::new(&app);
        let conn = crate::store::open(&app.db_path).map_err(|e| e.to_string())?;
        let restorable = changes(&conn).into_iter().find(|c| c.restored_ms.is_none());
        Ok(Status { ac_running: aclaunch::ac_running(), docs: d.docs.as_ref().is_some_and(|p| p.join(CONTROLS_INI).is_file()), restorable })
    })
    .await
}

async fn apply_http(State(app): State<crate::Shared>, Json(b): Json<ApplyBody>) -> Result<Json<ApplyReply>, Err> {
    blocking(move || {
        if b.game != "ac" {
            return Err("laptrace writes AC's settings only.".into());
        }
        let d = Dirs::new(&app);
        let conn = crate::store::open(&app.db_path).map_err(|e| e.to_string())?;
        let laps = ffbhealth::player_laps(&conn, Some((&b.game, &b.car))).map_err(|e| e.to_string())?;
        let recent = &laps[..laps.len().min(ffbhealth::LAPS_PER_CAR)];
        let inputs: Vec<LapInputs> = recent.iter().filter_map(|l| ffbhealth::lap_inputs(&crate::recorder::decode_columns(&l.blob))).collect();
        let ffb: Vec<LapFfb> = laps.iter().filter_map(|l| l.ffb.clone()).take(ffbhealth::LAPS_PER_CAR).collect();
        let ctx = Context::load(&conn, &d, &laps);
        let picked: Vec<Suggestion> = ctx.suggest(&b.game, &b.car, &inputs, &ffb).into_iter().filter(|s| b.keys.iter().any(|k| k == s.key) && !s.edits.is_empty()).collect();
        if picked.is_empty() {
            return Err("Nothing to apply: the suggestions changed (reload the page).".into());
        }
        let edits: Vec<Edit> = picked.iter().flat_map(|s| s.edits.clone()).collect();
        let applied = apply(&d, &edits, aclaunch::ac_running())?;
        let summary: Vec<String> = picked.iter().map(|s| format!("{}: {} → {}", s.title, s.from.as_deref().unwrap_or("—"), s.to)).collect();
        let lap_id: i64 = conn.query_row("SELECT COALESCE(MAX(id), 0) FROM laps", [], |r| r.get(0)).unwrap_or(0);
        let c = Change { backup: applied.backup, at_ms: now_ms(), game: b.game, car: b.car, lap_id, summary: summary.clone(), restored_ms: None };
        if let Err(e) = record(&conn, &c) {
            eprintln!("laptrace-server: wheel change not recorded: {e}");
        }
        eprintln!("laptrace-server: AC wheel settings written for {} (backup {}): {:?}", c.car, applied.backup, summary);
        Ok(ApplyReply { applied, summary })
    })
    .await
}

async fn restore_http(State(app): State<crate::Shared>, body: Option<Json<RestoreBody>>) -> Result<Json<Applied>, Err> {
    let ts = body.map(|b| b.0).unwrap_or_default().backup;
    blocking(move || {
        let d = Dirs::new(&app);
        let r = restore(&d, ts, aclaunch::ac_running())?;
        if let Ok(conn) = crate::store::open(&app.db_path) {
            let _ = ensure(&conn).and_then(|_| conn.execute("UPDATE wheel_changes SET restored_ms = ?1 WHERE backup = ?2", params![now_ms() as i64, r.backup as i64]));
        }
        eprintln!("laptrace-server: AC wheel settings restored from backup {}", r.backup);
        Ok(r)
    })
    .await
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    /// The game PC's controls.ini (CM, a Moza R5 bound as the wheel), 2026-12-03.
    const CONTROLS: &str = include_str!("../testdata/ac/controls-cm.ini");
    const USER_FF: &str = "[bsk_hyundai_i30n]\r\nVALUE=1.000\r\n[ks_mazda_mx5_cup]\r\nVALUE=1.000\r\n";

    fn lapffb(hist: Vec<u32>) -> LapFfb {
        let moving: u32 = hist.iter().sum();
        LapFfb { moving_ms: moving, clip_ms: hist[HIST_BINS - 1], peak: 1.0, p95: 0.7, clips: vec![], hist }
    }

    /// Driving time spread evenly from 0 to `top` (|finalFF|), plus `clip_ms` at full force.
    fn flat(top: f32, ms: u32, clip_ms: u32) -> LapFfb {
        let mut h = vec![0u32; HIST_BINS];
        let bins = ((top / HIST_STEP).round() as usize).min(HIST_BINS - 1);
        for b in h.iter_mut().take(bins) {
            *b = ms / bins as u32;
        }
        h[HIST_BINS - 1] += clip_ms;
        lapffb(h)
    }

    fn inputs(brake_max: f32, gas_floor: f32, drag: Option<f32>, lock_frames: u32) -> LapInputs {
        LapInputs { brake_max, gas_floor, brake_at_full_gas: drag, moving: 6000, lock_frames, steer_peak: 0.5, brake_rise_ms: Some(120.0), lock_spots: vec![] }
    }

    #[test]
    fn light_ffb_gets_more_gain_clipping_gets_less() {
        // Forces spread 0..0.5, never clipping: the 99th percentile is ~0.5, gain ×1.5 (the cap per step).
        let g = gain(&[flat(0.5, 100_000, 0)]).unwrap();
        assert!((g.q99.unwrap() - 0.495).abs() < 0.01, "{g:?}");
        assert_eq!(g.factor, 1.5);
        // Spread 0..0.8: ×~1.13.
        let g = gain(&[flat(0.8, 100_000, 0)]).unwrap();
        assert!((g.factor - 0.9 / 0.792).abs() < 0.02, "{g:?}");
        // Spread 0..0.98 with 5 % clipping: the tail extrapolates above full output.
        let g = gain(&[flat(0.98, 95_000, 5_000)]).unwrap();
        assert!((g.clip - 0.05).abs() < 0.001);
        let q = g.q99.unwrap();
        assert!(q > 1.0 && q < 1.2, "{g:?}");
        assert!(g.factor < 0.9 && g.factor > 0.7, "{g:?}");
        // Too little driving: nothing.
        assert!(gain(&[flat(0.5, 30_000, 0)]).is_none());
    }

    #[test]
    fn legacy_laps_without_histogram() {
        let old = LapFfb { moving_ms: 100_000, clip_ms: 8_000, peak: 1.0, p95: 0.99, clips: vec![], hist: vec![] };
        assert_eq!(gain(&[old]).unwrap().factor, 0.8);
        let light = LapFfb { moving_ms: 100_000, clip_ms: 0, peak: 0.5, p95: 0.4, clips: vec![], hist: vec![] };
        assert!(gain(&[light]).unwrap().factor > 1.0);
    }

    fn ac<'a>(ini: &'a Ini, lock: Option<f32>) -> AcCar<'a> {
        AcCar { car: "ks_mazda_mx5_cup", controls: ini, per_car_ff: Some(1.0), car_lock: lock }
    }

    #[test]
    fn suggestions_for_the_game_pc() {
        let ini = Ini::parse(CONTROLS);
        assert_eq!(direct_drive(&ini).as_deref(), Some("MOZA R5 Base"));
        let laps = vec![inputs(0.85, 0.04, Some(0.06), 10); 4];
        let s = suggestions(&laps, &[flat(0.98, 95_000, 5_000)], Some(&ac(&ini, Some(972.0))));
        let by = |k: &str| s.iter().find(|x| x.key == k).unwrap_or_else(|| panic!("no {k}: {s:?}"));
        let g = by("ffb_gain");
        assert_eq!(g.edits[0].file, USER_FF_INI);
        assert_eq!((g.edits[0].section.as_str(), g.edits[0].key.as_str()), ("ks_mazda_mx5_cup", "VALUE"));
        assert!(g.edits[0].value.parse::<f32>().unwrap() < 0.9);
        assert!(g.reason.contains("5 %"), "{}", g.reason);
        assert_eq!(by("min_ff").edits[0].value, "0");
        assert!(by("min_ff").reason.contains("MOZA R5 Base"));
        let r = by("rotation");
        assert_eq!((r.from.as_deref(), r.to.as_str()), (Some("900°"), "980°"));
        assert!(r.note.as_ref().unwrap().contains("MOZA R5 Base"));
        // Brake: gamma 2.4, the hardest stop read 0.85 → raw 0.868 → MAX 0.85.
        let b = by("brake_max");
        assert_eq!(b.edits[0], ac_edit(CONTROLS_INI, "BRAKES", "MAX", "0.85".into()));
        // Throttle (gamma 1): resting 4 % → MIN -1 + 0.08 + 0.01 = -0.91.
        assert_eq!(by("throttle_min").to, "-0.91");
        assert!(s.iter().all(|x| x.key != "ffb_filter" && x.key != "steer_filter"), "FILTER_FF 0.05 and STEER_FILTER 0 are fine");
        // No rotation suggestion when AC turns further than the car.
        let s = suggestions(&laps, &[], Some(&ac(&ini, Some(480.0))));
        assert!(s.iter().all(|x| x.key != "rotation" && x.key != "ffb_gain"));
    }

    #[test]
    fn other_games_get_advice_only() {
        let laps = vec![inputs(0.8, 0.0, None, 0); 3];
        let s = suggestions(&laps, &[flat(0.5, 100_000, 0)], None);
        assert!(s.iter().all(|x| x.edits.is_empty()));
        assert_eq!(s.iter().find(|x| x.key == "ffb_gain").unwrap().to, "+50 %");
        assert!(s.iter().any(|x| x.key == "brake_max"));
    }

    #[test]
    fn healthy_setup_gets_nothing() {
        let ini = Ini::parse("[HEADER]\r\nINPUT_METHOD=WHEEL\r\n[STEER]\r\nLOCK=1080\r\nFILTER_FF=0.05\r\nSTEER_FILTER=0\r\n[FF_TWEAKS]\r\nMIN_FF=0\r\n");
        let laps = vec![inputs(1.0, 0.0, Some(0.0), 0); 5];
        assert_eq!(suggestions(&laps, &[flat(0.9, 100_000, 0)], Some(&ac(&ini, Some(972.0)))), vec![]);
    }

    #[test]
    fn acd_key_is_content_managers() {
        // Verified on the game PC: these keys decode ks_mazda_mx5_cup's and
        // ks_porsche_911_gt3_rs's data.acd to readable car.ini (STEER_LOCK 486 and 400).
        let k = String::from_utf8(acd_key("ks_mazda_mx5_cup")).unwrap();
        assert_eq!(k.split('-').count(), 8);
        // Round trip through a synthetic acd.
        let key = acd_key("my_car");
        let plain = b"[CONTROLS]\r\nSTEER_LOCK=270\r\n";
        let mut acd = Vec::new();
        for (name, data) in [("aero.ini", &b"x"[..]), ("car.ini", &plain[..])] {
            acd.extend((name.len() as i32).to_le_bytes());
            acd.extend(name.as_bytes());
            acd.extend((data.len() as i32).to_le_bytes());
            for (i, b) in data.iter().enumerate() {
                acd.extend((b.wrapping_add(key[i % key.len()]) as i32).to_le_bytes());
            }
        }
        let out = acd_file(&acd, "my_car", "car.ini").unwrap();
        assert_eq!(out, plain);
        assert_eq!(car_lock_of(&String::from_utf8(out).unwrap()), Some(540.0));
        assert!(acd_file(&acd, "other_car", "car.ini").is_some_and(|b| b != plain));
    }

    fn scratch(name: &str, user_ff: bool) -> Dirs {
        let top = std::env::temp_dir().join(format!("laptrace-wheelfix-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let d = Dirs { docs: Some(top.join("docs")), cars: top.join("cars"), backups: top.join("data/wheel-backups") };
        let docs = d.docs.as_ref().unwrap();
        std::fs::create_dir_all(docs.join("cfg")).unwrap();
        std::fs::write(docs.join(CONTROLS_INI), CONTROLS).unwrap();
        if user_ff {
            std::fs::write(docs.join(USER_FF_INI), USER_FF).unwrap();
        }
        d
    }

    fn read(d: &Dirs, rel: &str) -> Option<Vec<u8>> {
        std::fs::read(d.docs.as_ref().unwrap().join(rel)).ok()
    }

    fn cleanup(d: &Dirs) {
        std::fs::remove_dir_all(d.docs.as_ref().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn apply_and_restore_round_trip_byte_for_byte() {
        let d = scratch("rt", true);
        let ini = Ini::parse(CONTROLS);
        let laps = vec![inputs(0.85, 0.04, Some(0.06), 10); 4];
        let s = suggestions(&laps, &[flat(0.98, 95_000, 5_000)], Some(&ac(&ini, Some(972.0))));
        let edits: Vec<Edit> = s.iter().flat_map(|x| x.edits.clone()).collect();
        assert!(apply(&d, &edits, true).unwrap_err().contains("running"));
        let a = apply(&d, &edits, false).unwrap();
        assert_eq!(a.changed, vec![CONTROLS_INI.to_string(), USER_FF_INI.to_string()]);
        // Only the suggested keys changed; every other line is as it was.
        let new = String::from_utf8(read(&d, CONTROLS_INI).unwrap()).unwrap();
        let (old_l, new_l): (Vec<&str>, Vec<&str>) = (CONTROLS.split('\n').collect(), new.split('\n').collect());
        assert_eq!(old_l.len(), new_l.len());
        let diff: Vec<&str> = new_l.iter().zip(&old_l).filter(|(a, b)| a != b).map(|(a, _)| a.trim_end()).collect();
        assert_eq!(diff, vec!["MAX=0.85", "MIN=-0.37", "MIN_FF=0", "LOCK=980", "MIN=-0.91"], "{diff:?}");
        assert!(new.contains("\r\n") && !new.replace("\r\n", "").contains('\n'), "CRLF kept");
        let ff = String::from_utf8(read(&d, USER_FF_INI).unwrap()).unwrap();
        assert!(ff.starts_with("[bsk_hyundai_i30n]\r\nVALUE=1.000\r\n[ks_mazda_mx5_cup]\r\nVALUE=0.") && ff.ends_with("\r\n"), "{ff:?}");
        // The parse agrees.
        let p = ffbhealth::parse_controls(&new);
        assert_eq!((p.lock, p.min_ff), (Some(980.0), Some(0.0)));
        // Again: nothing to do.
        assert!(apply(&d, &edits, false).unwrap_err().contains("already"));
        // Restore: byte for byte.
        assert!(restore(&d, None, true).is_err());
        let r = restore(&d, None, false).unwrap();
        assert_eq!(r.backup, a.backup);
        assert_eq!(read(&d, CONTROLS_INI).unwrap(), CONTROLS.as_bytes());
        assert_eq!(read(&d, USER_FF_INI).unwrap(), USER_FF.as_bytes());
        assert!(restore(&d, None, false).unwrap_err().contains("Nothing to restore"));
        assert!(open_backups(&d).is_empty());
        cleanup(&d);
    }

    #[test]
    fn restore_refuses_after_a_change_in_cm_and_removes_a_file_it_created() {
        let d = scratch("cm", false);
        let edits = vec![ac_edit(USER_FF_INI, "ks_mazda_mx5_cup", "VALUE", "0.800".into()), ac_edit(CONTROLS_INI, "FF_TWEAKS", "MIN_FF", "0".into())];
        apply(&d, &edits, false).unwrap();
        assert_eq!(read(&d, USER_FF_INI).unwrap(), b"[ks_mazda_mx5_cup]\r\nVALUE=0.800\r\n\r\n");
        // CM changes controls.ini: restore refuses and writes nothing.
        let docs = d.docs.clone().unwrap();
        let cm = CONTROLS.replace("FF_GAIN=0.85", "FF_GAIN=0.7");
        std::fs::write(docs.join(CONTROLS_INI), &cm).unwrap();
        assert!(restore(&d, None, false).unwrap_err().contains("changed since"));
        assert_eq!(read(&d, CONTROLS_INI).unwrap(), cm.as_bytes());
        assert!(read(&d, USER_FF_INI).is_some());
        // Put laptrace's version back: restore removes user_ff.ini, which was not there.
        std::fs::write(docs.join(CONTROLS_INI), edited(CONTROLS, CONTROLS_INI, &edits)).unwrap();
        restore(&d, None, false).unwrap();
        assert_eq!(read(&d, CONTROLS_INI).unwrap(), CONTROLS.as_bytes());
        assert!(read(&d, USER_FF_INI).is_none());
        cleanup(&d);
    }

    #[test]
    fn changes_split_laps_before_and_after() {
        let conn = Connection::open_in_memory().unwrap();
        assert!(changes(&conn).is_empty());
        let c = Change { backup: 5, at_ms: 9, game: "ac".into(), car: "x".into(), lap_id: 10, summary: vec!["Min force: 5 % → 0 %".into()], restored_ms: None };
        record(&conn, &c).unwrap();
        let ctx = Context { controls: None, user_ff: Ini::default(), locks: BTreeMap::new(), changes: changes(&conn) };
        let lap = |id| ffbhealth::Lap { id, game: "ac".into(), track: "t".into(), layout: String::new(), car: "x".into(), blob: vec![], ffb: Some(flat(0.5, 60_000, 0)) };
        let before = [lap(9), lap(8)];
        assert!(ctx.compare("ac", "x", &before.iter().collect::<Vec<_>>()).is_none(), "no laps after yet");
        let all = [lap(12), lap(11), lap(9), lap(8)];
        let cmp = ctx.compare("ac", "x", &all.iter().collect::<Vec<_>>()).unwrap();
        assert_eq!((cmp.before.ffb_laps, cmp.after.ffb_laps), (2, 2));
        assert_eq!(cmp.after.clip, Some(0.0));
        let s = side(&[inputs(0.9, 0.0, Some(0.01), 60)], &[]);
        assert_eq!((s.brake_max, s.full_lock), (Some(0.9), Some(0.01)));
    }
}
