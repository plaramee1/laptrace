//! RL driver run logs and calibrations (#98).
//!
//! * **Run logs.** Every Preview, drive and calibration the page starts writes
//!   one JSON line per frame (`ml/laptrace_ml/calib.py` RunLog) to
//!   `<data dir>/mldrive-runs/<UTC stamp>-<mode>.jsonl`, the data dir being the
//!   database's folder. mlproc.rs adds `--run-log <path>` through
//!   [`log_args`], which also keeps the newest [`KEEP`] files. The page lists
//!   them (`GET /api/mldrive/runs`) and charts one (`GET /api/mldrive/runs/{id}`):
//!   offset vs distance against the edges, commanded vs game input, speed vs
//!   the combo's phase-3 ghost lap at the same place.
//! * **Calibrations.** A run's end line holds drive.py's fit of how the game
//!   answers the pad (gain, dead zone, lag, curve, per axis). "Use this
//!   calibration" (`POST /api/mldrive/calib`) stores its good axes per game+car
//!   in the settings table; drive.py fetches it (`GET /api/mldrive/calib`) and
//!   applies the inverse. `DELETE` goes back to none.
//! * **Calibrate** (`POST /api/mldrive/calibrate`) runs `drive calibrate`,
//!   which sweeps each axis with the car stopped in the pits. It is refused
//!   here unless the game is live with the car stationary in the pits, and
//!   drive.py checks again and stops the moment that is no longer true.
//!
//! Nothing here touches the game or an input device.

use crate::mlproc;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Run logs kept.
pub const KEEP: usize = 50;
pub const DIR: &str = "mldrive-runs";
const CALIB_KEY: &str = "mldrive_calib/";
/// Points sent for a run's charts.
const MAX_POINTS: usize = 6000;
/// A ghost sample farther than this from the car is not "the same place".
const GHOST_NEAR_M: f32 = 15.0;
/// Stationary, for Calibrate.
const STILL_KMH: f32 = 1.0;
/// Column keys of a frame line, in the order sent.
pub const KEYS: [&str; 19] = ["t", "st", "off", "wl", "wr", "x", "z", "v", "cs", "cg", "cb", "ps", "pg", "pb", "gs", "gg", "gb", "e", "dist"];

pub fn runs_dir(db: &Path) -> PathBuf {
    db.parent().unwrap_or(Path::new(".")).join(DIR)
}

/// UTC `YYYYMMDDTHHMMSS-mmm` (file names sort by time).
pub fn stamp(t: SystemTime) -> String {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}-{:03}", rem / 3600, rem % 3600 / 60, rem % 60, d.subsec_millis())
}

/// A run id is a file stem we made: no path tricks.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() < 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn log_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Keep the newest `keep` logs.
pub fn prune(dir: &Path, keep: usize) {
    let files = log_files(dir);
    let n = files.len().saturating_sub(keep);
    for p in &files[..n] {
        let _ = std::fs::remove_file(p);
    }
}

/// mlproc.rs hook: `--run-log <path>` for a new run of `mode` (none without a database path).
pub fn log_args(db: Option<&Path>, mode: &str) -> Vec<String> {
    let Some(db) = db else { return Vec::new() };
    let dir = runs_dir(db);
    if std::fs::create_dir_all(&dir).is_err() {
        return Vec::new();
    }
    prune(&dir, KEEP - 1);
    let path = dir.join(format!("{}-{mode}.jsonl", stamp(SystemTime::now())));
    vec!["--run-log".into(), path.display().to_string()]
}

// ---------------------------------------------------------------- reading logs

