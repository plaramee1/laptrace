//! Session goals (#70): a lap time ("1:52.5"), consistency ("5 laps within
//! 0.3 s") or a corner ("turn 7 under 0.1 s lost"), set from the pit wall for
//! the session in progress.
//!
//! - A session is what `sessions.rs` calls one: the same game/track/layout/car
//!   with no more than `SESSION_GAP_MS` between laps. Goals belong to it by
//!   their combo and the time they were set, and are kept in the `goals` table.
//! - Lap and consistency goals are scored from every recorded lap (main.rs,
//!   `on_lap`), corner goals from the engineer's corner losses at the line
//!   (`on_corners`), numbered the way the coach numbers its focus corner
//!   (`Practice::coach_numbers`), and matched across laps by apex position.
//! - The engineer gets one call per lap: "Two tenths off your goal." when it is
//!   close, "Goal done: one fifty-two point four." when it is met.

use crate::engineer::{capitalize, fmt_lap, say_diff, say_lap, words, Chattiness};
use crate::practice::{CornerLoss, Say};
use crate::sessions::SESSION_GAP_MS;
use crate::store::{self, Context};
use crate::Shared;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    /// A valid lap at or under `ms`.
    Lap { ms: i32 },
    /// `laps` valid laps in a row, slowest minus fastest at most `within_ms`.
    Consistency { laps: u32, within_ms: i32 },
    /// One lap losing at most `loss_ms` in turn `turn` (coach numbering).
    Corner { turn: u32, loss_ms: i32 },
}

