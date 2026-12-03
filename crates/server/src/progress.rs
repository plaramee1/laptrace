//! Progress over time (#53): per car/track, the PB so far and each session's
//! best and average, and where the time went between the first and the latest
//! session — per game sector when both laps have splits, else per third of
//! the lap (mini-sector times from `ideal::segment_times`). Player laps only.

use crate::sessions::{group_sessions, stats, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::{ideal, recorder, reference, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Debug, PartialEq)]
pub struct ComboRef {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    /// Unix ms of the last lap driven.
    pub last_driven: i64,
    pub sessions: usize,
}

#[derive(Serialize, Debug)]
pub struct Point {
    /// Session key (id of its first lap): links to #/sessions/{key}.
    pub key: i64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub lap_count: usize,
    pub valid_laps: usize,
    pub best_ms: Option<i32>,
    pub best_lap_id: Option<i64>,
    pub avg_ms: Option<f64>,
    /// Personal best at the end of this session (this one and every earlier one).
    pub pb_ms: Option<i32>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Part {
    pub label: String,
    pub first_ms: i32,
    pub latest_ms: i32,
    /// latest − first: negative = time found.
    pub delta_ms: i32,
}

#[derive(Serialize, Debug)]
pub struct Gain {
    pub from_key: i64,
    pub to_key: i64,
    pub from_lap_id: i64,
    pub to_lap_id: i64,
    pub from_ms: i32,
    pub to_ms: i32,
    /// to − from: negative = faster.
    pub delta_ms: i32,
    /// Sessions from the first to the latest (both counted) that have a timed valid lap.
    pub sessions: usize,
    /// "sector" (the game's splits), "third" (thirds of the lap by position) or "none".
    pub by: &'static str,
    pub parts: Vec<Part>,
}

#[derive(Serialize, Debug)]
pub struct Progress {
    /// Every car/track the player drove, most recently driven first.
    pub combos: Vec<ComboRef>,
    /// The one shown (null when there are no laps).
    pub combo: Option<ComboRef>,
    /// Oldest first.
    pub sessions: Vec<Point>,
    pub gain: Option<Gain>,
}

#[derive(Deserialize, Default)]
pub struct ProgressQuery {
    pub game: Option<String>,
    pub track: Option<String>,
    pub layout: Option<String>,
    pub car: Option<String>,
}

type Combo<'a> = (&'a str, &'a str, &'a str, &'a str);

/// Car/tracks most recently driven first, with their session counts.
pub fn combos(sessions: &[Vec<&PlayerLap>]) -> Vec<ComboRef> {
    let mut by: BTreeMap<Combo, (i64, usize)> = BTreeMap::new();
    for s in sessions {
        let e = by.entry(s[0].combo()).or_insert((i64::MIN, 0));
        e.0 = e.0.max(s[s.len() - 1].recorded_at);
        e.1 += 1;
    }
    let mut out: Vec<ComboRef> = by
        .into_iter()
        .map(|((game, track, layout, car), (last, n))| ComboRef { game: game.into(), track: track.into(), layout: layout.into(), car: car.into(), last_driven: last, sessions: n })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.last_driven));
    out
}

/// One car/track's sessions (given newest first, as `group_sessions` returns them) as chart points, oldest first.
pub fn points(sessions: &[&Vec<&PlayerLap>]) -> Vec<Point> {
    let mut pb: Option<i32> = None;
    sessions
        .iter()
        .rev()
        .map(|s| {
            let st = stats(s.iter().copied());
            if let Some(b) = st.best_ms {
                pb = Some(pb.map_or(b, |p| p.min(b)));
            }
            let first = s[0];
            Point {
                key: first.id,
                start_ms: first.recorded_at - first.lap_ms as i64,
                end_ms: s[s.len() - 1].recorded_at,
                lap_count: s.len(),
                valid_laps: s.iter().filter(|l| l.counts()).count(),
                best_ms: st.best_ms,
                best_lap_id: st.best_lap_id,
                avg_ms: st.avg_ms,
                pb_ms: pb,
            }
        })
        .collect()
}

