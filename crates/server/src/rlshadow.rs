//! RL driver shadow mode (#241): what the policy would have done while you drive.
//!
//! `ml/laptrace_ml/shadow.py` runs the policy on your telemetry with no pad at
//! all (it blocks every route to one) and writes a JSON-lines log beside the
//! database, in `mlshadow/`: a header, one frame per 1/30 s with your
//! steer/gas/brake (`gs gg gb`) and the policy's (`cs cg cb`) at the same place,
//! `lap` lines, an end line. This module reads those logs:
//!
//! - **Per corner** (the track's one corner list, `corners`): both drivers'
//!   inputs on the same pass are cut to the corner's zone exactly as the corner
//!   coach and the RL tips do (`cornercoach::Section`, `Pass::of_lap`, `read`),
//!   and compared: brake point, how hard, full throttle, how much steering from
//!   turn-in to the apex (more = a tighter line). Thresholds are rlcoach.rs's.
//!   Per lap, and over all laps of a run (the median).
//! - **Sanity**: are the policy's commands fit for the real car before any armed
//!   drive: numbers present, no gas and brake together, steering the same way
//!   you do, no wheel jerks, not sitting on full lock.
//! - **Lap page**: the shadow of a stored lap (replay: its id; live: the lap
//!   that ended within `MATCH_S` of the game's lap end).
//! - Start/Stop of `shadow live` from the RL driver page (its own process slot).

use crate::cornercoach::{read, Pass, Section};
use crate::corners::{self, TrackCorner};
use crate::rlcoach::{BRAKE_M, THROTTLE_M};
use crate::{mlproc, recorder, store, Shared};
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

pub const DIR: &str = "mlshadow";
/// Logs kept.
const KEEP: usize = 60;
/// A live lap matches a stored lap ending this close, seconds.
const MATCH_S: f64 = 15.0;
/// Worth saying: more or less steering (mean |steer| turn-in to apex), brake pressure.
const STEER_D: f32 = 0.04;
pub(crate) const BRAKE_P: f32 = 0.15;
/// Sanity limits.
const BOTH_PEDALS: f32 = 0.05;
const SAME_SIDE: f32 = 0.7;
const JERK: f32 = 0.5;
const FULL_LOCK: f32 = 0.2;

pub fn dir(db: &Path) -> PathBuf {
    db.parent().unwrap_or(Path::new(".")).join(DIR)
}

// ---------------------------------------------------------------- the log

#[derive(Clone, Debug, Default)]
pub struct Fr {
    pub t: f64,
    pub lap: i64,
    pub pos: f32,
    pub v: f32,
    pub x: f32,
    pub z: f32,
    pub you: [f32; 3],
    pub rl: [f32; 3],
    pub bad: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Mark {
    pub lap: i64,
    pub lap_id: Option<i64>,
    pub w: Option<f64>,
    pub lap_ms: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct Log {
    pub header: Value,
    pub frames: Vec<Fr>,
    pub marks: Vec<Mark>,
    pub end: Option<Value>,
    /// Frame lines with a missing number (the policy gave NaN or inf).
    pub missing: usize,
}

fn f(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64)
}

pub fn parse(text: &str) -> Log {
    let mut log = Log::default();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        match v.get("kind").and_then(Value::as_str) {
            Some("header") => log.header = v,
            Some("end") => log.end = Some(v),
            Some("lap") => log.marks.push(Mark {
                lap: v.get("lap").and_then(Value::as_i64).unwrap_or(0),
                lap_id: v.get("lap_id").and_then(Value::as_i64),
                w: f(&v, "w"),
                lap_ms: v.get("lap_ms").and_then(Value::as_i64),
            }),
            _ => {
                let keys = ["t", "pos", "v", "x", "z", "gs", "gg", "gb", "cs", "cg", "cb"];
                let n: Vec<Option<f64>> = keys.iter().map(|k| f(&v, k)).collect();
                if n.iter().any(Option::is_none) {
                    log.missing += 1;
                    continue;
                }
                let n: Vec<f64> = n.into_iter().flatten().collect();
                log.frames.push(Fr {
                    t: n[0],
                    lap: v.get("lap").and_then(Value::as_i64).unwrap_or(0),
                    pos: n[1] as f32,
                    v: n[2] as f32,
                    x: n[3] as f32,
                    z: n[4] as f32,
                    you: [n[5] as f32, n[6] as f32, n[7] as f32],
                    rl: [n[8] as f32, n[9] as f32, n[10] as f32],
                    bad: v.get("bad").is_some(),
                });
            }
        }
    }
    log
}

