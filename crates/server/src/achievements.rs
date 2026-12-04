//! Achievements (#165): earned, locked and how far along, worked out from
//! stored data each time — laps, km (distance.rs), mastery levels and PBs
//! (mastery.rs), the race log (races.rs), ratings (ratings.rs) and session
//! focus (focus.rs). Excluded sessions (exclude.rs) count for none of them.
//!
//! Every achievement reads one **series**: either a running count (km, laps,
//! wins…) earned when the count reaches the goal, or a best value (a rating,
//! a streak, places gained) earned the first time it reaches the goal. Either
//! way the earned date is the moment it got there, from the data, so it is the
//! same each time it is worked out. A rating or a streak that drops again
//! keeps the achievement it reached; mastery levels are counted as they stand
//! now (mastery.rs: each against its reference, references.rs; a level can
//! drop when a reference appears or the simulated lap gets faster).
//!
//! New ones are announced once: the engineer says it (Chatty, `take_call`) and,
//! when switched on, a ntfy push. Which have been announced is kept in the
//! settings table, so a restart or a recount does not say them again; on the
//! very first count everything already earned is marked as said, quietly.

use crate::mastery::{self, Level, RaceLap};
use crate::notify::pretty;
use crate::practice::Say;
use crate::races::{self, Race};
use crate::ratings::{Point, SafetyPoint};
use crate::sessions::{group_sessions, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::{distance, exclude, engineer::Chattiness, Shared};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

const SEEN_SETTING: &str = "achievements_seen";
const NOTIFY_SETTING: &str = "achievements_notify";
/// How often the announcer looks for new laps or races.
const WATCH_S: u64 = 20;

// ---------------------------------------------------------------- the list

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Series {
    Km,
    ValidLaps,
    Tracks,
    Cars,
    Pbs,
    WholeSeconds,
    Club,
    Pro,
    Alien,
    Finished,
    Podiums,
    Wins,
    PodiumCars,
    PlacesGained,
    CleanRaces,
    CleanLapStreak,
    RaceRating,
    PaceRating,
    Safety,
    DayStreak,
    SessionLaps,
    SessionMinutes,
    FocusMet,
}

/// One achievement as listed: what earns it.
pub struct Def {
    pub id: &'static str,
    pub category: &'static str,
    pub title: &'static str,
    pub how: &'static str,
    pub series: Series,
    pub goal: f64,
    pub unit: &'static str,
}

const fn d(id: &'static str, category: &'static str, title: &'static str, how: &'static str, series: Series, goal: f64, unit: &'static str) -> Def {
    Def { id, category, title, how, series, goal, unit }
}

use Series::*;

pub const DEFS: &[Def] = &[
    d("km-100", "Distance", "First 100 km", "Drive 100 km", Km, 100.0, "km"),
    d("km-500", "Distance", "500 km", "Drive 500 km", Km, 500.0, "km"),
    d("km-1000", "Distance", "1,000 km", "Drive 1,000 km", Km, 1000.0, "km"),
    d("km-5000", "Distance", "5,000 km", "Drive 5,000 km", Km, 5000.0, "km"),
    d("km-10000", "Distance", "10,000 km", "Drive 10,000 km", Km, 10000.0, "km"),
    d("laps-50", "Distance", "50 laps", "Drive 50 valid laps", ValidLaps, 50.0, "laps"),
    d("laps-250", "Distance", "250 laps", "Drive 250 valid laps", ValidLaps, 250.0, "laps"),
    d("laps-1000", "Distance", "1,000 laps", "Drive 1,000 valid laps", ValidLaps, 1000.0, "laps"),
    d("laps-5000", "Distance", "5,000 laps", "Drive 5,000 valid laps", ValidLaps, 5000.0, "laps"),
    d("tracks-3", "Explorer", "Three tracks", "Lap 3 tracks or layouts", Tracks, 3.0, "tracks"),
    d("tracks-10", "Explorer", "Ten tracks", "Lap 10 tracks or layouts", Tracks, 10.0, "tracks"),
    d("tracks-25", "Explorer", "World tour", "Lap 25 tracks or layouts", Tracks, 25.0, "tracks"),
    d("cars-3", "Explorer", "Three cars", "Lap in 3 cars", Cars, 3.0, "cars"),
    d("cars-10", "Explorer", "Ten cars", "Lap in 10 cars", Cars, 10.0, "cars"),
    d("cars-25", "Explorer", "Collector", "Lap in 25 cars", Cars, 25.0, "cars"),
    d("pb-1", "Pace", "Faster", "Set a new PB", Pbs, 1.0, "PBs"),
    d("pb-10", "Pace", "Ten PBs", "Set a new PB in 10 sessions", Pbs, 10.0, "PBs"),
    d("pb-50", "Pace", "PB machine", "Set a new PB in 50 sessions", Pbs, 50.0, "PBs"),
    d("sub-1", "Pace", "Under the second", "Get a PB under a whole second (1:52 to 1:51.9)", WholeSeconds, 1.0, "times"),
    d("sub-10", "Pace", "Ten seconds found", "Break a whole second 10 times", WholeSeconds, 10.0, "times"),
    d("club", "Mastery", "Club", "Reach Club on a car/track", Club, 1.0, "car/tracks"),
    d("pro", "Mastery", "Pro", "Reach Pro on a car/track", Pro, 1.0, "car/tracks"),
    d("pro-5", "Mastery", "Pro everywhere", "Reach Pro on 5 car/tracks", Pro, 5.0, "car/tracks"),
    d("alien", "Mastery", "Alien", "Reach Alien on a car/track: Kunos gold, the AI's lap at 100 %, your target, or under your own simulated lap", Alien, 1.0, "car/tracks"),
    d("alien-3", "Mastery", "Out of this world", "Reach Alien on 3 car/tracks", Alien, 3.0, "car/tracks"),
    d("race-1", "Racing", "Lights out", "Finish a race", Finished, 1.0, "races"),
    d("race-10", "Racing", "Ten races", "Finish 10 races", Finished, 10.0, "races"),
    d("race-50", "Racing", "Fifty races", "Finish 50 races", Finished, 50.0, "races"),
    d("podium-1", "Racing", "Podium", "Finish in the top 3", Podiums, 1.0, "podiums"),
    d("podium-10", "Racing", "Ten podiums", "Finish in the top 3 ten times", Podiums, 10.0, "podiums"),
    d("win-1", "Racing", "First win", "Win a race", Wins, 1.0, "wins"),
    d("win-10", "Racing", "Ten wins", "Win 10 races", Wins, 10.0, "wins"),
    d("podium-cars-5", "Racing", "Any car will do", "Podium in 5 different cars", PodiumCars, 5.0, "cars"),
    d("gain-5", "Racing", "Through the field", "Gain 5 places in a race", PlacesGained, 5.0, "places"),
    d("clean-1", "Clean", "Clean race", "Finish a race with no track limits, lock-ups, contact or penalty", CleanRaces, 1.0, "races"),
    d("clean-5", "Clean", "Five clean races", "Finish 5 clean races", CleanRaces, 5.0, "races"),
    d("clean-laps-10", "Clean", "Ten in a row", "10 valid laps in a row", CleanLapStreak, 10.0, "laps"),
    d("clean-laps-25", "Clean", "Twenty-five in a row", "25 valid laps in a row", CleanLapStreak, 25.0, "laps"),
    d("clean-laps-50", "Clean", "Fifty in a row", "50 valid laps in a row", CleanLapStreak, 50.0, "laps"),
    d("race-rating-1600", "Ratings", "Race rating 1600", "Reach a race rating of 1600", RaceRating, 1600.0, ""),
    d("race-rating-2000", "Ratings", "Race rating 2000", "Reach a race rating of 2000", RaceRating, 2000.0, ""),
    d("pace-club", "Ratings", "Club pace", "Reach a pace rating of 1250", PaceRating, 1250.0, ""),
    d("pace-pro", "Ratings", "Pro pace", "Reach a pace rating of 2000", PaceRating, 2000.0, ""),
    d("pace-alien", "Ratings", "Alien pace", "Reach a pace rating of 2500: Alien times, against the same references as Mastery", PaceRating, 2500.0, ""),
    d("safety-b", "Ratings", "Safe hands", "Reach safety grade B", Safety, 3.0, "grade"),
    d("safety-a", "Ratings", "Grade A", "Reach safety grade A", Safety, 4.0, "grade"),
    d("days-3", "Habits", "Three days running", "Drive 3 days in a row", DayStreak, 3.0, "days"),
    d("days-7", "Habits", "A week running", "Drive 7 days in a row", DayStreak, 7.0, "days"),
    d("days-14", "Habits", "Two weeks running", "Drive 14 days in a row", DayStreak, 14.0, "days"),
    d("session-30", "Habits", "Long run", "30 laps in one session", SessionLaps, 30.0, "laps"),
    d("session-60", "Habits", "Hour in the seat", "Drive an hour in one session", SessionMinutes, 60.0, "min"),
    d("focus-1", "Focus", "Focused", "Meet a session focus", FocusMet, 1.0, "focuses"),
    d("focus-5", "Focus", "Five focuses", "Meet 5 session focuses", FocusMet, 5.0, "focuses"),
];

/// Running counts add up; the others are a best value.
fn is_count(s: Series) -> bool {
    !matches!(s, PlacesGained | CleanLapStreak | RaceRating | PaceRating | Safety | DayStreak | SessionLaps | SessionMinutes)
}

// ---------------------------------------------------------------- series

/// One step of a series: at `at`, a count adds `v`, a best value is `v`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub at: i64,
    pub v: f64,
    pub what: String,
    pub session_key: Option<i64>,
}

