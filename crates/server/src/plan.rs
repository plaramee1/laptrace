//! Session plan (#103): before a session on a car and track, pick two or
//! three things to work on from what the existing findings already say about
//! the last session there, show them on the pit wall, the phone and the
//! dashboard, have the coach read them on the out lap, and afterwards say for
//! each whether it improved.
//!
//! Nothing here measures anything new. Each kind of item is one existing finding:
//!
//! - **grip** (#97): `simlap::compute` on the session's best lap, a corner
//!   where the lap's slowest speed is under the simulated lap's.
//! - **focus**: the practice coach's focus corner (`Practice::focus`), with
//!   the time it was losing; scored from the coach's own per-lap corner losses.
//! - **balance** (#68): `handling::hints` over the session's laps.
//! - **braking** (#77): `trailbrake::entry_tip` over the session's push laps,
//!   the brake release replayed from the stored samples.
//! - **limits** (#69): `limits::session_report`, the most-cut corners.
//! - **pressure** (#51): `pressure::for_session`, the cold change to make.
//!
//! An item keeps its measure from before (`before`, lower is better); the
//! session page measures the same thing on the session the plan was for and
//! gives a verdict, which the driver can override.
//!
//! A plan belongs to the session that follows it: the same combo, set no more
//! than `SESSION_GAP_MS` before the session's first lap (as goals.rs).

use crate::engineer::{capitalize, words, Chattiness};
use crate::practice::{CornerLoss, Say};
use crate::sessions::{self, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::Shared;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Most items in a plan.
pub const MAX_ITEMS: usize = 3;
/// A corner is worth a grip item when the lap is this much under the sim (km/h).
const GRIP_MIN_KMH: f32 = 3.0;
/// Candidates of one kind, at most.
const PER_KIND: usize = 2;
/// A corner is worth a limits item when it was cut on at least this many laps.
const LIMITS_MIN_LAPS: usize = 2;
/// Two apexes are the same corner this close (share of a lap; as practice.rs).
const SAME_CORNER: f32 = 0.035;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Grip,
    Focus,
    Balance,
    Braking,
    Limits,
    Pressure,
}

/// Order of the candidate list, and of the suggestion.
const ORDER: [Kind; 6] = [Kind::Grip, Kind::Focus, Kind::Balance, Kind::Braking, Kind::Limits, Kind::Pressure];

/// One thing to work on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    /// Unique in a candidate list: "grip:5", "balance:entry:under", "pressure".
    pub key: String,
    pub corner: Option<u32>,
    /// The chip: "T5: more speed".
    pub label: String,
    /// What the finding says: "Best lap 112 km/h at the apex, the sim 119."
    pub why: String,
    /// What to try.
    pub todo: String,
    /// The coach's words on the out lap.
    pub speech: String,
    /// The measure before the session, lower is better, in `unit`.
    pub before: f32,
    /// "kmh" (under the sim), "s" (lost a lap), "share" (of laps or readings),
    /// "flag" (1 = the tip applies), "psi" (furthest wheel off target).
    pub unit: String,
    /// Lap position of the corner (focus, braking): matches it across laps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<f32>,
}

fn gap(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

fn pct(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}

// ------------------------------------------------------------------ candidates

/// Grip items from the sim's corners, the biggest gap first.
pub fn grip_items(corners: &[crate::simlap::CornerGrip]) -> Vec<Item> {
    let mut v: Vec<&crate::simlap::CornerGrip> = corners.iter().filter(|c| c.sim_kmh - c.lap_kmh >= GRIP_MIN_KMH).collect();
    v.sort_by(|a, b| (b.sim_kmh - b.lap_kmh).total_cmp(&(a.sim_kmh - a.lap_kmh)));
    v.into_iter()
        .take(PER_KIND)
        .map(|c| {
            let n = c.n as u32;
            let d = c.sim_kmh - c.lap_kmh;
            Item {
                kind: Kind::Grip,
                key: format!("grip:{n}"),
                corner: Some(n),
                label: format!("T{n}: more speed"),
                why: format!("Best lap {:.0} km/h at the apex, the sim {:.0} ({} of the grip used).", c.lap_kmh, c.sim_kmh, pct(c.grip_use)),
                todo: "Carry more speed to the apex: the car has the grip.".into(),
                speech: format!("turn {}, carry more speed, there are {} kilometres an hour in it", words(n), words(d.round() as u32)),
                before: d,
                unit: "kmh".into(),
                pos: Some(c.pos),
            }
        })
        .collect()
}

/// The coach's focus corner as last recorded: (turn, lap position, loss a lap in s).
pub fn focus_item(n: u32, pos: f32, loss_s: f32) -> Item {
    Item {
        kind: Kind::Focus,
        key: format!("focus:{n}"),
        corner: Some(n),
        label: format!("T{n}: coach's focus"),
        why: format!("Losing {loss_s:.2} s a lap to your best when the coach last picked it."),
        todo: "Work on this corner until the time comes back.".into(),
        speech: format!("turn {}, the coach's focus", words(n)),
        before: loss_s,
        unit: "s".into(),
        pos: Some(pos),
    }
}

fn phase_word(p: crate::handling::Phase) -> &'static str {
    match p {
        crate::handling::Phase::Entry => "entry",
        crate::handling::Phase::Mid => "mid-corner",
        crate::handling::Phase::Exit => "exit",
    }
}

fn balance_word(b: crate::handling::Balance) -> &'static str {
    match b {
        crate::handling::Balance::Under => "understeer",
        crate::handling::Balance::Over => "oversteer",
        crate::handling::Balance::Neutral => "neutral",
    }
}

fn turns_text(corners: &[u32]) -> String {
    let c: Vec<String> = corners.iter().take(3).map(|n| format!("T{n}")).collect();
    c.join(", ")
}

fn turns_speech(corners: &[u32]) -> String {
    let c: Vec<String> = corners.iter().take(2).map(|n| words(*n)).collect();
    match c.len() {
        0 => String::new(),
        1 => format!(" in turn {}", c[0]),
        _ => format!(" in turns {}", c.join(" and ")),
    }
}