pub(crate) fn hs(h: &Value, k: &str) -> String {
    h.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// One lap's frames as stored lap columns (recorder::FIELDS), with your inputs or the policy's.
pub fn cols(frames: &[&Fr], rl: bool) -> Vec<Vec<f32>> {
    let t0 = frames.first().map_or(0.0, |f| f.t);
    let mut c = vec![Vec::with_capacity(frames.len()); recorder::FIELDS.len()];
    for fr in frames {
        let i = if rl { fr.rl } else { fr.you };
        let row = [((fr.t - t0) * 1000.0) as f32, fr.pos, fr.v, i[1], i[2], i[0], 0.0, 0.0, fr.x, 0.0, fr.z, 0.0];
        for (k, v) in row.into_iter().enumerate() {
            c[k].push(v);
        }
    }
    c
}

// ---------------------------------------------------------------- per corner

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct CornerDiff {
    pub n: u32,
    pub dir: String,
    pub apex_m: f32,
    pub from_m: f32,
    pub to_m: f32,
    /// Laps this was measured on.
    pub laps: u32,
    /// Brake points, metres into the zone, and RL minus you (+ = RL brakes later).
    pub you_brake_m: Option<f32>,
    pub rl_brake_m: Option<f32>,
    pub brake_m: Option<f32>,
    /// Hardest brake in the zone (0..1).
    pub you_brake_max: f32,
    pub rl_brake_max: f32,
    /// Full throttle, metres after the apex, and RL minus you (- = RL sooner).
    pub you_full_m: Option<f32>,
    pub rl_full_m: Option<f32>,
    pub throttle_m: Option<f32>,
    /// Mean |steer| from turn-in to the apex.
    pub you_steer: f32,
    pub rl_steer: f32,
    pub items: Vec<String>,
    /// "T3: brakes 15 m later, full throttle 20 m sooner"
    pub text: String,
}

fn round5(m: f32) -> u32 {
    ((m.abs() / 5.0).round() * 5.0).max(5.0) as u32
}

/// What differs, in driving order.
pub fn items(d: &CornerDiff) -> Vec<String> {
    let mut out = Vec::new();
    match (d.you_brake_m, d.rl_brake_m) {
        (Some(y), Some(r)) if r - y >= BRAKE_M => out.push(format!("brakes {} m later", round5(r - y))),
        (Some(y), Some(r)) if y - r >= BRAKE_M => out.push(format!("brakes {} m earlier", round5(r - y))),
        (None, Some(_)) => out.push("brakes where you don't".into()),
        (Some(_), None) => out.push("doesn't brake".into()),
        _ => {}
    }
    if d.you_brake_m.is_some() && d.rl_brake_m.is_some() {
        if d.rl_brake_max - d.you_brake_max >= BRAKE_P {
            out.push("brakes harder".into());
        } else if d.you_brake_max - d.rl_brake_max >= BRAKE_P {
            out.push("brakes softer".into());
        }
    }
    let s = d.rl_steer - d.you_steer;
    if s >= STEER_D {
        out.push("steers more (tighter line)".into());
    } else if s <= -STEER_D {
        out.push("steers less (wider line)".into());
    }
    match (d.you_full_m, d.rl_full_m) {
        (Some(y), Some(r)) if y - r >= THROTTLE_M => out.push(format!("full throttle {} m sooner", round5(r - y))),
        (Some(y), Some(r)) if r - y >= THROTTLE_M => out.push(format!("full throttle {} m later", round5(r - y))),
        (None, Some(_)) => out.push("goes full throttle, you don't".into()),
        (Some(_), None) => out.push("never full throttle".into()),
        _ => {}
    }
    out
}

fn finish(mut d: CornerDiff) -> CornerDiff {
    d.brake_m = d.you_brake_m.zip(d.rl_brake_m).map(|(y, r)| r - y);
    d.throttle_m = d.you_full_m.zip(d.rl_full_m).map(|(y, r)| r - y);
    d.items = items(&d);
    d.text = if d.items.is_empty() { format!("T{}: same as you", d.n) } else { format!("T{}: {}", d.n, d.items.join(", ")) };
    d
}

fn mean_abs(p: &Pass, v: &[f32], from: f32, to: f32) -> f32 {
    let xs: Vec<f32> = (0..p.r.len()).filter(|&i| (from..=to).contains(&p.r[i])).map(|i| v[i].abs()).collect();
    if xs.is_empty() {
        0.0
    } else {
        xs.iter().sum::<f32>() / xs.len() as f32
    }
}

fn max_in(p: &Pass, v: &[f32], from: f32, to: f32) -> f32 {
    (0..p.r.len()).filter(|&i| (from..=to).contains(&p.r[i])).map(|i| v[i]).fold(0.0, f32::max)
}

/// Every corner one lap covers, both drivers on the same pass.
pub fn lap_corners(list: &[TrackCorner], len_m: f32, frames: &[&Fr], lap_ms: i32) -> Vec<CornerDiff> {
    if frames.len() < 30 {
        return Vec::new();
    }
    let (you, rl) = (cols(frames, false), cols(frames, true));
    let mut out = Vec::new();
    for c in list {
        let Some(sec) = Section::new(list, len_m, c.n, c.n) else { continue };
        let (Some(yp), Some(rp)) = (Pass::of_lap(&sec, &you, lap_ms), Pass::of_lap(&sec, &rl, lap_ms)) else { continue };
        let (Some(yr), Some(rr)) = (read(&sec, &yp).into_iter().next(), read(&sec, &rp).into_iter().next()) else { continue };
        let apex_r = sec.rel(c.apex);
        let turn_in = sec.rel(c.start).min(apex_r - 1.0);
        let from_m = (c.apex * len_m - apex_r).rem_euclid(len_m);
        out.push(finish(CornerDiff {
            n: c.n,
            dir: c.dir.to_string(),
            apex_m: c.apex * len_m,
            from_m,
            to_m: from_m + sec.span,
            laps: 1,
            you_brake_m: yr.brake_r,
            rl_brake_m: rr.brake_r,
            you_brake_max: max_in(&yp, &yp.brake, 0.0, apex_r),
            rl_brake_max: max_in(&rp, &rp.brake, 0.0, apex_r),
            you_full_m: yr.full_m,
            rl_full_m: rr.full_m,
            you_steer: mean_abs(&yp, &yp.steer, turn_in, apex_r),
            rl_steer: mean_abs(&rp, &rp.steer, turn_in, apex_r),
            ..Default::default()
        }));
    }
    out
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    let n = v.len();
    Some(if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 })
}

