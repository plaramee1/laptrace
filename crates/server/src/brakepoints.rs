//! Brake points per corner: where a lap goes on the brake (first above 10%),
//! in metres before the corner's apex and before turn-in, with the peak brake,
//! against the same corner of the reference lap (the best lap unless asked
//! otherwise): metres earlier or later, and the time lost or gained from there
//! to the next apex.
//!
//! Corners are the track's shared list (`corners`), so both laps are measured
//! to the same apex and the turn numbers match every other page. The practice
//! coach feeds the same measurement from the live stream (`Calls`).

use crate::corners::{self, TrackCorner};
use crate::engineer::{capitalize, say_diff, words, Chattiness};
use crate::practice::Say;
use crate::recorder;
use crate::reference::{self, RefLap};
use crate::store;
use crate::Shared;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock, RwLock};

/// On the brake above this (as trailbrake.rs and coach.ts).
const ON: f32 = 0.1;
/// Less than this at the peak is a brush, not braking for a corner (as trailbrake.rs).
const MIN_PEAK: f32 = 0.2;
/// Off the brake for less than this is the same braking (a pedal dip), metres.
const GAP_M: f32 = 10.0;
/// Steering past this share of the corner's peak is turn-in (as trailbrake.rs and coach.ts).
const TURN_IN: f32 = 0.3;

/// One corner's braking on one lap.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Index in the corner list.
    pub corner: usize,
    /// Sample just after the brake point, and how far between it and the one before (0..1).
    i: usize,
    f: f32,
    /// Lap distance of the brake point, metres.
    d: f32,
    pub to_apex_m: f32,
    /// None when the steering never says where turn-in is.
    pub to_turn_in_m: Option<f32>,
    /// 0..1
    pub peak: f32,
}

struct Run {
    i0: usize,
    end: usize,
    peak: f32,
    impulse: f32,
}

/// The lap's braking runs: above `ON`, short dips bridged, brushes left out. One
/// already under way at the first sample is dropped: where it started is unknown.
fn runs(d: &[f32], brake: &[f32]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for i in 0..d.len() {
        if brake[i] <= ON {
            continue;
        }
        let step = if i > 0 { d[i] - d[i - 1] } else { 0.0 };
        match out.last_mut() {
            Some(r) if r.end + 1 == i || d[i] - d[r.end] <= GAP_M => {
                r.end = i;
                r.peak = r.peak.max(brake[i]);
                r.impulse += brake[i] * step;
            }
            _ => out.push(Run { i0: i, end: i, peak: brake[i], impulse: brake[i] * step }),
        }
    }
    out.retain(|r| r.i0 > 0 && r.peak >= MIN_PEAK);
    out
}

/// Where a lap turns in after braking from `i0`: the first point steering past
/// `TURN_IN` of the peak, in the direction it steers most up to `to_d`.
fn turn_in(d: &[f32], steer: &[f32], i0: usize, to_d: f32) -> Option<f32> {
    let end = i0 + d[i0..].partition_point(|&x| x <= to_d);
    let s = steer.get(i0..end)?;
    let sgn = if s.iter().sum::<f32>() >= 0.0 { 1.0 } else { -1.0 };
    let peak = s.iter().map(|v| v * sgn).fold(0.0, f32::max);
    if peak < 0.02 {
        return None;
    }
    s.iter().position(|v| v * sgn >= TURN_IN * peak).map(|k| d[i0 + k])
}

/// The brake point of each corner a lap brakes for. `d` is the lap distance of
/// each sample in metres (non-decreasing), `brake` and `steer` as recorded.
///
/// A braking run belongs to the corner it leads into (`corners::braked_for`:
/// the corner entry, not the nearest apex), so braking through a flat-out kink
/// counts for the corner after it and braking into a long bend counts for it
/// however far its apex is. Several runs for one corner: the strongest.
pub fn find(list: &[TrackCorner], len_m: f32, d: &[f32], brake: &[f32], steer: &[f32]) -> Vec<Found> {
    let n = d.len().min(brake.len()).min(steer.len());
    let (d, brake, steer) = (&d[..n], &brake[..n], &steer[..n]);
    let mut best: Vec<Option<(f32, Found)>> = vec![None; list.len()];
    for r in runs(d, brake) {
        let i = r.i0;
        let (b0, b1) = (brake[i - 1], brake[i]);
        let f = if b1 > b0 { ((ON - b0) / (b1 - b0)).clamp(0.0, 1.0) } else { 1.0 };
        let at = d[i - 1] + (d[i] - d[i - 1]) * f;
        let Some((k, apex)) = corners::braked_for(list, len_m, at, d[r.end]) else { continue };
        if best[k].as_ref().is_some_and(|(imp, _)| *imp >= r.impulse) {
            continue;
        }
        // Steering up to a little past the apex, short of the next one.
        let next = list.get(k + 1).map_or(len_m, |c| c.apex * len_m);
        let ti = turn_in(d, steer, i, apex + ((next - apex) / 2.0).clamp(0.0, 30.0));
        best[k] = Some((
            r.impulse,
            Found { corner: k, i, f, d: at, to_apex_m: apex - at, to_turn_in_m: ti.map(|t| (t - at).max(0.0)), peak: r.peak },
        ));
    }
    best.into_iter().flatten().map(|(_, f)| f).collect()
}