impl Target {
    fn sane(self) -> Option<Self> {
        match self {
            Target::Lap { ms } if (10_000..3_600_000).contains(&ms) => Some(self),
            Target::Consistency { laps, within_ms } if (2..=50).contains(&laps) && (1..=10_000).contains(&within_ms) => Some(self),
            Target::Corner { turn, loss_ms } if (1..=60).contains(&turn) && (0..=5_000).contains(&loss_ms) => Some(self),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Goal {
    pub id: i64,
    pub combo: String,
    /// Unix ms when it was set.
    pub created_ms: i64,
    pub target: Target,
    /// Best so far: the fastest valid lap (ms), the most laps in a row within
    /// the spread, or the least time lost in the turn (ms).
    pub best: Option<i32>,
    /// The latest lap's figure (same units; consistency: laps in a row now).
    pub last: Option<i32>,
    /// When it was met (unix ms) and the figure that met it.
    pub met_ms: Option<i64>,
    pub met_value: Option<i32>,
    /// Apex position (0..1) of a corner goal's turn, fixed the first time it is seen.
    #[serde(skip)]
    pos: Option<f32>,
    /// Consistency goals: valid lap times of the streak in progress.
    #[serde(skip)]
    streak: Vec<i32>,
}

/// What the pit wall, the phone and the session page show.
#[derive(Clone, Debug, Serialize)]
pub struct GoalView {
    #[serde(flatten)]
    pub goal: Goal,
    pub label: String,
    pub progress: String,
    pub met: bool,
}

fn secs(ms: i32) -> String {
    format!("{:.2} s", ms as f32 / 1000.0)
}

/// "1:52.5": a lap time without trailing zeros.
pub fn short_lap(ms: i32) -> String {
    let s = fmt_lap(ms);
    let t = s.trim_end_matches('0');
    t.strip_suffix('.').unwrap_or(t).to_string()
}

impl Goal {
    pub fn new(id: i64, combo: &str, created_ms: i64, target: Target) -> Self {
        Goal { id, combo: combo.to_string(), created_ms, target, best: None, last: None, met_ms: None, met_value: None, pos: None, streak: Vec::new() }
    }

    pub fn label(&self) -> String {
        match self.target {
            Target::Lap { ms } => format!("Lap {}", short_lap(ms)),
            Target::Consistency { laps, within_ms } => format!("{laps} laps within {}", secs(within_ms)),
            Target::Corner { turn, loss_ms } => format!("Turn {turn} under {} lost", secs(loss_ms)),
        }
    }

    pub fn progress(&self) -> String {
        match (self.target, self.best) {
            (Target::Lap { .. }, Some(v)) if self.met_ms.is_some() => format!("done: {}", fmt_lap(self.met_value.unwrap_or(v))),
            (Target::Lap { ms }, Some(v)) => format!("best {} (+{:.3})", fmt_lap(v), (v - ms) as f32 / 1000.0),
            (Target::Lap { .. }, None) => "no valid lap yet".into(),
            (Target::Consistency { laps, .. }, _) if self.met_ms.is_some() => format!("done: {laps} in a row"),
            (Target::Consistency { laps, .. }, best) => {
                let now = self.last.unwrap_or(0);
                let best = best.unwrap_or(0);
                if best > now { format!("{now} / {laps} in a row (best {best})") } else { format!("{now} / {laps} in a row") }
            }
            (Target::Corner { .. }, Some(v)) if self.met_ms.is_some() => format!("done: {} lost", secs(self.met_value.unwrap_or(v))),
            (Target::Corner { .. }, Some(v)) => match self.last {
                Some(l) if l != v => format!("best {} lost · last {}", secs(v), secs(l)),
                _ => format!("best {} lost", secs(v)),
            },
            (Target::Corner { .. }, None) => "not timed yet".into(),
        }
    }

    pub fn view(&self) -> GoalView {
        GoalView { goal: self.clone(), label: self.label(), progress: self.progress(), met: self.met_ms.is_some() }
    }

    fn meet(&mut self, now_ms: i64, value: i32) -> bool {
        if self.met_ms.is_some() {
            return false;
        }
        self.met_ms = Some(now_ms);
        self.met_value = Some(value);
        true
    }
}

/// One thing to say about a goal after a lap.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    done: bool,
    text: String,
    speech: String,
}

/// Score a recorded lap against the lap and consistency goals. `counts` = a
/// valid timed lap; anything else (invalid, out lap) breaks a streak.
fn score_lap(g: &mut Goal, lap_ms: i32, counts: bool, now_ms: i64) -> Option<Line> {
    match g.target {
        Target::Lap { ms } => {
            if !counts {
                return None;
            }
            g.last = Some(lap_ms);
            g.best = Some(g.best.map_or(lap_ms, |b| b.min(lap_ms)));
            if lap_ms <= ms {
                return g.meet(now_ms, lap_ms).then(|| Line {
                    done: true,
                    text: format!("Goal done: {}", fmt_lap(lap_ms)),
                    speech: format!("Goal done: {}.", say_lap(lap_ms)),
                });
            }
            let off = lap_ms - ms;
            // At the line "when relevant": close enough to be worth hearing.
            (g.met_ms.is_none() && off <= 1_500).then(|| Line {
                done: false,
                text: format!("Goal {}: +{:.3}", short_lap(ms), off as f32 / 1000.0),
                speech: format!("{} off your goal.", capitalize(&say_diff(off))),
            })
        }
        Target::Consistency { laps, within_ms } => {
            if !counts {
                g.streak.clear();
                g.last = Some(0);
                return None;
            }
            g.streak.push(lap_ms);
            // Keep the longest run of latest laps that fits the spread.
            let mut k = 0;
            for n in 1..=g.streak.len() {
                let tail = &g.streak[g.streak.len() - n..];
                if tail.iter().max().unwrap() - tail.iter().min().unwrap() <= within_ms {
                    k = n;
                } else {
                    break;
                }
            }
            let drop = g.streak.len() - k;
            g.streak.drain(..drop);
            let k = k as u32;
            g.last = Some(k as i32);
            g.best = Some(g.best.map_or(k as i32, |b| b.max(k as i32)));
            if k >= laps {
                return g.meet(now_ms, k as i32).then(|| Line {
                    done: true,
                    text: format!("Goal done: {laps} laps within {}", secs(within_ms)),
                    speech: format!("Goal done: {} laps within {}.", words(laps), say_diff(within_ms)),
                });
            }
            // Worth saying once the run is close: the last two laps to go.
            (g.met_ms.is_none() && k >= 2 && laps - k <= 2).then(|| Line {
                done: false,
                text: format!("{k} of {laps} laps within {}", secs(within_ms)),
                speech: format!("{} of {} laps within {}.", capitalize(&words(k)), words(laps), say_diff(within_ms)),
            })
        }
        Target::Corner { .. } => None,
    }
}

/// Two apexes are the same corner this close (share of a lap; as practice.rs).
const SAME_CORNER: f32 = 0.035;

fn gap(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

/// Score a lap's corners (coach numbering) against a corner goal.
fn score_corners(g: &mut Goal, corners: &[CornerLoss], now_ms: i64) -> Option<Line> {
    let Target::Corner { turn, loss_ms } = g.target else { return None };
    let c = match g.pos {
        Some(p) => corners.iter().filter(|c| gap(c.pos, p) < SAME_CORNER).min_by(|a, b| gap(a.pos, p).total_cmp(&gap(b.pos, p))),
        None => corners.iter().find(|c| c.n == turn),
    }?;
    g.pos.get_or_insert(c.pos);
    let lost = ((c.total * 1000.0).round() as i32).max(0);
    g.last = Some(lost);
    g.best = Some(g.best.map_or(lost, |b| b.min(lost)));
    if lost <= loss_ms {
        return g.meet(now_ms, lost).then(|| Line {
            done: true,
            text: format!("Goal done: turn {turn}, {} lost", secs(lost)),
            speech: format!("Goal done: turn {} under {}.", words(turn), say_diff(loss_ms.max(100))),
        });
    }
    let over = lost - loss_ms;
    (g.met_ms.is_none() && over <= 300).then(|| Line {
        done: false,
        text: format!("Turn {turn}: +{} over goal", secs(over)),
        speech: format!("Turn {}, {} over your goal.", words(turn), say_diff(over)),
    })
}

/// What a lap said, waiting for both halves (recorder and engineer) or a timeout.
#[derive(Default)]
struct Pending {
    at_ms: i64,
    lap: bool,
    corners: bool,
    lines: Vec<Line>,
}

/// A pending call is sent this long after its first half even if the other never comes.
const PENDING_MS: i64 = 2_000;

/// The live session's goals.
#[derive(Default)]
pub struct Board {
    combo: Option<String>,
    /// Last lap or change (unix ms): a gap longer than a session's ends it.
    touched_ms: i64,
    goals: Vec<Goal>,
    pending: Option<Pending>,
}

impl Board {
    /// Make `combo` the live session: a new combo, or the same after a long
    /// break, starts over with whatever `load` finds (goals set in the last
    /// `SESSION_GAP_MS`, after a server restart).
    fn enter(&mut self, combo: &str, now_ms: i64, load: impl FnOnce() -> Vec<Goal>) {
        let stale = now_ms - self.touched_ms > SESSION_GAP_MS;
        if self.combo.as_deref() != Some(combo) || stale {
            self.combo = Some(combo.to_string());
            self.goals = load();
            self.pending = None;
        }
        self.touched_ms = now_ms;
    }

    fn part(&mut self, now_ms: i64) -> &mut Pending {
        self.pending.get_or_insert_with(|| Pending { at_ms: now_ms, ..Default::default() })
    }

    /// A recorded lap: returns the goals that changed.
    fn on_lap(&mut self, lap_ms: i32, counts: bool, now_ms: i64) -> Vec<Goal> {
        if self.pending.as_ref().is_some_and(|p| p.lap) {
            self.pending = None; // the previous lap's call never went out (engineer off)
        }
        let mut lines = Vec::new();
        let mut changed = Vec::new();
        for g in &mut self.goals {
            let before = (g.best, g.last, g.met_ms);
            lines.extend(score_lap(g, lap_ms, counts, now_ms));
            if (g.best, g.last, g.met_ms) != before {
                changed.push(g.clone());
            }
        }
        let p = self.part(now_ms);
        p.lap = true;
        p.lines.extend(lines);
        changed
    }

    /// The engineer's corners for the lap just finished.
    fn on_corners(&mut self, corners: &[CornerLoss], now_ms: i64) -> Vec<Goal> {
        if self.pending.as_ref().is_some_and(|p| p.corners) {
            self.pending = None;
        }
        let mut lines = Vec::new();
        let mut changed = Vec::new();
        for g in &mut self.goals {
            let before = (g.best, g.last, g.met_ms);
            lines.extend(score_corners(g, corners, now_ms));
            if (g.best, g.last, g.met_ms) != before {
                changed.push(g.clone());
            }
        }
        let p = self.part(now_ms);
        p.corners = true;
        p.lines.extend(lines);
        changed
    }

    /// The lap's goal call, once both halves are in (or one has waited long enough).
    fn take_call(&mut self, now_ms: i64) -> Option<Say> {
        let p = self.pending.as_ref()?;
        if !(p.lap && p.corners) && now_ms < p.at_ms + PENDING_MS {
            return None;
        }
        let mut lines = self.pending.take()?.lines;
        if lines.is_empty() {
            return None;
        }
        lines.sort_by_key(|l| !l.done);
        let done = lines.iter().any(|l| l.done);
        Some(Say {
            kind: "goal",
            high: done,
            level: if done { Chattiness::Minimal } else { Chattiness::Normal },
            text: lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" · "),
            speech: lines.iter().map(|l| l.speech.as_str()).collect::<Vec<_>>().join(" "),
        })
    }
}

// ------------------------------------------------------------------ storage

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS goals (
    id         INTEGER PRIMARY KEY,
    combo      TEXT    NOT NULL,           -- game|track|layout|car (store::Context::combo)
    created_ms INTEGER NOT NULL,
    touched_ms INTEGER NOT NULL,
    target     TEXT    NOT NULL,           -- JSON goals::Target
    best       INTEGER,
    last       INTEGER,
    met_ms     INTEGER,
    met_value  INTEGER,
    pos        REAL
);
CREATE INDEX IF NOT EXISTS goals_combo ON goals (combo, created_ms);
";

/// Called from `store::open`.
pub fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)
}

