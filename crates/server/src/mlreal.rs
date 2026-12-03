//! The RL driver learning from its own laps in the game (#98).
//!
//! `ml/laptrace_ml/realtrain.py` drives runs with drive.py's Session, trains a
//! new policy between them, and keeps the one that drove best. This module is
//! its server half:
//!
//! * **Laps the RL driver drove are not the player's.** drive.py's heartbeat
//!   (mldrive.rs) says when it is driving; a lap during which it drove at all
//!   (up to `MARGIN` after its last driving heartbeat, which covers the brake
//!   hold of a stop) is stored with `source = 'ghost'`, tag `rl-real`, driver
//!   "RL driver", and a `ghosts` row naming the policy version. Every PB,
//!   reference, ideal, sim, progress and session query reads `source =
//!   'player'` only (ghost.rs holds that), and the lap does not feed goals.
//! * **The page's panel.** realtrain posts its state (runs, policy versions
//!   with their real lap times, the last stop) to `POST /api/mlreal/status`;
//!   `GET /api/mlreal` returns it with the RL laps the server recorded, and
//!   the "keep training" toggle (`POST /api/mlreal/keep`, kept in settings).
//!
//! Nothing here touches the game, an input device, or drives anything.

use crate::recorder::FinishedLap;
use crate::store::{self, Context, Owner};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// `laps.tag` of a lap the RL driver drove in the game.
pub const TAG: &str = "rl-real";
/// After the last driving heartbeat: the 1 s brake hold of a stop, and heartbeat spacing.
const MARGIN: Duration = Duration::from_secs(3);
/// realtrain's status counts as current this long.
const STATUS_FRESH: Duration = Duration::from_secs(10);
const KEEP_KEY: &str = "mlreal_keep_training";

#[derive(Default)]
struct State_ {
    last_driving: Option<Instant>,
    status: Option<(serde_json::Value, Instant)>,
    /// Laps finished while (or just after) the RL driver drove: (combo, lap_number, lap_ms, version).
    marked: Vec<(String, i32, i32, Option<String>)>,
}

fn state() -> &'static Mutex<State_> {
    static S: OnceLock<Mutex<State_>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State_::default()))
}

/// Did the RL driver drive during a lap of `lap_ms` that ended `now`?
pub fn drove_during(last_driving: Option<Instant>, now: Instant, lap_ms: i32) -> bool {
    last_driving.is_some_and(|t| now.saturating_duration_since(t) <= Duration::from_millis(lap_ms.max(0) as u64) + MARGIN)
}

/// mldrive.rs: every driver heartbeat.
pub fn on_driver(s: &crate::mldrive::DriverStatus) {
    if s.state == "driving" {
        state().lock().unwrap().last_driving = Some(Instant::now());
    }
}

/// main.rs record_frame, as a lap finishes: true when the RL driver drove any
/// of it (then the writer stores it as an RL lap and goals skip it).
pub fn mark(ctx: &Context, lap: &FinishedLap) -> bool {
    mark_at(&mut state().lock().unwrap(), Instant::now(), ctx, lap)
}

fn mark_at(s: &mut State_, now: Instant, ctx: &Context, lap: &FinishedLap) -> bool {
    if !drove_during(s.last_driving, now, lap.lap_ms) {
        return false;
    }
    let version = s
        .status
        .as_ref()
        .filter(|(_, at)| now.duration_since(*at) < STATUS_FRESH)
        .and_then(|(v, _)| v.get("driving").and_then(|d| d.as_str()).map(str::to_string));
    s.marked.push((ctx.combo(), lap.lap_number, lap.lap_ms, version));
    if s.marked.len() > 50 {
        s.marked.remove(0);
    }
    true
}

/// What the writer stores a finished lap as: the player's, or the RL driver's
/// (driver renamed, `source = 'ghost'`) with the policy version that drove it.
pub struct LapOwner {
    pub ctx: Context,
    pub owner: Owner,
    /// Some(version, if known) for an RL lap.
    pub rl: Option<Option<String>>,
}

/// main.rs writer: claim a lap `mark` flagged.
pub fn owner_for(ctx: Context, lap: &FinishedLap) -> LapOwner {
    owner_from(&mut state().lock().unwrap(), ctx, lap)
}

fn owner_from(s: &mut State_, mut ctx: Context, lap: &FinishedLap) -> LapOwner {
    let combo = ctx.combo();
    match s.marked.iter().position(|(c, n, ms, _)| *c == combo && *n == lap.lap_number && *ms == lap.lap_ms) {
        Some(i) => {
            let (_, _, _, version) = s.marked.remove(i);
            ctx.driver = crate::ghost::LABEL.to_string();
            LapOwner { ctx, owner: Owner { source: crate::ghost::SOURCE, tag: Some(TAG.into()) }, rl: Some(version) }
        }
        None => LapOwner { ctx, owner: Owner::player(), rl: None },
    }
}

