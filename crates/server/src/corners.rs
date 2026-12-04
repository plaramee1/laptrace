//! One corner list per track/layout: the turn numbers every page and the
//! engineer use (#97 / #68 follow-up). This is the one place they come from.
//!
//! Source, first that works:
//! 1. **AI line** — AC's `fast_lane.ai`: corners where the line bends tighter
//!    than 200 m, split where the turn changes direction, apex at the AI's
//!    slowest point (or the tightest one when the AI does not slow).
//! 2. **Driven line** — games without an AI line file (EVO, ACC): the same
//!    method on the line built from the latest laps (`edges::from_laps`, the
//!    road the corner views draw).
//! 3. **Speed trace** — the fastest player lap's speed minima (`lockups::apexes`).
//!
//! Corner n is `list[n - 1]`, numbered in lap order from the start line.
//! Every module that counts corners its own way (from one lap's speed trace,
//! from its own apex matching) gives each of its corners the number of the
//! nearest apex here (`number`). Real names ("Big Bend") are matched to these
//! apexes in the browser (web/src/cornernames.ts) by position.

use crate::edges::{self, Edges};
use crate::lockups;
use crate::recorder;
use crate::store;
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrackCorner {
    /// Turn number, 1-based in lap order.
    pub n: u32,
    /// Apex, start and end as fractions of the lap (0..1).
    pub apex: f32,
    pub start: f32,
    pub end: f32,
    /// "L", "R", or "" when unknown (speed-trace corners).
    pub dir: &'static str,
    /// Tightest radius in the corner, metres (0 when unknown).
    pub min_radius: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Corners {
    /// "ai" (the game's AI line), "driven" (the line built from driven laps),
    /// "lap" (the fastest lap's speed trace), or "" (none yet).
    pub source: &'static str,
    pub corners: Vec<TrackCorner>,
}

impl Corners {
    pub fn apexes(&self) -> Vec<f32> {
        self.corners.iter().map(|c| c.apex).collect()
    }
    /// The number of the corner whose apex is nearest lap position `pos` (0..1, wrapping).
    pub fn number(&self, pos: f32) -> Option<u32> {
        number(&self.apexes(), pos)
    }
}

/// 1-based index of the apex nearest `pos` (lap fraction, wrapping at the line).
pub fn number(apexes: &[f32], pos: f32) -> Option<u32> {
    let dist = |a: f32| {
        let d = (a - pos).abs().fract();
        d.min(1.0 - d)
    };
    apexes.iter().enumerate().min_by(|a, b| dist(*a.1).total_cmp(&dist(*b.1))).map(|(i, _)| i as u32 + 1)
}

// ---------------------------------------------------------------- braking into a corner

/// Braking that starts up to this far past an apex can still be for it, metres.
pub const LATE_M: f32 = 5.0;
/// Braking that ends further than this before a corner's entry is not for it, metres.
pub const REACH_M: f32 = 150.0;
/// A brake point further than this before the apex is not for that corner, metres
/// (Lime Rock's Big Bend: about 300 m from the brake point to the AI's apex).
pub const MAX_TO_APEX_M: f32 = 600.0;
/// A corner with no span (speed-trace corners) is taken to end this far past its apex, metres.
const TRAIL_M: f32 = 30.0;

/// Entry and exit of corner `c`, metres from the line (entry may be negative and
/// exit past `len_m` for a corner over the line). A span that is missing or
/// longer than half the lap is not trusted: the apex, and the apex + `TRAIL_M`.
pub fn span_m(c: &TrackCorner, len_m: f32) -> (f32, f32) {
    let apex = c.apex * len_m;
    let side = |f: f32| {
        let m = f.rem_euclid(1.0) * len_m;
        if m < len_m / 2.0 { m } else { 0.0 }
    };
    (apex - side(c.apex - c.start), apex + side(c.end - c.apex).max(TRAIL_M))
}

/// The corner a braking run leads into: index into `list` (lap order) and its
/// apex in metres. `at` is the brake point, `end` where the run lets go, both
/// metres from the line on the lap's distance (`len_m` per lap).
///
/// It is the first corner, in lap order, that the car has not left yet when the
/// braking ends (its exit is at or past `end`), among those whose apex is not
/// already behind the brake point. That is the corner entry, not the nearest
/// apex: braking that ends at the start of a long bend counts for it however
/// far its apex is (Lime Rock T1), braking carried through a flat-out kink
/// counts for the corner after it, and braking trailed past the apex but still
/// in the corner counts for that corner. Not for any corner when the entry is
/// more than `REACH_M` past the end of the braking or the apex more than
/// `MAX_TO_APEX_M` past the brake point. Braking for the first corner of the
/// next lap (at the end of this one) is not counted: None.
pub fn braked_for(list: &[TrackCorner], len_m: f32, at: f32, end: f32) -> Option<(usize, f32)> {
    if list.is_empty() || !(len_m > 0.0) {
        return None;
    }
    // The first corner again past the line.
    let next_lap = list.first().map(|c| {
        let (a, b) = span_m(c, len_m);
        (list.len(), c.apex * len_m + len_m, (a + len_m, b + len_m))
    });
    let (k, apex, (entry, _)) = list
        .iter()
        .enumerate()
        .map(|(k, c)| (k, c.apex * len_m, span_m(c, len_m)))
        .chain(next_lap)
        .find(|&(_, apex, (_, exit))| apex >= at - LATE_M && exit >= end)?;
    (k < list.len() && entry - end <= REACH_M && apex - at <= MAX_TO_APEX_M).then_some((k, apex))
}

// ---------------------------------------------------------------- corners of a line

/// A bend is a run of the line tighter than this radius (metres).
const MAX_RADIUS: f32 = 200.0;

/// Corners of a closed line in lap order (what web/src/cornernames.ts'
/// `trackCorners` did in the browser). A corner is a run of points tighter than
/// `MAX_RADIUS`, split where the turn changes direction (an S is two corners),
/// with short gaps between same-direction runs bridged.
pub fn from_line(line: &Edges) -> Vec<TrackCorner> {
    let n = line.center.len();
    if n < 10 || !(line.length > 0.0) || line.d.len() != n || line.radius.len() != n || line.speed.len() != n {
        return Vec::new();
    }
    let step = line.length / n as f32;
    let half = ((10.0 / step).round() as isize).max(1); // ±10 m
    let at = |i: isize| i.rem_euclid(n as isize) as usize;
    // Signed turn per point: + = left. Driver's left in AC's world is (fz, -fx).
    let turn: Vec<f32> = (0..n as isize)
        .map(|i| {
            let ([ax, az], [bx, bz], [cx, cz]) = (line.center[at(i - half)], line.center[i as usize], line.center[at(i + half)]);
            let (fx, fz, gx, gz) = (bx - ax, bz - az, cx - bx, cz - bz);
            gx * fz - gz * fx
        })
        .collect();
    let curv: Vec<f32> = line.radius.iter().map(|&r| if r > 0.0 { 1.0 / r } else { 0.0 }).collect();
    let sm: Vec<f32> = (0..n as isize).map(|i| (-half..=half).map(|k| curv[at(i + k)]).sum::<f32>() / (2 * half + 1) as f32).collect();
    let bend: Vec<bool> = sm.iter().map(|&c| c > 1.0 / MAX_RADIUS).collect();
    let dir_of = |i: usize| if turn[i] >= 0.0 { "L" } else { "R" };
    // Runs of bending points with one direction, scanned from a straight so a
    // corner across the start line stays whole.
    let Some(s0) = bend.iter().position(|b| !b) else { return Vec::new() };
    let mut runs: Vec<(isize, isize, &str)> = Vec::new();
    for k in 1..=n as isize {
        let i = s0 as isize + k;
        if !bend[at(i)] {
            continue;
        }
        let dir = dir_of(at(i));
        match runs.last_mut() {
            Some(cur) if cur.1 == i - 1 && cur.2 == dir => cur.1 = i,
            _ => runs.push((i, i, dir)),
        }
    }
    // Bridge short gaps (≤ 30 m) between runs turning the same way; drop slivers (< 12 m).
    let (gap, sliver) = ((30.0 / step).round() as isize, (12.0 / step).round() as isize);
    let mut merged: Vec<(isize, isize, &str)> = Vec::new();
    for r in runs {
        match merged.last_mut() {
            Some(p) if p.2 == r.2 && r.0 - p.1 <= gap => p.1 = r.1,
            _ => merged.push(r),
        }
    }
    let frac = |i: isize| line.d[at(i)] / line.length;
    let mut out: Vec<TrackCorner> = merged
        .into_iter()
        .filter(|r| r.1 - r.0 >= sliver)
        .map(|(from, to, dir)| {
            let (mut slow, mut tight, mut min_r, mut lo, mut hi) = (from, from, f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY);
            for i in from..=to {
                let j = at(i);
                let v = line.speed[j];
                if v < line.speed[at(slow)] {
                    slow = i;
                }
                lo = lo.min(v);
                hi = hi.max(v);
                if sm[j] > sm[at(tight)] {
                    tight = i;
                }
                if line.radius[j] > 0.0 {
                    min_r = min_r.min(line.radius[j]);
                }
            }
            // The AI slows by a few percent at least in a real corner; otherwise the
            // tightest point. A flat stretch at the minimum puts the apex in its middle.
            let mut apex = tight;
            if hi > 0.0 && (hi - lo) / hi > 0.02 && slow != from && slow != to {
                let mut last = slow;
                let mut i = slow;
                while i <= to && line.speed[at(i)] <= lo + 0.005 * hi {
                    last = i;
                    i += 1;
                }
                apex = (slow + last + 1).div_euclid(2);
            }
            TrackCorner { n: 0, apex: frac(apex), start: frac(from), end: frac(to), dir, min_radius: if min_r.is_finite() { min_r.round() } else { 0.0 } }
        })
        .collect();
    out.sort_by(|a, b| a.apex.total_cmp(&b.apex));
    // Apexes closer than `MERGE_M` are one corner (a noisy driven line can split one).
    let merge = MERGE_M / line.length;
    let mut kept: Vec<TrackCorner> = Vec::new();
    for c in out {
        match kept.last_mut() {
            Some(p) if c.apex - p.apex < merge => {
                p.end = c.end;
                if c.min_radius > 0.0 && (p.min_radius == 0.0 || c.min_radius < p.min_radius) {
                    p.min_radius = c.min_radius;
                    p.apex = c.apex;
                }
            }
            _ => kept.push(c),
        }
    }
    numbered(kept)
}

/// Apexes closer than this are one corner, metres.
const MERGE_M: f32 = 25.0;

fn numbered(mut v: Vec<TrackCorner>) -> Vec<TrackCorner> {
    for (i, c) in v.iter_mut().enumerate() {
        c.n = i as u32 + 1;
    }
    v
}

/// Corners from one lap's speed trace (the fallback).
pub fn from_speed(speed: &[f32], pos: &[f32]) -> Vec<TrackCorner> {
    numbered(lockups::apexes(speed, pos).into_iter().map(|a| TrackCorner { n: 0, apex: a, start: a, end: a, dir: "", min_radius: 0.0 }).collect())
}

// ---------------------------------------------------------------- per track, cached

static AC_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Where AC is installed (for the AI line files). Call once at start-up.
pub fn init(ac_root: PathBuf) {
    let _ = AC_ROOT.set(ac_root);
}

/// Laps the driven line is built from (as /api/track-edges).
const DRIVEN_LAPS: i64 = 60;
/// A list built from laps is rebuilt after this long (new laps may sharpen it).
const LAPS_TTL: Duration = Duration::from_secs(15 * 60);

type Cache = Mutex<HashMap<String, (Instant, Arc<Corners>)>>;
fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(Cache::default)
}