fn step(at: i64, v: f64, what: String, session_key: Option<i64>) -> Step {
    Step { at, v, what, session_key }
}

/// Everything the achievements are worked out from (oldest first where it matters).
#[derive(Default)]
pub struct Facts {
    /// The player's laps that count (excluded sessions left out), oldest first.
    pub laps: Vec<PlayerLap>,
    /// Kilometres per lap (excluded ones are left out here).
    pub km: Vec<distance::LapKm>,
    /// Race log, excluded sessions' races dropped, `session_key` linked.
    pub races: Vec<Race>,
    pub race_laps: Vec<RaceLap>,
    /// (level, the PB lap's time and id, what it is measured against) per car/track with a level.
    pub levels: Vec<(Level, i64, i64, String)>,
    pub race_rating: Vec<Point>,
    pub pace_rating: Vec<Point>,
    pub safety: Vec<SafetyPoint>,
    /// Sessions whose focus was met: (end, session key).
    pub focus_met: Vec<(i64, i64)>,
    /// Unix ms → local day number.
    pub day: Option<fn(i64) -> i64>,
}

fn session_of(groups: &[Vec<&PlayerLap>], id: i64) -> Option<i64> {
    groups.iter().find(|s| s.iter().any(|l| l.id == id)).map(|s| s[0].id)
}

