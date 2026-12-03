//! Track page (#124): every car the player drove at one track, each car's best
//! valid lap side by side — ideal and sim lap, sectors, top speed, and the time
//! and minimum speed through every corner of the track's shared corner list
//! (corners.rs). Player laps only; excluded sessions are left out
//! (`store::player_laps`).

use crate::corners::{self, TrackCorner};
use crate::store::{self, Context, PlayerLap};
use crate::{ideal, recorder, reference, simlap, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One track (game/track/layout) the player drove.
#[derive(Serialize, Debug, PartialEq)]
pub struct TrackRef {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub cars: usize,
    pub laps: usize,
    /// Unix ms of the last lap driven there.
    pub last_driven: i64,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct CornerTime {
    /// Turn number from the shared list.
    pub n: u32,
    /// Time from just before the corner to just after it, ms.
    pub ms: i32,
    /// Lowest speed in the corner, km/h.
    pub min_kmh: f32,
}

#[derive(Serialize, Debug)]
pub struct Best {
    pub lap_id: i64,
    pub lap_ms: i32,
    pub sector_ms: Vec<i32>,
    /// Sum of the car's best mini-sectors (ideal.rs).
    pub ideal_ms: Option<i32>,
    /// What the car can do (simlap.rs).
    pub sim_ms: Option<i32>,
    pub top_kmh: f32,
    pub recorded_at: i64,
    pub corners: Vec<CornerTime>,
}

#[derive(Serialize, Debug)]
pub struct CarRow {
    pub car: String,
    pub laps: usize,
    pub valid_laps: usize,
    pub last_driven: i64,
    /// Null when the car has no valid timed lap here.
    pub best: Option<Best>,
}

#[derive(Serialize, Debug)]
pub struct TrackPage {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub track_length_m: f32,
    /// Where the corner list came from (corners.rs: "ai", "driven", "lap", "").
    pub corner_source: &'static str,
    pub corners: Vec<TrackCorner>,
    /// Fastest best lap first; cars without a valid lap last.
    pub cars: Vec<CarRow>,
}

#[derive(Deserialize)]
pub struct TrackQuery {
    #[serde(default)]
    pub game: String,
    pub track: String,
    #[serde(default)]
    pub layout: String,
}

// ---------------------------------------------------------------- pure parts (tested)

/// Every track driven, most recently driven first.
pub fn tracks(laps: &[PlayerLap]) -> Vec<TrackRef> {
    let mut by: BTreeMap<(&str, &str, &str), (std::collections::BTreeSet<&str>, usize, i64)> = BTreeMap::new();
    for l in laps {
        let e = by.entry((&l.game, &l.track, &l.layout)).or_default();
        e.0.insert(&l.car);
        e.1 += 1;
        e.2 = e.2.max(l.recorded_at);
    }
    let mut out: Vec<TrackRef> = by
        .into_iter()
        .map(|((game, track, layout), (cars, n, last))| TrackRef { game: game.into(), track: track.into(), layout: layout.into(), cars: cars.len(), laps: n, last_driven: last })
        .collect();
    out.sort_by_key(|t| std::cmp::Reverse(t.last_driven));
    out
}

/// Per car at one track: (car, laps, valid laps, last driven, best counting lap).
pub fn per_car<'a>(laps: &'a [PlayerLap], game: &str, track: &str, layout: &str) -> Vec<(String, usize, usize, i64, Option<&'a PlayerLap>)> {
    let mut by: BTreeMap<&str, Vec<&PlayerLap>> = BTreeMap::new();
    for l in laps.iter().filter(|l| l.game == game && l.track == track && l.layout == layout) {
        by.entry(&l.car).or_default().push(l);
    }
    by.into_iter()
        .map(|(car, ls)| {
            let best = ls.iter().filter(|l| l.counts()).min_by_key(|l| (l.lap_ms, l.id)).copied();
            let last = ls.iter().map(|l| l.recorded_at).max().unwrap_or(0);
            (car.to_string(), ls.len(), ls.iter().filter(|l| l.counts()).count(), last, best)
        })
        .collect()
}

/// Margin added before and after a corner (metres): the time through a corner
/// includes its braking and its exit.
const MARGIN_M: f32 = 30.0;
/// Half-width of a corner known only by its apex (speed-trace corners), metres.
const APEX_ONLY_M: f32 = 60.0;

/// The lap-fraction window a corner's time is taken over: (from, to), from < to,
/// either of them possibly outside 0..1 when the corner crosses the line.
pub fn window(c: &TrackCorner, track_length_m: f32) -> (f32, f32) {
    let len = track_length_m.max(1.0);
    let (mut from, mut to) = if c.end > c.start { (c.start, c.end) } else if c.end < c.start { (c.start, c.end + 1.0) } else { (c.apex, c.apex) };
    let m = if c.end == c.start { APEX_ONLY_M } else { MARGIN_M } / len;
    from -= m;
    to += m;
    if from >= 1.0 {
        from -= 1.0;
        to -= 1.0;
    }
    (from, to)
}

/// Lap time from unwrapped position `from` to `to`, wrapping across the line.
fn span_ms(r: &reference::RefLap, lap_ms: i32, from: f32, to: f32) -> f32 {
    let lap = lap_ms as f32;
    if from < 0.0 {
        (lap - r.time_at(from + 1.0)) + r.time_at(to)
    } else if to > 1.0 {
        (lap - r.time_at(from)) + r.time_at(to - 1.0)
    } else {
        r.time_at(to) - r.time_at(from)
    }
}

/// Time and lowest speed through each corner of one lap. `pos` is the game's
/// lap fraction per sample, `t` the lap time in ms, `speed` km/h.
pub fn corner_times(corners: &[TrackCorner], track_length_m: f32, lap_ms: i32, pos: &[f32], t: &[f32], speed: &[f32]) -> Vec<CornerTime> {
    let Some(r) = reference::RefLap::new(0, lap_ms, pos, t) else { return Vec::new() };
    corners
        .iter()
        .filter_map(|c| {
            let (from, to) = window(c, track_length_m);
            let ms = span_ms(&r, lap_ms, from, to).round() as i32;
            let w = to - from;
            let min = pos
                .iter()
                .zip(speed)
                .filter(|&(&p, _)| (p - from).rem_euclid(1.0) <= w)
                .map(|(_, &v)| v)
                .fold(f32::INFINITY, f32::min);
            (ms > 0 && min.is_finite()).then_some(CornerTime { n: c.n, ms, min_kmh: (min * 10.0).round() / 10.0 })
        })
        .collect()
}

// ---------------------------------------------------------------- with the database

fn col(name: &str) -> usize {
    recorder::FIELDS.iter().position(|f| *f == name).unwrap_or(0)
}

fn ideal_of(conn: &rusqlite::Connection, ctx: &Context) -> Option<i32> {
    let laps: Vec<ideal::LapInput> = store::valid_laps(conn, ctx)
        .ok()?
        .into_iter()
        .filter_map(|(id, ms, sectors, blob)| {
            let cols = recorder::decode_columns(&blob);
            Some(ideal::LapInput { id, lap_ms: ms, sector_ms: sectors, reference: reference::RefLap::new(id, ms, &cols[col("pos")], &cols[col("t_ms")])? })
        })
        .collect();
    ideal::compute(&laps, ideal::mini_sector_count(ctx.track_length_m), None).ideal_ms
}

fn build(conn: &rusqlite::Connection, ac_root: &std::path::Path, q: &TrackQuery) -> Result<TrackPage, StatusCode> {
    let laps = store::player_laps(conn).map_err(|e| {
        eprintln!("laptrace-server: reading laps failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let rows = per_car(&laps, &q.game, &q.track, &q.layout);
    if rows.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    let shared = corners::for_track(conn, &q.game, &q.track, &q.layout);
    let track_length_m = rows.iter().filter_map(|r| r.4).map(|l| l.track_length_m).find(|&m| m > 0.0).unwrap_or_else(|| {
        laps.iter().filter(|l| l.game == q.game && l.track == q.track && l.layout == q.layout).map(|l| l.track_length_m).fold(0.0, f32::max)
    });
    let mut cars: Vec<CarRow> = rows
        .into_iter()
        .map(|(car, n, valid, last, best)| {
            let best = best.and_then(|b| {
                let (ctx, _, blob) = store::lap_with_context(conn, b.id).ok()??;
                let cols = recorder::decode_columns(&blob);
                let speed = &cols[col("speed_kmh")];
                let top = speed.iter().copied().fold(0.0f32, f32::max);
                Some(Best {
                    lap_id: b.id,
                    lap_ms: b.lap_ms,
                    sector_ms: b.sector_ms.clone(),
                    ideal_ms: ideal_of(conn, &ctx),
                    sim_ms: simlap::compute(conn, ac_root, b.id).ok().map(|(s, _)| s.lap_ms),
                    top_kmh: (top * 10.0).round() / 10.0,
                    recorded_at: b.recorded_at,
                    corners: corner_times(&shared.corners, track_length_m, b.lap_ms, &cols[col("pos")], &cols[col("t_ms")], speed),
                })
            });
            CarRow { car, laps: n, valid_laps: valid, last_driven: last, best }
        })
        .collect();
    cars.sort_by_key(|c| (c.best.as_ref().map_or(i32::MAX, |b| b.lap_ms), std::cmp::Reverse(c.last_driven)));
    Ok(TrackPage {
        game: q.game.clone(),
        track: q.track.clone(),
        layout: q.layout.clone(),
        track_length_m,
        corner_source: shared.source,
        corners: shared.corners.clone(),
        cars,
    })
}

// ---------------------------------------------------------------- HTTP

/// GET /api/tracks: every track the player drove, most recent first.
pub async fn tracks_json(State(app): State<Shared>) -> Result<Json<Vec<TrackRef>>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps = store::player_laps(&conn).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(tracks(&laps)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// GET /api/track?game=&track=&layout=: each car's best lap at that track.
pub async fn track_json(State(app): State<Shared>, Query(q): Query<TrackQuery>) -> Result<Json<TrackPage>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        build(&conn, &app.ac_root, &q).map(Json)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap(id: i64, track: &str, car: &str, at: i64, ms: i32, valid: bool) -> PlayerLap {
        PlayerLap {
            id,
            game: "evo".into(),
            track: track.into(),
            layout: "GP".into(),
            car: car.into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 4500.0,
            recorded_at: at,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn corner(n: u32, start: f32, apex: f32, end: f32) -> TrackCorner {
        TrackCorner { n, apex, start, end, dir: "L", min_radius: 50.0 }
    }

    #[test]
    fn tracks_are_most_recent_first_with_car_counts() {
        let laps = vec![lap(1, "Kyalami", "m4", 10, 1, true), lap(2, "Kyalami", "296", 30, 1, true), lap(3, "Monza", "m4", 20, 1, true), lap(4, "Kyalami", "m4", 40, 1, false)];
        let t = tracks(&laps);
        assert_eq!(t.iter().map(|t| (t.track.as_str(), t.cars, t.laps, t.last_driven)).collect::<Vec<_>>(), vec![("Kyalami", 2, 3, 40), ("Monza", 1, 1, 20)]);
    }

    #[test]
    fn per_car_best_is_the_fastest_valid_timed_lap() {
        let mut out = lap(5, "Kyalami", "m4", 50, 90_000, true);
        out.kind = "outlap".into();
        let laps = vec![
            lap(1, "Kyalami", "m4", 10, 112_000, true),
            lap(2, "Kyalami", "m4", 20, 110_000, false),
            lap(3, "Kyalami", "m4", 30, 111_500, true),
            lap(4, "Kyalami", "r8", 40, 115_000, false),
            out,
            lap(6, "Monza", "m4", 60, 100_000, true),
        ];
        let rows = per_car(&laps, "evo", "Kyalami", "GP");
        let m4 = rows.iter().find(|r| r.0 == "m4").unwrap();
        assert_eq!((m4.1, m4.2, m4.3, m4.4.map(|l| l.id)), (4, 2, 50, Some(3)));
        let r8 = rows.iter().find(|r| r.0 == "r8").unwrap();
        assert_eq!((r8.1, r8.2), (1, 0));
        assert!(r8.4.is_none(), "an invalid-only car has no best lap");
        assert!(per_car(&laps, "evo", "Nowhere", "GP").is_empty());
    }

    #[test]
    fn window_adds_margins_and_wraps_across_the_line() {
        let (f, t) = window(&corner(1, 0.2, 0.25, 0.3), 1000.0);
        assert!((f - 0.17).abs() < 1e-5 && (t - 0.33).abs() < 1e-5);
        // Across the line: start 0.98, end 0.02.
        let (f, t) = window(&corner(2, 0.98, 0.0, 0.02), 1000.0);
        assert!((f - 0.95).abs() < 1e-5 && (t - 1.05).abs() < 1e-5, "{f} {t}");
        // Apex only.
        let (f, t) = window(&corner(3, 0.5, 0.5, 0.5), 1000.0);
        assert!((f - 0.44).abs() < 1e-5 && (t - 0.56).abs() < 1e-5);
    }

    /// A 100 s lap at constant pace over 1000 samples, slowing to 80 km/h around 0.5.
    fn even_lap() -> (Vec<f32>, Vec<f32>, Vec<f32>) {
        let n = 1000;
        let pos: Vec<f32> = (0..n).map(|i| i as f32 / n as f32).collect();
        let t: Vec<f32> = pos.iter().map(|p| p * 100_000.0).collect();
        let speed: Vec<f32> = pos.iter().map(|p| 200.0 - 120.0 * (-((p - 0.5) / 0.02).powi(2)).exp()).collect();
        (pos, t, speed)
    }

    #[test]
    fn corner_time_and_min_speed() {
        let (pos, t, speed) = even_lap();
        let c = corner_times(&[corner(1, 0.45, 0.5, 0.55), corner(2, 0.1, 0.12, 0.14)], 1000.0, 100_000, &pos, &t, &speed);
        assert_eq!(c.len(), 2);
        // 0.42..0.58 of a 100 s lap = 16 s.
        assert!((c[0].ms - 16_000).abs() <= 20, "{c:?}");
        assert!((c[0].min_kmh - 80.0).abs() < 0.5, "{c:?}");
        assert!((c[1].ms - 10_000).abs() <= 20, "{c:?}");
        assert!(c[1].min_kmh > 199.0);
    }

    #[test]
    fn a_corner_across_the_line_counts_both_ends() {
        let (pos, t, speed) = even_lap();
        let c = corner_times(&[corner(1, 0.98, 0.0, 0.02)], 1000.0, 100_000, &pos, &t, &speed);
        // 0.95..1.05 = 10 s.
        assert!((c[0].ms - 10_000).abs() <= 120, "{c:?}");
    }
}
