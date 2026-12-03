//! Session focus (#146): one thing to work on, picked before driving (the
//! launcher's Drive panel, or the track page), said by the engineer once at
//! pit exit and scored in the spoken debrief.
//!
//! What can be picked for a car and track, all from findings that exist:
//! - **Lap**: a lap time, a suggested one just under the PB or any typed in.
//! - **Level**: the next mastery level's time (`mastery`).
//! - **Corner**: a corner with the most free time in the last session
//!   (`consistency`). Target: half of it. Scored as the session's median time
//!   through the corner against the best one known when it was picked, so a
//!   new best there does not count against you.
//! - **Fix**: one of the last session's fundamentals (`fundamentals`). Target:
//!   half as much of it a lap (seconds coasted, times corrected).
//!
//! A focus belongs to one session: the first one of its car and track to end
//! after it was picked, started no more than `VALID_MS` later. Laps driven
//! before the pick do not count. Picked again, the latest wins. The combo is
//! matched from telemetry, so it does not matter how the session was started.

use crate::consistency::{segments, used_laps, MIN_LAPS};
use crate::engineer::{capitalize, fmt_lap, say_diff, say_lap, words, Chattiness};
use crate::fundamentals::{self, LapFundamentals};
use crate::practice::Say;
use crate::reference::RefLap;
use crate::sessions::{group_sessions, SESSION_GAP_MS};
use crate::spokendebrief::{diff, lap};
use crate::store::{self, PlayerLap};
use crate::{recorder, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};

/// A focus nobody drove lapses.
pub const VALID_MS: i64 = 24 * 3_600_000;
/// Free time worth a focus (ms a lap).
const CORNER_MIN_MS: f64 = 100.0;
/// Suggestions of one kind, and sessions looked back over for them.
const PER_KIND: usize = 2;
const LOOK_BACK: usize = 5;
/// A suggested lap time is a half second, this much or more under the PB.
const LAP_STEP_MS: i32 = 500;
const LAP_GAIN_MS: i32 = 200;
/// Apexes this close (share of a lap) are the same corner (as practice.rs).
const SAME_CORNER: f32 = 0.035;

// ------------------------------------------------------------------ what can be picked

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Goal {
    Lap { ms: i32, pb_ms: Option<i32> },
    /// `level` is its name: "Pro".
    Level { level: String, ms: i32, pb_ms: i32 },
    /// `best_ms` and `free_ms` are the corner's when it was picked; `from` and `to`
    /// its zone then, kept because a corner list built from laps moves with new ones.
    Corner { n: u32, from: f32, to: f32, best_ms: i32, free_ms: i32, target_ms: i32 },
    /// `fix` is the fundamentals kind; there was `before` of it a lap (s coasted, else times).
    Fix { fix: String, n: u32, apex: f32, before: f32, text: String },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    /// "lap", "level", "corner:5", "coast:5".
    pub key: String,
    pub label: String,
    pub why: String,
    pub goal: Goal,
}

fn secs(ms: i32) -> String {
    format!("{:.2} s", ms as f64 / 1000.0)
}

fn fix_label(fix: &str) -> &'static str {
    match fix {
        "coast" => "stop coasting",
        "throttle" => "one throttle application",
        "brake" => "ease off the brake",
        _ => "steady steering",
    }
}

/// The thing as the debrief names it: "coasting at turn 5".
fn fix_noun(fix: &str) -> &'static str {
    match fix {
        "coast" => "coasting",
        "throttle" => "throttle lifts",
        "brake" => "sudden brake releases",
        _ => "steering corrections",
    }
}

fn fix_advice(fix: &str) -> &'static str {
    match fix {
        "coast" => "No coasting, stay on the brake or on the throttle",
        "throttle" => "Get on the throttle once and stay on it",
        "brake" => "Ease off the brake, do not let it go at once",
        _ => "Turn in once and hold it, no corrections",
    }
}

impl Goal {
    pub fn key(&self) -> String {
        match self {
            Goal::Lap { .. } => "lap".into(),
            Goal::Level { .. } => "level".into(),
            Goal::Corner { n, .. } => format!("corner:{n}"),
            Goal::Fix { fix, n, .. } => format!("{fix}:{n}"),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Goal::Lap { ms, .. } => format!("Lap {}", fmt_lap(*ms)),
            Goal::Level { level, ms, .. } => format!("{level}: {}", fmt_lap(*ms)),
            Goal::Corner { n, free_ms, target_ms, .. } => format!("T{n}: find {} a lap", secs(free_ms - target_ms)),
            Goal::Fix { fix, n, .. } => format!("T{n}: {}", fix_label(fix)),
        }
    }

    pub fn why(&self) -> String {
        match self {
            Goal::Lap { pb_ms: Some(pb), .. } => format!("Your best is {}", fmt_lap(*pb)),
            Goal::Lap { pb_ms: None, .. } => "No lap here yet".into(),
            Goal::Level { ms, pb_ms, .. } => format!("{} s under your best", one_up(pb_ms - ms)),
            Goal::Corner { free_ms, target_ms, .. } => format!("A normal lap gives away {} to your best there; aim for {}", secs(*free_ms), secs(*target_ms)),
            Goal::Fix { text, .. } => text.clone(),
        }
    }

