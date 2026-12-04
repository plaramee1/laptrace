//! Live drill mode (#307 step 3): drive one drill of the week's training plan
//! (training.rs) and have every lap scored as it is stored.
//!
//! - **Picking**: PUT /api/training/drill {game, track, layout, car, key} from the
//!   Training page starts a *run* of that drill of the combo's plan; DELETE stops
//!   it. The pick is kept in the settings table, so a server restart resumes it.
//! - **Scoring**: the lap writer (main.rs) hands over every lap it stores; a
//!   timed player lap of the drill's car and track is read and scored exactly as
//!   the Training page scores stored laps (`training::score_lap`). A lap with no
//!   clean pass through the drill's corner (the pits, a reset) is not counted;
//!   an invalid lap counts only for a consistency run, where it is a miss.
//! - **A run** is passed at `PASS_LAPS` passes. Once it can no longer reach that
//!   within `DRILL_LAPS` laps the count starts again (a new run of the same drill).
//!   A passed drill moves the plan on: the next drill of the plan not passed yet
//!   this week becomes the active one; with none left the plan is done.
//! - **Engineer cues**: the target when a drill starts, and after each lap one
//!   short line: pass or miss (with the reason), and the count ("Three of seven").
//!   They go through the engineer's queue (`take_call`), so its voice and gaps
//!   apply, and are kept in a log (GET /api/training/drill) whether or not the
//!   engineer is on.
//! - **HUD**: the same GET feeds the drill strip on the dashboard and pit wall (drillhud.ts).

use crate::engineer::{say_diff, say_gap, say_lap, words, Chattiness};
use crate::practice::Say;
use crate::store::{self, Context};
use crate::training::{self, Drill, LapRead, LapScore, Plan, PlanDrill, Who, Zones, DRILL_LAPS, PASS_LAPS};
use crate::Shared;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

/// The engineer's message kind.
pub const KIND: &str = "drill";
const SETTING: &str = "training_drill";
const LOG_MAX: usize = 40;

// ------------------------------------------------------------------ the pick

/// The drill being driven.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Active {
    pub who: Who,
    pub plan_id: i64,
    pub key: String,
    pub run_id: i64,
    pub started_ms: i64,
}

impl Who {
    pub fn of_ctx(c: &Context) -> Who {
        Who { game: c.game.clone(), track: c.track.clone(), layout: c.layout.clone(), car: c.car.clone() }
    }
}

fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS drill_runs (
            id         INTEGER PRIMARY KEY,
            plan_id    INTEGER NOT NULL,
            key        TEXT    NOT NULL,
            game       TEXT    NOT NULL,
            track      TEXT    NOT NULL,
            layout     TEXT    NOT NULL,
            car        TEXT    NOT NULL,
            started_ms INTEGER NOT NULL,
            ended_ms   INTEGER,
            outcome    TEXT                      -- passed | missed | stopped; NULL while driven
        );
        CREATE TABLE IF NOT EXISTS drill_laps (
            run_id INTEGER NOT NULL,
            lap_id INTEGER NOT NULL,
            at_ms  INTEGER NOT NULL,
            score  INTEGER NOT NULL,
            pass   INTEGER NOT NULL,
            note   TEXT    NOT NULL,
            PRIMARY KEY (run_id, lap_id)
        );",
    )
}

pub fn active(conn: &Connection) -> Option<Active> {
    store::setting(conn, SETTING).and_then(|s| serde_json::from_str(&s).ok())
}

fn set_active(conn: &Connection, a: Option<&Active>) -> rusqlite::Result<()> {
    store::set_setting(conn, SETTING, &a.map(|a| serde_json::to_string(a).unwrap_or_default()).unwrap_or_default())
}

fn new_run(conn: &Connection, who: &Who, plan_id: i64, key: &str, now_ms: i64) -> rusqlite::Result<Active> {
    ensure(conn)?;
    conn.execute(
        "INSERT INTO drill_runs (plan_id, key, game, track, layout, car, started_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![plan_id, key, who.game, who.track, who.layout, who.car, now_ms],
    )?;
    let a = Active { who: who.clone(), plan_id, key: key.to_string(), run_id: conn.last_insert_rowid(), started_ms: now_ms };
    set_active(conn, Some(&a))?;
    Ok(a)
}