#[derive(Debug, Serialize, Clone, Default)]
pub struct Summary {
    pub id: String,
    pub mode: String,
    /// Unix seconds.
    pub started: Option<f64>,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub combo: Option<String>,
    pub model: Option<String>,
    /// The calibration the run drove with, if any.
    pub calib: Option<Value>,
    /// Has its end line (else still running, or it died).
    pub ended: bool,
    pub reason: Option<String>,
    pub frames: Option<u64>,
    pub seconds: Option<f64>,
    pub fit: Option<Value>,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn summary_from(id: &str, header: &Value, end: Option<&Value>, last_t: Option<f64>) -> Summary {
    let nonnull = |v: Option<&Value>| v.filter(|x| !x.is_null()).cloned();
    Summary {
        id: id.to_string(),
        mode: s(header, "mode"),
        started: header.get("started").and_then(Value::as_f64),
        game: s(header, "game"),
        track: s(header, "track"),
        layout: s(header, "layout"),
        car: s(header, "car"),
        combo: header.get("combo").and_then(Value::as_str).map(str::to_string),
        model: header.get("model").and_then(Value::as_str).map(str::to_string),
        calib: nonnull(header.get("calib")),
        ended: end.is_some(),
        reason: end.and_then(|e| e.get("reason")).and_then(Value::as_str).map(str::to_string),
        frames: end.and_then(|e| e.get("frames")).and_then(Value::as_u64),
        seconds: end.and_then(|e| e.get("seconds")).and_then(Value::as_f64).or(last_t),
        fit: nonnull(end.and_then(|e| e.get("fit"))).filter(|f| f.as_object().is_some_and(|o| !o.is_empty())),
    }
}

/// The header, end line and last frame time from the file's ends, without reading it all.
pub fn summarize(path: &Path) -> Option<Summary> {
    let id = path.file_stem()?.to_str()?.to_string();
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = Vec::new();
    (&mut f).take(64 * 1024).read_to_end(&mut head).ok()?;
    let first = head.split(|&b| b == b'\n').next()?;
    let header: Value = serde_json::from_slice(first).ok()?;
    if header.get("kind").and_then(Value::as_str) != Some("header") {
        return None;
    }
    let len = f.metadata().ok()?.len();
    let from = len.saturating_sub(256 * 1024);
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut tail = Vec::new();
    f.read_to_end(&mut tail).ok()?;
    let (mut end, mut last_t) = (None, None);
    for line in tail.split(|&b| b == b'\n').rev() {
        let Ok(v) = serde_json::from_slice::<Value>(line) else { continue };
        match v.get("kind").and_then(Value::as_str) {
            Some("end") if end.is_none() && last_t.is_none() => end = Some(v),
            Some(_) => {}
            None => {
                last_t = v.get("t").and_then(Value::as_f64);
                break;
            }
        }
    }
    Some(summary_from(&id, &header, end.as_ref(), last_t))
}

/// Every run, newest first.
pub fn list(dir: &Path) -> Vec<Summary> {
    let mut v: Vec<Summary> = log_files(dir).iter().rev().filter_map(|p| summarize(p)).collect();
    v.truncate(KEEP);
    v
}

/// The combo's ghost lap the speed chart compares with.
#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct GhostRef {
    pub lap_id: i64,
    pub label: String,
    pub lap_ms: i32,
    pub dnf: bool,
}

#[derive(Debug, Serialize)]
pub struct Detail {
    #[serde(flatten)]
    pub summary: Summary,
    pub line_m: Option<f64>,
    /// Every Nth frame was kept (charts).
    pub stride: usize,
    /// Columns by `KEYS`; `dist` is the line's station unwrapped across the start line.
    pub cols: std::collections::BTreeMap<String, Vec<Option<f64>>>,
    /// Phase per frame (calibration: steer/gas/brake), when any.
    pub phase: Vec<Option<String>>,
    pub ghost: Option<GhostRef>,
    /// The ghost's speed where the car was, per frame.
    pub ghost_v: Vec<Option<f32>>,
}

/// Station -> distance: unwrapped across the line's end (`line_m`), from the first frame.
pub fn unwrap_station(st: &[Option<f64>], line_m: Option<f64>) -> Vec<Option<f64>> {
    let l = line_m.filter(|l| *l > 0.0);
    let mut out = Vec::with_capacity(st.len());
    let (mut prev, mut add) = (None::<f64>, 0.0);
    for s in st {
        let Some(s) = *s else {
            out.push(None);
            continue;
        };
        if let (Some(p), Some(l)) = (prev, l) {
            if s - p < -l / 2.0 {
                add += l;
            } else if s - p > l / 2.0 {
                add -= l;
            }
        }
        prev = Some(s);
        out.push(Some(s + add));
    }
    out
}