    /// What the engineer says at pit exit.
    pub fn briefing(&self) -> Say {
        let head = "Focus for this session:";
        let to_find = |pb: i32, ms: i32| if pb > ms { format!(" {} to find on your best.", capitalize(&say_diff(pb - ms))) } else { String::new() };
        let speech = match self {
            Goal::Lap { ms, pb_ms } => format!("{head} a lap of {}.{}", say_lap(*ms), pb_ms.map_or(String::new(), |pb| to_find(pb, *ms))),
            Goal::Level { level, ms, pb_ms } => format!("{head} the {level} time, {}.{}", say_lap(*ms), to_find(*pb_ms, *ms)),
            Goal::Corner { n, free_ms, .. } => format!("{head} turn {}. A normal lap gives away {} to your best there. Halve it.", words(*n), say_diff(*free_ms)),
            Goal::Fix { fix, n, before, .. } => {
                let last = if fix == "coast" { format!(" Last time it was {} a lap. Halve it.", say_diff((before * 1000.0) as i32)) } else { String::new() };
                format!("{head} turn {}. {}.{last}", words(*n), fix_advice(fix))
            }
        };
        Say { kind: "briefing", high: true, level: Chattiness::Minimal, text: format!("Focus: {}", self.label()), speech }
    }
}

/// "0.50", rounded up to the hundredth so a gap never reads as none.
fn one_up(ms: i32) -> String {
    format!("{:.2}", (ms.max(0) as f64 / 10.0).ceil() / 100.0)
}

/// The half second to aim for under a PB.
pub fn lap_target(pb_ms: i32) -> i32 {
    (pb_ms - LAP_GAIN_MS) / LAP_STEP_MS * LAP_STEP_MS
}

// ------------------------------------------------------------------ scoring

/// What the session's laps after the pick say about the focus.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Measured {
    pub best_ms: Option<i32>,
    /// Median time through the focus corner (ms); None with too few laps.
    pub corner_ms: Option<f64>,
    /// How much of the fix there was a lap; None with too few laps.
    pub fix: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Score {
    /// None: not enough laps to say.
    pub met: Option<bool>,
    /// The debrief's sentence.
    pub text: String,
}

fn lap_score(what: &str, ms: i32, best: Option<i32>) -> Score {
    match best {
        None => Score { met: Some(false), text: format!("Focus not met: no valid lap, {what} was {}.", lap(ms)) },
        Some(b) if b <= ms => Score { met: Some(true), text: format!("Focus met: {}, {what} was {}.", lap(b), lap(ms)) },
        Some(b) => Score { met: Some(false), text: format!("Focus not met: {}, {} off {what} of {}.", lap(b), diff(b - ms), lap(ms)) },
    }
}

pub fn score(goal: &Goal, m: &Measured) -> Score {
    let not_measured = |n: u32| Score { met: None, text: format!("Focus not measured: too few clean laps for turn {n}.") };
    match goal {
        Goal::Lap { ms, .. } => lap_score("the target", *ms, m.best_ms),
        Goal::Level { level, ms, .. } => lap_score(&format!("the {level} time"), *ms, m.best_ms),
        Goal::Corner { n, best_ms, free_ms, target_ms, .. } => {
            let Some(t) = m.corner_ms else { return not_measured(*n) };
            let cost = (t - *best_ms as f64).max(0.0).round() as i32;
            let met = cost <= *target_ms;
            let word = if met { "met" } else { "not met" };
            let cost = if cost < 5 { "nothing".into() } else { hundredths(cost) };
            Score { met: Some(met), text: format!("Focus {word}: turn {n} costs {cost} a lap, {} before.", hundredths(*free_ms)) }
        }
        Goal::Fix { fix, n, before, .. } => {
            let Some(now) = m.fix else { return not_measured(*n) };
            let met = 2.0 * now <= *before + 1e-3;
            let word = if met { "met" } else { "not met" };
            let much = |v: f32| if fix == "coast" { format!("{v:.1} seconds") } else { format!("{v:.1}") };
            Score { met: Some(met), text: format!("Focus {word}: {} at turn {n}, {} a lap, {} before.", fix_noun(fix), much(now), much(*before)) }
        }
    }
}

/// "0.14 seconds".
fn hundredths(ms: i32) -> String {
    format!("{:.2} seconds", ms as f64 / 1000.0)
}

/// spokendebrief.rs: a reworded debrief still gives the focus's verdict.
pub fn verdict_kept(reply: &str, draft: &str) -> bool {
    let norm = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let (r, d) = (norm(reply), norm(draft));
    ["focus met", "focus not met", "focus not measured"].iter().all(|v| d.contains(v) == r.contains(v))
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    (v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.0
}

/// How much of `fix` there is at corner `n`, the laps' average.
fn fix_amount(laps: &[LapFundamentals], fix: &str, n: u32) -> Option<f32> {
    let v: Vec<f32> = laps
        .iter()
        .filter_map(|l| l.corners.iter().find(|c| c.corner == n))
        .map(|c| match fix {
            "coast" => c.n.coast_s,
            "throttle" => c.n.throttle_lifts,
            "brake" => c.n.sharp_releases,
            _ => c.n.steer_corrections,
        })
        .collect();
    (v.len() >= MIN_LAPS).then(|| v.iter().sum::<f32>() / v.len() as f32)
}

// ------------------------------------------------------------------ which session

/// The car and track a focus is for, as the launcher or the track page names them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Who {
    pub game: String,
    pub track: String,
    #[serde(default)]
    pub layout: String,
    pub car: String,
}