fn end_run(conn: &Connection, run_id: i64, outcome: &str, now_ms: i64) -> rusqlite::Result<()> {
    ensure(conn)?;
    conn.execute("UPDATE drill_runs SET ended_ms = ?1, outcome = ?2 WHERE id = ?3 AND outcome IS NULL", params![now_ms, outcome, run_id])?;
    Ok(())
}

/// The run's laps, oldest first.
pub fn run_laps(conn: &Connection, run_id: i64) -> rusqlite::Result<Vec<LapScore>> {
    ensure(conn)?;
    let mut st = conn.prepare("SELECT lap_id, score, pass, note FROM drill_laps WHERE run_id = ?1 ORDER BY at_ms, lap_id")?;
    let rows = st.query_map([run_id], |r| Ok(LapScore { lap_id: r.get(0)?, score: r.get::<_, i64>(1)? as u8, pass: r.get::<_, i64>(2)? != 0, note: r.get(3)? }))?;
    rows.collect()
}

/// Keys of the plan's drills passed in a live run.
pub fn passed_keys(conn: &Connection, plan_id: i64) -> Vec<String> {
    if ensure(conn).is_err() {
        return Vec::new();
    }
    let q = || -> rusqlite::Result<Vec<String>> {
        let mut st = conn.prepare("SELECT DISTINCT key FROM drill_runs WHERE plan_id = ?1 AND outcome = 'passed'")?;
        let r = st.query_map([plan_id], |r| r.get(0))?.collect();
        r
    };
    q().unwrap_or_default()
}

/// One drill's live runs in a plan: (runs, the latest run's tally and outcome).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RunSummary {
    pub runs: u32,
    pub laps: u32,
    pub passed: u32,
    pub missed: u32,
    /// The latest run's outcome; None while it is being driven.
    pub outcome: Option<String>,
    pub ended_ms: Option<i64>,
}

