//! New-track brief (#345): before the first laps of a car/track combo, one page
//! from what laptrace already has — the corner list, where to brake and the
//! speed to carry through each corner, the corners where time usually goes, and
//! the track's character (length, top speed, heavy stops).
//!
//! The trace it is read from, first that exists:
//! 1. **AI lap** — the fastest valid AI lap recorded at the track (`source =
//!    'ai'`: "Measure AI reference" in references.rs, or any race against the
//!    AI), in this car when there is one, otherwise in another car (said so).
//! 2. **Simulated lap** (simlap.rs) — on the game's AI line (AC's
//!    `fast_lane.ai`), else on the line driven by other cars here, with the
//!    car's limits learned from its laps on other tracks, else a generic car.
//!    Always labelled as the simulated lap: it is an estimate.
//! 3. **AC Rally stage** — the stage's pace notes (pacenotes.rs) and the best
//!    run on it, in any car.
//!
//! Corners are the track's shared list (crate::corners); brake points are
//! found as brakepoints.rs finds them on a driven lap. The launcher and the
//! pit wall show the brief only while the combo has no timed lap of the
//! player's (`has_laps`); the track page links to it always. The engineer reads
//! a short version once per new combo at pit exit (Normal), a longer one when
//! Chatty, nothing when Minimal.

use crate::brakepoints;
use crate::corners::{self, TrackCorner};
use crate::edges;
use crate::engineer::{capitalize, words, Chattiness};
use crate::pacenotes;
use crate::practice::Say;
use crate::recorder;
use crate::reference;
use crate::simlap::{self, Envelope};
use crate::store;
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// A corner whose speed falls by this much from the braking point is a heavy stop, km/h.
pub const HEAVY_DROP_KMH: f32 = 60.0;
/// A corner must drop at least this much to be one where time is lost, km/h.
const LOSS_MIN_DROP_KMH: f32 = 25.0;
/// Corners named where time is usually lost.
const HARDEST: usize = 3;
/// Without a brake point, the entry speed is the fastest in this far before the corner, metres.
const ENTRY_LOOK_M: f32 = 200.0;
/// Flat out: throttle above this.
const FLAT: f32 = 0.95;
/// Laps of the car (any track) its limits are learned from for the simulated lap.
const ENV_LAPS: i64 = 30;
/// A brief is rebuilt after this long (a new AI lap, laps elsewhere).
const TTL: Duration = Duration::from_secs(10 * 60);

// ---------------------------------------------------------------- the brief

