//! Setup changes vs lap time (#206): what each setup change did.
//!
//! Per car and track, the setups the player drove (the setup lab's numbering:
//! distinct setups in order of first use, `sessions::setup_identity`), each with
//! the settings changed from the one before it, the best and median lap, and per
//! corner the entry, minimum and exit speed and the brake point, against the
//! setup before.
//!
//! **Off laps**: valid laps slower than `OFF_LAP` × the setup's best (a spin,
//! traffic, a cool-down lap) are left out of the median, the spread and the
//! corner figures, and counted.
//!
//! **Corner figures** are medians over the setup's fastest valid laps (up to
//! `CORNER_LAPS`), on the track's shared corner list (`corners`), so the turn
//! numbers match every other page. Entry and exit are the speed where the corner
//! starts and ends on that list (±`HALF_M` around the apex when the list has
//! only apexes); the brake point is `brakepoints::find`'s, in metres before the
//! apex.
//!
//! **Noise**: a setup's lap-to-lap spread is the robust standard deviation
//! (1.4826 × the median absolute deviation) of its valid laps, or the plain
//! sample standard deviation under `ROBUST_FROM` laps (the MAD of three laps is
//! one number and often near zero). A change in median is within noise when it
//! is smaller than `NOISE_Z` standard errors of the difference of two medians
//! (1.25 σ √(1/n₁ + 1/n₂), σ the larger of the two spreads), or when either
//! setup has fewer than `MIN_LAPS` valid laps. Corner figures use the same rule
//! on each figure.

use crate::brakepoints;
use crate::corners::{self, TrackCorner};
use crate::recorder;
use crate::reference;
use crate::sessions::setup_identity;
use crate::store::{self, PlayerLap};
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A valid lap slower than this share of the setup's best is an off lap.
const OFF_LAP: f64 = 1.07;
/// Fastest valid laps of a setup the corner figures are made of.
const CORNER_LAPS: usize = 8;
/// Fewer valid laps than this on either side: the change cannot be told from noise.
const MIN_LAPS: usize = 3;
/// Standard errors a change must exceed to count (≈ 95 %).
const NOISE_Z: f64 = 2.0;
/// From this many laps the spread is the robust one (MAD), below it the sample standard deviation.
const ROBUST_FROM: usize = 5;
/// Entry and exit this far either side of the apex when a corner has no start and end, metres.
const HALF_M: f32 = 60.0;

// ------------------------------------------------------------------ statistics

fn median(v: &[f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let m = s.len() / 2;
    Some(if s.len() % 2 == 1 { s[m] } else { (s[m - 1] + s[m]) / 2.0 })
}

/// Lap-to-lap spread: 1.4826 × median absolute deviation (σ for normal data,
/// robust to an off lap), or the sample standard deviation of a few laps.
fn spread(v: &[f64]) -> Option<f64> {
    if v.len() < ROBUST_FROM {
        let n = v.len() as f64;
        let mean = v.iter().sum::<f64>() / n.max(1.0);
        return (v.len() > 1).then(|| (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt());
    }
    let m = median(v)?;
    let dev: Vec<f64> = v.iter().map(|x| (x - m).abs()).collect();
    Some(1.4826 * median(&dev)?)
}

/// Summary of one figure over a setup's laps.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Figure {
    pub median: Option<f64>,
    pub spread: Option<f64>,
    pub n: usize,
}

impl Figure {
    pub fn of(v: &[f64]) -> Figure {
        Figure { median: median(v), spread: spread(v), n: v.len() }
    }
}

/// How one figure moved from the setup before, and whether that is more than noise.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Delta {
    pub delta: f64,
    /// The smallest change this pair of setups can tell from noise.
    pub noise: f64,
    pub within_noise: bool,
}