pub fn run_summary(conn: &Connection, plan_id: i64, key: &str) -> Option<RunSummary> {
    ensure(conn).ok()?;
    let runs: u32 = conn.query_row("SELECT COUNT(*) FROM drill_runs WHERE plan_id = ?1 AND key = ?2", params![plan_id, key], |r| r.get(0)).ok()?;
    if runs == 0 {
        return None;
    }
    let (id, outcome, ended): (i64, Option<String>, Option<i64>) = conn
        .query_row("SELECT id, outcome, ended_ms FROM drill_runs WHERE plan_id = ?1 AND key = ?2 ORDER BY id DESC LIMIT 1", params![plan_id, key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .ok()?;
    let t = Tally::of(&run_laps(conn, id).ok()?);
    Some(RunSummary { runs, laps: t.laps, passed: t.passed, missed: t.missed, outcome, ended_ms: ended })
}

/// Live runs passed per week (Monday 00:00 UTC), for the progress chart.
pub fn passed_by_week(conn: &Connection, who: &Who) -> Vec<(i64, u32)> {
    if ensure(conn).is_err() {
        return Vec::new();
    }
    let q = || -> rusqlite::Result<Vec<i64>> {
        let mut st = conn.prepare("SELECT ended_ms FROM drill_runs WHERE outcome = 'passed' AND game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4")?;
        let r = st.query_map(params![who.game, who.track, who.layout, who.car], |r| r.get(0))?.collect();
        r
    };
    let mut out: Vec<(i64, u32)> = Vec::new();
    for ms in q().unwrap_or_default() {
        let w = training::week_of(ms);
        match out.iter_mut().find(|x| x.0 == w) {
            Some(x) => x.1 += 1,
            None => out.push((w, 1)),
        }
    }
    out.sort();
    out
}

// ------------------------------------------------------------------ the rules (pure)

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub laps: u32,
    pub passed: u32,
    pub missed: u32,
}

impl Tally {
    pub fn of(s: &[LapScore]) -> Tally {
        let passed = s.iter().filter(|s| s.pass).count() as u32;
        Tally { laps: s.len() as u32, passed, missed: s.len() as u32 - passed }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Going,
    Passed,
    /// Too many misses to reach `PASS_LAPS` within `DRILL_LAPS`: the count starts again.
    OutOfReach,
}

pub fn verdict(t: Tally) -> Verdict {
    if t.passed >= PASS_LAPS {
        Verdict::Passed
    } else if t.missed > DRILL_LAPS - PASS_LAPS {
        Verdict::OutOfReach
    } else {
        Verdict::Going
    }
}

/// "T5" in a caption is "turn five" on the radio.
pub fn spoken(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('T') {
        let digits: String = rest[i + 1..].chars().take_while(|c| c.is_ascii_digit()).collect();
        let word_start = i == 0 || !rest[..i].ends_with(|c: char| c.is_alphanumeric());
        if digits.is_empty() || !word_start {
            out.push_str(&rest[..=i]);
            rest = &rest[i + 1..];
            continue;
        }
        out.push_str(&rest[..i]);
        out.push_str(&format!("turn {}", words(digits.parse().unwrap_or(0))));
        rest = &rest[i + 1 + digits.len()..];
    }
    out.push_str(rest);
    out
}

fn metres_from_apex(m: f32) -> (String, String) {
    let r = m.round();
    if r >= 0.0 {
        (format!("{r:.0} m after the apex"), format!("{} metres after the apex", words(r as u32)))
    } else {
        (format!("{:.0} m before the apex", -r), format!("{} metres before the apex", words(-r as u32)))
    }
}

/// The target in a few words: (caption, speech).
pub fn target(d: &Drill) -> (String, String) {
    let cap = |s: f32| format!(" · under +{s:.2} s");
    match *d {
        Drill::BrakePoint { target_m, tol_m, max_loss_s, .. } => (
            format!("brake {target_m:.0} m ±{tol_m:.0}{}", cap(max_loss_s)),
            format!("Brake at {} metres.", words(target_m.round().max(0.0) as u32)),
        ),
        Drill::Trail { min_brake, max_loss_s, .. } => (
            format!("≥ {:.0} % brake at turn-in{}", min_brake * 100.0, cap(max_loss_s)),
            "Keep some brake on to turn-in.".into(),
        ),
        Drill::MinSpeed { target_kmh, max_loss_s, .. } => {
            let at_least = (target_kmh - 1.0).round().max(0.0);
            (format!("≥ {at_least:.0} km/h at the slowest point{}", cap(max_loss_s)), format!("At least {} at the apex.", words(at_least as u32)))
        }
        Drill::Throttle { target_m, max_loss_s, .. } => {
            let (c, s) = metres_from_apex(target_m + 5.0);
            (format!("full throttle by {c}{}", cap(max_loss_s)), format!("Full throttle by {s}."))
        }
        Drill::CornerTime { n, target_ms } => (format!("T{n} in {:.2} s", target_ms / 1000.0), format!("Through turn {} in {}.", words(n), say_gap(target_ms / 1000.0))),
        Drill::Consistency { target_ms, .. } => (format!("laps under {}", crate::engineer::fmt_lap(target_ms)), format!("Laps under {}.", say_lap(target_ms))),
    }
}

/// Why a lap missed, in words for the radio.
pub fn miss_why(d: &Drill, lap: &LapRead) -> String {
    if let Drill::Consistency { target_ms, .. } = *d {
        return if !lap.valid { "Lap invalid.".into() } else { format!("{} over.", cap1(&say_diff(lap.lap_ms - target_ms))) };
    }
    let Some(c) = d.corner().and_then(|n| lap.corners.iter().find(|c| c.n == n)) else { return String::new() };
    let slow = |ref_ms: f32| format!("{} lost through it.", cap1(&say_diff(((c.time_ms - ref_ms) as i32).max(0))));
    match *d {
        Drill::BrakePoint { target_m, tol_m, ref_ms, .. } => match c.brake_m {
            None => "No braking found for it.".into(),
            Some(b) if (b - target_m).abs() > tol_m => format!("Braked {} metres {}.", words((b - target_m).abs().round() as u32), if b > target_m { "early" } else { "late" }),
            _ => format!("On the point, but {}", slow(ref_ms).to_lowercase()),
        },
        Drill::Trail { min_brake, ref_ms, .. } => {
            if c.at_turn_in.unwrap_or(0.0) < min_brake { "Off the brake before turn-in.".into() } else { slow(ref_ms) }
        }
        Drill::MinSpeed { target_kmh, ref_ms, .. } => {
            let short = target_kmh - 1.0 - c.min_kmh;
            if short > 0.0 { format!("{} kilometres an hour short.", cap1(&words(short.ceil() as u32))) } else { slow(ref_ms) }
        }
        Drill::Throttle { target_m, max_coast_s, ref_ms, .. } => match c.full_m {
            None => "Never full throttle.".into(),
            Some(f) if f > target_m + 5.0 => format!("Full throttle {} metres late.", words((f - target_m - 5.0).ceil() as u32)),
            _ if c.coast_s > max_coast_s => "Too long off both pedals.".into(),
            _ => slow(ref_ms),
        },
        Drill::CornerTime { target_ms, .. } => format!("{} over.", cap1(&say_diff((c.time_ms - target_ms) as i32))),
        Drill::Consistency { .. } => String::new(),
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_lowercase().chain(c).collect())
}

fn cap1(s: &str) -> String {
    crate::engineer::capitalize(s)
}

fn say(text: String, speech: String) -> Say {
    Say { kind: KIND, high: true, level: Chattiness::Minimal, text, speech }
}

/// When a drill starts: what it is and its target.
pub fn start_call(d: &PlanDrill) -> Say {
    let (tc, ts) = target(&d.drill);
    say(
        format!("Drill: {} · {tc} · {} of {} laps", d.title, d.pass_laps, d.laps),
        format!("Drill: {}. {ts} {} passes in {} laps.", spoken(&d.title), cap1(&words(d.pass_laps)), words(d.laps)),
    )
}

/// After a scored lap. `next`: the plan's next drill once this one is passed
/// (None: the plan is done).
pub fn lap_call(d: &PlanDrill, s: &LapScore, lap: &LapRead, t: Tally, next: Option<&PlanDrill>) -> Say {
    let short = d.drill.corner().map_or_else(|| "Consistency".to_string(), |n| format!("T{n}"));
    let count = format!("{} of {}", cap1(&words(t.passed)), words(d.pass_laps));
    match verdict(t) {
        Verdict::Passed => {
            let head = format!("Drill passed: {} ({} of {})", d.title, t.passed, t.laps);
            let say_head = format!("Drill passed, {} of {}.", words(t.passed), words(t.laps));
            match next {
                Some(n) => {
                    let (tc, ts) = target(&n.drill);
                    say(format!("{head}. Next: {} · {tc}", n.title), format!("{say_head} Next, {}. {ts}", lower_first(&spoken(&n.title))))
                }
                None => say(format!("{head}. Every drill of the plan is passed this week."), format!("{say_head} That's the whole plan done this week.")),
            }
        }
        Verdict::OutOfReach => {
            let (tc, ts) = target(&d.drill);
            say(
                format!("Drill {short}: ✗ {} · {} missed, count starts again · {tc}", s.note, t.missed),
                format!("Missed. {} {} misses, starting the count again. {ts}", miss_why(&d.drill, lap), cap1(&words(t.missed))),
            )
        }
        Verdict::Going if s.pass => say(format!("Drill {short}: ✓ {} · {}/{}", s.note, t.passed, d.pass_laps), format!("Pass. {count}.")),
        Verdict::Going => say(format!("Drill {short}: ✗ {} · {}/{}", s.note, t.passed, d.pass_laps), format!("Missed. {} {count}.", miss_why(&d.drill, lap))),
    }
}

/// The drill to drive after `key` once it is passed: the next one of the plan
/// not passed yet, after it first, then from the top.
pub fn next_drill<'a>(plan: &'a Plan, key: &str, passed: &[String]) -> Option<&'a PlanDrill> {
    let i = plan.drills.iter().position(|d| d.key == key).unwrap_or(0);
    let n = plan.drills.len();
    (1..n).map(|k| &plan.drills[(i + k) % n]).find(|d| d.key != key && !passed.contains(&d.key))
}