// ---------------------------------------------------------------- a stored lap

struct Trace {
    d: Vec<f32>,
    x: Vec<f32>,
    z: Vec<f32>,
    time: RefLap,
    found: Vec<Found>,
}

impl Trace {
    fn new(list: &[TrackCorner], len_m: f32, id: i64, lap_ms: i32, cols: &[Vec<f32>]) -> Option<Trace> {
        let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i));
        let time = RefLap::new(id, lap_ms, col("pos")?, col("t_ms")?)?;
        let d: Vec<f32> = reference::unwrap_positions(col("pos")?).into_iter().map(|p| p * len_m).collect();
        let found = find(list, len_m, &d, col("brake")?, col("steer")?);
        Some(Trace { d, x: col("x")?.clone(), z: col("z")?.clone(), time, found })
    }

    /// Lap time (s) between two distances; None when the lap has no samples at the first.
    fn span_s(&self, from: f32, to: f32, len_m: f32) -> Option<f32> {
        (self.d.first().copied().unwrap_or(f32::MAX) <= from)
            .then(|| (self.time.time_at(to / len_m) - self.time.time_at(from / len_m)) / 1000.0)
    }

    fn point(&self, k: usize, len_m: f32) -> Option<Point> {
        let f = self.found.iter().find(|f| f.corner == k)?;
        let at = |v: &[f32]| v[f.i - 1] + (v[f.i] - v[f.i - 1]) * f.f;
        Some(Point { pos: (f.d / len_m).rem_euclid(1.0), x: at(&self.x), z: at(&self.z), to_apex_m: f.to_apex_m, to_turn_in_m: f.to_turn_in_m, peak: f.peak })
    }
}

/// One lap's brake point into one corner.
#[derive(Clone, Debug, Serialize)]
pub struct Point {
    /// Lap fraction and world position.
    pub pos: f32,
    pub x: f32,
    pub z: f32,
    /// Metres before the apex (negative = after it).
    pub to_apex_m: f32,
    /// Metres before this lap's turn-in.
    pub to_turn_in_m: Option<f32>,
    /// Peak brake, 0..1.
    pub peak: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub n: u32,
    pub apex: f32,
    /// None = no braking for this corner.
    #[serde(rename = "ref")]
    pub reference: Option<Point>,
    pub lap: Option<Point>,
    /// Metres the lap braked before the reference (negative = later).
    pub early_m: Option<f32>,
    /// Seconds lost (+) or gained (−) from the first of the two brake points to the next apex.
    pub loss_s: Option<f32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub lap_id: i64,
    pub ref_id: i64,
    /// The best lap of this car and track, when there is one.
    pub best_id: Option<i64>,
    pub rows: Vec<Row>,
}

fn rows(list: &[TrackCorner], len_m: f32, reference: &Trace, lap: &Trace) -> Vec<Row> {
    list.iter()
        .enumerate()
        .filter_map(|(k, c)| {
            let (r, l) = (reference.point(k, len_m), lap.point(k, len_m));
            let at = |t: &Trace| t.found.iter().find(|f| f.corner == k).map(|f| f.d);
            let from = match (at(reference), at(lap)) {
                (Some(a), Some(b)) => a.min(b),
                (a, b) => a.or(b)?,
            };
            // To the next apex, or the line after the last corner.
            let to = list.get(k + 1).map_or(len_m, |c| c.apex * len_m);
            let loss_s = lap.span_s(from, to, len_m).zip(reference.span_s(from, to, len_m)).map(|(l, r)| l - r);
            let early_m = r.as_ref().zip(l.as_ref()).map(|(r, l)| l.to_apex_m - r.to_apex_m);
            Some(Row { n: c.n, apex: c.apex, reference: r, lap: l, early_m, loss_s })
        })
        .collect()
}