fn place(track: &str, layout: &str) -> String {
    if layout.is_empty() { pretty(track) } else { format!("{} {}", pretty(track), pretty(layout)) }
}

fn grade_value(g: &str) -> f64 {
    match g {
        "A" => 4.0,
        "B" => 3.0,
        "C" => 2.0,
        _ => 1.0,
    }
}

fn podium(r: &Race) -> bool {
    matches!(r.finish_position, Some(1..=3)) && (r.field_size == 0 || r.field_size > 3)
}

fn win(r: &Race) -> bool {
    r.finish_position == Some(1) && r.field_size != 1
}

/// Every series' steps, oldest first.
pub fn series(f: &Facts) -> HashMap<Series, Vec<Step>> {
    let mut out: HashMap<Series, Vec<Step>> = HashMap::new();
    let groups = group_sessions(&f.laps, SESSION_GAP_MS);
    let key = |id: i64| session_of(&groups, id);

    // Distance.
    let mut km: Vec<&distance::LapKm> = f.km.iter().filter(|l| !l.excluded).collect();
    km.sort_by_key(|l| l.recorded_at);
    out.insert(Km, km.iter().map(|l| step(l.recorded_at, l.m / 1000.0, place(&l.track, &l.layout), None)).collect());
    out.insert(ValidLaps, f.laps.iter().filter(|l| l.counts()).map(|l| step(l.recorded_at, 1.0, place(&l.track, &l.layout), key(l.id))).collect());

    // Explorer: the first timed lap somewhere, in something.
    let (mut tracks, mut cars) = (HashSet::new(), HashSet::new());
    let (mut t, mut c) = (Vec::new(), Vec::new());
    for l in f.laps.iter().filter(|l| l.kind == "timed" && l.invalid_reason.as_deref() != Some("pit")) {
        if tracks.insert((l.game.as_str(), l.track.as_str(), l.layout.as_str())) {
            t.push(step(l.recorded_at, 1.0, place(&l.track, &l.layout), key(l.id)));
        }
        if cars.insert((l.game.as_str(), l.car.as_str())) {
            c.push(step(l.recorded_at, 1.0, pretty(&l.car), key(l.id)));
        }
    }
    out.insert(Tracks, t);
    out.insert(Cars, c);

    // PBs, one per session (mastery's milestones).
    let mut pbs: Vec<Step> = Vec::new();
    let mut subs: Vec<Step> = Vec::new();
    for m in mastery::lap_milestones(&f.laps).into_iter().filter(|m| m.kind == "pb" || m.kind == "sub") {
        let s = step(m.at, 1.0, format!("{} · {}, {}", m.title, place(&m.track, &m.layout), pretty(&m.car)), m.session_key);
        if m.kind == "sub" {
            subs.push(s.clone());
        }
        pbs.push(s);
    }
    pbs.sort_by_key(|s| s.at);
    subs.sort_by_key(|s| s.at);
    out.insert(Pbs, pbs);
    out.insert(WholeSeconds, subs);

    // Mastery levels: each car/track at or above, from when its PB was set.
    for (series, min) in [(Club, Level::Club), (Pro, Level::Pro), (Alien, Level::Alien)] {
        let mut v: Vec<Step> = f
            .levels
            .iter()
            .filter(|(l, _, _, _)| *l >= min)
            .map(|(_, at, id, vs)| {
                let l = f.laps.iter().find(|l| l.id == *id);
                let what = l.map(|l| format!("{}, {}", place(&l.track, &l.layout), pretty(&l.car))).unwrap_or_default();
                step(*at, 1.0, if vs.is_empty() { what } else { format!("{what} (vs {vs})") }, key(*id))
            })
            .collect();
        v.sort_by_key(|s| s.at);
        out.insert(series, v);
    }

    // Races run to the flag.
    let mut races: Vec<&Race> = f.races.iter().filter(|r| r.finished).collect();
    races.sort_by_key(|r| (r.ended_at, r.id));
    let what = |r: &Race| {
        let pos = r.finish_position.map(|p| format!("P{p}")).unwrap_or_default();
        format!("{pos} {}, {}", place(&r.track, &r.layout), pretty(&r.car)).trim().to_string()
    };
    let rs = |keep: &dyn Fn(&Race) -> bool| races.iter().filter(|r| keep(r)).map(|r| step(r.ended_at, 1.0, what(r), r.session_key)).collect::<Vec<_>>();
    out.insert(Finished, rs(&|_| true));
    out.insert(Podiums, rs(&podium));
    out.insert(Wins, rs(&win));
    out.insert(CleanRaces, rs(&|r| mastery::clean_race(r, &f.race_laps)));
    let mut podium_cars = HashSet::new();
    out.insert(PodiumCars, races.iter().filter(|r| podium(r) && podium_cars.insert((r.game.as_str(), r.car.as_str()))).map(|r| step(r.ended_at, 1.0, what(r), r.session_key)).collect());
    out.insert(
        PlacesGained,
        races
            .iter()
            .filter_map(|r| {
                let (from, to) = (r.start_position?, r.finish_position?);
                (from > to).then(|| step(r.ended_at, (from - to) as f64, format!("P{from} to P{to}, {}", place(&r.track, &r.layout)), r.session_key))
            })
            .collect(),
    );

    // Valid laps in a row: an invalid timed lap breaks it; out laps, partial laps and pit laps do not.
    let mut run = 0.0;
    let mut streak = Vec::new();
    for l in f.laps.iter().filter(|l| l.kind == "timed" && l.invalid_reason.as_deref() != Some("pit")) {
        run = if l.valid { run + 1.0 } else { 0.0 };
        if run > 0.0 {
            streak.push(step(l.recorded_at, run, place(&l.track, &l.layout), key(l.id)));
        }
    }
    out.insert(CleanLapStreak, streak);

    // Ratings.
    out.insert(RaceRating, f.race_rating.iter().map(|p| step(p.at, p.value, String::new(), p.session_key)).collect());
    out.insert(PaceRating, f.pace_rating.iter().map(|p| step(p.at, p.value, String::new(), p.session_key)).collect());
    out.insert(Safety, f.safety.iter().filter_map(|p| Some(step(p.at, grade_value(p.grade?), format!("grade {}", p.grade?), p.session_key))).collect());

    // Days in a row, by local day.
    let day = f.day.unwrap_or(|ms| ms.div_euclid(86_400_000));
    let mut days = Vec::new();
    let (mut last, mut run) = (None::<i64>, 0.0);
    for l in &f.laps {
        let dn = day(l.recorded_at);
        if last == Some(dn) {
            continue;
        }
        run = if last == Some(dn - 1) { run + 1.0 } else { 1.0 };
        last = Some(dn);
        days.push(step(l.recorded_at, run, String::new(), key(l.id)));
    }
    out.insert(DayStreak, days);

    // One session: timed laps, and minutes driven (out laps too).
    let mut sl = Vec::new();
    let mut sm = Vec::new();
    for s in groups.iter().rev() {
        let (mut n, mut ms) = (0.0, 0i64);
        let what = format!("{}, {}", place(&s[0].track, &s[0].layout), pretty(&s[0].car));
        for l in s {
            ms += l.lap_ms as i64;
            if l.kind == "timed" {
                n += 1.0;
                sl.push(step(l.recorded_at, n, what.clone(), Some(s[0].id)));
            }
            sm.push(step(l.recorded_at, (ms / 60_000) as f64, what.clone(), Some(s[0].id)));
        }
    }
    out.insert(SessionLaps, sl);
    out.insert(SessionMinutes, sm);

    let mut fm: Vec<Step> = f.focus_met.iter().map(|&(at, k)| step(at, 1.0, String::new(), Some(k))).collect();
    fm.sort_by_key(|s| s.at);
    out.insert(FocusMet, fm);
    out
}