// ------------------------------------------------------------------ calls and the log

#[derive(Clone, Debug, Serialize)]
pub struct Logged {
    pub at_ms: i64,
    pub text: String,
    pub speech: String,
}

#[derive(Default)]
struct Radio {
    calls: VecDeque<Say>,
    said: VecDeque<Logged>,
}

fn radio() -> &'static Mutex<Radio> {
    static R: OnceLock<Mutex<Radio>> = OnceLock::new();
    R.get_or_init(Mutex::default)
}

fn call(s: Say) {
    eprintln!("laptrace-server: drill: {} | {}", s.text, s.speech);
    let mut r = radio().lock().unwrap();
    r.said.push_back(Logged { at_ms: now_ms(), text: s.text.clone(), speech: s.speech.clone() });
    while r.said.len() > LOG_MAX {
        r.said.pop_front();
    }
    r.calls.retain(|c| c.kind != KIND); // a newer cue replaces one not said yet
    r.calls.push_back(s);
}

/// The engineer's loop (engineer.rs): the next drill cue to queue.
pub fn take_call() -> Option<Say> {
    radio().lock().unwrap().calls.pop_front()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

// ------------------------------------------------------------------ the lap writer's hook

/// main.rs, after a lap is stored: score it when it is the active drill's.
pub fn stored(conn: &Connection, ctx: &Context, lap_id: i64, source: &str, valid: bool, timed: bool) {
    if source != "player" || !timed {
        return;
    }
    if let Err(e) = on_lap(conn, ctx, lap_id, valid, now_ms()) {
        eprintln!("laptrace-server: drill: {e}");
    }
}

fn read_lap(conn: &Connection, ctx: &Context, lap_id: i64, valid: bool) -> Option<LapRead> {
    let (_, ms, blob) = store::lap_with_context(conn, lap_id).ok()??;
    let list = crate::corners::for_track(conn, &ctx.game, &ctx.track, &ctx.layout);
    let zones = Zones::new(&list.corners, ctx.track_length_m);
    Some(LapRead::of(&zones, lap_id, ms, valid, &crate::recorder::decode_columns(&blob)))
}

fn on_lap(conn: &Connection, ctx: &Context, lap_id: i64, valid: bool, now: i64) -> rusqlite::Result<()> {
    let Some(a) = active(conn) else { return Ok(()) };
    if a.who != Who::of_ctx(ctx) {
        return Ok(());
    }
    let Some(plan) = training::plan_by_id(conn, a.plan_id) else { return Ok(()) };
    let Some(pd) = plan.drills.iter().find(|d| d.key == a.key) else { return Ok(()) };
    if !valid && !matches!(pd.drill, Drill::Consistency { .. }) {
        return Ok(()); // a cut elsewhere: not this drill's business
    }
    let Some(lap) = read_lap(conn, ctx, lap_id, valid) else { return Ok(()) };
    let Some(score) = training::score_lap(&pd.drill, &lap) else { return Ok(()) };
    ensure(conn)?;
    conn.execute(
        "INSERT OR REPLACE INTO drill_laps (run_id, lap_id, at_ms, score, pass, note) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![a.run_id, lap_id, now, score.score as i64, score.pass as i64, score.note],
    )?;
    let t = Tally::of(&run_laps(conn, a.run_id)?);
    let mut next = None;
    match verdict(t) {
        Verdict::Going => {}
        Verdict::Passed => {
            end_run(conn, a.run_id, "passed", now)?;
            let passed = passed_keys(conn, plan.id);
            next = next_drill(&plan, &pd.key, &passed);
            match next {
                Some(n) => drop(new_run(conn, &a.who, plan.id, &n.key, now)?),
                None => set_active(conn, None)?,
            }
        }
        Verdict::OutOfReach => {
            end_run(conn, a.run_id, "missed", now)?;
            new_run(conn, &a.who, plan.id, &pd.key, now)?;
        }
    }
    call(lap_call(pd, &score, &lap, t, next));
    Ok(())
}

// ------------------------------------------------------------------ http

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/training/drill", get(get_http).put(put_http).delete(delete_http))
}