/// One lap's trace by distance: `d` in metres from the line (non-decreasing),
/// speed in km/h, pedals 0..1.
#[derive(Clone, Debug, Default)]
pub struct Trace {
    pub d: Vec<f32>,
    pub speed_kmh: Vec<f32>,
    pub brake: Vec<f32>,
    pub gas: Vec<f32>,
    pub len_m: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BriefCorner {
    /// Turn number (the track's shared list), or the pace note's order on a stage.
    pub n: u32,
    /// Apex as a fraction of the lap (stage: of its length).
    pub apex: f32,
    /// "L", "R" or "".
    pub dir: String,
    /// The pace note ("left 2 long"), stages only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Brake point, metres before the apex (None: no braking for it).
    pub brake_m: Option<f32>,
    /// Speed where the braking starts (or the fastest just before), km/h.
    pub entry_kmh: f32,
    /// The slowest through the corner, km/h: the target minimum speed.
    pub min_kmh: f32,
    pub heavy: bool,
}

impl BriefCorner {
    pub fn drop_kmh(&self) -> f32 {
        (self.entry_kmh - self.min_kmh).max(0.0)
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Brief {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    /// The player has a timed lap here in this car: the launcher and pit wall hide the brief.
    pub has_laps: bool,
    /// "ai" (an AI lap), "sim" (the simulated lap), "stage" (AC Rally pace notes), "" (nothing yet).
    pub source: &'static str,
    /// Where the numbers come from, as shown.
    pub from: String,
    /// The AI lap's car when it is not this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_car: Option<String>,
    /// The lap the numbers come from (AI lap, simulated lap, stage run).
    pub ref_ms: Option<i32>,
    pub length_m: f32,
    pub top_kmh: f32,
    /// Share of the lap flat out (0..1).
    pub flat: Option<f32>,
    pub heavy_stops: usize,
    pub corners: Vec<BriefCorner>,
    /// Corner numbers where time is usually lost, biggest first.
    pub hardest: Vec<u32>,
    /// Why there is no brief (source "").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
}

/// Is `d` (metres, maybe a lap off) within [a, b]?
fn in_span(d: f32, a: f32, b: f32, len: f32) -> bool {
    [d, d + len, d - len].iter().any(|&x| x >= a && x <= b)
}

fn max_between(tr: &Trace, a: f32, b: f32) -> Option<f32> {
    tr.d.iter().zip(&tr.speed_kmh).filter(|(d, _)| in_span(**d, a, b, tr.len_m)).map(|(_, s)| *s).reduce(f32::max)
}

fn min_between(tr: &Trace, a: f32, b: f32) -> Option<f32> {
    tr.d.iter().zip(&tr.speed_kmh).filter(|(d, _)| in_span(**d, a, b, tr.len_m)).map(|(_, s)| *s).reduce(f32::min)
}

/// Each corner of `list` on the trace: brake point, entry and minimum speed.
pub fn read_corners(list: &[TrackCorner], tr: &Trace) -> Vec<BriefCorner> {
    let len = tr.len_m;
    if !(len > 0.0) || tr.d.is_empty() {
        return Vec::new();
    }
    let steer = vec![0.0; tr.d.len()];
    let found = brakepoints::find(list, len, &tr.d, &tr.brake, &steer);
    list.iter()
        .enumerate()
        .filter_map(|(k, c)| {
            let (a, b) = corners::span_m(c, len);
            let apex = c.apex * len;
            // The slowest point near the apex: the span, and at least ±20 m around it.
            let min = min_between(tr, a.min(apex - 20.0), b.max(apex + 20.0))?;
            let bp = found.iter().find(|f| f.corner == k);
            let entry = match bp {
                Some(f) => max_between(tr, apex - f.to_apex_m - 30.0, apex - f.to_apex_m + 5.0),
                None => max_between(tr, a - ENTRY_LOOK_M, a),
            }
            .unwrap_or(min)
            .max(min);
            let brake_m = bp.map(|f| (f.to_apex_m / 5.0).round() * 5.0);
            Some(BriefCorner {
                n: c.n,
                apex: c.apex,
                dir: c.dir.to_string(),
                note: None,
                brake_m,
                entry_kmh: entry.round(),
                min_kmh: min.round(),
                heavy: brake_m.is_some() && entry - min >= HEAVY_DROP_KMH,
            })
        })
        .collect()
}

/// The corners where time is usually lost: the biggest speed drops (heaviest braking), biggest first.
pub fn hardest(cs: &[BriefCorner]) -> Vec<u32> {
    let mut v: Vec<&BriefCorner> = cs.iter().filter(|c| c.drop_kmh() >= LOSS_MIN_DROP_KMH).collect();
    v.sort_by(|a, b| b.drop_kmh().total_cmp(&a.drop_kmh()).then(a.n.cmp(&b.n)));
    v.into_iter().take(HARDEST).map(|c| c.n).collect()
}

/// Fill the brief's numbers from a trace and its corners.
pub fn fill(b: &mut Brief, tr: &Trace, corners: Vec<BriefCorner>) {
    b.length_m = tr.len_m;
    b.top_kmh = tr.speed_kmh.iter().copied().fold(0.0, f32::max).round();
    b.flat = flat_share(tr);
    b.heavy_stops = corners.iter().filter(|c| c.heavy).count();
    b.hardest = hardest(&corners);
    b.corners = corners;
}

fn flat_share(tr: &Trace) -> Option<f32> {
    if tr.gas.len() != tr.d.len() || tr.d.len() < 2 {
        return None;
    }
    let (mut on, mut all) = (0.0, 0.0);
    for i in 1..tr.d.len() {
        let step = (tr.d[i] - tr.d[i - 1]).max(0.0);
        all += step;
        if tr.gas[i] > FLAT {
            on += step;
        }
    }
    (all > 0.0).then(|| ((on / all) * 100.0).round() / 100.0)
}

// ---------------------------------------------------------------- spoken

fn kmh(v: f32) -> String {
    words(((v / 5.0).round() * 5.0).max(0.0) as u32)
}

fn km(m: f32) -> String {
    let tenths = (m / 100.0).round() as u32;
    if tenths % 10 == 0 { words(tenths / 10) } else { format!("{} point {}", words(tenths / 10), words(tenths % 10)) }
}

fn corner_name(b: &Brief, n: u32) -> String {
    match b.corners.iter().find(|c| c.n == n).and_then(|c| c.note.clone()) {
        Some(note) => pacenotes::speech(&note),
        None => format!("turn {}", words(n)),
    }
}

fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the engineer says at pit exit; None when quiet or there is nothing to say.
pub fn say(b: &Brief, level: Chattiness) -> Option<Say> {
    if b.source.is_empty() || b.corners.is_empty() || level == Chattiness::Minimal {
        return None;
    }
    let stage = b.source == "stage";
    let what = if stage { "stage" } else { "track" };
    let mut s = format!(
        "New {what} brief. {} kilometres, {} corners, {} heavy {}, top speed about {}.",
        km(b.length_m),
        words(b.corners.len() as u32),
        words(b.heavy_stops as u32),
        if b.heavy_stops == 1 { "stop" } else { "stops" },
        kmh(b.top_kmh)
    );
    if !b.hardest.is_empty() {
        let names: Vec<String> = b.hardest.iter().map(|&n| corner_name(b, n)).collect();
        s.push_str(&format!(" Time goes at {}.", list(&names)));
    }
    if level == Chattiness::Chatty {
        for &n in &b.hardest {
            let Some(c) = b.corners.iter().find(|c| c.n == n) else { continue };
            let brake = c.brake_m.map_or(String::new(), |m| format!("brake about {} metres before the apex, ", words(((m / 10.0).round() * 10.0) as u32)));
            s.push_str(&format!(" {}: {brake}down to {}.", capitalize(&corner_name(b, n)), kmh(c.min_kmh)));
        }
    }
    if b.source == "sim" {
        s.push_str(" These are from the simulated lap, not an AI lap: a guide only.");
    }
    let text = format!(
        "New {what}: {:.1} km · {} corners · {} heavy stops{}",
        b.length_m / 1000.0,
        b.corners.len(),
        b.heavy_stops,
        if b.hardest.is_empty() { String::new() } else { format!(" · watch {}", b.hardest.iter().map(|n| if stage { format!("#{n}") } else { format!("T{n}") }).collect::<Vec<_>>().join(", ")) }
    );
    Some(Say { kind: "trackbrief", high: false, level: Chattiness::Normal, text, speech: s })
}

// ---------------------------------------------------------------- data

fn col<'a>(cols: &'a [Vec<f32>], name: &str) -> &'a [f32] {
    recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i)).map_or(&[], |v| v.as_slice())
}

