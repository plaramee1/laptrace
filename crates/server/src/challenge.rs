//! Weekly challenge (#166): each week (Monday to Sunday, the browser's time
//! zone) one car/track with a personal target time.
//!
//! - **Pick**: made the first time the week is asked for, from the laps driven
//!   *before* its Monday, so it is the same whenever it is first opened. Any
//!   car/track with `mastery::MIN_LAPS` valid laps can come up; each is weighed
//!   by how near it is to its next mastery level, how long it has not been
//!   driven, and whether its car or track is starred (stars.rs). The last two
//!   weeks' picks sit out. The draw is seeded by the week, so it is
//!   deterministic.
//! - **Target**: the next level's time when that is within `LEVEL_REACH` of the
//!   PB, else `STEP_PERMIL` under the PB (at least `STEP_MIN_MS`).
//! - **Met**: a counted lap (valid, timed, not in an excluded session) on that
//!   car/track during the week, under the target. Worked out from the laps each
//!   time; nothing but the pick is stored.
//! - **Reroll**: once a week, while not met; the next draw of the same seed
//!   with the current pick left out.
//!
//! The table is created on first use, so store.rs needs no change.

use crate::engineer::fmt_lap;
use crate::mastery::{self, Level, MIN_LAPS};
use crate::store::{self, PlayerLap};
use crate::weekly::{week_start, DAY_MS, WEEK_MS};
use crate::{stars, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// The next level is the target when it is this share of the PB away or less.
const LEVEL_REACH: f64 = 0.01;
/// Otherwise the target is this many thousandths under the PB ...
const STEP_PERMIL: i32 = 4;
/// ... and at least this much.
const STEP_MIN_MS: i32 = 100;
/// Picks of this many earlier weeks are not picked again (unless nothing else is left).
const REST_WEEKS: i64 = 2;
/// Rerolls allowed per week.
pub const REROLLS: i32 = 1;
/// Past weeks listed.
const HISTORY: usize = 26;
/// A week is found within this of its computed Monday, so a clock change does not start a second one.
const SLACK_MS: i64 = 12 * 3_600_000;

// ---------------------------------------------------------------- picking

/// A car/track that can be picked, as of the week's Monday.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub pb_ms: i32,
    /// The reference lap the level is measured against (references.rs).
    pub ref_ms: Option<i32>,
    /// What the next level's time is: "Kunos silver", "AI 100 %"…
    pub against: Option<String>,
    pub level: Option<Level>,
    pub next: Option<mastery::Next>,
    pub last_driven: i64,
    pub starred: bool,
}

impl Candidate {
    fn key(&self) -> (&str, &str, &str, &str) {
        (&self.game, &self.track, &self.layout, &self.car)
    }

    /// 0..1: 1 at the next level, 0 three per cent of the reference lap away or more.
    fn near(&self) -> f64 {
        match (&self.next, self.ref_ms) {
            (Some(n), Some(s)) if s > 0 => 1.0 - (n.gap_ms as f64 / s as f64 / 0.03).clamp(0.0, 1.0),
            _ if self.level == Some(Level::Alien) => 0.2,
            _ => 0.0,
        }
    }

    /// 0..1: 0 if driven in the two days before Monday, 1 at four weeks or more.
    fn stale(&self, monday: i64) -> f64 {
        let days = (monday - self.last_driven) as f64 / DAY_MS as f64;
        ((days - 2.0) / 26.0).clamp(0.0, 1.0)
    }

    pub fn weight(&self, monday: i64) -> f64 {
        0.2 + self.near() + self.stale(monday) + if self.starred { 0.5 } else { 0.0 }
    }
}