// ---------------------------------------------------------------- earned or not

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Achievement {
    pub id: &'static str,
    pub category: &'static str,
    pub title: &'static str,
    pub how: &'static str,
    pub goal: f64,
    pub unit: &'static str,
    /// The count so far, or the best value reached.
    pub value: f64,
    /// When it was earned (unix ms); None while locked.
    pub earned_at: Option<i64>,
    /// What did it: "P1 Kyalami GP, Ferrari 296 GT3".
    pub what: String,
    pub session_key: Option<i64>,
}

impl Achievement {
    pub fn earned(&self) -> bool {
        self.earned_at.is_some()
    }
}

/// One achievement from its series.
pub fn judge(d: &Def, steps: &[Step]) -> Achievement {
    let mut a = Achievement { id: d.id, category: d.category, title: d.title, how: d.how, goal: d.goal, unit: d.unit, value: 0.0, earned_at: None, what: String::new(), session_key: None };
    let count = is_count(d.series);
    for s in steps {
        a.value = if count { a.value + s.v } else { a.value.max(s.v) };
        // A small epsilon: km summed lap by lap land a hair under a round number.
        if a.earned_at.is_none() && a.value >= d.goal - 1e-9 {
            a.earned_at = Some(s.at);
            a.what = s.what.clone();
            a.session_key = s.session_key;
        }
    }
    if a.earned_at.is_none() && !count {
        // A best value: show the value now where there is one (a rating), else the best.
        if matches!(d.series, RaceRating | PaceRating) {
            a.value = steps.last().map_or(a.value, |s| s.v);
        }
    }
    a.value = (a.value * 10.0).round() / 10.0;
    a
}

/// Every achievement, in list order.
pub fn compute(f: &Facts) -> Vec<Achievement> {
    let s = series(f);
    DEFS.iter().map(|d| judge(d, s.get(&d.series).map_or(&[][..], |v| v))).collect()
}

// ---------------------------------------------------------------- from the database

/// Local day number of a unix ms time (the server's time zone, so a late
/// session is the day it was driven on).
fn local_day(ms: i64) -> i64 {
    let off = crate::platform::local_time(ms.div_euclid(1000)).map_or(0, |t| t.utc_offset_s);
    (ms.div_euclid(1000) + off).div_euclid(86_400)
}

fn race_laps(conn: &Connection, log: &[Race]) -> rusqlite::Result<Vec<RaceLap>> {
    let Some(from) = log.iter().map(|r| r.started_at).min() else { return Ok(vec![]) };
    let mut st = conn.prepare(
        "SELECT game, track, layout, car, recorded_at, lap_ms, valid, invalid_reason, events FROM laps WHERE source = 'player' AND excluded = 0 AND recorded_at >= ?1",
    )?;
    let rows = st.query_map([from], |r| {
        Ok(RaceLap {
            game: r.get(0)?,
            track: r.get(1)?,
            layout: r.get(2)?,
            car: r.get(3)?,
            recorded_at: r.get(4)?,
            lap_ms: r.get(5)?,
            valid: r.get(6)?,
            invalid_reason: r.get(7)?,
            events: r.get::<_, Option<String>>(8)?.and_then(|j| serde_json::from_str(&j).ok()),
        })
    })?;
    rows.collect()
}

