//! Sessions (#17) and the setup lab (#19), built from the player's stored laps.
//!
//! A session is a run of the player's laps in one game/track/layout/car with
//! no more than `SESSION_GAP_MS` between one lap ending and the next starting.
//! Its key is the id of its first lap. Setups are grouped per car/track by
//! their parsed values (metadata such as CAR.MODEL ignored).

use crate::store::{self, PlayerLap};
use crate::{setup, Shared};
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

pub const SESSION_GAP_MS: i64 = 15 * 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Stats {
    pub best_ms: Option<i32>,
    pub best_lap_id: Option<i64>,
    pub avg_ms: Option<f64>,
    /// Sample standard deviation; None with fewer than two laps.
    pub std_ms: Option<f64>,
}

/// Best, average and spread over the laps that count (valid, timed).
pub fn stats<'a>(laps: impl IntoIterator<Item = &'a PlayerLap>) -> Stats {
    let ok: Vec<&PlayerLap> = laps.into_iter().filter(|l| l.counts()).collect();
    if ok.is_empty() {
        return Stats::default();
    }
    let best = ok.iter().min_by_key(|l| (l.lap_ms, l.id)).unwrap();
    let n = ok.len() as f64;
    let avg = ok.iter().map(|l| l.lap_ms as f64).sum::<f64>() / n;
    let std = (ok.len() > 1).then(|| (ok.iter().map(|l| (l.lap_ms as f64 - avg).powi(2)).sum::<f64>() / (n - 1.0)).sqrt());
    Stats { best_ms: Some(best.lap_ms), best_lap_id: Some(best.id), avg_ms: Some(avg), std_ms: std }
}

/// The player's laps split into sessions. Each session is oldest lap first;
/// sessions come newest first.
pub fn group_sessions(laps: &[PlayerLap], gap_ms: i64) -> Vec<Vec<&PlayerLap>> {
    let mut sorted: Vec<&PlayerLap> = laps.iter().collect();
    sorted.sort_by_key(|l| (l.recorded_at, l.id));
    let mut open: BTreeMap<(&str, &str, &str, &str), Vec<&PlayerLap>> = BTreeMap::new();
    let mut done: Vec<Vec<&PlayerLap>> = Vec::new();
    for l in sorted {
        let cur = open.entry(l.combo()).or_default();
        if let Some(prev) = cur.last() {
            // Gap = from the previous lap's end to this lap's start.
            let started = l.recorded_at - l.lap_ms as i64;
            if started - prev.recorded_at > gap_ms {
                done.push(std::mem::take(cur));
            }
        }
        cur.push(l);
    }
    done.extend(open.into_values().filter(|s| !s.is_empty()));
    done.sort_by_key(|s| std::cmp::Reverse((s.last().unwrap().recorded_at, s.last().unwrap().id)));
    done
}

#[derive(Serialize)]
pub struct Session {
    /// Id of the session's first lap.
    pub key: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub track_length_m: f32,
    /// Unix ms: start of the first lap, end of the last.
    pub start_ms: i64,
    pub end_ms: i64,
    pub lap_count: usize,
    pub valid_laps: usize,
    #[serde(flatten)]
    pub stats: Stats,
    /// Left out of every stat (#90); shown greyed out, can be restored.
    pub excluded: bool,
}

fn summary(s: &[&PlayerLap]) -> Session {
    let first = s[0];
    let last = s[s.len() - 1];
    Session {
        key: first.id,
        game: first.game.clone(),
        track: first.track.clone(),
        layout: first.layout.clone(),
        car: first.car.clone(),
        track_length_m: s.iter().map(|l| l.track_length_m).fold(0.0, f32::max),
        start_ms: first.recorded_at - first.lap_ms as i64,
        end_ms: last.recorded_at,
        lap_count: s.len(),
        valid_laps: s.iter().filter(|l| l.counts()).count(),
        stats: stats(s.iter().copied()),
        excluded: false,
    }
}