/// Balance items from the setup hints, the most frequent first.
pub fn balance_items(h: &crate::handling::Hints) -> Vec<Item> {
    h.hints
        .iter()
        .take(PER_KIND)
        .map(|x| {
            let what = format!("{} {}", phase_word(x.phase), balance_word(x.balance));
            Item {
                kind: Kind::Balance,
                key: format!("balance:{}:{}", phase_word(x.phase), balance_word(x.balance)),
                corner: x.corners.first().copied(),
                label: capitalize(&what),
                why: format!("{} of {} readings, on {} of {} laps ({}).", pct(x.share), phase_word(x.phase), x.on_laps, h.laps, turns_text(&x.corners)),
                todo: x.text.clone(),
                speech: format!("{what}{}", turns_speech(&x.corners)),
                before: x.share,
                unit: "share".into(),
                pos: None,
            }
        })
        .collect()
}

/// The share of `phase` readings over `laps` that lean `balance` (as `handling::hints` counts it).
pub fn balance_share(laps: &[crate::handling::LapBalance], phase: crate::handling::Phase, balance: crate::handling::Balance) -> Option<f32> {
    let all: Vec<&crate::handling::PhaseBalance> = laps.iter().flat_map(|l| &l.phases).filter(|p| p.phase == phase).collect();
    (!all.is_empty()).then(|| all.iter().filter(|p| p.balance == balance).count() as f32 / all.len() as f32)
}

/// Laps whose braking at a corner shows either thing `entry_tip` talks about.
fn tip_laps(laps: &[crate::trailbrake::Braking]) -> usize {
    use crate::trailbrake::{EARLY_M, SUDDEN_S};
    laps.iter()
        .filter(|b| b.peak >= 0.3)
        .filter(|b| (b.at_turn_in < 0.05 && b.off_before_turn_in_m >= EARLY_M) || (b.overlap_m > 0.0 && b.release_s < SUDDEN_S && b.off_before_turn_in_m < EARLY_M))
        .count()
}

/// Braking items: corners where the brake release tip applies, in lap order.
pub fn braking_items(by_corner: &[(u32, Vec<crate::trailbrake::Braking>)]) -> Vec<Item> {
    by_corner
        .iter()
        .filter_map(|(n, laps)| {
            let tip = crate::trailbrake::entry_tip(laps, *n)?;
            let pos = laps.iter().map(|b| b.pos).sum::<f32>() / laps.len().max(1) as f32;
            Some(Item {
                kind: Kind::Braking,
                key: format!("braking:{n}"),
                corner: Some(*n),
                label: format!("T{n}: brake release"),
                why: format!("Seen on {} of {} push laps.", tip_laps(laps), laps.len()),
                todo: tip.clone(),
                speech: tip.trim_end_matches('.').to_string(),
                before: 1.0,
                unit: "flag".into(),
                pos: Some(pos),
            })
        })
        .take(PER_KIND)
        .collect()
}

/// Limits items: the most-cut corners.
pub fn limits_items(r: &crate::limits::SessionLimits) -> Vec<Item> {
    if r.laps == 0 {
        return Vec::new();
    }
    r.corners
        .iter()
        .filter(|c| c.laps.len() >= LIMITS_MIN_LAPS)
        .take(PER_KIND)
        .map(|c| Item {
            kind: Kind::Limits,
            key: format!("limits:{}", c.corner),
            corner: Some(c.corner),
            label: format!("T{}: track limits", c.corner),
            why: format!("Wide on {} of {} laps.", c.laps.len(), r.laps),
            todo: "Keep two wheels inside: give up a little entry speed rather than run wide.".into(),
            speech: format!("turn {}, keep it inside the limits", words(c.corner)),
            before: c.laps.len() as f32 / r.laps as f32,
            unit: "share".into(),
            pos: Some(c.pos),
        })
        .collect()
}

/// The furthest wheel from the target, psi.
pub fn psi_off(a: &crate::pressure::Advice) -> f32 {
    a.hot.iter().map(|h| (h - a.target).abs()).fold(0.0, f32::max)
}

/// A pressure item when the last stint wants a cold change.
pub fn pressure_item(a: &crate::pressure::Advice) -> Option<Item> {
    if a.change.iter().all(Option::is_none) {
        return None;
    }
    let (text, _) = crate::pressure::debrief(a);
    Some(Item {
        kind: Kind::Pressure,
        key: "pressure".into(),
        corner: None,
        label: "Tyre pressures".into(),
        why: format!("Hot pressures up to {:.1} psi off the {:.1} target last run.", psi_off(a), a.target),
        todo: format!("{text}."),
        speech: "tyre pressures, see if the change brings them on target".into(),
        before: psi_off(a),
        unit: "psi".into(),
        pos: None,
    })
}

/// The first item of each of the first `MAX_ITEMS` kinds there are.
pub fn suggest(items: &[Item]) -> Vec<String> {
    ORDER.iter().filter_map(|k| items.iter().find(|i| i.kind == *k)).take(MAX_ITEMS).map(|i| i.key.clone()).collect()
}

// ------------------------------------------------------------------ verdicts

/// Did the measure improve? None when it was not measured.
pub fn verdict(i: &Item, after: Option<f32>) -> Option<bool> {
    let a = after?;
    let b = i.before;
    Some(match i.unit.as_str() {
        // Closed by 2 km/h or by a third, whichever is more.
        "kmh" => a <= b - (2.0f32).max(b / 3.0) || a < 1.0,
        // A third less lost, and at least five hundredths.
        "s" => a <= b - (0.05f32).max(b / 3.0),
        // Half as often, or a tenth of the readings fewer.
        "share" => a <= (b / 2.0).min(b - 0.1).max(0.0) || a == 0.0,
        "flag" => a < 0.5,
        "psi" => a <= crate::pressure::DEADBAND || a <= b - 0.2,
        _ => return None,
    })
}

/// "6 km/h", "0.25 s", "40%", "applies", "0.6 psi".
pub fn measure_text(unit: &str, v: f32) -> String {
    match unit {
        "kmh" => format!("{:.0} km/h under the sim", v.max(0.0)),
        "s" => format!("{v:.2} s a lap"),
        "share" => pct(v),
        "flag" => if v >= 0.5 { "still there".into() } else { "gone".into() },
        "psi" => format!("{v:.1} psi off"),
        _ => format!("{v}"),
    }
}