/// Over laps: the median of each measure (a brake point only when most laps have one).
pub fn combine(laps: &[Vec<CornerDiff>]) -> Vec<CornerDiff> {
    let mut ns: Vec<u32> = laps.iter().flatten().map(|d| d.n).collect();
    ns.sort_unstable();
    ns.dedup();
    ns.into_iter()
        .map(|n| {
            let ds: Vec<&CornerDiff> = laps.iter().flatten().filter(|d| d.n == n).collect();
            let k = ds.len();
            let opt = |g: &dyn Fn(&CornerDiff) -> Option<f32>| {
                let v: Vec<f32> = ds.iter().filter_map(|d| g(d)).collect();
                if v.len() * 2 >= k.max(1) && !v.is_empty() {
                    median(v)
                } else {
                    None
                }
            };
            let val = |g: &dyn Fn(&CornerDiff) -> f32| median(ds.iter().map(|d| g(d)).collect()).unwrap_or(0.0);
            let d0 = ds[0];
            finish(CornerDiff {
                n,
                dir: d0.dir.clone(),
                apex_m: d0.apex_m,
                from_m: d0.from_m,
                to_m: d0.to_m,
                laps: k as u32,
                you_brake_m: opt(&|d| d.you_brake_m),
                rl_brake_m: opt(&|d| d.rl_brake_m),
                you_brake_max: val(&|d| d.you_brake_max),
                rl_brake_max: val(&|d| d.rl_brake_max),
                you_full_m: opt(&|d| d.you_full_m),
                rl_full_m: opt(&|d| d.rl_full_m),
                you_steer: val(&|d| d.you_steer),
                rl_steer: val(&|d| d.rl_steer),
                ..Default::default()
            })
        })
        .collect()
}

// ---------------------------------------------------------------- sanity