/// `b` − `a`, with the noise band of the difference of their medians.
pub fn delta(a: &Figure, b: &Figure) -> Option<Delta> {
    let d = b.median? - a.median?;
    let sigma = a.spread.unwrap_or(0.0).max(b.spread.unwrap_or(0.0));
    let inv = |f: &Figure| 1.0 / f.n.max(1) as f64;
    let noise = NOISE_Z * 1.25 * sigma * (inv(a) + inv(b)).sqrt();
    let few = a.n < MIN_LAPS || b.n < MIN_LAPS;
    Some(Delta { delta: d, noise, within_noise: few || d.abs() <= noise })
}

// ------------------------------------------------------------------ one lap's corners

/// One lap through one corner.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LapCorner {
    pub entry_kmh: Option<f64>,
    pub min_kmh: Option<f64>,
    pub exit_kmh: Option<f64>,
    /// Metres before the apex the lap went on the brake.
    pub brake_m: Option<f64>,
}

/// Speed at distance `x` (linear between samples); None outside the lap.
fn speed_at(d: &[f32], v: &[f32], x: f32) -> Option<f64> {
    if d.is_empty() || x < d[0] || x > d[d.len() - 1] {
        return None;
    }
    let i = d.partition_point(|&p| p < x);
    if i == 0 {
        return Some(v[0] as f64);
    }
    let (d0, d1) = (d[i - 1], d[i]);
    let f = if d1 > d0 { (x - d0) / (d1 - d0) } else { 1.0 };
    Some((v[i - 1] + (v[i] - v[i - 1]) * f) as f64)
}

/// Each corner of `list` on one lap. `cols` are the lap's decoded columns.
pub fn lap_corners(list: &[TrackCorner], len_m: f32, cols: &[Vec<f32>]) -> Vec<LapCorner> {
    let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i));
    let (Some(pos), Some(speed), Some(brake), Some(steer)) = (col("pos"), col("speed_kmh"), col("brake"), col("steer")) else {
        return vec![LapCorner::default(); list.len()];
    };
    let n = pos.len().min(speed.len());
    let d: Vec<f32> = reference::unwrap_positions(&pos[..n]).into_iter().map(|p| p * len_m).collect();
    let speed = &speed[..n];
    let found = brakepoints::find(list, len_m, &d, brake, steer);
    list.iter()
        .enumerate()
        .map(|(k, c)| {
            let apex = c.apex * len_m;
            let (mut start, mut end) = (c.start * len_m, c.end * len_m);
            if end - start < 1.0 && (start - end).abs() < len_m / 2.0 {
                start = apex - HALF_M;
                end = apex + HALF_M;
            }
            // A corner over the line: its start is on the lap before.
            if start > apex {
                start -= len_m;
            }
            if end < apex {
                end += len_m;
            }
            let entry_kmh = speed_at(&d, speed, start);
            let exit_kmh = speed_at(&d, speed, end);
            let min_kmh = (entry_kmh.is_some() && exit_kmh.is_some())
                .then(|| {
                    let (i0, i1) = (d.partition_point(|&p| p < start), d.partition_point(|&p| p <= end));
                    speed[i0..i1].iter().copied().fold(None, |m: Option<f32>, s| Some(m.map_or(s, |m| m.min(s))))
                })
                .flatten()
                .map(|v| v as f64);
            let brake_m = found.iter().find(|f| f.corner == k).map(|f| f.to_apex_m as f64);
            LapCorner { entry_kmh, min_kmh, exit_kmh, brake_m }
        })
        .collect()
}