/// Lap `id` against `ref_id` (the best lap of its car and track when None; itself when there is none).
fn report(conn: &Connection, id: i64, ref_id: Option<i64>) -> Result<Report, StatusCode> {
    let err = |_| StatusCode::INTERNAL_SERVER_ERROR;
    let (ctx, lap_ms, blob) = store::lap_with_context(conn, id).map_err(err)?.ok_or(StatusCode::NOT_FOUND)?;
    let best = store::best_lap(conn, &ctx).map_err(err)?;
    let best_id = best.as_ref().map(|b| b.0);
    let list = corners::for_track(conn, &ctx.game, &ctx.track, &ctx.layout);
    let len = ctx.track_length_m;
    if !(len > 0.0) || list.corners.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    let reference = match ref_id {
        Some(r) => {
            let (rc, ms, blob) = store::lap_with_context(conn, r).map_err(err)?.ok_or(StatusCode::NOT_FOUND)?;
            if (&rc.game, &rc.track, &rc.layout) != (&ctx.game, &ctx.track, &ctx.layout) {
                return Err(StatusCode::BAD_REQUEST);
            }
            Some((r, ms, blob))
        }
        None => best,
    };
    let trace = |id, ms, blob: &[u8]| Trace::new(&list.corners, len, id, ms, &recorder::decode_columns(blob)).ok_or(StatusCode::NOT_FOUND);
    let lap = trace(id, lap_ms, &blob)?;
    let (ref_id, rt) = match &reference {
        Some((r, ms, b)) => (*r, trace(*r, *ms, b)?),
        None => (id, trace(id, lap_ms, &blob)?),
    };
    Ok(Report { lap_id: id, ref_id, best_id, rows: rows(&list.corners, len, &rt, &lap) })
}

// ---------------------------------------------------------------- the practice coach

/// Braked at least this much before the reference (m) and lost at least this (s): worth saying.
pub const EARLY_M: f32 = 15.0;
pub const LOST_S: f32 = 0.1;
/// Losing more than this in one corner is a mistake or traffic, not the brake point (s).
const MISTAKE_S: f32 = 1.5;
/// Laps before the same corner is called again.
const CORNER_LAPS: u32 = 4;
/// Further behind the reference than this (share of its lap) is not a push lap (as practice.rs).
const PUSH_SLACK: f32 = 0.05;

/// The reference lap's brake points on the track being driven.
#[derive(Clone, Debug)]
struct LiveRef {
    list: Vec<TrackCorner>,
    len_m: f32,
    lap_ms: i32,
    found: Vec<Found>,
}

fn live() -> &'static RwLock<Option<Arc<LiveRef>>> {
    static L: OnceLock<RwLock<Option<Arc<LiveRef>>>> = OnceLock::new();
    L.get_or_init(RwLock::default)
}

/// Load the reference for the track being driven (the lap writer calls this when
/// it (re)loads the reference lap of the live delta: the same lap).
pub fn load_live(conn: &Connection, ctx: &store::Context) {
    let r = store::best_lap(conn, ctx).ok().flatten().and_then(|(id, lap_ms, blob)| {
        let list = corners::for_track(conn, &ctx.game, &ctx.track, &ctx.layout).corners.clone();
        let t = Trace::new(&list, ctx.track_length_m, id, lap_ms, &recorder::decode_columns(&blob))?;
        (ctx.track_length_m > 0.0).then_some(LiveRef { list, len_m: ctx.track_length_m, lap_ms, found: t.found })
    });
    *live().write().unwrap() = r.map(Arc::new);
}

/// The coach's call after a corner braked too early. Fed every tick; a corner
/// is judged on passing the next apex (the last one: at the line).
#[derive(Default)]
pub struct Calls {
    /// The lap so far: unwrapped position, brake, steering, live delta (ms).
    pos: Vec<f32>,
    brake: Vec<f32>,
    steer: Vec<f32>,
    delta: Vec<i32>,
    /// Corners of this lap already judged.
    done: usize,
    laps: u32,
    said_this_lap: bool,
    /// (corner, lap it was last called).
    called: Vec<(u32, u32)>,
}

impl Calls {
    fn new_lap(&mut self) {
        self.pos.clear();
        self.brake.clear();
        self.steer.clear();
        self.delta.clear();
        self.done = 0;
        self.said_this_lap = false;
    }

    /// `on` false (not coaching, switched off, in the pits, a yellow): forget the lap.
    pub fn feed(&mut self, on: bool, pos: f32, brake: f32, steer: f32, delta_ms: Option<i32>) -> Option<Say> {
        let r = live().read().unwrap().clone();
        self.feed_against(r.as_deref(), on, pos, brake, steer, delta_ms)
    }