#[derive(Clone, Debug, Default, Serialize)]
pub struct Sanity {
    pub frames: usize,
    pub missing: usize,
    pub steer_min: f32,
    pub steer_max: f32,
    /// Largest steering change between two frames (1/30 s).
    pub steer_step_max: f32,
    /// Share of frames at full lock, with gas and brake both above half.
    pub full_lock: f32,
    pub both_pedals: f32,
    /// While you steer: share it steers the same way; correlation with yours.
    pub same_side: Option<f32>,
    pub steer_corr: Option<f32>,
    /// While you brake: share it brakes too. While you are flat: share it is on the gas.
    pub brakes_with_you: Option<f32>,
    pub gas_with_you: Option<f32>,
    pub problems: Vec<String>,
    pub ok: bool,
}

fn share(n: usize, d: usize) -> Option<f32> {
    (d > 0).then(|| n as f32 / d as f32)
}

pub fn sanity(log: &Log) -> Sanity {
    let fr: Vec<&Fr> = log.frames.iter().filter(|f| !f.bad).collect();
    let n = fr.len();
    let mut s = Sanity { frames: n, missing: log.missing, ..Default::default() };
    if n == 0 {
        s.problems.push("no frames on the track".into());
        return s;
    }
    s.steer_min = fr.iter().map(|f| f.rl[0]).fold(f32::INFINITY, f32::min);
    s.steer_max = fr.iter().map(|f| f.rl[0]).fold(f32::NEG_INFINITY, f32::max);
    s.steer_step_max = fr.windows(2).filter(|w| w[0].lap == w[1].lap && w[1].t - w[0].t < 0.1).map(|w| (w[1].rl[0] - w[0].rl[0]).abs()).fold(0.0, f32::max);
    s.full_lock = fr.iter().filter(|f| f.rl[0].abs() >= 0.99).count() as f32 / n as f32;
    s.both_pedals = fr.iter().filter(|f| f.rl[1] > 0.5 && f.rl[2] > 0.5).count() as f32 / n as f32;
    let steering: Vec<&&Fr> = fr.iter().filter(|f| f.you[0].abs() > 0.05).collect();
    s.same_side = share(steering.iter().filter(|f| f.you[0].signum() == f.rl[0].signum()).count(), steering.len());
    let (a, b): (Vec<f32>, Vec<f32>) = fr.iter().map(|f| (f.you[0], f.rl[0])).unzip();
    s.steer_corr = corr(&a, &b);
    let braking: Vec<&&Fr> = fr.iter().filter(|f| f.you[2] > 0.3).collect();
    s.brakes_with_you = share(braking.iter().filter(|f| f.rl[2] > 0.3).count(), braking.len());
    let flat: Vec<&&Fr> = fr.iter().filter(|f| f.you[1] > 0.95).collect();
    s.gas_with_you = share(flat.iter().filter(|f| f.rl[1] > 0.5).count(), flat.len());
    let pct = |v: f32| format!("{:.0} %", v * 100.0);
    if s.missing > 0 {
        s.problems.push(format!("{} frames without a number", s.missing));
    }
    if s.both_pedals > BOTH_PEDALS {
        s.problems.push(format!("gas and brake together {} of the time", pct(s.both_pedals)));
    }
    if let Some(v) = s.same_side.filter(|v| *v < SAME_SIDE) {
        s.problems.push(format!("steers the other way to you {} of the time", pct(1.0 - v)));
    }
    if s.steer_step_max > JERK {
        s.problems.push(format!("jerks the wheel ({:.2} in one frame)", s.steer_step_max));
    }
    if s.full_lock > FULL_LOCK {
        s.problems.push(format!("at full lock {} of the time", pct(s.full_lock)));
    }
    s.ok = s.problems.is_empty();
    s
}

fn corr(a: &[f32], b: &[f32]) -> Option<f32> {
    let n = a.len() as f64;
    if n < 2.0 {
        return None;
    }
    let (ma, mb) = (a.iter().map(|&x| x as f64).sum::<f64>() / n, b.iter().map(|&x| x as f64).sum::<f64>() / n);
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (&x, &y) in a.iter().zip(b) {
        let (dx, dy) = (x as f64 - ma, y as f64 - mb);
        sab += dx * dy;
        saa += dx * dx;
        sbb += dy * dy;
    }
    (saa > 0.0 && sbb > 0.0).then(|| (sab / (saa * sbb).sqrt()) as f32)
}

