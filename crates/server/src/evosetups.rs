//! AC EVO's built-in setup presets (#167, part of #119), read-only.
//!
//! Every car ships its presets inside the encrypted `content.kspkg` as
//! `content\cars\<car>\data\setup\<name>.carsetup`: a bare `CarSetupData`
//! protobuf, the same message a saved setup is (decoded by `evosetup.rs`).
//! Beside them is `<name>.carsetuplimits`, a `CarSetupDataLimits` that mirrors
//! `CarSetupData` field for field, each leaf a `SetupSettingLimits` (step, min,
//! max, unit, digits, adjustable, and for some a lookup curve from menu click
//! to value). The car's `CarData` names its default setup and limits. Format
//! and how it was found: docs/evo-setups.md. (The issue's `.mecha` does not
//! exist; the files are `.carsetup`.)
//!
//! The package is opened read-only (evocontent.rs), only the setup folders are
//! read, and the result is kept in memory until the package's size or mtime
//! changes. Nothing is ever written.
//!
//! `GET /api/evo/presets` returns every car with its presets, their values,
//! and the limits each one uses; the user's own saved setups (`evosetup.rs`)
//! are added to their car when the folder names it.

use crate::evocontent::{self, Package};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

// ------------------------------------------------------------------ limits

/// One `SetupSettingLimits` (CarSetupLimits.proto, embedded in the exe).
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Limit {
    pub step: f32,
    pub min: f32,
    pub max: f32,
    /// `is_modifiable`: the setup menu lets you change it.
    pub adjustable: bool,
    /// `hide_value`: the menu shows clicks, not the value.
    pub clicks: bool,
    /// `is_negative`.
    pub negative: bool,
    pub unit: String,
    /// `fractional_digits`, when set.
    pub digits: Option<i32>,
    /// `curve`: (menu click, value), for settings like the ARBs.
    pub lut: Vec<(f32, f32)>,
}

#[derive(Clone, Copy)]
enum L {
    Leaf,
    Msg(&'static [(u32, &'static str, L, bool)]),
}

// (field, name as in CarSetupData, type, repeated). Names follow CarSetup.proto
// so a limit's key is the same as its value's key from evosetup::decode.
const BUMP: &[(u32, &str, L, bool)] = &[(1, "range", L::Leaf, false), (2, "rate", L::Leaf, false)];
const SUSP: &[(u32, &str, L, bool)] = &[
    (1, "wheel_rate", L::Leaf, false),
    (2, "bump_stop_up", L::Msg(BUMP), false),
    (3, "bump_stop_down", L::Msg(BUMP), false),
    (4, "helper_rate", L::Leaf, false),
    (5, "helper_range", L::Leaf, false),
];
const DAMP: &[(u32, &str, L, bool)] = &[(1, "slow_bump", L::Leaf, false), (2, "fast_bump", L::Leaf, false), (3, "slow_rebound", L::Leaf, false), (4, "fast_rebound", L::Leaf, false)];
const ALIGN: &[(u32, &str, L, bool)] = &[
    (1, "pressure", L::Leaf, false),
    (2, "camber", L::Leaf, false),
    (3, "toe", L::Leaf, false),
    (4, "caster", L::Leaf, false),
    (5, "static_camber", L::Leaf, false),
    (6, "toe_out_linear", L::Leaf, false),
    (7, "compound", L::Leaf, false),
];
const BRAKES: &[(u32, &str, L, bool)] = &[(1, "front_bias", L::Leaf, false), (2, "torque_multiplier", L::Leaf, false), (3, "brake_ducts", L::Leaf, true)];
const DIFF: &[(u32, &str, L, bool)] = &[
    (1, "power", L::Leaf, false),
    (2, "coast", L::Leaf, false),
    (3, "preload", L::Leaf, false),
    (4, "friction_faces", L::Leaf, false),
    (5, "power_ramp_deg", L::Leaf, false),
    (6, "coast_ramp_deg", L::Leaf, false),
];
const BALANCE: &[(u32, &str, L, bool)] = &[(1, "arbs", L::Leaf, true), (2, "steer_ratio", L::Leaf, false), (3, "brakes", L::Msg(BRAKES), false), (4, "differential", L::Msg(DIFF), false)];
const ELEC: &[(u32, &str, L, bool)] = &[
    (1, "tc1", L::Leaf, false),
    (2, "tc2", L::Leaf, false),
    (3, "abs", L::Leaf, false),
    (4, "engine_map", L::Leaf, false),
    (5, "telemetry_laps_to_record", L::Leaf, false),
    (6, "esc", L::Leaf, false),
    (7, "turbo_boost_lv", L::Leaf, false),
    (8, "ers_deployment_map", L::Leaf, false),
    (9, "ers_recharge_lv", L::Leaf, false),
    (10, "ers_heat_charging", L::Leaf, false),
    (11, "ebb", L::Leaf, false),
];
// The limits call it `collar_positions`; the setup `collar_positions_mm`.
const AERO: &[(u32, &str, L, bool)] = &[
    (1, "collar_positions_mm", L::Leaf, true),
    (2, "front_target_height", L::Leaf, false),
    (3, "rear_target_height", L::Leaf, false),
    (4, "front_wing_angle", L::Leaf, false),
    (5, "rear_wing_angle", L::Leaf, false),
];
const FUEL: &[(u32, &str, L, bool)] = &[(1, "fuel", L::Leaf, false)];
const LIMITS: &[(u32, &str, L, bool)] = &[
    (1, "mechanical_balance", L::Msg(BALANCE), false),
    (2, "suspensions", L::Msg(SUSP), true),
    (3, "dampers", L::Msg(DAMP), true),
    (4, "alignments", L::Msg(ALIGN), true),
    (5, "electronics", L::Msg(ELEC), false),
    (6, "aero", L::Msg(AERO), false),
    (7, "fuel_strategy", L::Msg(FUEL), false),
];