/// splitmix64: a well-spread number from the week and the draw.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The draw'th pick of the week: a weighted choice, the same for the same
/// inputs. `rest`: combos that sit out (unless nothing else is left).
pub fn pick<'a>(cands: &'a [Candidate], monday: i64, draw: u32, rest: &[(String, String, String, String)]) -> Option<&'a Candidate> {
    let resting = |c: &Candidate| rest.iter().any(|r| (r.0.as_str(), r.1.as_str(), r.2.as_str(), r.3.as_str()) == c.key());
    let mut pool: Vec<&Candidate> = cands.iter().filter(|c| !resting(c)).collect();
    if pool.is_empty() {
        pool = cands.iter().collect();
    }
    pool.sort_by(|a, b| a.key().cmp(&b.key()));
    let total: f64 = pool.iter().map(|c| c.weight(monday)).sum();
    if pool.is_empty() || total <= 0.0 {
        return None;
    }
    let r = (mix(monday as u64 ^ (draw as u64).wrapping_mul(0xA24B_AED4_963E_E407)) >> 11) as f64 / (1u64 << 53) as f64 * total;
    let mut acc = 0.0;
    for c in &pool {
        acc += c.weight(monday);
        if r < acc {
            return Some(c);
        }
    }
    pool.last().copied()
}

/// The target time, and what it means.
pub fn target(c: &Candidate) -> (i32, String) {
    if let Some(n) = &c.next {
        // gap 0: the pace is there and consistency is not, so no level time to beat.
        if n.gap_ms > 0 && (n.gap_ms as f64) <= c.pb_ms as f64 * LEVEL_REACH {
            let vs = c.against.as_deref().map(|a| format!(" ({a})")).unwrap_or_default();
            return (n.target_ms, format!("{} reaches {}{vs}", fmt_lap(n.target_ms), level_name(n.level)));
        }
    }
    let step = ((c.pb_ms * STEP_PERMIL / 1000 + 5) / 10 * 10).max(STEP_MIN_MS);
    (c.pb_ms - step, format!("{}.{:02} s under your PB", step / 1000, step % 1000 / 10))
}

fn level_name(l: Level) -> &'static str {
    match l {
        Level::Rookie => "Rookie",
        Level::Club => "Club",
        Level::Pro => "Pro",
        Level::Alien => "Alien",
    }
}

/// Why this one came up: "0.50 s to Pro · not driven for 3 weeks · starred".
pub fn reason(c: &Candidate, monday: i64) -> String {
    let mut out = Vec::new();
    if let Some(n) = &c.next {
        let cs = (n.gap_ms.max(0) + 9) / 10; // hundredths, rounded up as the mastery page does
        out.push(format!("{}.{:02} s to {}", cs / 100, cs % 100, level_name(n.level)));
    }
    let days = (monday - c.last_driven) / DAY_MS;
    if days >= 14 {
        out.push(format!("not driven for {} weeks", days / 7));
    } else if days >= 7 {
        out.push("not driven last week".into());
    }
    if c.starred {
        out.push("starred".into());
    }
    out.join(" · ")
}

/// Letters and digits only, lower case: "Mazda MX-5 ND Cup" → "mazdamx5ndcup".
fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

/// A star on the car or the track. EVO's car stars hold its car id
/// (`evo:ks_bmw_m4_gt3`) while laps hold the name ("BMW M4 GT3 Evo"): matched
/// on letters and digits, one a prefix of the other.
pub fn is_starred(s: &stars::Stars, game: &str, track: &str, layout: &str, car: &str) -> bool {
    let low = |x: String| x.to_lowercase();
    let track_on = s.tracks.iter().any(|k| *k == low(format!("{game}:{track}|{layout}")) || *k == low(format!("{game}:{track}|")));
    let name = squash(car);
    let car_on = s.cars.iter().any(|k| {
        let Some(id) = k.strip_prefix(&format!("{game}:")) else { return false };
        if id.eq_ignore_ascii_case(car) {
            return true;
        }
        let id = squash(id.strip_prefix("ks_").unwrap_or(id));
        !id.is_empty() && !name.is_empty() && (name.starts_with(&id) || id.starts_with(&name))
    });
    track_on || car_on
}