pub fn facts(conn: &Connection, ac_root: &std::path::Path) -> rusqlite::Result<Facts> {
    let laps = store::player_laps(conn)?;
    races::ensure(conn)?;
    let mut log = races::list(conn, i64::MAX)?;
    let groups = group_sessions(&laps, SESSION_GAP_MS);
    let spans: Vec<races::SessionSpan> = groups
        .iter()
        .map(|s| races::SessionSpan { key: s[0].id, combo: s[0].combo(), start_ms: s[0].recorded_at - s[0].lap_ms as i64, end_ms: s[s.len() - 1].recorded_at })
        .collect();
    for r in &mut log {
        r.session_key = races::link_session(r, &spans);
    }
    exclude::drop_excluded_races(conn, &mut log);
    let race_laps = race_laps(conn, &log)?;
    let levels = mastery::live_combos(conn, ac_root, &laps)
        .into_iter()
        .filter_map(|c| {
            let lv = c.level?;
            let vs = c.reference.as_ref().map(|r| r.against(lv)).unwrap_or_default();
            Some((lv, laps.iter().find(|l| l.id == c.pb_lap_id).map_or(c.last_driven, |l| l.recorded_at), c.pb_lap_id, vs))
        })
        .collect();
    let saved = crate::evomods::Paths::from_env().saved;
    let saved = saved.is_dir().then_some(saved);
    let r = crate::ratings::compute(conn, saved.as_deref(), |ls| mastery::live_combos(conn, ac_root, ls))?;
    let focus_met = groups
        .iter()
        .filter(|s| crate::focus::debrief(conn, s, &laps).and_then(|sc| sc.met) == Some(true))
        .map(|s| (s[s.len() - 1].recorded_at, s[0].id))
        .collect();
    let km = distance::measured(conn)?;
    Ok(Facts {
        laps: laps.clone(),
        km,
        races: log,
        race_laps,
        levels,
        race_rating: r.race.history,
        pace_rating: r.pace.history,
        safety: r.safety.history,
        focus_met,
        day: Some(local_day),
    })
}

/// What the answer depends on: laps, exclusions, races, focuses.
fn fingerprint(conn: &Connection) -> String {
    let q = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, Option<i64>>(0).map(|v| v.unwrap_or(0))).unwrap_or(-1);
    format!(
        "{}/{}/{}/{}/{}/{}",
        q("SELECT count(*) FROM laps WHERE source = 'player'"),
        q("SELECT max(id) FROM laps"),
        q("SELECT sum(excluded) FROM laps"),
        q("SELECT count(*) FROM races"),
        q("SELECT max(ended_at) FROM races"),
        q("SELECT count(*) * 1000003 + coalesce(max(id), 0) FROM session_focus"),
    )
}

/// Every achievement, kept until the data changes.
pub fn cached(conn: &Connection, ac_root: &std::path::Path) -> rusqlite::Result<Arc<Vec<Achievement>>> {
    type Cache = Option<(String, Arc<Vec<Achievement>>)>;
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    let c = C.get_or_init(Mutex::default);
    let fp = fingerprint(conn);
    if let Some((k, v)) = c.lock().unwrap().as_ref() {
        if *k == fp {
            return Ok(v.clone());
        }
    }
    let v = Arc::new(compute(&facts(conn, ac_root)?));
    *c.lock().unwrap() = Some((fp, v.clone()));
    Ok(v)
}

// ---------------------------------------------------------------- announcing

/// Achievements said so far: id → when earned.
fn seen(conn: &Connection) -> Option<BTreeMap<String, i64>> {
    store::setting(conn, SEEN_SETTING).and_then(|v| serde_json::from_str(&v).ok())
}

/// Newly earned ones (not said before), oldest first; marks them as said. The
/// first time ever, everything earned is marked and nothing is new.
pub fn newly_earned(list: &[Achievement], seen: Option<&BTreeMap<String, i64>>) -> (Vec<Achievement>, BTreeMap<String, i64>) {
    let first = seen.is_none();
    let mut map = seen.cloned().unwrap_or_default();
    let mut new: Vec<Achievement> = Vec::new();
    for a in list {
        let Some(at) = a.earned_at else { continue };
        if map.insert(a.id.to_string(), at).is_none() && !first {
            new.push(a.clone());
        }
    }
    new.sort_by_key(|a| a.earned_at);
    (new, map)
}

/// The engineer's line.
pub fn call(a: &Achievement) -> Say {
    Say {
        kind: "achievement",
        high: false,
        level: Chattiness::Chatty,
        text: format!("Achievement: {}", a.title),
        speech: format!("Achievement unlocked. {}.", a.title.replace(',', "")),
    }
}

fn calls() -> &'static Mutex<VecDeque<Say>> {
    static Q: OnceLock<Mutex<VecDeque<Say>>> = OnceLock::new();
    Q.get_or_init(Mutex::default)
}

/// engineer.rs: a new achievement to say, when there is one.
pub fn take_call() -> Option<Say> {
    calls().lock().unwrap().pop_front()
}