/// A session counts as excluded when every one of its laps is.
pub fn is_excluded(s: &[&PlayerLap], excluded: &HashSet<i64>) -> bool {
    !s.is_empty() && s.iter().all(|l| excluded.contains(&l.id))
}

#[derive(Serialize)]
pub struct SessionLap {
    pub id: i64,
    pub lap_number: i32,
    pub lap_ms: i32,
    pub sector_ms: Vec<i32>,
    pub valid: bool,
    pub kind: String,
    pub invalid_reason: Option<String>,
    pub recorded_at: i64,
    /// Litres left at the end of the lap (from the in-car settings, when the CSP app sent them).
    pub fuel: Option<f32>,
    /// Which of the session's setups was in use (1-based), when one was recorded.
    pub setup_no: Option<usize>,
    /// Tyre and brake summary of the lap (#36), when it was stored.
    pub tyres: Option<crate::recorder::TyreSummary>,
}

#[derive(Serialize)]
pub struct SessionDetail {
    #[serde(flatten)]
    pub session: Session,
    pub laps: Vec<SessionLap>,
    /// All-time best valid lap of this car/track (any session).
    pub personal_best_id: Option<i64>,
    pub personal_best_ms: Option<i32>,
    /// How many different setups were used in the session.
    pub setups: usize,
}

fn detail(s: &[&PlayerLap], all: &[PlayerLap]) -> SessionDetail {
    let combo = s[0].combo();
    let pb = stats(all.iter().filter(|l| l.combo() == combo));
    let mut seen: Vec<BTreeMap<String, String>> = Vec::new();
    let laps = s
        .iter()
        .map(|l| {
            let setup_no = l.setup.as_deref().map(setup_identity).map(|v| match seen.iter().position(|x| *x == v) {
                Some(i) => i + 1,
                None => {
                    seen.push(v);
                    seen.len()
                }
            });
            let fuel = l.incar.as_deref().and_then(|j| serde_json::from_str::<setup::InCar>(j).ok()).map(|c| c.fuel).filter(|f| *f > 0.0);
            SessionLap {
                id: l.id,
                lap_number: l.lap_number,
                lap_ms: l.lap_ms,
                sector_ms: l.sector_ms.clone(),
                valid: l.valid,
                kind: l.kind.clone(),
                invalid_reason: l.invalid_reason.clone(),
                recorded_at: l.recorded_at,
                fuel,
                setup_no,
                tyres: l.tyres.clone(),
            }
        })
        .collect();
    SessionDetail { session: summary(s), laps, personal_best_id: pb.best_lap_id, personal_best_ms: pb.best_ms, setups: seen.len() }
}

/// The settings that make a setup what it is: parsed values without metadata keys (CAR.MODEL...).
pub fn setup_identity(text: &str) -> BTreeMap<String, String> {
    setup::parse(text).into_iter().filter(|(k, _)| !k.contains('.')).collect()
}

#[derive(Serialize)]
pub struct SetupGroup {
    /// 1-based, in order of first use.
    pub n: usize,
    pub values: BTreeMap<String, String>,
    pub laps: usize,
    pub valid_laps: usize,
    #[serde(flatten)]
    pub stats: Stats,
    pub first_used: i64,
    pub last_used: i64,
}

#[derive(Serialize)]
pub struct ComboSetups {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub setups: Vec<SetupGroup>,
    /// Laps of this car/track with no setup recorded (before setup capture, or without the CSP app).
    pub laps_without_setup: usize,
    pub last_driven: i64,
}