// ---------------------------------------------------------------- a run

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    pub id: String,
    pub mode: String,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub combo: String,
    pub model: String,
    /// Unix seconds.
    pub started: f64,
    pub laps: usize,
    pub frames: usize,
    /// Why it ended; None while it is still writing.
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct LapView {
    pub lap: i64,
    pub lap_id: Option<i64>,
    pub lap_ms: Option<i64>,
    pub frames: usize,
    pub corners: Vec<CornerDiff>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub summary: Summary,
    pub sanity: Sanity,
    pub track_m: f32,
    pub corner_source: String,
    /// Over all laps, in corner order.
    pub corners: Vec<CornerDiff>,
    pub laps: Vec<LapView>,
}

pub fn summary(id: &str, log: &Log) -> Summary {
    let h = &log.header;
    Summary {
        id: id.to_string(),
        mode: hs(h, "mode"),
        game: hs(h, "game"),
        track: hs(h, "track"),
        layout: hs(h, "layout"),
        car: hs(h, "car"),
        combo: hs(h, "combo"),
        model: hs(h, "model"),
        started: f(h, "started").unwrap_or(0.0),
        laps: log.marks.len(),
        frames: log.frames.len(),
        reason: log.end.as_ref().map(|e| hs(e, "reason")),
    }
}

/// The laps of a log, per corner, and the run over all of them.
pub fn report(id: &str, log: &Log, list: &[TrackCorner], len_m: f32, corner_source: &str) -> Report {
    let laps: Vec<LapView> = log
        .marks
        .iter()
        .map(|m| {
            let fr: Vec<&Fr> = log.frames.iter().filter(|f| f.lap == m.lap).collect();
            let ms = m.lap_ms.filter(|v| *v > 0).unwrap_or_else(|| fr.last().map_or(0, |l| ((l.t - fr[0].t) * 1000.0) as i64));
            LapView { lap: m.lap, lap_id: m.lap_id, lap_ms: m.lap_ms, frames: fr.len(), corners: lap_corners(list, len_m, &fr, ms as i32) }
        })
        .collect();
    let all: Vec<Vec<CornerDiff>> = laps.iter().map(|l| l.corners.clone()).collect();
    Report { summary: summary(id, log), sanity: sanity(log), track_m: len_m, corner_source: corner_source.to_string(), corners: combine(&all), laps }
}

pub(crate) fn files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect())
        .unwrap_or_default();
    v.sort();
    v
}

pub(crate) fn read_log(path: &Path) -> Option<Log> {
    std::fs::read_to_string(path).ok().map(|t| parse(&t))
}

/// Track length (a stored lap's, else the policy line's) and corners.
pub(crate) fn track(conn: &rusqlite::Connection, log: &Log) -> (f32, Vec<TrackCorner>, String) {
    let h = &log.header;
    let (g, t, l, c) = (hs(h, "game"), hs(h, "track"), hs(h, "layout"), hs(h, "car"));
    let len = conn
        .query_row(
            "SELECT track_length_m FROM laps WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4 AND track_length_m > 0 ORDER BY id DESC LIMIT 1",
            rusqlite::params![g, t, l, c],
            |r| r.get::<_, f64>(0),
        )
        .ok()
        .map(|v| v as f32)
        .or_else(|| f(h, "line_m").map(|v| v as f32))
        .unwrap_or(0.0);
    let cs = corners::for_track(conn, &g, &t, &l);
    (len, cs.corners.clone(), cs.source.to_string())
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Which log line, in which log, is the shadow of stored lap `id`.
pub fn find_lap(logs: &[(String, Log)], id: i64, game: &str, track: &str, layout: &str, car: &str, recorded_at_ms: i64) -> Option<(usize, i64)> {
    for (k, (_, log)) in logs.iter().enumerate().rev() {
        let h = &log.header;
        if hs(h, "game") != game || hs(h, "track") != track || hs(h, "layout") != layout || hs(h, "car") != car {
            continue;
        }
        for m in &log.marks {
            let by_id = m.lap_id == Some(id);
            let by_time = m.lap_id.is_none() && m.w.is_some_and(|w| (w * 1000.0 - recorded_at_ms as f64).abs() <= MATCH_S * 1000.0);
            if by_id || by_time {
                return Some((k, m.lap));
            }
        }
    }
    None
}

// ---------------------------------------------------------------- the process

fn slot() -> &'static Mutex<Option<mlproc::RunRef>> {
    static S: OnceLock<Mutex<Option<mlproc::RunRef>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

#[derive(Serialize, Default)]
struct Proc {
    running: bool,
    pid: Option<u32>,
    exit: Option<String>,
    lines: Vec<String>,
}

fn proc_view() -> Proc {
    let g = slot().lock().unwrap();
    let Some(r) = g.as_ref() else { return Proc::default() };
    let mut r = r.lock().unwrap();
    let running = r.poll();
    Proc { running, pid: Some(r.pid), exit: r.exit.clone(), lines: r.lines.iter().rev().take(12).rev().cloned().collect() }
}

/// `shadow live` arguments: never --arm, there is no such flag; the log in our dir.
pub fn live_args(cfg: &mlproc::Config, log: &Path, model: Option<&str>) -> Vec<String> {
    let mut a = vec![
        "live".into(),
        "--server".into(),
        cfg.server.clone(),
        "--models".into(),
        cfg.models.display().to_string(),
        "--log".into(),
        log.display().to_string(),
    ];
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        a.push("--model".into());
        a.push(m.to_string());
    }
    a
}