impl Who {
    fn of(l: &PlayerLap) -> Self {
        Who { game: l.game.clone(), track: l.track.clone(), layout: l.layout.clone(), car: l.car.clone() }
    }

    /// Is the driven `(game, track, layout, car)` this one? EVO's menus and its
    /// telemetry do not always agree on case, car name length, or having a layout.
    pub fn is(&self, (game, track, layout, car): (&str, &str, &str, &str)) -> bool {
        if game != self.game || !track.eq_ignore_ascii_case(&self.track) {
            return false;
        }
        let same_layout = layout.eq_ignore_ascii_case(&self.layout) || (game == "evo" && (layout.is_empty() || self.layout.is_empty()));
        same_layout && (car.eq_ignore_ascii_case(&self.car) || (game == "evo" && crate::evolaunch::same_car(&self.car, car)))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Focus {
    pub id: i64,
    pub created_ms: i64,
    #[serde(flatten)]
    pub who: Who,
    pub goal: Goal,
}

fn start_of(s: &[&PlayerLap]) -> i64 {
    s[0].recorded_at - s[0].lap_ms as i64
}

fn end_of(s: &[&PlayerLap]) -> i64 {
    s[s.len() - 1].recorded_at
}

/// The focus session `at` of `groups` (newest first) was driven to.
pub fn for_session<'a>(all: &'a [Focus], groups: &[Vec<&PlayerLap>], at: usize) -> Option<&'a Focus> {
    let s = &groups[at];
    let prev_end = groups[at + 1..].iter().find(|g| g[0].combo() == s[0].combo()).map_or(i64::MIN, |g| end_of(g));
    all.iter()
        .filter(|f| f.who.is(s[0].combo()) && f.created_ms > prev_end && f.created_ms < end_of(s) && start_of(s) - f.created_ms <= VALID_MS)
        .max_by_key(|f| (f.created_ms, f.id))
}

/// Focuses older than this are for a session already driven (unix ms).
fn floor(groups: &[Vec<&PlayerLap>], is: impl Fn(&PlayerLap) -> bool, now_ms: i64) -> i64 {
    let mut mine = groups.iter().filter(|g| is(g[0]));
    match mine.next() {
        // Driving now, or a moment ago: picked for this session.
        Some(g) if now_ms - end_of(g) <= SESSION_GAP_MS => mine.next().map_or(i64::MIN, |p| end_of(p)).max(start_of(g) - VALID_MS),
        Some(g) => end_of(g).max(now_ms - VALID_MS),
        None => now_ms - VALID_MS,
    }
}

/// The focus for the session of `who` under way, or the next one.
fn current<'a>(all: &'a [Focus], groups: &[Vec<&PlayerLap>], who: &Who, now_ms: i64) -> Option<&'a Focus> {
    let from = floor(groups, |l| who.is(l.combo()), now_ms);
    all.iter().filter(|f| (f.who.is((&who.game, &who.track, &who.layout, &who.car)) || who.is((&f.who.game, &f.who.track, &f.who.layout, &f.who.car))) && f.created_ms > from).max_by_key(|f| (f.created_ms, f.id))
}

// ------------------------------------------------------------------ storage

fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_focus (
            id         INTEGER PRIMARY KEY,
            created_ms INTEGER NOT NULL,
            game       TEXT    NOT NULL,
            track      TEXT    NOT NULL,
            layout     TEXT    NOT NULL,
            car        TEXT    NOT NULL,
            goal       TEXT    NOT NULL           -- JSON focus::Goal
        )",
    )
}

fn load(conn: &Connection) -> rusqlite::Result<Vec<Focus>> {
    ensure(conn)?;
    let mut st = conn.prepare("SELECT id, created_ms, game, track, layout, car, goal FROM session_focus ORDER BY id")?;
    let rows = st.query_map([], |r| {
        let goal: String = r.get(6)?;
        let who = Who { game: r.get(2)?, track: r.get(3)?, layout: r.get(4)?, car: r.get(5)? };
        Ok(serde_json::from_str(&goal).ok().map(|goal| (r.get(0), r.get(1), who, goal)))
    })?;
    let mut out = Vec::new();
    for (id, created, who, goal) in rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().flatten() {
        out.push(Focus { id: id?, created_ms: created?, who, goal });
    }
    Ok(out)
}

fn insert(conn: &Connection, who: &Who, goal: &Goal, now_ms: i64) -> rusqlite::Result<()> {
    ensure(conn)?;
    conn.execute(
        "INSERT INTO session_focus (created_ms, game, track, layout, car, goal) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![now_ms, who.game, who.track, who.layout, who.car, serde_json::to_string(goal).unwrap_or_default()],
    )?;
    Ok(())
}

// ------------------------------------------------------------------ measuring

fn col(name: &str) -> usize {
    recorder::FIELDS.iter().position(|f| *f == name).unwrap_or(0)
}