pub fn read_detail(path: &Path) -> Option<Detail> {
    let id = path.file_stem()?.to_str()?.to_string();
    let text = std::fs::read_to_string(path).ok()?;
    let (mut header, mut end, mut frames) = (None, None, Vec::new());
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        match v.get("kind").and_then(Value::as_str) {
            Some("header") => header = Some(v),
            Some("end") => end = Some(v),
            Some(_) => {}
            None => frames.push(v),
        }
    }
    let header = header?;
    let line_m = header.get("line_m").and_then(Value::as_f64);
    let stride = frames.len().div_ceil(MAX_POINTS).max(1);
    let kept: Vec<&Value> = frames.iter().step_by(stride).collect();
    let mut cols = std::collections::BTreeMap::new();
    for k in KEYS.iter().filter(|k| **k != "dist") {
        cols.insert(k.to_string(), kept.iter().map(|f| f.get(*k).and_then(Value::as_f64)).collect::<Vec<_>>());
    }
    let dist = unwrap_station(&cols["st"], line_m);
    cols.insert("dist".into(), dist);
    let phase = kept.iter().map(|f| f.get("ph").and_then(Value::as_str).map(str::to_string)).collect();
    let last_t = frames.last().and_then(|f| f.get("t")).and_then(Value::as_f64);
    let n = cols["t"].len();
    Some(Detail { summary: summary_from(&id, &header, end.as_ref(), last_t), line_m, stride, cols, phase, ghost: None, ghost_v: vec![None; n] })
}

/// The combo's simulator ghost (not an RL lap from the game): finished before
/// DNF, then fastest.
pub fn find_ghost(conn: &Connection, game: &str, track: &str, layout: &str, car: &str) -> rusqlite::Result<Option<(GhostRef, Vec<u8>)>> {
    conn.query_row(
        "SELECT l.id, g.label, l.lap_ms, g.dnf, l.samples FROM laps l JOIN ghosts g ON g.lap_id = l.id
          WHERE l.source = 'ghost' AND COALESCE(l.tag, '') != ?5
            AND l.game = ?1 AND l.track = ?2 AND l.layout = ?3 AND l.car = ?4
          ORDER BY g.dnf, l.lap_ms, l.id LIMIT 1",
        params![game, track, layout, car, crate::mlreal::TAG],
        |r| Ok((GhostRef { lap_id: r.get(0)?, label: r.get(1)?, lap_ms: r.get(2)?, dnf: r.get::<_, i64>(3)? != 0 }, r.get(4)?)),
    )
    .optional()
}

/// The ghost's speed nearest to each (x, z): a search around the last match,
/// the whole lap when lost. None farther than `GHOST_NEAR_M`.
pub fn ghost_speeds(gx: &[f32], gz: &[f32], gv: &[f32], xs: &[Option<f64>], zs: &[Option<f64>]) -> Vec<Option<f32>> {
    let n = gx.len().min(gz.len()).min(gv.len());
    let mut out = Vec::with_capacity(xs.len());
    let mut last: Option<usize> = None;
    let d2 = |i: usize, x: f32, z: f32| (gx[i] - x).powi(2) + (gz[i] - z).powi(2);
    for (x, z) in xs.iter().zip(zs) {
        let (Some(x), Some(z)) = (*x, *z) else {
            out.push(None);
            continue;
        };
        let (x, z) = (x as f32, z as f32);
        if n == 0 {
            out.push(None);
            continue;
        }
        let near = |range: &mut dyn Iterator<Item = usize>| range.map(|i| (i, d2(i, x, z))).min_by(|a, b| a.1.total_cmp(&b.1));
        let mut best = last.and_then(|l| near(&mut (0..400).map(|k| (l + n - 100 + k) % n)));
        if best.is_none_or(|(_, d)| d > GHOST_NEAR_M * GHOST_NEAR_M) {
            best = near(&mut (0..n));
        }
        match best {
            Some((i, d)) if d <= GHOST_NEAR_M * GHOST_NEAR_M => {
                last = Some(i);
                out.push(Some(gv[i]));
            }
            _ => {
                last = None;
                out.push(None);
            }
        }
    }
    out
}

fn with_ghost(mut d: Detail, db: &Path) -> Detail {
    let s = &d.summary;
    if s.game.is_empty() || s.car.is_empty() {
        return d;
    }
    let Ok(conn) = crate::store::open(db) else { return d };
    if let Ok(Some((g, blob))) = find_ghost(&conn, &s.game, &s.track, &s.layout, &s.car) {
        let c = crate::recorder::decode_columns(&blob);
        d.ghost_v = ghost_speeds(&c[8], &c[10], &c[2], &d.cols["x"], &d.cols["z"]);
        d.ghost = Some(g);
    }
    d
}

// ---------------------------------------------------------------- calibrations

fn calib_key(game: &str, car: &str) -> String {
    format!("{CALIB_KEY}{game}/{car}")
}

pub fn get_calib(conn: &Connection, game: &str, car: &str) -> Option<Value> {
    crate::store::setting(conn, &calib_key(game, car)).and_then(|v| serde_json::from_str(&v).ok())
}