fn start(db: &Path, model: Option<&str>) -> Result<(), String> {
    let mut g = slot().lock().unwrap();
    if let Some(r) = g.as_ref() {
        if r.lock().unwrap().poll() {
            return Err("shadow is already running".into());
        }
    }
    let d = dir(db);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let old = files(&d);
    for p in &old[..old.len().saturating_sub(KEEP - 1)] {
        let _ = std::fs::remove_file(p);
    }
    let mut cfg = mlproc::procs().lock().unwrap().cfg.clone();
    cfg.prefix = vec!["-m".into(), "laptrace_ml.shadow".into()];
    let path = d.join(format!("{}-live.jsonl", crate::mlruns::stamp(SystemTime::now())));
    *g = Some(mlproc::spawn(&cfg, &live_args(&cfg, &path, model))?);
    Ok(())
}

fn stop() {
    if let Some(r) = slot().lock().unwrap().as_ref() {
        mlproc::stop(r, libc::SIGTERM, Duration::from_secs(3));
    }
}

// ---------------------------------------------------------------- HTTP

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/rlshadow", get(list_http))
        .route("/api/rlshadow/runs/{id}", get(run_http))
        .route("/api/rlshadow/lap/{id}", get(lap_http))
        .route("/api/rlshadow/start", post(start_http))
        .route("/api/rlshadow/stop", post(stop_http))
}

type Err_ = (StatusCode, String);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, Err_> + Send + 'static) -> Result<T, Err_> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

#[derive(Serialize)]
struct ListView {
    dir: String,
    proc: Proc,
    runs: Vec<Summary>,
}

async fn list_http(State(app): State<Shared>) -> Result<Json<ListView>, Err_> {
    let d = dir(&app.db_path);
    blocking(move || {
        let runs = files(&d)
            .iter()
            .rev()
            .filter_map(|p| Some(summary(p.file_stem()?.to_str()?, &read_log(p)?)))
            .collect();
        Ok(Json(ListView { dir: d.display().to_string(), proc: proc_view(), runs }))
    })
    .await
}

async fn run_http(State(app): State<Shared>, UrlPath(id): UrlPath<String>) -> Result<Json<Report>, Err_> {
    if !valid_id(&id) {
        return Err((StatusCode::BAD_REQUEST, "bad run id".into()));
    }
    let db = app.db_path.clone();
    blocking(move || {
        let log = read_log(&dir(&db).join(format!("{id}.jsonl"))).ok_or((StatusCode::NOT_FOUND, "no such run".into()))?;
        let conn = store::open(&db).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let (len, list, src) = track(&conn, &log);
        Ok(Json(report(&id, &log, &list, len, &src)))
    })
    .await
}

#[derive(Serialize)]
struct LapShadow {
    run: Summary,
    lap: LapView,
    sanity: Sanity,
}