/// A stored lap as a trace (`len_m` per lap).
pub fn trace_of(cols: &[Vec<f32>], len_m: f32) -> Option<Trace> {
    let pos = col(cols, "pos");
    if pos.len() < 10 || !(len_m > 0.0) {
        return None;
    }
    let d: Vec<f32> = reference::unwrap_positions(pos).into_iter().map(|p| p * len_m).collect();
    Some(Trace { d, speed_kmh: col(cols, "speed_kmh").to_vec(), brake: col(cols, "brake").to_vec(), gas: col(cols, "gas").to_vec(), len_m })
}

/// The simulated lap as a trace.
pub fn trace_of_sim(sim: &simlap::SimLap) -> Trace {
    let n = sim.v.len();
    let step = sim.line.step;
    Trace {
        d: (0..n).map(|i| i as f32 * step).collect(),
        speed_kmh: sim.v.iter().map(|v| v * 3.6).collect(),
        brake: sim.brake.clone(),
        gas: sim.gas.clone(),
        len_m: n as f32 * step,
    }
}

/// A car nobody has driven yet: about a GT car's grip, braking and top speed.
pub fn generic_envelope() -> Envelope {
    const BINS: usize = 40;
    Envelope { bin_kmh: 10.0, lat: vec![14.0; BINS], brake: vec![13.0; BINS], accel: vec![5.0; BINS], vmax: 270.0 / 3.6, combine: 2.0 }
}