/// Distinct setups per car/track, in order of first use; car/tracks most recently driven first.
pub fn group_setups(laps: &[PlayerLap]) -> Vec<ComboSetups> {
    let mut by_combo: BTreeMap<(&str, &str, &str, &str), Vec<&PlayerLap>> = BTreeMap::new();
    for l in laps {
        by_combo.entry(l.combo()).or_default().push(l);
    }
    let mut out: Vec<ComboSetups> = by_combo
        .into_iter()
        .filter_map(|((game, track, layout, car), mut ls)| {
            ls.sort_by_key(|l| (l.recorded_at, l.id));
            let mut groups: Vec<(BTreeMap<String, String>, Vec<&PlayerLap>)> = Vec::new();
            let mut without = 0;
            for l in &ls {
                let Some(text) = l.setup.as_deref() else {
                    without += 1;
                    continue;
                };
                let v = setup_identity(text);
                match groups.iter_mut().find(|(g, _)| *g == v) {
                    Some((_, members)) => members.push(l),
                    None => groups.push((v, vec![l])),
                }
            }
            if groups.is_empty() {
                return None;
            }
            let setups = groups
                .into_iter()
                .enumerate()
                .map(|(i, (values, members))| SetupGroup {
                    n: i + 1,
                    values,
                    laps: members.len(),
                    valid_laps: members.iter().filter(|l| l.counts()).count(),
                    stats: stats(members.iter().copied()),
                    first_used: members[0].recorded_at,
                    last_used: members[members.len() - 1].recorded_at,
                })
                .collect();
            Some(ComboSetups {
                game: game.into(),
                track: track.into(),
                layout: layout.into(),
                car: car.into(),
                setups,
                laps_without_setup: without,
                last_driven: ls.last().map(|l| l.recorded_at).unwrap_or(0),
            })
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.last_driven));
    out
}

// ------------------------------------------------------------------ routes