pub fn notify_on(conn: &Connection) -> bool {
    store::setting(conn, NOTIFY_SETTING).as_deref() == Some("1")
}

fn push(conn: &Connection, new: &[Achievement]) {
    if new.is_empty() || !notify_on(conn) {
        return;
    }
    let s = crate::notify::load(conn);
    if !s.enabled {
        return;
    }
    let title = if new.len() == 1 { format!("Achievement: {}", new[0].title) } else { format!("{} achievements", new.len()) };
    let body = new.iter().map(|a| format!("{} — {}", a.title, a.how)).collect::<Vec<_>>().join("\n");
    let link = if s.link.trim().is_empty() { crate::notify::default_link(8420) } else { s.link.trim().to_string() };
    let m = crate::notify::Summary { title, body, click: format!("{}/#/achievements", link.trim_end_matches('/')), tags: "trophy".into() };
    if let Err(e) = crate::notify::send(&s, &m) {
        eprintln!("laptrace-server: achievement push not sent: {e}");
    }
}

/// Look for new achievements once.
fn check(app: &Shared) -> rusqlite::Result<()> {
    let conn = store::open(&app.db_path)?;
    let list = cached(&conn, &app.ac_root)?;
    let before = seen(&conn);
    let (new, map) = newly_earned(&list, before.as_ref());
    if before.as_ref() != Some(&map) {
        store::set_setting(&conn, SEEN_SETTING, &serde_json::to_string(&map).unwrap_or_default())?;
    }
    if !new.is_empty() {
        eprintln!("laptrace-server: achievements earned: {}", new.iter().map(|a| a.id).collect::<Vec<_>>().join(", "));
        let mut q = calls().lock().unwrap();
        q.extend(new.iter().map(call));
        // Never a backlog: a long recount says the latest few.
        while q.len() > 3 {
            q.pop_front();
        }
    }
    push(&conn, &new);
    Ok(())
}

/// main.rs: watch for new laps and races, and announce what they earned.
pub fn spawn(app: Shared) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(WATCH_S));
        loop {
            tick.tick().await;
            let app = app.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(e) = check(&app) {
                    eprintln!("laptrace-server: achievements: {e}");
                }
            })
            .await;
        }
    });
}

// ---------------------------------------------------------------- HTTP

#[derive(Serialize)]
pub struct Achievements {
    pub list: Vec<Achievement>,
    pub earned: usize,
    pub total: usize,
    pub notify: bool,
}

