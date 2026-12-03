//! Mastery: a level per car/track, and milestones.
//!
//! - **Level**: the PB against the simulated lap (simlap.rs) as it stands now:
//!   Rookie above 107 %, Club to 107 %, Pro to 104 %, Alien under 102 %. The
//!   simulated lap is learned from the same laps, so it gets faster as the
//!   driving does and a level can drop; with fewer than `MIN_LAPS` valid laps
//!   it says too little, and the combo has no level yet.
//! - **Consistency**: of the last `RECENT` valid laps, how many are within 1 %
//!   of the PB.
//! - **Milestones** are worked out from the laps, the km (distance.rs) and the
//!   race log (races.rs) each time; nothing is stored. PBs are one milestone
//!   per session, so a first hour somewhere new is not twenty of them.
//! - Optional push: the session's milestones added to the iPhone session
//!   summary (notify.rs). Off unless switched on.

use crate::engineer::fmt_lap;
use crate::lockups::{Kind, WheelEvent};
use crate::notify::pretty;
use crate::races::Race;
use crate::sessions::{group_sessions, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::{distance, exclude, races, simlap, Shared};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

/// Valid laps before a combo gets a level.
pub const MIN_LAPS: usize = 3;
/// Consistency looks at this many of the latest valid laps.
const RECENT: usize = 20;
/// Kilometres in one car worth a milestone.
const KM: [u32; 6] = [100, 250, 500, 1000, 2500, 5000];
/// A clean race is at least this many laps.
const CLEAN_LAPS: i32 = 3;
/// The race log is closed a little after the last lap is stored, or before it.
const RACE_SLACK_MS: i64 = 60_000;
const NOTIFY_SETTING: &str = "mastery_notify";

// ---------------------------------------------------------------- levels

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Rookie,
    Club,
    Pro,
    Alien,
}