// ------------------------------------------------------------------ the out lap

/// What the coach says leaving the pits with a plan.
pub fn out_lap_say(items: &[Item]) -> Option<Say> {
    if items.is_empty() {
        return None;
    }
    let spoken: Vec<String> = items.iter().enumerate().map(|(k, i)| format!("{}, {}.", capitalize(&words(k as u32 + 1)), i.speech)).collect();
    Some(Say {
        kind: "plan",
        high: true,
        level: Chattiness::Minimal,
        text: format!("Plan: {}", items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>().join(" · ")),
        speech: format!("The plan for this run. {}", spoken.join(" ")),
    })
}

// ------------------------------------------------------------------ storage

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS plans (
    id           INTEGER PRIMARY KEY,
    combo        TEXT    NOT NULL,           -- game|track|layout|car (store::Context::combo)
    created_ms   INTEGER NOT NULL,
    from_session INTEGER,                    -- the session the findings came from (sessions key)
    items        TEXT    NOT NULL,           -- JSON [plan::Item]
    measured     TEXT    NOT NULL DEFAULT '{}', -- JSON {item key: [loss s per lap]} (focus items, live)
    marks        TEXT    NOT NULL DEFAULT '{}'  -- JSON {item key: bool}: the driver's verdict
);
CREATE INDEX IF NOT EXISTS plans_combo ON plans (combo, created_ms);
CREATE TABLE IF NOT EXISTS plan_focus (
    combo   TEXT PRIMARY KEY,
    n       INTEGER NOT NULL,
    pos     REAL    NOT NULL,
    loss_s  REAL    NOT NULL,
    at_ms   INTEGER NOT NULL
);
";

/// Called from `store::open`.
pub fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)
}

#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub id: i64,
    pub combo: String,
    pub created_ms: i64,
    pub from_session: Option<i64>,
    pub items: Vec<Item>,
    #[serde(skip)]
    measured: HashMap<String, Vec<f32>>,
    #[serde(skip)]
    marks: HashMap<String, bool>,
}

fn row_plan(r: &rusqlite::Row) -> rusqlite::Result<Plan> {
    let items: String = r.get(4)?;
    let measured: String = r.get(5)?;
    let marks: String = r.get(6)?;
    Ok(Plan {
        id: r.get(0)?,
        combo: r.get(1)?,
        created_ms: r.get(2)?,
        from_session: r.get(3)?,
        items: serde_json::from_str(&items).unwrap_or_default(),
        measured: serde_json::from_str(&measured).unwrap_or_default(),
        marks: serde_json::from_str(&marks).unwrap_or_default(),
    })
}

const COLS: &str = "id, combo, created_ms, from_session, items, measured, marks";

/// The latest plan of `combo` set between `from` and `to` (unix ms).
fn latest(conn: &Connection, combo: &str, from: i64, to: i64) -> rusqlite::Result<Option<Plan>> {
    conn.query_row(
        &format!("SELECT {COLS} FROM plans WHERE combo = ?1 AND created_ms BETWEEN ?2 AND ?3 ORDER BY created_ms DESC, id DESC LIMIT 1"),
        params![combo, from, to],
        row_plan,
    )
    .optional()
}

fn insert(conn: &Connection, combo: &str, now_ms: i64, from_session: Option<i64>, items: &[Item]) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO plans (combo, created_ms, from_session, items) VALUES (?1, ?2, ?3, ?4)",
        params![combo, now_ms, from_session, serde_json::to_string(items).unwrap_or_else(|_| "[]".into())],
    )?;
    Ok(conn.last_insert_rowid())
}

fn combo_of(l: &PlayerLap) -> String {
    format!("{}|{}|{}|{}", l.game, l.track, l.layout, l.car)
}

/// Start of a session (unix ms): its first lap's start.
fn start_of(s: &[&PlayerLap]) -> i64 {
    s.first().map_or(0, |l| l.recorded_at - l.lap_ms as i64)
}

/// The plan driven now, or to be driven next: set after the previous session
/// of the combo ended and, when a session is under way, no more than
/// `SESSION_GAP_MS` before it started.
fn live_plan(conn: &Connection, combo: &str, now_ms: i64) -> rusqlite::Result<Option<Plan>> {
    let laps = store::player_laps(conn)?;
    let groups = sessions::group_sessions(&laps, SESSION_GAP_MS);
    let mine: Vec<&Vec<&PlayerLap>> = groups.iter().filter(|s| combo_of(s[0]) == combo).collect();
    let from = match mine.first() {
        // Driving now (or a moment ago): the plan set for this session.
        Some(s) if now_ms - s.last().unwrap().recorded_at <= SESSION_GAP_MS => {
            let floor = mine.get(1).map_or(0, |p| p.last().unwrap().recorded_at + 1);
            (start_of(s) - SESSION_GAP_MS).max(floor)
        }
        Some(s) => s.last().unwrap().recorded_at + 1,
        None => 0,
    };
    latest(conn, combo, from, i64::MAX)
}

/// The plan a stored session was driven to: the latest set from `SESSION_GAP_MS`
/// before its start (not before the previous session of the combo ended) to its end.
fn plan_for_session(conn: &Connection, s: &[&PlayerLap], prev_end: Option<i64>) -> rusqlite::Result<Option<Plan>> {
    let (Some(first), Some(last)) = (s.first(), s.last()) else { return Ok(None) };
    let from = (start_of(s) - SESSION_GAP_MS).max(prev_end.map_or(0, |e| e + 1));
    latest(conn, &combo_of(first), from, last.recorded_at)
}

// ------------------------------------------------------------------ measuring a session

