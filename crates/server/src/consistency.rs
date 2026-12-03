//! Consistency and free time per corner.
//!
//! For one session: the time of every full lap through every corner of the
//! track's shared list (corners.rs), and from those the median, best and spread.
//! **Free time** is median - best: what a normal lap gives away to a time
//! already driven through that corner in the same session.
//!
//! The lap is cut into one segment per corner with nothing left over, so the
//! corner times of a lap add up to the lap time and the free time of the corners
//! can be added. A segment starts up to `APPROACH_M` before the corner (its
//! braking zone; at most halfway back to the previous corner) and runs to where
//! the next one starts, so the straight counts for the corner that leads onto it.
//!
//! Laps used: the player's valid timed laps (no out, partial, invalid or
//! excluded laps), less the ones slower than `JUNK` times the session's median
//! lap (a spin, a cool-down lap).

use crate::corners::{self, TrackCorner};
use crate::reference::RefLap;
use crate::sessions::{group_sessions, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::{recorder, Shared};
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashSet;

/// Braking zone counted with a corner, metres.
const APPROACH_M: f32 = 150.0;
/// Half-width of a corner known only by its apex (speed-trace corners), metres.
const APEX_ONLY_M: f32 = 60.0;
/// A lap slower than this times the median lap is not a push lap.
const JUNK: f64 = 1.10;
/// Fewer laps than this say nothing about consistency.
pub const MIN_LAPS: usize = 3;
/// A trend needs this many laps, this much change between the two halves of
/// the session (ms), and this much agreement between laps (Kendall's tau).
const TREND_LAPS: usize = 6;
const TREND_MS: f64 = 30.0;
const TREND_TAU: f64 = 0.4;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UsedLap {
    pub id: i64,
    /// Place in the session, 1-based, counting every lap (as the session page does).
    pub no: usize,
    pub lap_ms: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CornerStats {
    /// Turn number from the shared list.
    pub n: u32,
    pub apex: f32,
    pub dir: &'static str,
    pub best_ms: i32,
    pub best_lap_id: i64,
    pub median_ms: f64,
    /// Sample standard deviation.
    pub std_ms: f64,
    /// median - best.
    pub free_ms: f64,
    /// "faster" or "slower" through the session, "" when neither.
    pub trend: &'static str,
    /// Median of the second half of the laps less that of the first half (0 with too few laps).
    pub trend_ms: f64,
    /// One per entry of `Consistency::laps` (null when the lap has no data there).
    pub times: Vec<Option<i32>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Consistency {
    pub session: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    /// Where the corner list came from (corners.rs).
    pub corner_source: &'static str,
    pub min_laps: usize,
    pub laps: Vec<UsedLap>,
    /// Laps of the session not used (out, partial, invalid, excluded, far too slow).
    pub left_out: usize,
    pub best_ms: Option<i32>,
    pub median_ms: Option<f64>,
    /// Standard deviation of the lap times used.
    pub std_ms: Option<f64>,
    /// Free time of all corners together; null with too few laps or no corners.
    pub free_ms: Option<f64>,
    /// Most free time first; empty with fewer than `min_laps` laps.
    pub corners: Vec<CornerStats>,
}

// ---------------------------------------------------------------- pure parts (tested)

fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let h = s.len() / 2;
    if s.len() % 2 == 1 { s[h] } else { (s[h - 1] + s[h]) / 2.0 }
}

/// Sample standard deviation; 0 with fewer than two values.
fn std_dev(v: &[f64]) -> f64 {
    if v.len() < 2 {
        return 0.0;
    }
    let m = v.iter().sum::<f64>() / v.len() as f64;
    (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt()
}

/// Kendall's tau of `v` against its order: 1 = always rising, -1 = always falling.
fn tau(v: &[f64]) -> f64 {
    let n = v.len();
    if n < 2 {
        return 0.0;
    }
    let mut s = 0i64;
    for i in 0..n {
        for j in i + 1..n {
            s += (v[j] > v[i]) as i64 - (v[j] < v[i]) as i64;
        }
    }
    s as f64 / (n * (n - 1) / 2) as f64
}

/// How corner times move through the session.
fn trend(v: &[f64]) -> (&'static str, f64) {
    if v.len() < TREND_LAPS {
        return ("", 0.0);
    }
    let h = v.len() / 2;
    // With an odd number of laps the middle one is in neither half.
    let d = median(&v[v.len() - h..]) - median(&v[..h]);
    let t = tau(v);
    let word = if d <= -TREND_MS && t <= -TREND_TAU {
        "faster"
    } else if d >= TREND_MS && t >= TREND_TAU {
        "slower"
    } else {
        ""
    };
    (word, d)
}

/// The laps to measure: valid, timed, not excluded, and not far off the session's median.
pub fn used_laps(session: &[&PlayerLap], excluded: &HashSet<i64>) -> Vec<UsedLap> {
    let ok: Vec<UsedLap> = session
        .iter()
        .enumerate()
        .filter(|(_, l)| l.counts() && l.lap_ms > 0 && !excluded.contains(&l.id))
        .map(|(i, l)| UsedLap { id: l.id, no: i + 1, lap_ms: l.lap_ms })
        .collect();
    let mid = median(&ok.iter().map(|l| l.lap_ms as f64).collect::<Vec<_>>());
    ok.into_iter().filter(|l| l.lap_ms as f64 <= mid * JUNK).collect()
}

/// One segment per corner: (from, to) as lap fractions, `from` in 0..1 and `to`
/// up to one lap later. Together they cover the lap exactly once. Same order as `corners`,
/// which is in lap order.
pub fn segments(corners: &[TrackCorner], track_length_m: f32) -> Vec<(f32, f32)> {
    let n = corners.len();
    let len = track_length_m.max(1.0);
    // Start and end of each corner, unwrapped around its apex.
    let span: Vec<(f32, f32)> = corners
        .iter()
        .map(|c| {
            if c.start == c.end {
                let h = APEX_ONLY_M / len;
                (c.apex - h, c.apex + h)
            } else {
                (c.apex - (c.apex - c.start).rem_euclid(1.0), c.apex + (c.end - c.apex).rem_euclid(1.0))
            }
        })
        .collect();
    let starts: Vec<f32> = (0..n)
        .map(|k| {
            let prev_end = if k > 0 { span[k - 1].1 } else { span[n - 1].1 - 1.0 };
            // A negative gap (overlap) is cut in the middle too.
            let gap = span[k].0 - prev_end;
            span[k].0 - (APPROACH_M / len).min(gap / 2.0)
        })
        .collect();
    (0..n)
        .map(|k| {
            let to = if k + 1 < n { starts[k + 1] } else { starts[0] + 1.0 };
            let mut from = starts[k].rem_euclid(1.0);
            if from >= 1.0 {
                from = 0.0; // a hair below zero rounds up to 1.0
            }
            (from, from + (to - starts[k]))
        })
        .collect()
}

/// Time of one lap through each segment, ms; None where it makes no sense.
fn segment_times(r: &RefLap, lap_ms: i32, segs: &[(f32, f32)]) -> Vec<Option<i32>> {
    segs.iter()
        .map(|&(from, to)| {
            let ms = if to > 1.0 { lap_ms as f32 - r.time_at(from) + r.time_at(to - 1.0) } else { r.time_at(to) - r.time_at(from) };
            let ms = ms.round() as i32;
            (ms > 0).then_some(ms)
        })
        .collect()
}

/// Corner statistics, most free time first. `times[lap][corner]`, laps in driving order.
fn corner_stats(corners: &[TrackCorner], laps: &[UsedLap], times: &[Vec<Option<i32>>]) -> Vec<CornerStats> {
    let mut out: Vec<CornerStats> = corners
        .iter()
        .enumerate()
        .filter_map(|(k, c)| {
            let col: Vec<Option<i32>> = times.iter().map(|t| t.get(k).copied().flatten()).collect();
            let v: Vec<f64> = col.iter().flatten().map(|&t| t as f64).collect();
            if v.len() < MIN_LAPS {
                return None;
            }
            let (i, best) = col.iter().enumerate().filter_map(|(i, t)| Some((i, (*t)?))).min_by_key(|&(_, t)| t)?;
            let mid = median(&v);
            let (trend, trend_ms) = trend(&v);
            Some(CornerStats {
                n: c.n,
                apex: c.apex,
                dir: c.dir,
                best_ms: best,
                best_lap_id: laps[i].id,
                median_ms: mid,
                std_ms: std_dev(&v),
                free_ms: mid - best as f64,
                trend,
                trend_ms,
                times: col,
            })
        })
        .collect();
    out.sort_by(|a, b| b.free_ms.total_cmp(&a.free_ms).then(a.n.cmp(&b.n)));
    out
}

// ---------------------------------------------------------------- with the database

fn col(name: &str) -> usize {
    recorder::FIELDS.iter().position(|f| *f == name).unwrap_or(0)
}

/// The report of one session; None when there is no such session.
pub fn report(conn: &Connection, key: i64) -> rusqlite::Result<Option<Consistency>> {
    let (all, excluded) = store::player_laps_with_excluded(conn)?;
    let groups = group_sessions(&all, SESSION_GAP_MS);
    let Some(s) = groups.iter().find(|s| s[0].id == key) else { return Ok(None) };
    let shared = corners::for_track(conn, &s[0].game, &s[0].track, &s[0].layout);
    let len = s.iter().map(|l| l.track_length_m).fold(0.0, f32::max);
    let segs = segments(&shared.corners, len);
    let mut laps = Vec::new();
    let mut times = Vec::new();
    for l in used_laps(s, &excluded) {
        let Some((_, _, blob)) = store::lap_with_context(conn, l.id)? else { continue };
        let cols = recorder::decode_columns(&blob);
        let Some(r) = RefLap::new(l.id, l.lap_ms, &cols[col("pos")], &cols[col("t_ms")]) else { continue };
        times.push(segment_times(&r, l.lap_ms, &segs));
        laps.push(l);
    }
    let enough = laps.len() >= MIN_LAPS;
    let corners = if enough { corner_stats(&shared.corners, &laps, &times) } else { Vec::new() };
    let ms: Vec<f64> = laps.iter().map(|l| l.lap_ms as f64).collect();
    Ok(Some(Consistency {
        session: key,
        game: s[0].game.clone(),
        track: s[0].track.clone(),
        layout: s[0].layout.clone(),
        car: s[0].car.clone(),
        corner_source: shared.source,
        min_laps: MIN_LAPS,
        left_out: s.len() - laps.len(),
        best_ms: laps.iter().map(|l| l.lap_ms).min(),
        median_ms: (!ms.is_empty()).then(|| median(&ms)),
        std_ms: (ms.len() > 1).then(|| std_dev(&ms)),
        free_ms: (!corners.is_empty()).then(|| corners.iter().map(|c| c.free_ms).sum()),
        laps,
        corners,
    }))
}

/// GET /api/consistency/{session}: corner times and free time of one session.
async fn consistency_json(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<Consistency>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        match report(&conn, key) {
            Ok(Some(r)) => Ok(Json(r)),
            Ok(None) => Err(StatusCode::NOT_FOUND),
            Err(e) => {
                eprintln!("laptrace-server: consistency failed: {e}");
                Err(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/consistency/{session}", get(consistency_json))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{FinishedLap, LapKind, Sample};

    fn lap(id: i64, ms: i32, kind: &str, valid: bool) -> PlayerLap {
        PlayerLap {
            id,
            game: "ac".into(),
            track: "monza".into(),
            layout: "".into(),
            car: "gt3".into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid,
            kind: kind.into(),
            invalid_reason: None,
            track_length_m: 4000.0,
            recorded_at: 1_000_000 + id * 100_000,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn corner(n: u32, start: f32, apex: f32, end: f32) -> TrackCorner {
        TrackCorner { n, apex, start, end, dir: "L", min_radius: 50.0 }
    }

    fn covers_once(segs: &[(f32, f32)]) {
        let total: f32 = segs.iter().map(|s| s.1 - s.0).sum();
        assert!((total - 1.0).abs() < 1e-5, "{segs:?}");
        for w in 0..segs.len() {
            let next = segs[(w + 1) % segs.len()].0;
            let d = (segs[w].1 - next).rem_euclid(1.0);
            assert!(d.min(1.0 - d) < 1e-5 && segs[w].0 < 1.0, "{segs:?}");
            assert!(segs[w].1 > segs[w].0, "{segs:?}");
        }
    }

    #[test]
    fn segments_cover_the_lap_once() {
        // 4 km: 150 m = 0.0375.
        let s = segments(&[corner(1, 0.2, 0.22, 0.25), corner(2, 0.27, 0.28, 0.3), corner(3, 0.7, 0.72, 0.75)], 4000.0);
        covers_once(&s);
        assert!((s[0].0 - 0.1625).abs() < 1e-5, "the braking zone is in: {s:?}");
        assert!((s[1].0 - 0.26).abs() < 1e-5, "close corners share the gap: {s:?}");
        assert!((s[2].0 - 0.6625).abs() < 1e-5);
        // Across the line, overlapping corners, apex-only corners, one corner.
        covers_once(&segments(&[corner(1, 0.98, 0.0, 0.02), corner(2, 0.5, 0.55, 0.6)], 4000.0));
        covers_once(&segments(&[corner(1, 0.2, 0.25, 0.32), corner(2, 0.3, 0.35, 0.4)], 4000.0));
        covers_once(&segments(&[corner(1, 0.01, 0.01, 0.01), corner(2, 0.02, 0.02, 0.02), corner(3, 0.99, 0.99, 0.99)], 4000.0));
        covers_once(&segments(&[corner(1, 0.4, 0.45, 0.5)], 4000.0));
        assert!(segments(&[], 4000.0).is_empty());
    }

    #[test]
    fn out_partial_invalid_excluded_and_junk_laps_are_left_out() {
        let laps = [
            lap(1, 130_000, "outlap", true),
            lap(2, 100_000, "timed", true),
            lap(3, 60_000, "partial", false),
            lap(4, 99_000, "timed", false),
            lap(5, 101_000, "timed", true),
            lap(6, 125_000, "timed", true), // a spin
            lap(7, 100_500, "timed", true),
            lap(8, 90_000, "timed", true), // excluded
        ];
        let refs: Vec<&PlayerLap> = laps.iter().collect();
        let used = used_laps(&refs, &HashSet::from([8]));
        assert_eq!(used.iter().map(|l| (l.id, l.no)).collect::<Vec<_>>(), vec![(2, 2), (5, 5), (7, 7)]);
    }

    #[test]
    fn free_time_is_median_less_best_and_ranks_the_corners() {
        let laps: Vec<UsedLap> = (1..=5).map(|i| UsedLap { id: i * 10, no: i as usize, lap_ms: 0 }).collect();
        let times: Vec<Vec<Option<i32>>> = [(5000, 8000), (5010, 8300), (5020, 7900), (5000, 8200), (5030, 8400)].iter().map(|&(a, b)| vec![Some(a), Some(b), None]).collect();
        let c = corner_stats(&[corner(1, 0.1, 0.15, 0.2), corner(2, 0.4, 0.45, 0.5), corner(3, 0.7, 0.75, 0.8)], &laps, &times);
        assert_eq!(c.iter().map(|c| c.n).collect::<Vec<_>>(), vec![2, 1], "a corner without times is left out");
        assert_eq!((c[0].best_ms, c[0].best_lap_id, c[0].median_ms, c[0].free_ms), (7900, 30, 8200.0, 300.0));
        assert!((c[0].std_ms - 43_000f64.sqrt()).abs() < 1e-6, "{}", c[0].std_ms);
        assert_eq!((c[1].free_ms, c[1].best_lap_id), (10.0, 10), "the first lap to set the best holds it");
        assert_eq!(c[0].times, vec![Some(8000), Some(8300), Some(7900), Some(8200), Some(8400)]);
    }

    #[test]
    fn trends_need_enough_laps_and_agreement() {
        assert_eq!(trend(&[500.0, 480.0, 460.0, 440.0, 420.0, 400.0]), ("faster", -60.0));
        assert_eq!(trend(&[400.0, 420.0, 440.0, 999.0, 460.0, 480.0, 500.0]).0, "slower");
        assert_eq!(trend(&[500.0, 400.0, 300.0]).0, "", "too few laps");
        assert_eq!(trend(&[500.0, 400.0, 500.0, 400.0, 500.0, 400.0]).0, "", "up and down is no trend");
        assert_eq!(trend(&[405.0, 404.0, 403.0, 402.0, 401.0, 400.0]).0, "", "too small to matter");
    }

    /// Store a lap that takes `slow` extra ms around `at` (lap fraction).
    fn store_lap(conn: &Connection, n: i32, slow: &[(f32, f32)], kind: LapKind, at: i64) -> i64 {
        let ctx = store::Context { game: "evo".into(), track: "synthetic".into(), layout: "".into(), car: "gt3".into(), driver: "".into(), track_length_m: 4000.0 };
        let extra = |p: f32| slow.iter().map(|&(c, ms)| ((p - c + 0.02) / 0.04).clamp(0.0, 1.0) * ms).sum::<f32>();
        let samples: Vec<Sample> = (0..=1000)
            .map(|i| {
                let p = i as f32 / 1000.0;
                let mut s = Sample { pos: p.min(0.9999), t_ms: p * 100_000.0 + extra(p), ..Sample::default() };
                // Three slow corners, for the speed-trace corner list.
                s.speed_kmh = 220.0 - [0.2, 0.5, 0.8].iter().map(|c| 120.0 * (-((p - c) / 0.02).powi(2)).exp()).sum::<f32>();
                s
            })
            .collect();
        let lap_ms = (100_000.0 + extra(1.0)) as i32;
        let fl = FinishedLap { lap_number: n, lap_ms, sector_ms: vec![], valid: true, kind, invalid_reason: None, samples, tyres: None, events: None, balance: None };
        store::insert_at(conn, &ctx, &fl, &store::LapSetup::default(), &store::Owner::player(), at).unwrap()
    }

    #[test]
    fn a_session_from_the_database() {
        let conn = store::open(std::path::Path::new(":memory:")).unwrap();
        let t0 = 1_700_000_000_000i64;
        let out = store_lap(&conn, 0, &[], LapKind::OutLap, t0);
        // T2 (0.5) loses 0..400 ms, T3 a steady 100 ms, T1 nothing.
        for (i, ms) in [400.0, 0.0, 300.0, 200.0, 350.0].iter().enumerate() {
            store_lap(&conn, i as i32 + 1, &[(0.5, *ms), (0.8, 100.0)], LapKind::Timed, t0 + (i as i64 + 1) * 101_000);
        }
        let r = report(&conn, out).unwrap().expect("the session");
        assert_eq!((r.laps.len(), r.left_out), (5, 1));
        assert_eq!(r.corners.len(), 3, "{r:?}");
        assert_eq!(r.corners[0].n, 2);
        assert!((r.corners[0].free_ms - 300.0).abs() <= 2.0, "{:?}", r.corners[0]);
        assert_eq!(r.corners[0].best_lap_id, r.laps[1].id);
        assert!(r.corners[1..].iter().all(|c| c.free_ms.abs() <= 2.0));
        assert!((r.free_ms.unwrap() - 300.0).abs() <= 4.0);
        assert!((r.std_ms.unwrap() - 158.1).abs() < 1.0, "{:?}", r.std_ms);
        // Corner times of a lap add up to its lap time.
        for (i, l) in r.laps.iter().enumerate() {
            let sum: i32 = r.corners.iter().map(|c| c.times[i].unwrap()).sum();
            assert!((sum - l.lap_ms).abs() <= 3, "{sum} {}", l.lap_ms);
        }
        assert!(report(&conn, 999).unwrap().is_none());
    }

    #[test]
    fn two_laps_say_nothing() {
        let conn = store::open(std::path::Path::new(":memory:")).unwrap();
        let key = store_lap(&conn, 1, &[], LapKind::Timed, 1_700_000_000_000);
        store_lap(&conn, 2, &[(0.5, 200.0)], LapKind::Timed, 1_700_000_101_000);
        let r = report(&conn, key).unwrap().unwrap();
        assert_eq!((r.laps.len(), r.corners.len(), r.free_ms), (2, 0, None));
    }

    /// Every session of a COPY of the real database:
    /// `LAPTRACE_CONSISTENCY_DB=/tmp/x.db cargo test -p laptrace-server consistency -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_sessions() {
        let db = std::env::var("LAPTRACE_CONSISTENCY_DB").expect("a copy of the database");
        if let Ok(root) = std::env::var("LAPTRACE_AC_ROOT") {
            corners::init(root.into());
        }
        let conn = store::open(std::path::Path::new(&db)).unwrap();
        let (all, _) = store::player_laps_with_excluded(&conn).unwrap();
        let mut measured = 0;
        for s in group_sessions(&all, SESSION_GAP_MS) {
            let r = report(&conn, s[0].id).unwrap().unwrap();
            println!("{} {} {}: {} laps, {} left out, free {:?}, std {:?}", r.session, r.track, r.car, r.laps.len(), r.left_out, r.free_ms, r.std_ms);
            if r.corners.is_empty() {
                assert!(r.laps.len() < MIN_LAPS, "a session with laps must have corners");
                continue;
            }
            measured += 1;
            for c in &r.corners {
                println!("  T{} best {} median {} std {:.0} free {} {} {:.0} {:?}", c.n, c.best_ms, c.median_ms, c.std_ms, c.free_ms, c.trend, c.trend_ms, c.times);
                assert!(c.free_ms >= 0.0 && c.times.len() == r.laps.len());
            }
            for (i, l) in r.laps.iter().enumerate() {
                let sum: i32 = r.corners.iter().map(|c| c.times[i].expect("a time in every corner")).sum();
                assert!((sum - l.lap_ms).abs() <= 250, "lap {}: corners add up to {sum}, lap {}", l.id, l.lap_ms);
            }
        }
        assert!(measured > 0, "no session with enough laps in the copy");
    }
}