// ------------------------------------------------------------------ the report

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub key: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// Settings that differ between two setups (keys in order).
pub fn changes(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> Vec<Change> {
    let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    keys.into_iter()
        .filter(|k| a.get(*k) != b.get(*k))
        .map(|k| Change { key: k.clone(), from: a.get(k).cloned(), to: b.get(k).cloned() })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CornerFx {
    pub n: u32,
    pub apex: f32,
    pub dir: &'static str,
    pub entry_kmh: Figure,
    pub min_kmh: Figure,
    pub exit_kmh: Figure,
    pub brake_m: Figure,
    /// Against the setup before (None on the first, or with no figures on one side).
    pub d_entry: Option<Delta>,
    pub d_min: Option<Delta>,
    pub d_exit: Option<Delta>,
    /// Positive = braking earlier than on the setup before.
    pub d_brake: Option<Delta>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Version {
    /// 1-based in order of first use, as the setups page numbers them.
    pub n: usize,
    pub first_used: i64,
    pub last_used: i64,
    pub laps: usize,
    pub valid_laps: usize,
    /// Valid laps left out as off laps (slower than 107 % of the best).
    pub off_laps: usize,
    pub best_ms: Option<i32>,
    pub best_lap_id: Option<i64>,
    /// Median and spread of the valid laps without the off laps, ms.
    pub lap: Figure,
    /// Settings changed from the setup before (empty on the first).
    pub changes: Vec<Change>,
    pub d_best_ms: Option<i32>,
    pub d_median: Option<Delta>,
    /// Valid laps the corner figures are made of (the fastest up to `CORNER_LAPS`).
    pub corner_laps: Vec<i64>,
    pub corners: Vec<CornerFx>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    /// Where the corner list comes from ("ai", "driven", "lap", "").
    pub corner_source: &'static str,
    pub min_laps: usize,
    pub versions: Vec<Version>,
    pub laps_without_setup: usize,
}

/// A version's laps grouped, before the corner figures.
struct Group<'a> {
    values: BTreeMap<String, String>,
    laps: Vec<&'a PlayerLap>,
}

fn groups<'a>(laps: &[&'a PlayerLap]) -> (Vec<Group<'a>>, usize) {
    let mut out: Vec<Group> = Vec::new();
    let mut without = 0;
    for l in laps {
        let Some(text) = l.setup.as_deref() else {
            without += 1;
            continue;
        };
        let v = setup_identity(text);
        match out.iter_mut().find(|g| g.values == v) {
            Some(g) => g.laps.push(l),
            None => out.push(Group { values: v, laps: vec![l] }),
        }
    }
    (out, without)
}

fn corner_fx(list: &[TrackCorner], per_lap: &[Vec<LapCorner>]) -> Vec<CornerFx> {
    list.iter()
        .enumerate()
        .map(|(k, c)| {
            let fig = |get: &dyn Fn(&LapCorner) -> Option<f64>| {
                Figure::of(&per_lap.iter().filter_map(|l| l.get(k).and_then(get)).collect::<Vec<_>>())
            };
            CornerFx {
                n: c.n,
                apex: c.apex,
                dir: c.dir,
                entry_kmh: fig(&|l| l.entry_kmh),
                min_kmh: fig(&|l| l.min_kmh),
                exit_kmh: fig(&|l| l.exit_kmh),
                brake_m: fig(&|l| l.brake_m),
                ..Default::default()
            }
        })
        .collect()
}