#[derive(Serialize)]
struct ActiveView {
    #[serde(flatten)]
    active: Active,
    title: String,
    how: String,
    target: String,
    drill: Drill,
    pass_laps: u32,
    drill_laps: u32,
    laps: u32,
    passed: u32,
    missed: u32,
    scores: Vec<LapScore>,
    /// The car and track being driven are the drill's (None: not known yet).
    here: Option<bool>,
}

#[derive(Serialize)]
struct View {
    active: Option<ActiveView>,
    said: Vec<Logged>,
}

fn view(conn: &Connection, live_combo: Option<String>) -> rusqlite::Result<View> {
    let said = radio().lock().unwrap().said.iter().rev().cloned().collect();
    let active = match active(conn) {
        Some(a) => match training::plan_by_id(conn, a.plan_id).and_then(|p| p.drills.into_iter().find(|d| d.key == a.key)) {
            Some(pd) => {
                let scores = run_laps(conn, a.run_id)?;
                let t = Tally::of(&scores);
                let combo = format!("{}|{}|{}|{}", a.who.game, a.who.track, a.who.layout, a.who.car);
                Some(ActiveView {
                    here: live_combo.map(|c| c == combo),
                    title: pd.title,
                    how: pd.how,
                    target: target(&pd.drill).0,
                    drill: pd.drill,
                    pass_laps: pd.pass_laps,
                    drill_laps: pd.laps,
                    laps: t.laps,
                    passed: t.passed,
                    missed: t.missed,
                    scores,
                    active: a,
                })
            }
            None => None,
        },
        None => None,
    };
    Ok(View { active, said })
}