fn insert(conn: &Connection, combo: &str, now_ms: i64, t: Target) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO goals (combo, created_ms, touched_ms, target) VALUES (?1, ?2, ?2, ?3)",
        params![combo, now_ms, serde_json::to_string(&t).unwrap_or_default()],
    )?;
    Ok(conn.last_insert_rowid())
}

fn save(conn: &Connection, g: &Goal, now_ms: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE goals SET touched_ms = ?2, best = ?3, last = ?4, met_ms = ?5, met_value = ?6, pos = ?7 WHERE id = ?1",
        params![g.id, now_ms, g.best, g.last, g.met_ms, g.met_value, g.pos],
    )?;
    Ok(())
}

/// Goals of `combo` set between `from` and `to` (unix ms), oldest first.
fn load(conn: &Connection, combo: &str, from: i64, to: i64, touched_after: i64) -> rusqlite::Result<Vec<Goal>> {
    let mut stmt = conn.prepare(
        "SELECT id, created_ms, target, best, last, met_ms, met_value, pos FROM goals
          WHERE combo = ?1 AND created_ms BETWEEN ?2 AND ?3 AND touched_ms >= ?4 ORDER BY created_ms, id",
    )?;
    let rows = stmt.query_map(params![combo, from, to, touched_after], |r| {
        let target: String = r.get(2)?;
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, target, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get::<_, Option<f64>>(7)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, created, target, best, last, met_ms, met_value, pos) = row?;
        let Ok(t) = serde_json::from_str::<Target>(&target) else { continue };
        let mut g = Goal::new(id, combo, created, t);
        (g.best, g.last, g.met_ms, g.met_value, g.pos) = (best, last, met_ms, met_value, pos.map(|p| p as f32));
        out.push(g);
    }
    Ok(out)
}