/// The report from the combo's laps (oldest first), the corner list, and a lap's corners by id.
pub fn build(
    combo: (&str, &str, &str, &str),
    laps: &[&PlayerLap],
    list: &[TrackCorner],
    corner_source: &'static str,
    mut lap_corners_of: impl FnMut(i64) -> Option<Vec<LapCorner>>,
) -> Report {
    let (gs, without) = groups(laps);
    let mut versions: Vec<Version> = Vec::new();
    for (i, g) in gs.iter().enumerate() {
        let mut valid: Vec<&PlayerLap> = g.laps.iter().copied().filter(|l| l.counts()).collect();
        valid.sort_by_key(|l| (l.lap_ms, l.id));
        let cut = valid.first().map_or(0.0, |l| l.lap_ms as f64 * OFF_LAP);
        let clean: Vec<&PlayerLap> = valid.iter().copied().filter(|l| l.lap_ms as f64 <= cut).collect();
        let times: Vec<f64> = clean.iter().map(|l| l.lap_ms as f64).collect();
        let corner_laps: Vec<i64> = clean.iter().take(CORNER_LAPS).map(|l| l.id).collect();
        let per_lap: Vec<Vec<LapCorner>> = if list.is_empty() { vec![] } else { corner_laps.iter().filter_map(|&id| lap_corners_of(id)).collect() };
        let mut v = Version {
            n: i + 1,
            first_used: g.laps[0].recorded_at,
            last_used: g.laps[g.laps.len() - 1].recorded_at,
            laps: g.laps.len(),
            valid_laps: valid.len(),
            off_laps: valid.len() - clean.len(),
            best_ms: valid.first().map(|l| l.lap_ms),
            best_lap_id: valid.first().map(|l| l.id),
            lap: Figure::of(&times),
            changes: vec![],
            d_best_ms: None,
            d_median: None,
            corner_laps,
            corners: if list.is_empty() { vec![] } else { corner_fx(list, &per_lap) },
        };
        if let Some(prev) = versions.last() {
            v.changes = changes(&gs[i - 1].values, &g.values);
            v.d_best_ms = v.best_ms.zip(prev.best_ms).map(|(b, a)| b - a);
            v.d_median = delta(&prev.lap, &v.lap);
            for (c, p) in v.corners.iter_mut().zip(&prev.corners) {
                c.d_entry = delta(&p.entry_kmh, &c.entry_kmh);
                c.d_min = delta(&p.min_kmh, &c.min_kmh);
                c.d_exit = delta(&p.exit_kmh, &c.exit_kmh);
                c.d_brake = delta(&p.brake_m, &c.brake_m);
            }
        }
        versions.push(v);
    }
    let (game, track, layout, car) = combo;
    Report {
        game: game.into(),
        track: track.into(),
        layout: layout.into(),
        car: car.into(),
        corner_source,
        min_laps: MIN_LAPS,
        versions,
        laps_without_setup: without,
    }
}

/// The report for one car and track from the database.
pub fn report(conn: &Connection, q: &Q) -> Result<Report, StatusCode> {
    let all = store::player_laps(conn).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let laps: Vec<&PlayerLap> = all.iter().filter(|l| l.combo() == (q.game.as_str(), q.track.as_str(), q.layout.as_str(), q.car.as_str())).collect();
    if laps.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    let list = corners::for_track(conn, &q.game, &q.track, &q.layout);
    let combo = (q.game.as_str(), q.track.as_str(), q.layout.as_str(), q.car.as_str());
    Ok(build(combo, &laps, &list.corners, list.source, |id| {
        let (ctx, _, blob) = store::lap_with_context(conn, id).ok()??;
        (ctx.track_length_m > 0.0).then(|| lap_corners(&list.corners, ctx.track_length_m, &recorder::decode_columns(&blob)))
    }))
}

#[derive(Deserialize)]
pub struct Q {
    #[serde(default)]
    game: String,
    track: String,
    #[serde(default)]
    layout: String,
    car: String,
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/setupfx", get(report_json))
}