fn db(e: rusqlite::Error) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn blocking<T: Send + 'static>(app: Shared, f: impl FnOnce(&Connection, Option<String>) -> Result<T, (StatusCode, String)> + Send + 'static) -> Result<Json<T>, (StatusCode, String)> {
    let live_combo = app.reference.lock().unwrap().as_ref().map(|r| r.0.clone());
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(db)?;
        f(&conn, live_combo).map(Json)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// GET /api/training/drill: the drill being driven, its laps, and the cues said.
async fn get_http(State(app): State<Shared>) -> Result<Json<View>, (StatusCode, String)> {
    blocking(app, |c, l| view(c, l).map_err(db)).await
}

#[derive(Deserialize)]
struct Pick {
    #[serde(flatten)]
    who: Who,
    key: String,
}

/// PUT /api/training/drill {game, track, layout, car, key}: drive this drill of the week's plan.
async fn put_http(State(app): State<Shared>, Json(p): Json<Pick>) -> Result<Json<View>, (StatusCode, String)> {
    blocking(app, move |c, l| {
        let now = now_ms();
        let plan = training::active_plan(c, &p.who, now).ok_or((StatusCode::NOT_FOUND, "no plan this week for that car and track: open Training first".into()))?;
        let pd = plan.drills.iter().find(|d| d.key == p.key).ok_or((StatusCode::NOT_FOUND, format!("no drill {} in this week's plan", p.key)))?;
        if let Some(a) = active(c) {
            if a.plan_id == plan.id && a.key == p.key {
                return view(c, l).map_err(db); // already on it
            }
            end_run(c, a.run_id, "stopped", now).map_err(db)?;
        }
        new_run(c, &p.who, plan.id, &p.key, now).map_err(db)?;
        call(start_call(pd));
        view(c, l).map_err(db)
    })
    .await
}

/// DELETE /api/training/drill: stop driving the drill.
async fn delete_http(State(app): State<Shared>) -> Result<Json<View>, (StatusCode, String)> {
    blocking(app, |c, l| {
        if let Some(a) = active(c) {
            end_run(c, a.run_id, "stopped", now_ms()).map_err(db)?;
            set_active(c, None).map_err(db)?;
        }
        view(c, l).map_err(db)
    })
    .await
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::training::CornerRead;

    fn pd(drill: Drill) -> PlanDrill {
        PlanDrill { key: drill.key(), skill: drill.skill(), title: drill.title(), how: drill.how(), why: String::new(), loss_s: 0.3, laps: DRILL_LAPS, pass_laps: PASS_LAPS, drill }
    }

    fn brake() -> Drill {
        Drill::BrakePoint { n: 1, target_m: 108.0, tol_m: 5.0, max_loss_s: 0.2, ref_ms: 8000.0 }
    }

    fn lap(brake_m: f32, time_ms: f32) -> LapRead {
        LapRead {
            lap_id: 7,
            lap_ms: 60_000,
            valid: true,
            corners: vec![CornerRead { n: 1, time_ms, brake_m: Some(brake_m), at_turn_in: Some(0.2), min_kmh: 70.0, full_m: Some(30.0), coast_s: 0.0 }],
        }
    }

    fn insert(conn: &Connection, ctx: &Context, ms: i32) -> i64 {
        use crate::recorder::{FinishedLap, LapKind, Sample};
        let lap = FinishedLap { lap_number: 1, lap_ms: ms, sector_ms: vec![], valid: true, kind: LapKind::Timed, invalid_reason: None, samples: vec![Sample::default(); 3], tyres: None, events: None, balance: None };
        store::insert(conn, ctx, &lap, &store::LapSetup::default(), &store::Owner::player()).unwrap()
    }

    fn scored(d: &Drill, l: &LapRead) -> LapScore {
        training::score_lap(d, l).unwrap()
    }

    #[test]
    fn turns_are_said_in_words() {
        assert_eq!(spoken("Brake point into T1"), "Brake point into turn one");
        assert_eq!(spoken("Time through T12 and T3"), "Time through turn twelve and turn three");
        assert_eq!(spoken("Trail-brake into T5"), "Trail-brake into turn five");
        assert_eq!(spoken("TT and AT5"), "TT and AT5");
    }

    #[test]
    fn a_run_passes_at_seven_and_restarts_past_three_misses() {
        assert_eq!(verdict(Tally { laps: 6, passed: 6, missed: 0 }), Verdict::Going);
        assert_eq!(verdict(Tally { laps: 9, passed: 7, missed: 2 }), Verdict::Passed);
        assert_eq!(verdict(Tally { laps: 6, passed: 3, missed: 3 }), Verdict::Going);
        assert_eq!(verdict(Tally { laps: 4, passed: 0, missed: 4 }), Verdict::OutOfReach);
    }

    #[test]
    fn cues_say_the_target_the_result_and_the_count() {
        let d = pd(brake());
        let s = start_call(&d);
        assert_eq!(s.text, "Drill: Brake point into T1 · brake 108 m ±5 · under +0.20 s · 7 of 10 laps");
        assert_eq!(s.speech, "Drill: Brake point into turn one. Brake at one hundred eight metres. Seven passes in ten laps.");
        assert_eq!(s.kind, KIND);
        assert_eq!(s.level, Chattiness::Minimal);

        let l = lap(104.0, 8100.0);
        let sc = scored(&d.drill, &l);
        assert!(sc.pass);
        let c = lap_call(&d, &sc, &l, Tally { laps: 3, passed: 3, missed: 0 }, None);
        assert_eq!(c.text, "Drill T1: ✓ brake 104 m, +0.10 s · 3/7");
        assert_eq!(c.speech, "Pass. Three of seven.");

        let l = lap(115.0, 8300.0);
        let sc = scored(&d.drill, &l);
        let c = lap_call(&d, &sc, &l, Tally { laps: 4, passed: 3, missed: 1 }, None);
        assert_eq!(c.speech, "Missed. Braked seven metres early. Three of seven.");
        // On the point but slow.
        let l = lap(106.0, 8400.0);
        assert_eq!(miss_why(&d.drill, &l), "On the point, but four tenths lost through it.");
    }

    #[test]
    fn a_passed_drill_names_the_next_one_and_a_lost_run_starts_again() {
        let d = pd(brake());
        let n = pd(Drill::CornerTime { n: 2, target_ms: 6840.0 });
        let l = lap(104.0, 8100.0);
        let sc = scored(&d.drill, &l);
        let c = lap_call(&d, &sc, &l, Tally { laps: 8, passed: 7, missed: 1 }, Some(&n));
        assert_eq!(c.text, "Drill passed: Brake point into T1 (7 of 8). Next: Time through T2 · T2 in 6.84 s");
        assert_eq!(c.speech, "Drill passed, seven of eight. Next, time through turn two. Through turn two in six point eight.");
        let c = lap_call(&d, &sc, &l, Tally { laps: 8, passed: 7, missed: 1 }, None);
        assert!(c.speech.ends_with("That's the whole plan done this week."), "{}", c.speech);
        let l = lap(125.0, 8100.0);
        let sc = scored(&d.drill, &l);
        let c = lap_call(&d, &sc, &l, Tally { laps: 5, passed: 1, missed: 4 }, None);
        assert_eq!(c.speech, "Missed. Braked seventeen metres early. Four misses, starting the count again. Brake at one hundred eight metres.");
    }

    #[test]
    fn misses_say_why_for_every_kind() {
        let l = lap(100.0, 8000.0);
        let trail = Drill::Trail { n: 1, min_brake: 0.3, max_loss_s: 0.1, ref_ms: 8000.0 };
        assert_eq!(miss_why(&trail, &l), "Off the brake before turn-in.");
        let min = Drill::MinSpeed { n: 1, target_kmh: 75.0, max_loss_s: 0.1, ref_ms: 8000.0 };
        assert_eq!(miss_why(&min, &l), "Four kilometres an hour short.");
        let thr = Drill::Throttle { n: 1, target_m: 10.0, max_coast_s: 0.5, max_loss_s: 0.1, ref_ms: 8000.0 };
        assert_eq!(miss_why(&thr, &l), "Full throttle fifteen metres late.");
        let ct = Drill::CornerTime { n: 1, target_ms: 7700.0 };
        assert_eq!(miss_why(&ct, &l), "Three tenths over.");
        let cons = Drill::Consistency { target_ms: 59_500, pct: 1.0 };
        assert_eq!(miss_why(&cons, &l), "Five tenths over.");
        let mut bad = l.clone();
        bad.valid = false;
        assert_eq!(miss_why(&cons, &bad), "Lap invalid.");
        assert_eq!(target(&thr).0, "full throttle by 15 m after the apex · under +0.10 s");
        assert_eq!(target(&cons).1, "Laps under fifty-nine point five.");
    }

    #[test]
    fn the_plan_moves_on_to_the_next_drill_not_passed() {
        let drills = vec![pd(brake()), pd(Drill::CornerTime { n: 2, target_ms: 1.0 }), pd(Drill::Consistency { target_ms: 1, pct: 1.0 })];
        let plan = Plan { id: 1, created_ms: 0, week_ms: 0, who: Who::default(), pb_ms: 0, laps_used: 0, drills };
        assert_eq!(next_drill(&plan, "brake_point-1", &["brake_point-1".into()]).map(|d| d.key.as_str()), Some("corner_time-2"));
        assert_eq!(next_drill(&plan, "corner_time-2", &["brake_point-1".into(), "corner_time-2".into()]).map(|d| d.key.as_str()), Some("consistency"));
        // From the last one, back to the top.
        assert_eq!(next_drill(&plan, "consistency", &["consistency".into()]).map(|d| d.key.as_str()), Some("brake_point-1"));
        let all: Vec<String> = plan.drills.iter().map(|d| d.key.clone()).collect();
        assert!(next_drill(&plan, "consistency", &all).is_none());
    }

    #[test]
    fn a_stored_lap_of_the_drill_is_scored_and_the_run_moves_on() {
        let conn = store::open(std::path::Path::new(":memory:")).unwrap();
        let who = Who { game: "ac".into(), track: "t".into(), layout: String::new(), car: "c".into() };
        let plan = Plan { id: 0, created_ms: 0, week_ms: 0, who: who.clone(), pb_ms: 60_000, laps_used: 9, drills: vec![pd(Drill::Consistency { target_ms: 60_600, pct: 1.0 }), pd(brake())] };
        let plan_id = training::save(&conn, &plan).unwrap();
        let a = new_run(&conn, &who, plan_id, "consistency", 1).unwrap();
        assert_eq!(active(&conn), Some(a.clone()));
        // Seven good laps (no corners on this track: a consistency run only needs the time).
        let ctx = Context { game: "ac".into(), track: "t".into(), layout: String::new(), car: "c".into(), driver: String::new(), track_length_m: 2000.0 };
        for i in 0..7 {
            let id = insert(&conn, &ctx, 60_300);
            on_lap(&conn, &ctx, id, true, 10 + i).unwrap();
        }
        // Passed: the brake point drill is next.
        let next = active(&conn).unwrap();
        assert_eq!(next.key, "brake_point-1");
        assert_eq!(passed_keys(&conn, plan_id), ["consistency"]);
        let r = run_summary(&conn, plan_id, "consistency").unwrap();
        assert_eq!((r.runs, r.passed, r.outcome.as_deref()), (1, 7, Some("passed")));
        assert!(radio().lock().unwrap().said.iter().any(|l| l.text.starts_with("Drill passed: Consistency run (7 of 7). Next: Brake point into T1")));
        // Another car's lap is not the drill's.
        let other = Context { car: "x".into(), ..ctx.clone() };
        let id = insert(&conn, &other, 60_300);
        on_lap(&conn, &other, id, true, 99).unwrap();
        assert!(run_laps(&conn, next.run_id).unwrap().is_empty());
        assert_eq!(passed_by_week(&conn, &who), [(training::week_of(16), 1)]);
    }
}
