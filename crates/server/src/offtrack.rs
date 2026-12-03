//! Off-track and incident heatmap per track (#239).
//!
//! Every incident on every lap of a track (one car or all), placed on the map
//! and counted per corner, for the "Incidents" page:
//!
//! - **off**: beyond track limits. The detection is limits.rs's (#69/#81):
//!   the stored `off` events, else rebuilt from the samples' tyres-out count.
//!   AC EVO publishes no tyres-out count, so its stored events are only where
//!   the game's lap-invalid flag went down. For EVO the car's distance past
//!   the edge is measured too, from the game's own track widths
//!   (`layout_<layout>.trackcontrolpoints` in content.kspkg, read-only, the
//!   reading checked in ml/laptrace_ml/edges.py, #201): the centre of the car
//!   more than `OFF_EDGE_M` past an edge is an excursion.
//! - **lock** / **spin**: lockups.rs's per-wheel events from the laps'
//!   `events` column (#52). One per wheel there; here one per moment
//!   (wheels of the same kind within `SAME_MOMENT` of the lap are merged).
//! - **slow**: a spin, a stop or a big moment. The samples carry no yaw, so a
//!   spin shows as speed: under `SLOW_SHARE` of the combo's best lap at the
//!   same place for at least `SLOW_MIN_MS`.
//!
//! Corners are the track's shared list (corners.rs), assigned the way the
//! engineer does: a lock-up to the corner it brakes into, wheelspin to the one
//! it powers out of, the rest to the nearest apex.
//!
//! The server sends every lap with its class fields and session key; the page
//! filters (pit/out and RL laps off by default, as lapsfilter.ts, #224/#228;
//! session; date) and counts on its side, so a filter change needs no reload.

use crate::edges;
use crate::evocontent;
use crate::evolaunch::pb;
use crate::limits;
use crate::lockups::{self, Kind, WheelEvent};
use crate::recorder;
use crate::sessions;
use crate::store;
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Car centre this far past the painted edge: all four wheels out (half a car
/// is ~0.9 m) plus slack for the widths being linear between control points
/// ~75 m apart. The game's widths put the player's valid laps at most 0.67 m past
/// (edges.py); at 1.0 m one valid Kyalami lap still showed a 0.3 s "off".
pub const OFF_EDGE_M: f32 = 1.3;
/// Edge excursions starting this close in the lap are one moment (a crash:
/// off, back across the road, off again).
const EDGE_SAME_MOMENT: f32 = 0.01;
/// Back inside this long ends an excursion (longer than limits.rs's 250 ms: a
/// car rejoining across a kerb is still the same moment).
const EDGE_GAP_MS: i32 = 1_000;
/// Slower than this, being past the edge does not start an excursion (the pit
/// box, the grid, a car stopped after a spin).
const EDGE_MIN_KMH: f32 = 20.0;
/// Shorter excursions past the edge are noise between control points.
const EDGE_MIN_MS: i32 = 100;
/// Farther than this from the line: the pit lane or a crash, not an edge reading.
const EDGE_MAX_OFF_M: f32 = 40.0;
/// Under this share of the best lap's speed at the same place: a moment.
pub const SLOW_SHARE: f32 = 0.6;
/// ... for at least this long.
pub const SLOW_MIN_MS: i32 = 500;
/// Only where the best lap is faster than this (hairpins are slow anyway).
const SLOW_REF_MIN_KMH: f32 = 60.0;
/// Speed bins of the best lap.
const BINS: usize = 500;
/// Wheel events of one kind this close in the lap are one moment.
const SAME_MOMENT: f32 = 0.003;
/// Points sent for drawing the line and edges.
const DRAW_POINTS: usize = 900;

// ---------------------------------------------------------------- EVO edges

/// The ideal line with the distance to each edge at every point.
#[derive(Clone, Debug)]
pub struct EdgeLine {
    pub center: Vec<[f32; 2]>,
    /// Driver's left unit normal at each point.
    pub normal: Vec<[f32; 2]>,
    pub left_w: Vec<f32>,
    pub right_w: Vec<f32>,
}

/// One `.trackcontrolpoints` point: world (x, z) and the widths to the left
/// (field 3) and right (field 5) edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlPoint {
    pub x: f32,
    pub z: f32,
    pub left: f32,
    pub right: f32,
}

fn num(v: &pb::Val) -> Option<f32> {
    match v {
        pb::Val::I32(b) => Some(f32::from_le_bytes(*b)),
        pb::Val::I64(b) => Some(f64::from_le_bytes(*b) as f32),
        pb::Val::Varint(n) => Some(*n as f32),
        pb::Val::Len(_) => None,
    }
}

fn field(f: &[pb::Field], n: u32) -> Option<&pb::Val> {
    f.iter().find(|x| x.num == n).map(|x| &x.val)
}