/// The car/tracks that can come up for the week starting `monday`: laps before it only.
/// `levels`: mastery's combos for those laps (`mastery::live_combos`).
pub fn candidates(laps: &[PlayerLap], monday: i64, levels: impl FnOnce(&[PlayerLap]) -> Vec<mastery::Combo>, st: &stars::Stars) -> Vec<Candidate> {
    let before: Vec<PlayerLap> = laps.iter().filter(|l| l.recorded_at < monday).cloned().collect();
    levels(&before)
        .into_iter()
        .filter(|c| c.valid_laps >= MIN_LAPS)
        .map(|c| Candidate {
            starred: is_starred(st, &c.game, &c.track, &c.layout, &c.car),
            game: c.game,
            track: c.track,
            layout: c.layout,
            car: c.car,
            pb_ms: c.pb_ms,
            ref_ms: c.reference.as_ref().map(|r| r.base_ms),
            against: c.reference.as_ref().zip(c.next.as_ref()).map(|(r, n)| r.against(n.level)),
            level: c.level,
            next: c.next,
            last_driven: c.last_driven,
        })
        .collect()
}

// ---------------------------------------------------------------- stored weeks

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub week_start: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub target_ms: i32,
    pub pb_ms: i32,
    pub goal: String,
    pub reason: String,
    pub rerolls: i32,
}

pub fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS weekly_challenges (week_start INTEGER PRIMARY KEY, game TEXT NOT NULL, track TEXT NOT NULL, layout TEXT NOT NULL, car TEXT NOT NULL,
         target_ms INTEGER NOT NULL, pb_ms INTEGER NOT NULL, goal TEXT NOT NULL, reason TEXT NOT NULL, rerolls INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL)",
    )
}

const COLS: &str = "week_start, game, track, layout, car, target_ms, pb_ms, goal, reason, rerolls";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        week_start: r.get(0)?,
        game: r.get(1)?,
        track: r.get(2)?,
        layout: r.get(3)?,
        car: r.get(4)?,
        target_ms: r.get(5)?,
        pb_ms: r.get(6)?,
        goal: r.get(7)?,
        reason: r.get(8)?,
        rerolls: r.get(9)?,
    })
}

/// The stored week starting near `monday`.
fn find(conn: &Connection, monday: i64) -> rusqlite::Result<Option<Row>> {
    conn.query_row(&format!("SELECT {COLS} FROM weekly_challenges WHERE week_start > ?1 AND week_start < ?2 ORDER BY week_start LIMIT 1"), params![monday - SLACK_MS, monday + SLACK_MS], row)
        .optional()
}

/// Earlier weeks, newest first.
fn earlier(conn: &Connection, monday: i64, n: usize) -> rusqlite::Result<Vec<Row>> {
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM weekly_challenges WHERE week_start <= ?1 ORDER BY week_start DESC LIMIT ?2"))?;
    let rows = st.query_map(params![monday - SLACK_MS, n as i64], row)?;
    rows.collect()
}

fn draw_row(cands: &[Candidate], monday: i64, draw: u32, rest: &[(String, String, String, String)], rerolls: i32) -> Option<Row> {
    let c = pick(cands, monday, draw, rest)?;
    let (target_ms, goal) = target(c);
    Some(Row {
        week_start: monday,
        game: c.game.clone(),
        track: c.track.clone(),
        layout: c.layout.clone(),
        car: c.car.clone(),
        target_ms,
        pb_ms: c.pb_ms,
        goal,
        reason: reason(c, monday),
        rerolls,
    })
}

fn put(conn: &Connection, r: &Row, now_ms: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO weekly_challenges (week_start, game, track, layout, car, target_ms, pb_ms, goal, reason, rerolls, created_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![r.week_start, r.game, r.track, r.layout, r.car, r.target_ms, r.pb_ms, r.goal, r.reason, r.rerolls, now_ms],
    )?;
    Ok(())
}