/// Braked corners of the session's push laps, by turn (the track's shared numbers).
fn braking_by_corner(conn: &Connection, s: &[&PlayerLap], apexes: &[f32]) -> Vec<(u32, Vec<crate::trailbrake::Braking>)> {
    let best = sessions::stats(s.iter().copied()).best_ms;
    let mut out: Vec<(u32, Vec<crate::trailbrake::Braking>)> = Vec::new();
    for l in s.iter().filter(|l| l.counts() && crate::practice::is_push(l.lap_ms, best)) {
        let Ok(Some(blob)) = conn.query_row("SELECT samples FROM laps WHERE id = ?1", [l.id], |r| r.get::<_, Vec<u8>>(0)).optional() else { continue };
        let cols = crate::recorder::decode_columns(&blob);
        let col = |name: &str| crate::recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i));
        let (Some(t), Some(pos), Some(speed), Some(brake), Some(steer)) = (col("t_ms"), col("pos"), col("speed_kmh"), col("brake"), col("steer")) else { continue };
        let mut tr = crate::trailbrake::Tracker::default();
        for i in 0..t.len().min(pos.len()).min(speed.len()).min(brake.len()).min(steer.len()) {
            tr.feed(t[i].max(0.0) as u64, speed[i], brake[i], steer[i], pos[i]);
        }
        for b in tr.finish_lap() {
            let Some(n) = crate::corners::number(apexes, b.pos) else { continue };
            match out.iter_mut().find(|(m, _)| *m == n) {
                Some((_, v)) => v.push(b),
                None => out.push((n, vec![b])),
            }
        }
    }
    out.sort_by_key(|(n, _)| *n);
    out
}

fn balances(conn: &Connection, s: &[&PlayerLap]) -> Vec<crate::handling::LapBalance> {
    let ids: Vec<i64> = s.iter().map(|l| l.id).collect();
    let map = crate::handling::for_laps(conn, &ids).unwrap_or_default();
    ids.iter().filter_map(|id| map.get(id).cloned()).collect()
}

fn grip(conn: &Connection, ac_root: &Path, s: &[&PlayerLap]) -> Option<Vec<crate::simlap::CornerGrip>> {
    let id = sessions::stats(s.iter().copied()).best_lap_id?;
    crate::simlap::compute(conn, ac_root, id).ok().map(|(sum, _)| sum.corners)
}

fn pressure_advice(db: &Path, s: &[&PlayerLap]) -> Option<crate::pressure::Advice> {
    let w = crate::pressure::target(db, &s[0].game, &s[0].car);
    crate::pressure::for_session(s, w).advice
}

fn last_focus(conn: &Connection, combo: &str) -> Option<Item> {
    conn.query_row("SELECT n, pos, loss_s FROM plan_focus WHERE combo = ?1", [combo], |r| Ok(focus_item(r.get(0)?, r.get::<_, f64>(1)? as f32, r.get::<_, f64>(2)? as f32)))
        .optional()
        .ok()
        .flatten()
}

/// Everything worth working on after session `s`, in `ORDER`.
pub(crate) fn candidates_of(conn: &Connection, db: &Path, ac_root: &Path, s: &[&PlayerLap]) -> Vec<Item> {
    let first = s[0];
    let apexes = crate::corners::for_track(conn, &first.game, &first.track, &first.layout).apexes();
    let mut out = Vec::new();
    out.extend(grip(conn, ac_root, s).map(|c| grip_items(&c)).unwrap_or_default());
    out.extend(last_focus(conn, &combo_of(first)));
    out.extend(balance_items(&crate::handling::hints(&balances(conn, s))));
    out.extend(braking_items(&braking_by_corner(conn, s, &apexes)));
    out.extend(crate::limits::session_report(conn, first.id).map(|r| limits_items(&r)).unwrap_or_default());
    out.extend(pressure_advice(db, s).and_then(|a| pressure_item(&a)));
    out
}

/// Each item's measure on session `s` (None = not measured there).
fn measure(conn: &Connection, db: &Path, ac_root: &Path, s: &[&PlayerLap], plan: &Plan) -> Vec<Option<f32>> {
    let first = s[0];
    let has = |k: Kind| plan.items.iter().any(|i| i.kind == k);
    let grip = has(Kind::Grip).then(|| grip(conn, ac_root, s)).flatten();
    let bal = has(Kind::Balance).then(|| balances(conn, s));
    let brk = has(Kind::Braking).then(|| {
        let apexes = crate::corners::for_track(conn, &first.game, &first.track, &first.layout).apexes();
        braking_by_corner(conn, s, &apexes)
    });
    let lim = has(Kind::Limits).then(|| crate::limits::session_report(conn, first.id).ok()).flatten();
    let psi = has(Kind::Pressure).then(|| pressure_advice(db, s)).flatten();
    plan.items
        .iter()
        .map(|i| match i.kind {
            Kind::Grip => grip.as_ref()?.iter().find(|c| Some(c.n as u32) == i.corner).map(|c| (c.sim_kmh - c.lap_kmh).max(0.0)),
            Kind::Focus => median(plan.measured.get(&i.key)?),
            Kind::Balance => {
                let mut parts = i.key.split(':').skip(1);
                let phase = match parts.next()? {
                    "entry" => crate::handling::Phase::Entry,
                    "mid-corner" => crate::handling::Phase::Mid,
                    _ => crate::handling::Phase::Exit,
                };
                let b = if parts.next()? == "understeer" { crate::handling::Balance::Under } else { crate::handling::Balance::Over };
                balance_share(bal.as_ref()?, phase, b)
            }
            Kind::Braking => {
                let laps = &brk.as_ref()?.iter().find(|(n, _)| Some(*n) == i.corner)?.1;
                let n = i.corner?;
                (laps.len() >= 2).then(|| if crate::trailbrake::entry_tip(laps, n).is_some() { 1.0 } else { 0.0 })
            }
            Kind::Limits => {
                let r = lim.as_ref()?;
                (r.laps > 0).then(|| r.corners.iter().find(|c| Some(c.corner) == i.corner).map_or(0.0, |c| c.laps.len() as f32 / r.laps as f32))
            }
            Kind::Pressure => psi.as_ref().map(psi_off),
        })
        .collect()
}