fn load_live(db: &Path, combo: &str, now_ms: i64) -> Vec<Goal> {
    let r = store::open(db).and_then(|c| load(&c, combo, 0, i64::MAX, now_ms - SESSION_GAP_MS));
    r.unwrap_or_else(|e| {
        eprintln!("laptrace-server: reading goals failed: {e}");
        Vec::new()
    })
}

fn persist(db: &Path, goals: Vec<Goal>, now_ms: i64) {
    if goals.is_empty() {
        return;
    }
    let db = db.to_path_buf();
    // Off the telemetry path: the caller holds the live lock.
    std::thread::spawn(move || {
        let r = store::open(&db).and_then(|c| goals.iter().try_for_each(|g| save(&c, g, now_ms)));
        if let Err(e) = r {
            eprintln!("laptrace-server: saving goals failed: {e}");
        }
    });
}

// ------------------------------------------------------------------ live hooks

fn board() -> &'static Mutex<Board> {
    static B: OnceLock<Mutex<Board>> = OnceLock::new();
    B.get_or_init(Mutex::default)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// main.rs `record_frame`: a lap was recorded.
pub fn on_lap(db: &Path, ctx: &Context, lap: &crate::recorder::FinishedLap) {
    let now = now_ms();
    let counts = lap.valid && lap.kind == crate::recorder::LapKind::Timed;
    let changed = {
        let mut b = board().lock().unwrap();
        b.enter(&ctx.combo(), now, || load_live(db, &ctx.combo(), now));
        b.on_lap(lap.lap_ms, counts, now)
    };
    persist(db, changed, now);
}