    fn feed_against(&mut self, r: Option<&LiveRef>, on: bool, pos: f32, brake: f32, steer: f32, delta_ms: Option<i32>) -> Option<Say> {
        let (Some(r), true, Some(delta)) = (r, on, delta_ms) else {
            self.new_lap();
            return None;
        };
        let mut say = None;
        if let Some(&last) = self.pos.last() {
            if last > 0.9 && pos < 0.1 {
                say = self.judge(r, r.list.len()); // the line: the last corner
                self.laps += 1;
                self.new_lap();
            } else if pos + 0.001 < last || pos > last + 0.05 || (delta - self.delta[self.delta.len() - 1]).abs() > 1_000 {
                self.new_lap(); // a jump (the pits, a reset, a new reference)
            }
        }
        // Only a lap seen from the line: an out lap's clock and position say nothing.
        if self.pos.is_empty() && pos > 0.02 {
            return say;
        }
        self.pos.push(self.pos.last().map_or(pos, |l| l.max(pos)));
        self.brake.push(brake);
        self.steer.push(steer);
        self.delta.push(delta);
        // Corner k is judged at the apex of k + 1.
        let passed = r.list.iter().take_while(|c| c.apex <= pos).count();
        if passed > self.done + 1 {
            say = say.or(self.judge(r, passed - 1));
        }
        say
    }

    /// Judge the corners up to `upto` (exclusive); the costliest worth saying.
    fn judge(&mut self, r: &LiveRef, upto: usize) -> Option<Say> {
        let from = std::mem::replace(&mut self.done, upto);
        if self.said_this_lap || upto <= from {
            return None;
        }
        let d: Vec<f32> = self.pos.iter().map(|p| p * r.len_m).collect();
        let mine = find(&r.list, r.len_m, &d, &self.brake, &self.steer);
        let (n, early, lost) = (from..upto)
            .filter_map(|k| {
                let a = mine.iter().find(|f| f.corner == k)?;
                let b = r.found.iter().find(|f| f.corner == k)?;
                let early = a.to_apex_m - b.to_apex_m;
                let i0 = d.partition_point(|&x| x < a.d.min(b.d)).checked_sub(1)?;
                let start = self.delta[i0];
                // To the next apex, short of the next braking: a poor entry there is not this corner's.
                let next = mine.iter().chain(&r.found).filter(|f| f.corner == k + 1).map(|f| f.d).fold(f32::MAX, f32::min);
                let i1 = d.partition_point(|&x| x < next).min(d.len() - 1);
                let lost = (self.delta[i1] - start) as f32 / 1000.0;
                let push = (start as f32) <= r.lap_ms as f32 * PUSH_SLACK;
                let n = r.list[k].n;
                let again = self.called.iter().any(|&(c, lap)| c == n && self.laps < lap + CORNER_LAPS);
                (early >= EARLY_M && (LOST_S..=MISTAKE_S).contains(&lost) && push && !again).then_some((n, early, lost))
            })
            .max_by(|a, b| a.2.total_cmp(&b.2))?;
        self.said_this_lap = true;
        self.called.retain(|c| c.0 != n);
        self.called.push((n, self.laps));
        let m = early.round() as u32;
        Some(Say {
            kind: "brakepoint",
            high: false,
            level: Chattiness::Normal,
            text: format!("Turn {n}: braked {m} m early (+{lost:.2} s)"),
            speech: format!("Turn {}, you braked {} metres early. {} lost.", words(n), words(m.min(999)), capitalize(&say_diff((lost * 1000.0).round() as i32))),
        })
    }
}

// ---------------------------------------------------------------- HTTP

#[derive(Deserialize)]
pub struct RefQuery {
    #[serde(rename = "ref")]
    ref_id: Option<i64>,
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/laps/{id}/brakepoints", get(report_json))
}