pub fn has_laps(conn: &Connection, game: &str, track: &str, layout: &str, car: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM laps WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4
                         AND source = 'player' AND kind = 'timed' AND excluded = 0)",
        params![game, track, layout, car],
        |r| r.get(0),
    )
}

/// The fastest valid AI lap at the track, this car's first: (car, lap_ms, track length, samples).
fn ai_lap(conn: &Connection, game: &str, track: &str, layout: &str, car: &str) -> rusqlite::Result<Option<(String, i32, f32, Vec<u8>)>> {
    conn.query_row(
        "SELECT car, lap_ms, track_length_m, samples FROM laps
          WHERE game = ?1 AND track = ?2 AND layout = ?3 AND source = 'ai' AND valid = 1 AND kind = 'timed' AND lap_ms > 0
          ORDER BY (car = ?4) DESC, lap_ms, id LIMIT 1",
        params![game, track, layout, car],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()
}

/// The car's limits from its laps on any track (None: never driven).
fn car_envelope(conn: &Connection, game: &str, car: &str) -> Option<Envelope> {
    let mut st = conn
        .prepare(
            "SELECT samples FROM laps WHERE game = ?1 AND car = ?2 AND source = 'player' AND valid = 1 AND kind = 'timed' AND excluded = 0
              ORDER BY recorded_at DESC LIMIT ?3",
        )
        .ok()?;
    let blobs: Vec<Vec<u8>> = st.query_map(params![game, car, ENV_LAPS], |r| r.get(0)).ok()?.filter_map(Result::ok).collect();
    let profiles: Vec<simlap::Profile> = blobs
        .iter()
        .filter_map(|b| {
            let c = recorder::decode_columns(b);
            simlap::profile(col(&c, "x"), col(&c, "z"), col(&c, "speed_kmh"))
        })
        .collect();
    simlap::learn(&profiles)
}

/// The line to simulate on, and the corners of that line when the track has no list.
fn sim_line(conn: &Connection, ac_root: &std::path::Path, game: &str, track: &str, layout: &str) -> Option<(simlap::Line, edges::Edges)> {
    let ai = (game == "ac" || game.is_empty())
        .then(|| edges::find(ac_root, track, layout))
        .flatten()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| edges::parse(&b));
    let e = ai.or_else(|| {
        let blobs = store::track_paths(conn, game, track, layout, 60).ok()?;
        let paths: Vec<edges::Path2> = blobs
            .iter()
            .map(|b| {
                let c = recorder::decode_columns(b);
                edges::Path2 { x: col(&c, "x").to_vec(), z: col(&c, "z").to_vec(), speed: col(&c, "speed_kmh").to_vec() }
            })
            .collect();
        edges::from_laps(&paths)
    })?;
    let (x, z): (Vec<f32>, Vec<f32>) = e.center.iter().map(|p| (p[0], p[1])).unzip();
    Some((simlap::prepare_line(&x, &z)?, e))
}

/// The track's corners, or the line's own when the track has no list yet.
fn corner_list(conn: &Connection, game: &str, track: &str, layout: &str, line: Option<&edges::Edges>, tr: &Trace) -> Vec<TrackCorner> {
    let list = corners::for_track(conn, game, track, layout);
    if !list.corners.is_empty() {
        return list.corners.clone();
    }
    if let Some(c) = line.map(corners::from_line).filter(|c| !c.is_empty()) {
        return c;
    }
    let pos: Vec<f32> = tr.d.iter().map(|d| (d / tr.len_m).rem_euclid(1.0)).collect();
    corners::from_speed(&tr.speed_kmh, &pos)
}