fn resting(conn: &Connection, monday: i64) -> rusqlite::Result<Vec<(String, String, String, String)>> {
    Ok(earlier(conn, monday, REST_WEEKS as usize)?
        .into_iter()
        .filter(|r| r.week_start > monday - (REST_WEEKS + 1) * WEEK_MS)
        .map(|r| (r.game, r.track, r.layout, r.car))
        .collect())
}

/// This week's pick, made and stored if it is not yet.
pub fn ensure(conn: &Connection, monday: i64, cands: impl FnOnce() -> Vec<Candidate>, now_ms: i64) -> rusqlite::Result<Option<Row>> {
    create_table(conn)?;
    if let Some(r) = find(conn, monday)? {
        return Ok(Some(r));
    }
    let rest = resting(conn, monday)?;
    let Some(r) = draw_row(&cands(), monday, 0, &rest, 0) else { return Ok(None) };
    put(conn, &r, now_ms)?;
    Ok(Some(r))
}

#[derive(Debug, PartialEq)]
pub enum RerollError {
    /// No pick this week, or nothing else to pick.
    Nothing,
    /// The week's reroll is used.
    Used,
    /// Met already.
    Met,
    Db,
}

impl From<rusqlite::Error> for RerollError {
    fn from(_: rusqlite::Error) -> Self {
        RerollError::Db
    }
}

/// Swap this week's pick for another, once.
pub fn reroll(conn: &Connection, monday: i64, cands: &[Candidate], laps: &[PlayerLap], now_ms: i64) -> Result<Row, RerollError> {
    create_table(conn)?;
    let cur = find(conn, monday)?.ok_or(RerollError::Nothing)?;
    if cur.rerolls >= REROLLS {
        return Err(RerollError::Used);
    }
    if progress(&cur, laps).met_at.is_some() {
        return Err(RerollError::Met);
    }
    let mut rest = resting(conn, cur.week_start)?;
    rest.push((cur.game.clone(), cur.track.clone(), cur.layout.clone(), cur.car.clone()));
    let others: Vec<Candidate> = cands.iter().filter(|c| c.key() != (cur.game.as_str(), cur.track.as_str(), cur.layout.as_str(), cur.car.as_str())).cloned().collect();
    let next = draw_row(&others, cur.week_start, cur.rerolls as u32 + 1, &rest, cur.rerolls + 1).ok_or(RerollError::Nothing)?;
    put(conn, &next, now_ms)?;
    Ok(next)
}

// ---------------------------------------------------------------- progress

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Progress {
    /// Best counted lap that week.
    pub best_ms: Option<i32>,
    pub best_lap_id: Option<i64>,
    /// Counted laps that week.
    pub laps: usize,
    /// When the first lap under the target ended.
    pub met_at: Option<i64>,
    pub met_lap_id: Option<i64>,
}

/// How the week went: counted laps on the pick, inside the week.
pub fn progress(r: &Row, laps: &[PlayerLap]) -> Progress {
    let end = r.week_start + WEEK_MS;
    let mine: Vec<&PlayerLap> = laps
        .iter()
        .filter(|l| l.counts() && l.combo() == (r.game.as_str(), r.track.as_str(), r.layout.as_str(), r.car.as_str()) && l.recorded_at >= r.week_start && l.recorded_at < end)
        .collect();
    let best = mine.iter().min_by_key(|l| (l.lap_ms, l.id));
    let met = mine.iter().filter(|l| l.lap_ms < r.target_ms).min_by_key(|l| (l.recorded_at, l.id));
    Progress { best_ms: best.map(|l| l.lap_ms), best_lap_id: best.map(|l| l.id), laps: mine.len(), met_at: met.map(|l| l.recorded_at), met_lap_id: met.map(|l| l.id) }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub week_start: i64,
    pub week_end: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub target_ms: i32,
    /// The PB when it was picked.
    pub pb_ms: i32,
    /// What the target means: "0.42 s under your PB".
    pub goal: String,
    /// Why it came up: "0.50 s to Pro · starred".
    pub reason: String,
    pub rerolls: i32,
    pub can_reroll: bool,
    #[serde(flatten)]
    pub progress: Progress,
}