fn build(conn: &Connection, game: &str, track: &str, layout: &str) -> Corners {
    if game.is_empty() || game == "ac" {
        let ai = AC_ROOT
            .get()
            .and_then(|root| edges::find(root, track, layout))
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| edges::parse(&b))
            .map(|e| from_line(&e))
            .filter(|c| !c.is_empty());
        if let Some(corners) = ai {
            return Corners { source: "ai", corners };
        }
    }
    let blobs = store::track_paths(conn, game, track, layout, DRIVEN_LAPS).unwrap_or_default();
    let cols: Vec<Vec<Vec<f32>>> = blobs.iter().map(|b| recorder::decode_columns(b)).collect();
    let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).unwrap_or(0);
    let paths: Vec<edges::Path2> =
        cols.iter().map(|c| edges::Path2 { x: c[col("x")].clone(), z: c[col("z")].clone(), speed: c[col("speed_kmh")].clone() }).collect();
    if let Some(corners) = edges::from_laps(&paths).map(|e| from_line(&e)).filter(|c| !c.is_empty()) {
        return Corners { source: "driven", corners };
    }
    // The fastest lap (track_paths puts it first).
    match cols.first() {
        Some(c) => Corners { source: "lap", corners: from_speed(&c[col("speed_kmh")], &c[col("pos")]) },
        None => Corners::default(),
    }
}