pub fn all_calibs(conn: &Connection) -> Vec<Value> {
    let Ok(mut st) = conn.prepare("SELECT value FROM settings WHERE key LIKE ?1 ORDER BY key") else { return Vec::new() };
    st.query_map([format!("{CALIB_KEY}%")], |r| r.get::<_, String>(0))
        .map(|rows| rows.flatten().filter_map(|v| serde_json::from_str(&v).ok()).collect())
        .unwrap_or_default()
}

pub fn delete_calib(conn: &Connection, game: &str, car: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute("DELETE FROM settings WHERE key = ?1", [calib_key(game, car)])? > 0)
}

pub const AXES: [&str; 3] = ["steer", "gas", "brake"];

/// The calibration a run's fit makes: its good axes (of `axes`, all when
/// None), for its game+car. Err when there is nothing to store.
pub fn calib_from_run(sum: &Summary, axes: Option<&[String]>, now_s: u64) -> Result<Value, String> {
    if sum.game.is_empty() || sum.car.is_empty() {
        return Err("This run does not say which game and car it was.".into());
    }
    let fit = sum.fit.as_ref().and_then(Value::as_object).ok_or("This run has no fit (it never drove the pad).")?;
    let mut out = serde_json::Map::new();
    for ax in AXES {
        if axes.is_some_and(|a| !a.iter().any(|x| x == ax)) {
            continue;
        }
        if let Some(a) = fit.get(ax).filter(|a| a.get("ok").and_then(Value::as_bool) == Some(true)) {
            out.insert(ax.into(), a.clone());
        }
    }
    if out.is_empty() {
        return Err("No axis of this run's fit is good enough to use.".into());
    }
    let when = sum.started.map(|t| stamp(UNIX_EPOCH + Duration::from_secs_f64(t.max(0.0)))).unwrap_or_default();
    // "20261202T143456-789" -> "2026-12-02 14:34 UTC"
    let label = match (when.get(..4), when.get(4..6), when.get(6..8), when.get(9..11), when.get(11..13)) {
        (Some(y), Some(mo), Some(d), Some(h), Some(mi)) => format!("{} run of {y}-{mo}-{d} {h}:{mi} UTC", sum.mode),
        _ => format!("{} run", sum.mode),
    };
    out.insert("game".into(), sum.game.clone().into());
    out.insert("car".into(), sum.car.clone().into());
    out.insert("run".into(), sum.id.clone().into());
    out.insert("label".into(), label.into());
    out.insert("saved".into(), now_s.into());
    Ok(Value::Object(out))
}

pub fn save_calib(conn: &Connection, c: &Value) -> rusqlite::Result<()> {
    let game = c.get("game").and_then(Value::as_str).unwrap_or_default();
    let car = c.get("car").and_then(Value::as_str).unwrap_or_default();
    crate::store::set_setting(conn, &calib_key(game, car), &c.to_string())
}

// ---------------------------------------------------------------- calibrate

/// Why Calibrate must not start now, from the live telemetry; None = go.
pub fn calibrate_check(connected: bool, status: i32, in_pit: bool, speed_kmh: f32) -> Option<String> {
    if !connected {
        return Some("The game is not sending telemetry: start a practice session and stop in the pits.".into());
    }
    if status != 2 {
        return Some(match status {
            1 => "The game is in a replay.".into(),
            3 => "The game is paused.".into(),
            _ => "The game is not live.".into(),
        });
    }
    if !in_pit {
        return Some("The car is not in the pits: stop in the pit lane first.".into());
    }
    if speed_kmh > STILL_KMH {
        return Some(format!("The car is moving ({speed_kmh:.0} km/h): stop in the pits first."));
    }
    None
}

/// Start `drive calibrate` in the live slot.
pub fn start_calibrate(p: &mut mlproc::Procs) -> Result<(), String> {
    if !p.device() {
        return Err("Turn the virtual pad on first (before the game starts), and bind it.".into());
    }
    if p.live.running() {
        return Err(match p.live.label.as_deref() {
            Some("drive") => "The RL driver is running: stop it first.",
            Some("preview") => "Stop the preview first.",
            _ => "Already calibrating.",
        }
        .into());
    }
    if p.bind.running() {
        return Err("An axis is moving for binding: stop it first.".into());
    }
    let mut args = vec!["calibrate".to_string(), "--server".into(), p.cfg.server.clone()];
    args.extend(log_args(p.db_path.as_deref(), "calibrate"));
    let cfg = p.cfg.clone();
    p.live.start(&cfg, &args, Some("calibrate".into()))
}