/// A `.trackcontrolpoints` file: `{1: [point {1: position, 2: direction, 3: left, 5: right, ...}]}`.
pub fn parse_control_points(raw: &[u8]) -> Vec<ControlPoint> {
    let Some(top) = pb::parse(raw) else { return Vec::new() };
    let mut out = Vec::new();
    for f in top.iter().filter(|f| f.num == 1) {
        let pb::Val::Len(b) = &f.val else { continue };
        let Some(p) = pb::parse(b) else { continue };
        let Some(pb::Val::Len(pos)) = field(&p, 1) else { continue };
        let Some(v) = pb::parse(pos) else { continue };
        let c = |n| field(&v, n).and_then(num).unwrap_or(0.0);
        let w = |n| field(&p, n).and_then(num).unwrap_or(0.0);
        let cp = ControlPoint { x: c(1), z: c(3), left: w(3), right: w(5) };
        if [cp.x, cp.z, cp.left, cp.right].iter().all(|v| v.is_finite()) {
            out.push(cp);
        }
    }
    out
}

/// The edges along `line` from the control points' widths, linear between
/// points (as edges.py).
pub fn edge_line(line: &[[f32; 2]], cps: &[ControlPoint]) -> Option<EdgeLine> {
    let n = line.len();
    if n < 20 || cps.len() < 4 {
        return None;
    }
    let at = |i: isize| line[i.rem_euclid(n as isize) as usize];
    let normal: Vec<[f32; 2]> = (0..n as isize)
        .map(|i| {
            let (a, b) = (at(i - 1), at(i + 1));
            let (fx, fz) = (b[0] - a[0], b[1] - a[1]);
            let l = (fx * fx + fz * fz).sqrt().max(1e-6);
            [fz / l, -fx / l] // driver's left in AC/EVO's left-handed world
        })
        .collect();
    let mut idx: Vec<(usize, f32, f32)> = cps
        .iter()
        .map(|c| {
            let i = (0..n).min_by(|&a, &b| d2(line[a], c.x, c.z).total_cmp(&d2(line[b], c.x, c.z))).unwrap_or(0);
            (i, c.left, c.right)
        })
        .collect();
    idx.sort_by_key(|p| p.0);
    idx.dedup_by_key(|p| p.0);
    let mut left_w = vec![0.0; n];
    let mut right_w = vec![0.0; n];
    for k in 0..idx.len() {
        let (i0, l0, r0) = idx[k];
        let (i1, l1, r1) = idx[(k + 1) % idx.len()];
        let span = if i1 > i0 { i1 - i0 } else { i1 + n - i0 };
        for s in 0..span.max(1) {
            let t = s as f32 / span.max(1) as f32;
            let j = (i0 + s) % n;
            left_w[j] = l0 + (l1 - l0) * t;
            right_w[j] = r0 + (r1 - r0) * t;
        }
    }
    Some(EdgeLine { center: line.to_vec(), normal, left_w, right_w })
}

fn d2(p: [f32; 2], x: f32, z: f32) -> f32 {
    (p[0] - x).powi(2) + (p[1] - z).powi(2)
}

impl EdgeLine {
    /// How far (x, z) is past the nearer edge (negative = inside), and the line
    /// index it was placed at. `hint` = the previous sample's index.
    pub fn past_edge(&self, x: f32, z: f32, hint: Option<usize>) -> Option<(f32, usize)> {
        let n = self.center.len();
        let i = match hint {
            Some(h) => (-60isize..=60).map(|k| (h as isize + k).rem_euclid(n as isize) as usize).min_by(|&a, &b| d2(self.center[a], x, z).total_cmp(&d2(self.center[b], x, z)))?,
            None => (0..n).min_by(|&a, &b| d2(self.center[a], x, z).total_cmp(&d2(self.center[b], x, z)))?,
        };
        let c = self.center[i];
        if d2(c, x, z) > EDGE_MAX_OFF_M * EDGE_MAX_OFF_M {
            return None;
        }
        let s = (x - c[0]) * self.normal[i][0] + (z - c[1]) * self.normal[i][1];
        let past = if s >= 0.0 { s - self.left_w[i] } else { -s - self.right_w[i] };
        Some((past, i))
    }

    /// Left and right edge points, for drawing.
    pub fn sides(&self) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
        let side = |sign: f32, w: &[f32]| -> Vec<[f32; 2]> {
            self.center.iter().zip(&self.normal).zip(w).map(|((c, nm), w)| [c[0] + sign * nm[0] * w, c[1] + sign * nm[1] * w]).collect()
        };
        (side(1.0, &self.left_w), side(-1.0, &self.right_w))
    }
}

type EdgeKey = (String, String);
static EVO_EDGES: Mutex<Option<HashMap<EdgeKey, Option<Arc<EdgeLine>>>>> = Mutex::new(None);

/// EVO's edges for a track/layout from content.kspkg (read-only), cached for
/// the server's life; None when the package or the files are missing.
fn evo_edges(db_path: &Path, track: &str, layout: &str) -> Option<Arc<EdgeLine>> {
    let key = (track.to_string(), layout.to_string());
    if let Some(hit) = EVO_EDGES.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&key)) {
        return hit.clone();
    }
    let built = (|| {
        let line = crate::idealline::get(Path::new(""), db_path, "evo", track, layout).ok()?;
        let pkg_path = crate::evomods::Paths::from_env().install.join("content.kspkg");
        let pkg = evocontent::Package::open(&pkg_path).ok()?;
        let folder = crate::idealline::evo_folder(&evocontent::load(db_path), track);
        let file = crate::idealline::evo_file(pkg.entries().map(|e| e.path.as_str()), &folder, layout)?;
        let cp_file = file.replace(".ideal_line.aisplinedata", ".trackcontrolpoints");
        let cps = parse_control_points(&pkg.read(&cp_file)?);
        edge_line(&line.points, &cps).map(Arc::new)
    })();
    if built.is_none() {
        eprintln!("laptrace-server: incidents: no EVO track widths for {track} {layout}");
    }
    EVO_EDGES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(key, built.clone());
    built
}