fn f32_at(f: &[pb::Field], n: u32) -> Option<f32> {
    match pb::get(f, n)? {
        pb::Val::I32(b) => Some(f32::from_le_bytes(*b)).filter(|v| v.is_finite()),
        _ => None,
    }
}

fn round(v: f32) -> f32 {
    // f32 noise (0.1 -> 0.100000001): keep what the file means.
    ((f64::from(v) * 1e5).round() / 1e5) as f32
}

use crate::evolaunch::pb;

fn leaf(b: &[u8]) -> Option<Limit> {
    let f = pb::parse(b)?;
    let flag = |n| pb::uint(&f, n).unwrap_or(0) != 0;
    let mut lut = Vec::new();
    if let Some(curve) = pb::bytes(&f, 9).and_then(pb::parse) {
        // CurveDataEx: repeated entries (1), each { x (1), …, y (10) }.
        for e in curve.iter().filter(|e| e.num == 1) {
            let pb::Val::Len(eb) = &e.val else { continue };
            let Some(ef) = pb::parse(eb) else { continue };
            if let (Some(x), Some(y)) = (f32_at(&ef, 1), f32_at(&ef, 10)) {
                lut.push((round(x), round(y)));
            }
        }
    }
    Some(Limit {
        step: round(f32_at(&f, 1).unwrap_or(0.0)),
        min: round(f32_at(&f, 2).unwrap_or(0.0)),
        max: round(f32_at(&f, 3).unwrap_or(0.0)),
        adjustable: flag(4),
        clicks: flag(5),
        negative: flag(11),
        unit: pb::string(&f, 7).unwrap_or_default(),
        digits: pb::uint(&f, 8).map(|d| d as i64 as i32),
        lut,
    })
}

fn walk(b: &[u8], schema: &[(u32, &str, L, bool)], prefix: &str, out: &mut BTreeMap<String, Limit>) -> Option<()> {
    let mut seen: HashMap<u32, usize> = HashMap::new();
    for fld in pb::parse(b)? {
        let Some(&(_, name, ty, rep)) = schema.iter().find(|d| d.0 == fld.num) else { continue };
        let pb::Val::Len(body) = &fld.val else { continue };
        let i = seen.entry(fld.num).or_default();
        let key = if rep { format!("{prefix}{name}[{i}]") } else { format!("{prefix}{name}") };
        *i += 1;
        match ty {
            L::Leaf => {
                if let Some(l) = leaf(body) {
                    out.insert(key, l);
                }
            }
            L::Msg(sub) => walk(body, sub, &format!("{key}."), out)?,
        }
    }
    Some(())
}