async fn with_laps<T: Send + 'static>(app: Shared, f: impl FnOnce(Vec<PlayerLap>) -> Result<T, StatusCode> + Send + 'static) -> Result<T, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps = store::player_laps(&conn).map_err(|e| {
            eprintln!("laptrace-server: reading laps failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        f(laps)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// Every player lap, excluded ones too, with the excluded ids (#90).
async fn with_all_laps<T: Send + 'static>(app: Shared, f: impl FnOnce(Vec<PlayerLap>, HashSet<i64>) -> Result<T, StatusCode> + Send + 'static) -> Result<T, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let (laps, ex) = store::player_laps_with_excluded(&conn).map_err(|e| {
            eprintln!("laptrace-server: reading laps failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        f(laps, ex)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// Every session, excluded ones flagged, newest first.
pub fn list_all(laps: &[PlayerLap], ex: &HashSet<i64>) -> Vec<Session> {
    group_sessions(laps, SESSION_GAP_MS)
        .iter()
        .map(|s| Session { excluded: is_excluded(s, ex), ..summary(s) })
        .collect()
}

/// One session (excluded or not); its all-time best is over the laps that count.
pub fn detail_of(laps: &[PlayerLap], ex: &HashSet<i64>, key: i64) -> Option<SessionDetail> {
    let groups = group_sessions(laps, SESSION_GAP_MS);
    let s = groups.iter().find(|s| s[0].id == key)?;
    let counting: Vec<PlayerLap> = laps.iter().filter(|l| !ex.contains(&l.id)).cloned().collect();
    let mut d = detail(s, &counting);
    d.session.excluded = is_excluded(s, ex);
    Some(d)
}

/// GET /api/sessions: every session, newest first (excluded ones flagged).
pub async fn list_json(State(app): State<Shared>) -> Result<Json<Vec<Session>>, StatusCode> {
    with_all_laps(app, |laps, ex| Ok(Json(list_all(&laps, &ex)))).await
}

/// GET /api/sessions/{key}: one session with its laps.
pub async fn detail_json(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<SessionDetail>, StatusCode> {
    with_all_laps(app, move |laps, ex| detail_of(&laps, &ex, key).map(Json).ok_or(StatusCode::NOT_FOUND)).await
}

/// GET /api/setups: distinct setups per car/track.
pub async fn setups_json(State(app): State<Shared>) -> Result<Json<Vec<ComboSetups>>, StatusCode> {
    with_laps(app, |laps| Ok(Json(group_setups(&laps)))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn lap(id: i64, car: &str, end_min: i64, ms: i32, valid: bool) -> PlayerLap {
        PlayerLap {
            id,
            game: "ac".into(),
            track: "lime_rock".into(),
            layout: "".into(),
            car: car.into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 2400.0,
            recorded_at: 1_000_000_000 + end_min * MIN,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    #[test]
    fn splits_sessions_on_a_long_gap_and_per_car() {
        let laps = vec![
            lap(1, "mx5", 1, 60_000, true),
            lap(2, "mx5", 2, 58_000, true),
            lap(3, "mx5", 3, 62_000, false),
            lap(4, "gt3", 4, 50_000, true), // another car in between: its own session
            lap(5, "mx5", 5, 59_000, true), // 2 min after lap 3 ended: same session
            lap(6, "mx5", 22, 57_000, true), // 16 min gap: new session
            lap(7, "mx5", 23, 57_500, true),
        ];
        let s = group_sessions(&laps, SESSION_GAP_MS);
        let ids: Vec<Vec<i64>> = s.iter().map(|s| s.iter().map(|l| l.id).collect()).collect();
        assert_eq!(ids, vec![vec![6, 7], vec![1, 2, 3, 5], vec![4]], "newest first");
        let first = summary(&s[1]);
        assert_eq!(first.key, 1);
        assert_eq!(first.lap_count, 4);
        assert_eq!(first.valid_laps, 3);
        assert_eq!(first.stats.best_ms, Some(58_000));
        assert_eq!(first.stats.best_lap_id, Some(2));
        assert_eq!(first.stats.avg_ms, Some(59_000.0), "the invalid lap is left out");
        assert!((first.stats.std_ms.unwrap() - 1000.0).abs() < 1e-6);
        assert_eq!(first.start_ms, laps[0].recorded_at - 60_000);
    }

    #[test]
    fn gap_is_measured_from_lap_end_to_next_lap_start() {
        // A 20-minute lap ending 21 min after the previous one: only 1 min of gap.
        let laps = vec![lap(1, "mx5", 0, 60_000, true), lap(2, "mx5", 21, 20 * 60_000, false)];
        assert_eq!(group_sessions(&laps, SESSION_GAP_MS).len(), 1);
    }

    #[test]
    fn stats_need_a_counting_lap() {
        let mut out = lap(1, "mx5", 0, 40_000, true);
        out.kind = "outlap".into();
        let mut partial = lap(4, "mx5", 0, 30_000, false);
        partial.kind = "partial".into();
        let laps = vec![out, partial, lap(2, "mx5", 1, 61_000, false)];
        assert_eq!(stats(&laps), Stats::default());
        let one = vec![lap(3, "mx5", 0, 61_000, true)];
        assert_eq!(stats(&one).std_ms, None);
    }

    #[test]
    fn session_detail_numbers_setups_and_reads_fuel() {
        let mut a = lap(1, "mx5", 1, 60_000, true);
        a.setup = Some("[CAR]\nMODEL=mx5\n[PRESSURE_LF]\nVALUE=26\n".into());
        a.incar = Some(r#"{"brake_bias":0.6,"tc":1,"abs":1,"engine_brake":0,"diff_preload":0,"diff_coast":0,"diff_power":0,"fuel_per_lap":2.1,"tc_modes":1,"abs_modes":1,"engine_brake_count":0,"fuel":30.5}"#.into());
        let mut b = lap(2, "mx5", 2, 59_000, true);
        b.setup = Some("[PRESSURE_LF]\nVALUE=27\n".into());
        let mut c = lap(3, "mx5", 3, 59_500, true);
        c.setup = Some("[PRESSURE_LF]\nVALUE=26\n[CAR]\nMODEL=other_name\n".into());
        let older_pb = lap(9, "mx5", -600, 55_000, true);
        let all = vec![older_pb, a, b, c];
        let groups = group_sessions(&all, SESSION_GAP_MS);
        let d = detail(&groups[0], &all);
        assert_eq!(d.session.key, 1);
        assert_eq!(d.laps.iter().map(|l| l.setup_no).collect::<Vec<_>>(), vec![Some(1), Some(2), Some(1)]);
        assert_eq!(d.setups, 2);
        assert_eq!(d.laps[0].fuel, Some(30.5));
        assert_eq!(d.laps[1].fuel, None);
        assert_eq!(d.personal_best_id, Some(9));
    }

    #[test]
    fn groups_setups_per_car_in_order_of_first_use() {
        let with = |mut l: PlayerLap, text: &str| {
            l.setup = Some(text.into());
            l
        };
        let laps = vec![
            lap(1, "mx5", 1, 61_000, true), // no setup recorded
            with(lap(2, "mx5", 2, 60_000, true), "[WING_1]\nVALUE=3\n[CAR]\nMODEL=a\n"),
            with(lap(3, "mx5", 3, 59_000, true), "[WING_1]\nVALUE=4\n"),
            with(lap(4, "mx5", 4, 58_000, false), "[WING_1]\nVALUE=4\n"),
            with(lap(5, "mx5", 5, 60_500, true), "[CAR]\nMODEL=b\n[WING_1]\nVALUE=3\n"),
            with(lap(6, "gt3", 0, 50_000, true), "[WING_1]\nVALUE=9\n"),
            lap(7, "f40", 9, 70_000, true), // a car with no setups at all is left out
        ];
        let g = group_setups(&laps);
        assert_eq!(g.iter().map(|c| c.car.as_str()).collect::<Vec<_>>(), vec!["mx5", "gt3"], "most recently driven first");
        let mx5 = &g[0];
        assert_eq!(mx5.laps_without_setup, 1);
        assert_eq!(mx5.setups.len(), 2, "metadata keys do not make a new setup");
        let (s1, s2) = (&mx5.setups[0], &mx5.setups[1]);
        assert_eq!((s1.n, s1.laps, s1.valid_laps), (1, 2, 2));
        assert_eq!(s1.values.get("WING_1").map(String::as_str), Some("3"));
        assert_eq!(s1.stats.best_ms, Some(60_000));
        assert_eq!(s1.stats.avg_ms, Some(60_250.0));
        assert_eq!(s1.last_used, laps[4].recorded_at);
        assert_eq!((s2.n, s2.laps, s2.valid_laps), (2, 2, 1));
        assert_eq!(s2.stats.best_lap_id, Some(3));
    }

    #[test]
    fn player_laps_skip_other_drivers() {
        use crate::recorder::{FinishedLap, LapKind, Sample};
        let conn = store::open(std::path::Path::new(":memory:")).unwrap();
        let ctx = store::Context { game: "ac".into(), track: "spa".into(), layout: "".into(), car: "gt3".into(), driver: "".into(), track_length_m: 7004.0 };
        let fl = FinishedLap { lap_number: 1, lap_ms: 140_000, sector_ms: vec![1, 2], valid: true, kind: LapKind::Timed, invalid_reason: None, samples: vec![Sample::default(); 2], tyres: None, events: None, balance: None };
        let setup = store::LapSetup { text: Some("[ABS]\nVALUE=2\n".into()), incar: None };
        let mine = store::insert(&conn, &ctx, &fl, &setup, &store::Owner::player()).unwrap();
        store::insert(&conn, &ctx, &fl, &store::LapSetup::default(), &store::Owner { source: "ai", tag: Some("fastest".into()) }).unwrap();
        let laps = store::player_laps(&conn).unwrap();
        assert_eq!(laps.len(), 1);
        assert_eq!(laps[0].id, mine);
        assert_eq!(laps[0].sector_ms, vec![1, 2]);
        assert_eq!(laps[0].setup.as_deref(), Some("[ABS]\nVALUE=2\n"));
        assert_eq!(group_setups(&laps)[0].setups.len(), 1);
    }
}