/// The track's corner list (cached; one built from laps is rebuilt now and then).
pub fn for_track(conn: &Connection, game: &str, track: &str, layout: &str) -> Arc<Corners> {
    let key = format!("{game}\u{1}{track}\u{1}{layout}");
    if let Some((at, c)) = cache().lock().unwrap().get(&key) {
        if c.source == "ai" || at.elapsed() < LAPS_TTL {
            return c.clone();
        }
    }
    let c = Arc::new(build(conn, game, track, layout));
    if !c.corners.is_empty() {
        cache().lock().unwrap().insert(key, (Instant::now(), c.clone()));
    }
    c
}

/// The list of the lap's track.
pub fn for_lap(conn: &Connection, id: i64) -> Option<Arc<Corners>> {
    let (game, track, layout): (String, String, String) =
        conn.query_row("SELECT game, track, layout FROM laps WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?;
    Some(for_track(conn, &game, &track, &layout))
}

// ---------------------------------------------------------------- the track being driven

fn live() -> &'static RwLock<Option<Arc<Corners>>> {
    static L: OnceLock<RwLock<Option<Arc<Corners>>>> = OnceLock::new();
    L.get_or_init(RwLock::default)
}

/// Load the list for the track being driven (the lap writer calls this when the
/// reference lap is (re)loaded: a new track, a new lap).
pub fn load_live(conn: &Connection, ctx: &store::Context) {
    let c = for_track(conn, &ctx.game, &ctx.track, &ctx.layout);
    *live().write().unwrap() = (!c.corners.is_empty()).then_some(c);
}

