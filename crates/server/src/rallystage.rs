//! AC Rally stages (#76): the runs of each stage, with split times.
//!
//! rally.rs stores one stage run as one lap with game `rally` (the track is the
//! stage: "location stage" from the static page, layout empty). This module
//! reads those back per stage:
//!
//! - `GET /api/stages`: every stage driven, with its run count, best run and
//!   last drive (no samples decoded).
//! - `GET /api/stages/runs?track=&layout=&every=`: one stage's runs, fastest
//!   first, each with its split times. Splits are every 10% of the stage by
//!   default, or every `every` metres (the page offers 1 km).
//!
//! A split time is read from the run's own samples: the stage clock where the
//! distance along the stage (pos × stage length) first reaches the split, so it
//! does not depend on the game publishing sectors (it publishes none).
//!
//! Only finished runs are here: the recorder drops a run that is restarted
//! before the finish. Surface (gravel, tarmac...) is not published by the game;
//! see docs/ac-rally.md.

use crate::{recorder, store, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

pub const GAME: &str = "rally";
/// Splits per stage by default (every 10% of its length).
pub const DEFAULT_SPLITS: usize = 10;
/// Fewest and most splits the `every` parameter may give.
const MIN_EVERY_M: f32 = 100.0;
const MAX_SPLITS: usize = 100;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BestRun {
    pub id: i64,
    pub ms: i32,
    pub car: String,
    pub driver: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StageSummary {
    pub track: String,
    pub layout: String,
    pub length_m: f32,
    pub runs: usize,
    pub cars: usize,
    /// The player's fastest valid run (any car).
    pub best: Option<BestRun>,
    pub last_driven: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Run {
    pub id: i64,
    pub car: String,
    pub driver: String,
    pub source: String,
    pub ms: i32,
    pub valid: bool,
    pub recorded_at: i64,
    /// Stage clock at each split point (cumulative ms); the last is the finish.
    /// None where the run has no samples that far (should not happen for a finished run).
    pub splits: Vec<Option<i32>>,
    /// Fastest valid run of the player on this stage.
    pub best: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StageRuns {
    pub track: String,
    pub layout: String,
    pub length_m: f32,
    /// Distance of each split point, metres; the last is the finish.
    pub split_m: Vec<f32>,
    /// Fastest runs first.
    pub runs: Vec<Run>,
    /// Fastest time of each segment (between split points) over the valid runs.
    pub best_segments: Vec<Option<i32>>,
}

/// Split points: every `every_m` metres (or every 10%), the finish last.
pub fn split_points(length_m: f32, every_m: Option<f32>) -> Vec<f32> {
    if length_m <= 0.0 {
        return Vec::new();
    }
    let step = match every_m {
        Some(e) if e.is_finite() => e.max(MIN_EVERY_M).max(length_m / MAX_SPLITS as f32),
        _ => length_m / DEFAULT_SPLITS as f32,
    };
    let mut pts = Vec::new();
    let mut d = step;
    // A point closer than a fifth of a step to the finish merges into it.
    while d < length_m - step * 0.2 {
        pts.push(d);
        d += step;
    }
    pts.push(length_m);
    pts
}

/// Stage clock where the run first reaches each distance: interpolated between
/// samples; the finish (last point) is the run's recorded time.
pub fn split_times(t_ms: &[f32], pos: &[f32], length_m: f32, points: &[f32], run_ms: i32) -> Vec<Option<i32>> {
    let mut out = Vec::with_capacity(points.len());
    let mut i = 0;
    for (k, &d) in points.iter().enumerate() {
        if k + 1 == points.len() {
            out.push(Some(run_ms));
            break;
        }
        let mut hit = None;
        while i < pos.len().min(t_ms.len()) {
            let di = pos[i] * length_m;
            if di >= d {
                hit = Some(if i == 0 {
                    t_ms[0]
                } else {
                    let d0 = pos[i - 1] * length_m;
                    let f = if di > d0 { (d - d0) / (di - d0) } else { 1.0 };
                    t_ms[i - 1] + f * (t_ms[i] - t_ms[i - 1])
                });
                break;
            }
            i += 1;
        }
        out.push(hit.map(|t| t.round() as i32));
    }
    out
}

/// Segment times from cumulative splits.
pub fn segments(splits: &[Option<i32>]) -> Vec<Option<i32>> {
    let mut prev = Some(0);
    splits
        .iter()
        .map(|s| {
            let seg = match (prev, *s) {
                (Some(a), Some(b)) => Some(b - a),
                _ => None,
            };
            prev = *s;
            seg
        })
        .collect()
}

pub fn summaries(conn: &Connection) -> rusqlite::Result<Vec<StageSummary>> {
    let mut stmt = conn.prepare(
        "SELECT id, track, layout, car, driver, source, lap_ms, valid, track_length_m, recorded_at FROM laps
          WHERE game = ?1 AND kind = 'timed' AND excluded = 0 ORDER BY recorded_at DESC, id DESC",
    )?;
    type Row = (i64, String, String, String, String, String, i32, bool, f32, i64);
    let rows: Vec<Row> = stmt
        .query_map([GAME], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out: Vec<StageSummary> = Vec::new();
    let mut cars: Vec<Vec<String>> = Vec::new();
    for (id, track, layout, car, driver, source, ms, valid, len, at) in rows {
        let k = match out.iter().position(|s| s.track == track && s.layout == layout) {
            Some(k) => k,
            None => {
                out.push(StageSummary { track: track.clone(), layout: layout.clone(), length_m: len, runs: 0, cars: 0, best: None, last_driven: at });
                cars.push(Vec::new());
                out.len() - 1
            }
        };
        let s = &mut out[k];
        s.runs += 1;
        if !cars[k].contains(&car) {
            cars[k].push(car.clone());
            s.cars += 1;
        }
        if valid && source == "player" && s.best.as_ref().is_none_or(|b| ms < b.ms) {
            s.best = Some(BestRun { id, ms, car, driver });
        }
    }
    Ok(out)
}

pub fn stage_runs(conn: &Connection, track: &str, layout: &str, every_m: Option<f32>) -> rusqlite::Result<Option<StageRuns>> {
    let mut stmt = conn.prepare(
        "SELECT id, car, driver, source, lap_ms, valid, track_length_m, recorded_at, samples FROM laps
          WHERE game = ?1 AND track = ?2 AND layout = ?3 AND kind = 'timed' AND excluded = 0
          ORDER BY lap_ms, id",
    )?;
    type Row = (i64, String, String, String, i32, bool, f32, i64, Vec<u8>);
    let rows: Vec<Row> = stmt
        .query_map(params![GAME, track, layout], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if rows.is_empty() {
        return Ok(None);
    }
    // The stage length as the game reported it; the latest run wins if it ever changed.
    let length_m = rows.iter().max_by_key(|r| r.7).map_or(0.0, |r| r.6);
    let split_m = split_points(length_m, every_m);
    let best_id = rows.iter().filter(|r| r.5 && r.3 == "player").min_by_key(|r| (r.4, r.0)).map(|r| r.0);
    let runs: Vec<Run> = rows
        .into_iter()
        .map(|(id, car, driver, source, ms, valid, _, at, blob)| {
            let cols = recorder::decode_columns(&blob);
            Run { id, car, driver, source, ms, valid, recorded_at: at, splits: split_times(&cols[0], &cols[1], length_m, &split_m, ms), best: Some(id) == best_id }
        })
        .collect();
    let mut best_segments: Vec<Option<i32>> = vec![None; split_m.len()];
    for r in runs.iter().filter(|r| r.valid) {
        for (b, s) in best_segments.iter_mut().zip(segments(&r.splits)) {
            if let Some(s) = s {
                *b = Some(b.map_or(s, |b| b.min(s)));
            }
        }
    }
    Ok(Some(StageRuns { track: track.into(), layout: layout.into(), length_m, split_m, runs, best_segments }))
}

async fn list_json(State(app): State<Shared>) -> Result<Json<Vec<StageSummary>>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        summaries(&conn).map(Json).map_err(|e| {
            eprintln!("laptrace-server: stages failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(Deserialize)]
struct RunsQuery {
    track: String,
    #[serde(default)]
    layout: String,
    every: Option<f32>,
}

async fn runs_json(State(app): State<Shared>, Query(q): Query<RunsQuery>) -> Result<Json<StageRuns>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        match stage_runs(&conn, &q.track, &q.layout, q.every) {
            Ok(Some(r)) => Ok(Json(r)),
            Ok(None) => Err(StatusCode::NOT_FOUND),
            Err(e) => {
                eprintln!("laptrace-server: stage runs failed: {e}");
                Err(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/stages", get(list_json)).route("/api/stages/runs", get(runs_json))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{FinishedLap, LapKind, Sample};
    use crate::store::{Context, LapSetup, Owner};
    use std::path::Path;

    #[test]
    fn splits_every_tenth_or_every_km() {
        let p = split_points(4800.0, None);
        assert_eq!(p.len(), 10);
        assert_eq!((p[0], p[9]), (480.0, 4800.0));
        assert_eq!(split_points(4800.0, Some(1000.0)), vec![1000.0, 2000.0, 3000.0, 4000.0, 4800.0]);
        assert_eq!(split_points(4100.0, Some(1000.0)), vec![1000.0, 2000.0, 3000.0, 4100.0], "a stub under 200 m merges into the finish");
        assert_eq!(split_points(50_000.0, Some(10.0)).len(), 100, "capped");
        assert!(split_points(0.0, None).is_empty());
    }

    #[test]
    fn split_times_interpolate_and_end_on_the_run_time() {
        // 1000 m at 20 m/s: pos 0..1 over 50 s, a sample every 2 s.
        let t: Vec<f32> = (0..=25).map(|i| i as f32 * 2000.0).collect();
        let pos: Vec<f32> = (0..=25).map(|i| i as f32 / 25.0).collect();
        let s = split_times(&t, &pos, 1000.0, &[250.0, 500.0, 1000.0], 50_123);
        assert_eq!(s, vec![Some(12_500), Some(25_000), Some(50_123)]);
        assert_eq!(segments(&s), vec![Some(12_500), Some(12_500), Some(25_123)]);
        assert_eq!(split_times(&t[..3], &pos[..3], 1000.0, &[250.0, 1000.0], 50_000), vec![None, Some(50_000)], "samples stop short");
    }

    /// A run of `ms` that spends `first_half` of its time on the first half of the stage.
    fn run(ms: i32, valid: bool, first_half: f32) -> FinishedLap {
        let n = 101;
        let ms_f = ms as f32;
        let samples = (0..n)
            .map(|i| {
                let pos = i as f32 / (n - 1) as f32;
                let t = if pos <= 0.5 { pos * 2.0 * first_half * ms_f } else { first_half * ms_f + (pos - 0.5) * 2.0 * (1.0 - first_half) * ms_f };
                Sample { t_ms: t, pos, x: pos * 100.0, z: 0.0, ..Default::default() }
            })
            .collect();
        FinishedLap {
            lap_number: 1,
            lap_ms: ms,
            sector_ms: vec![],
            valid,
            kind: LapKind::Timed,
            invalid_reason: None,
            samples,
            tyres: None,
            events: None,
            balance: None,
        }
    }

    #[test]
    fn stages_list_runs_best_and_best_segments() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let ctx = |track: &str, car: &str| Context { game: GAME.into(), track: track.into(), layout: "".into(), car: car.into(), driver: "Charlie".into(), track_length_m: 2000.0 };
        let none = LapSetup::default();
        let a = store::insert(&conn, &ctx("Fakeland Forest", "rally4"), &run(100_000, true, 0.5), &none, &Owner::player()).unwrap();
        let b = store::insert(&conn, &ctx("Fakeland Forest", "rally2"), &run(98_000, true, 0.48), &none, &Owner::player()).unwrap();
        store::insert(&conn, &ctx("Fakeland Forest", "rally2"), &run(90_000, false, 0.5), &none, &Owner::player()).unwrap();
        store::insert(&conn, &ctx("Fakeland Coast", "rally4"), &run(80_000, true, 0.5), &none, &Owner::player()).unwrap();
        // A loop lap of another game is not a stage.
        store::insert(&conn, &Context { game: "ac".into(), ..ctx("spa", "gt3") }, &run(140_000, true, 0.5), &none, &Owner::player()).unwrap();

        let list = summaries(&conn).unwrap();
        assert_eq!(list.len(), 2);
        let forest = list.iter().find(|s| s.track == "Fakeland Forest").unwrap();
        assert_eq!((forest.runs, forest.cars, forest.length_m), (3, 2, 2000.0));
        assert_eq!(forest.best.as_ref().map(|b| (b.id, b.ms)), Some((b, 98_000)), "the invalid 1:30 is not the best");

        let r = stage_runs(&conn, "Fakeland Forest", "", None).unwrap().unwrap();
        assert_eq!(r.split_m.len(), 10);
        assert_eq!(r.runs.iter().map(|r| r.ms).collect::<Vec<_>>(), vec![90_000, 98_000, 100_000], "fastest first");
        assert!(r.runs.iter().find(|x| x.id == b).unwrap().best);
        let ra = r.runs.iter().find(|x| x.id == a).unwrap();
        let near = |v: Option<i32>, want: i32| assert!(v.is_some_and(|v| (v - want).abs() <= 2), "{v:?} vs {want}");
        near(ra.splits[4], 50_000);
        // Run b is faster on the first half (47.04 s), slower on the second.
        near(r.runs.iter().find(|x| x.id == b).unwrap().splits[4], 47_040);
        near(r.best_segments[0], 9_408); // run b
        near(r.best_segments[9], 10_000); // run a: the invalid run's 9 s does not count
        assert!(stage_runs(&conn, "nowhere", "", None).unwrap().is_none());
    }
}