/// GET /api/laps/{id}/brakepoints?ref=: the lap's brake points against the best lap (or lap `ref`).
async fn report_json(State(app): State<Shared>, UrlPath(id): UrlPath<i64>, Query(q): Query<RefQuery>) -> Result<Json<Report>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        report(&conn, id, q.ref_id).map(Json)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: f32 = 2000.0;

    fn corner(n: u32, apex_m: f32) -> TrackCorner {
        TrackCorner { n, apex: apex_m / LEN, start: (apex_m - 30.0) / LEN, end: (apex_m + 30.0) / LEN, dir: "L", min_radius: 50.0 }
    }

    fn list() -> Vec<TrackCorner> {
        vec![corner(1, 500.0), corner(2, 1000.0), corner(3, 1500.0)]
    }

    /// A sample a metre: braking over each (from, to, peak), steering over each (from, to).
    fn lap(brakes: &[(f32, f32, f32)], steers: &[(f32, f32)]) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
        let d: Vec<f32> = (0..=2000).map(|i| i as f32).collect();
        let brake = d.iter().map(|&x| brakes.iter().find(|b| x >= b.0 && x < b.1).map_or(0.0, |b| b.2)).collect();
        let steer = d.iter().map(|&x| if steers.iter().any(|s| x >= s.0 && x < s.1) { 0.4 } else { 0.0 }).collect();
        (d, brake, steer)
    }

    fn found(brakes: &[(f32, f32, f32)], steers: &[(f32, f32)]) -> Vec<Found> {
        let (d, b, s) = lap(brakes, steers);
        find(&list(), LEN, &d, &b, &s)
    }

    #[test]
    fn metres_before_apex_and_turn_in_and_the_peak() {
        let f = found(&[(400.0, 480.0, 0.9)], &[(465.0, 540.0)]);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].corner, 0);
        assert!((f[0].to_apex_m - 100.0).abs() < 1.0, "{f:?}");
        assert!((f[0].to_turn_in_m.unwrap() - 65.0).abs() < 1.1, "{f:?}");
        assert_eq!(f[0].peak, 0.9);
        assert_eq!(found(&[(400.0, 480.0, 0.9)], &[])[0].to_turn_in_m, None, "no steering, no turn-in");
    }

    #[test]
    fn brushes_dips_and_far_braking() {
        assert!(found(&[(400.0, 480.0, 0.15)], &[]).is_empty(), "a brush");
        // A pedal dip is the same braking.
        let f = found(&[(400.0, 430.0, 0.9), (436.0, 480.0, 0.9)], &[]);
        assert!((f[0].to_apex_m - 100.0).abs() < 1.0, "{f:?}");
        // A stab early on the straight does not replace the real braking.
        let f = found(&[(250.0, 255.0, 0.4), (400.0, 480.0, 0.9)], &[]);
        assert!((f[0].to_apex_m - 100.0).abs() < 1.0, "{f:?}");
        assert!(found(&[(50.0, 100.0, 0.9)], &[]).is_empty(), "400 m before the apex");
    }

    #[test]
    fn braking_belongs_to_the_apex_it_ends_at() {
        // Trailed past the apex of turn 1.
        assert_eq!(found(&[(400.0, 530.0, 0.9)], &[])[0].corner, 0);
        // From before turn 2's apex (a flat kink) all the way to turn 3.
        assert_eq!(found(&[(960.0, 1490.0, 0.9)], &[]).iter().map(|f| f.corner).collect::<Vec<_>>(), [2]);
        // Just past turn 1's apex, released 20 m later: for turn 2, too far to count; not turn 1.
        assert!(found(&[(520.0, 540.0, 0.9)], &[]).is_empty());
    }

    #[test]
    fn braking_into_a_long_bend_counts_for_its_far_apex() {
        // Big Bend at Lime Rock: the bend starts at 214 m, its apex is at 471 m.
        let c = vec![TrackCorner { n: 1, apex: 471.0 / LEN, start: 214.0 / LEN, end: 504.0 / LEN, dir: "R", min_radius: 66.0 }, corner(2, 1000.0)];
        let (d, b, s) = lap(&[(167.0, 219.0, 0.85), (309.0, 314.0, 0.21)], &[(200.0, 480.0)]);
        let f = find(&c, LEN, &d, &b, &s);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].corner, 0);
        assert!((f[0].to_apex_m - 304.0).abs() < 1.0, "the real braking, not the dab inside the bend: {f:?}");
    }

    #[test]
    fn the_line_cuts_braking() {
        let c = vec![corner(1, 20.0), corner(2, 1000.0)];
        let (d, b, s) = lap(&[(0.0, 15.0, 0.9), (1950.0, 2001.0, 0.9)], &[]);
        assert!(find(&c, LEN, &d, &b, &s).is_empty(), "already braking at the line, and braking for the next lap's turn 1");
        assert!(find(&[], LEN, &d, &b, &s).is_empty());
    }

    /// Stored columns: constant 1 s per 50 m, plus `slow` s lost evenly between two distances.
    fn cols(brakes: &[(f32, f32, f32)], slow: (f32, f32, f32)) -> (i32, Vec<Vec<f32>>) {
        let (d, b, s) = lap(brakes, &[(465.0, 540.0)]);
        let t: Vec<f32> = d.iter().map(|&x| x / 50.0 * 1000.0 + ((x - slow.0) / (slow.1 - slow.0)).clamp(0.0, 1.0) * slow.2 * 1000.0).collect();
        let mut c = vec![vec![0.0; d.len()]; recorder::FIELDS.len()];
        let at = |n: &str| recorder::FIELDS.iter().position(|f| *f == n).unwrap();
        c[at("pos")] = d.iter().map(|x| (x / LEN).min(0.9999)).collect();
        c[at("x")] = d.clone();
        c[at("brake")] = b;
        c[at("steer")] = s;
        let ms = t[t.len() - 1] as i32;
        c[at("t_ms")] = t;
        (ms, c)
    }

    fn trace(brakes: &[(f32, f32, f32)], slow: (f32, f32, f32)) -> Trace {
        let (ms, c) = cols(brakes, slow);
        Trace::new(&list(), LEN, 1, ms, &c).unwrap()
    }

    #[test]
    fn earlier_and_later_with_the_time_to_the_next_apex() {
        let best = trace(&[(400.0, 480.0, 0.9), (900.0, 980.0, 0.8)], (0.0, 1.0, 0.0));
        let lap = trace(&[(386.0, 480.0, 0.7), (910.0, 980.0, 0.8), (1400.0, 1480.0, 0.5)], (390.0, 900.0, 0.12));
        let r = rows(&list(), LEN, &best, &lap);
        assert_eq!(r.iter().map(|r| r.n).collect::<Vec<_>>(), [1, 2, 3]);
        assert!((r[0].early_m.unwrap() - 14.0).abs() < 0.1, "{r:?}");
        assert!((r[0].loss_s.unwrap() - 0.12).abs() < 0.005, "{r:?}");
        assert!((r[0].lap.as_ref().unwrap().x - 386.0).abs() < 1.0, "{r:?}");
        assert!((r[1].early_m.unwrap() + 10.0).abs() < 0.1, "later: {r:?}");
        assert!(r[1].loss_s.unwrap().abs() < 0.005, "{r:?}");
        assert!(r[2].reference.is_none() && r[2].early_m.is_none() && r[2].loss_s.is_some(), "the best lap does not brake there");
    }

    #[test]
    fn a_lap_recorded_from_half_way_has_no_time_before_it() {
        let best = trace(&[(400.0, 480.0, 0.9)], (0.0, 1.0, 0.0));
        let (ms, mut c) = cols(&[(400.0, 480.0, 0.9)], (0.0, 1.0, 0.0));
        for v in &mut c {
            v.drain(..450);
        }
        let lap = Trace::new(&list(), LEN, 2, ms, &c).unwrap();
        let r = rows(&list(), LEN, &best, &lap);
        assert!(r[0].lap.is_none() && r[0].loss_s.is_none(), "{r:?}");
    }

    // ---------------------------------------------------------------- calls

    fn live_ref() -> LiveRef {
        let t = trace(&[(400.0, 480.0, 0.9), (900.0, 980.0, 0.9), (1400.0, 1480.0, 0.9)], (0.0, 1.0, 0.0));
        LiveRef { list: list(), len_m: LEN, lap_ms: 40_000, found: t.found }
    }

    /// Drive a lap at 10 Hz (5 m a tick), `early` metres early into each corner,
    /// losing `lost` s through it; what is said and where.
    fn drive(c: &mut Calls, on: bool, start_delta: i32, early: [f32; 3], lost: [f32; 3]) -> Vec<(f32, Say)> {
        let r = live_ref();
        let mut out = Vec::new();
        for i in 0..400 {
            let x = i as f32 * 5.0;
            let mut brake = 0.0;
            let mut delta = start_delta as f32;
            for k in 0..3 {
                let apex = 500.0 * (k + 1) as f32;
                if x >= apex - 100.0 - early[k] && x < apex - 20.0 {
                    brake = 0.9;
                }
                delta += ((x - (apex - 100.0)) / 100.0).clamp(0.0, 1.0) * lost[k] * 1000.0;
            }
            if let Some(s) = c.feed_against(Some(&r), on, x / LEN, brake, 0.0, Some(delta as i32)) {
                out.push((x, s));
            }
        }
        out
    }

    #[test]
    fn called_after_the_corner_when_early_and_slow() {
        let mut c = Calls::default();
        let s = drive(&mut c, true, 0, [0.0, 20.0, 0.0], [0.0, 0.2, 0.0]);
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].0, 1500.0, "at the next apex");
        assert!(s[0].1.text.starts_with("Turn 2: braked 2") && s[0].1.text.ends_with(" m early (+0.20 s)"), "{s:?}");
        assert!(s[0].1.speech.starts_with("Turn two, you braked twenty") && s[0].1.speech.ends_with(" metres early. Two tenths lost."), "{s:?}");
    }

    #[test]
    fn not_called_when_only_one_of_the_two() {
        let mut c = Calls::default();
        assert!(drive(&mut c, true, 0, [20.0, 5.0, -20.0], [0.05, 0.3, 0.3]).is_empty());
        assert!(drive(&mut c, true, 0, [20.0, 0.0, 0.0], [2.5, 0.0, 0.0]).is_empty(), "a mistake or traffic");
        assert!(drive(&mut c, true, 4_000, [20.0, 0.0, 0.0], [0.2, 0.0, 0.0]).is_empty(), "not a push lap");
        assert!(drive(&mut c, false, 0, [20.0, 0.0, 0.0], [0.2, 0.0, 0.0]).is_empty(), "off");
    }

    #[test]
    fn one_call_a_lap_and_a_corner_every_four_laps() {
        let mut c = Calls::default();
        let both = |c: &mut Calls| drive(c, true, 0, [20.0, 20.0, 0.0], [0.2, 0.2, 0.0]).iter().map(|s| s.1.text[..6].to_string()).collect::<Vec<_>>();
        assert_eq!(both(&mut c), ["Turn 1"]);
        assert_eq!(both(&mut c), ["Turn 2"]);
        assert!(both(&mut c).is_empty());
        assert!(both(&mut c).is_empty());
        assert_eq!(both(&mut c), ["Turn 1"]);
    }

    #[test]
    fn the_last_corner_is_judged_at_the_line() {
        let mut c = Calls::default();
        assert!(drive(&mut c, true, 0, [0.0, 0.0, 20.0], [0.0, 0.0, 0.2]).is_empty());
        let s = drive(&mut c, true, 0, [0.0; 3], [0.0; 3]);
        assert!(s.len() == 1 && s[0].0 == 0.0 && s[0].1.text.starts_with("Turn 3"), "{s:?}");
    }

    #[test]
    fn joining_mid_lap_says_nothing() {
        let (mut c, r) = (Calls::default(), live_ref());
        for i in 60..400 {
            let x = i as f32 * 5.0;
            let brake = if (x > 370.0 && x < 480.0) || (x > 870.0 && x < 980.0) { 0.9 } else { 0.0 };
            assert!(c.feed_against(Some(&r), true, x / LEN, brake, 0.0, Some((x * 0.5) as i32)).is_none());
        }
    }

    /// The pairing before Big Bend (#307): the apex nearest the end of the
    /// braking, within 200 m of it. For the before/after table.
    fn old_corner(list: &[TrackCorner], len_m: f32, at: f32, end: f32) -> Option<usize> {
        let apexes = list.iter().map(|c| c.apex * len_m).chain(list.first().map(|c| (c.apex + 1.0) * len_m));
        apexes
            .enumerate()
            .filter(|&(_, a)| a >= at - corners::LATE_M)
            .min_by(|a, b| (a.1 - end).abs().total_cmp(&(b.1 - end).abs()))
            .filter(|&(k, a)| k < list.len() && a - end <= 200.0)
            .map(|(k, _)| k)
    }

    /// On a copy of the real database: per track, how many (lap, corner) brake
    /// points the old and the new pairing find, and per corner.
    /// BRAKEPOINTS_DB=/tmp/x.db [BRAKEPOINTS_AC=...] cargo test -p laptrace-server brakepoints::tests::pairing_on_real_laps -- --ignored --nocapture
    #[test]
    #[ignore]
    fn pairing_on_real_laps() {
        let Ok(db) = std::env::var("BRAKEPOINTS_DB") else { return };
        if let Ok(ac) = std::env::var("BRAKEPOINTS_AC") {
            corners::init(ac.into());
        }
        let conn = store::open(std::path::Path::new(&db)).unwrap();
        let combos: Vec<(String, String, String)> = conn
            .prepare("SELECT DISTINCT game, track, layout FROM laps WHERE source = 'player' AND kind = 'timed' ORDER BY game, track, layout")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .flatten()
            .collect();
        println!("| Game | Track | Corners (source) | Laps | Brake points before | after | Per corner before → after |");
        println!("|---|---|---|---:|---:|---:|---|");
        for (g, t, l) in combos {
            let list = corners::for_track(&conn, &g, &t, &l);
            let rows: Vec<(i32, f32, Vec<u8>)> = conn
                .prepare("SELECT lap_ms, track_length_m, samples FROM laps WHERE source = 'player' AND kind = 'timed' AND game = ?1 AND track = ?2 AND layout = ?3")
                .unwrap()
                .query_map([&g, &t, &l], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .flatten()
                .collect();
            let n = list.corners.len();
            let (mut before, mut after) = (vec![0; n], vec![0; n]);
            for (_, len, blob) in &rows {
                let cols = recorder::decode_columns(blob);
                let col = |name: &str| &cols[recorder::FIELDS.iter().position(|f| *f == name).unwrap()];
                let d: Vec<f32> = reference::unwrap_positions(col("pos")).into_iter().map(|p| p * len).collect();
                let (brake, steer) = (col("brake"), col("steer"));
                for f in find(&list.corners, *len, &d, brake, steer) {
                    after[f.corner] += 1;
                }
                let mut seen = vec![false; n];
                for r in runs(&d[..d.len().min(brake.len())], brake) {
                    let i = r.i0;
                    let (b0, b1) = (brake[i - 1], brake[i]);
                    let f = if b1 > b0 { ((ON - b0) / (b1 - b0)).clamp(0.0, 1.0) } else { 1.0 };
                    let at = d[i - 1] + (d[i] - d[i - 1]) * f;
                    if let Some(k) = old_corner(&list.corners, *len, at, d[r.end]) {
                        seen[k] = true;
                    }
                }
                for k in 0..n {
                    before[k] += seen[k] as u32;
                }
            }
            let per: Vec<String> = (0..n).map(|k| format!("T{} {}→{}", list.corners[k].n, before[k], after[k])).collect();
            println!(
                "| {g} | {t} {l} | {n} ({}) | {} | {} | {} | {} |",
                list.source,
                rows.len(),
                before.iter().sum::<u32>(),
                after.iter().sum::<u32>(),
                per.join(", ")
            );
        }
    }

    /// On a copy of the real database: what the coach would have said on every lap
    /// at 10 Hz, and how far its brake points are from the full-rate ones.
    /// BRAKEPOINTS_DB=/tmp/x.db [BRAKEPOINTS_AC=...] cargo test -p laptrace-server brakepoints::tests::real_laps -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_laps() {
        let Ok(db) = std::env::var("BRAKEPOINTS_DB") else { return };
        if let Ok(ac) = std::env::var("BRAKEPOINTS_AC") {
            corners::init(ac.into());
        }
        let conn = store::open(std::path::Path::new(&db)).unwrap();
        let ids: Vec<i64> = conn
            .prepare("SELECT id FROM laps WHERE source = 'player' AND kind = 'timed' AND valid = 1 ORDER BY recorded_at")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .flatten()
            .collect();
        let (mut errs, mut said, mut laps) = (Vec::new(), 0, 0);
        for id in ids {
            let (ctx, ms, blob) = store::lap_with_context(&conn, id).unwrap().unwrap();
            load_live(&conn, &ctx);
            let Some(r) = live().read().unwrap().clone() else { continue };
            let Some((best, bms, bblob)) = store::best_lap(&conn, &ctx).unwrap() else { continue };
            if best == id {
                continue;
            }
            let bc = recorder::decode_columns(&bblob);
            let rl = RefLap::new(best, bms, &bc[1], &bc[0]).unwrap();
            let c = recorder::decode_columns(&blob);
            let Some(full) = Trace::new(&r.list, r.len_m, id, ms, &c) else { continue };
            laps += 1;
            let (mut calls, mut next_t) = (Calls::default(), 0.0);
            let (mut d10, mut b10, mut s10) = (Vec::new(), Vec::new(), Vec::new());
            let lap: Vec<usize> = (0..c[0].len()).filter(|&i| c[0][i] >= next_t && { next_t = c[0][i] + 100.0; true }).collect();
            for i in lap {
                if let Some(s) = calls.feed(true, c[1][i], c[4][i], c[5][i], rl.delta(c[0][i] as i32, c[1][i])) {
                    said += 1;
                    println!("lap {id} {} {}: {}", ctx.track, ctx.car, s.text);
                }
                d10.push(full.d[i]);
                b10.push(c[4][i]);
                s10.push(c[5][i]);
            }
            for f in find(&r.list, r.len_m, &d10, &b10, &s10) {
                if let Some(x) = full.found.iter().find(|x| x.corner == f.corner) {
                    errs.push(f.d - x.d);
                }
            }
        }
        errs.sort_by(f32::total_cmp);
        let q = |p: f32| errs.get((errs.len() as f32 * p) as usize).copied().unwrap_or(0.0);
        println!("{laps} laps, {said} calls; 10 Hz error over {} brake points: 5% {:.1} m, median {:.1} m, 95% {:.1} m", errs.len(), q(0.05), q(0.5), q(0.95));
    }
}