/// Apexes of the track being driven, when known.
pub fn live_apexes() -> Option<Vec<f32>> {
    live().read().unwrap().as_ref().map(|c| c.apexes())
}

/// The shared number of the corner at lap position `pos` on the track being
/// driven; None before the list is known (callers keep their own count then).
pub fn live_number(pos: f32) -> Option<u32> {
    live().read().unwrap().as_ref().and_then(|c| c.number(pos))
}

// ---------------------------------------------------------------- HTTP

#[derive(Deserialize)]
pub struct TrackQuery {
    #[serde(default)]
    game: String,
    track: String,
    #[serde(default)]
    layout: String,
}

/// GET /api/corners?game=&track=&layout=: the track's corner list.
pub async fn corners_json(State(app): State<Shared>, Query(q): Query<TrackQuery>) -> Result<Json<Corners>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json((*for_track(&conn, &q.game, &q.track, &q.layout)).clone()))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two straights joined by two half-circles of radius `r`, AI slowing in the bends.
    fn oval(r: f32, l: f32) -> Edges {
        let mut center = Vec::new();
        let mut radius = Vec::new();
        let mut speed = Vec::new();
        let step = 2.0;
        let arc = (std::f32::consts::PI * r / step) as usize;
        let st = (l / step) as usize;
        for i in 0..st {
            center.push([i as f32 * step, 0.0]);
            radius.push(1e4);
            speed.push(250.0);
        }
        for i in 0..arc {
            let a = i as f32 / arc as f32 * std::f32::consts::PI;
            center.push([l + r * a.sin(), r - r * a.cos()]);
            radius.push(r);
            speed.push(120.0 + 40.0 * (a - std::f32::consts::FRAC_PI_2).abs());
        }
        for i in 0..st {
            center.push([l - i as f32 * step, 2.0 * r]);
            radius.push(1e4);
            speed.push(250.0);
        }
        for i in 0..arc {
            let a = i as f32 / arc as f32 * std::f32::consts::PI;
            center.push([-r * a.sin(), r + r * a.cos()]);
            radius.push(r);
            speed.push(120.0 + 40.0 * (a - std::f32::consts::FRAC_PI_2).abs());
        }
        let n = center.len();
        let d: Vec<f32> = (0..n).map(|i| i as f32 * step).collect();
        Edges { left: center.clone(), right: center.clone(), center, d, speed, radius, length: n as f32 * step, approx: false, laps: 0 }
    }

    #[test]
    fn corners_of_an_oval() {
        let e = oval(60.0, 300.0);
        let c = from_line(&e);
        assert_eq!(c.len(), 2, "{c:?}");
        let total = e.length;
        // Apexes at the middle of each bend.
        let mid1 = (300.0 + std::f32::consts::PI * 60.0 / 2.0) / total;
        assert!((c[0].apex - mid1).abs() < 0.01, "{c:?}");
        assert!((c[1].apex - (mid1 + 0.5)).abs() < 0.01, "{c:?}");
        assert_eq!((c[0].n, c[1].n), (1, 2));
        assert_eq!(c[0].min_radius, 60.0);
        assert!(c[0].start < c[0].apex && c[0].apex < c[0].end);
    }

    #[test]
    fn numbers_by_nearest_apex_across_the_line() {
        let a = [0.1, 0.4, 0.97];
        assert_eq!(number(&a, 0.12), Some(1));
        assert_eq!(number(&a, 0.3), Some(2));
        assert_eq!(number(&a, 0.01), Some(3), "across the start line");
        assert_eq!(number(&[], 0.5), None);
    }

    /// Lime Rock No Chicane as the AI line gives it (2360 m): T1 is Big Bend, its
    /// entry at 214 m and its apex at 471 m.
    fn lime_rock() -> (Vec<TrackCorner>, f32) {
        let len = 2360.0;
        let c = |n, start: f32, apex: f32, end: f32| TrackCorner { n, apex: apex / len, start: start / len, end: end / len, dir: "R", min_radius: 60.0 };
        (vec![c(1, 214.0, 471.0, 504.0), c(2, 537.0, 700.0, 736.0), c(3, 747.0, 795.0, 862.0), c(4, 1168.0, 1200.0, 1297.0), c(5, 1527.0, 1597.0, 1668.0), c(6, 1843.0, 1952.0, 1981.0)], len)
    }

    #[test]
    fn braking_into_a_long_bend_is_for_it() {
        let (l, len) = lime_rock();
        // Real laps: on the brake from 165 m to 230 m, into Big Bend.
        assert_eq!(braked_for(&l, len, 165.0, 230.0), Some((0, 471.0)));
        assert_eq!(braked_for(&l, len, 181.0, 263.0).map(|c| c.0), Some(0));
        // Ending 100 m short of the entry is still for it; 200 m short is not.
        assert_eq!(braked_for(&l, len, 60.0, 114.0).map(|c| c.0), Some(0));
        assert_eq!(braked_for(&l, len, 0.0, 14.0), None);
        // A dab inside the bend, before the apex: still T1.
        assert_eq!(braked_for(&l, len, 309.0, 314.0).map(|c| c.0), Some(0));
        // Uphill: braking from 1562 m, inside T5's entry.
        assert_eq!(braked_for(&l, len, 1562.0, 1572.0), Some((4, 1597.0)));
        // Braking at the end of the lap for the next lap's T1 is not this lap's.
        assert_eq!(braked_for(&l, len, 2300.0, 2350.0), None);
    }

    #[test]
    fn braking_through_a_kink_trailed_past_an_apex_and_too_far_out() {
        let len = 2000.0;
        let c = |n, apex: f32| TrackCorner { n, apex: apex / len, start: (apex - 30.0) / len, end: (apex + 30.0) / len, dir: "L", min_radius: 50.0 };
        let l = vec![c(1, 500.0), c(2, 1000.0), c(3, 1500.0)];
        assert_eq!(braked_for(&l, len, 400.0, 529.0).map(|c| c.0), Some(0), "trailed past the apex, still in the corner");
        assert_eq!(braked_for(&l, len, 960.0, 1489.0).map(|c| c.0), Some(2), "through turn 2 (a flat kink) to turn 3");
        assert_eq!(braked_for(&l, len, 520.0, 539.0), None, "past turn 1's apex, 430 m before turn 2");
        assert_eq!(braked_for(&l, len, 50.0, 99.0), None, "370 m before the entry");
        // No span (speed-trace corners): the corner runs to 30 m past its apex.
        let p = |n, apex: f32| TrackCorner { n, apex: apex / len, start: apex / len, end: apex / len, dir: "", min_radius: 0.0 };
        let l = vec![p(1, 500.0), p(2, 1000.0)];
        assert_eq!(braked_for(&l, len, 420.0, 510.0).map(|c| c.0), Some(0));
        assert_eq!(braked_for(&l, len, 420.0, 540.0), None, "past the corner, 460 m before the next");
        // A corner over the line: its entry is on the lap before.
        let w = vec![TrackCorner { n: 1, apex: 20.0 / len, start: 1970.0 / len, end: 60.0 / len, dir: "R", min_radius: 40.0 }, c(2, 1000.0)];
        let (a, b) = span_m(&w[0], len);
        assert!((a + 30.0).abs() < 0.1 && (b - 60.0).abs() < 0.1, "{a} {b}");
        assert_eq!(braked_for(&w, len, 900.0, 980.0).map(|c| c.0), Some(1));
    }

    #[test]
    fn a_brake_point_too_far_from_the_apex_is_not_for_it() {
        let len = 4000.0;
        // A 700 m bend (a merged driven line): braking from 100 m is not for an apex at 900 m.
        let l = vec![TrackCorner { n: 1, apex: 900.0 / len, start: 200.0 / len, end: 950.0 / len, dir: "R", min_radius: 150.0 }];
        assert_eq!(braked_for(&l, len, 100.0, 180.0), None);
        assert_eq!(braked_for(&l, len, 400.0, 480.0).map(|c| c.0), Some(0));
    }

    #[test]
    fn speed_trace_fallback() {
        let n = 1000;
        let pos: Vec<f32> = (0..n).map(|i| i as f32 / n as f32).collect();
        let speed: Vec<f32> = pos.iter().map(|p| 200.0 - 100.0 * (-(((p * 3.0).fract() - 0.5).powi(2)) / 0.005).exp()).collect();
        let c = from_speed(&speed, &pos);
        assert_eq!(c.iter().map(|c| c.n).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert!((c[1].apex - 0.5).abs() < 0.01);
    }
}