/// main.rs writer, after the insert: the `ghosts` row naming the policy.
pub fn stored(conn: &Connection, lap_id: i64, o: &LapOwner) {
    let Some(version) = &o.rl else { return };
    let label = match version {
        Some(v) => format!("{} {v}", crate::ghost::LABEL),
        None => crate::ghost::LABEL.to_string(),
    };
    let model = serde_json::json!({ "real": true, "version": version }).to_string();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    if let Err(e) = conn.execute(
        "INSERT OR IGNORE INTO ghosts (lap_id, label, dnf, off_at_m, model, imported_at) VALUES (?1, ?2, 0, NULL, ?3, ?4)",
        params![lap_id, label, model, now],
    ) {
        eprintln!("laptrace-server: RL lap #{lap_id}: {e}");
    }
}

/// An RL lap the server recorded.
#[derive(Debug, Serialize, PartialEq)]
pub struct RlLap {
    pub id: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub lap_ms: i32,
    pub valid: bool,
    pub kind: String,
    pub recorded_at: i64,
    pub version: Option<String>,
}

pub fn rl_laps(conn: &Connection, limit: i64) -> rusqlite::Result<Vec<RlLap>> {
    let mut stmt = conn.prepare(
        "SELECT l.id, l.game, l.track, l.layout, l.car, l.lap_ms, l.valid, l.kind, l.recorded_at, g.model
           FROM laps l LEFT JOIN ghosts g ON g.lap_id = l.id
          WHERE l.source = ?1 AND l.tag = ?2 ORDER BY l.id DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![crate::ghost::SOURCE, TAG, limit], |r| {
        let model: Option<String> = r.get(9)?;
        let version = model
            .and_then(|m| serde_json::from_str::<serde_json::Value>(&m).ok())
            .and_then(|m| m.get("version").and_then(|v| v.as_str()).map(str::to_string));
        Ok(RlLap {
            id: r.get(0)?,
            game: r.get(1)?,
            track: r.get(2)?,
            layout: r.get(3)?,
            car: r.get(4)?,
            lap_ms: r.get(5)?,
            valid: r.get(6)?,
            kind: r.get(7)?,
            recorded_at: r.get(8)?,
            version,
        })
    })?;
    rows.collect()
}

pub fn keep_training(conn: &Connection) -> bool {
    store::setting(conn, KEEP_KEY).map(|v| v != "0").unwrap_or(true)
}

#[derive(Serialize)]
pub struct View {
    /// realtrain's last report (see realtrain.Book.panel), or null.
    pub status: Option<serde_json::Value>,
    pub status_age_ms: Option<u128>,
    pub keep_training: bool,
    pub laps: Vec<RlLap>,
}

fn view(conn: &Connection) -> rusqlite::Result<View> {
    let s = state().lock().unwrap();
    let now = Instant::now();
    Ok(View {
        status: s.status.as_ref().map(|(v, _)| v.clone()),
        status_age_ms: s.status.as_ref().map(|(_, at)| now.duration_since(*at).as_millis()),
        keep_training: keep_training(conn),
        laps: rl_laps(conn, 50)?,
    })
}

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/mlreal", get(view_http))
        .route("/api/mlreal/status", post(status_http))
        .route("/api/mlreal/keep", post(keep_http))
}