async fn lap_http(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<Option<LapShadow>>, Err_> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&db).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let Ok((g, t, l, c, at)) = conn.query_row("SELECT game, track, layout, car, recorded_at FROM laps WHERE id = ?1", [id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?))
        }) else {
            return Ok(Json(None));
        };
        let logs: Vec<(String, Log)> = files(&dir(&db))
            .iter()
            .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), read_log(p)?)))
            .collect();
        let Some((k, lap)) = find_lap(&logs, id, &g, &t, &l, &c, at) else { return Ok(Json(None)) };
        let (rid, log) = &logs[k];
        let (len, list, src) = track(&conn, log);
        let mut rep = report(rid, log, &list, len, &src);
        let Some(lv) = rep.laps.drain(..).find(|v| v.lap == lap) else { return Ok(Json(None)) };
        let one = Log { frames: log.frames.iter().filter(|f| f.lap == lap).cloned().collect(), ..Default::default() };
        Ok(Json(Some(LapShadow { run: rep.summary, lap: lv, sanity: sanity(&one) })))
    })
    .await
}

#[derive(Deserialize, Default)]
struct StartBody {
    #[serde(default)]
    model: Option<String>,
}

async fn start_http(State(app): State<Shared>, body: Option<Json<StartBody>>) -> Result<Json<Value>, Err_> {
    let model = body.and_then(|b| b.0.model);
    start(&app.db_path, model.as_deref()).map_err(|e| (StatusCode::CONFLICT, e))?;
    Ok(Json(serde_json::json!({ "started": true })))
}