/// The laps' driving fundamentals, as the session page uses them (full laps, not far off the best).
fn driven_well(conn: &Connection, laps: &[&PlayerLap], track: &crate::corners::Corners) -> (Vec<LapFundamentals>, fundamentals::SessionFundamentals) {
    let timed: Vec<(usize, bool, LapFundamentals)> = laps
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind == "timed")
        .filter_map(|(i, l)| {
            let (ctx, ms, blob) = store::lap_with_context(conn, l.id).ok()??;
            Some((i + 1, l.valid, fundamentals::measure(l.id, ms, &recorder::decode_columns(&blob), track, ctx.track_length_m)))
        })
        .collect();
    let s = fundamentals::session_of(&timed, laps.len());
    let used = timed.into_iter().map(|t| t.2).filter(|l| s.laps.iter().any(|u| u.lap_id == l.lap_id)).collect();
    (used, s)
}

/// The corner of the list now at `apex`, as numbered now.
fn corner_at(track: &crate::corners::Corners, apex: f32) -> Option<u32> {
    let gap = |a: f32| {
        let d = (a - apex).abs();
        d.min(1.0 - d)
    };
    track.corners.iter().filter(|c| gap(c.apex) < SAME_CORNER).min_by(|a, b| gap(a.apex).total_cmp(&gap(b.apex))).map(|c| c.n)
}

/// Median time (ms) of the laps through `from`..`to`.
fn zone_ms(conn: &Connection, laps: &[&PlayerLap], from: f32, to: f32) -> Option<f64> {
    let mut times: Vec<f64> = used_laps(laps, &Default::default())
        .iter()
        .filter_map(|l| {
            let (_, ms, blob) = store::lap_with_context(conn, l.id).ok()??;
            let cols = recorder::decode_columns(&blob);
            let r = RefLap::new(l.id, ms, cols.get(col("pos"))?, cols.get(col("t_ms"))?)?;
            let t = crate::weekly::corner_ms(&r, from, if to > 1.0 { to - 1.0 } else { to }) as f64;
            (t > 0.0).then_some(t)
        })
        .collect();
    (times.len() >= MIN_LAPS).then(|| median(&mut times))
}

/// Measure the laps of `session` driven after the pick.
fn measure(conn: &Connection, f: &Focus, session: &[&PlayerLap]) -> Measured {
    let laps: Vec<&PlayerLap> = session.iter().copied().filter(|l| l.recorded_at > f.created_ms).collect();
    let mut m = Measured { best_ms: laps.iter().filter(|l| l.counts()).map(|l| l.lap_ms).min(), ..Default::default() };
    match &f.goal {
        Goal::Corner { from, to, .. } => m.corner_ms = zone_ms(conn, &laps, *from, *to),
        Goal::Fix { fix, apex, .. } => {
            let (game, track, layout, _) = session[0].combo();
            let list = crate::corners::for_track(conn, game, track, layout);
            m.fix = corner_at(&list, *apex).and_then(|n| fix_amount(&driven_well(conn, &laps, &list).0, fix, n));
        }
        _ => {}
    }
    m
}

/// spokendebrief.rs: the focus the session `s` was driven to, scored. None without one.
pub fn debrief(conn: &Connection, s: &[&PlayerLap], all: &[PlayerLap]) -> Option<Score> {
    let focuses = load(conn).ok().filter(|f| !f.is_empty())?;
    let groups = group_sessions(all, SESSION_GAP_MS);
    let at = groups.iter().position(|g| g[0].id == s[0].id)?;
    let f = for_session(&focuses, &groups, at)?;
    Some(score(&f.goal, &measure(conn, f, &groups[at])))
}

// ------------------------------------------------------------------ suggestions

/// The player's laps of `who`; an exact car name wins over a longer or shorter one.
fn laps_of<'a>(all: &'a [PlayerLap], who: &Who) -> Vec<&'a PlayerLap> {
    let mut v: Vec<&PlayerLap> = all.iter().filter(|l| who.is(l.combo())).collect();
    if v.iter().any(|l| l.car.eq_ignore_ascii_case(&who.car)) {
        v.retain(|l| l.car.eq_ignore_ascii_case(&who.car));
    }
    v
}

fn level_name(l: crate::mastery::Level) -> &'static str {
    use crate::mastery::Level::*;
    match l {
        Rookie => "Rookie",
        Club => "Club",
        Pro => "Pro",
        Alien => "Alien",
    }
}