/// Median of the laps' losses; None under two laps.
fn median(v: &[f32]) -> Option<f32> {
    if v.len() < 2 {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    let m = s.len() / 2;
    Some(if s.len() % 2 == 0 { (s[m - 1] + s[m]) / 2.0 } else { s[m] })
}

/// A plan's item after its session.
#[derive(Clone, Debug, Serialize)]
pub struct Reviewed {
    #[serde(flatten)]
    pub item: Item,
    pub after: Option<f32>,
    /// The measured verdict (None = not measured).
    pub auto: Option<bool>,
    /// The driver's verdict, when set.
    pub mark: Option<bool>,
    /// The mark, else the measured verdict.
    pub improved: Option<bool>,
    /// "6 km/h under the sim → 2 km/h under the sim".
    pub result: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Review {
    pub id: i64,
    pub created_ms: i64,
    pub from_session: Option<i64>,
    pub items: Vec<Reviewed>,
}

pub fn review_of(plan: &Plan, after: &[Option<f32>]) -> Review {
    let items = plan
        .items
        .iter()
        .zip(after.iter().copied().chain(std::iter::repeat(None)))
        .map(|(i, a)| {
            let auto = verdict(i, a);
            let mark = plan.marks.get(&i.key).copied();
            let result = match a {
                Some(a) => format!("{} → {}", measure_text(&i.unit, i.before), measure_text(&i.unit, a)),
                None => format!("{} → not measured", measure_text(&i.unit, i.before)),
            };
            Reviewed { item: i.clone(), after: a, auto, mark, improved: mark.or(auto), result }
        })
        .collect();
    Review { id: plan.id, created_ms: plan.created_ms, from_session: plan.from_session, items }
}

// ------------------------------------------------------------------ live hooks

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// The live combo (as record_frame builds it), when the game is sending one.
pub(crate) fn live_combo(app: &crate::App) -> Option<String> {
    let l = app.live.lock().unwrap();
    let st = l.statics.as_ref().filter(|s| !s.car.is_empty())?;
    let ctx = store::Context {
        game: l.game.map(laptrace_proto::Game::name).unwrap_or("ac").to_string(),
        track: st.track.clone(),
        layout: st.track_config.clone(),
        car: st.car.clone(),
        driver: String::new(),
        track_length_m: 0.0,
    };
    Some(ctx.combo())
}

fn pending() -> &'static Mutex<Option<Say>> {
    static P: OnceLock<Mutex<Option<Say>>> = OnceLock::new();
    P.get_or_init(Mutex::default)
}

/// engineer.rs: leaving the pits in coach mode. Reads the plan off the
/// telemetry path; the call is collected with `take_call`.
pub fn out_lap(app: Shared) {
    std::thread::spawn(move || {
        let Some(combo) = live_combo(&app) else { return };
        let plan = store::open(&app.db_path).and_then(|c| live_plan(&c, &combo, now_ms()));
        match plan {
            Ok(Some(p)) => *pending().lock().unwrap() = out_lap_say(&p.items),
            Ok(None) => {}
            Err(e) => eprintln!("laptrace-server: reading the plan failed: {e}"),
        }
    });
}

/// engineer.rs: the plan's out-lap call, once it is ready.
pub fn take_call() -> Option<Say> {
    pending().lock().unwrap().take()
}

/// engineer.rs, after each lap: the lap's corners (coach numbering) and the
/// coach's focus corner (turn, position, loss a lap). Keeps the last focus per
/// combo for the next plan, and the focus items' per-lap losses.
pub fn on_corners(app: Shared, lap: Vec<CornerLoss>, focus: Option<(u32, f32, f32)>) {
    std::thread::spawn(move || {
        let Some(combo) = live_combo(&app) else { return };
        let r = store::open(&app.db_path).and_then(|c| {
            let now = now_ms();
            if let Some((n, pos, loss)) = focus {
                c.execute(
                    "INSERT INTO plan_focus (combo, n, pos, loss_s, at_ms) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(combo) DO UPDATE SET n = ?2, pos = ?3, loss_s = ?4, at_ms = ?5",
                    params![combo, n, pos as f64, loss as f64, now],
                )?;
            }
            let Some(mut p) = live_plan(&c, &combo, now)? else { return Ok(()) };
            if record_losses(&mut p, &lap) {
                c.execute("UPDATE plans SET measured = ?2 WHERE id = ?1", params![p.id, serde_json::to_string(&p.measured).unwrap_or_default()])?;
            }
            Ok(())
        });
        if let Err(e) = r {
            eprintln!("laptrace-server: saving plan progress failed: {e}");
        }
    });
}

/// Add the lap's loss at each focus item's corner; true when anything was added.
fn record_losses(p: &mut Plan, lap: &[CornerLoss]) -> bool {
    let mut changed = false;
    for i in p.items.iter().filter(|i| i.kind == Kind::Focus) {
        let Some(pos) = i.pos else { continue };
        let Some(c) = lap.iter().filter(|c| gap(c.pos, pos) < SAME_CORNER).min_by(|a, b| gap(a.pos, pos).total_cmp(&gap(b.pos, pos))) else { continue };
        p.measured.entry(i.key.clone()).or_default().push(c.total);
        changed = true;
    }
    changed
}

// ------------------------------------------------------------------ HTTP

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/plan", get(live_http).post(set_http).delete(clear_http))
        .route("/api/plan/candidates", get(candidates_http))
        .route("/api/plans/{id}/mark", put(mark_http))
        .route("/api/sessions/{key}/plan", get(session_http))
}