// ---------------------------------------------------------------- http

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/mldrive/runs", get(runs_http))
        .route("/api/mldrive/runs/{id}", get(run_http))
}

/// Calibration drives the pad: only with real-car driving on (realdriver.rs, #259).
pub fn calib_routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/mldrive/calib", get(calib_http).post(use_calib_http).delete(delete_calib_http))
        .route("/api/mldrive/calibrate", post(calibrate_http))
        .route("/api/mldrive/calibrate/stop", post(calibrate_stop_http))
}

type Err_ = (StatusCode, String);

fn internal(e: impl ToString) -> Err_ {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn spawn<T: Send + 'static>(f: impl FnOnce() -> Result<T, Err_> + Send + 'static) -> Result<T, Err_> {
    tokio::task::spawn_blocking(f).await.map_err(internal)?
}

#[derive(Serialize)]
struct Runs {
    dir: String,
    runs: Vec<Summary>,
}

async fn runs_http(State(app): State<crate::Shared>) -> Result<Json<Runs>, Err_> {
    let dir = runs_dir(&app.db_path);
    spawn(move || Ok(Json(Runs { runs: list(&dir), dir: dir.display().to_string() }))).await
}

async fn run_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<String>) -> Result<Json<Detail>, Err_> {
    if !valid_id(&id) {
        return Err((StatusCode::BAD_REQUEST, "bad run id".into()));
    }
    let db = app.db_path.clone();
    spawn(move || {
        let path = runs_dir(&db).join(format!("{id}.jsonl"));
        let d = read_detail(&path).ok_or((StatusCode::NOT_FOUND, "no such run".to_string()))?;
        Ok(Json(with_ghost(d, &db)))
    })
    .await
}

#[derive(Deserialize, Default)]
struct CalibQuery {
    game: Option<String>,
    car: Option<String>,
}

#[derive(Serialize)]
struct Calibs {
    /// The one asked for (game+car), if stored.
    calib: Option<Value>,
    calibs: Vec<Value>,
}

async fn calib_http(State(app): State<crate::Shared>, Query(q): Query<CalibQuery>) -> Result<Json<Calibs>, Err_> {
    let db = app.db_path.clone();
    spawn(move || {
        let conn = crate::store::open(&db).map_err(internal)?;
        let calib = match (q.game.as_deref(), q.car.as_deref()) {
            (Some(g), Some(c)) => get_calib(&conn, g, c),
            _ => None,
        };
        Ok(Json(Calibs { calib, calibs: all_calibs(&conn) }))
    })
    .await
}

#[derive(Deserialize)]
struct UseBody {
    run: String,
    axes: Option<Vec<String>>,
}

async fn use_calib_http(State(app): State<crate::Shared>, Json(b): Json<UseBody>) -> Result<Json<Calibs>, Err_> {
    if !valid_id(&b.run) {
        return Err((StatusCode::BAD_REQUEST, "bad run id".into()));
    }
    let db = app.db_path.clone();
    spawn(move || {
        let sum = summarize(&runs_dir(&db).join(format!("{}.jsonl", b.run))).ok_or((StatusCode::NOT_FOUND, "no such run".to_string()))?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let c = calib_from_run(&sum, b.axes.as_deref(), now).map_err(|e| (StatusCode::CONFLICT, e))?;
        let conn = crate::store::open(&db).map_err(internal)?;
        save_calib(&conn, &c).map_err(internal)?;
        Ok(Json(Calibs { calib: Some(c), calibs: all_calibs(&conn) }))
    })
    .await
}

async fn delete_calib_http(State(app): State<crate::Shared>, Query(q): Query<CalibQuery>) -> Result<Json<Calibs>, Err_> {
    let (Some(game), Some(car)) = (q.game, q.car) else { return Err((StatusCode::BAD_REQUEST, "game and car".into())) };
    let db = app.db_path.clone();
    spawn(move || {
        let conn = crate::store::open(&db).map_err(internal)?;
        delete_calib(&conn, &game, &car).map_err(internal)?;
        Ok(Json(Calibs { calib: None, calibs: all_calibs(&conn) }))
    })
    .await
}