fn suggestions(conn: &Connection, ac_root: &std::path::Path, mine: &[&PlayerLap]) -> Vec<Suggestion> {
    let mut goals: Vec<Goal> = Vec::new();
    let Some(newest) = mine.last() else { return Vec::new() };
    let combo = newest.combo();
    let laps: Vec<PlayerLap> = mine.iter().filter(|l| l.combo() == combo).map(|l| (*l).clone()).collect();
    let pb = laps.iter().filter(|l| l.counts()).map(|l| l.lap_ms).min();
    if let Some(pb) = pb {
        goals.push(Goal::Lap { ms: lap_target(pb), pb_ms: Some(pb) });
    }
    let sim = |ids: &[i64], pb: i64| crate::mastery::cached_sim(conn, ac_root, ids, pb);
    if let Some(n) = crate::mastery::combos(&laps, sim).into_iter().next().and_then(|c| c.next.map(|n| (n, c.pb_ms))) {
        goals.push(Goal::Level { level: level_name(n.0.level).into(), ms: n.0.target_ms, pb_ms: n.1 });
    }
    let list = crate::corners::for_track(conn, combo.0, combo.1, combo.2);
    let apex = |n: u32| list.corners.iter().find(|c| c.n == n).map(|c| c.apex);
    let groups = group_sessions(&laps, SESSION_GAP_MS);
    // The latest session with enough laps to say something.
    let report = groups.iter().take(LOOK_BACK).filter_map(|g| Some((g, crate::consistency::report(conn, g[0].id).ok()??))).find(|(_, c)| !c.corners.is_empty());
    if let Some((g, c)) = report {
        let len = g.iter().map(|l| l.track_length_m).fold(0.0, f32::max);
        let zones = segments(&list.corners, len);
        goals.extend(c.corners.iter().filter(|c| c.free_ms >= CORNER_MIN_MS).take(PER_KIND).filter_map(|k| {
            let (from, to) = *zones.get(list.corners.iter().position(|x| x.n == k.n)?)?;
            Some(Goal::Corner { n: k.n, from, to, best_ms: k.best_ms, free_ms: k.free_ms.round() as i32, target_ms: (k.free_ms / 2.0).round() as i32 })
        }));
        let (used, s) = driven_well(conn, g, &list);
        goals.extend(s.fixes.iter().take(PER_KIND).filter_map(|f| {
            Some(Goal::Fix { fix: f.kind.into(), n: f.corner, apex: apex(f.corner)?, before: fix_amount(&used, f.kind, f.corner)?, text: f.text.clone() })
        }));
    }
    goals.into_iter().map(|g| Suggestion { key: g.key(), label: g.label(), why: g.why(), goal: g }).collect()
}

// ------------------------------------------------------------------ pit exit

/// Sees the car leave the pits, or be on track when the game goes live (a
/// hot lap, the grid).
#[derive(Default)]
pub struct Exit {
    prev_in_pit: Option<bool>,
}

impl Exit {
    pub fn tick(&mut self, live: bool, in_pit: bool) -> bool {
        if !live {
            self.prev_in_pit = None;
            return false;
        }
        self.prev_in_pit.replace(in_pit) != Some(false) && !in_pit
    }
}

#[derive(Default)]
struct Live {
    exit: Exit,
    /// The focus already said (it is said once).
    said: Option<i64>,
    ready: Option<(i64, Say)>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// engineer.rs, every tick: the briefing, once, at pit exit. Reads the focus
/// off the telemetry path. Nobody listening: kept for the next pit exit.
pub fn briefing(app: &Shared, live: bool, in_pit: bool, listening: bool) -> Option<Say> {
    static L: OnceLock<Mutex<Live>> = OnceLock::new();
    let l = L.get_or_init(Mutex::default);
    let mut g = l.lock().unwrap();
    if g.exit.tick(live, in_pit) && listening {
        let app = app.clone();
        std::thread::spawn(move || {
            let Some(combo) = crate::plan::live_combo(&app) else { return };
            let p: Vec<&str> = combo.split('|').collect();
            let [game, track, layout, car] = p[..] else { return };
            let who = Who { game: game.into(), track: track.into(), layout: layout.into(), car: car.into() };
            let found = store::open(&app.db_path).and_then(|c| {
                let all = load(&c)?;
                if all.is_empty() {
                    return Ok(None);
                }
                let laps = store::player_laps(&c)?;
                Ok(current(&all, &group_sessions(&laps, SESSION_GAP_MS), &who, now_ms()).map(|f| {
                    crate::cornercoach::from_focus(&who.game, &who.track, &who.layout, &f.goal); // a corner focus is trained (#160)
                    (f.id, f.goal.briefing())
                }))
            });
            match found {
                Ok(f) => {
                    let mut g = L.get_or_init(Mutex::default).lock().unwrap();
                    g.ready = f.filter(|(id, _)| g.said != Some(*id));
                }
                Err(e) => eprintln!("laptrace-server: reading the focus failed: {e}"),
            }
        });
    }
    let (id, say) = g.ready.take()?;
    g.said = Some(id);
    Some(say)
}

// ------------------------------------------------------------------ HTTP

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/focus", get(get_http).put(put_http).delete(delete_http))
}

#[derive(Serialize)]
struct View {
    who: Who,
    laps: usize,
    pb_ms: Option<i32>,
    current: Option<Picked>,
    suggestions: Vec<Suggestion>,
}

#[derive(Serialize)]
struct Picked {
    key: String,
    label: String,
    why: String,
    briefing: String,
    created_ms: i64,
}

fn view(conn: &Connection, app: &crate::App, who: Who) -> rusqlite::Result<View> {
    let all = store::player_laps(conn)?;
    let groups = group_sessions(&all, SESSION_GAP_MS);
    let mine = laps_of(&all, &who);
    let focuses = load(conn)?;
    let current = current(&focuses, &groups, &who, now_ms()).map(|f| Picked {
        key: f.goal.key(),
        label: f.goal.label(),
        why: f.goal.why(),
        briefing: f.goal.briefing().speech,
        created_ms: f.created_ms,
    });
    Ok(View { laps: mine.len(), pb_ms: mine.iter().filter(|l| l.counts()).map(|l| l.lap_ms).min(), current, suggestions: suggestions(conn, &app.ac_root, &mine), who })
}