/// GET /api/achievements
async fn list_json(State(app): State<Shared>) -> Result<Json<Achievements>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let err = |e: rusqlite::Error| {
            eprintln!("laptrace-server: achievements: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        };
        let conn = store::open(&app.db_path).map_err(err)?;
        let list = cached(&conn, &app.ac_root).map_err(err)?;
        Ok(Json(Achievements { earned: list.iter().filter(|a| a.earned()).count(), total: list.len(), list: (*list).clone(), notify: notify_on(&conn) }))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(Serialize, Deserialize)]
struct Notify {
    enabled: bool,
}

/// PUT /api/achievements/notify {"enabled": bool}
async fn notify_put(State(app): State<Shared>, Json(n): Json<Notify>) -> Result<Json<Notify>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        store::set_setting(&conn, NOTIFY_SETTING, if n.enabled { "1" } else { "0" }).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(n))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/achievements", get(list_json)).route("/api/achievements/notify", put(notify_put))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lockups::{Kind, WheelEvent};

    const MIN: i64 = 60_000;
    const DAY: i64 = 86_400_000;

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
            invalid_reason: if valid { None } else { Some("cut".into()) },
            track_length_m: 4500.0,
            recorded_at: at,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    /// `n` laps of 2 minutes back to back from `start`.
    fn run(first_id: i64, track: &str, car: &str, start: i64, n: usize, ms: i32) -> Vec<PlayerLap> {
        (0..n).map(|i| lap(first_id + i as i64, track, car, start + (i as i64 + 1) * 2 * MIN, ms, true)).collect()
    }

    fn race(id: i64, car: &str, start: i32, pos: i32, field: i32) -> Race {
        Race {
            id,
            started_at: id * 100 * MIN,
            ended_at: id * 100 * MIN + 6 * MIN,
            game: "evo".into(),
            track: "Kyalami".into(),
            layout: "GP".into(),
            car: car.into(),
            start_position: Some(start),
            finish_position: Some(pos),
            field_size: field,
            laps: 3,
            finished: true,
            ..Race::default()
        }
    }

    fn get<'a>(list: &'a [Achievement], id: &str) -> &'a Achievement {
        list.iter().find(|a| a.id == id).unwrap()
    }

    #[test]
    fn ids_are_unique_and_goals_positive() {
        let mut ids = HashSet::new();
        for d in DEFS {
            assert!(ids.insert(d.id), "duplicate {}", d.id);
            assert!(d.goal > 0.0);
        }
        assert!(DEFS.len() >= 40);
    }

    #[test]
    fn a_count_is_earned_when_it_reaches_the_goal() {
        let d = &DEFS.iter().find(|d| d.id == "laps-50").unwrap();
        let steps: Vec<Step> = (0..60).map(|i| step(i * 10, 1.0, format!("lap {i}"), Some(1))).collect();
        let a = judge(d, &steps);
        assert_eq!((a.earned_at, a.value, a.what.as_str()), (Some(490), 60.0, "lap 49"));
        let a = judge(d, &steps[..20]);
        assert_eq!((a.earned_at, a.value), (None, 20.0));
    }

    #[test]
    fn a_best_value_keeps_its_first_date_and_a_rating_shows_now() {
        let d = DEFS.iter().find(|d| d.id == "race-rating-1600").unwrap();
        let pts = [1500.0, 1610.0, 1580.0, 1620.0];
        let steps: Vec<Step> = pts.iter().enumerate().map(|(i, v)| step(i as i64, *v, String::new(), None)).collect();
        let a = judge(d, &steps);
        assert_eq!((a.earned_at, a.value), (Some(1), 1620.0), "earned at the first time over, stays earned");
        let a = judge(d, &steps[..1]);
        assert_eq!((a.earned_at, a.value), (None, 1500.0));
        let dropped = [step(0, 1590.0, String::new(), None), step(1, 1520.0, String::new(), None)];
        assert_eq!(judge(d, &dropped).value, 1520.0, "locked: the rating as it is now");
    }

    #[test]
    fn km_laps_tracks_and_cars() {
        let mut laps = run(1, "Kyalami", "m4", 0, 30, 110_000);
        laps.extend(run(100, "Monza", "296", DAY, 25, 110_000));
        laps.extend(run(200, "Spa", "m4", 2 * DAY, 2, 140_000));
        let km = laps
            .iter()
            .map(|l| distance::LapKm { game: l.game.clone(), track: l.track.clone(), layout: l.layout.clone(), car: l.car.clone(), excluded: false, recorded_at: l.recorded_at, m: 2_000.0 })
            .chain(std::iter::once(distance::LapKm { game: "evo".into(), track: "Spa".into(), layout: "GP".into(), car: "m4".into(), excluded: true, recorded_at: 0, m: 900_000.0 }))
            .collect();
        let list = compute(&Facts { laps: laps.clone(), km, ..Facts::default() });
        let k = get(&list, "km-100");
        assert_eq!((k.earned_at, k.value), (Some(laps[49].recorded_at), 114.0), "the 50th 2 km lap; excluded km left out");
        assert!(get(&list, "km-500").earned_at.is_none());
        assert_eq!(get(&list, "laps-50").earned_at, Some(laps[49].recorded_at));
        let t = get(&list, "tracks-3");
        assert_eq!((t.earned_at, t.what.as_str()), (Some(laps[55].recorded_at), "Spa GP"));
        assert_eq!(get(&list, "cars-3").value, 2.0);
    }

    #[test]
    fn pbs_and_whole_seconds_one_per_session() {
        let mut laps = run(1, "Kyalami", "m4", 0, 5, 112_400); // first session: the baseline
        laps.extend(run(10, "Kyalami", "m4", DAY, 5, 112_100)); // a PB, no whole second
        laps.extend(run(20, "Kyalami", "m4", 2 * DAY, 5, 111_900)); // under 1:52
        let list = compute(&Facts { laps, ..Facts::default() });
        assert_eq!(get(&list, "pb-1").earned_at, Some(DAY + 2 * MIN), "the session's best (first of equals)");
        assert_eq!(get(&list, "pb-10").value, 2.0);
        let s = get(&list, "sub-1");
        assert_eq!(s.earned_at, Some(2 * DAY + 2 * MIN));
        assert!(s.what.starts_with("First lap under 1:52"), "{}", s.what);
    }

    #[test]
    fn mastery_levels_from_the_pb_date() {
        let laps = run(1, "Kyalami", "m4", 0, 3, 110_000);
        let levels = vec![(Level::Pro, 500, 1, String::new()), (Level::Club, 300, 2, String::new()), (Level::Alien, 900, 3, "Kunos gold".to_string()), (Level::Rookie, 100, 1, String::new())];
        let list = compute(&Facts { laps, levels, ..Facts::default() });
        assert_eq!(get(&list, "club").earned_at, Some(300));
        assert_eq!(get(&list, "pro").earned_at, Some(500));
        assert_eq!(get(&list, "pro-5").value, 2.0);
        assert_eq!(get(&list, "alien").earned_at, Some(900));
        assert!(get(&list, "alien").what.ends_with("(vs Kunos gold)"), "{}", get(&list, "alien").what);
    }

    #[test]
    fn races_podiums_wins_and_places_gained() {
        let races = vec![
            race(1, "m4", 8, 4, 10),
            race(2, "m4", 9, 3, 10),
            race(3, "296", 2, 1, 10),
            race(4, "296", 1, 1, 1), // alone on track: no win
            Race { finished: false, ..race(5, "m4", 1, 1, 10) },
        ];
        let list = compute(&Facts { races: races.clone(), ..Facts::default() });
        assert_eq!(get(&list, "race-1").earned_at, Some(races[0].ended_at));
        assert_eq!(get(&list, "race-10").value, 4.0, "the unfinished race does not count");
        assert_eq!(get(&list, "podium-1").earned_at, Some(races[1].ended_at));
        assert_eq!(get(&list, "win-1").earned_at, Some(races[2].ended_at));
        assert_eq!(get(&list, "win-10").value, 1.0);
        assert_eq!(get(&list, "podium-cars-5").value, 2.0);
        let g = get(&list, "gain-5");
        assert_eq!((g.earned_at, g.what.as_str()), (Some(races[1].ended_at), "P9 to P3, Kyalami GP"));
    }

    #[test]
    fn clean_races_need_clean_laps() {
        let r = race(1, "m4", 3, 2, 10);
        let lap = |i: i64, events: Vec<WheelEvent>| RaceLap {
            game: "evo".into(),
            track: "Kyalami".into(),
            layout: "GP".into(),
            car: "m4".into(),
            recorded_at: r.started_at + i * 2 * MIN,
            lap_ms: 115_000,
            valid: true,
            invalid_reason: None,
            events: Some(events),
        };
        let spin = WheelEvent { pos: 0.5, wheel: 0, kind: Kind::Spin, speed_kmh: 90.0, duration_ms: 200, x: 0.0, z: 0.0 };
        let clean: Vec<RaceLap> = (1..=3).map(|i| lap(i, vec![spin.clone()])).collect();
        let list = compute(&Facts { races: vec![r.clone()], race_laps: clean, ..Facts::default() });
        assert_eq!(get(&list, "clean-1").earned_at, Some(r.ended_at));
        let lock = WheelEvent { kind: Kind::Lock, ..spin };
        let dirty: Vec<RaceLap> = (1..=3).map(|i| lap(i, if i == 2 { vec![lock.clone()] } else { vec![] })).collect();
        let list = compute(&Facts { races: vec![r], race_laps: dirty, ..Facts::default() });
        assert!(get(&list, "clean-1").earned_at.is_none());
    }

    #[test]
    fn valid_laps_in_a_row_broken_by_an_invalid_one_not_by_an_out_lap() {
        let mut laps = run(1, "Kyalami", "m4", 0, 8, 110_000);
        laps.push(PlayerLap { kind: "outlap".into(), valid: false, ..lap(50, "Kyalami", "m4", 17 * MIN, 150_000, false) });
        laps.extend(run(60, "Kyalami", "m4", 18 * MIN, 4, 110_000)); // 12 in a row
        laps.push(lap(70, "Kyalami", "m4", 40 * MIN, 110_000, false));
        laps.extend(run(80, "Kyalami", "m4", 41 * MIN, 5, 110_000));
        let a = get(&compute(&Facts { laps: laps.clone(), ..Facts::default() }), "clean-laps-10").clone();
        assert_eq!((a.earned_at, a.value), (Some(laps[10].recorded_at), 12.0));
    }

    #[test]
    fn ratings_and_safety_grade() {
        let p = |at: i64, value: f64| Point { at, value, delta: 0.0, session_key: Some(at) };
        let s = |at: i64, g: Option<&'static str>| SafetyPoint { at, per10: 0.0, grade: g, session_key: None };
        let f = Facts {
            pace_rating: vec![p(1, 1100.0), p(2, 1300.0), p(3, 2100.0)],
            safety: vec![s(1, None), s(2, Some("C")), s(3, Some("B")), s(4, Some("D"))],
            ..Facts::default()
        };
        let list = compute(&f);
        assert_eq!(get(&list, "pace-club").earned_at, Some(2));
        assert_eq!(get(&list, "pace-pro").earned_at, Some(3));
        assert_eq!(get(&list, "pace-alien").value, 2100.0);
        assert_eq!(get(&list, "safety-b").earned_at, Some(3));
        assert!(get(&list, "safety-a").earned_at.is_none());
    }

    #[test]
    fn days_in_a_row_and_long_sessions() {
        let mut laps = Vec::new();
        for (i, day) in [0, 1, 2, 4, 5].iter().enumerate() {
            laps.extend(run(i as i64 * 100, "Kyalami", "m4", day * DAY + 10 * 3_600_000, if i == 4 { 31 } else { 2 }, 120_000));
        }
        let list = compute(&Facts { laps: laps.clone(), ..Facts::default() });
        let d = get(&list, "days-3");
        assert_eq!((d.earned_at, d.value), (Some(laps[4].recorded_at), 3.0));
        assert_eq!(get(&list, "days-7").value, 3.0);
        let s = get(&list, "session-30");
        assert_eq!(s.earned_at, Some(laps[8 + 29].recorded_at));
        assert_eq!(get(&list, "session-60").earned_at, Some(laps[8 + 29].recorded_at), "30 laps of 2 min");
    }

    #[test]
    fn focus_met_counts_sessions() {
        let list = compute(&Facts { focus_met: vec![(30, 3), (10, 1)], ..Facts::default() });
        let a = get(&list, "focus-1");
        assert_eq!((a.earned_at, a.session_key), (Some(10), Some(1)));
        assert_eq!(get(&list, "focus-5").value, 2.0);
    }

    #[test]
    fn new_ones_are_said_once_and_not_on_the_first_count() {
        let races = vec![race(1, "m4", 5, 3, 10)];
        let list = compute(&Facts { races, ..Facts::default() });
        let (new, map) = newly_earned(&list, None);
        assert!(new.is_empty(), "the first count is quiet");
        assert!(map.contains_key("podium-1"));
        let more = compute(&Facts { races: vec![race(1, "m4", 5, 3, 10), race(2, "m4", 4, 1, 10)], ..Facts::default() });
        let (new, map2) = newly_earned(&more, Some(&map));
        assert_eq!(new.iter().map(|a| a.id).collect::<Vec<_>>(), vec!["win-1"]);
        let (again, _) = newly_earned(&more, Some(&map2));
        assert!(again.is_empty());
        let s = call(&new[0]);
        assert_eq!((s.kind, s.level, s.text.as_str()), ("achievement", Chattiness::Chatty, "Achievement: First win"));
    }
}