/// The game's sector splits of two laps, when both have the same number (≥ 2)
/// and each adds up to its lap time (within 0.5 %).
pub fn sector_parts(a: &PlayerLap, b: &PlayerLap) -> Option<Vec<Part>> {
    let ok = |l: &PlayerLap| {
        let sum: i64 = l.sector_ms.iter().map(|&v| v as i64).sum();
        l.sector_ms.len() >= 2 && l.sector_ms.iter().all(|&v| v > 0) && (sum - l.lap_ms as i64).abs() as f64 <= l.lap_ms as f64 * 0.005
    };
    if a.sector_ms.len() != b.sector_ms.len() || !ok(a) || !ok(b) {
        return None;
    }
    Some(
        a.sector_ms
            .iter()
            .zip(&b.sector_ms)
            .enumerate()
            .map(|(i, (&f, &l))| Part { label: format!("sector {}", i + 1), first_ms: f, latest_ms: l, delta_ms: l - f })
            .collect(),
    )
}

pub const THIRDS: [&str; 3] = ["first third", "middle third", "last third"];

/// Thirds of the lap by track position, from each lap's time-at-position.
pub fn third_parts(a: &reference::RefLap, a_ms: i32, b: &reference::RefLap, b_ms: i32) -> Option<Vec<Part>> {
    let fa = ideal::segment_times(a, a_ms, 3);
    let fb = ideal::segment_times(b, b_ms, 3);
    if fa.iter().chain(&fb).any(|&v| v <= 0) {
        return None;
    }
    Some(fa.iter().zip(&fb).enumerate().map(|(i, (&f, &l))| Part { label: THIRDS[i].into(), first_ms: f, latest_ms: l, delta_ms: l - f }).collect())
}

/// First and latest session with a best lap, and how many sessions with one lie between them (both counted).
pub fn gain_ends(points: &[Point]) -> Option<(&Point, &Point, usize)> {
    let timed: Vec<&Point> = points.iter().filter(|p| p.best_ms.is_some()).collect();
    if timed.len() < 2 {
        return None;
    }
    Some((timed[0], timed[timed.len() - 1], timed.len()))
}

fn build(laps: &[PlayerLap], q: &ProgressQuery, load_ref: impl Fn(i64, i32) -> Option<reference::RefLap>) -> Progress {
    let all = group_sessions(laps, SESSION_GAP_MS);
    let combos = combos(&all);
    let wanted = match (&q.game, &q.track, &q.car) {
        (Some(g), Some(t), Some(c)) => combos.iter().find(|x| x.game == *g && x.track == *t && x.layout == q.layout.clone().unwrap_or_default() && x.car == *c),
        _ => None,
    }
    .or(combos.first());
    let Some(combo) = wanted else {
        return Progress { combos, combo: None, sessions: vec![], gain: None };
    };
    let key: Combo = (&combo.game, &combo.track, &combo.layout, &combo.car);
    let mine: Vec<&Vec<&PlayerLap>> = all.iter().filter(|s| s[0].combo() == key).collect();
    let pts = points(&mine);
    let gain = gain_ends(&pts).map(|(from, to, n)| {
        let (fid, tid) = (from.best_lap_id.unwrap(), to.best_lap_id.unwrap());
        let (fms, tms) = (from.best_ms.unwrap(), to.best_ms.unwrap());
        let lap = |id: i64| laps.iter().find(|l| l.id == id);
        let (by, parts) = match lap(fid).zip(lap(tid)).and_then(|(a, b)| sector_parts(a, b)) {
            Some(p) => ("sector", p),
            None => match load_ref(fid, fms).zip(load_ref(tid, tms)).and_then(|(a, b)| third_parts(&a, fms, &b, tms)) {
                Some(p) => ("third", p),
                None => ("none", vec![]),
            },
        };
        Gain { from_key: from.key, to_key: to.key, from_lap_id: fid, to_lap_id: tid, from_ms: fms, to_ms: tms, delta_ms: tms - fms, sessions: n, by, parts }
    });
    let combo = ComboRef { game: combo.game.clone(), track: combo.track.clone(), layout: combo.layout.clone(), car: combo.car.clone(), last_driven: combo.last_driven, sessions: combo.sessions };
    Progress { combos, combo: Some(combo), sessions: pts, gain }
}