async fn stop_http() -> Json<Value> {
    tokio::task::spawn_blocking(stop).await.ok();
    Json(serde_json::json!({ "stopped": true }))
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: f32 = 2000.0;

    fn corner(n: u32, apex_m: f32, dir: &'static str) -> TrackCorner {
        TrackCorner { n, apex: apex_m / LEN, start: (apex_m - 40.0) / LEN, end: (apex_m + 40.0) / LEN, dir, min_radius: 40.0 }
    }

    fn list() -> Vec<TrackCorner> {
        vec![corner(1, 400.0, "R"), corner(2, 1000.0, "L"), corner(3, 1600.0, "R")]
    }

    /// Inputs at metre `m` for a driver braking `brake_m` before each apex.
    fn inputs(m: f32, brake_m: f32, steer: f32, full_after: f32) -> [f32; 3] {
        let c = list().into_iter().min_by(|a, b| (a.apex * LEN - m).abs().total_cmp(&(b.apex * LEN - m).abs())).unwrap();
        let apex = c.apex * LEN;
        let brake = if m >= apex - brake_m && m < apex - 30.0 { 0.9 } else { 0.0 };
        let gas = if m < apex - brake_m || m >= apex + full_after { 1.0 } else { 0.0 };
        let st = if (apex - 50.0..apex + 40.0).contains(&m) { steer } else { 0.0 };
        [st, gas, brake]
    }

    /// A log of `laps` laps: you brake 120 m before each apex, the RL 100 m and steers more in T2.
    fn log_text(laps: i64) -> String {
        let mut s = String::from("{\"kind\":\"header\",\"mode\":\"replay\",\"game\":\"ac\",\"track\":\"t\",\"layout\":\"\",\"car\":\"c\",\"combo\":\"x\",\"started\":1.0}\n");
        let mut t = 0.0f64;
        for lap in 0..laps {
            let mut m = 0.0f32;
            while m < LEN {
                let v = 150.0f32;
                let y = inputs(m, 120.0, 0.3, 10.0);
                let near2 = (m - 1000.0).abs() < 100.0;
                let r = inputs(m, 100.0, if near2 { 0.45 } else { 0.3 }, 10.0);
                s += &format!(
                    "{{\"t\":{t:.3},\"w\":{w:.3},\"lap\":{lap},\"pos\":{p:.5},\"v\":{v},\"x\":{m},\"z\":0,\"gs\":{},\"gg\":{},\"gb\":{},\"cs\":{},\"cg\":{},\"cb\":{}}}\n",
                    y[0], y[1], y[2], r[0], r[1], r[2], w = 1000.0 + t, p = m / LEN
                );
                t += 1.0 / 30.0;
                m += v / 3.6 / 30.0;
            }
            s += &format!("{{\"kind\":\"lap\",\"lap\":{lap},\"lap_id\":{},\"w\":{:.3}}}\n", 50 + lap, 1000.0 + t);
            t += 1.0;
        }
        s += "{\"kind\":\"end\",\"reason\":\"replayed\"}\n";
        s
    }

    #[test]
    fn corners_say_where_the_rl_differs() {
        let log = parse(&log_text(3));
        assert_eq!(log.marks.len(), 3);
        let r = report("x", &log, &list(), LEN, "ai");
        assert_eq!(r.laps.len(), 3);
        assert_eq!(r.corners.len(), 3, "{:?}", r.corners);
        for c in &r.corners {
            assert_eq!(c.laps, 3);
            let b = c.brake_m.expect("both brake");
            assert!((b - 20.0).abs() < 3.0, "T{} brake diff {b}", c.n);
            assert!(c.items.iter().any(|i| i == "brakes 20 m later"), "{:?}", c.items);
        }
        let t2 = r.corners.iter().find(|c| c.n == 2).unwrap();
        assert!(t2.items.iter().any(|i| i.starts_with("steers more")), "{:?}", t2.items);
        assert!(t2.text.starts_with("T2: brakes 20 m later"));
        let t1 = r.corners.iter().find(|c| c.n == 1).unwrap();
        assert!(!t1.items.iter().any(|i| i.starts_with("steers")));
        assert!(r.summary.reason.as_deref() == Some("replayed"));
    }

    #[test]
    fn same_inputs_same_text() {
        let d = finish(CornerDiff { n: 4, you_brake_m: Some(50.0), rl_brake_m: Some(55.0), you_full_m: Some(20.0), rl_full_m: Some(25.0), ..Default::default() });
        assert!(d.items.is_empty());
        assert_eq!(d.text, "T4: same as you");
        let d = finish(CornerDiff { n: 4, you_brake_m: Some(50.0), rl_brake_m: None, you_full_m: Some(40.0), rl_full_m: Some(10.0), ..Default::default() });
        assert_eq!(d.items, vec!["doesn't brake", "full throttle 30 m sooner"]);
    }

    #[test]
    fn sanity_flags_bad_commands() {
        let log = parse(&log_text(1));
        let s = sanity(&log);
        assert!(s.ok, "{:?}", s.problems);
        assert!(s.same_side.unwrap() > 0.9);
        let mut bad = log.clone();
        for (i, f) in bad.frames.iter_mut().enumerate() {
            f.rl = [if i % 2 == 0 { -1.0 } else { 1.0 }, 1.0, 1.0];
        }
        bad.missing = 2;
        let s = sanity(&bad);
        assert!(!s.ok);
        let p = s.problems.join("; ");
        for want in ["without a number", "gas and brake together", "jerks the wheel", "full lock"] {
            assert!(p.contains(want), "{p}");
        }
    }

    #[test]
    fn missing_numbers_are_counted_not_used() {
        let log = parse("{\"t\":0,\"pos\":0,\"v\":1,\"x\":0,\"z\":0,\"gs\":0,\"gg\":0,\"gb\":0,\"cs\":null,\"cg\":0,\"cb\":0}\n");
        assert_eq!((log.frames.len(), log.missing), (0, 1));
    }

    #[test]
    fn finds_a_lap_by_id_or_by_its_end() {
        let rep = parse(&log_text(2));
        let mut live = parse(&log_text(1));
        live.marks[0].lap_id = None;
        let w = live.marks[0].w.unwrap();
        let logs = vec![("a".to_string(), rep), ("b".to_string(), live)];
        assert_eq!(find_lap(&logs, 51, "ac", "t", "", "c", 0), Some((0, 1)));
        assert_eq!(find_lap(&logs, 999, "ac", "t", "", "c", (w * 1000.0) as i64 + 4000), Some((1, 0)));
        assert_eq!(find_lap(&logs, 999, "ac", "t", "", "c", (w * 1000.0) as i64 + 60_000), None);
        assert_eq!(find_lap(&logs, 51, "ac", "other", "", "c", 0), None);
    }

    #[test]
    fn live_args_never_arm() {
        let cfg = mlproc::Config {
            python: "py".into(),
            prefix: vec![],
            ml_dir: ".".into(),
            models: "/m".into(),
            server: "http://localhost:1".into(),
            devices: "/d".into(),
        };
        let a = live_args(&cfg, Path::new("/x/l.jsonl"), Some("/m/a.rl.pt"));
        assert_eq!(a[0], "live");
        assert!(!a.iter().any(|s| s.contains("arm")));
        assert!(a.windows(2).any(|w| w[0] == "--model" && w[1] == "/m/a.rl.pt"));
    }
}