fn err500<E: std::fmt::Display>(e: E) -> StatusCode {
    eprintln!("laptrace-server: plan: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

/// The combo the plan is for: the live one, else the last one driven.
fn target_combo(app: &crate::App, conn: &Connection) -> rusqlite::Result<(Option<String>, bool)> {
    if let Some(c) = live_combo(app) {
        return Ok((Some(c), true));
    }
    let last: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT game, track, layout, car FROM laps WHERE source = 'player' AND excluded = 0 ORDER BY recorded_at DESC, id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    Ok((last.map(|(g, t, l, c)| format!("{g}|{t}|{l}|{c}")), false))
}

#[derive(Serialize)]
struct LivePlan {
    /// game|track|layout|car the plan is for (None before anything was driven).
    combo: Option<String>,
    /// The game is sending this car and track now (else: the last one driven).
    live: bool,
    plan: Option<Plan>,
}

fn live_of(app: &crate::App, conn: &Connection) -> rusqlite::Result<LivePlan> {
    let (combo, live) = target_combo(app, conn)?;
    let plan = match &combo {
        Some(c) => live_plan(conn, c, now_ms())?,
        None => None,
    };
    Ok(LivePlan { combo, live, plan })
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, StatusCode> + Send + 'static) -> Result<T, StatusCode> {
    tokio::task::spawn_blocking(f).await.map_err(err500)?
}

/// GET /api/plan: the plan for the session in progress or about to start.
async fn live_http(State(app): State<Shared>) -> Result<Json<LivePlan>, StatusCode> {
    blocking(move || {
        let conn = store::open(&app.db_path).map_err(err500)?;
        live_of(&app, &conn).map(Json).map_err(err500)
    })
    .await
}

#[derive(Clone, Serialize)]
struct Candidates {
    combo: Option<String>,
    live: bool,
    /// The session the findings come from.
    from_session: Option<i64>,
    session_end_ms: Option<i64>,
    items: Vec<Item>,
    suggested: Vec<String>,
}

#[derive(Deserialize, Default)]
struct FromQuery {
    /// Findings from this session instead of the combo's latest.
    session: Option<i64>,
}

/// Candidates are slow (the sim): kept per (session, its last lap, focus record).
fn cache() -> &'static Mutex<Option<(String, Candidates)>> {
    static C: OnceLock<Mutex<Option<(String, Candidates)>>> = OnceLock::new();
    C.get_or_init(Mutex::default)
}

fn candidates(app: &crate::App, conn: &Connection, session: Option<i64>) -> Result<Candidates, StatusCode> {
    let laps = store::player_laps(conn).map_err(err500)?;
    let groups = sessions::group_sessions(&laps, SESSION_GAP_MS);
    let (combo, live) = match session {
        Some(key) => (groups.iter().find(|s| s[0].id == key).map(|s| combo_of(s[0])), false),
        None => target_combo(app, conn).map_err(err500)?,
    };
    let Some(combo) = combo else {
        return Ok(Candidates { combo: None, live, from_session: None, session_end_ms: None, items: vec![], suggested: vec![] });
    };
    // The chosen session, else the latest of the combo with a timed lap.
    let s = match session {
        Some(key) => groups.iter().find(|s| s[0].id == key),
        None => groups.iter().find(|s| combo_of(s[0]) == combo && s.iter().any(|l| l.kind == "timed")),
    };
    let Some(s) = s else {
        return Ok(Candidates { combo: Some(combo), live, from_session: None, session_end_ms: None, items: vec![], suggested: vec![] });
    };
    let focus_at: Option<i64> = conn.query_row("SELECT at_ms FROM plan_focus WHERE combo = ?1", [&combo], |r| r.get(0)).optional().map_err(err500)?;
    let key = format!("{combo}#{}#{}#{focus_at:?}#{live}", s[0].id, s.last().unwrap().id);
    if let Some((k, c)) = cache().lock().unwrap().as_ref() {
        if *k == key {
            return Ok(c.clone());
        }
    }
    let items = candidates_of(conn, &app.db_path, &app.ac_root, s);
    let c = Candidates {
        combo: Some(combo),
        live,
        from_session: Some(s[0].id),
        session_end_ms: Some(s.last().unwrap().recorded_at),
        suggested: suggest(&items),
        items,
    };
    *cache().lock().unwrap() = Some((key, c.clone()));
    Ok(c)
}

/// GET /api/plan/candidates[?session=key]: what the last session's findings suggest working on.
async fn candidates_http(State(app): State<Shared>, Query(q): Query<FromQuery>) -> Result<Json<Candidates>, StatusCode> {
    blocking(move || {
        let conn = store::open(&app.db_path).map_err(err500)?;
        candidates(&app, &conn, q.session).map(Json)
    })
    .await
}

#[derive(Deserialize)]
struct SetPlan {
    /// Candidate keys, in the order to work on them.
    keys: Vec<String>,
    session: Option<i64>,
}

/// POST /api/plan {keys, session?}: the plan for the next session (replaces one set since the last session).
async fn set_http(State(app): State<Shared>, Json(b): Json<SetPlan>) -> Result<Json<LivePlan>, StatusCode> {
    if b.keys.is_empty() || b.keys.len() > MAX_ITEMS {
        return Err(StatusCode::BAD_REQUEST);
    }
    blocking(move || {
        let conn = store::open(&app.db_path).map_err(err500)?;
        let c = candidates(&app, &conn, b.session)?;
        let combo = c.combo.clone().ok_or(StatusCode::CONFLICT)?;
        let mut items = Vec::new();
        for k in &b.keys {
            let i = c.items.iter().find(|i| &i.key == k).ok_or(StatusCode::BAD_REQUEST)?;
            if !items.iter().any(|x: &Item| x.key == *k) {
                items.push(i.clone());
            }
        }
        // One plan per session: a new one replaces the one set for it.
        let now = now_ms();
        if let Some(old) = live_plan(&conn, &combo, now).map_err(err500)? {
            conn.execute("DELETE FROM plans WHERE id = ?1", [old.id]).map_err(err500)?;
        }
        insert(&conn, &combo, now, c.from_session, &items).map_err(err500)?;
        live_of(&app, &conn).map(Json).map_err(err500)
    })
    .await
}

/// DELETE /api/plan: drop the plan for the session in progress or about to start.
async fn clear_http(State(app): State<Shared>) -> Result<Json<LivePlan>, StatusCode> {
    blocking(move || {
        let conn = store::open(&app.db_path).map_err(err500)?;
        if let Some(p) = live_of(&app, &conn).map_err(err500)?.plan {
            conn.execute("DELETE FROM plans WHERE id = ?1", [p.id]).map_err(err500)?;
        }
        live_of(&app, &conn).map(Json).map_err(err500)
    })
    .await
}

fn review_session(conn: &Connection, db: &Path, ac_root: &Path, key: i64) -> Result<Option<Review>, StatusCode> {
    let laps = store::player_laps(conn).map_err(err500)?;
    let groups = sessions::group_sessions(&laps, SESSION_GAP_MS);
    let at = groups.iter().position(|s| s[0].id == key).ok_or(StatusCode::NOT_FOUND)?;
    let s = &groups[at];
    // Sessions come newest first: the previous one of the same combo is further on.
    let combo = combo_of(s[0]);
    let prev_end = groups[at + 1..].iter().find(|p| combo_of(p[0]) == combo).map(|p| p.last().unwrap().recorded_at);
    let Some(plan) = plan_for_session(conn, s, prev_end).map_err(err500)? else { return Ok(None) };
    let after = measure(conn, db, ac_root, s, &plan);
    Ok(Some(review_of(&plan, &after)))
}

/// GET /api/sessions/{key}/plan: the plan the session was driven to, item by item, improved or not.
async fn session_http(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<Option<Review>>, StatusCode> {
    blocking(move || {
        let conn = store::open(&app.db_path).map_err(err500)?;
        review_session(&conn, &app.db_path, &app.ac_root, key).map(Json)
    })
    .await
}

#[derive(Deserialize)]
struct Mark {
    key: String,
    /// None clears the driver's verdict (back to the measured one).
    improved: Option<bool>,
}

/// PUT /api/plans/{id}/mark {key, improved}: the driver's verdict on one item.
async fn mark_http(State(app): State<Shared>, UrlPath(id): UrlPath<i64>, Json(m): Json<Mark>) -> Result<StatusCode, StatusCode> {
    let db: PathBuf = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&db).map_err(err500)?;
        let p = conn.query_row(&format!("SELECT {COLS} FROM plans WHERE id = ?1"), [id], row_plan).optional().map_err(err500)?.ok_or(StatusCode::NOT_FOUND)?;
        if !p.items.iter().any(|i| i.key == m.key) {
            return Err(StatusCode::BAD_REQUEST);
        }
        let mut marks = p.marks;
        match m.improved {
            Some(v) => marks.insert(m.key, v),
            None => marks.remove(&m.key),
        };
        conn.execute("UPDATE plans SET marks = ?2 WHERE id = ?1", params![id, serde_json::to_string(&marks).unwrap_or_default()]).map_err(err500)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handling::{Balance, Hint, Hints, LapBalance, Phase, PhaseBalance};
    use crate::simlap::CornerGrip;
    use crate::trailbrake::Braking;

    const COMBO: &str = "evo|Kyalami|GP|Ferrari 296 GT3";

    fn cg(n: usize, sim: f32, lap: f32) -> CornerGrip {
        CornerGrip { n, pos: n as f32 / 20.0, sim_kmh: sim, lap_kmh: lap, grip_use: 0.88 }
    }

    #[test]
    fn grip_items_biggest_gap_first() {
        let v = grip_items(&[cg(1, 100.0, 99.0), cg(3, 120.0, 112.0), cg(5, 90.0, 85.5), cg(7, 150.0, 146.0)]);
        assert_eq!(v.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["grip:3", "grip:5"]);
        assert_eq!(v[0].label, "T3: more speed");
        assert_eq!(v[0].why, "Best lap 112 km/h at the apex, the sim 120 (88% of the grip used).");
        assert_eq!(v[0].speech, "turn three, carry more speed, there are eight kilometres an hour in it");
        assert!((v[0].before - 8.0).abs() < 1e-4);
    }

    #[test]
    fn balance_items_from_hints() {
        let h = Hints {
            laps: 6,
            hints: vec![Hint { phase: Phase::Entry, balance: Balance::Under, corners: vec![3, 7, 9, 11], share: 0.4, on_laps: 5, text: "Try brake bias a click rearward.".into() }],
        };
        let v = balance_items(&h);
        assert_eq!(v[0].key, "balance:entry:understeer");
        assert_eq!(v[0].label, "Entry understeer");
        assert_eq!(v[0].why, "40% of entry readings, on 5 of 6 laps (T3, T7, T9).");
        assert_eq!(v[0].speech, "entry understeer in turns three and seven");
        let pb = |b| PhaseBalance { corner: 3, phase: Phase::Entry, from: 0.1, to: 0.12, ratio: 1.0, balance: b };
        let laps = [LapBalance { gain: 1.0, k: 0.0, model: 2, phases: vec![pb(Balance::Under), pb(Balance::Neutral), pb(Balance::Neutral), pb(Balance::Neutral)] }];
        assert_eq!(balance_share(&laps, Phase::Entry, Balance::Under), Some(0.25));
        assert_eq!(balance_share(&laps, Phase::Exit, Balance::Under), None);
    }

    fn early(pos: f32) -> Braking {
        Braking { pos, peak: 0.9, at_turn_in: 0.0, off_before_turn_in_m: 12.0, release_s: 0.5, overlap_m: 0.0 }
    }

    #[test]
    fn braking_items_where_the_tip_applies() {
        let ok = Braking { pos: 0.5, peak: 0.9, at_turn_in: 0.3, off_before_turn_in_m: -8.0, release_s: 0.6, overlap_m: 10.0 };
        let v = braking_items(&[(2, vec![early(0.2), early(0.21), early(0.2)]), (6, vec![ok, ok])]);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].key, "braking:2");
        assert_eq!(v[0].speech, "Off the brake too early into turn two, carry some into the turn");
        assert_eq!(v[0].unit, "flag");
        assert_eq!(v[0].why, "Seen on 3 of 3 push laps.");
    }

    #[test]
    fn limits_and_pressure_items() {
        let r = crate::limits::SessionLimits {
            laps: 8,
            ref_lap_id: Some(1),
            corners: vec![
                crate::limits::CornerCuts { corner: 4, pos: 0.3, x: 0.0, z: 0.0, laps: vec![1, 2, 3] },
                crate::limits::CornerCuts { corner: 9, pos: 0.7, x: 0.0, z: 0.0, laps: vec![5] },
            ],
            offs: vec![],
        };
        let v = limits_items(&r);
        assert_eq!(v.len(), 1, "one cut is not a habit");
        assert_eq!(v[0].why, "Wide on 3 of 8 laps.");
        assert!((v[0].before - 0.375).abs() < 1e-4);

        let w = crate::pressure::Window { lo: 27.0, hi: 28.0 };
        let a = crate::pressure::Advice { window: w, target: 27.5, hot: [28.1, 28.0, 27.5, 27.6], change: [Some(-0.6), Some(-0.5), None, None], laps: vec![1, 2] };
        let p = pressure_item(&a).unwrap();
        assert!((p.before - 0.6).abs() < 1e-4);
        assert!(p.todo.starts_with("Cold psi for 27.5 hot: FL −0.6"), "{}", p.todo);
        let on = crate::pressure::Advice { change: [None; 4], ..a };
        assert!(pressure_item(&on).is_none());
    }

    fn item(kind: Kind, key: &str, unit: &str, before: f32) -> Item {
        Item { kind, key: key.into(), corner: Some(3), label: key.into(), why: String::new(), todo: String::new(), speech: key.into(), before, unit: unit.into(), pos: Some(0.3) }
    }

    #[test]
    fn suggestion_takes_one_of_each_kind() {
        let items = [
            item(Kind::Grip, "grip:3", "kmh", 8.0),
            item(Kind::Grip, "grip:5", "kmh", 5.0),
            item(Kind::Balance, "balance:entry:understeer", "share", 0.4),
            item(Kind::Limits, "limits:4", "share", 0.3),
            item(Kind::Pressure, "pressure", "psi", 0.6),
        ];
        assert_eq!(suggest(&items), ["grip:3", "balance:entry:understeer", "limits:4"]);
    }

    #[test]
    fn verdicts() {
        let g = item(Kind::Grip, "grip:3", "kmh", 8.0);
        assert_eq!(verdict(&g, Some(5.0)), Some(true), "closed by a third");
        assert_eq!(verdict(&g, Some(6.5)), Some(false));
        assert_eq!(verdict(&g, None), None);
        let f = item(Kind::Focus, "focus:3", "s", 0.25);
        assert_eq!(verdict(&f, Some(0.15)), Some(true));
        assert_eq!(verdict(&f, Some(0.22)), Some(false));
        let l = item(Kind::Limits, "limits:4", "share", 0.375);
        assert_eq!(verdict(&l, Some(0.125)), Some(true));
        assert_eq!(verdict(&l, Some(0.25)), Some(false));
        assert_eq!(verdict(&l, Some(0.0)), Some(true));
        let b = item(Kind::Braking, "braking:2", "flag", 1.0);
        assert_eq!(verdict(&b, Some(0.0)), Some(true));
        assert_eq!(verdict(&b, Some(1.0)), Some(false));
        let p = item(Kind::Pressure, "pressure", "psi", 0.6);
        assert_eq!(verdict(&p, Some(0.15)), Some(true));
        assert_eq!(verdict(&p, Some(0.5)), Some(false));
    }

    #[test]
    fn out_lap_call_reads_the_plan() {
        let items = [item(Kind::Grip, "grip:3", "kmh", 8.0), item(Kind::Pressure, "pressure", "psi", 0.6)];
        let s = out_lap_say(&items).unwrap();
        assert_eq!(s.speech, "The plan for this run. One, grip:3. Two, pressure.");
        assert_eq!(s.text, "Plan: grip:3 · pressure");
        assert_eq!(s.level, Chattiness::Minimal);
        assert!(out_lap_say(&[]).is_none());
    }

    #[test]
    fn focus_losses_follow_the_apex() {
        let mut p = Plan { id: 1, combo: COMBO.into(), created_ms: 0, from_session: None, items: vec![item(Kind::Focus, "focus:3", "s", 0.25)], measured: HashMap::new(), marks: HashMap::new() };
        let c = |n, pos, total| CornerLoss { n, pos, total, entry: 0.0, exit: 0.0 };
        assert!(record_losses(&mut p, &[c(1, 0.1, 0.0), c(2, 0.31, 0.12)]));
        assert!(!record_losses(&mut p, &[c(1, 0.1, 0.0), c(2, 0.6, 0.3)]), "no corner near the apex");
        assert!(record_losses(&mut p, &[c(3, 0.29, 0.08)]));
        assert_eq!(p.measured["focus:3"], vec![0.12, 0.08]);
        let r = review_of(&p, &[median(&p.measured["focus:3"])]);
        assert_eq!(r.items[0].improved, Some(true));
        assert_eq!(r.items[0].result, "0.25 s a lap → 0.10 s a lap");
        p.marks.insert("focus:3".into(), false);
        let r = review_of(&p, &[Some(0.1)]);
        assert_eq!((r.items[0].auto, r.items[0].mark, r.items[0].improved), (Some(true), Some(false), Some(false)));
    }

    fn pl(id: i64, end: i64, ms: i32) -> PlayerLap {
        PlayerLap {
            id,
            game: "evo".into(),
            track: "Kyalami".into(),
            layout: "GP".into(),
            car: "Ferrari 296 GT3".into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid: true,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 4522.0,
            recorded_at: end,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    #[test]
    fn a_plan_belongs_to_the_session_after_it() {
        let dir = std::env::temp_dir().join(format!("laptrace-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let conn = store::open(&dir.join("t.db")).unwrap();
        let items = vec![item(Kind::Grip, "grip:3", "kmh", 8.0)];
        let h = 3_600_000;
        // Session A ends at 1 h; the plan is set at 2 h; session B runs 2.1 h – 2.2 h.
        let id = insert(&conn, COMBO, 2 * h, Some(1), &items).unwrap();
        let a = [pl(1, h - 120_000, 110_000), pl(2, h, 111_000)];
        let b = [pl(3, 2 * h + 360_000, 112_000), pl(4, 2 * h + 720_000, 111_500)];
        let ra: Vec<&PlayerLap> = a.iter().collect();
        let rb: Vec<&PlayerLap> = b.iter().collect();
        assert!(plan_for_session(&conn, &ra, None).unwrap().is_none(), "set after A");
        let p = plan_for_session(&conn, &rb, Some(h)).unwrap().unwrap();
        assert_eq!((p.id, p.items.len()), (id, 1));
        // A plan set before A ended is not B's, even within the gap.
        let early = insert(&conn, COMBO, h - 60_000, None, &items).unwrap();
        assert_ne!(plan_for_session(&conn, &rb, Some(h)).unwrap().unwrap().id, early);
        assert_eq!(plan_for_session(&conn, &ra, None).unwrap().unwrap().id, early, "A's own plan");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