/// The brief for a circuit (AC, ACC, EVO).
fn circuit(conn: &Connection, ac_root: &std::path::Path, b: &mut Brief) -> rusqlite::Result<()> {
    let (game, track, layout, car) = (b.game.clone(), b.track.clone(), b.layout.clone(), b.car.clone());
    if let Some((ai_car, ms, len, blob)) = ai_lap(conn, &game, &track, &layout, &car)? {
        if let Some(tr) = trace_of(&recorder::decode_columns(&blob), len) {
            let list = corner_list(conn, &game, &track, &layout, None, &tr);
            let other = ai_car != car;
            b.source = "ai";
            b.ref_ms = Some(ms);
            b.from = if other { format!("AI lap in the {} ({}): speeds are for that car", crate::notify::pretty(&ai_car), fmt_ms(ms)) } else { format!("AI lap in this car ({})", fmt_ms(ms)) };
            b.other_car = other.then_some(ai_car);
            let cs = read_corners(&list, &tr);
            fill(b, &tr, cs);
            return Ok(());
        }
    }
    let Some((line, e)) = sim_line(conn, ac_root, &game, &track, &layout) else {
        b.missing = Some(match game.as_str() {
            "ac" | "" => "No AI line for this track and no laps on it yet: nothing to build the brief from.".into(),
            _ => "No laps on this track yet in any car, and the game has no AI line laptrace can read: drive it once (any car) or race the AI there.".into(),
        });
        return Ok(());
    };
    let (env, whose) = match car_envelope(conn, &game, &car) {
        Some(env) => (env, "this car's limits from your laps on other tracks"),
        None => (generic_envelope(), "a generic GT car (no laps in this car yet)"),
    };
    let sim = simlap::simulate(line, &env, None);
    let tr = trace_of_sim(&sim);
    let list = corner_list(conn, &game, &track, &layout, Some(&e), &tr);
    b.source = "sim";
    b.ref_ms = Some((sim.lap_s * 1000.0).round() as i32);
    b.from = format!("Simulated lap, not an AI lap ({}, from {whose}): a guide only", fmt_ms(b.ref_ms.unwrap_or(0)));
    let cs = read_corners(&list, &tr);
    fill(b, &tr, cs);
    Ok(())
}

/// The brief for an AC Rally stage: its pace notes, read on the best run.
fn stage(conn: &Connection, b: &mut Brief) -> rusqlite::Result<()> {
    let Some(sn) = pacenotes::stage_notes(conn, &b.track, &b.layout)? else {
        b.missing = Some("No run of this stage yet in any car: the pace notes come from the first run.".into());
        return Ok(());
    };
    let run = match sn.run_id {
        Some(id) => conn
            .query_row("SELECT car, samples FROM laps WHERE id = ?1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .optional()?,
        None => None,
    };
    let len = sn.length_m;
    let tr = run.as_ref().and_then(|(_, blob)| trace_of(&recorder::decode_columns(blob), len)).unwrap_or(Trace { len_m: len, ..Default::default() });
    let cs: Vec<BriefCorner> = sn
        .notes
        .iter()
        .filter(|n| n.kind == "corner")
        .enumerate()
        .map(|(k, n)| {
            let end = n.detail.as_ref().map_or(n.at_m + 30.0, |d| d.end_m);
            let min = min_between(&tr, n.at_m, end).unwrap_or(0.0);
            let entry = max_between(&tr, n.at_m - ENTRY_LOOK_M, n.at_m).unwrap_or(min).max(min);
            let braked = tr.d.iter().zip(&tr.brake).any(|(d, br)| *d >= n.at_m - ENTRY_LOOK_M && *d <= end && *br > 0.2);
            let dir = n.detail.as_ref().and_then(|d| d.dir.as_deref()).map_or("", |d| if d == "left" { "L" } else { "R" });
            BriefCorner {
                n: k as u32 + 1,
                apex: if len > 0.0 { ((n.at_m + end) / 2.0 / len).clamp(0.0, 1.0) } else { 0.0 },
                dir: dir.into(),
                note: Some(n.text.clone()),
                brake_m: None,
                entry_kmh: entry.round(),
                min_kmh: min.round(),
                heavy: braked && entry - min >= HEAVY_DROP_KMH,
            }
        })
        .collect();
    b.source = "stage";
    b.ref_ms = sn.run_ms;
    let who = run.as_ref().map_or(String::new(), |(c, _)| format!(" in the {c}"));
    b.from = format!("Pace notes and your best run{who}{}", sn.run_ms.map_or(String::new(), |ms| format!(" ({})", fmt_ms(ms))));
    if tr.d.is_empty() {
        b.length_m = len;
        b.hardest = Vec::new();
        b.corners = cs;
    } else {
        fill(b, &tr, cs);
    }
    Ok(())
}

fn fmt_ms(ms: i32) -> String {
    let ms = ms.max(0);
    format!("{}:{:02}.{:03}", ms / 60_000, (ms / 1000) % 60, ms % 1000)
}

/// The brief for a combo (`has_laps` included).
pub fn build(conn: &Connection, ac_root: &std::path::Path, game: &str, track: &str, layout: &str, car: &str) -> rusqlite::Result<Brief> {
    let mut b = Brief { game: game.into(), track: track.into(), layout: layout.into(), car: car.into(), ..Default::default() };
    if game == crate::rallystage::GAME {
        stage(conn, &mut b)?;
    } else {
        circuit(conn, ac_root, &mut b)?;
    }
    b.has_laps = has_laps(conn, game, track, layout, car)?;
    Ok(b)
}

type Cache = Mutex<HashMap<String, (Instant, Arc<Brief>)>>;
fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Cache::default)
}