/// GET /api/setupfx?game=&track=&layout=&car=: what each setup change did.
async fn report_json(State(app): State<Shared>, Query(q): Query<Q>) -> Result<Json<Report>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        report(&conn, &q).map(Json)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: f32 = 2000.0;

    fn lap(id: i64, ms: i32, valid: bool, setup: Option<&str>) -> PlayerLap {
        PlayerLap {
            id,
            game: "ac".into(),
            track: "magione".into(),
            layout: "".into(),
            car: "mx5".into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: LEN,
            recorded_at: id * 100_000,
            setup: setup.map(str::to_string),
            incar: None,
            tyres: None,
        }
    }

    fn corner(n: u32, apex_m: f32) -> TrackCorner {
        TrackCorner { n, apex: apex_m / LEN, start: (apex_m - 50.0) / LEN, end: (apex_m + 50.0) / LEN, dir: "R", min_radius: 40.0 }
    }

    /// A lap a sample a metre: 200 km/h, down to `min` at the apex (500 m),
    /// braking from `brake_at` m to the apex.
    fn cols(min: f32, brake_at: f32) -> Vec<Vec<f32>> {
        let d: Vec<f32> = (0..2000).map(|i| i as f32).collect();
        let speed: Vec<f32> = d.iter().map(|&x| if (x - 500.0).abs() < 100.0 { min + (200.0 - min) * (x - 500.0).abs() / 100.0 } else { 200.0 }).collect();
        let brake: Vec<f32> = d.iter().map(|&x| if x >= brake_at && x < 500.0 { 0.9 } else { 0.0 }).collect();
        let steer: Vec<f32> = d.iter().map(|&x| if (x - 500.0).abs() < 50.0 { 0.3 } else { 0.0 }).collect();
        let mut c = vec![vec![0.0; d.len()]; recorder::FIELDS.len()];
        let set = |c: &mut Vec<Vec<f32>>, name: &str, v: Vec<f32>| c[recorder::FIELDS.iter().position(|f| *f == name).unwrap()] = v;
        set(&mut c, "pos", d.iter().map(|x| x / LEN).collect());
        set(&mut c, "t_ms", d.iter().map(|x| x * 40.0).collect());
        set(&mut c, "speed_kmh", speed);
        set(&mut c, "brake", brake);
        set(&mut c, "steer", steer);
        c
    }

    #[test]
    fn median_and_spread() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
        assert_eq!(median(&[]), None);
        // One off lap does not blow up the spread.
        let s = spread(&[90_000.0, 90_100.0, 89_900.0, 90_050.0, 99_000.0]).unwrap();
        assert!(s < 200.0, "{s}");
        // A few laps: the sample standard deviation.
        assert!((spread(&[1.0, 2.0, 3.0]).unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(spread(&[5.0]), None);
    }

    #[test]
    fn noise_flags_small_changes_and_few_laps() {
        let a = Figure::of(&[90_000.0, 90_300.0, 89_700.0, 90_200.0, 89_800.0]);
        let close = Figure::of(&[89_950.0, 90_250.0, 89_650.0, 90_150.0, 89_750.0]);
        let far = Figure::of(&[89_000.0, 89_300.0, 88_700.0, 89_200.0, 88_800.0]);
        assert!(delta(&a, &close).unwrap().within_noise);
        let d = delta(&a, &far).unwrap();
        assert_eq!(d.delta, -1000.0);
        assert!(!d.within_noise, "{d:?}");
        let two = Figure::of(&[85_000.0, 85_100.0]);
        assert!(delta(&a, &two).unwrap().within_noise, "two laps cannot beat noise");
        assert_eq!(delta(&a, &Figure::default()), None);
    }

    #[test]
    fn changes_list_differing_keys() {
        let a: BTreeMap<String, String> = [("ARB_FRONT", "2"), ("WING_1", "3")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let b: BTreeMap<String, String> = [("ARB_FRONT", "1"), ("WING_1", "3"), ("CAMBER_LF", "-20")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let c = changes(&a, &b);
        assert_eq!(c, vec![
            Change { key: "ARB_FRONT".into(), from: Some("2".into()), to: Some("1".into()) },
            Change { key: "CAMBER_LF".into(), from: None, to: Some("-20".into()) },
        ]);
    }

    #[test]
    fn measures_a_lap_through_a_corner() {
        let list = vec![corner(1, 500.0)];
        let lc = lap_corners(&list, LEN, &cols(80.0, 380.0));
        let c = &lc[0];
        assert!((c.min_kmh.unwrap() - 80.0).abs() < 0.01, "{c:?}");
        // 50 m before the apex on a 100 m ramp from 200 down to 80.
        assert!((c.entry_kmh.unwrap() - 140.0).abs() < 0.5, "{c:?}");
        assert!((c.exit_kmh.unwrap() - 140.0).abs() < 0.5, "{c:?}");
        assert!((c.brake_m.unwrap() - 120.0).abs() < 1.5, "{c:?}");
    }

    #[test]
    fn apex_only_corners_use_a_window() {
        let list = vec![TrackCorner { n: 1, apex: 0.25, start: 0.25, end: 0.25, dir: "", min_radius: 0.0 }];
        let c = &lap_corners(&list, LEN, &cols(80.0, 380.0))[0];
        // 60 m either side: 200 − 120 × 0.4 = 152.
        assert!((c.entry_kmh.unwrap() - 152.0).abs() < 0.5, "{c:?}");
    }

    #[test]
    fn timeline_with_diffs_and_corner_deltas() {
        let s1 = "[ARB_FRONT]\nVALUE=2\n[CAR]\nMODEL=mx5\n";
        let s2 = "[ARB_FRONT]\nVALUE=1\n";
        let mut laps = vec![lap(1, 95_000, true, None)];
        for (i, ms) in [90_000, 90_300, 89_700, 90_200, 89_800].iter().enumerate() {
            laps.push(lap(10 + i as i64, *ms, true, Some(s1)));
        }
        laps.push(lap(20, 120_000, false, Some(s1)));
        laps.push(lap(21, 99_000, true, Some(s1))); // a spin: valid but off
        for (i, ms) in [89_000, 89_300, 88_700, 89_200, 88_800].iter().enumerate() {
            laps.push(lap(30 + i as i64, *ms, true, Some(s2)));
        }
        let refs: Vec<&PlayerLap> = laps.iter().collect();
        let list = vec![corner(1, 500.0)];
        let r = build(("ac", "magione", "", "mx5"), &refs, &list, "ai", |id| {
            // Setup 2 carries 10 km/h more at the apex and brakes 20 m later, with a little jitter.
            let j = (id % 3) as f32;
            let (min, brake) = if id >= 30 { (90.0 + j, 400.0 + j) } else { (80.0 + j, 380.0 + j) };
            Some(lap_corners(&list, LEN, &cols(min, brake)))
        });
        assert_eq!(r.laps_without_setup, 1);
        assert_eq!(r.versions.len(), 2);
        let (v1, v2) = (&r.versions[0], &r.versions[1]);
        assert!(v1.changes.is_empty() && v1.d_median.is_none());
        assert_eq!((v1.laps, v1.valid_laps, v1.off_laps, v1.best_ms, v1.best_lap_id), (7, 6, 1, Some(89_700), Some(12)));
        assert_eq!(v1.lap.median, Some(90_000.0));
        assert_eq!(v2.changes, vec![Change { key: "ARB_FRONT".into(), from: Some("2".into()), to: Some("1".into()) }]);
        assert_eq!(v2.d_best_ms, Some(-1000));
        assert!(!v2.d_median.as_ref().unwrap().within_noise);
        let c = &v2.corners[0];
        assert_eq!(c.n, 1);
        let dmin = c.d_min.as_ref().unwrap();
        assert!((dmin.delta - 10.0).abs() < 1.5 && !dmin.within_noise, "{dmin:?}");
        let db = c.d_brake.as_ref().unwrap();
        assert!((db.delta + 20.0).abs() < 2.0 && !db.within_noise, "{db:?}");
        assert_eq!(v1.corner_laps, vec![12, 14, 10, 13, 11]);
    }

    #[test]
    fn no_corner_list_still_gives_lap_times() {
        let laps = [lap(1, 90_000, true, Some("[ABS]\nVALUE=1\n")), lap(2, 89_000, true, Some("[ABS]\nVALUE=2\n"))];
        let refs: Vec<&PlayerLap> = laps.iter().collect();
        let r = build(("ac", "t", "", "c"), &refs, &[], "", |_| panic!("no corners to measure"));
        assert_eq!(r.versions.len(), 2);
        assert!(r.versions[1].corners.is_empty());
        assert!(r.versions[1].d_median.as_ref().unwrap().within_noise, "one lap each");
    }
}