/// engineer.rs: the corners of the lap just finished, numbered as the coach numbers them.
pub fn on_corners(db: &Path, corners: &[CornerLoss]) {
    let now = now_ms();
    let changed = board().lock().unwrap().on_corners(corners, now);
    persist(db, changed, now);
}

/// engineer.rs: what to say about the goals after a lap, when it is ready.
pub fn take_call() -> Option<Say> {
    board().lock().unwrap().take_call(now_ms())
}

/// The live combo (as record_frame builds it), when the game is sending one.
fn live_combo(app: &Shared) -> Option<String> {
    let l = app.live.lock().unwrap();
    let st = l.statics.as_ref().filter(|s| !s.car.is_empty())?;
    let ctx = Context {
        game: l.game.map(laptrace_proto::Game::name).unwrap_or("ac").to_string(),
        track: st.track.clone(),
        layout: st.track_config.clone(),
        car: st.car.clone(),
        driver: String::new(),
        track_length_m: 0.0,
    };
    Some(ctx.combo())
}

// ------------------------------------------------------------------ HTTP

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/goals", get(list_http).post(add_http))
        .route("/api/goals/{id}", delete(delete_http))
        .route("/api/sessions/{key}/goals", get(session_http))
}

#[derive(Serialize)]
struct LiveGoals {
    /// The session the goals are for (None before the game has sent a car).
    combo: Option<String>,
    goals: Vec<GoalView>,
}

fn live_goals(db: PathBuf, combo: Option<String>) -> LiveGoals {
    let mut b = board().lock().unwrap();
    if let Some(c) = &combo {
        let now = now_ms();
        if b.combo.as_deref() != Some(c.as_str()) || now - b.touched_ms > SESSION_GAP_MS {
            b.enter(c, now, || load_live(&db, c, now));
        }
    }
    LiveGoals { combo: b.combo.clone(), goals: b.goals.iter().map(Goal::view).collect() }
}