/// GET /api/progress[?game=&track=&layout=&car=]: one car/track's progress
/// (the most recently driven one when none or an unknown one is asked for).
pub async fn progress_json(State(app): State<Shared>, Query(q): Query<ProgressQuery>) -> Result<Json<Progress>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps = store::player_laps(&conn).map_err(|e| {
            eprintln!("laptrace-server: reading laps failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        let load_ref = |id: i64, ms: i32| {
            let (_, _, blob) = store::lap_with_context(&conn, id).ok()??;
            let cols = recorder::decode_columns(&blob);
            reference::RefLap::new(id, ms, cols.get(1)?, cols.first()?)
        };
        Ok(Json(build(&laps, &q, load_ref)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;
    const DAY: i64 = 24 * 60 * MIN;

    fn lap(id: i64, car: &str, end_min: i64, ms: i32, sectors: Vec<i32>) -> PlayerLap {
        PlayerLap {
            id,
            game: "ac".into(),
            track: "road_america".into(),
            layout: "".into(),
            car: car.into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: sectors,
            valid: true,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 6500.0,
            recorded_at: 1_000_000_000_000 + end_min * MIN,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn no_ref(_: i64, _: i32) -> Option<reference::RefLap> {
        None
    }

    fn q(car: &str) -> ProgressQuery {
        ProgressQuery { game: Some("ac".into()), track: Some("road_america".into()), layout: None, car: Some(car.into()) }
    }

    /// Three sessions on three days; sector 2 is where most time comes from.
    fn three_days() -> Vec<PlayerLap> {
        let d = DAY / MIN;
        vec![
            lap(1, "mx5", 3, 160_000, vec![60_000, 55_000, 45_000]),
            lap(2, "mx5", 6, 159_000, vec![59_800, 54_400, 44_800]),
            lap(3, "mx5", d + 3, 158_500, vec![59_700, 54_000, 44_800]),
            lap(4, "mx5", d + 6, 159_500, vec![60_000, 54_500, 45_000]),
            lap(5, "gt3", d + 30, 120_000, vec![]),
            lap(6, "mx5", 2 * d + 3, 157_400, vec![59_500, 53_500, 44_400]),
            lap(7, "mx5", 2 * d + 6, 158_000, vec![59_600, 53_800, 44_600]),
        ]
    }

    #[test]
    fn combos_are_most_recent_first_with_session_counts() {
        let laps = three_days();
        let c = combos(&group_sessions(&laps, SESSION_GAP_MS));
        assert_eq!(c.iter().map(|c| (c.car.as_str(), c.sessions)).collect::<Vec<_>>(), vec![("mx5", 3), ("gt3", 1)]);
    }

    #[test]
    fn points_carry_the_pb_so_far_oldest_first() {
        let laps = three_days();
        let p = build(&laps, &q("mx5"), no_ref);
        let pts = &p.sessions;
        assert_eq!(pts.iter().map(|p| p.key).collect::<Vec<_>>(), vec![1, 3, 6]);
        assert_eq!(pts.iter().map(|p| p.best_ms).collect::<Vec<_>>(), vec![Some(159_000), Some(158_500), Some(157_400)]);
        assert_eq!(pts.iter().map(|p| p.pb_ms).collect::<Vec<_>>(), vec![Some(159_000), Some(158_500), Some(157_400)]);
        assert_eq!(pts[1].avg_ms, Some(159_000.0));
    }

    #[test]
    fn pb_so_far_does_not_go_back_up_on_a_slow_session() {
        let d = DAY / MIN;
        let laps = vec![lap(1, "mx5", 3, 158_000, vec![]), lap(2, "mx5", d, 160_000, vec![])];
        let p = build(&laps, &q("mx5"), no_ref);
        assert_eq!(p.sessions.iter().map(|p| p.pb_ms).collect::<Vec<_>>(), vec![Some(158_000), Some(158_000)]);
        let g = p.gain.unwrap();
        assert_eq!((g.delta_ms, g.by), (2_000, "none"));
    }

    #[test]
    fn gain_is_split_by_game_sector_between_first_and_latest_best() {
        let laps = three_days();
        let g = build(&laps, &q("mx5"), no_ref).gain.unwrap();
        assert_eq!((g.from_lap_id, g.to_lap_id, g.sessions, g.delta_ms), (2, 6, 3, -1_600));
        assert_eq!(g.by, "sector");
        assert_eq!(g.parts.iter().map(|p| p.delta_ms).collect::<Vec<_>>(), vec![-300, -900, -400]);
        assert_eq!(g.parts[1].label, "sector 2");
        assert_eq!(g.parts.iter().map(|p| p.delta_ms).sum::<i32>(), g.delta_ms, "the parts add up");
    }

    #[test]
    fn sectors_that_do_not_add_up_or_differ_in_count_are_not_used() {
        let a = lap(1, "mx5", 0, 160_000, vec![60_000, 55_000, 45_000]);
        let broken = lap(2, "mx5", 0, 159_000, vec![65_716]);
        let short = lap(3, "mx5", 0, 159_000, vec![60_000, 50_000, 40_000]);
        assert!(sector_parts(&a, &broken).is_none());
        assert!(sector_parts(&a, &short).is_none());
        assert!(sector_parts(&a, &a).is_some());
    }

    /// A 100-sample lap: time at each position, pace set per third.
    fn ref_lap(id: i64, thirds: [f32; 3]) -> (reference::RefLap, i32) {
        let pos: Vec<f32> = (0..=99).map(|i| i as f32 / 99.0).collect();
        let t: Vec<f32> = pos
            .iter()
            .map(|&p| {
                let k = ((p * 3.0).floor() as usize).min(2);
                thirds[..k].iter().sum::<f32>() + thirds[k] * (p * 3.0 - k as f32)
            })
            .collect();
        let ms = thirds.iter().sum::<f32>() as i32;
        (reference::RefLap::new(id, ms, &pos, &t).unwrap(), ms)
    }

    #[test]
    fn without_sectors_the_gain_is_split_into_thirds() {
        let d = DAY / MIN;
        let laps = vec![lap(1, "evo", 3, 100_000, vec![]), lap(2, "evo", d, 98_500, vec![])];
        let load = |id: i64, _ms: i32| Some(if id == 1 { ref_lap(1, [30_000.0, 40_000.0, 30_000.0]).0 } else { ref_lap(2, [29_800.0, 39_000.0, 29_700.0]).0 });
        let g = build(&laps, &q("evo"), load).gain.unwrap();
        assert_eq!(g.by, "third");
        let d: Vec<i32> = g.parts.iter().map(|p| p.delta_ms).collect();
        assert_eq!(d.len(), 3);
        assert!((d[0] + 200).abs() <= 2 && (d[1] + 1_000).abs() <= 2 && (d[2] + 300).abs() <= 2, "{d:?}");
        assert_eq!(d.iter().sum::<i32>(), -1_500);
        assert_eq!(g.parts[1].label, "middle third");
    }

    #[test]
    fn unknown_or_missing_combo_falls_back_to_the_latest_and_one_session_has_no_gain() {
        let laps = three_days();
        let p = build(&laps, &ProgressQuery::default(), no_ref);
        assert_eq!(p.combo.as_ref().unwrap().car, "mx5");
        let gt3 = build(&laps, &q("gt3"), no_ref);
        assert_eq!(gt3.sessions.len(), 1);
        assert!(gt3.gain.is_none());
        let other = build(&laps, &q("nope"), no_ref);
        assert_eq!(other.combo.unwrap().car, "mx5");
        let empty = build(&[], &ProgressQuery::default(), no_ref);
        assert!(empty.combo.is_none() && empty.sessions.is_empty());
    }

    #[test]
    fn a_session_without_a_valid_lap_is_a_point_without_times() {
        let d = DAY / MIN;
        let mut bad = lap(2, "mx5", d, 150_000, vec![]);
        bad.valid = false;
        let laps = vec![lap(1, "mx5", 3, 158_000, vec![]), bad, lap(3, "mx5", 2 * d, 157_000, vec![])];
        let p = build(&laps, &q("mx5"), no_ref);
        assert_eq!(p.sessions.len(), 3);
        assert_eq!(p.sessions[1].best_ms, None);
        assert_eq!(p.sessions[1].pb_ms, Some(158_000));
        assert_eq!(p.gain.unwrap().sessions, 2);
    }
}