async fn with_db<T: Send + 'static>(app: Shared, f: impl FnOnce(&Connection, &Shared) -> Result<T, StatusCode> + Send + 'static) -> Result<Json<T>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(db)?;
        f(&conn, &app).map(Json)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

fn db(e: rusqlite::Error) -> StatusCode {
    eprintln!("laptrace-server: focus: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

fn who_ok(w: &Who) -> bool {
    let ok = |s: &str| !s.contains('|') && s.len() <= 100;
    [&w.game, &w.track, &w.layout, &w.car].iter().all(|s| ok(s)) && !w.game.is_empty() && !w.track.is_empty() && !w.car.is_empty()
}

/// GET /api/focus?game&track&layout&car: the focus picked, and what could be.
async fn get_http(State(app): State<Shared>, Query(who): Query<Who>) -> Result<Json<View>, StatusCode> {
    with_db(app, move |c, app| view(c, app, who).map_err(db)).await
}

#[derive(Deserialize)]
struct Put {
    #[serde(flatten)]
    who: Who,
    /// A suggestion's key, or a lap time of your own.
    key: Option<String>,
    lap_ms: Option<i32>,
}

/// PUT /api/focus {game, track, layout, car, key | lap_ms}: pick the focus for the next session.
async fn put_http(State(app): State<Shared>, Json(b): Json<Put>) -> Result<Json<View>, StatusCode> {
    if !who_ok(&b.who) || b.lap_ms.is_some_and(|ms| !(10_000..3_600_000).contains(&ms)) {
        return Err(StatusCode::BAD_REQUEST);
    }
    with_db(app, move |c, app| {
        let all = store::player_laps(c).map_err(db)?;
        let mine = laps_of(&all, &b.who);
        let goal = match (b.lap_ms, &b.key) {
            (Some(ms), _) => Goal::Lap { ms, pb_ms: mine.iter().filter(|l| l.counts()).map(|l| l.lap_ms).min() },
            (None, Some(k)) => suggestions(c, &app.ac_root, &mine).into_iter().find(|s| s.key == *k).map(|s| s.goal).ok_or(StatusCode::NOT_FOUND)?,
            _ => return Err(StatusCode::BAD_REQUEST),
        };
        // Named as telemetry names it, when it was driven before.
        let who = mine.last().map_or_else(|| b.who.clone(), |l| Who::of(l));
        insert(c, &who, &goal, now_ms()).map_err(db)?;
        crate::cornercoach::from_focus(&who.game, &who.track, &who.layout, &goal); // a corner focus is trained (#160)
        view(c, app, b.who).map_err(db)
    })
    .await
}

/// DELETE /api/focus?game&track&layout&car: no focus for the next session.
async fn delete_http(State(app): State<Shared>, Query(who): Query<Who>) -> Result<Json<View>, StatusCode> {
    with_db(app, move |c, app| {
        let all = store::player_laps(c).map_err(db)?;
        let groups = group_sessions(&all, SESSION_GAP_MS);
        let mut focuses = load(c).map_err(db)?;
        // The earlier picks for the same session go too, else one would come back.
        while let Some(id) = current(&focuses, &groups, &who, now_ms()).map(|f| f.id) {
            c.execute("DELETE FROM session_focus WHERE id = ?1", [id]).map_err(db)?;
            focuses.retain(|f| f.id != id);
        }
        view(c, app, who).map_err(db)
    })
    .await
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn pl(id: i64, car: &str, at: i64, lap_ms: i32) -> PlayerLap {
        PlayerLap {
            id,
            game: "evo".into(),
            track: "Kyalami".into(),
            layout: "GP".into(),
            car: car.into(),
            lap_number: id as i32,
            lap_ms,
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

    const CAR: &str = "Ferrari 296 GT3";
    const H: i64 = 3_600_000;

    fn who(car: &str) -> Who {
        Who { game: "evo".into(), track: "Kyalami".into(), layout: "GP".into(), car: car.into() }
    }

    fn f(id: i64, created_ms: i64) -> Focus {
        Focus { id, created_ms, who: who(CAR), goal: Goal::Lap { ms: 111_000, pb_ms: Some(111_261) } }
    }

    /// Sessions at 100 h (3 laps) and 102 h (3 laps), and one in another car at 101 h.
    fn laps() -> Vec<PlayerLap> {
        let mut v: Vec<PlayerLap> = (0..3).map(|i| pl(1 + i, CAR, 100 * H + i * 112_000, 112_000)).collect();
        v.extend((0..3).map(|i| pl(10 + i, "Mazda MX-5 ND Cup", 101 * H + i * 112_000, 112_000)));
        v.extend((0..3).map(|i| pl(20 + i, CAR, 102 * H + i * 112_000, 112_000)));
        v
    }

    fn bound(focuses: &[Focus], key: i64) -> Option<i64> {
        let l = laps();
        let g = group_sessions(&l, SESSION_GAP_MS);
        let at = g.iter().position(|s| s[0].id == key).unwrap();
        for_session(focuses, &g, at).map(|f| f.id)
    }

    #[test]
    fn a_focus_is_for_the_next_session_of_its_car_and_track() {
        let before = [f(1, 99 * H)];
        assert_eq!(bound(&before, 1), Some(1));
        assert_eq!(bound(&before, 20), None, "used up by the first session");
        assert_eq!(bound(&before, 10), None, "another car");
        let between = [f(1, 101 * H)];
        assert_eq!(bound(&between, 1), None, "picked after it ended");
        assert_eq!(bound(&between, 20), Some(1));
        assert_eq!(bound(&[f(1, 100 * H + 60_000)], 1), Some(1), "picked while driving it");
    }

    #[test]
    fn the_latest_pick_wins_and_an_old_one_lapses() {
        assert_eq!(bound(&[f(1, 99 * H), f(2, 99 * H + 5)], 1), Some(2));
        assert_eq!(bound(&[f(1, 99 * H), f(2, 101 * H)], 1), Some(1), "a later pick is for the later session");
        assert_eq!(bound(&[f(1, 70 * H)], 1), None, "over a day old");
    }

    #[test]
    fn the_current_focus_while_driving_and_before_it() {
        let l = laps();
        let g = group_sessions(&l, SESSION_GAP_MS);
        let now = |focuses: &[Focus], at: i64| current(focuses, &g, &who(CAR), at).map(|f| f.id);
        let end = 102 * H + 2 * 112_000;
        assert_eq!(now(&[f(1, 101 * H)], end + 60_000), Some(1), "the session under way");
        assert_eq!(now(&[f(1, 101 * H)], end + SESSION_GAP_MS + 1), None, "that session is over");
        assert_eq!(now(&[f(1, 99 * H)], end + 60_000), None, "was the session's before");
        assert_eq!(now(&[f(1, end + H)], end + 2 * H), Some(1), "next session");
        assert_eq!(now(&[f(1, end + H)], end + 26 * H), None, "lapsed");
        let mx = Focus { who: who("Mazda MX-5 ND Cup"), ..f(1, end + H) };
        assert_eq!(now(&[mx], end + 2 * H), None);
    }

    #[test]
    fn names_as_the_launcher_and_telemetry_give_them() {
        let w = who("BMW M4 GT3");
        assert!(w.is(("evo", "Kyalami", "GP", "BMW M4 GT3 Evo")), "longer name");
        assert!(w.is(("evo", "kyalami", "", "BMW M4 GT3")), "no layout recorded");
        assert!(!w.is(("evo", "Kyalami", "GP", "BMW M4 CSL")));
        assert!(!w.is(("evo", "Kyalami", "Short", "BMW M4 GT3")));
        assert!(!w.is(("ac", "Kyalami", "GP", "BMW M4 GT3")));
        let ac = Who { game: "ac".into(), track: "imola".into(), layout: "".into(), car: "ks_mazda_mx5_cup".into() };
        assert!(ac.is(("ac", "imola", "", "ks_mazda_mx5_cup")));
        assert!(!ac.is(("ac", "imola", "short", "ks_mazda_mx5_cup")), "AC layouts are always sent");
        let l = [pl(1, "BMW M4 GT3 Evo", H, 1), pl(2, "BMW M4 GT3", H, 1)];
        assert_eq!(laps_of(&l, &w).iter().map(|l| l.id).collect::<Vec<_>>(), [2], "the exact name wins");
    }

    fn best(ms: Option<i32>) -> Measured {
        Measured { best_ms: ms, ..Default::default() }
    }

    #[test]
    fn scores_a_lap_time_and_a_level() {
        let g = Goal::Lap { ms: 111_000, pb_ms: Some(111_261) };
        let s = score(&g, &best(Some(110_800)));
        assert_eq!((s.met, s.text.as_str()), (Some(true), "Focus met: 1:50.8, the target was 1:51.0."));
        assert_eq!(score(&g, &best(Some(111_000))).met, Some(true), "exactly on it");
        let s = score(&g, &best(Some(111_500)));
        assert_eq!((s.met, s.text.as_str()), (Some(false), "Focus not met: 1:51.5, 0.5 seconds off the target of 1:51.0."));
        assert_eq!(score(&g, &best(None)).text, "Focus not met: no valid lap, the target was 1:51.0.");
        let l = Goal::Level { level: "Pro".into(), ms: 104_225, pb_ms: 104_721 };
        assert_eq!(score(&l, &best(Some(104_200))).text, "Focus met: 1:44.2, the Pro time was 1:44.2.");
        assert_eq!(score(&l, &best(Some(104_500))).text, "Focus not met: 1:44.5, 0.3 seconds off the Pro time of 1:44.2.");
    }

    fn corner() -> Goal {
        Goal::Corner { n: 5, from: 0.25, to: 0.35, best_ms: 9_000, free_ms: 280, target_ms: 140 }
    }

    #[test]
    fn scores_a_corner_against_its_best_when_picked() {
        let s = |t| score(&corner(), &Measured { corner_ms: t, ..Default::default() });
        assert_eq!(s(Some(9_140.0)).met, Some(true));
        assert_eq!(s(Some(9_140.0)).text, "Focus met: turn 5 costs 0.14 seconds a lap, 0.28 seconds before.");
        assert_eq!(s(Some(9_200.0)).text, "Focus not met: turn 5 costs 0.20 seconds a lap, 0.28 seconds before.");
        assert_eq!(s(Some(8_900.0)).text, "Focus met: turn 5 costs nothing a lap, 0.28 seconds before.");
        assert_eq!((s(None).met, s(None).text.as_str()), (None, "Focus not measured: too few clean laps for turn 5."));
    }

    fn fix(kind: &str, before: f32) -> Goal {
        Goal::Fix { fix: kind.into(), n: 5, apex: 0.3, before, text: "You coast 1.4 s into T5 on every lap".into() }
    }

    #[test]
    fn scores_a_fix_by_how_much_of_it_is_left() {
        let s = |g: &Goal, v| score(g, &Measured { fix: v, ..Default::default() });
        let coast = fix("coast", 1.4);
        assert_eq!(s(&coast, Some(0.7)).text, "Focus met: coasting at turn 5, 0.7 seconds a lap, 1.4 seconds before.");
        assert_eq!(s(&coast, Some(0.8)).text, "Focus not met: coasting at turn 5, 0.8 seconds a lap, 1.4 seconds before.");
        assert_eq!(s(&fix("steering", 6.0), Some(2.5)).text, "Focus met: steering corrections at turn 5, 2.5 a lap, 6.0 before.");
        assert_eq!(s(&coast, None).met, None);
        use crate::fundamentals::{CornerNumbers, Numbers};
        let l = |coast_s, sharp_releases| LapFundamentals { corners: vec![CornerNumbers { corner: 5, phase: None, n: Numbers { coast_s, sharp_releases, ..Default::default() } }], ..Default::default() };
        let laps = [l(0.4, 0.0), l(0.2, 1.0), l(0.3, 0.5)];
        assert!((fix_amount(&laps, "coast", 5).unwrap() - 0.3).abs() < 1e-6);
        assert!((fix_amount(&laps, "brake", 5).unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(fix_amount(&laps, "coast", 6), None);
        assert_eq!(fix_amount(&laps[..2], "coast", 5), None, "two laps say nothing");
    }

    #[test]
    fn the_model_may_not_lose_or_turn_the_verdict() {
        let d = "Best lap 1:51.5. Focus not met: 1:51.5, 0.5 seconds off the target of 1:51.0.";
        assert!(!verdict_kept("Best lap 1:51.5. Focus met.", "Best lap 1:51.5."), "a verdict that was not there");
        assert!(verdict_kept(d, d));
        assert!(!verdict_kept("Best lap 1:51.5. Focus met: 1:51.5, 0.5 seconds off the target of 1:51.0.", d));
        assert!(!verdict_kept("Best lap 1:51.5, 1:51.5 and 0.5 seconds off 1:51.0.", d));
    }

    #[test]
    fn briefings_are_short_and_in_words() {
        let say = |g: Goal| g.briefing().speech;
        assert_eq!(say(Goal::Lap { ms: 111_000, pb_ms: Some(111_261) }), "Focus for this session: a lap of one fifty-one point zero. Three tenths to find on your best.");
        assert_eq!(say(Goal::Lap { ms: 111_000, pb_ms: None }), "Focus for this session: a lap of one fifty-one point zero.");
        assert_eq!(say(Goal::Level { level: "Pro".into(), ms: 104_225, pb_ms: 104_721 }), "Focus for this session: the Pro time, one forty-four point two. Five tenths to find on your best.");
        assert_eq!(say(corner()), "Focus for this session: turn five. A normal lap gives away three tenths to your best there. Halve it.");
        assert_eq!(say(fix("coast", 1.4)), "Focus for this session: turn five. No coasting, stay on the brake or on the throttle. Last time it was one point four seconds a lap. Halve it.");
        assert_eq!(corner().briefing().text, "Focus: T5: find 0.14 s a lap");
        assert_eq!(corner().why(), "A normal lap gives away 0.28 s to your best there; aim for 0.14 s");
    }

    #[test]
    fn the_suggested_lap_is_a_half_second_under_the_pb() {
        assert_eq!(lap_target(111_261), 111_000);
        assert_eq!(lap_target(111_100), 110_500, "a tenth is not a target");
        assert_eq!(lap_target(104_721), 104_500);
    }

    #[test]
    fn briefed_leaving_the_pits_or_already_on_track() {
        let mut e = Exit::default();
        assert!(!e.tick(true, true));
        assert!(e.tick(true, false), "out of the pits");
        assert!(!e.tick(true, false));
        assert!(!e.tick(true, true));
        assert!(e.tick(true, false));
        assert!(!e.tick(false, false), "menu");
        assert!(e.tick(true, false), "a hot lap starts on track");
    }

    #[test]
    fn stored_and_read_back() {
        let c = Connection::open_in_memory().unwrap();
        insert(&c, &who(CAR), &corner(), 5).unwrap();
        insert(&c, &who(CAR), &fix("coast", 1.4), 6).unwrap();
        let v = load(&c).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].goal.clone(), v[1].created_ms, v[1].who.car.as_str()), (corner(), 6, CAR));
    }
}
