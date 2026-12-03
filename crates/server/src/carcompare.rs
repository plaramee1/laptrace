//! Two cars side by side (#162): specs from the game's own data, power and
//! torque curves, and the player's own driving in each, with the best laps on
//! the tracks both were driven at paired for the lap compare page.
//!
//! **EVO** has no spec sheet in its content (the car pages show prose only), so
//! the numbers are worked out from the car's physics data in `content.kspkg`,
//! read-only: `CarData` (mass, gears, final drive, drive layout, tyres, rev
//! limit) and the engine's torque curve, turbo files and turbo controller.
//! Torque is the base curve times (1 + boost): boost is the turbo controller's
//! curve when the engine has one, else each turbo's
//! `min(wastegate, max_boost * min(1, (rpm / reference_rpm)^gamma))`, summed —
//! AC's turbo model. Checked against the real cars: Ferrari 296 GT3 506 hp (its
//! curve is named `power_506`), VW Golf R 329 hp, BMW M4 CSL 550 hp, Porsche 964
//! Turbo 360 hp. No top speed: a geared one depends on the setup's gear set
//! (296 GT3 266 km/h, M4 GT3 232 km/h on the default ratios), so it is left out.
//!
//! **AC** cars carry their specs and curves in `ui/ui_car.json`; drive layout
//! and gearbox come from its tags.

