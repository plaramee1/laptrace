//! Weekly summary (#106): one week (Monday to Sunday, the browser's time zone)
//! of driving — sessions, laps and time driven, PBs set, progress per car and
//! track, the corners that improved most and those still costing the most
//! against the simulated lap, consistency against the last week the car/track
//! was driven, goals met and races — plus every earlier week with driving.
//!
//! Excluded sessions (#90) count for nothing: laps come from
//! `store::player_laps`, races and goals that fall in an excluded session are
//! dropped. Player laps only.

use crate::goals::{Goal, GoalView, Target};
use crate::races::{self, Race, SessionSpan};
use crate::reference::RefLap;
use crate::sessions::{group_sessions, is_excluded, stats, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::{recorder, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

pub const DAY_MS: i64 = 24 * 3_600_000;
pub const WEEK_MS: i64 = 7 * DAY_MS;

/// Start (unix ms) of the Monday-to-Sunday week holding `ms`, for a clock
/// `tz_min` minutes east of UTC.
pub fn week_start(ms: i64, tz_min: i64) -> i64 {
    let off = tz_min * 60_000;
    let days = (ms + off).div_euclid(DAY_MS);
    // 1970-01-01 was a Thursday: Monday is (days + 3) % 7 == 0.
    let monday = days - (days + 3).rem_euclid(7);
    monday * DAY_MS - off
}

/// When a lap started (sessions and weeks go by it).
fn started(l: &PlayerLap) -> i64 {
    l.recorded_at - l.lap_ms as i64
}

#[derive(Serialize, Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub sessions: usize,
    pub laps: usize,
    pub valid_laps: usize,
    /// Sum of every lap's time, invalid ones too.
    pub driven_ms: i64,
    /// Laps that beat the PB of their car/track at the time (a first lap there is not one).
    pub pbs: usize,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct WeekRef {
    pub start_ms: i64,
    #[serde(flatten)]
    pub totals: Totals,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct CornerRow {
    /// Turn number from the track's shared list (crate::corners).
    pub n: u32,
    pub dir: &'static str,
    /// Time through the corner, best lap of the week minus the best lap before it (negative = faster).
    pub vs_before_ms: Option<i32>,
    /// Best lap of the week minus the simulated lap through the corner (positive = time left).
    pub vs_sim_ms: Option<i32>,
}

#[derive(Serialize, Debug, Clone)]
pub struct ComboWeek {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    #[serde(flatten)]
    pub totals: Totals,
    pub best_ms: Option<i32>,
    pub best_lap_id: Option<i64>,
    /// PB before the week (None: first time on this car/track, or no valid lap before).
    pub pb_before_ms: Option<i32>,
    pub pb_before_lap_id: Option<i64>,
    pub avg_ms: Option<f64>,
    pub std_ms: Option<f64>,
    /// The last earlier week this car/track was driven: its start, average and spread.
    pub prev_week_ms: Option<i64>,
    pub prev_avg_ms: Option<f64>,
    pub prev_std_ms: Option<f64>,
    /// Simulated lap time for the week's best lap's car/track, when it could be made.
    pub sim_ms: Option<i32>,
    pub corners: Vec<CornerRow>,
}

#[derive(Serialize, Debug, Clone)]
pub struct SessionRef {
    pub key: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub laps: usize,
    pub best_ms: Option<i32>,
}

#[derive(Serialize, Debug, Clone)]
pub struct WeekGoal {
    #[serde(flatten)]
    pub view: GoalView,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
}

#[derive(Serialize, Debug, Clone)]
pub struct WeekDetail {
    pub start_ms: i64,
    pub end_ms: i64,
    #[serde(flatten)]
    pub totals: Totals,
    /// Most driven (by time) first.
    pub combos: Vec<ComboWeek>,
    /// Newest first.
    pub session_list: Vec<SessionRef>,
    /// Goals met this week, then goals set this week and not met yet.
    pub goals: Vec<WeekGoal>,
    /// Newest first.
    pub races: Vec<Race>,
}

#[derive(Serialize, Debug)]
pub struct Weekly {
    /// Every week with driving, newest first.
    pub weeks: Vec<WeekRef>,
    /// The one shown (the asked-for week, else the latest with driving).
    pub week: Option<WeekDetail>,
}

#[derive(Deserialize, Default)]
pub struct WeeklyQuery {
    /// Any unix ms in the week wanted.
    pub week: Option<i64>,
    /// Minutes east of UTC (−Date.getTimezoneOffset()).
    pub tz: Option<i64>,
}

type Combo<'a> = (&'a str, &'a str, &'a str, &'a str);

/// Ids of the laps that beat the PB of their car/track at the time (not the first lap there).
pub fn pb_laps(laps: &[PlayerLap]) -> HashSet<i64> {
    let mut sorted: Vec<&PlayerLap> = laps.iter().filter(|l| l.counts()).collect();
    sorted.sort_by_key(|l| (l.recorded_at, l.id));
    let mut best: BTreeMap<Combo, i32> = BTreeMap::new();
    let mut out = HashSet::new();
    for l in sorted {
        match best.get_mut(&l.combo()) {
            Some(b) if l.lap_ms < *b => {
                *b = l.lap_ms;
                out.insert(l.id);
            }
            Some(_) => {}
            None => {
                best.insert(l.combo(), l.lap_ms);
            }
        }
    }
    out
}

fn totals(sessions: &[&Vec<&PlayerLap>], pbs: &HashSet<i64>) -> Totals {
    let laps = sessions.iter().flat_map(|s| s.iter());
    Totals {
        sessions: sessions.len(),
        laps: sessions.iter().map(|s| s.len()).sum(),
        valid_laps: laps.clone().filter(|l| l.counts()).count(),
        driven_ms: laps.clone().map(|l| l.lap_ms.max(0) as i64).sum(),
        pbs: laps.filter(|l| pbs.contains(&l.id)).count(),
    }
}

/// Every week with driving, newest first. A session belongs to the week it started in.
pub fn weeks(groups: &[Vec<&PlayerLap>], pbs: &HashSet<i64>, tz_min: i64) -> Vec<WeekRef> {
    let mut by: BTreeMap<i64, Vec<&Vec<&PlayerLap>>> = BTreeMap::new();
    for s in groups {
        by.entry(week_start(started(s[0]), tz_min)).or_default().push(s);
    }
    by.into_iter().rev().map(|(start_ms, ss)| WeekRef { start_ms, totals: totals(&ss, pbs) }).collect()
}

/// Corner rows for a car/track: (combo, best lap of the week, best lap before it).
pub type CornerFn<'a> = dyn Fn(Combo, i64, Option<i64>) -> (Option<i32>, Vec<CornerRow>) + 'a;

/// One week in detail. `laps` are the player's counting-for-stats laps (excluded ones left out).
pub fn detail(laps: &[PlayerLap], start_ms: i64, races: Vec<Race>, goals: Vec<WeekGoal>, corners: &CornerFn) -> WeekDetail {
    let end_ms = start_ms + WEEK_MS;
    let groups = group_sessions(laps, SESSION_GAP_MS);
    let pbs = pb_laps(laps);
    let in_week = |s: &&Vec<&PlayerLap>| (start_ms..end_ms).contains(&started(s[0]));
    let mine: Vec<&Vec<&PlayerLap>> = groups.iter().filter(in_week).collect();

    let mut by: BTreeMap<Combo, Vec<&Vec<&PlayerLap>>> = BTreeMap::new();
    for s in &mine {
        by.entry(s[0].combo()).or_default().push(s);
    }
    let mut combos: Vec<ComboWeek> = by
        .into_iter()
        .map(|(key, ss)| {
            let week_laps: Vec<&PlayerLap> = ss.iter().flat_map(|s| s.iter().copied()).collect();
            let st = stats(week_laps.iter().copied());
            let before: Vec<&PlayerLap> = laps.iter().filter(|l| l.combo() == key && started(l) < start_ms).collect();
            let pb_before = stats(before.iter().copied());
            // The last earlier week (aligned with this one) the car/track had a valid lap in.
            let last = before.iter().filter(|l| l.counts()).map(|l| started(l)).max();
            let (prev_week_ms, prev_avg_ms, prev_std_ms) = match last {
                Some(last) => {
                    let ws = start_ms - (start_ms - last + WEEK_MS - 1) / WEEK_MS * WEEK_MS;
                    let pst = stats(before.iter().copied().filter(|l| (ws..ws + WEEK_MS).contains(&started(l))));
                    (Some(ws), pst.avg_ms, pst.std_ms)
                }
                None => (None, None, None),
            };
            let (sim_ms, rows) = match st.best_lap_id {
                Some(id) => corners(key, id, pb_before.best_lap_id),
                None => (None, Vec::new()),
            };
            ComboWeek {
                game: key.0.into(),
                track: key.1.into(),
                layout: key.2.into(),
                car: key.3.into(),
                totals: totals(&ss, &pbs),
                best_ms: st.best_ms,
                best_lap_id: st.best_lap_id,
                pb_before_ms: pb_before.best_ms,
                pb_before_lap_id: pb_before.best_lap_id,
                avg_ms: st.avg_ms,
                std_ms: st.std_ms,
                prev_week_ms,
                prev_avg_ms,
                prev_std_ms,
                sim_ms,
                corners: rows,
            }
        })
        .collect();
    combos.sort_by_key(|c| std::cmp::Reverse(c.totals.driven_ms));

    let sessions = mine
        .iter()
        .map(|s| {
            let f = s[0];
            SessionRef {
                key: f.id,
                game: f.game.clone(),
                track: f.track.clone(),
                layout: f.layout.clone(),
                car: f.car.clone(),
                start_ms: started(f),
                end_ms: s[s.len() - 1].recorded_at,
                laps: s.len(),
                best_ms: stats(s.iter().copied()).best_ms,
            }
        })
        .collect();
    WeekDetail { start_ms, end_ms, totals: totals(&mine, &pbs), combos, session_list: sessions, goals, races }
}

// ------------------------------------------------------------------ corners

/// Time (ms) through `[start, end]` (lap fractions; wraps across the line when end < start).
pub fn corner_ms(lap: &RefLap, start: f32, end: f32) -> f32 {
    if end >= start {
        lap.time_at(end) - lap.time_at(start)
    } else {
        (lap.lap_ms as f32 - lap.time_at(start)) + lap.time_at(end)
    }
}

fn ref_of(id: i64, ms: i32, cols: &[Vec<f32>]) -> Option<RefLap> {
    RefLap::new(id, ms, cols.get(1)?, cols.first()?)
}

fn load_ref(conn: &Connection, id: i64) -> Option<RefLap> {
    let (_, ms, blob) = store::lap_with_context(conn, id).ok()??;
    ref_of(id, ms, &recorder::decode_columns(&blob))
}

/// Per corner of the track: the week's best against the best before it and against the sim.
pub fn corner_rows(list: &crate::corners::Corners, best: &RefLap, before: Option<&RefLap>, sim: Option<&RefLap>) -> Vec<CornerRow> {
    list.corners
        .iter()
        .map(|c| {
            let t = corner_ms(best, c.start, c.end);
            let diff = |o: &RefLap| (t - corner_ms(o, c.start, c.end)).round() as i32;
            CornerRow { n: c.n, dir: c.dir, vs_before_ms: before.map(diff), vs_sim_ms: sim.map(diff) }
        })
        .collect()
}

fn corners_for(conn: &Connection, ac_root: &std::path::Path, key: Combo, best_id: i64, before_id: Option<i64>) -> (Option<i32>, Vec<CornerRow>) {
    let list = crate::corners::for_track(conn, key.0, key.1, key.2);
    let sim = crate::simlap::compute(conn, ac_root, best_id).ok().map(|(_, s)| s);
    let sim_ms = sim.as_ref().map(|s| (s.lap_s * 1000.0).round() as i32);
    if list.corners.is_empty() {
        return (sim_ms, Vec::new());
    }
    let Some(best) = load_ref(conn, best_id) else { return (sim_ms, Vec::new()) };
    let before = before_id.and_then(|id| load_ref(conn, id));
    let sim_ref = sim.as_ref().and_then(|s| ref_of(-1, (s.lap_s * 1000.0).round() as i32, &s.columns()));
    (sim_ms, corner_rows(&list, &best, before.as_ref(), sim_ref.as_ref()))
}

// ------------------------------------------------------------------ goals and races

/// Goals met in the week, then goals set in it and not met, leaving out any
/// that fall in an excluded session (`gone`: combo key, start, end).
pub fn week_goals(conn: &Connection, start_ms: i64, end_ms: i64, gone: &[(String, i64, i64)]) -> rusqlite::Result<Vec<WeekGoal>> {
    let mut stmt = conn.prepare(
        "SELECT id, combo, created_ms, target, best, last, met_ms, met_value FROM goals
          WHERE met_ms BETWEEN ?1 AND ?2 OR (created_ms BETWEEN ?1 AND ?2 AND met_ms IS NULL)
          ORDER BY met_ms IS NULL, COALESCE(met_ms, created_ms), id",
    )?;
    let rows = stmt.query_map(params![start_ms, end_ms - 1], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<i32>>(4)?, r.get::<_, Option<i32>>(5)?, r.get::<_, Option<i64>>(6)?, r.get::<_, Option<i32>>(7)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, combo, created, target, best, last, met_ms, met_value) = row?;
        let Ok(t) = serde_json::from_str::<Target>(&target) else { continue };
        let at: i64 = met_ms.unwrap_or(created);
        if gone.iter().any(|(c, s, e)| *c == combo && (s - SESSION_GAP_MS..=*e).contains(&at)) {
            continue;
        }
        let mut g = Goal::new(id, &combo, created, t);
        (g.best, g.last, g.met_ms, g.met_value) = (best, last, met_ms, met_value);
        let mut parts = combo.splitn(4, '|').map(String::from);
        let mut next = || parts.next().unwrap_or_default();
        out.push(WeekGoal { view: g.view(), game: next(), track: next(), layout: next(), car: next() });
    }
    Ok(out)
}

fn week_races(conn: &Connection, groups: &[Vec<&PlayerLap>], start_ms: i64, end_ms: i64) -> rusqlite::Result<Vec<Race>> {
    races::ensure(conn)?;
    let mut list: Vec<Race> = races::list(conn, 5000)?.into_iter().filter(|r| (start_ms..end_ms).contains(&r.started_at)).collect();
    let spans: Vec<SessionSpan> = groups.iter().map(|s| SessionSpan { key: s[0].id, combo: s[0].combo(), start_ms: started(s[0]), end_ms: s[s.len() - 1].recorded_at }).collect();
    for r in &mut list {
        r.session_key = races::link_session(r, &spans);
    }
    crate::exclude::drop_excluded_races(conn, &mut list);
    Ok(list)
}

fn build(conn: &Connection, ac_root: &std::path::Path, q: &WeeklyQuery) -> rusqlite::Result<Weekly> {
    let tz = q.tz.unwrap_or(0).clamp(-14 * 60, 14 * 60);
    let (all, ex) = store::player_laps_with_excluded(conn)?;
    let all_groups = group_sessions(&all, SESSION_GAP_MS);
    let gone: Vec<(String, i64, i64)> = all_groups
        .iter()
        .filter(|s| is_excluded(s, &ex))
        .map(|s| (format!("{}|{}|{}|{}", s[0].game, s[0].track, s[0].layout, s[0].car), started(s[0]), s[s.len() - 1].recorded_at))
        .collect();
    let laps: Vec<PlayerLap> = all.into_iter().filter(|l| !ex.contains(&l.id)).collect();
    let groups = group_sessions(&laps, SESSION_GAP_MS);
    let pbs = pb_laps(&laps);
    let list = weeks(&groups, &pbs, tz);
    let start = match q.week {
        Some(ms) => Some(week_start(ms, tz)),
        None => list.first().map(|w| w.start_ms),
    };
    let week = match start {
        Some(s) => {
            let races = week_races(conn, &groups, s, s + WEEK_MS)?;
            let goals = week_goals(conn, s, s + WEEK_MS, &gone)?;
            let corners = |key: Combo, best: i64, before: Option<i64>| corners_for(conn, ac_root, key, best, before);
            Some(detail(&laps, s, races, goals, &corners))
        }
        None => None,
    };
    Ok(Weekly { weeks: list, week })
}

/// GET /api/weekly[?week=<ms>&tz=<minutes east of UTC>]: every week with
/// driving, and one week in detail (the latest when none is asked for).
pub async fn weekly_json(State(app): State<Shared>, Query(q): Query<WeeklyQuery>) -> Result<Json<Weekly>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        build(&conn, &app.ac_root, &q).map(Json).map_err(|e| {
            eprintln!("laptrace-server: weekly summary failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;
    /// Monday 2026-11-23 00:00 UTC.
    const MON: i64 = 1_795_392_000_000;

    fn lap(id: i64, car: &str, end_ms: i64, ms: i32, valid: bool) -> PlayerLap {
        PlayerLap {
            id,
            game: "ac".into(),
            track: "monza".into(),
            layout: "".into(),
            car: car.into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 5800.0,
            recorded_at: end_ms,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn none(_: Combo, _: i64, _: Option<i64>) -> (Option<i32>, Vec<CornerRow>) {
        (None, Vec::new())
    }

    #[test]
    fn weeks_start_on_monday_in_the_local_zone() {
        assert_eq!(week_start(MON, 0), MON);
        assert_eq!(week_start(MON + 6 * DAY_MS + 23 * 3_600_000, 0), MON, "Sunday night");
        assert_eq!(week_start(MON - 1, 0), MON - WEEK_MS);
        // Montreal (UTC−5): Monday 02:00 UTC is still Sunday 21:00 there.
        let est = -300;
        assert_eq!(week_start(MON + 2 * 3_600_000, est), MON - WEEK_MS + 5 * 3_600_000);
        assert_eq!(week_start(MON + 6 * 3_600_000, est), MON + 5 * 3_600_000);
    }

    #[test]
    fn pbs_are_laps_beating_the_pb_of_the_time_not_the_first_lap() {
        let laps = vec![
            lap(1, "mx5", MON, 100_000, true),
            lap(2, "mx5", MON + MIN * 2, 99_000, true),
            lap(3, "mx5", MON + MIN * 4, 98_000, false),
            lap(4, "mx5", MON + MIN * 6, 99_500, true),
            lap(5, "gt3", MON + MIN * 8, 90_000, true),
            lap(6, "mx5", MON + MIN * 10, 98_900, true),
        ];
        let p = pb_laps(&laps);
        assert_eq!(p, HashSet::from([2, 6]));
    }

    /// Last week: two mx5 sessions. This week: one mx5 session (a PB), one gt3 (first time).
    fn two_weeks() -> Vec<PlayerLap> {
        let lw = MON - WEEK_MS + DAY_MS;
        vec![
            lap(1, "mx5", lw + 2 * MIN, 101_000, true),
            lap(2, "mx5", lw + 4 * MIN, 100_000, true),
            lap(3, "mx5", lw + DAY_MS + 2 * MIN, 102_000, true),
            lap(10, "mx5", MON + DAY_MS + 2 * MIN, 99_800, true),
            lap(11, "mx5", MON + DAY_MS + 4 * MIN, 99_600, true),
            lap(12, "mx5", MON + DAY_MS + 6 * MIN, 105_000, false),
            lap(13, "mx5", MON + DAY_MS + 8 * MIN, 99_700, true),
            lap(20, "gt3", MON + 2 * DAY_MS, 90_000, true),
        ]
    }

    #[test]
    fn weeks_are_listed_newest_first_with_totals() {
        let laps = two_weeks();
        let g = group_sessions(&laps, SESSION_GAP_MS);
        let w = weeks(&g, &pb_laps(&laps), 0);
        assert_eq!(w.iter().map(|w| w.start_ms).collect::<Vec<_>>(), vec![MON, MON - WEEK_MS]);
        assert_eq!(w[0].totals, Totals { sessions: 2, laps: 5, valid_laps: 4, driven_ms: 99_800 + 99_600 + 105_000 + 99_700 + 90_000, pbs: 2 });
        assert_eq!((w[1].totals.sessions, w[1].totals.pbs), (2, 1));
    }

    #[test]
    fn a_week_has_progress_and_consistency_per_car() {
        let laps = two_weeks();
        let d = detail(&laps, MON, vec![], vec![], &none);
        assert_eq!(d.combos.iter().map(|c| c.car.as_str()).collect::<Vec<_>>(), vec!["mx5", "gt3"], "most driven first");
        let mx5 = &d.combos[0];
        assert_eq!((mx5.best_ms, mx5.pb_before_ms, mx5.totals.pbs), (Some(99_600), Some(100_000), 2));
        assert_eq!(mx5.prev_week_ms, Some(MON - WEEK_MS));
        assert_eq!(mx5.prev_avg_ms, Some(101_000.0));
        assert!((mx5.prev_std_ms.unwrap() - 1000.0).abs() < 1e-6);
        assert!(mx5.std_ms.unwrap() < 150.0, "tighter this week");
        let gt3 = &d.combos[1];
        assert_eq!((gt3.pb_before_ms, gt3.prev_week_ms, gt3.totals.pbs), (None, None, 0));
        assert_eq!(d.session_list.len(), 2);
        assert_eq!(d.session_list[0].car, "gt3", "newest first");
        assert_eq!((d.totals.sessions, d.totals.pbs), (2, 2));
    }

    #[test]
    fn corners_are_asked_for_the_week_best_against_the_best_before() {
        let laps = two_weeks();
        let asked = std::cell::RefCell::new(Vec::new());
        let f = |k: Combo, best: i64, before: Option<i64>| {
            asked.borrow_mut().push((k.3.to_string(), best, before));
            (Some(98_000), vec![CornerRow { n: 1, dir: "R", vs_before_ms: Some(-120), vs_sim_ms: Some(300) }])
        };
        let d = detail(&laps, MON, vec![], vec![], &f);
        let mut a = asked.into_inner();
        a.sort();
        assert_eq!(a, vec![("gt3".into(), 20, None), ("mx5".into(), 11, Some(2))]);
        assert_eq!(d.combos[0].sim_ms, Some(98_000));
    }

    #[test]
    fn an_empty_week_has_nothing_in_it() {
        let laps = two_weeks();
        let d = detail(&laps, MON + WEEK_MS, vec![], vec![], &none);
        assert!(d.combos.is_empty() && d.session_list.is_empty());
        assert_eq!(d.totals, Totals::default());
    }

    fn straight_lap(id: i64, ms: f32, slow: Option<(f32, f32, f32)>) -> RefLap {
        // Even pace, plus `extra` ms spread over [a, b] of the lap.
        let pos: Vec<f32> = (0..=200).map(|i| i as f32 / 200.0).collect();
        let t: Vec<f32> = pos
            .iter()
            .map(|&p| {
                let base = p * ms;
                match slow {
                    Some((a, b, extra)) if p > a => base + extra * ((p.min(b) - a) / (b - a)),
                    _ => base,
                }
            })
            .collect();
        let total = ms + slow.map_or(0.0, |s| s.2);
        RefLap::new(id, total as i32, &pos, &t).unwrap()
    }

    #[test]
    fn corner_times_compare_and_wrap_across_the_line() {
        use crate::corners::{Corners, TrackCorner};
        let c = |n, start, end| TrackCorner { n, apex: (start + end) / 2.0, start, end, dir: "L", min_radius: 0.0 };
        let list = Corners { source: "ai", corners: vec![c(1, 0.2, 0.3), c(2, 0.6, 0.7), c(3, 0.95, 0.05)] };
        let best = straight_lap(1, 100_000.0, Some((0.6, 0.7, 400.0)));
        let before = straight_lap(2, 100_000.0, Some((0.2, 0.3, 500.0)));
        let sim = straight_lap(3, 95_000.0, None);
        let rows = corner_rows(&list, &best, Some(&before), Some(&sim));
        let vb: Vec<i32> = rows.iter().map(|r| r.vs_before_ms.unwrap()).collect();
        assert!((vb[0] + 500).abs() <= 2 && (vb[1] - 400).abs() <= 2 && vb[2].abs() <= 2, "{vb:?}");
        let vs: Vec<i32> = rows.iter().map(|r| r.vs_sim_ms.unwrap()).collect();
        assert!((vs[1] - 900).abs() <= 3, "{vs:?}");
        assert!((vs[2] - 500).abs() <= 3, "wrapping corner is 10 % of the lap: {vs:?}");
        assert!(corner_rows(&list, &best, None, None).iter().all(|r| r.vs_before_ms.is_none() && r.vs_sim_ms.is_none()));
    }

    #[test]
    fn goals_of_the_week_skip_excluded_sessions() {
        let conn = store::open(std::path::Path::new(":memory:")).unwrap();
        let combo = "ac|monza||mx5";
        let add = |created: i64, met: Option<i64>, t: &str| {
            conn.execute("INSERT INTO goals (combo, created_ms, touched_ms, target, met_ms, met_value) VALUES (?1, ?2, ?2, ?3, ?4, ?5)", params![combo, created, t, met, met.map(|_| 99_000)]).unwrap();
        };
        add(MON - WEEK_MS, Some(MON + DAY_MS), r#"{"kind":"lap","ms":99000}"#); // met this week
        add(MON + 2 * DAY_MS, None, r#"{"kind":"lap","ms":98000}"#); // set this week, open
        add(MON + 3 * DAY_MS, Some(MON + 3 * DAY_MS + MIN), r#"{"kind":"lap","ms":99500}"#); // in an excluded session
        add(MON - WEEK_MS, None, r#"{"kind":"lap","ms":97000}"#); // older, open: not this week's
        let gone = vec![(combo.to_string(), MON + 3 * DAY_MS, MON + 3 * DAY_MS + 30 * MIN)];
        let g = week_goals(&conn, MON, MON + WEEK_MS, &gone).unwrap();
        assert_eq!(g.iter().map(|g| (g.view.label.as_str(), g.view.met)).collect::<Vec<_>>(), vec![("Lap 1:39", true), ("Lap 1:38", false)]);
        assert_eq!((g[0].track.as_str(), g[0].car.as_str(), g[0].layout.as_str()), ("monza", "mx5", ""));
    }
}