// ---------------------------------------------------------------- detection

/// One incident on one lap.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Incident {
    pub lap_id: i64,
    /// "off", "lock", "spin" or "slow".
    pub kind: &'static str,
    pub pos: f32,
    pub x: f32,
    pub z: f32,
    pub speed_kmh: f32,
    pub duration_ms: u32,
    /// off: wheels out (0 = the game's flag, 4 for an edge reading);
    /// lock/spin: the wheels as a bit set (1 FL, 2 FR, 4 RL, 8 RR).
    pub wheel: u8,
    /// off from the edges: how far past it the car's centre went, metres.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub past_m: Option<f32>,
    /// off: "tyres" (tyres-out count), "edge" (EVO track widths) or "game" (the
    /// game's invalid flag); lock/spin: "wheels"; slow: "speed".
    pub how: &'static str,
    pub corner: Option<u32>,
}

fn col<'a>(cols: &'a [Vec<f32>], name: &str) -> &'a [f32] {
    recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i)).map(|v| v.as_slice()).unwrap_or(&[])
}

/// Excursions past the edges (the car's centre more than `OFF_EDGE_M` out),
/// each with how far past the edge it went at its deepest.
pub fn edge_offs(cols: &[Vec<f32>], e: &EdgeLine) -> Vec<(WheelEvent, f32)> {
    let (t, pos, speed, xs, zs) = (col(cols, "t_ms"), col(cols, "pos"), col(cols, "speed_kmh"), col(cols, "x"), col(cols, "z"));
    let n = t.len().min(pos.len()).min(speed.len()).min(xs.len()).min(zs.len());
    let mut out = Vec::new();
    // (start index, last t out, deepest)
    let mut open: Option<(usize, i32, f32)> = None;
    let mut hint = None;
    let close = |(s, last, deep): (usize, i32, f32), out: &mut Vec<(WheelEvent, f32)>| {
        let dur = last - t[s] as i32;
        if dur >= EDGE_MIN_MS {
            out.push((WheelEvent { pos: pos[s], wheel: 4, kind: Kind::Off, speed_kmh: speed[s], duration_ms: dur as u32, x: xs[s], z: zs[s] }, deep));
        }
    };
    for i in 0..n {
        if xs[i] == 0.0 && zs[i] == 0.0 {
            continue;
        }
        let ti = t[i] as i32;
        if open.is_some_and(|o| ti < o.1) {
            // The timer went back (the line): the excursion stays with this lap's end.
            close(open.take().unwrap(), &mut out);
        }
        let Some((past, at)) = e.past_edge(xs[i], zs[i], hint) else {
            hint = None;
            continue;
        };
        hint = Some(at);
        if past > OFF_EDGE_M {
            match &mut open {
                Some(o) => {
                    o.1 = ti;
                    o.2 = o.2.max(past);
                }
                None if speed[i] >= EDGE_MIN_KMH => open = Some((i, ti, past)),
                None => {}
            }
        } else if let Some(o) = open.filter(|o| ti - o.1 > EDGE_GAP_MS) {
            close(o, &mut out);
            open = None;
        }
    }
    if let Some(o) = open {
        close(o, &mut out);
    }
    let mut merged: Vec<(WheelEvent, f32)> = Vec::new();
    for (ev, deep) in out {
        match merged.last_mut() {
            Some((m, d)) if ev.pos >= m.pos && ev.pos - m.pos < EDGE_SAME_MOMENT => {
                m.duration_ms += ev.duration_ms;
                *d = d.max(deep);
            }
            _ => merged.push((ev, deep)),
        }
    }
    merged
}