fn view(r: Row, laps: &[PlayerLap], current: bool) -> View {
    let p = progress(&r, laps);
    View {
        week_end: r.week_start + WEEK_MS,
        can_reroll: current && r.rerolls < REROLLS && p.met_at.is_none(),
        progress: p,
        week_start: r.week_start,
        game: r.game,
        track: r.track,
        layout: r.layout,
        car: r.car,
        target_ms: r.target_ms,
        pb_ms: r.pb_ms,
        goal: r.goal,
        reason: r.reason,
        rerolls: r.rerolls,
    }
}

#[derive(Debug, Serialize)]
pub struct Challenge {
    /// None: nothing has enough laps yet.
    pub current: Option<View>,
    /// Earlier weeks, newest first.
    pub history: Vec<View>,
    pub min_laps: usize,
}

fn build(conn: &Connection, monday: i64, cur: Option<Row>, laps: &[PlayerLap]) -> rusqlite::Result<Challenge> {
    let history = earlier(conn, monday, HISTORY)?.into_iter().map(|r| view(r, laps, false)).collect();
    Ok(Challenge { current: cur.map(|r| view(r, laps, true)), history, min_laps: MIN_LAPS })
}

// ---------------------------------------------------------------- HTTP

#[derive(Deserialize)]
pub struct Tz {
    /// Minutes east of UTC (the browser's −getTimezoneOffset()).
    #[serde(default)]
    pub tz: i64,
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/challenge", get(get_http)).route("/api/challenge/reroll", post(reroll_http))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn all_candidates(conn: &Connection, ac_root: &std::path::Path, laps: &[PlayerLap], monday: i64) -> Vec<Candidate> {
    let st = stars::load(conn).unwrap_or(stars::Stars { cars: vec![], tracks: vec![], favourites: vec![], last: None });
    candidates(laps, monday, |ls| mastery::live_combos(conn, ac_root, ls), &st)
}