/// GET /api/goals: the live session's goals with their progress.
async fn list_http(State(app): State<Shared>) -> Result<Json<LiveGoals>, StatusCode> {
    let combo = live_combo(&app);
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || Json(live_goals(db, combo))).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// POST /api/goals {kind, ...}: a goal for the live session.
async fn add_http(State(app): State<Shared>, Json(t): Json<Target>) -> Result<Json<LiveGoals>, StatusCode> {
    let t = t.sane().ok_or(StatusCode::BAD_REQUEST)?;
    let combo = live_combo(&app).or_else(|| board().lock().unwrap().combo.clone()).ok_or(StatusCode::CONFLICT)?;
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let now = now_ms();
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let id = insert(&conn, &combo, now, t).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        {
            let mut b = board().lock().unwrap();
            b.enter(&combo, now, || load(&conn, &combo, 0, i64::MAX, now - SESSION_GAP_MS).unwrap_or_default());
            if !b.goals.iter().any(|g| g.id == id) {
                b.goals.push(Goal::new(id, &combo, now, t));
            }
        }
        Ok(Json(live_goals(db, Some(combo))))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// DELETE /api/goals/{id}: drop a goal (set by mistake).
async fn delete_http(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<LiveGoals>, StatusCode> {
    let combo = live_combo(&app);
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        conn.execute("DELETE FROM goals WHERE id = ?1", [id]).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        board().lock().unwrap().goals.retain(|g| g.id != id);
        Ok(Json(live_goals(db, combo)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// A stored session's goals, re-scored from its laps where the laps tell
/// (lap time, consistency); corner goals keep what was measured live.
pub fn session_goals(conn: &Connection, laps: &[&store::PlayerLap]) -> rusqlite::Result<Vec<GoalView>> {
    let (Some(first), Some(last)) = (laps.first(), laps.last()) else { return Ok(Vec::new()) };
    let combo = format!("{}|{}|{}|{}", first.game, first.track, first.layout, first.car);
    let start = first.recorded_at - first.lap_ms as i64;
    let mut goals = load(conn, &combo, start - SESSION_GAP_MS, last.recorded_at, 0)?;
    for g in &mut goals {
        if matches!(g.target, Target::Corner { .. }) {
            continue;
        }
        let stored = (g.met_ms, g.met_value);
        let mut fresh = Goal::new(g.id, &combo, g.created_ms, g.target);
        for l in laps.iter().filter(|l| l.recorded_at >= g.created_ms) {
            score_lap(&mut fresh, l.lap_ms, l.counts(), l.recorded_at);
        }
        if stored.0.is_some() {
            (fresh.met_ms, fresh.met_value) = stored;
        }
        *g = fresh;
    }
    Ok(goals.iter().map(Goal::view).collect())
}

/// GET /api/sessions/{key}/goals: the goals set in a session and whether they were met.
async fn session_http(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<Vec<GoalView>>, StatusCode> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps = store::player_laps(&conn).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let groups = crate::sessions::group_sessions(&laps, SESSION_GAP_MS);
        let s = groups.iter().find(|s| s[0].id == key).ok_or(StatusCode::NOT_FOUND)?;
        session_goals(&conn, s).map(Json).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMBO: &str = "ac|ks_vallelunga|club|ks_mazda_mx5_cup";

    fn board_with(targets: &[Target]) -> Board {
        let mut b = Board::default();
        let goals: Vec<Goal> = targets.iter().enumerate().map(|(i, t)| Goal::new(i as i64 + 1, COMBO, 0, *t)).collect();
        b.enter(COMBO, 1_000, move || goals);
        b
    }

    fn corner(n: u32, pos: f32, total: f32) -> CornerLoss {
        CornerLoss { n, pos, total, entry: total / 2.0, exit: total / 2.0 }
    }

    /// One lap through both halves, then the call.
    fn lap(b: &mut Board, ms: i32, counts: bool, corners: &[CornerLoss], t: i64) -> Option<Say> {
        b.on_lap(ms, counts, t);
        b.on_corners(corners, t + 500);
        b.take_call(t + 600)
    }

    #[test]
    fn labels() {
        assert_eq!(short_lap(112_500), "1:52.5");
        assert_eq!(short_lap(112_000), "1:52");
        assert_eq!(Goal::new(1, COMBO, 0, Target::Lap { ms: 112_500 }).label(), "Lap 1:52.5");
        assert_eq!(Goal::new(1, COMBO, 0, Target::Consistency { laps: 5, within_ms: 300 }).label(), "5 laps within 0.30 s");
        assert_eq!(Goal::new(1, COMBO, 0, Target::Corner { turn: 7, loss_ms: 100 }).label(), "Turn 7 under 0.10 s lost");
    }

    #[test]
    fn lap_goal_progress_then_done() {
        let mut b = board_with(&[Target::Lap { ms: 112_500 }]);
        assert_eq!(lap(&mut b, 118_000, true, &[], 10_000), None, "5.5 s off: not worth saying");
        let s = lap(&mut b, 112_700, true, &[], 20_000).unwrap();
        assert_eq!(s.speech, "Two tenths off your goal.");
        assert!(!s.high);
        assert_eq!(lap(&mut b, 112_000, false, &[], 30_000), None, "invalid laps do not count");
        let s = lap(&mut b, 112_412, true, &[], 40_000).unwrap();
        assert_eq!(s.speech, "Goal done: one fifty-two point four.");
        assert!(s.high);
        assert_eq!(b.goals[0].progress(), "done: 1:52.412");
        assert_eq!(lap(&mut b, 112_300, true, &[], 50_000), None, "said once");
    }

    #[test]
    fn consistency_counts_laps_in_a_row() {
        let mut b = board_with(&[Target::Consistency { laps: 3, within_ms: 300 }]);
        lap(&mut b, 100_000, true, &[], 1);
        let s = lap(&mut b, 100_200, true, &[], 2).unwrap();
        assert_eq!(s.speech, "Two of three laps within three tenths.");
        lap(&mut b, 101_000, true, &[], 3); // too slow: the streak restarts from the laps that fit
        assert_eq!(b.goals[0].last, Some(1));
        assert_eq!(b.goals[0].best, Some(2));
        lap(&mut b, 100_900, true, &[], 4);
        assert_eq!(lap(&mut b, 100_000, false, &[], 5), None, "an invalid lap breaks the run");
        assert_eq!(b.goals[0].last, Some(0));
        lap(&mut b, 100_500, true, &[], 6);
        lap(&mut b, 100_600, true, &[], 7);
        let s = lap(&mut b, 100_400, true, &[], 8).unwrap();
        assert_eq!(s.speech, "Goal done: three laps within three tenths.");
        assert_eq!(b.goals[0].progress(), "done: 3 in a row");
    }

    #[test]
    fn corner_goal_follows_the_apex() {
        let mut b = board_with(&[Target::Corner { turn: 2, loss_ms: 100 }]);
        let s = lap(&mut b, 100_000, true, &[corner(1, 0.10, 0.0), corner(2, 0.40, 0.25)], 1).unwrap();
        assert_eq!(s.speech, "Turn two, two tenths over your goal.");
        // The turn numbers shift (a kink caught on this lap): the apex still matches.
        let s = lap(&mut b, 100_000, true, &[corner(1, 0.05, 0.0), corner(2, 0.10, 0.0), corner(3, 0.41, 0.08)], 2).unwrap();
        assert_eq!(s.speech, "Goal done: turn two under a tenth.");
        assert_eq!(b.goals[0].met_value, Some(80));
    }

    #[test]
    fn one_call_per_lap_done_first() {
        let mut b = board_with(&[Target::Lap { ms: 100_000 }, Target::Corner { turn: 1, loss_ms: 50 }]);
        b.on_lap(99_800, true, 0);
        assert_eq!(b.take_call(100), None, "waits for the engineer's corners");
        b.on_corners(&[corner(1, 0.2, 0.1)], 400);
        let s = b.take_call(500).unwrap();
        assert_eq!(s.speech, "Goal done: one thirty-nine point eight. Turn one, a tenth over your goal.");
        assert_eq!(s.text, "Goal done: 1:39.800 · Turn 1: +0.05 s over goal");
    }

    #[test]
    fn engineer_off_sends_the_lap_half_after_a_wait() {
        let mut b = board_with(&[Target::Lap { ms: 100_000 }]);
        b.on_lap(100_100, true, 0);
        assert_eq!(b.take_call(1_000), None);
        assert_eq!(b.take_call(PENDING_MS).unwrap().speech, "A tenth off your goal.");
    }

    #[test]
    fn a_new_car_or_a_long_break_is_a_new_session() {
        let mut b = board_with(&[Target::Lap { ms: 100_000 }]);
        b.enter(COMBO, 1_000 + SESSION_GAP_MS - 1, Vec::new);
        assert_eq!(b.goals.len(), 1);
        b.enter("ac|ks_vallelunga|club|other", 1_000 + SESSION_GAP_MS, Vec::new);
        assert!(b.goals.is_empty());
    }

    #[test]
    fn storage_round_trip_and_session_rescore() {
        let dir = std::env::temp_dir().join(format!("laptrace-goals-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let conn = store::open(&dir.join("t.db")).unwrap();
        let id = insert(&conn, COMBO, 1_000, Target::Consistency { laps: 2, within_ms: 200 }).unwrap();
        let mut g = load(&conn, COMBO, 0, i64::MAX, 0).unwrap().remove(0);
        assert_eq!(g.id, id);
        g.best = Some(1);
        g.pos = Some(0.5);
        save(&conn, &g, 2_000).unwrap();
        let back = load(&conn, COMBO, 0, i64::MAX, 2_000).unwrap();
        assert_eq!((back[0].best, back[0].pos), (Some(1), Some(0.5)));
        assert!(load(&conn, COMBO, 0, i64::MAX, 2_001).unwrap().is_empty(), "not touched since");

        let pl = |id: i64, end: i64, ms: i32| store::PlayerLap {
            id,
            game: "ac".into(),
            track: "ks_vallelunga".into(),
            layout: "club".into(),
            car: "ks_mazda_mx5_cup".into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid: true,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 0.0,
            recorded_at: end,
            setup: None,
            incar: None,
            tyres: None,
        };
        let laps = [pl(1, 100_000, 99_000), pl(2, 200_000, 99_100), pl(3, 300_000, 99_150)];
        let refs: Vec<&store::PlayerLap> = laps.iter().collect();
        let v = session_goals(&conn, &refs).unwrap();
        assert_eq!(v.len(), 1);
        assert!(v[0].met, "{v:?}");
        assert_eq!(v[0].progress, "done: 2 in a row");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