async fn with_db<T: Send + 'static>(app: &crate::Shared, f: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static) -> Result<T, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        f(&conn).map_err(|e| {
            eprintln!("laptrace-server: mlreal: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

async fn view_http(State(app): State<crate::Shared>) -> Result<Json<View>, StatusCode> {
    with_db(&app, view).await.map(Json)
}

async fn status_http(Json(v): Json<serde_json::Value>) -> StatusCode {
    if !v.is_object() {
        return StatusCode::BAD_REQUEST;
    }
    state().lock().unwrap().status = Some((v, Instant::now()));
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct KeepBody {
    on: bool,
}

async fn keep_http(State(app): State<crate::Shared>, Json(b): Json<KeepBody>) -> Result<Json<View>, StatusCode> {
    with_db(&app, move |conn| {
        store::set_setting(conn, KEEP_KEY, if b.on { "1" } else { "0" })?;
        view(conn)
    })
    .await
    .map(Json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{LapKind, Sample};
    use std::path::Path;

    fn ctx() -> Context {
        Context { game: "ac".into(), track: "rt_lime_rock_park".into(), layout: "no_chicane".into(), car: "ks_mazda_mx5_cup".into(), driver: "Charlie".into(), track_length_m: 2400.0 }
    }

    fn lap(n: i32, ms: i32) -> FinishedLap {
        let k = 200;
        let samples = (0..k)
            .map(|i| {
                let f = i as f32 / k as f32;
                Sample { t_ms: f * ms as f32, pos: f, speed_kmh: 120.0, x: (f * 6.283).cos() * 380.0, z: (f * 6.283).sin() * 380.0, ..Default::default() }
            })
            .collect();
        FinishedLap { lap_number: n, lap_ms: ms, sector_ms: vec![], valid: true, kind: LapKind::Timed, invalid_reason: None, samples, tyres: None, events: None, balance: None }
    }

    /// The writer's path: owner_for -> insert -> stored.
    fn write(conn: &Connection, s: &mut State_, l: &FinishedLap) -> i64 {
        let o = owner_from(s, ctx(), l);
        let id = store::insert(conn, &o.ctx, l, &store::LapSetup::default(), &o.owner).unwrap();
        stored(conn, id, &o);
        id
    }

    #[test]
    fn a_lap_is_the_rl_drivers_if_it_drove_any_of_it() {
        let t0 = Instant::now();
        let ms = 60_000;
        assert!(!drove_during(None, t0, ms));
        // drove until 10 s before the line: it drove part of this lap
        assert!(drove_during(Some(t0), t0 + Duration::from_secs(10), ms));
        // the brake hold after a stop at the very start of the lap still counts
        assert!(drove_during(Some(t0), t0 + Duration::from_millis(ms as u64) + Duration::from_secs(2), ms));
        // a whole lap of the player's after it stopped does not
        assert!(!drove_during(Some(t0), t0 + Duration::from_millis(ms as u64) + Duration::from_secs(4), ms));
    }

    #[test]
    fn rl_laps_never_count_as_the_players() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let mut s = State_::default();
        let t0 = Instant::now();
        // The player's own lap first: nothing marked.
        let mine = write(&conn, &mut s, &lap(2, 62_000));
        // The RL driver drives, realtrain says v3 is driving; it finishes a faster lap.
        s.last_driving = Some(t0);
        s.status = Some((serde_json::json!({ "driving": "v3" }), t0));
        let fast = lap(3, 58_000);
        assert!(mark_at(&mut s, t0 + Duration::from_secs(1), &ctx(), &fast));
        let rl = write(&conn, &mut s, &fast);
        assert!(s.marked.is_empty(), "the mark is used once");
        // The player drives on a minute later: their lap again.
        assert!(!mark_at(&mut s, t0 + Duration::from_secs(70), &ctx(), &lap(4, 61_000)));
        let mine2 = write(&conn, &mut s, &lap(4, 61_000));

        let rows = store::list(&conn, 10).unwrap();
        let r = rows.iter().find(|r| r.id == rl).unwrap();
        assert_eq!((r.source.as_str(), r.tag.as_deref(), r.driver.as_str()), ("ghost", Some(TAG), crate::ghost::LABEL));
        assert!(!r.personal_best);
        assert!(rows.iter().find(|r| r.id == mine2).unwrap().personal_best);
        assert_eq!(store::best_lap(&conn, &ctx()).unwrap().unwrap().0, mine2);
        let valid: Vec<i64> = store::valid_laps(&conn, &ctx()).unwrap().iter().map(|l| l.0).collect();
        assert!(valid.contains(&mine) && valid.contains(&mine2) && !valid.contains(&rl));
        assert!(store::player_laps(&conn).unwrap().iter().all(|l| l.id != rl));
        assert_eq!(store::fastest_other(&conn, &ctx()).unwrap(), None);
        // The panel's list names the version.
        let laps = rl_laps(&conn, 10).unwrap();
        assert_eq!(laps.len(), 1);
        assert_eq!((laps[0].id, laps[0].lap_ms, laps[0].version.as_deref()), (rl, 58_000, Some("v3")));
        let label: String = conn.query_row("SELECT label FROM ghosts WHERE lap_id = ?1", [rl], |r| r.get(0)).unwrap();
        assert_eq!(label, "RL driver v3");
    }

    #[test]
    fn a_mark_only_claims_its_own_lap() {
        let mut s = State_::default();
        let t0 = Instant::now();
        s.last_driving = Some(t0);
        assert!(mark_at(&mut s, t0, &ctx(), &lap(5, 59_000)));
        // another lap of the same combo (an AI's would not come here, but a different lap number)
        let o = owner_from(&mut s, ctx(), &lap(6, 59_000));
        assert!(o.rl.is_none());
        assert_eq!(o.owner.source, "player");
        let o = owner_from(&mut s, ctx(), &lap(5, 59_000));
        assert_eq!(o.rl, Some(None));
        assert_eq!(o.ctx.driver, crate::ghost::LABEL);
    }

    #[test]
    fn keep_training_defaults_on_and_is_kept() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        assert!(keep_training(&conn));
        store::set_setting(&conn, KEEP_KEY, "0").unwrap();
        assert!(!keep_training(&conn));
    }
}