/// The level of a PB against the simulated lap (exact, no rounding).
pub fn level(pb_ms: i32, sim_ms: i32) -> Level {
    let (pb, sim) = (pb_ms as i64 * 100, sim_ms as i64);
    if pb < sim * 102 {
        Level::Alien
    } else if pb <= sim * 104 {
        Level::Pro
    } else if pb <= sim * 107 {
        Level::Club
    } else {
        Level::Rookie
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Next {
    pub level: Level,
    /// The slowest lap that is in it.
    pub target_ms: i32,
    /// How much the PB has to come down.
    pub gap_ms: i32,
}

pub fn next(pb_ms: i32, sim_ms: i32) -> Option<Next> {
    let sim = sim_ms as i64;
    let (level, target) = match level(pb_ms, sim_ms) {
        Level::Rookie => (Level::Club, sim * 107 / 100),
        Level::Club => (Level::Pro, sim * 104 / 100),
        Level::Pro => (Level::Alien, (sim * 102 - 1) / 100),
        Level::Alien => return None,
    };
    Some(Next { level, target_ms: target as i32, gap_ms: pb_ms - target as i32 })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Consistency {
    /// Laps within 1 % of the PB ...
    pub within: usize,
    /// ... of this many latest valid laps.
    pub of: usize,
}

/// `laps`: valid lap times, oldest first.
pub fn consistency(laps: &[i32], pb_ms: i32) -> Consistency {
    let recent = &laps[laps.len().saturating_sub(RECENT)..];
    Consistency { within: recent.iter().filter(|&&l| l as i64 * 100 <= pb_ms as i64 * 101).count(), of: recent.len() }
}

#[derive(Clone, Debug, Serialize)]
pub struct Combo {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub pb_ms: i32,
    pub pb_lap_id: i64,
    pub valid_laps: usize,
    pub sim_ms: Option<i32>,
    /// PB as a percentage of the simulated lap.
    pub pct: Option<f64>,
    /// None: too few valid laps, or no simulated lap.
    pub level: Option<Level>,
    pub next: Option<Next>,
    pub consistency: Consistency,
    pub last_driven: i64,
}

/// Every car/track with a valid lap, most recently driven first. `sim`: the
/// simulated lap for a combo's valid laps (ids oldest first, PB lap id).
pub fn combos(laps: &[PlayerLap], mut sim: impl FnMut(&[i64], i64) -> Option<i32>) -> Vec<Combo> {
    let mut by: BTreeMap<(&str, &str, &str, &str), Vec<&PlayerLap>> = BTreeMap::new();
    for l in laps.iter().filter(|l| l.counts()) {
        by.entry(l.combo()).or_default().push(l);
    }
    let mut out: Vec<Combo> = by
        .into_iter()
        .map(|((game, track, layout, car), ls)| {
            let pb = ls.iter().min_by_key(|l| (l.lap_ms, l.id)).unwrap();
            let ids: Vec<i64> = ls.iter().map(|l| l.id).collect();
            let sim_ms = (ls.len() >= MIN_LAPS).then(|| sim(&ids, pb.id)).flatten().filter(|&s| s > 0);
            let times: Vec<i32> = ls.iter().map(|l| l.lap_ms).collect();
            Combo {
                game: game.into(),
                track: track.into(),
                layout: layout.into(),
                car: car.into(),
                pb_ms: pb.lap_ms,
                pb_lap_id: pb.id,
                valid_laps: ls.len(),
                sim_ms,
                pct: sim_ms.map(|s| pb.lap_ms as f64 / s as f64 * 100.0),
                level: sim_ms.map(|s| level(pb.lap_ms, s)),
                next: sim_ms.and_then(|s| next(pb.lap_ms, s)),
                consistency: consistency(&times, pb.lap_ms),
                last_driven: ls.iter().map(|l| l.recorded_at).max().unwrap_or(0),
            }
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.last_driven));
    out
}

// ---------------------------------------------------------------- milestones

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Milestone {
    /// "track", "pb", "sub", "km", "win", "podium" or "clean".
    pub kind: &'static str,
    /// Unix ms.
    pub at: i64,
    pub title: String,
    pub detail: String,
    pub game: String,
    /// Empty for km.
    pub track: String,
    pub layout: String,
    pub car: String,
    /// The session page it happened in, when its laps were recorded.
    pub session_key: Option<i64>,
}

fn place(track: &str, layout: &str) -> String {
    if layout.is_empty() { pretty(track) } else { format!("{} {}", pretty(track), pretty(layout)) }
}

/// A gain, rounded to the millisecond as stored: "1.746 s".
fn secs(ms: i32) -> String {
    format!("{}.{:03} s", ms / 1000, ms % 1000)
}

/// "1:52", "58 s": a whole-second lap time.
fn round_lap(s: i32) -> String {
    if s < 60 { format!("{s} s") } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The lowest whole second passed going from `from` to `to`: `to` is under it, `from` was not.
pub fn second_passed(from: i32, to: i32) -> Option<i32> {
    let s = to / 1000 + 1;
    (from >= s * 1000).then_some(s)
}

/// First lap at each track, and per session its best new PB. `laps` oldest first.
pub fn lap_milestones(laps: &[PlayerLap]) -> Vec<Milestone> {
    let mut out = Vec::new();
    let mut seen: HashSet<(&str, &str, &str)> = HashSet::new();
    for l in laps.iter().filter(|l| l.kind == "timed" && l.invalid_reason.as_deref() != Some("pit")) {
        if seen.insert((&l.game, &l.track, &l.layout)) {
            out.push(Milestone {
                kind: "track",
                at: l.recorded_at,
                title: format!("First lap at {}", place(&l.track, &l.layout)),
                detail: format!("{} in the {}", fmt_lap(l.lap_ms), pretty(&l.car)),
                game: l.game.clone(),
                track: l.track.clone(),
                layout: l.layout.clone(),
                car: l.car.clone(),
                session_key: None,
            });
        }
    }
    let groups = group_sessions(laps, SESSION_GAP_MS);
    for m in &mut out {
        m.session_key = groups.iter().find(|s| s[0].combo() == (m.game.as_str(), m.track.as_str(), m.layout.as_str(), m.car.as_str()) && s.iter().any(|l| l.recorded_at == m.at)).map(|s| s[0].id);
    }
    let mut pbs: HashMap<(&str, &str, &str, &str), i32> = HashMap::new();
    for s in groups.iter().rev() {
        let mut ok = s.iter().filter(|l| l.counts());
        let Some(first) = ok.next() else { continue };
        // The first session somewhere is measured from its own first valid lap.
        let before = *pbs.entry(s[0].combo()).or_insert(first.lap_ms);
        let best = std::iter::once(first).chain(ok).min_by_key(|l| (l.lap_ms, l.id)).unwrap();
        if best.lap_ms >= before {
            continue;
        }
        pbs.insert(s[0].combo(), best.lap_ms);
        let sub = second_passed(before, best.lap_ms);
        out.push(Milestone {
            kind: if sub.is_some() { "sub" } else { "pb" },
            at: best.recorded_at,
            title: match sub {
                Some(s) => format!("First lap under {}", round_lap(s)),
                None => format!("New PB {}", fmt_lap(best.lap_ms)),
            },
            detail: match sub {
                Some(_) => format!("PB {}, {} faster", fmt_lap(best.lap_ms), secs(before - best.lap_ms)),
                None => format!("{} faster", secs(before - best.lap_ms)),
            },
            game: best.game.clone(),
            track: best.track.clone(),
            layout: best.layout.clone(),
            car: best.car.clone(),
            session_key: Some(s[0].id),
        });
    }
    out
}

/// Kilometres in a car. Excluded laps count, as on the pages that show km: they were driven.
pub fn km_milestones(laps: &[distance::LapKm]) -> Vec<Milestone> {
    let mut sorted: Vec<&distance::LapKm> = laps.iter().collect();
    sorted.sort_by_key(|l| l.recorded_at);
    let mut sums: HashMap<(&str, &str), f64> = HashMap::new();
    let mut out = Vec::new();
    for l in sorted {
        let sum = sums.entry((&l.game, &l.car)).or_default();
        let before = *sum;
        *sum += l.m;
        for km in KM.iter().filter(|&&k| before < k as f64 * 1000.0 && *sum >= k as f64 * 1000.0) {
            out.push(Milestone {
                kind: "km",
                at: l.recorded_at,
                title: format!("{km} km in the {}", pretty(&l.car)),
                detail: format!("passed at {}", place(&l.track, &l.layout)),
                game: l.game.clone(),
                car: l.car.clone(),
                ..Milestone::default()
            });
        }
    }
    out
}

/// What a race's laps say about track limits and lock-ups.
#[derive(Clone, Debug)]
pub struct RaceLap {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub recorded_at: i64,
    pub lap_ms: i32,
    pub valid: bool,
    pub invalid_reason: Option<String>,
    /// None: the lap was recorded without them, so nothing is known.
    pub events: Option<Vec<WheelEvent>>,
}

impl RaceLap {
    /// No lock-up, not beyond track limits. Wheelspin is fine, a pit stop too.
    fn clean(&self) -> bool {
        let cut = !self.valid && !matches!(self.invalid_reason.as_deref(), Some("pit" | "out lap" | "recording started mid-lap"));
        !cut && self.events.as_ref().is_some_and(|e| e.iter().all(|e| e.kind == Kind::Spin))
    }
}

/// Finished, no contact or penalty, and every lap of it recorded and clean.
pub fn clean_race(r: &Race, laps: &[RaceLap]) -> bool {
    if !r.finished || r.laps < CLEAN_LAPS || r.incidents > 0 || r.penalties.unwrap_or(0) > 0 {
        return false;
    }
    let mine: Vec<&RaceLap> = laps
        .iter()
        .filter(|l| (&l.game, &l.track, &l.layout, &l.car) == (&r.game, &r.track, &r.layout, &r.car))
        .filter(|l| l.recorded_at > r.started_at && l.recorded_at - l.lap_ms as i64 >= r.started_at - RACE_SLACK_MS && l.recorded_at <= r.ended_at + RACE_SLACK_MS)
        .collect();
    mine.len() as i32 >= r.laps && mine.iter().all(|l| l.clean())
}

/// First win and podium (overall and in each car), and clean races. Races run to the flag only.
pub fn race_milestones(races: &[Race], laps: &[RaceLap]) -> Vec<Milestone> {
    let mut sorted: Vec<&Race> = races.iter().filter(|r| r.finished).collect();
    sorted.sort_by_key(|r| (r.ended_at, r.id));
    // Best result class so far, overall ("") and per car: 1 = podium, 2 = win.
    let mut done: HashMap<(&str, &str), u8> = HashMap::new();
    let mut out = Vec::new();
    for r in sorted {
        let mk = |kind: &'static str, title: String, detail: String| Milestone {
            kind,
            at: r.ended_at,
            title,
            detail,
            game: r.game.clone(),
            track: r.track.clone(),
            layout: r.layout.clone(),
            car: r.car.clone(),
            session_key: r.session_key,
        };
        // field_size 0: the game did not say how many cars.
        let class = match r.finish_position {
            Some(1) if r.field_size != 1 => 2u8,
            Some(2 | 3) if r.field_size == 0 || r.field_size > 3 => 1,
            _ => 0,
        };
        let pos = r.finish_position.unwrap_or(0);
        let of = if r.field_size > 0 { format!("P{pos} of {}", r.field_size) } else { format!("P{pos}") };
        if class > 0 {
            let any = done.insert(("", ""), class.max(done.get(&("", "")).copied().unwrap_or(0))).unwrap_or(0);
            let key = (r.game.as_str(), r.car.as_str());
            let car = done.insert(key, class.max(done.get(&key).copied().unwrap_or(0))).unwrap_or(0);
            if class > car {
                let (kind, what) = if class == 2 { ("win", "win") } else { ("podium", "podium") };
                let title = if class > any { format!("First race {what}") } else { format!("First {what} in the {}", pretty(&r.car)) };
                out.push(mk(kind, title, of.clone()));
            }
        }
        if clean_race(r, laps) {
            out.push(mk("clean", "Clean race".into(), format!("{of}, {} laps, no track limits, lock-ups or contact", r.laps)));
        }
    }
    out
}

/// Every milestone, newest first.
pub fn milestones(conn: &Connection, laps: &[PlayerLap]) -> rusqlite::Result<Vec<Milestone>> {
    let mut out = lap_milestones(laps);
    out.extend(km_milestones(&distance::measured(conn)?));
    races::ensure(conn)?;
    let mut log = races::list(conn, i64::MAX)?;
    let groups = group_sessions(laps, SESSION_GAP_MS);
    let spans: Vec<races::SessionSpan> = groups
        .iter()
        .map(|s| races::SessionSpan { key: s[0].id, combo: s[0].combo(), start_ms: s[0].recorded_at - s[0].lap_ms as i64, end_ms: s[s.len() - 1].recorded_at })
        .collect();
    for r in &mut log {
        r.session_key = races::link_session(r, &spans);
    }
    exclude::drop_excluded_races(conn, &mut log);
    out.extend(race_milestones(&log, &race_laps(conn, &log)?));
    out.sort_by_key(|m| std::cmp::Reverse(m.at));
    Ok(out)
}

/// The player's laps from the first race on, with their events.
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

// ---------------------------------------------------------------- push (off by default)

pub fn notify_on(conn: &Connection) -> bool {
    store::setting(conn, NOTIFY_SETTING).as_deref() == Some("1")
}

/// For the iPhone session summary: the newest session's milestones, a line
/// each ("" when off or none). PBs are already in the summary.
pub fn push_lines(conn: &Connection) -> String {
    if !notify_on(conn) {
        return String::new();
    }
    let Ok(laps) = store::player_laps(conn) else { return String::new() };
    let Some(from) = group_sessions(&laps, SESSION_GAP_MS).first().map(|s| s[0].recorded_at - s[0].lap_ms as i64) else { return String::new() };
    let ms = milestones(conn, &laps).unwrap_or_default();
    session_lines(&ms, from)
}

fn session_lines(ms: &[Milestone], from: i64) -> String {
    ms.iter().rev().filter(|m| m.at >= from && m.kind != "pb").map(|m| format!("\n{} ({})", m.title, m.detail)).collect()
}

// ---------------------------------------------------------------- HTTP

#[derive(Serialize)]
pub struct Mastery {
    pub combos: Vec<Combo>,
    /// Newest first.
    pub milestones: Vec<Milestone>,
    pub min_laps: usize,
    pub notify: bool,
}

/// The simulated lap, kept until the combo's valid laps change (it reads every lap's samples).
pub(crate) fn cached_sim(conn: &Connection, ac_root: &std::path::Path, ids: &[i64], pb: i64) -> Option<i32> {
    type Cache = HashMap<i64, (Vec<i64>, Option<i32>)>;
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    let c = C.get_or_init(Mutex::default);
    // By the combo's first valid lap, so a combo has one entry however many laps it gets.
    if let Some((k, v)) = c.lock().unwrap().get(&ids[0]) {
        if k == ids {
            return *v;
        }
    }
    let v = simlap::compute(conn, ac_root, pb).ok().map(|(s, _)| s.lap_ms);
    c.lock().unwrap().insert(ids[0], (ids.to_vec(), v));
    v
}

/// GET /api/mastery: a level per car/track, and the milestones.
async fn mastery_json(State(app): State<Shared>) -> Result<Json<Mastery>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let err = |e: rusqlite::Error| {
            eprintln!("laptrace-server: mastery: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        };
        let conn = store::open(&app.db_path).map_err(err)?;
        let laps = store::player_laps(&conn).map_err(err)?;
        Ok(Json(Mastery {
            combos: combos(&laps, |ids, pb| cached_sim(&conn, &app.ac_root, ids, pb)),
            milestones: milestones(&conn, &laps).map_err(err)?,
            min_laps: MIN_LAPS,
            notify: notify_on(&conn),
        }))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(Serialize, Deserialize)]
struct Notify {
    enabled: bool,
}

/// PUT /api/mastery/notify {"enabled": bool}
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
    Router::new().route("/api/mastery", get(mastery_json)).route("/api/mastery/notify", axum::routing::put(notify_put))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn lap(id: i64, car: &str, end_min: i64, ms: i32) -> PlayerLap {
        PlayerLap {
            id,
            game: "evo".into(),
            track: "Kyalami".into(),
            layout: "GP".into(),
            car: car.into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid: true,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 4500.0,
            recorded_at: end_min * MIN,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn race(id: i64, car: &str, pos: i32) -> Race {
        Race {
            id,
            started_at: id * 100 * MIN,
            ended_at: id * 100 * MIN + 6 * MIN,
            game: "evo".into(),
            track: "Kyalami".into(),
            layout: "GP".into(),
            car: car.into(),
            finish_position: Some(pos),
            field_size: 10,
            laps: 3,
            finished: true,
            ..Race::default()
        }
    }

    fn race_laps_of(r: &Race, events: Option<Vec<WheelEvent>>) -> Vec<RaceLap> {
        (1..=3)
            .map(|i| RaceLap {
                game: r.game.clone(),
                track: r.track.clone(),
                layout: r.layout.clone(),
                car: r.car.clone(),
                recorded_at: r.started_at + i * 2 * MIN,
                lap_ms: 115_000,
                valid: true,
                invalid_reason: None,
                events: events.clone(),
            })
            .collect()
    }

    fn ev(kind: Kind) -> WheelEvent {
        WheelEvent { pos: 0.5, wheel: 0, kind, speed_kmh: 100.0, duration_ms: 200, x: 0.0, z: 0.0 }
    }

    #[test]
    fn levels_at_their_edges() {
        let sim = 100_000;
        assert_eq!(level(107_001, sim), Level::Rookie);
        assert_eq!(level(107_000, sim), Level::Club);
        assert_eq!(level(104_001, sim), Level::Club);
        assert_eq!(level(104_000, sim), Level::Pro);
        assert_eq!(level(102_000, sim), Level::Pro);
        assert_eq!(level(101_999, sim), Level::Alien);
        assert_eq!(level(99_000, sim), Level::Alien);
    }

    #[test]
    fn the_next_levels_target_is_in_that_level_and_a_millisecond_more_is_not() {
        for sim in [100_000, 106_976, 56_890, 100_217, 152_014] {
            for pb in [sim * 11 / 10, sim * 105 / 100, sim * 103 / 100] {
                let n = next(pb, sim).unwrap();
                assert_eq!(level(n.target_ms, sim), n.level, "{sim} {pb}");
                assert!(level(n.target_ms + 1, sim) < n.level, "{sim} {pb}");
                assert!(n.gap_ms > 0 && n.gap_ms == pb - n.target_ms);
            }
        }
        // The player's Kyalami 296 on 30 November: six thousandths from Pro.
        assert_eq!(next(111_261, 106_976), Some(Next { level: Level::Pro, target_ms: 111_255, gap_ms: 6 }));
        assert_eq!(next(101_000, 100_000), None);
    }

    #[test]
    fn consistency_counts_the_latest_laps_within_one_percent() {
        assert_eq!(consistency(&[105_000, 101_000, 100_000, 101_001], 100_000), Consistency { within: 2, of: 4 });
        let many: Vec<i32> = std::iter::repeat_n(120_000, 30).chain(std::iter::repeat_n(100_500, 19)).chain([100_000]).collect();
        assert_eq!(consistency(&many, 100_000), Consistency { within: 20, of: 20 });
    }

    #[test]
    fn a_combo_gets_a_level_once_it_has_enough_valid_laps() {
        let mut laps = vec![lap(1, "296", 2, 115_000), lap(2, "296", 4, 110_000), lap(3, "m4", 6, 111_000)];
        let mut bad = lap(4, "296", 8, 90_000);
        bad.valid = false;
        laps.push(bad);
        let c = combos(&laps, |_, _| panic!("not simulated with too few laps"));
        assert_eq!(c.iter().map(|c| (c.car.as_str(), c.valid_laps, c.level)).collect::<Vec<_>>(), vec![("m4", 1, None), ("296", 2, None)]);
        laps.push(lap(5, "296", 10, 109_000));
        let c = combos(&laps, |ids, pb| {
            assert_eq!((ids, pb), (&[1, 2, 5][..], 5));
            Some(105_000)
        });
        assert_eq!((c[0].car.as_str(), c[0].pb_ms, c[0].level), ("296", 109_000, Some(Level::Pro)));
        assert_eq!(c[0].next.as_ref().unwrap().level, Level::Alien);
        let none = combos(&laps, |_, _| None);
        assert_eq!((none[0].level, none[0].next.clone(), none[0].pct), (None, None, None));
    }

    #[test]
    fn passing_whole_seconds() {
        assert_eq!(second_passed(113_007, 111_261), Some(112));
        assert_eq!(second_passed(112_000, 111_999), Some(112), "1:52.000 is not under 1:52");
        assert_eq!(second_passed(111_900, 111_261), None);
        assert_eq!(round_lap(112), "1:52");
        assert_eq!(round_lap(58), "58 s");
    }

    #[test]
    fn one_pb_milestone_per_session_and_the_first_lap_at_a_track_once() {
        let laps = vec![
            lap(1, "296", 2, 118_591),
            lap(2, "296", 4, 114_560),
            lap(3, "296", 6, 113_007),
            lap(4, "296", 8, 114_000),
            lap(5, "296", 500, 112_900),
            lap(6, "296", 900, 112_500),
            lap(7, "296", 1300, 112_700),
        ];
        let m = lap_milestones(&laps);
        let t: Vec<(&str, &str, &str, Option<i64>)> = m.iter().map(|m| (m.kind, m.title.as_str(), m.detail.as_str(), m.session_key)).collect();
        assert_eq!(
            t,
            vec![
                ("track", "First lap at Kyalami GP", "1:58.591 in the 296", Some(1)),
                ("sub", "First lap under 1:54", "PB 1:53.007, 5.584 s faster", Some(1)),
                ("sub", "First lap under 1:53", "PB 1:52.900, 0.107 s faster", Some(5)),
                ("pb", "New PB 1:52.500", "0.400 s faster", Some(6)),
            ]
        );
    }

    #[test]
    fn a_stop_in_the_pits_or_an_out_lap_is_not_a_first_lap() {
        let mut a = lap(1, "audi", 2, 6_780);
        (a.valid, a.invalid_reason) = (false, Some("pit".into()));
        let mut b = lap(2, "audi", 4, 120_000);
        (b.valid, b.kind) = (false, "outlap".into());
        let mut c = lap(3, "audi", 6, 115_000);
        (c.valid, c.invalid_reason) = (false, Some("4 tyres off track".into()));
        let m = lap_milestones(&[a, b, c]);
        assert_eq!(m.iter().map(|m| (m.kind, m.at)).collect::<Vec<_>>(), vec![("track", 6 * MIN)]);
    }

    #[test]
    fn km_in_each_car() {
        let l = |car: &str, at: i64, m: f64| distance::LapKm { game: "evo".into(), track: "Spa".into(), layout: "".into(), car: car.into(), excluded: false, recorded_at: at, m };
        let m = km_milestones(&[l("m4", 30, 200_000.0), l("m4", 10, 60_000.0), l("m4", 20, 40_000.0), l("296", 40, 99_999.0)]);
        assert_eq!(m.iter().map(|m| (m.title.as_str(), m.at)).collect::<Vec<_>>(), vec![("100 km in the M4", 20), ("250 km in the M4", 30)]);
    }

    #[test]
    fn first_podium_then_first_win_overall_then_per_car() {
        let mut left = race(1, "m4", 1);
        left.finished = false;
        let mut alone = race(2, "m4", 1);
        alone.field_size = 1;
        let log = vec![left, alone, race(3, "m4", 3), race(4, "m4", 2), race(5, "m4", 1), race(6, "audi", 1), race(7, "audi", 2), race(8, "audi", 1), race(9, "m4", 5)];
        let m = race_milestones(&log, &[]);
        assert_eq!(
            m.iter().map(|m| (m.title.as_str(), m.at / MIN / 100, m.detail.as_str())).collect::<Vec<_>>(),
            vec![("First race podium", 3, "P3 of 10"), ("First race win", 5, "P1 of 10"), ("First win in the Audi", 6, "P1 of 10")]
        );
    }

    #[test]
    fn a_clean_race_needs_every_lap_known_and_clean() {
        let r = race(1, "m4", 6);
        assert!(clean_race(&r, &race_laps_of(&r, Some(vec![]))));
        assert!(clean_race(&r, &race_laps_of(&r, Some(vec![ev(Kind::Spin)]))), "wheelspin is fine");
        assert!(!clean_race(&r, &race_laps_of(&r, Some(vec![ev(Kind::Lock)]))));
        assert!(!clean_race(&r, &race_laps_of(&r, Some(vec![ev(Kind::Off)]))));
        assert!(!clean_race(&r, &race_laps_of(&r, None)), "recorded without events: not known");
        let ok = race_laps_of(&r, Some(vec![]));
        assert!(!clean_race(&r, &ok[1..]), "a lap missing");
        let mut cut = ok.clone();
        (cut[1].valid, cut[1].invalid_reason) = (false, Some("invalid (game)".into()));
        assert!(!clean_race(&r, &cut));
        let mut stop = ok.clone();
        (stop[1].valid, stop[1].invalid_reason) = (false, Some("pit".into()));
        assert!(clean_race(&r, &stop), "a pit stop is not a cut");
        for bad in [Race { incidents: 1, ..r.clone() }, Race { penalties: Some(1), ..r.clone() }, Race { finished: false, ..r.clone() }, Race { laps: 2, ..r.clone() }] {
            assert!(!clean_race(&bad, &ok));
        }
        assert_eq!(race_milestones(&[r], &ok).iter().map(|m| m.kind).collect::<Vec<_>>(), vec!["clean"]);
    }

    #[test]
    fn push_is_off_by_default_and_only_names_this_sessions_milestones() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)").unwrap();
        assert!(!notify_on(&conn));
        assert_eq!(push_lines(&conn), "");
        store::set_setting(&conn, NOTIFY_SETTING, "1").unwrap();
        assert!(notify_on(&conn));
        let m = |kind: &'static str, at: i64| Milestone { kind, at, title: format!("{kind} {at}"), detail: "d".into(), ..Milestone::default() };
        assert_eq!(session_lines(&[m("win", 9), m("pb", 8), m("km", 7), m("track", 3)], 5), "\nkm 7 (d)\nwin 9 (d)");
    }
}