/// `build`, kept for `TTL` (the simulated lap takes a moment); `has_laps` always fresh.
pub fn cached(conn: &Connection, ac_root: &std::path::Path, game: &str, track: &str, layout: &str, car: &str) -> rusqlite::Result<Brief> {
    let key = format!("{game}\u{1}{track}\u{1}{layout}\u{1}{car}");
    if let Some((at, b)) = cache().lock().unwrap().get(&key) {
        if at.elapsed() < TTL {
            let mut b = (**b).clone();
            b.has_laps = has_laps(conn, game, track, layout, car)?;
            return Ok(b);
        }
    }
    let b = build(conn, ac_root, game, track, layout, car)?;
    cache().lock().unwrap().insert(key, (Instant::now(), Arc::new(b.clone())));
    Ok(b)
}

// ---------------------------------------------------------------- the engineer

#[derive(Default)]
struct Out {
    exit: crate::focus::Exit,
    /// Combos already briefed this run of the server.
    said: HashSet<String>,
    ready: Option<(String, Say)>,
}

fn out() -> &'static Mutex<Out> {
    static O: OnceLock<Mutex<Out>> = OnceLock::new();
    O.get_or_init(Mutex::default)
}

/// engineer.rs, every tick: once per new combo, at pit exit (or on track when
/// the game goes live), the brief at the engineer's chattiness. Nobody
/// listening: kept for the next pit exit.
pub fn out_lap_call(app: &Shared, live: bool, in_pit: bool, listening: bool, level: Chattiness) -> Option<Say> {
    let mut g = out().lock().unwrap();
    if g.exit.tick(live, in_pit) && listening && level > Chattiness::Minimal {
        let app = app.clone();
        std::thread::spawn(move || {
            let Some(combo) = crate::plan::live_combo(&app) else { return };
            if out().lock().unwrap().said.contains(&combo) {
                return;
            }
            let p: Vec<&str> = combo.split('|').collect();
            let [game, track, layout, car] = p[..] else { return };
            let r = store::open(&app.db_path).and_then(|c| cached(&c, &app.ac_root, game, track, layout, car));
            match r {
                Ok(b) if !b.has_laps => {
                    if let Some(s) = say(&b, level) {
                        out().lock().unwrap().ready = Some((combo, s));
                    }
                }
                Ok(_) => {}
                Err(e) => eprintln!("laptrace-server: the new-track brief failed: {e}"),
            }
        });
    }
    let (combo, s) = g.ready.take()?;
    g.said.insert(combo);
    Some(s)
}

// ---------------------------------------------------------------- HTTP

#[derive(Deserialize)]
pub struct ComboQ {
    #[serde(default)]
    game: String,
    track: String,
    #[serde(default)]
    layout: String,
    car: String,
}

type Err = (StatusCode, String);