fn err(e: rusqlite::Error) -> StatusCode {
    eprintln!("laptrace-server: challenge: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

/// GET /api/challenge?tz=: this week's pick (made now if need be) and the earlier weeks.
async fn get_http(State(app): State<Shared>, Query(q): Query<Tz>) -> Result<Json<Challenge>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(err)?;
        let laps = store::player_laps(&conn).map_err(err)?;
        let monday = week_start(now_ms(), q.tz);
        let cur = ensure(&conn, monday, || all_candidates(&conn, &app.ac_root, &laps, monday), now_ms()).map_err(err)?;
        build(&conn, monday, cur, &laps).map(Json).map_err(err)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// POST /api/challenge/reroll?tz=: another pick for this week, once.
async fn reroll_http(State(app): State<Shared>, Query(q): Query<Tz>) -> Result<Json<Challenge>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || {
        let e500 = |e: rusqlite::Error| (err(e), String::new());
        let conn = store::open(&app.db_path).map_err(e500)?;
        let laps = store::player_laps(&conn).map_err(e500)?;
        let monday = week_start(now_ms(), q.tz);
        let cands = all_candidates(&conn, &app.ac_root, &laps, monday);
        let r = reroll(&conn, monday, &cands, &laps, now_ms()).map_err(|e| match e {
            RerollError::Nothing => (StatusCode::CONFLICT, "Nothing else to pick this week.".to_string()),
            RerollError::Used => (StatusCode::CONFLICT, "This week's reroll is used.".to_string()),
            RerollError::Met => (StatusCode::CONFLICT, "This week's challenge is already met.".to_string()),
            RerollError::Db => (StatusCode::INTERNAL_SERVER_ERROR, String::new()),
        })?;
        build(&conn, monday, Some(r), &laps).map(Json).map_err(e500)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, String::new()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: i64 = 1_764_547_200_000; // Mon 1 Dec 2025 00:00 UTC

    fn cand(track: &str, car: &str, pb: i32, gap: Option<i32>, days_ago: i64, starred: bool) -> Candidate {
        let r = crate::references::Reference::fixed(crate::references::Kind::Ai, 100_000, None);
        Candidate {
            game: "evo".into(),
            track: track.into(),
            layout: "GP".into(),
            car: car.into(),
            pb_ms: pb,
            ref_ms: Some(r.base_ms),
            against: Some(r.label.clone()),
            level: Some(mastery::level(pb, &r, true)),
            next: gap.map(|g| mastery::Next { level: Level::Pro, target_ms: pb - g, gap_ms: g }),
            last_driven: MON - days_ago * DAY_MS,
            starred,
        }
    }

    fn lap(id: i64, track: &str, car: &str, at: i64, ms: i32) -> PlayerLap {
        PlayerLap {
            id,
            game: "evo".into(),
            track: track.into(),
            layout: "GP".into(),
            car: car.into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid: true,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 4500.0,
            recorded_at: at,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn some() -> Vec<Candidate> {
        vec![
            cand("Kyalami", "Ferrari 296 GT3", 105_000, Some(900), 1, false),
            cand("Laguna Seca", "Mazda MX-5 ND Cup", 106_000, Some(2_500), 20, true),
            cand("Monza", "BMW M4 GT3 Evo", 108_000, Some(4_000), 3, false),
            cand("Spa", "BMW M4 GT3 Evo", 110_000, None, 40, false),
        ]
    }

    #[test]
    fn the_pick_is_the_same_for_the_same_week() {
        let c = some();
        let mut shuffled = c.clone();
        shuffled.reverse();
        for w in 0..20 {
            let m = MON + w * WEEK_MS;
            assert_eq!(pick(&c, m, 0, &[]), pick(&shuffled, m, 0, &[]));
            assert_eq!(pick(&c, m, 0, &[]).unwrap().key(), pick(&c, m, 0, &[]).unwrap().key());
        }
    }

    #[test]
    fn weeks_spread_over_the_combos() {
        let c = some();
        let mut seen = std::collections::HashSet::new();
        for w in 0..60 {
            seen.insert(pick(&c, MON + w * WEEK_MS, 0, &[]).unwrap().track.clone());
        }
        assert_eq!(seen.len(), 4, "{seen:?}");
    }

    #[test]
    fn near_stale_and_starred_weigh_more() {
        let near = cand("A", "x", 105_000, Some(100), 0, false);
        let far = cand("A", "x", 105_000, Some(3_000), 0, false);
        assert!(near.weight(MON) > far.weight(MON));
        let stale = cand("A", "x", 105_000, Some(3_000), 30, false);
        assert!(stale.weight(MON) > far.weight(MON));
        let star = cand("A", "x", 105_000, Some(3_000), 0, true);
        assert!(star.weight(MON) > far.weight(MON));
    }

    #[test]
    fn resting_combos_sit_out_unless_nothing_is_left() {
        let c = some();
        let rest: Vec<_> = c[..3].iter().map(|c| (c.game.clone(), c.track.clone(), c.layout.clone(), c.car.clone())).collect();
        for w in 0..10 {
            assert_eq!(pick(&c, MON + w * WEEK_MS, 0, &rest).unwrap().track, "Spa");
        }
        let all: Vec<_> = c.iter().map(|c| (c.game.clone(), c.track.clone(), c.layout.clone(), c.car.clone())).collect();
        assert!(pick(&c, MON, 0, &all).is_some());
        assert!(pick(&[], MON, 0, &[]).is_none());
    }

    #[test]
    fn target_is_the_next_level_when_close_else_under_the_pb() {
        let (t, g) = target(&cand("A", "x", 105_000, Some(900), 0, false));
        assert_eq!((t, g.as_str()), (104_100, "1:44.100 reaches Pro (AI 100 %)"));
        // Fast enough already, consistency missing: beat the PB instead of a slower level time.
        let (t, g) = target(&cand("A", "x", 105_000, Some(0), 0, false));
        assert_eq!((t, g.as_str()), (104_580, "0.42 s under your PB"));
        let (t, g) = target(&cand("A", "x", 105_000, Some(2_000), 0, false));
        assert_eq!((t, g.as_str()), (104_580, "0.42 s under your PB"));
        let (t, _) = target(&cand("A", "x", 20_000, None, 0, false));
        assert_eq!(t, 19_900, "at least 0.1 s");
    }

    #[test]
    fn reason_says_why() {
        let c = cand("A", "x", 105_000, Some(2_501), 22, true);
        assert_eq!(reason(&c, MON), "2.51 s to Pro · not driven for 3 weeks · starred");
        assert_eq!(reason(&cand("A", "x", 105_000, None, 1, false), MON), "");
    }

    #[test]
    fn stars_match_evo_ids_and_tracks() {
        let s = stars::Stars { cars: vec!["evo:ks_mazda_mx5_nd_cup".into(), "ac:ks_mazda_mx5_cup".into()], tracks: vec!["evo:monza|gp".into(), "ac:lilski_road_america|".into()], favourites: vec![], last: None };
        assert!(is_starred(&s, "evo", "Laguna Seca", "GP", "Mazda MX-5 ND Cup"));
        assert!(is_starred(&s, "ac", "x", "", "ks_mazda_mx5_cup"));
        assert!(is_starred(&s, "evo", "Monza", "GP", "Ferrari 296 GT3"));
        assert!(is_starred(&s, "ac", "lilski_road_america", "", "other"));
        assert!(!is_starred(&s, "evo", "Kyalami", "GP", "Ferrari 296 GT3"));
        assert!(!is_starred(&s, "ac", "Laguna Seca", "GP", "Mazda MX-5 ND Cup"), "an EVO star is not an AC one");
    }

    #[test]
    fn candidates_use_laps_before_monday_and_need_min_laps() {
        let st = stars::Stars { cars: vec![], tracks: vec![], favourites: vec![], last: None };
        let mut laps: Vec<PlayerLap> = (0..3).map(|i| lap(i, "Kyalami", "F", MON - DAY_MS + i, 100_000 + i as i32)).collect();
        laps.push(lap(10, "Monza", "F", MON - DAY_MS, 100_000));
        laps.push(lap(11, "Kyalami", "F", MON + 1, 90_000)); // after Monday: not seen
        let c = candidates(&laps, MON, |ls| mastery::combos(ls, |_| None, |_, _| Some(95_000)), &st);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].track.as_str(), c[0].pb_ms), ("Kyalami", 100_000));
    }

    fn db() -> Connection {
        Connection::open_in_memory().unwrap()
    }

    #[test]
    fn ensure_stores_once_per_week() {
        let c = db();
        let first = ensure(&c, MON, some, 1).unwrap().unwrap();
        // later calls keep it, even with other candidates and an hour off (clock change)
        let again = ensure(&c, MON + 3_600_000, || vec![cand("Elsewhere", "y", 90_000, None, 50, true)], 2).unwrap().unwrap();
        assert_eq!(first, again);
        assert!(ensure(&c, MON + WEEK_MS, Vec::new, 3).unwrap().is_none(), "nothing to pick");
    }

    #[test]
    fn last_weeks_pick_rests() {
        let c = db();
        let two = || some()[..2].to_vec();
        let a = ensure(&c, MON, two, 1).unwrap().unwrap();
        let b = ensure(&c, MON + WEEK_MS, two, 1).unwrap().unwrap();
        assert_ne!(a.track, b.track);
    }

    #[test]
    fn met_when_a_lap_that_week_beats_the_target() {
        let r = Row { week_start: MON, game: "evo".into(), track: "Kyalami".into(), layout: "GP".into(), car: "F".into(), target_ms: 100_000, pb_ms: 100_400, goal: String::new(), reason: String::new(), rerolls: 0 };
        let mut laps = vec![
            lap(1, "Kyalami", "F", MON - 1, 99_000),             // before the week
            lap(2, "Kyalami", "F", MON + DAY_MS, 100_000),       // equal is not under
            lap(3, "Kyalami", "G", MON + DAY_MS, 98_000),        // other car
            lap(4, "Kyalami", "F", MON + WEEK_MS, 98_000),       // next week
        ];
        let mut bad = lap(5, "Kyalami", "F", MON + DAY_MS, 97_000);
        bad.valid = false;
        laps.push(bad);
        let p = progress(&r, &laps);
        assert_eq!((p.best_ms, p.laps, p.met_at), (Some(100_000), 1, None));
        laps.push(lap(6, "Kyalami", "F", MON + 2 * DAY_MS, 99_950));
        laps.push(lap(7, "Kyalami", "F", MON + 3 * DAY_MS, 99_500));
        let p = progress(&r, &laps);
        assert_eq!((p.best_ms, p.best_lap_id, p.laps, p.met_at, p.met_lap_id), (Some(99_500), Some(7), 3, Some(MON + 2 * DAY_MS), Some(6)));
    }

    #[test]
    fn one_reroll_a_week_and_not_once_met() {
        let c = db();
        let cands = some();
        let first = ensure(&c, MON, || cands.clone(), 1).unwrap().unwrap();
        let second = reroll(&c, MON, &cands, &[], 2).unwrap();
        assert_ne!((&first.track, &first.car), (&second.track, &second.car));
        assert_eq!(second.rerolls, 1);
        assert_eq!(reroll(&c, MON, &cands, &[], 3), Err(RerollError::Used));
        assert_eq!(ensure(&c, MON, Vec::new, 4).unwrap().unwrap(), second, "the reroll stays");
        // the same reroll of the same week gives the same pick
        let c2 = db();
        ensure(&c2, MON, || cands.clone(), 1).unwrap();
        assert_eq!(reroll(&c2, MON, &cands, &[], 2).unwrap(), second);
        // met: no reroll
        let c3 = db();
        let r = ensure(&c3, MON + WEEK_MS, || cands.clone(), 1).unwrap().unwrap();
        let laps = vec![PlayerLap { game: r.game.clone(), layout: r.layout.clone(), ..lap(1, &r.track, &r.car, MON + WEEK_MS + DAY_MS, r.target_ms - 1) }];
        assert_eq!(reroll(&c3, MON + WEEK_MS, &cands, &laps, 2), Err(RerollError::Met));
        assert_eq!(reroll(&db(), MON, &cands, &[], 2), Err(RerollError::Nothing));
    }

    #[test]
    fn views_show_history_newest_first() {
        let c = db();
        for w in 0..3 {
            ensure(&c, MON + w * WEEK_MS, some, 1).unwrap();
        }
        let now = MON + 3 * WEEK_MS;
        let cur = ensure(&c, now, some, 1).unwrap();
        let ch = build(&c, now, cur, &[]).unwrap();
        assert_eq!(ch.history.iter().map(|v| v.week_start).collect::<Vec<_>>(), vec![MON + 2 * WEEK_MS, MON + WEEK_MS, MON]);
        assert!(ch.current.as_ref().unwrap().can_reroll);
        assert!(!ch.history[0].can_reroll);
        assert_eq!(ch.current.unwrap().week_end, now + WEEK_MS);
    }
}