/// Mean speed of a lap per lap-position bin (gaps filled from the neighbours).
pub fn speed_profile(pos: &[f32], speed: &[f32]) -> Vec<f32> {
    let mut sum = vec![0f32; BINS];
    let mut cnt = vec![0u32; BINS];
    for (&p, &s) in pos.iter().zip(speed) {
        if (0.0..1.0).contains(&p) {
            let b = ((p * BINS as f32) as usize).min(BINS - 1);
            sum[b] += s;
            cnt[b] += 1;
        }
    }
    let mut out: Vec<f32> = sum.iter().zip(&cnt).map(|(s, &c)| if c > 0 { s / c as f32 } else { f32::NAN }).collect();
    if out.iter().all(|v| v.is_nan()) {
        return Vec::new();
    }
    for _ in 0..BINS {
        let mut changed = false;
        for b in 0..BINS {
            if out[b].is_nan() {
                let (l, r) = (out[(b + BINS - 1) % BINS], out[(b + 1) % BINS]);
                let v = if !l.is_nan() { l } else { r };
                if !v.is_nan() {
                    out[b] = v;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    out
}

/// Spins, stops and big moments: under `SLOW_SHARE` of the best lap's speed
/// at the same place for `SLOW_MIN_MS` or more.
pub fn slow_moments(cols: &[Vec<f32>], profile: &[f32]) -> Vec<WheelEvent> {
    if profile.len() != BINS {
        return Vec::new();
    }
    let (t, pos, speed, xs, zs) = (col(cols, "t_ms"), col(cols, "pos"), col(cols, "speed_kmh"), col(cols, "x"), col(cols, "z"));
    let n = t.len().min(pos.len()).min(speed.len()).min(xs.len()).min(zs.len());
    let mut out = Vec::new();
    let mut open: Option<(usize, i32)> = None;
    let close = |o: (usize, i32), out: &mut Vec<WheelEvent>| {
        let dur = o.1 - t[o.0] as i32;
        if dur >= SLOW_MIN_MS {
            out.push(WheelEvent { pos: pos[o.0], wheel: 0, kind: Kind::Off, speed_kmh: speed[o.0], duration_ms: dur as u32, x: xs[o.0], z: zs[o.0] });
        }
    };
    let mut last_t: Option<i32> = None;
    for i in 0..n {
        let ti = t[i] as i32;
        if last_t.is_some_and(|l| ti < l) {
            if let Some(o) = open.take() {
                close(o, &mut out);
            }
        }
        last_t = Some(ti);
        let p = pos[i];
        // Not at the line: the start, the finish and the timer's edges are messy.
        let slow = (0.01..0.99).contains(&p) && {
            let r = profile[((p * BINS as f32) as usize).min(BINS - 1)];
            r > SLOW_REF_MIN_KMH && speed[i] < SLOW_SHARE * r
        };
        if slow {
            match &mut open {
                Some(o) => o.1 = ti,
                None => open = Some((i, ti)),
            }
        } else if let Some(o) = open.filter(|o| ti - o.1 > 300) {
            close(o, &mut out);
            open = None;
        }
    }
    if let Some(o) = open {
        close(o, &mut out);
    }
    out
}

/// Lock-ups or wheelspin of several wheels at one moment as one incident.
pub fn merge_wheels(events: &[WheelEvent], kind: Kind) -> Vec<(WheelEvent, u8)> {
    let mut evs: Vec<&WheelEvent> = events.iter().filter(|e| e.kind == kind).collect();
    evs.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    let mut out: Vec<(WheelEvent, u8)> = Vec::new();
    for e in evs {
        let bit = 1u8 << (e.wheel.min(3));
        match out.last_mut() {
            Some((first, mask)) if e.pos - first.pos <= SAME_MOMENT => {
                *mask |= bit;
                first.duration_ms = first.duration_ms.max(e.duration_ms);
            }
            _ => out.push((e.clone(), bit)),
        }
    }
    out
}

/// On a lap through the pits, this close to the line the car is in the pit
/// lane, which runs beside the road: past the edge without leaving the track.
const PIT_LANE_POS: f32 = 0.03;

/// All of one lap's incidents. `pit`: the lap went through the pit lane (or is
/// an out lap), so edge readings near the line are the pit lane.
pub fn lap_incidents(lap_id: i64, cols: &[Vec<f32>], stored: Option<&[WheelEvent]>, edges: Option<&EdgeLine>, profile: &[f32], apexes: &[f32], pit: bool) -> Vec<Incident> {
    let mut out = Vec::new();
    let mk = |kind: &'static str, how: &'static str, e: &WheelEvent, wheel: u8, past_m: Option<f32>, corner: Option<u32>| Incident {
        lap_id,
        kind,
        pos: e.pos,
        x: e.x,
        z: e.z,
        speed_kmh: e.speed_kmh,
        duration_ms: e.duration_ms,
        wheel,
        past_m: past_m.map(|p| (p * 10.0).round() / 10.0),
        how,
        corner,
    };
    let near = |p: f32| limits::nearest_corner(apexes, p);
    // Track limits: limits.rs's detection, plus the EVO edges.
    let offs = limits::lap_offs(stored, cols);
    let mut edge = edges.map(|e| edge_offs(cols, e)).unwrap_or_default();
    if pit {
        edge.retain(|(e, _)| (PIT_LANE_POS..1.0 - PIT_LANE_POS).contains(&e.pos));
    }
    for (e, past) in &edge {
        out.push(mk("off", "edge", e, 4, Some(*past), near(e.pos)));
    }
    for e in &offs {
        if e.wheel == 0 {
            // The game's flag: standing in the pits is not an excursion, and one
            // already measured from the edges is not counted twice.
            if e.speed_kmh < 10.0 || edge.iter().any(|(x, _)| (x.pos - e.pos).abs() < 0.01) {
                continue;
            }
            out.push(mk("off", "game", e, 0, None, near(e.pos)));
        } else {
            out.push(mk("off", "tyres", e, e.wheel, None, near(e.pos)));
        }
    }
    let wheels = stored.unwrap_or_default();
    for (kind, name) in [(Kind::Lock, "lock"), (Kind::Spin, "spin")] {
        for (e, mask) in merge_wheels(wheels, kind) {
            let c = lockups::corner_of(apexes, &e).or_else(|| near(e.pos));
            out.push(mk(name, "wheels", &e, mask, None, c));
        }
    }
    for e in slow_moments(cols, profile) {
        out.push(mk("slow", "speed", &e, 0, None, near(e.pos)));
    }
    out.sort_by(|a, b| a.pos.total_cmp(&b.pos));
    out
}

// ---------------------------------------------------------------- report

/// One lap, with what the page's filters need.
#[derive(Clone, Debug, Serialize)]
pub struct LapInfo {
    pub id: i64,
    pub car: String,
    /// Key of its session (sessions.rs: the session's first lap id); none for RL laps.
    pub session: Option<i64>,
    pub recorded_at: i64,
    pub lap_ms: i32,
    pub kind: String,
    pub valid: bool,
    pub invalid_reason: Option<String>,
    pub source: String,
    pub tag: Option<String>,
    pub driver: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Corner {
    pub n: u32,
    pub apex: f32,
    pub dir: &'static str,
    /// Apex on the drawn line.
    pub x: f32,
    pub z: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub game: String,
    pub track: String,
    pub layout: String,
    /// "" = every car.
    pub car: String,
    /// Cars driven here, most laps first: (car, laps).
    pub cars: Vec<(String, usize)>,
    /// Fastest valid timed lap: the line drawn, and the speeds "slow" is measured against.
    pub ref_lap_id: Option<i64>,
    /// The drawn line (the reference lap), world (x, z).
    pub line: Vec<[f32; 2]>,
    /// Track edges for drawing, when the game's are known.
    pub left: Vec<[f32; 2]>,
    pub right: Vec<[f32; 2]>,
    /// "ai" (AC's fast_lane.ai), "evo" (EVO's track widths) or "".
    pub edges: &'static str,
    pub corners: Vec<Corner>,
    pub laps: Vec<LapInfo>,
    pub incidents: Vec<Incident>,
}

fn thin(v: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let step = v.len().div_ceil(DRAW_POINTS).max(1);
    v.iter().step_by(step).map(|p| [(p[0] * 10.0).round() / 10.0, (p[1] * 10.0).round() / 10.0]).collect()
}

struct Row {
    info: LapInfo,
    blob: Vec<u8>,
    events: Option<Vec<WheelEvent>>,
}

fn rows(conn: &Connection, game: &str, track: &str, layout: &str) -> rusqlite::Result<Vec<Row>> {
    // The player's laps and the RL driver's (ghost) laps; other drivers' laps
    // (AI, remote, imports) are not yours. Excluded sessions are left out (#90).
    let mut stmt = conn.prepare(
        "SELECT id, car, recorded_at, lap_ms, kind, valid, invalid_reason, source, tag, driver, samples, events
           FROM laps WHERE game = ?1 AND track = ?2 AND layout = ?3 AND source IN ('player', 'ghost') AND excluded = 0
          ORDER BY recorded_at, id",
    )?;
    let r = stmt.query_map(rusqlite::params![game, track, layout], |r| {
        let ev: Option<String> = r.get(11)?;
        Ok(Row {
            info: LapInfo {
                id: r.get(0)?,
                car: r.get(1)?,
                session: None,
                recorded_at: r.get(2)?,
                lap_ms: r.get(3)?,
                kind: r.get(4)?,
                valid: r.get(5)?,
                invalid_reason: r.get(6)?,
                source: r.get(7)?,
                tag: r.get(8)?,
                driver: r.get(9)?,
            },
            blob: r.get(10)?,
            events: ev.and_then(|j| serde_json::from_str(&j).ok()),
        })
    })?;
    r.collect()
}

#[derive(Deserialize)]
pub struct ReportQuery {
    #[serde(default)]
    pub game: String,
    pub track: String,
    #[serde(default)]
    pub layout: String,
    /// Empty = the car with the most laps; "*" = every car.
    #[serde(default)]
    pub car: String,
}

pub fn report(conn: &Connection, ac_root: &Path, db_path: &Path, q: &ReportQuery) -> rusqlite::Result<Option<Report>> {
    let all = rows(conn, &q.game, &q.track, &q.layout)?;
    if all.is_empty() {
        return Ok(None);
    }
    let mut cars: Vec<(String, usize)> = Vec::new();
    for r in &all {
        match cars.iter_mut().find(|c| c.0 == r.info.car) {
            Some(c) => c.1 += 1,
            None => cars.push((r.info.car.clone(), 1)),
        }
    }
    cars.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let car = match q.car.as_str() {
        "" => cars[0].0.clone(),
        "*" => String::new(),
        c => c.to_string(),
    };
    let mut laps: Vec<Row> = all.into_iter().filter(|r| car.is_empty() || r.info.car == car).collect();
    // Session keys as the sessions pages have them.
    let player = store::player_laps(conn)?;
    let mut key_of: HashMap<i64, i64> = HashMap::new();
    for s in sessions::group_sessions(&player, sessions::SESSION_GAP_MS) {
        for l in &s {
            key_of.insert(l.id, s[0].id);
        }
    }
    for r in &mut laps {
        r.info.session = key_of.get(&r.info.id).copied();
    }
    // Reference: the fastest valid timed lap of the player (else of anyone here).
    let pick = |player_only: bool| {
        laps.iter()
            .filter(|r| r.info.valid && r.info.kind == "timed" && (!player_only || r.info.source == "player"))
            .min_by_key(|r| r.info.lap_ms)
            .or_else(|| laps.iter().filter(|r| r.info.kind == "timed").min_by_key(|r| r.info.lap_ms))
    };
    let reference = pick(true).or_else(|| pick(false));
    let ref_lap_id = reference.map(|r| r.info.id);
    let ref_cols = reference.map(|r| recorder::decode_columns(&r.blob)).unwrap_or_default();
    let profile = if reference.is_some_and(|r| r.info.valid) { speed_profile(col(&ref_cols, "pos"), col(&ref_cols, "speed_kmh")) } else { Vec::new() };
    let line: Vec<[f32; 2]> = col(&ref_cols, "x").iter().zip(col(&ref_cols, "z")).filter(|(x, z)| **x != 0.0 || **z != 0.0).map(|(x, z)| [*x, *z]).collect();

    let corner_list = crate::corners::for_track(conn, &q.game, &q.track, &q.layout);
    let apexes = corner_list.apexes();
    let rpos = col(&ref_cols, "pos");
    let at = |p: f32| {
        let i = rpos.iter().enumerate().min_by(|a, b| (a.1 - p).abs().total_cmp(&(b.1 - p).abs())).map_or(0, |(i, _)| i);
        (col(&ref_cols, "x").get(i).copied().unwrap_or(0.0), col(&ref_cols, "z").get(i).copied().unwrap_or(0.0))
    };
    let corners = corner_list.corners.iter().map(|c| {
        let (x, z) = at(c.apex);
        Corner { n: c.n, apex: c.apex, dir: c.dir, x, z }
    }).collect();

    let evo = if q.game == "evo" { evo_edges(db_path, &q.track, &q.layout) } else { None };
    let (mut left, mut right, mut kind) = (Vec::new(), Vec::new(), "");
    if let Some(e) = &evo {
        let (l, r) = e.sides();
        (left, right, kind) = (thin(&l), thin(&r), "evo");
    } else if q.game.is_empty() || q.game == "ac" {
        if let Some(e) = edges::find(ac_root, &q.track, &q.layout).and_then(|p| std::fs::read(p).ok()).and_then(|b| edges::parse(&b)) {
            (left, right, kind) = (thin(&e.left), thin(&e.right), "ai");
        }
    }

    let mut incidents = Vec::new();
    for r in &laps {
        let cols = recorder::decode_columns(&r.blob);
        let i = &r.info;
        let pit = i.kind != "timed" || matches!(i.invalid_reason.as_deref(), Some("pit") | Some("out lap"));
        incidents.extend(lap_incidents(i.id, &cols, r.events.as_deref(), evo.as_deref(), &profile, &apexes, pit));
    }
    Ok(Some(Report {
        game: q.game.clone(),
        track: q.track.clone(),
        layout: q.layout.clone(),
        car,
        cars,
        ref_lap_id,
        line: thin(&line),
        left,
        right,
        edges: kind,
        corners,
        laps: laps.into_iter().map(|r| r.info).collect(),
        incidents,
    }))
}

/// GET /api/incidents?game=&track=&layout=&car=: every incident on every lap of a track.
pub async fn json(State(app): State<Shared>, Query(q): Query<ReportQuery>) -> Result<Json<Report>, StatusCode> {
    let (root, db) = (app.ac_root.clone(), app.db_path.clone());
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        match report(&conn, &root, &db, &q) {
            Ok(Some(r)) => Ok(Json(r)),
            Ok(None) => Err(StatusCode::NOT_FOUND),
            Err(e) => {
                eprintln!("laptrace-server: incidents: {e}");
                Err(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use pb::{Field, Val};

    /// Columns in FIELDS order from per-sample (t, pos, speed, x, z, tyres_out).
    fn cols(rows: &[(f32, f32, f32, f32, f32, f32)]) -> Vec<Vec<f32>> {
        let mut c = vec![Vec::new(); recorder::FIELDS.len()];
        let ix = |n: &str| recorder::FIELDS.iter().position(|f| *f == n).unwrap();
        for &(t, p, s, x, z, out) in rows {
            c[ix("t_ms")].push(t);
            c[ix("pos")].push(p);
            c[ix("speed_kmh")].push(s);
            c[ix("x")].push(x);
            c[ix("z")].push(z);
            c[ix("tyres_out")].push(out);
            for n in ["gas", "brake", "steer", "gear", "rpm", "y"] {
                c[ix(n)].push(0.0);
            }
        }
        c
    }

    /// A straight 1000 m line along +x (driving +x, driver's left = (0, -1) i.e. -z), 6 m each side.
    fn straight() -> EdgeLine {
        let line: Vec<[f32; 2]> = (0..=500).map(|i| [i as f32 * 2.0, 0.0]).collect();
        let cps: Vec<ControlPoint> = (0..=10).map(|k| ControlPoint { x: k as f32 * 100.0, z: 0.0, left: 6.0, right: 6.0 }).collect();
        edge_line(&line, &cps).unwrap()
    }

    #[test]
    fn left_is_minus_z_when_driving_plus_x() {
        let e = straight();
        assert_eq!(e.normal[100], [0.0, -1.0]);
        let (l, r) = e.sides();
        assert_eq!(l[100], [200.0, -6.0]);
        assert_eq!(r[100], [200.0, 6.0]);
        let (past, _) = e.past_edge(200.0, -8.0, None).unwrap();
        assert!((past - 2.0).abs() < 1e-3, "{past}");
        let (past, _) = e.past_edge(200.0, 3.0, None).unwrap();
        assert!((past + 3.0).abs() < 1e-3, "{past}");
        assert!(e.past_edge(200.0, 60.0, None).is_none(), "the pit lane");
    }

    #[test]
    fn widths_are_interpolated_between_control_points() {
        let line: Vec<[f32; 2]> = (0..100).map(|i| [i as f32, 0.0]).collect();
        let cps = [
            ControlPoint { x: 0.0, z: 0.0, left: 4.0, right: 8.0 },
            ControlPoint { x: 50.0, z: 0.0, left: 8.0, right: 4.0 },
            ControlPoint { x: 70.0, z: 0.0, left: 8.0, right: 4.0 },
            ControlPoint { x: 90.0, z: 0.0, left: 4.0, right: 8.0 },
        ];
        let e = edge_line(&line, &cps).unwrap();
        assert!((e.left_w[25] - 6.0).abs() < 1e-3 && (e.right_w[25] - 6.0).abs() < 1e-3);
        assert_eq!(e.left_w[60], 8.0);
        // Wrapping from the last point back to the first.
        assert!((e.left_w[95] - 4.0).abs() < 1e-3);
    }

    #[test]
    fn control_points_parse() {
        let f = |n, v: f32| Field { num: n, val: Val::I32(v.to_le_bytes()) };
        let point = |x: f32, z: f32, l: f32, r: f32| Field {
            num: 1,
            val: Val::Len(pb::encode(&[Field { num: 1, val: Val::Len(pb::encode(&[f(1, x), f(2, 3.0), f(3, z)])) }, f(3, l), f(4, 0.9), f(5, r), f(7, 10000.0)])),
        };
        let raw = pb::encode(&[point(1.0, 2.0, 5.5, 6.5), point(3.0, 4.0, 7.0, 8.0)]);
        let cps = parse_control_points(&raw);
        assert_eq!(cps, vec![ControlPoint { x: 1.0, z: 2.0, left: 5.5, right: 6.5 }, ControlPoint { x: 3.0, z: 4.0, left: 7.0, right: 8.0 }]);
        assert!(parse_control_points(b"\xff\xff").is_empty());
    }

    #[test]
    fn an_excursion_past_the_edge_is_one_off_with_its_depth() {
        let e = straight();
        // 10 s at 36 m/s... simpler: one sample every 50 ms moving 1 m; 0.6 s 3 m past the left edge.
        let rows: Vec<_> = (0..400)
            .map(|i| {
                let x = i as f32;
                let z = if (100..112).contains(&i) { -9.0 } else if i == 106 { -9.5 } else { 0.0 };
                (i as f32 * 50.0, x / 1000.0, 120.0, x, z, 0.0)
            })
            .collect();
        let offs = edge_offs(&cols(&rows), &e);
        assert_eq!(offs.len(), 1, "{offs:?}");
        assert_eq!(offs[0].0.x, 100.0);
        assert_eq!(offs[0].0.duration_ms, 550);
        assert!((offs[0].1 - 3.0).abs() < 1e-3, "{}", offs[0].1);
        // Only 1.1 m past: inside the tolerance.
        let rows: Vec<_> = (0..400).map(|i| (i as f32 * 50.0, i as f32 / 1000.0, 120.0, i as f32, if (100..150).contains(&i) { -7.1 } else { 0.0 }, 0.0)).collect();
        assert!(edge_offs(&cols(&rows), &e).is_empty());
        // Parked 9 m out (the pit box): not an excursion.
        let rows: Vec<_> = (0..400).map(|i| (i as f32 * 50.0, 0.5, 0.0, 500.0, -15.0, 0.0)).collect();
        assert!(edge_offs(&cols(&rows), &e).is_empty());
        // Out, back for half a second over a kerb, out again: one excursion.
        let rows: Vec<_> = (0..400).map(|i| (i as f32 * 50.0, i as f32 / 1000.0, 120.0, i as f32, if (100..110).contains(&i) || (120..130).contains(&i) { -9.0 } else { 0.0 }, 0.0)).collect();
        assert_eq!(edge_offs(&cols(&rows), &e).len(), 1);
        // A crash: off, 2 s back on the road, off again 20 m on: one moment.
        let rows: Vec<_> = (0..400).map(|i| (i as f32 * 50.0, i as f32 / 10_000.0, 120.0, i as f32, if (100..110).contains(&i) || (150..160).contains(&i) { -9.0 } else { 0.0 }, 0.0)).collect();
        let offs = edge_offs(&cols(&rows), &e);
        assert_eq!(offs.len(), 1, "{offs:?}");
        assert_eq!(offs[0].0.duration_ms, 900);
    }

    #[test]
    fn a_spin_is_a_slow_moment() {
        let profile = vec![150.0; BINS];
        // 20 s lap; at 30 % the car drops to 20 km/h for 2 s.
        let rows: Vec<_> = (0..2000)
            .map(|i| {
                let t = i as f32 * 10.0;
                let p = i as f32 / 2000.0;
                let s = if (600..800).contains(&i) { 20.0 } else { 148.0 };
                (t, p, s, p * 1000.0, 0.0, 0.0)
            })
            .collect();
        let m = slow_moments(&cols(&rows), &profile);
        assert_eq!(m.len(), 1, "{m:?}");
        assert!((m[0].pos - 0.3).abs() < 1e-3 && m[0].duration_ms >= 1900);
        // A short lift (0.3 s) is not.
        let rows: Vec<_> = (0..2000).map(|i| (i as f32 * 10.0, i as f32 / 2000.0, if (600..630).contains(&i) { 20.0 } else { 148.0 }, 0.0, 0.0, 0.0)).collect();
        assert!(slow_moments(&cols(&rows), &profile).is_empty());
        // No reference: nothing.
        assert!(slow_moments(&cols(&rows), &[]).is_empty());
    }

    #[test]
    fn profile_fills_gaps() {
        let p = speed_profile(&[0.1, 0.5], &[100.0, 200.0]);
        assert_eq!(p.len(), BINS);
        assert_eq!(p[50], 100.0);
        assert_eq!(p[250], 200.0);
        assert!(p.iter().all(|v| v.is_finite()));
    }

    fn wev(pos: f32, wheel: u8, kind: Kind) -> WheelEvent {
        WheelEvent { pos, wheel, kind, speed_kmh: 120.0, duration_ms: 200, x: pos * 1000.0, z: 0.0 }
    }

    #[test]
    fn wheels_of_one_moment_merge() {
        let evs = [wev(0.200, 0, Kind::Lock), wev(0.201, 1, Kind::Lock), wev(0.5, 0, Kind::Lock), wev(0.2, 2, Kind::Spin)];
        let m = merge_wheels(&evs, Kind::Lock);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].1, 0b11, "FL + FR");
        assert_eq!(merge_wheels(&evs, Kind::Spin)[0].1, 0b100);
    }

    #[test]
    fn a_laps_incidents_by_kind_and_corner() {
        let apexes = [0.25, 0.75];
        let rows: Vec<_> = (0..1000)
            .map(|i| {
                let p = i as f32 / 1000.0;
                // Three wheels out around 0.7 (tyres-out count, as AC).
                (i as f32 * 20.0, p, 150.0, p * 1000.0, 0.0, if (700..720).contains(&i) { 3.0 } else { 0.0 })
            })
            .collect();
        let stored = vec![wev(0.20, 0, Kind::Lock), wev(0.201, 1, Kind::Lock), wev(0.30, 2, Kind::Spin)];
        let inc = lap_incidents(9, &cols(&rows), Some(&stored), None, &vec![150.0; BINS], &apexes, false);
        let kinds: Vec<(&str, Option<u32>)> = inc.iter().map(|i| (i.kind, i.corner)).collect();
        assert_eq!(kinds, vec![("lock", Some(1)), ("spin", Some(1)), ("off", Some(2))], "{inc:?}");
        assert_eq!(inc[2].how, "tyres");
        assert!(inc.iter().all(|i| i.lap_id == 9));
    }

    #[test]
    fn game_flags_in_the_pits_or_already_measured_are_dropped() {
        let e = straight();
        let rows: Vec<_> = (0..1000).map(|i| (i as f32 * 20.0, i as f32 / 1000.0, 120.0, i as f32, if (300..320).contains(&i) { 9.0 } else { 0.0 }, 0.0)).collect();
        let mut flag = wev(0.305, 0, Kind::Off);
        let mut parked = wev(0.996, 0, Kind::Off);
        parked.speed_kmh = 0.0;
        flag.speed_kmh = 100.0;
        let other = WheelEvent { pos: 0.6, speed_kmh: 90.0, ..wev(0.6, 0, Kind::Off) };
        let inc = lap_incidents(1, &cols(&rows), Some(&[flag.clone(), parked.clone(), other.clone()]), Some(&e), &[], &[0.3, 0.6], false);
        let hows: Vec<&str> = inc.iter().map(|i| i.how).collect();
        assert_eq!(hows, vec!["edge", "game"], "{inc:?}");
        assert_eq!(inc[0].past_m, Some(3.0));
        // In the pit lane beside the straight on a pit lap: not off track.
        let rows: Vec<_> = (0..1000).map(|i| (i as f32 * 20.0, i as f32 / 1000.0, 60.0, i as f32, if i < 20 { 14.0 } else { 0.0 }, 0.0)).collect();
        assert_eq!(lap_incidents(1, &cols(&rows), Some(&[]), Some(&e), &[], &[0.3], true).len(), 0);
        assert_eq!(lap_incidents(1, &cols(&rows), Some(&[]), Some(&e), &[], &[0.3], false).len(), 1);
    }
}