/// GET /api/trackbrief?game&track&layout&car
async fn get_http(State(app): State<Shared>, Query(q): Query<ComboQ>) -> Result<Json<Brief>, Err> {
    tokio::task::spawn_blocking(move || {
        let game = if q.game.is_empty() { "ac" } else { q.game.as_str() };
        let conn = store::open(&app.db_path).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        cached(&conn, &app.ac_root, game, &q.track, &q.layout, &q.car).map(Json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// GET /api/trackbrief/live: the brief of the combo being driven (null when nothing is).
async fn live_http(State(app): State<Shared>) -> Result<Json<Option<Brief>>, Err> {
    tokio::task::spawn_blocking(move || {
        let Some(combo) = crate::plan::live_combo(&app) else { return Ok(Json(None)) };
        let p: Vec<&str> = combo.split('|').collect();
        let [game, track, layout, car] = p[..] else { return Ok(Json(None)) };
        let conn = store::open(&app.db_path).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        cached(&conn, &app.ac_root, game, track, layout, car).map(|b| Json(Some(b))).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/trackbrief", get(get_http)).route("/api/trackbrief/live", get(live_http))
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2 km oval-ish lap: 250 km/h straights, a heavy stop to 80 at T1 (apex
    /// 500 m), a medium one to 150 at T2 (apex 1500 m), braking before each.
    fn fixture() -> (Vec<TrackCorner>, Trace) {
        let len = 2000.0;
        let corner = |n, apex: f32| TrackCorner { n, apex: apex / len, start: (apex - 40.0) / len, end: (apex + 40.0) / len, dir: "R", min_radius: 40.0 };
        let list = vec![corner(1, 500.0), corner(2, 1500.0)];
        let (mut d, mut s, mut br, mut gas) = (vec![], vec![], vec![], vec![]);
        let mut x = 0.0f32;
        while x < len {
            // (apex, slowest, brake point)
            let (v, b) = [(500.0f32, 80.0f32, 380.0f32), (1500.0, 150.0, 1420.0)]
                .iter()
                .find_map(|&(apex, slow, bp)| {
                    if x >= bp && x <= apex {
                        Some((250.0 - (250.0 - slow) * (x - bp) / (apex - bp), 1.0))
                    } else if x > apex && x < apex + 300.0 {
                        Some((slow + (250.0 - slow) * (x - apex) / 300.0, 0.0))
                    } else {
                        None
                    }
                })
                .unwrap_or((250.0, 0.0));
            d.push(x);
            s.push(v);
            br.push(b);
            gas.push(if b > 0.0 { 0.0 } else if v >= 249.0 { 1.0 } else { 0.8 });
            x += 2.0;
        }
        (list, Trace { d, speed_kmh: s, brake: br, gas, len_m: len })
    }

    #[test]
    fn corners_get_brake_points_and_min_speeds() {
        let (list, tr) = fixture();
        let cs = read_corners(&list, &tr);
        assert_eq!(cs.len(), 2);
        assert_eq!(cs[0].min_kmh, 80.0);
        assert_eq!(cs[0].entry_kmh, 250.0);
        assert_eq!(cs[0].brake_m, Some(120.0));
        assert!(cs[0].heavy);
        assert_eq!(cs[1].min_kmh, 150.0);
        assert_eq!(cs[1].brake_m, Some(80.0));
        assert!(cs[1].heavy);
        assert_eq!(hardest(&cs), vec![1, 2]);
    }

    #[test]
    fn character_from_the_trace() {
        let (list, tr) = fixture();
        let mut b = Brief { source: "ai", ..Default::default() };
        fill(&mut b, &tr, read_corners(&list, &tr));
        assert_eq!(b.length_m, 2000.0);
        assert_eq!(b.top_kmh, 250.0);
        assert_eq!(b.heavy_stops, 2);
        assert!(b.flat.is_some_and(|f| f > 0.3 && f < 0.9), "{:?}", b.flat);
    }

    #[test]
    fn engineer_short_and_long_and_quiet() {
        let (list, tr) = fixture();
        let mut b = Brief { source: "ai", ..Default::default() };
        fill(&mut b, &tr, read_corners(&list, &tr));
        assert!(say(&b, Chattiness::Minimal).is_none());
        let short = say(&b, Chattiness::Normal).unwrap();
        assert!(short.speech.starts_with("New track brief. two kilometres, two corners, two heavy stops"), "{}", short.speech);
        assert!(short.speech.contains("Time goes at turn one and turn two."), "{}", short.speech);
        assert!(!short.speech.contains("brake about"));
        let long = say(&b, Chattiness::Chatty).unwrap();
        assert!(long.speech.contains("Turn one: brake about one hundred twenty metres before the apex, down to eighty."), "{}", long.speech);
        b.source = "sim";
        assert!(say(&b, Chattiness::Normal).unwrap().speech.contains("simulated lap"));
        b.source = "";
        assert!(say(&b, Chattiness::Chatty).is_none());
    }

    // ------------------------------------------------ a fixture combo in a database

    struct Tmp(std::path::PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn db() -> (Tmp, Connection) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("laptrace-trackbrief-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        let conn = store::open(&dir.join("t.db")).unwrap();
        (Tmp(dir), conn)
    }

    /// A circular 1 km lap of samples, with a stop to 60 km/h halfway.
    fn lap_blob() -> Vec<u8> {
        let n = 500;
        let r = 1000.0 / (2.0 * std::f32::consts::PI);
        let samples: Vec<recorder::Sample> = (0..n)
            .map(|i| {
                let p = i as f32 / n as f32;
                let a = p * 2.0 * std::f32::consts::PI;
                let (v, br) = if (0.4..0.5).contains(&p) { (200.0 - 1400.0 * (p - 0.4), 1.0) } else if (0.5..0.6).contains(&p) { (60.0 + 1400.0 * (p - 0.5), 0.0) } else { (200.0, 0.0) };
                recorder::Sample {
                    t_ms: i as f32 * 36.0,
                    pos: p,
                    speed_kmh: v,
                    gas: if br > 0.0 { 0.0 } else { 1.0 },
                    brake: br,
                    steer: 0.0,
                    gear: 3.0,
                    rpm: 6000.0,
                    x: r * a.cos(),
                    y: 0.0,
                    z: r * a.sin(),
                    tyres_out: 0.0,
                }
            })
            .collect();
        recorder::encode_samples(&samples)
    }

    fn insert(conn: &Connection, source: &str, car: &str) {
        conn.execute(
            "INSERT INTO laps (game, track, layout, car, driver, lap_number, lap_ms, sector_ms, valid, kind, track_length_m, sample_count, recorded_at, samples, source)
             VALUES ('acc', 'fixture', '', ?1, 'x', 1, 70000, '[]', 1, 'timed', 1000.0, 500, 1, ?2, ?3)",
            params![car, lap_blob(), source],
        )
        .unwrap();
    }

    #[test]
    fn ai_lap_brief_for_a_new_combo() {
        let (_d, conn) = db();
        insert(&conn, "ai", "gt3");
        let b = build(&conn, std::path::Path::new("/nonexistent"), "acc", "fixture", "", "gt3").unwrap();
        assert_eq!(b.source, "ai");
        assert!(!b.has_laps);
        assert!(b.other_car.is_none());
        assert!(b.from.starts_with("AI lap in this car"), "{}", b.from);
        assert_eq!(b.length_m, 1000.0);
        assert!(!b.corners.is_empty());
        assert!(b.corners.iter().any(|c| c.min_kmh <= 65.0 && c.brake_m.is_some()), "{:?}", b.corners);
    }

    #[test]
    fn sim_lap_brief_when_no_ai_lap() {
        let (_d, conn) = db();
        // Another car drove the track: its line is simulated on, labelled as the sim lap.
        insert(&conn, "player", "other_car");
        let b = build(&conn, std::path::Path::new("/nonexistent"), "acc", "fixture", "", "gt3").unwrap();
        assert_eq!(b.source, "sim");
        assert!(!b.has_laps);
        assert!(b.from.starts_with("Simulated lap, not an AI lap"), "{}", b.from);
        assert!(b.from.contains("generic"), "{}", b.from);
        assert!(b.ref_ms.is_some_and(|ms| ms > 0));
        assert!(b.length_m > 900.0 && b.length_m < 1100.0, "{}", b.length_m);
    }

    #[test]
    fn hidden_once_the_combo_has_laps() {
        let (_d, conn) = db();
        insert(&conn, "ai", "gt3");
        insert(&conn, "player", "gt3");
        let b = build(&conn, std::path::Path::new("/nonexistent"), "acc", "fixture", "", "gt3").unwrap();
        assert!(b.has_laps);
        assert_eq!(b.source, "ai"); // still built: the track page links to it
    }

    #[test]
    fn nothing_to_build_from() {
        let (_d, conn) = db();
        let b = build(&conn, std::path::Path::new("/nonexistent"), "evo", "nowhere", "", "gt3").unwrap();
        assert_eq!(b.source, "");
        assert!(b.missing.is_some());
        assert!(say(&b, Chattiness::Chatty).is_none());
    }
}