use crate::evocontent::{self, Package};
use crate::evolaunch::{pb, same_car};
use crate::evomods::Paths;
use crate::lockups::WheelEvent;
use crate::ratings::{lap_incidents, Counts};
use crate::{distance, evostats, recorder, store, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

const HP_PER_KW: f64 = 1.341_022;

// ------------------------------------------------------------------ specs

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Specs {
    pub power_hp: Option<f64>,
    pub power_rpm: Option<f64>,
    pub torque_nm: Option<f64>,
    pub torque_rpm: Option<f64>,
    pub mass_kg: Option<f64>,
    pub drive: Option<String>,
    pub gearbox: Option<String>,
    pub gears: Option<u32>,
    pub tyres: Option<String>,
    pub top_speed_kmh: Option<f64>,
    pub accel_s: Option<f64>,
    pub limiter_rpm: Option<f64>,
}

impl Specs {
    pub fn hp_per_tonne(&self) -> Option<f64> {
        Some(self.power_hp? / self.mass_kg.filter(|m| *m > 0.0)? * 1000.0)
    }
}

/// One curve point: rpm, torque (Nm), power (hp).
pub type Point = [f64; 3];

/// Peak power and torque (with their rpm) of a curve.
pub fn peaks(curve: &[Point]) -> (Option<(f64, f64)>, Option<(f64, f64)>) {
    let best = |i: usize| curve.iter().filter(|p| p[i] > 0.0).max_by(|a, b| a[i].total_cmp(&b[i])).map(|p| (p[i], p[0]));
    (best(2), best(1))
}

fn hp(nm: f64, rpm: f64) -> f64 {
    nm * rpm * std::f64::consts::TAU / 60.0 / 1000.0 * HP_PER_KW
}

/// Linear interpolation in (x, y) points sorted by x; clamped at the ends.
pub fn interp(pts: &[(f64, f64)], x: f64) -> f64 {
    match pts {
        [] => 0.0,
        [only] => only.1,
        _ if x <= pts[0].0 => pts[0].1,
        _ => pts
            .windows(2)
            .find(|w| x <= w[1].0)
            .map(|w| if w[1].0 > w[0].0 { w[0].1 + (w[1].1 - w[0].1) * (x - w[0].0) / (w[1].0 - w[0].0) } else { w[1].1 })
            .unwrap_or(pts[pts.len() - 1].1),
    }
}

// ------------------------------------------------------------------ EVO

fn f32_of(v: Option<&pb::Val>) -> Option<f64> {
    match v? {
        pb::Val::I32(b) => Some(f32::from_le_bytes(*b) as f64).filter(|x| x.is_finite()),
        pb::Val::Varint(n) => Some(*n as f64),
        _ => None,
    }
}

fn sub(fs: &[pb::Field], n: u32) -> Vec<pb::Field> {
    pb::bytes(fs, n).and_then(pb::parse).unwrap_or_default()
}

/// A `.curve`: repeated field 1 of { 1: x, 10: y } (f32; a missing value is 0).
pub fn evo_curve(b: &[u8]) -> Vec<(f64, f64)> {
    let mut pts: Vec<(f64, f64)> = pb::parse(b)
        .unwrap_or_default()
        .iter()
        .filter(|f| f.num == 1)
        .filter_map(|f| match &f.val {
            pb::Val::Len(p) => {
                let p = pb::parse(p)?;
                Some((f32_of(pb::get(&p, 1)).unwrap_or(0.0), f32_of(pb::get(&p, 10)).unwrap_or(0.0)))
            }
            _ => None,
        })
        .collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    pts
}

/// A `.turbo` file: max boost (1), reference rpm (4), gamma (5), wastegate (7).
#[derive(Clone, Debug, PartialEq)]
pub struct Turbo {
    pub max_boost: f64,
    pub reference_rpm: f64,
    pub gamma: f64,
    pub wastegate: f64,
}

pub fn evo_turbo(b: &[u8]) -> Turbo {
    let f = pb::parse(b).unwrap_or_default();
    let g = |n| f32_of(pb::get(&f, n)).unwrap_or(0.0);
    Turbo { max_boost: g(1), reference_rpm: g(4), gamma: g(5), wastegate: g(7) }
}

impl Turbo {
    pub fn boost(&self, rpm: f64) -> f64 {
        let rise = if self.reference_rpm > 0.0 { (rpm / self.reference_rpm).max(0.0).powf(self.gamma.max(0.0)).min(1.0) } else { 1.0 };
        let b = self.max_boost * rise;
        if self.wastegate > 0.0 { b.min(self.wastegate) } else { b }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Engine {
    pub base: Vec<(f64, f64)>,
    pub controller: Option<Vec<(f64, f64)>>,
    pub turbos: Vec<Turbo>,
    pub limiter: Option<f64>,
}

impl Engine {
    pub fn torque(&self, rpm: f64) -> f64 {
        let boost = match &self.controller {
            Some(c) => interp(c, rpm),
            None => self.turbos.iter().map(|t| t.boost(rpm)).sum(),
        };
        interp(&self.base, rpm) * (1.0 + boost)
    }

    /// The curve every 250 rpm from 1000 (or the curve's start) to the rev limit.
    pub fn curve(&self) -> Vec<Point> {
        let Some(last) = self.base.last().map(|p| p.0) else { return vec![] };
        let top = self.limiter.filter(|l| *l > 0.0).unwrap_or(last);
        let start = self.base.iter().find(|p| p.1 > 0.0).map_or(1000.0, |p| p.0).max(1000.0);
        let mut out = Vec::new();
        let mut r = (start / 250.0).ceil() * 250.0;
        while r <= top + 1e-6 {
            let t = self.torque(r);
            out.push([r, round1(t), round1(hp(t, r))]);
            r += 250.0;
        }
        if out.last().is_some_and(|p| p[0] < top) {
            let t = self.torque(top);
            out.push([top, round1(t), round1(hp(t, top))]);
        }
        out
    }
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn path_str(v: &pb::Val) -> Option<String> {
    match v {
        pb::Val::Len(b) => std::str::from_utf8(b).ok().filter(|s| !s.is_empty()).map(str::to_string),
        _ => None,
    }
}

/// `CarData` field 4 (engine): torque curve (2), rev limit (6), turbo controller
/// (25 → 2 → 3), turbo files (29). `read` gets a package file by path.
pub fn evo_engine(car_data: &[u8], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Engine {
    let car = pb::parse(car_data).unwrap_or_default();
    let eng = sub(&car, 4);
    let base = pb::string(&eng, 2).and_then(|p| read(&p)).map(|b| evo_curve(&b)).unwrap_or_default();
    let controller = pb::string(&sub(&sub(&eng, 25), 2), 3).and_then(|p| read(&p)).map(|b| evo_curve(&b)).filter(|c| !c.is_empty());
    let turbos = eng.iter().filter(|f| f.num == 29).filter_map(|f| path_str(&f.val)).filter_map(|p| read(&p)).map(|b| evo_turbo(&b)).collect();
    Engine { base, controller, turbos, limiter: pb::uint(&eng, 6).map(|v| v as f64) }
}

/// A tyre file's name as people write the size, and its radius when the name gives it:
/// "slick_325_680_18" -> ("Slick 325/680 R18", radius 0.340 m);
/// "road_235_35_19" -> ("Road 235/35 R19", 0.323 m). Other names: tidied, no radius.
pub fn tyre(stem: &str) -> (String, Option<f64>) {
    let parts: Vec<&str> = stem.split('_').collect();
    let nums: Vec<f64> = parts.iter().rev().take(3).filter_map(|p| p.parse().ok()).collect();
    let kind: Vec<&str> = parts.iter().take_while(|p| p.parse::<f64>().is_err()).copied().collect();
    let cap = |s: &str| {
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    };
    let kind = kind.iter().map(|k| cap(k)).collect::<Vec<_>>().join(" ");
    if let [rim, x, w] = nums[..] {
        if parts.len() == kind.split(' ').filter(|s| !s.is_empty()).count() + 3 && (10.0..=24.0).contains(&rim) && w >= 100.0 {
            let label = format!("{kind} {w}/{x} R{rim}").trim().to_string();
            let r = if x >= 300.0 { x / 2000.0 } else { (rim * 25.4 / 2.0 + w * x / 100.0) / 1000.0 };
            return (label, Some(r));
        }
    }
    (stem.replace('_', " "), None)
}

fn stem(path: &str) -> String {
    let f = path.rsplit(['\\', '/']).next().unwrap_or(path);
    f.rsplit_once('.').map_or(f, |(s, _)| s).to_string()
}

/// Everything but the engine, from `CarData`.
pub fn evo_specs(car_data: &[u8], engine: &Engine) -> (Specs, Vec<Point>) {
    let car = pb::parse(car_data).unwrap_or_default();
    let dt = sub(&car, 3);
    let curve = engine.curve();
    let (p, t) = peaks(&curve);
    let ratios: Vec<f64> = dt
        .iter()
        .filter(|f| f.num == 10)
        .filter_map(|f| match &f.val {
            pb::Val::Len(b) => {
                let g = pb::parse(b)?;
                let name = pb::string(&g, 1)?;
                name.parse::<u32>().ok()?;
                f32_of(pb::get(&g, 2)).filter(|r| *r > 0.0)
            }
            _ => None,
        })
        .collect();
    let front = pb::string(&car, 10).map(|p| stem(&p));
    let rear = pb::string(&car, 11).map(|p| stem(&p));
    let rear_label = rear.as_deref().map(|r| tyre(r).0);
    let front_label = front.as_deref().map(|f| tyre(f).0);
    let tyres = match (front_label, rear_label) {
        (Some(f), Some(r)) if f == r => Some(f),
        (Some(f), Some(r)) => Some(format!("{f} / {r}")),
        (f, r) => f.or(r),
    };
    let drive = match pb::uint(&dt, 2).unwrap_or(0) {
        0 => "RWD",
        1 => "FWD",
        _ => "AWD",
    };
    let mass = pb::bytes(&car, 1).and_then(pb::parse).and_then(|g| f32_of(pb::get(&g, 1))).filter(|m| *m > 0.0);
    let specs = Specs {
        power_hp: p.map(|x| x.0.round()),
        power_rpm: p.map(|x| x.1),
        torque_nm: t.map(|x| x.0.round()),
        torque_rpm: t.map(|x| x.1),
        mass_kg: mass.map(f64::round),
        drive: Some(drive.into()),
        gearbox: None,
        gears: (!ratios.is_empty()).then_some(ratios.len() as u32),
        tyres,
        top_speed_kmh: None,
        accel_s: None,
        limiter_rpm: engine.limiter,
    };
    (specs, curve)
}

type PkgKey = (std::path::PathBuf, u64, Option<std::time::SystemTime>);
static PACKAGE: Mutex<Option<(PkgKey, Arc<Package>)>> = Mutex::new(None);

/// The package, opened once (read-only) and kept until it changes.
pub(crate) fn package(path: &Path) -> Option<Arc<Package>> {
    let md = std::fs::metadata(path).ok()?;
    let key = (path.to_path_buf(), md.len(), md.modified().ok());
    let mut g = PACKAGE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((k, p)) = g.as_ref() {
        if *k == key {
            return Some(p.clone());
        }
    }
    let p = Arc::new(Package::open(path).map_err(|e| eprintln!("laptrace-server: car compare: {e}")).ok()?);
    *g = Some((key, p.clone()));
    Some(p)
}

// ------------------------------------------------------------------ AC

/// The first number in a text ("500hp", "1,420kg", "2.84kg/hp", "3.1s 0-100").
pub fn first_num(s: &str) -> Option<f64> {
    let s: String = s.chars().filter(|c| *c != ',').collect();
    let start = s.find(|c: char| c.is_ascii_digit())?;
    let n: String = s[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    n.trim_end_matches('.').parse().ok()
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => first_num(s),
        _ => None,
    }
}

fn pairs(v: &Value) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = v.as_array().into_iter().flatten().filter_map(|p| Some((num(p.get(0)?)?, num(p.get(1)?)?))).collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Specs and curve from a `ui_car.json`.
pub fn ac_specs(v: &Value) -> (Specs, Vec<Point>) {
    let s = &v["specs"];
    let spec = |k: &str| s.get(k).and_then(num).filter(|x| *x > 0.0);
    let torque = pairs(&v["torqueCurve"]);
    let power = pairs(&v["powerCurve"]);
    let curve: Vec<Point> = if !torque.is_empty() {
        torque.iter().map(|&(r, t)| [r, t, if power.is_empty() { round1(hp(t, r)) } else { interp(&power, r) }]).collect()
    } else {
        power.iter().map(|&(r, p)| [r, if r > 0.0 { round1(p / HP_PER_KW * 1000.0 * 60.0 / std::f64::consts::TAU / r) } else { 0.0 }, p]).collect()
    };
    let (p, t) = peaks(&curve);
    let tags: Vec<String> = v["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str()).map(str::to_lowercase).collect();
    let has = |k: &str| tags.iter().any(|t| t == k);
    let drive = if has("rwd") {
        Some("RWD")
    } else if has("fwd") {
        Some("FWD")
    } else if has("awd") || has("4wd") {
        Some("AWD")
    } else {
        None
    };
    let gearbox = ["sequential", "semiautomatic", "automatic", "manual", "h-shifter"].into_iter().find(|g| has(g)).map(|g| match g {
        "semiautomatic" => "Paddles".to_string(),
        "h-shifter" => "Manual".to_string(),
        g => format!("{}{}", g[..1].to_uppercase(), &g[1..]),
    });
    let specs = Specs {
        power_hp: spec("bhp").or(p.map(|x| x.0.round())),
        power_rpm: p.map(|x| x.1),
        torque_nm: spec("torque").or(t.map(|x| x.0.round())),
        torque_rpm: t.map(|x| x.1),
        mass_kg: spec("weight"),
        drive: drive.map(String::from),
        gearbox,
        gears: None,
        tyres: None,
        top_speed_kmh: spec("topspeed"),
        accel_s: spec("acceleration"),
        limiter_rpm: None,
    };
    (specs, curve)
}

// ------------------------------------------------------------------ rows

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Cell {
    Num(f64),
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub label: &'static str,
    pub unit: &'static str,
    pub a: Option<Cell>,
    pub b: Option<Cell>,
    /// "a" or "b": the better one; None when they are the same, either is missing, or "better" means nothing.
    pub better: Option<&'static str>,
}

/// Higher or lower is better, or neither.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dir {
    Higher,
    Lower,
    None,
}

/// Which of two numbers is better: a difference under 0.5 % is a tie.
pub fn better(a: Option<f64>, b: Option<f64>, dir: Dir) -> Option<&'static str> {
    let (a, b) = (a?, b?);
    if dir == Dir::None || (a - b).abs() <= a.abs().max(b.abs()) * 0.005 {
        return None;
    }
    Some(if (a > b) == (dir == Dir::Higher) { "a" } else { "b" })
}

/// The spec rows, in page order. Rows neither car has are left out.
pub fn spec_rows(a: &Specs, b: &Specs, class: (&str, &str)) -> Vec<Row> {
    let n = |label, unit, x: Option<f64>, y: Option<f64>, dir| Row { label, unit, a: x.map(Cell::Num), b: y.map(Cell::Num), better: better(x, y, dir) };
    let t = |label, x: Option<String>, y: Option<String>| Row { label, unit: "", a: x.filter(|s| !s.is_empty()).map(Cell::Text), b: y.filter(|s| !s.is_empty()).map(Cell::Text), better: None };
    let hpt = |s: &Specs| s.hp_per_tonne().map(f64::round);
    let rows = vec![
        t("Class", Some(class.0.to_string()), Some(class.1.to_string())),
        n("Power", "hp", a.power_hp, b.power_hp, Dir::Higher),
        n("Torque", "Nm", a.torque_nm, b.torque_nm, Dir::Higher),
        n("Weight", "kg", a.mass_kg, b.mass_kg, Dir::Lower),
        n("Power to weight", "hp/t", hpt(a), hpt(b), Dir::Higher),
        n("Top speed", "km/h", a.top_speed_kmh, b.top_speed_kmh, Dir::Higher),
        n("0–100 km/h", "s", a.accel_s, b.accel_s, Dir::Lower),
        t("Drive", a.drive.clone(), b.drive.clone()),
        t("Gearbox", a.gearbox.clone(), b.gearbox.clone()),
        n("Gears", "", a.gears.map(f64::from), b.gears.map(f64::from), Dir::None),
        n("Rev limit", "rpm", a.limiter_rpm, b.limiter_rpm, Dir::None),
        t("Tyres", a.tyres.clone(), b.tyres.clone()),
    ];
    rows.into_iter().filter(|r| r.a.is_some() || r.b.is_some()).collect()
}

// ------------------------------------------------------------------ driving

/// The best valid timed lap of one car at one track.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BestLap {
    pub track: String,
    pub layout: String,
    pub id: i64,
    pub lap_ms: i64,
}

/// Both cars' best laps at a track both have one at.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SharedTrack {
    pub track: String,
    pub layout: String,
    pub a: BestLap,
    pub b: BestLap,
    /// b − a: negative when car B was faster.
    pub gap_ms: i64,
}

/// Pair the best laps by track and layout, tracks in name order.
pub fn pair(a: &[BestLap], b: &[BestLap]) -> Vec<SharedTrack> {
    let key = |l: &BestLap| (l.track.to_lowercase(), l.layout.to_lowercase());
    let fastest = |v: &[BestLap]| {
        let mut m: BTreeMap<(String, String), BestLap> = BTreeMap::new();
        for l in v.iter().filter(|l| l.lap_ms > 0) {
            let e = m.entry(key(l)).or_insert_with(|| l.clone());
            if l.lap_ms < e.lap_ms {
                *e = l.clone();
            }
        }
        m
    };
    let (fa, fb) = (fastest(a), fastest(b));
    fa.into_iter()
        .filter_map(|(k, x)| {
            let y = fb.get(&k)?.clone();
            Some(SharedTrack { track: x.track.clone(), layout: x.layout.clone(), gap_ms: y.lap_ms - x.lap_ms, a: x, b: y })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Incidents {
    pub km: f64,
    pub counts: Counts,
    /// Points (ratings.rs weights) per 10 km; None under 1 km driven.
    pub per10: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Driving {
    /// The car's name in laptrace's laps (for /api/ratings and /api/mastery).
    pub lap_car: String,
    #[serde(flatten)]
    pub stats: evostats::CarStats,
    pub incidents: Incidents,
}

struct LapRow {
    id: i64,
    car: String,
    track: String,
    layout: String,
    lap_ms: i64,
    valid_timed: bool,
    timed: bool,
    excluded: bool,
    recorded_at: i64,
}

fn lap_rows(conn: &Connection, game: &str) -> Vec<LapRow> {
    let q = "SELECT id, car, track, layout, lap_ms, valid = 1 AND kind = 'timed' AND excluded = 0, kind = 'timed', excluded, recorded_at FROM laps WHERE game = ?1 AND source = 'player'";
    let Ok(mut st) = conn.prepare(q) else { return vec![] };
    st.query_map([game], |r| {
        Ok(LapRow {
            id: r.get(0)?,
            car: r.get(1)?,
            track: r.get(2)?,
            layout: r.get(3)?,
            lap_ms: r.get(4)?,
            valid_timed: r.get::<_, i64>(5)? != 0,
            timed: r.get::<_, i64>(6)? != 0,
            excluded: r.get::<_, i64>(7)? != 0,
            recorded_at: r.get(8)?,
        })
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

/// The car's driving: km, laps, best per track (evostats.rs), incidents per 10
/// km over its timed laps and races, and its best lap ids per track.
fn driving(conn: &Connection, game: &str, laps: &[LapRow], m: &HashMap<(i64, String), f64>, is_car: &dyn Fn(&str) -> bool) -> (Driving, Vec<BestLap>) {
    let mine: Vec<&LapRow> = laps.iter().filter(|l| is_car(&l.car)).collect();
    let lap_car = mine.first().map(|l| l.car.clone()).unwrap_or_default();
    let ev: Vec<evostats::Lap> = mine
        .iter()
        .map(|l| evostats::Lap {
            car: lap_car.clone(),
            track: l.track.clone(),
            layout: l.layout.clone(),
            lap_ms: l.lap_ms,
            valid_timed: l.valid_timed,
            recorded_at: l.recorded_at,
            m: m.get(&(l.recorded_at, l.car.clone())).copied().unwrap_or(0.0),
        })
        .collect();
    let races: Vec<crate::races::Race> = crate::races::list(conn, i64::MAX).unwrap_or_default().into_iter().filter(|r| r.game == game && is_car(&r.car)).collect();
    let logged: Vec<evostats::LoggedRace> =
        races.iter().map(|r| evostats::LoggedRace { car: lap_car.clone(), finish: r.finish_position.map(i64::from), finished: r.finished, ended_at: r.ended_at }).collect();
    let stats = if lap_car.is_empty() && logged.is_empty() { evostats::CarStats::default() } else { evostats::stats(&lap_car, &ev, &[], &logged) };

    // incidents: timed laps of sessions that count, plus the races' contacts and penalties
    let mut counts = Counts::default();
    let mut metres = 0.0;
    if let Ok(mut st) = conn.prepare("SELECT samples, events FROM laps WHERE id = ?1") {
        for l in mine.iter().filter(|l| l.timed && !l.excluded) {
            let Ok((blob, events)) = st.query_row([l.id], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<String>>(1)?))) else { continue };
            let events: Option<Vec<WheelEvent>> = events.and_then(|j| serde_json::from_str(&j).ok());
            let inc = lap_incidents(events.as_deref(), &recorder::decode_columns(&blob));
            counts.offs += inc.offs;
            counts.locks += inc.locks;
            counts.spins += inc.spins;
            metres += m.get(&(l.recorded_at, l.car.clone())).copied().unwrap_or(0.0);
        }
    }
    for r in &races {
        counts.contacts += r.incidents.max(0) as u32;
        counts.penalties += r.penalties.unwrap_or(0).max(0) as u32;
    }
    let km = metres / 1000.0;
    let incidents = Incidents { km: round1(km), per10: (km >= 1.0).then(|| (counts.points() / km * 10.0 * 100.0).round() / 100.0), counts };

    let best: Vec<BestLap> = mine.iter().filter(|l| l.valid_timed && l.lap_ms > 0).map(|l| BestLap { track: l.track.clone(), layout: l.layout.clone(), id: l.id, lap_ms: l.lap_ms }).collect();
    (Driving { lap_car, stats, incidents }, best)
}

// ------------------------------------------------------------------ putting it together

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Side {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub year: Option<u64>,
    pub class: String,
    pub image: Option<String>,
    pub specs: Specs,
    pub curve: Vec<Point>,
    /// Where the specs came from, in a few words.
    pub source: String,
    pub driving: Driving,
}

#[derive(Clone, Debug, Serialize)]
pub struct Compare {
    pub game: String,
    pub a: Side,
    pub b: Side,
    pub rows: Vec<Row>,
    pub shared: Vec<SharedTrack>,
}

pub(crate) fn evo_side(db: &Path, content: &evocontent::Content, pkg: Option<&Package>, id: &str) -> Result<Side, String> {
    let row = content.cars.iter().find(|c| c.id == id).ok_or_else(|| format!("No EVO car {id}."))?;
    let cached = std::fs::read(evocontent::cache_dir(db).join("cars").join(format!("{id}.car"))).ok();
    let data = cached.or_else(|| pkg?.read(&row.car_data)).unwrap_or_default();
    let read = |p: &str| pkg.and_then(|k| k.read(p));
    let engine = evo_engine(&data, &read);
    let (mut specs, curve) = evo_specs(&data, &engine);
    if specs.mass_kg.is_none() {
        specs.mass_kg = content.mass.get(id).map(|m| (*m as f64).round());
    }
    let source = if curve.is_empty() { "EVO's car data (no engine curve found)" } else { "worked out from EVO's car data" };
    Ok(Side {
        id: id.into(),
        name: row.name.clone(),
        brand: row.brand.clone(),
        year: Some(row.year).filter(|y| *y > 0),
        class: row.class.clone(),
        image: crate::evolaunch::car_images(content, id).0,
        specs,
        curve,
        source: source.into(),
        driving: Driving::default(),
    })
}

pub(crate) fn ac_side(root: &Path, id: &str) -> Result<Side, String> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return Err("bad car id".into());
    }
    let dir = root.join("content/cars").join(id);
    let v = std::fs::read(dir.join("ui/ui_car.json")).ok().and_then(|b| crate::aclaunch::lenient(&b)).ok_or_else(|| format!("No AC car {id}."))?;
    let (specs, curve) = ac_specs(&v);
    let txt = |k: &str| v[k].as_str().map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let skin = crate::aclaunch::read_skins(root, id).into_iter().next().map(|s| s.id);
    Ok(Side {
        id: id.into(),
        name: Some(txt("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| id.into()),
        brand: txt("brand"),
        year: v.get("year").and_then(num).map(|y| y as u64),
        class: txt("class"),
        image: skin.map(|s| format!("/api/ac/image/car/{id}/{s}")),
        specs,
        curve,
        source: "AC's ui_car.json".into(),
        driving: Driving::default(),
    })
}

pub fn compare(db: &Path, ac_root: &Path, game: &str, a: &str, b: &str) -> Result<Compare, String> {
    let (mut sa, mut sb) = match game {
        "evo" => {
            let content = evocontent::load(db);
            let pkg = package(&Paths::from_env().install.join("content.kspkg"));
            (evo_side(db, &content, pkg.as_deref(), a)?, evo_side(db, &content, pkg.as_deref(), b)?)
        }
        "ac" => (ac_side(ac_root, a)?, ac_side(ac_root, b)?),
        _ => return Err("game must be evo or ac".into()),
    };
    let conn = store::open(db).map_err(|e| e.to_string())?;
    let m: HashMap<(i64, String), f64> =
        distance::measured(&conn).map(|v| v.into_iter().filter(|l| l.game == game).map(|l| ((l.recorded_at, l.car), l.m)).collect()).unwrap_or_default();
    let laps = lap_rows(&conn, game);
    let matcher = |s: &Side| -> Box<dyn Fn(&str) -> bool> {
        let (id, name) = (s.id.to_lowercase(), s.name.clone());
        if game == "evo" { Box::new(move |c: &str| same_car(&name, c)) } else { Box::new(move |c: &str| c.to_lowercase() == id) }
    };
    let (da, ba) = driving(&conn, game, &laps, &m, &*matcher(&sa));
    let (db_, bb) = driving(&conn, game, &laps, &m, &*matcher(&sb));
    sa.driving = da;
    sb.driving = db_;
    let rows = spec_rows(&sa.specs, &sb.specs, (&sa.class, &sb.class));
    Ok(Compare { game: game.into(), rows, shared: pair(&ba, &bb), a: sa, b: sb })
}

#[derive(Deserialize)]
struct Q {
    game: String,
    a: String,
    b: String,
}

/// GET /api/cars/compare?game=evo|ac&a=<car id>&b=<car id>
async fn compare_http(State(app): State<Shared>, Query(q): Query<Q>) -> Result<Json<Compare>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || compare(&app.db_path, &app.ac_root, &q.game, &q.a, &q.b))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| (StatusCode::NOT_FOUND, e))
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/cars/compare", get(compare_http))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pb::{Field, Val};

    fn f(n: u32, v: f32) -> Field {
        Field { num: n, val: Val::I32(v.to_le_bytes()) }
    }
    fn s(n: u32, v: &str) -> Field {
        Field { num: n, val: Val::Len(v.as_bytes().to_vec()) }
    }
    fn m(n: u32, fs: Vec<Field>) -> Field {
        Field { num: n, val: Val::Len(pb::encode(&fs)) }
    }
    fn u(n: u32, v: u64) -> Field {
        Field { num: n, val: Val::Varint(v) }
    }
    fn curve(pts: &[(f32, f32)]) -> Vec<u8> {
        pb::encode(&pts.iter().map(|&(x, y)| m(1, vec![f(1, x), s(3, ""), f(10, y)])).collect::<Vec<_>>())
    }

    fn lap(track: &str, id: i64, ms: i64) -> BestLap {
        BestLap { track: track.into(), layout: "GP".into(), id, lap_ms: ms }
    }

    #[test]
    fn curve_points_and_interpolation() {
        let c = evo_curve(&curve(&[(1000.0, 100.0), (500.0, 0.0), (2000.0, 300.0)]));
        assert_eq!(c, vec![(500.0, 0.0), (1000.0, 100.0), (2000.0, 300.0)], "sorted by rpm");
        assert_eq!(interp(&c, 1500.0), 200.0);
        assert_eq!(interp(&c, 100.0), 0.0);
        assert_eq!(interp(&c, 9000.0), 300.0);
    }

    #[test]
    fn turbo_boost_rises_to_the_wastegate() {
        let t = Turbo { max_boost: 1.6, reference_rpm: 1800.0, gamma: 2.0, wastegate: 1.35 };
        assert!((t.boost(900.0) - 0.4).abs() < 1e-9, "1.6 × (0.5)²");
        assert_eq!(t.boost(5000.0), 1.35);
        let no_gate = Turbo { wastegate: 0.0, ..t };
        assert_eq!(no_gate.boost(5000.0), 1.6);
    }

    #[test]
    fn evo_engine_with_a_controller_and_with_turbos() {
        // 296 GT3-like: controller boost replaces the turbo files' own
        let files: HashMap<&str, Vec<u8>> = [
            ("p.curve", curve(&[(1000.0, 200.0), (7000.0, 226.0), (8000.0, 200.0)])),
            ("c.curve", curve(&[(1000.0, 0.5), (7000.0, 1.28), (8000.0, 1.03)])),
            ("t.turbo", pb::encode(&[f(1, 1.8), f(4, 2500.0), f(5, 1.0), f(7, 1.75)])),
        ]
        .into_iter()
        .collect();
        let read = |p: &str| files.get(p).cloned();
        let car = pb::encode(&[m(4, vec![s(2, "p.curve"), u(6, 8000), m(25, vec![m(2, vec![u(1, 18), s(3, "c.curve")])]), s(29, "t.turbo")])]);
        let e = evo_engine(&car, &read);
        assert_eq!(e.limiter, Some(8000.0));
        assert!((e.torque(7000.0) - 226.0 * 2.28).abs() < 1e-3);
        let c = e.curve();
        assert_eq!((c[0][0], c.last().unwrap()[0]), (1000.0, 8000.0));
        let (p, _) = peaks(&c);
        assert_eq!(p.unwrap().1, 7000.0);
        assert!((p.unwrap().0 - 506.0).abs() < 2.0, "{p:?}: the 296's power_506");
        // no controller: the turbo file's boost
        let car = pb::encode(&[m(4, vec![s(2, "p.curve"), u(6, 8000), s(29, "t.turbo")])]);
        let e = evo_engine(&car, &read);
        assert!((e.torque(7000.0) - 226.0 * 2.75).abs() < 1e-3, "wastegate 1.75");
    }

    #[test]
    fn evo_specs_from_car_data() {
        let read = |p: &str| (p == "p.curve").then(|| curve(&[(1000.0, 300.0), (6000.0, 400.0), (7000.0, 350.0)]));
        let gear = |n: &str, r: f32| m(10, vec![s(1, n), f(2, r)]);
        let car = pb::encode(&[
            m(1, vec![f(1, 1355.0)]),
            m(3, vec![u(9, 2), gear("R", -3.5), gear("N", 0.0), gear("1", 3.0), gear("2", 1.0), f(11, 4.0)]),
            m(4, vec![s(2, "p.curve"), u(6, 7000)]),
            s(10, "content\\cars\\x\\data\\slick_325_680_18.tyre"),
            s(11, "content\\cars\\x\\data\\slick_325_705_18.tyre"),
        ]);
        let (sp, c) = evo_specs(&car, &evo_engine(&car, &read));
        assert_eq!((sp.mass_kg, sp.gears, sp.drive.as_deref(), sp.limiter_rpm), (Some(1355.0), Some(2), Some("RWD"), Some(7000.0)));
        assert_eq!(sp.tyres.as_deref(), Some("Slick 325/680 R18 / Slick 325/705 R18"));
        assert_eq!(sp.torque_nm, Some(400.0));
        assert_eq!(sp.torque_rpm, Some(6000.0));
        assert_eq!(sp.top_speed_kmh, None, "a geared figure would depend on the setup's gear set");
        assert!(!c.is_empty());
    }

    #[test]
    fn tyre_names() {
        assert_eq!(tyre("road_235_35_19").0, "Road 235/35 R19");
        assert!((tyre("road_235_35_19").1.unwrap() - 0.32355).abs() < 1e-4);
        assert_eq!(tyre("slick_325_680_18"), ("Slick 325/680 R18".into(), Some(0.34)));
        assert_eq!(tyre("F12004_Soft_355_660_13").0, "F12004 Soft 355/660 R13");
        assert_eq!(tyre("slick_20_61_17"), ("slick 20 61 17".into(), None), "inch sizes: name only");
        assert_eq!(tyre("road_210_55_390_15").1, None);
    }

    #[test]
    fn ac_specs_from_ui_car() {
        let v: Value = serde_json::from_str(
            r##"{"tags":["#Supercars","rwd","semiautomatic"],"specs":{"bhp":"500hp","torque":"460Nm","weight":"1,420kg","topspeed":"310km/h","acceleration":"3.1s 0-100","pwratio":"2.84kg/hp"},
                "torqueCurve":[["1000","240"],["6250","460"],["9000","379"]],"powerCurve":[["1000","34"],["6250","404"],["9000","479"]]}"##,
        )
        .unwrap();
        let (s, c) = ac_specs(&v);
        assert_eq!((s.power_hp, s.torque_nm, s.mass_kg, s.top_speed_kmh, s.accel_s), (Some(500.0), Some(460.0), Some(1420.0), Some(310.0), Some(3.1)));
        assert_eq!((s.drive.as_deref(), s.gearbox.as_deref()), (Some("RWD"), Some("Paddles")));
        assert_eq!(c, vec![[1000.0, 240.0, 34.0], [6250.0, 460.0, 404.0], [9000.0, 379.0, 479.0]]);
        assert_eq!(s.power_rpm, Some(9000.0));
        let bare: Value = serde_json::from_str(r#"{"specs":{"bhp":"--"},"torqueCurve":[[5000,300]]}"#).unwrap();
        let (s, _) = ac_specs(&bare);
        assert_eq!(s.power_hp, Some(211.0), "from the torque curve when the spec is missing");
        assert_eq!(s.drive, None);
    }

    #[test]
    fn spec_rows_highlight_the_better_car() {
        let a = Specs { power_hp: Some(506.0), torque_nm: Some(644.0), mass_kg: Some(1355.0), drive: Some("RWD".into()), gears: Some(6), ..Specs::default() };
        let b = Specs { power_hp: Some(607.0), torque_nm: Some(645.0), mass_kg: Some(1385.0), drive: Some("RWD".into()), gears: Some(7), top_speed_kmh: Some(280.0), ..Specs::default() };
        let rows = spec_rows(&a, &b, ("GT3", "GT3"));
        let get = |l: &str| rows.iter().find(|r| r.label == l).unwrap();
        assert_eq!(get("Power").better, Some("b"));
        assert_eq!(get("Torque").better, None, "under 0.5 %: a tie");
        assert_eq!(get("Weight").better, Some("a"), "lighter is better");
        assert_eq!(get("Power to weight").a, Some(Cell::Num(373.0)));
        assert_eq!(get("Power to weight").better, Some("b"));
        assert_eq!(get("Top speed").better, None, "only one car has it");
        assert_eq!(get("Gears").better, None, "more gears is not better");
        assert_eq!(get("Drive").better, None);
        assert!(rows.iter().all(|r| r.label != "Tyres" && r.label != "0–100 km/h"), "rows neither car has are left out");
        assert_eq!(better(Some(3.1), Some(3.4), Dir::Lower), Some("a"));
        assert_eq!(better(None, Some(1.0), Dir::Higher), None);
    }

    #[test]
    fn shared_tracks_pair_the_best_laps() {
        let a = vec![lap("Kyalami", 1, 111_261), lap("Kyalami", 2, 110_900), lap("Laguna Seca", 3, 89_067), lap("Monza", 9, 0)];
        let b = vec![lap("Kyalami", 4, 111_615), lap("kyalami", 5, 112_000), lap("Imola", 6, 99_000), lap("Monza", 7, 100_000)];
        let p = pair(&a, &b);
        assert_eq!(p.len(), 1, "Kyalami only: Monza has no timed lap in A, Laguna and Imola only one car");
        assert_eq!((p[0].a.id, p[0].b.id, p[0].gap_ms), (2, 4, 715));
        let mut other = lap("Kyalami", 8, 111_000);
        other.layout = "Short".into();
        assert!(pair(&[other], &b).is_empty(), "layouts are different tracks");
    }
}