/// Decode a `.carsetuplimits` into limits keyed like the setup's values
/// (`alignments[0].camber`, `mechanical_balance.arbs[1]`).
pub fn limits(b: &[u8]) -> Option<BTreeMap<String, Limit>> {
    let mut out = BTreeMap::new();
    walk(b, LIMITS, "", &mut out)?;
    (!out.is_empty()).then_some(out)
}

// ------------------------------------------------------------------ presets

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Preset {
    /// File name, e.g. `ks_ferrari_296_gt3_safe.carsetup`.
    pub file: String,
    /// Short name for the page, e.g. `Safe`.
    pub name: String,
    /// The one the car's `CarData` names.
    pub default: bool,
    /// One of the user's saved setups (Saved Games/ACE/Car Setups), not the game's.
    pub saved: bool,
    pub track: String,
    /// Key into the car's `limits`, or empty when none fits.
    pub limits: String,
    /// `final_state_name`: the car variant the setup is for.
    pub variant: String,
    pub values: BTreeMap<String, f64>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CarPresets {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub class: String,
    pub presets: Vec<Preset>,
    /// Limits file name (without extension) -> limits.
    pub limits: BTreeMap<String, BTreeMap<String, Limit>>,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Presets {
    pub cars: Vec<CarPresets>,
    pub note: Option<String>,
}

/// Numbers and the variant name out of a decoded setup.
fn values(b: &[u8]) -> Option<(BTreeMap<String, f64>, String)> {
    let mut vals = BTreeMap::new();
    let mut variant = String::new();
    for v in crate::evosetup::decode(b)? {
        match v.value {
            serde_json::Value::Number(n) => {
                if let Some(x) = n.as_f64() {
                    vals.insert(v.name, x);
                }
            }
            serde_json::Value::String(s) if v.name == "final_state_name" => variant = s,
            _ => {}
        }
    }
    vals.remove("version");
    Some((vals, variant))
}

fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase().split(['_', ' ', '-']).filter(|t| !t.is_empty()).map(str::to_string).collect()
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Short names for a car's preset stems: drop the tokens they all share, and
/// the car's id; what is left, or "Stock".
pub fn short_names(car_id: &str, stems: &[String]) -> Vec<String> {
    let toks: Vec<Vec<String>> = stems.iter().map(|s| tokens(s)).collect();
    let mut common = if toks.len() > 1 { toks[0].len() } else { 0 };
    for t in &toks[1.min(toks.len())..] {
        common = common.min(t.iter().zip(&toks[0]).take_while(|(a, b)| a == b).count());
    }
    let id = tokens(car_id);
    let id_short: Vec<String> = id.iter().skip(usize::from(id.first().is_some_and(|t| t == "ks"))).cloned().collect();
    toks.iter()
        .map(|t| {
            let mut rest: &[String] = &t[common.min(t.len())..];
            for p in [&id, &id_short] {
                if !p.is_empty() && rest.starts_with(p) {
                    rest = &rest[p.len()..];
                }
            }
            if rest.is_empty() {
                "Stock".into()
            } else {
                cap(&rest.join(" "))
            }
        })
        .collect()
}

/// The limits file a preset uses: the only one; else the one sharing the most
/// name tokens beyond the car's own (`…_performance` with
/// `limits_…_performance`); else the car's default; else the first.
pub fn pick_limits(car_id: &str, setup: &str, limits: &[String], default: Option<&str>) -> String {
    if limits.len() <= 1 {
        return limits.first().cloned().unwrap_or_default();
    }
    let skip: Vec<String> = tokens(car_id).into_iter().chain(["limits".to_string()]).collect();
    let mine: Vec<String> = tokens(setup).into_iter().filter(|t| !skip.contains(t)).collect();
    let score = |l: &String| tokens(l).iter().filter(|t| !skip.contains(t) && mine.contains(t)).count();
    let best = limits.iter().map(score).max().unwrap_or(0);
    if best > 0 && limits.iter().filter(|l| score(l) == best).count() == 1 {
        return limits.iter().find(|l| score(l) == best).cloned().unwrap_or_default();
    }
    default.filter(|d| limits.iter().any(|l| l == d)).map(str::to_string).unwrap_or_else(|| limits[0].clone())
}

/// Printable runs of 6+ bytes (paths inside `CarData`).
fn strings(b: &[u8]) -> Vec<String> {
    b.split(|c| !(0x20..0x7f).contains(c)).filter(|r| r.len() >= 6).map(|r| String::from_utf8_lossy(r).into_owned()).collect()
}

fn stem(path: &str) -> String {
    let f = path.rsplit(['\\', '/']).next().unwrap_or(path);
    f.rsplit_once('.').map_or(f, |(s, _)| s).to_string()
}

/// The default setup and limits stems a `CarData` names.
pub fn car_defaults(car_data: &[u8]) -> (Option<String>, Option<String>) {
    let mut setup = None;
    let mut lim = None;
    for s in strings(car_data) {
        let l = s.to_lowercase();
        if let Some(at) = l.find("content\\cars\\") {
            let p = &s[at..];
            if l.ends_with(".carsetuplimits") {
                lim.get_or_insert(stem(p));
            } else if l.ends_with(".carsetup") {
                setup.get_or_insert(stem(p));
            }
        }
    }
    (setup, lim)
}

/// One car's presets from its setup folder's files: (file name, bytes).
pub fn car_presets(car: &evocontent::CarRow, files: &[(String, Vec<u8>)], car_data: &[u8]) -> Option<CarPresets> {
    let (def_setup, def_limits) = car_defaults(car_data);
    let mut limits = BTreeMap::new();
    for (f, b) in files.iter().filter(|(f, _)| f.to_lowercase().ends_with(".carsetuplimits")) {
        if let Some(l) = self::limits(b) {
            limits.insert(stem(f), l);
        }
    }
    let lim_names: Vec<String> = limits.keys().cloned().collect();
    let setups: Vec<&(String, Vec<u8>)> = files.iter().filter(|(f, _)| f.to_lowercase().ends_with(".carsetup")).collect();
    let stems: Vec<String> = setups.iter().map(|(f, _)| stem(f)).collect();
    let names = short_names(&car.id, &stems);
    let mut presets: Vec<Preset> = setups
        .iter()
        .zip(stems.iter().zip(names))
        .filter_map(|((f, b), (st, name))| {
            let (vals, variant) = values(b)?;
            Some(Preset {
                file: f.clone(),
                name,
                default: def_setup.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(st)),
                saved: false,
                track: String::new(),
                limits: pick_limits(&car.id, st, &lim_names, def_limits.as_deref()),
                variant,
                values: vals,
            })
        })
        .collect();
    if presets.is_empty() {
        return None;
    }
    // Default first, then by name.
    presets.sort_by(|a, b| b.default.cmp(&a.default).then_with(|| a.name.cmp(&b.name)));
    Some(CarPresets { id: car.id.clone(), name: car.name.clone(), brand: car.brand.clone(), class: car.class.clone(), presets, limits })
}

/// `content\cars\<folder>\data\setup\<file>` -> (folder, file); deeper folders (`bak`) are skipped.
fn setup_file(path: &str) -> Option<(String, String)> {
    let p = path.replace('/', "\\");
    let rest = p.get(..13).filter(|h| h.eq_ignore_ascii_case("content\\cars\\")).map(|_| &p[13..])?;
    let parts: Vec<&str> = rest.split('\\').collect();
    (parts.len() == 4 && parts[1].eq_ignore_ascii_case("data") && parts[2].eq_ignore_ascii_case("setup")).then(|| (parts[0].to_lowercase(), parts[3].to_string()))
}

/// The car folder a `CarData` path is in (`content\cars\<folder>\data\x.car`).
fn car_folder(car_data: &str) -> Option<String> {
    let p = car_data.replace('/', "\\");
    let rest = p.get(..13).filter(|h| h.eq_ignore_ascii_case("content\\cars\\")).map(|_| &p[13..])?;
    rest.split('\\').next().map(str::to_lowercase)
}

/// Every car's presets, read from the package.
pub fn read_package(pkg: &Package) -> Vec<CarPresets> {
    let mut by_folder: HashMap<String, Vec<String>> = HashMap::new();
    for e in pkg.entries() {
        if let Some((folder, file)) = setup_file(&e.path) {
            let l = file.to_lowercase();
            if l.ends_with(".carsetup") || l.ends_with(".carsetuplimits") {
                by_folder.entry(folder).or_default().push(e.path.clone());
            }
        }
    }
    let rows = evocontent::cars(&pkg.read(evocontent::CARS_TABLE).unwrap_or_default());
    let mut out: Vec<CarPresets> = rows
        .iter()
        .filter_map(|car| {
            let paths = by_folder.get(&car_folder(&car.car_data)?)?;
            let files: Vec<(String, Vec<u8>)> = paths.iter().filter_map(|p| Some((p.rsplit('\\').next()?.to_string(), pkg.read(p)?))).collect();
            car_presets(car, &files, &pkg.read(&car.car_data).unwrap_or_default())
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Add the user's saved setups to the car their folder names (id or name).
pub fn add_saved(cars: &mut [CarPresets], saved: &crate::evosetup::Setups) {
    for s in &saved.setups {
        if s.error.is_some() {
            continue;
        }
        let Some(car) = cars.iter_mut().find(|c| c.id.eq_ignore_ascii_case(&s.car) || c.name.eq_ignore_ascii_case(&s.car)) else { continue };
        let mut vals = BTreeMap::new();
        let mut variant = String::new();
        for v in &s.values {
            match &v.value {
                serde_json::Value::Number(n) if v.name != "version" => {
                    if let Some(x) = n.as_f64() {
                        vals.insert(v.name.clone(), x);
                    }
                }
                serde_json::Value::String(t) if v.name == "final_state_name" => variant = t.clone(),
                _ => {}
            }
        }
        let def = car.presets.iter().find(|p| p.default).or(car.presets.first()).map(|p| p.limits.clone()).unwrap_or_default();
        car.presets.push(Preset {
            file: format!("{}.carsetup", s.name),
            name: s.name.clone(),
            default: false,
            saved: true,
            track: s.track.clone(),
            limits: def,
            variant,
            values: vals,
        });
    }
}

type Cached = ((u64, u64), Arc<Vec<CarPresets>>);
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

fn stamp(p: &Path) -> Option<(u64, u64)> {
    let md = std::fs::metadata(p).ok()?;
    Some((md.len(), md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs()))
}

/// Every car's presets, from memory unless the package changed.
pub fn load() -> Presets {
    let paths = crate::evomods::Paths::from_env();
    let pkg_path = paths.install.join("content.kspkg");
    let Some(st) = stamp(&pkg_path) else {
        return Presets { cars: vec![], note: Some(format!("{} not found", pkg_path.display())) };
    };
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cars = match g.as_ref() {
        Some((s, c)) if *s == st => c.clone(),
        _ => match Package::open(&pkg_path) {
            Ok(pkg) => {
                let c = Arc::new(read_package(&pkg));
                *g = Some((st, c.clone()));
                c
            }
            Err(e) => return Presets { cars: vec![], note: Some(format!("Could not read EVO's content package: {e}")) },
        },
    };
    drop(g);
    let mut cars = (*cars).clone();
    add_saved(&mut cars, &crate::evosetup::scan(&paths.saved));
    Presets { cars, note: None }
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/evo/presets", get(presets_http))
}

async fn presets_http(State(_): State<crate::Shared>) -> Result<Json<Presets>, StatusCode> {
    tokio::task::spawn_blocking(|| Json(load())).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;

    const F296_SAFE: &[u8] = include_bytes!("../testdata/evo/setups/ks_ferrari_296_gt3_safe.carsetup");
    const F296_WET: &[u8] = include_bytes!("../testdata/evo/setups/ks_ferrari_296_gt3_wet.carsetup");
    const F296_LIM: &[u8] = include_bytes!("../testdata/evo/setups/ks_ferrari_296_gt3.carsetuplimits");
    const MX5: &[u8] = include_bytes!("../testdata/evo/setups/mazda_mx5_na.carsetup");
    const MX5_LIM: &[u8] = include_bytes!("../testdata/evo/setups/limitsmazda_mx5_na.carsetuplimits");

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn decodes_the_296_gt3_safe_preset() {
        let (v, variant) = values(F296_SAFE).unwrap();
        assert_eq!(variant, "ks_ferrari_296_gt3_preset_296gt3_mech_1_preset_296gt3_visual_1");
        let g = |k: &str| *v.get(k).unwrap_or_else(|| panic!("no {k}"));
        assert!(near(g("mechanical_balance.arbs[0]"), 56800.0) || near(g("mechanical_balance.arbs[0]"), 56796.0), "{}", g("mechanical_balance.arbs[0]"));
        assert!(near(g("mechanical_balance.steer_ratio"), 14.3));
        assert!(near(g("mechanical_balance.brakes.front_bias"), 58.8));
        assert!(near(g("mechanical_balance.differential.preload"), 80.0));
        assert!(near(g("suspensions[0].wheel_rate"), 300000.0));
        assert!(near(g("suspensions[2].wheel_rate"), 210000.0));
        assert!(near(g("dampers[0].slow_bump"), 24.0));
        assert!(near(g("dampers[2].slow_bump"), 22.0));
        assert!(near(g("alignments[0].pressure"), 24.5));
        assert!(near(g("alignments[0].camber"), -3.0));
        assert!(near(g("alignments[2].camber"), -2.5));
        assert!(near(g("electronics.tc1"), 3.0));
        assert!(near(g("electronics.abs"), 5.0));
        assert!(near(g("aero.rear_wing_angle"), 8.0));
        assert!(near(g("aero.front_target_height"), 53.0));
        assert!((g("aero.collar_positions_mm[3]") - 96.93).abs() < 0.01);
        assert!(near(g("fuel_strategy.fuel"), 30.0));
        assert!(!v.contains_key("version"));
        assert!(!v.keys().any(|k| k.contains('?')), "every field known: {v:?}");
    }

    #[test]
    fn decodes_the_296_gt3_limits() {
        let l = limits(F296_LIM).unwrap();
        let arb = &l["mechanical_balance.arbs[0]"];
        assert!(arb.adjustable && arb.clicks);
        assert_eq!(arb.lut.len(), 7);
        assert_eq!(arb.lut[0], (1.0, 48100.0));
        assert_eq!(arb.lut[3], (4.0, 56800.0));
        let p = &l["alignments[0].pressure"];
        assert_eq!((p.step, p.min, p.max, p.unit.as_str(), p.digits, p.adjustable), (0.1, 20.0, 35.0, "PSI", Some(2), true));
        let c = &l["alignments[2].camber"];
        assert_eq!((c.min, c.max, c.unit.as_str()), (-3.5, -1.5, "DEG"));
        assert_eq!(l["suspensions[0].wheel_rate"].unit, "N/m");
        assert_eq!(l["dampers[3].slow_bump"].unit, "Ns/m");
        assert!(!l["dampers[0].fast_bump"].adjustable);
        assert!(l["aero.rear_wing_angle"].adjustable);
        assert!(l.contains_key("aero.collar_positions_mm[0]"));
        assert!(l.contains_key("fuel_strategy.fuel"));
    }

    #[test]
    fn decodes_the_mx5_preset_and_limits() {
        let (v, _) = values(MX5).unwrap();
        assert!(near(v["alignments[0].pressure"], 28.0));
        let l = limits(MX5_LIM).unwrap();
        assert!(l["alignments[0].pressure"].adjustable);
        assert!(!l["mechanical_balance.arbs[0]"].adjustable, "the NA's ARBs are fixed");
    }

    #[test]
    fn short_preset_names() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(short_names("ks_ferrari_296_gt3", &s(&["ks_ferrari_296_gt3_safe", "ks_ferrari_296_gt3_safe_1", "ks_ferrari_296_gt3_wet"])), ["Safe", "Safe 1", "Wet"]);
        assert_eq!(short_names("ks_mazda_mx5_na", &s(&["mazda_mx5_na", "mazda_mx5_na_30mm_harder", "mazda_mx5_na_bilstein"])), ["Stock", "30mm harder", "Bilstein"]);
        assert_eq!(short_names("ks_mazda_mx5_nd_cup", &s(&["mx5cup_dry", "mx5cup_wet"])), ["Dry", "Wet"]);
        assert_eq!(short_names("ks_ferrari_296_gtb", &s(&["f296gtb_stock"])), ["F296gtb stock"]);
        assert_eq!(short_names("ks_bmw_m2_coupe", &s(&["ks_bmw_m2_coupe_stock"])), ["Stock"]);
    }

    #[test]
    fn limits_follow_the_preset_name() {
        let lims = vec!["limits_m2_coupe_performance".to_string(), "limits_m2_coupe_stock".to_string()];
        assert_eq!(pick_limits("ks_bmw_m2_coupe", "ks_bmw_m2_coupe_performance", &lims, Some("limits_m2_coupe_stock")), "limits_m2_coupe_performance");
        assert_eq!(pick_limits("ks_bmw_m2_coupe", "ks_bmw_m2_coupe_stock", &lims, None), "limits_m2_coupe_stock");
        assert_eq!(pick_limits("ks_bmw_m2_coupe", "ks_bmw_m2_coupe_wet", &lims, Some("limits_m2_coupe_stock")), "limits_m2_coupe_stock");
        assert_eq!(pick_limits("x", "y", &["only".to_string()], None), "only");
    }

    #[test]
    fn a_car_from_its_setup_folder() {
        let car = evocontent::CarRow {
            id: "ks_ferrari_296_gt3".into(),
            name: "Ferrari 296 GT3".into(),
            brand: "Ferrari".into(),
            year: 2023,
            class: "GT3".into(),
            car_data: "content\\cars\\ks_ferrari_296_gt3\\data\\ferrari_296_gt3.car".into(),
            release: true,
        };
        // CarData holds the default paths as plain strings, as in the real file.
        let car_data = b"\x0a\x48content\\cars\\ks_ferrari_296_gt3\\data\\setup\\ks_ferrari_296_gt3.carsetuplimits\x12\x41content\\cars\\ks_ferrari_296_gt3\\data\\setup\\ks_ferrari_296_gt3_safe.carsetup";
        assert_eq!(car_defaults(car_data), (Some("ks_ferrari_296_gt3_safe".into()), Some("ks_ferrari_296_gt3".into())));
        let files = vec![
            ("ks_ferrari_296_gt3_wet.carsetup".to_string(), F296_WET.to_vec()),
            ("ks_ferrari_296_gt3_safe.carsetup".to_string(), F296_SAFE.to_vec()),
            ("ks_ferrari_296_gt3.carsetuplimits".to_string(), F296_LIM.to_vec()),
            ("broken.carsetup".to_string(), b"\xff\xff".to_vec()),
        ];
        let c = car_presets(&car, &files, car_data).unwrap();
        let names: Vec<&str> = c.presets.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Safe", "Wet"], "default first; the broken file is left out");
        assert!(c.presets[0].default && !c.presets[1].default);
        assert!(c.presets.iter().all(|p| p.limits == "ks_ferrari_296_gt3"));
        let wet = &c.presets[1];
        assert_ne!(wet.values, c.presets[0].values, "the wet preset differs");
    }

    #[test]
    fn setup_paths() {
        assert_eq!(setup_file("content\\cars\\KS_X\\data\\setup\\a.carsetup"), Some(("ks_x".into(), "a.carsetup".into())));
        assert_eq!(setup_file("content\\cars\\ks_x\\data\\setup\\bak\\a.carsetup"), None);
        assert_eq!(setup_file("content\\cars\\ks_x\\presets\\a.carsetup"), None);
        assert_eq!(car_folder("content\\cars\\ks_mazda_mx5_na\\data\\cardata.car").as_deref(), Some("ks_mazda_mx5_na"));
    }

    #[test]
    fn saved_setups_join_their_car() {
        let mut cars = vec![CarPresets {
            id: "ks_x".into(),
            name: "Car X".into(),
            brand: String::new(),
            class: String::new(),
            presets: vec![Preset { file: "a.carsetup".into(), name: "Stock".into(), default: true, saved: false, track: String::new(), limits: "lim".into(), variant: String::new(), values: BTreeMap::new() }],
            limits: BTreeMap::new(),
        }];
        let saved = crate::evosetup::Setups {
            folder: String::new(),
            exists: true,
            setups: vec![crate::evosetup::SavedSetup {
                car: "Car X".into(),
                track: "kyalami".into(),
                name: "quali".into(),
                path: String::new(),
                bytes: 0,
                modified: 0,
                values: vec![crate::evosetup::Value { name: "fuel_strategy.fuel".into(), value: serde_json::json!(42.0) }],
                error: None,
            }],
        };
        add_saved(&mut cars, &saved);
        let q = &cars[0].presets[1];
        assert!(q.saved && q.limits == "lim" && q.track == "kyalami");
        assert_eq!(q.values["fuel_strategy.fuel"], 42.0);
    }
}