async fn calibrate_http(State(app): State<crate::Shared>) -> Result<Json<Value>, Err_> {
    let refuse = {
        let l = app.live.lock().unwrap();
        let connected = l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) && l.physics.is_some() && l.graphics.is_some();
        let g = l.graphics.as_ref();
        let player_in_lane = l.cars.as_ref().and_then(|c| c.cars.iter().find(|x| !x.ai && !x.remote)).is_some_and(|c| c.in_pitlane);
        calibrate_check(
            connected,
            g.map_or(0, |g| g.status),
            g.is_some_and(|g| g.is_in_pit != 0) || player_in_lane,
            l.physics.as_ref().map_or(0.0, |p| p.speed_kmh),
        )
    };
    if let Some(why) = refuse {
        return Err((StatusCode::CONFLICT, why));
    }
    spawn(|| {
        let mut p = mlproc::procs().lock().unwrap();
        start_calibrate(&mut p).map_err(|e| (StatusCode::CONFLICT, e))?;
        Ok(Json(Value::Bool(true)))
    })
    .await
}

async fn calibrate_stop_http() -> Json<Value> {
    let p = mlproc::procs().lock().unwrap();
    if p.live.label.as_deref() == Some("calibrate") {
        p.live.stop(libc::SIGTERM);
    }
    Json(Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tmp(name: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("laptrace-mlruns-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }

    fn fit(ok: bool) -> Value {
        serde_json::json!({"axis": "steer", "n": 300, "lag_s": 0.1, "gain": 0.8, "deadzone": 0.05, "cover": 1.0,
            "curve": [[0.0, 0.0], [1.0, 0.8]], "rms": 0.01, "ok": ok, "note": if ok { Value::Null } else { "noisy".into() }})
    }

    fn write_log(path: &Path, n: usize, end: bool) {
        let mut s = serde_json::json!({"kind": "header", "started": 1_764_700_000.5, "mode": "drive", "game": "evo", "track": "kyalami", "layout": "gp",
            "car": "ferrari_296_gt3", "combo": "evo-kyalami-gp-ferrari_296_gt3", "model": "/m/x.rl.pt", "line_m": 100.0, "calib": null})
        .to_string();
        s.push('\n');
        for i in 0..n {
            let st = (90.0 + i as f64) % 100.0;
            s.push_str(&serde_json::json!({"t": i as f64 / 30.0, "st": st, "off": 0.5, "wl": 5.0, "wr": 4.0, "x": st, "z": 0.0, "v": 100.0, "cs": 0.1, "ps": 0.12, "gs": 0.1, "e": 1}).to_string());
            s.push('\n');
        }
        if end {
            s.push_str(&serde_json::json!({"kind": "end", "reason": "Stop pressed", "frames": n, "seconds": n as f64 / 30.0,
                "fit": {"steer": fit(true), "gas": fit(false)}})
            .to_string());
            s.push('\n');
        }
        std::fs::write(path, s).unwrap();
    }

    #[test]
    fn stamps_sort_and_are_utc() {
        assert_eq!(stamp(UNIX_EPOCH), "19700101T000000-000");
        assert_eq!(stamp(UNIX_EPOCH + Duration::from_millis(1_764_686_096_789)), "20251202T143456-789");
        assert_eq!(stamp(UNIX_EPOCH + Duration::from_secs(951_782_400)), "20000229T000000-000");
        assert!(valid_id("20251202T143456-789-drive"));
        assert!(!valid_id("../x"));
        assert!(!valid_id(""));
    }

    #[test]
    fn log_args_make_the_dir_and_keep_the_newest() {
        let t = tmp("args");
        let db = t.0.join("laptrace.db");
        assert!(log_args(None, "drive").is_empty());
        let dir = runs_dir(&db);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..KEEP + 5 {
            std::fs::write(dir.join(format!("2025{i:04}-old.jsonl")), "").unwrap();
        }
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        let a = log_args(Some(&db), "preview");
        assert_eq!(a[0], "--run-log");
        assert!(a[1].starts_with(&dir.display().to_string()) && a[1].ends_with("-preview.jsonl"), "{a:?}");
        let files = log_files(&dir);
        assert_eq!(files.len(), KEEP - 1, "room for the new one");
        assert!(files[0].ends_with("20250006-old.jsonl"));
        assert!(dir.join("notes.txt").exists());
    }

    #[test]
    fn summaries_from_the_ends_of_the_file() {
        let t = tmp("sum");
        write_log(&t.0.join("20251202T100000-000-drive.jsonl"), 20_000, true);
        write_log(&t.0.join("20251202T110000-000-drive.jsonl"), 30, false);
        std::fs::write(t.0.join("20251202T120000-000-junk.jsonl"), "not json\n").unwrap();
        let l = list(&t.0);
        assert_eq!(l.len(), 2);
        let (newer, older) = (&l[0], &l[1]);
        assert!(!newer.ended);
        assert_eq!(newer.reason, None);
        assert!((newer.seconds.unwrap() - 29.0 / 30.0).abs() < 1e-9, "from the last frame");
        assert!(older.ended);
        assert_eq!(older.reason.as_deref(), Some("Stop pressed"));
        assert_eq!(older.frames, Some(20_000));
        assert_eq!(older.mode, "drive");
        assert_eq!(older.car, "ferrari_296_gt3");
        assert_eq!(older.calib, None);
        assert!(older.fit.as_ref().unwrap().get("steer").is_some());
    }

    #[test]
    fn detail_unwraps_distance_and_thins_long_runs() {
        let t = tmp("detail");
        let p = t.0.join("20251202T100000-000-drive.jsonl");
        write_log(&p, 40, true);
        let d = read_detail(&p).unwrap();
        assert_eq!(d.stride, 1);
        let dist = &d.cols["dist"];
        assert_eq!(dist[0], Some(90.0));
        assert_eq!(dist[10], Some(100.0), "across the start line: 90..99 then 0 -> 100");
        assert_eq!(dist[39], Some(129.0));
        assert_eq!(d.cols["ps"][3], Some(0.12));
        assert_eq!(d.cols["gg"][3], None);
        write_log(&p, 20_000, true);
        let d = read_detail(&p).unwrap();
        assert_eq!(d.stride, 4);
        assert_eq!(d.cols["t"].len(), 5000);
        assert_eq!(unwrap_station(&[Some(5.0), Some(95.0), None, Some(10.0)], Some(100.0)), vec![Some(5.0), Some(-5.0), None, Some(10.0)]);
    }

    #[test]
    fn ghost_speed_at_the_same_place() {
        // A ghost along x = 0..100 at speed 100 + x.
        let gx: Vec<f32> = (0..=100).map(|i| i as f32).collect();
        let gz = vec![0.0; 101];
        let gv: Vec<f32> = gx.iter().map(|x| 100.0 + x).collect();
        let xs = [Some(10.2), Some(11.0), None, Some(50.0), Some(50.0)];
        let zs = [Some(1.0), Some(-2.0), Some(0.0), Some(40.0), Some(3.0)];
        let v = ghost_speeds(&gx, &gz, &gv, &xs, &zs);
        assert_eq!(v, vec![Some(110.0), Some(111.0), None, None, Some(150.0)]);
        assert!(ghost_speeds(&[], &[], &[], &xs, &zs).iter().all(Option::is_none));
    }

    #[test]
    fn the_phase3_ghost_not_an_rl_lap_from_the_game() {
        let t = tmp("ghost");
        let conn = crate::store::open(&t.0.join("db.sqlite")).unwrap();
        let ins = |lap_ms: i32, tag: Option<&str>, dnf: i64, car: &str| {
            conn.execute(
                "INSERT INTO laps (game, track, layout, car, lap_number, lap_ms, sector_ms, valid, kind, sample_count, samples, recorded_at, source, tag)
                 VALUES ('evo', 'kyalami', 'gp', ?1, 1, ?2, '[]', 1, 'timed', 0, x'', 1, 'ghost', ?3)",
                params![car, lap_ms, tag],
            )
            .unwrap();
            let id = conn.last_insert_rowid();
            conn.execute("INSERT INTO ghosts (lap_id, label, dnf, model, imported_at) VALUES (?1, 'RL driver', ?2, '{}', 1)", params![id, dnf]).unwrap();
            id
        };
        let _rl = ins(95_000, Some(crate::mlreal::TAG), 0, "f296");
        let _dnf = ins(50_000, None, 1, "f296");
        let sim = ins(101_000, None, 0, "f296");
        let _other = ins(90_000, None, 0, "mx5");
        let (g, _) = find_ghost(&conn, "evo", "kyalami", "gp", "f296").unwrap().unwrap();
        assert_eq!(g, GhostRef { lap_id: sim, label: "RL driver".into(), lap_ms: 101_000, dnf: false });
        assert!(find_ghost(&conn, "ac", "kyalami", "gp", "f296").unwrap().is_none());
    }

    #[test]
    fn calibration_from_a_run_keeps_its_good_axes() {
        let t = tmp("calib");
        let p = t.0.join("20251202T100000-000-drive.jsonl");
        write_log(&p, 40, true);
        let sum = summarize(&p).unwrap();
        let c = calib_from_run(&sum, None, 42).unwrap();
        assert!(c.get("steer").is_some());
        assert!(c.get("gas").is_none(), "not ok: not used");
        assert_eq!(c["game"], "evo");
        assert_eq!(c["car"], "ferrari_296_gt3");
        assert_eq!(c["run"], "20251202T100000-000-drive");
        assert_eq!(c["saved"], 42);
        assert_eq!(c["label"], "drive run of 2025-12-02 18:26 UTC");
        assert!(calib_from_run(&sum, Some(&["gas".to_string()]), 1).unwrap_err().contains("No axis"));
        let mut none = sum.clone();
        none.fit = None;
        assert!(calib_from_run(&none, None, 1).unwrap_err().contains("no fit"));
        none.car = String::new();
        assert!(calib_from_run(&none, None, 1).unwrap_err().contains("which game and car"));

        let conn = crate::store::open(&t.0.join("db.sqlite")).unwrap();
        assert!(get_calib(&conn, "evo", "ferrari_296_gt3").is_none());
        save_calib(&conn, &c).unwrap();
        assert_eq!(get_calib(&conn, "evo", "ferrari_296_gt3").unwrap()["steer"]["gain"], 0.8);
        assert_eq!(all_calibs(&conn).len(), 1);
        assert!(delete_calib(&conn, "evo", "ferrari_296_gt3").unwrap());
        assert!(all_calibs(&conn).is_empty());
    }

    #[test]
    fn calibrate_only_stationary_in_the_pits() {
        assert!(calibrate_check(false, 2, true, 0.0).unwrap().contains("not sending"));
        assert!(calibrate_check(true, 3, true, 0.0).unwrap().contains("paused"));
        assert!(calibrate_check(true, 2, false, 0.0).unwrap().contains("not in the pits"));
        assert!(calibrate_check(true, 2, true, 14.0).unwrap().contains("moving (14 km/h)"));
        assert_eq!(calibrate_check(true, 2, true, 0.4), None);
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: fake child is a shell script (#256)")]
    fn calibrate_runs_a_fake_child_that_writes_its_log() {
        let t = tmp("child");
        let devices = t.0.join("devices");
        let script = t.0.join("fake.sh");
        // A fake `drive`: writes a header, three frames and an end line to --run-log.
        std::fs::write(
            &script,
            r#"#!/bin/sh
echo "args: $*"
while [ $# -gt 0 ]; do [ "$1" = "--run-log" ] && LOG="$2"; shift; done
printf '{"kind":"header","mode":"calibrate","game":"evo","car":"c","started":1}\n{"t":0,"ps":0.1,"gs":0.08,"e":1,"ph":"steer"}\n{"t":0.033,"ps":0.2,"gs":0.16,"e":1,"ph":"steer"}\n{"kind":"end","reason":"done","frames":2,"seconds":0.03,"fit":null}\n' > "$LOG"
echo done
"#,
        )
        .unwrap();
        std::process::Command::new("chmod").arg("+x").arg(&script).status().unwrap();
        let cfg = mlproc::Config { python: script, prefix: vec![], ml_dir: t.0.clone(), models: t.0.join("models"), server: "http://localhost:1".into(), devices: devices.clone() };
        let mut p = mlproc::Procs::new(cfg);
        let db = t.0.join("laptrace.db");
        p.db_path = Some(db.clone());
        assert!(start_calibrate(&mut p).unwrap_err().contains("virtual pad"));
        std::fs::write(&devices, format!("N: Name=\"{}\"\n", mlproc::DEVICE_NAME)).unwrap();
        start_calibrate(&mut p).unwrap();
        assert_eq!(p.live.label.as_deref(), Some("calibrate"));
        assert!(mlproc::wait_exit(p.live.run.as_ref().unwrap(), Duration::from_secs(5)));
        let lines = p.live.view().lines;
        assert!(lines.iter().any(|l| l.starts_with("args: calibrate --server http://localhost:1 --run-log ")), "{lines:?}");
        let runs = list(&runs_dir(&db));
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].mode, "calibrate");
        assert_eq!(runs[0].reason.as_deref(), Some("done"));
        let d = read_detail(&runs_dir(&db).join(format!("{}.jsonl", runs[0].id))).unwrap();
        assert_eq!(d.cols["gs"], vec![Some(0.08), Some(0.16)]);
        assert_eq!(d.phase, vec![Some("steer".to_string()), Some("steer".to_string())]);
    }
}
