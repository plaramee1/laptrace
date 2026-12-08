//! Screen recordings synced to laps (#247).
//!
//! OBS records the screen; laptrace only needs to know when each recording
//! started, to the frame. Two ways in:
//!
//! - obs-websocket (built into OBS 28+): on "recording started" we ask OBS for
//!   the recording's duration a few times and take start = (time asked +
//!   time answered) / 2 − duration from the round trip with the least delay.
//!   OBS's duration counts encoded frames, so this is the video's own clock,
//!   good to a few ms on loopback. The file is registered when OBS says it
//!   stopped (that event carries the path). With "auto record" on, laptrace
//!   also starts OBS's recording when a game is sending telemetry and stops a
//!   recording it started once the game has been quiet for a while.
//! - The recording folder: any video file there we do not know yet (a session
//!   recorded while laptrace was down, a clip from something else) is added
//!   with its file creation time as the start; less exact, so each recording
//!   has a sync nudge (`offset_ms`).
//!
//! Nothing is re-encoded: a lap's clip is "this file from second N". The
//! storage limit deletes the oldest recordings laptrace registered (never one
//! that is kept, never one still being written) until the folder fits.

use crate::store;
use axum::body::Body;
use axum::extract::{Path as UrlPath, State};
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

const SETTINGS_KEY: &str = "video_settings";
const EXTENSIONS: [&str; 5] = ["mkv", "mp4", "mov", "webm", "flv"];
/// A folder file modified this recently may still be being written.
const SETTLE_MS: i64 = 15_000;
/// Round trips to measure a recording's start from; the quickest one wins.
const START_SAMPLES: usize = 5;
/// With auto record, stop a recording we started after the game is quiet this long.
const AUTO_STOP_AFTER: Duration = Duration::from_secs(30);

// ------------------------------------------------------------------ settings

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// OBS's recording folder.
    pub dir: String,
    /// Keep the folder under this many GB; 0 = no limit.
    pub limit_gb: f64,
    /// Delete the oldest recordings when over the limit.
    pub cleanup: bool,
    /// obs-websocket address; empty = do not connect.
    pub obs_url: String,
    /// Never sent to the page (only `has_password`).
    #[serde(skip_serializing)]
    pub obs_password: Option<String>,
    /// Start OBS's recording while a game is running, stop it after.
    pub auto_record: bool,
    /// Record the microphone too. Off: laptrace mutes OBS's microphone inputs
    /// before it starts a recording.
    pub record_mic: bool,
    /// Recording frame rate laptrace sets in OBS: 30 or 60.
    pub fps: u32,
    /// Keep the screen on while recording or night training (awake.rs).
    pub keep_awake: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { dir: default_dir(), limit_gb: 200.0, cleanup: true, obs_url: "ws://localhost:4455".into(), obs_password: None, auto_record: false, record_mic: false, fps: 60, keep_awake: true }
    }
}

fn default_dir() -> String {
    // OBS's default folder: ~/Videos on Linux, %USERPROFILE%\Videos on Windows.
    std::env::var("LAPTRACE_VIDEO_DIR").unwrap_or_else(|_| {
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"));
        home.map(|h| Path::new(&h).join("Videos").to_string_lossy().into_owned()).unwrap_or_else(|_| "Videos".into())
    })
}

pub fn load(conn: &Connection) -> Settings {
    store::setting(conn, SETTINGS_KEY).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

pub(crate) fn save(conn: &Connection, s: &Settings) -> rusqlite::Result<()> {
    // skip_serializing hides the password from the page; store it explicitly.
    let mut v = serde_json::to_value(s).unwrap_or(Value::Null);
    if let (Some(p), Some(o)) = (&s.obs_password, v.as_object_mut()) {
        o.insert("obs_password".into(), json!(p));
    }
    store::set_setting(conn, SETTINGS_KEY, &v.to_string())
}

// ------------------------------------------------------------------ table

pub fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS videos (
            id          INTEGER PRIMARY KEY,
            path        TEXT    NOT NULL UNIQUE,
            start_ms    INTEGER NOT NULL,      -- unix ms of the first frame
            duration_ms INTEGER,
            bytes       INTEGER NOT NULL DEFAULT 0,
            source      TEXT    NOT NULL,      -- obs | file | import
            offset_ms   INTEGER NOT NULL DEFAULT 0,
            keep        INTEGER NOT NULL DEFAULT 0
        )",
    )
}

fn open(db: &Path) -> rusqlite::Result<Connection> {
    let conn = store::open(db)?;
    create_table(&conn)?;
    Ok(conn)
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Recording {
    pub id: i64,
    pub path: String,
    pub start_ms: i64,
    pub duration_ms: Option<i64>,
    pub bytes: i64,
    pub source: String,
    pub offset_ms: i64,
    pub keep: bool,
}

impl Recording {
    fn end_ms(&self) -> i64 {
        self.start_ms + self.duration_ms.unwrap_or(0)
    }
}

pub fn list(conn: &Connection) -> rusqlite::Result<Vec<Recording>> {
    conn.prepare("SELECT id, path, start_ms, duration_ms, bytes, source, offset_ms, keep FROM videos ORDER BY start_ms")?
        .query_map([], |r| {
            Ok(Recording {
                id: r.get(0)?,
                path: r.get(1)?,
                start_ms: r.get(2)?,
                duration_ms: r.get(3)?,
                bytes: r.get(4)?,
                source: r.get(5)?,
                offset_ms: r.get(6)?,
                keep: r.get::<_, i64>(7)? != 0,
            })
        })?
        .collect()
}

fn get(conn: &Connection, id: i64) -> rusqlite::Result<Option<Recording>> {
    Ok(list(conn)?.into_iter().find(|r| r.id == id))
}

/// Add or replace a recording by path. An OBS-measured start replaces a
/// folder guess; the sync nudge and the keep flag survive.
pub fn upsert(conn: &Connection, path: &str, start_ms: i64, duration_ms: Option<i64>, bytes: i64, source: &str) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO videos (path, start_ms, duration_ms, bytes, source) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(path) DO UPDATE SET start_ms = excluded.start_ms, duration_ms = excluded.duration_ms,
                                         bytes = excluded.bytes, source = excluded.source",
        params![path, start_ms, duration_ms, bytes, source],
    )?;
    conn.query_row("SELECT id FROM videos WHERE path = ?1", [path], |r| r.get(0))
}

// ------------------------------------------------------------------ pure parts (tested)

/// Where lap time 0 is in a recording, in seconds of video. `lap_end_ms` is
/// when the lap was saved (`recorded_at`), so its start is that minus its time.
pub fn video_time_s(rec: &Recording, lap_start_ms: i64) -> f64 {
    (lap_start_ms - rec.start_ms + rec.offset_ms) as f64 / 1000.0
}

/// The recording a lap was driven in: the one whose span holds the lap's
/// start (or, failing that, most of the lap).
pub fn find_for_lap(recs: &[Recording], lap_start_ms: i64, lap_end_ms: i64) -> Option<&Recording> {
    let overlap = |r: &Recording| (r.end_ms().min(lap_end_ms) - r.start_ms.max(lap_start_ms)).max(0);
    recs.iter()
        .filter(|r| r.duration_ms.is_some_and(|d| d > 0))
        .filter(|r| overlap(r) > 0)
        .max_by_key(|r| (r.start_ms <= lap_start_ms && r.end_ms() > lap_start_ms, overlap(r)))
}

/// Laps driven during a recording (`laps` = id, start, end in unix ms), in
/// the order driven, each with where its timer reads 0 in the file (seconds,
/// not before 0). The same overlap rule as the Video page's lap count.
pub fn laps_in(rec: &Recording, laps: &[(i64, i64, i64)]) -> Vec<(i64, f64)> {
    let mut out: Vec<(i64, i64, f64)> = laps
        .iter()
        .filter(|(_, a, b)| find_for_lap(std::slice::from_ref(rec), *a, *b).is_some())
        .map(|&(id, a, _)| (id, a, video_time_s(rec, a).max(0.0)))
        .collect();
    out.sort_by_key(|&(id, a, _)| (a, id));
    out.into_iter().map(|(id, _, t)| (id, t)).collect()
}

/// Recordings to delete, oldest first, to bring the total under `limit`
/// bytes. Kept recordings count towards the total but are never picked.
pub fn plan_cleanup(recs: &[Recording], limit: i64) -> Vec<i64> {
    let mut total: i64 = recs.iter().map(|r| r.bytes).sum();
    let mut by_age: Vec<&Recording> = recs.iter().filter(|r| !r.keep).collect();
    by_age.sort_by_key(|r| r.start_ms);
    let mut out = Vec::new();
    for r in by_age {
        if total <= limit {
            break;
        }
        total -= r.bytes;
        out.push(r.id);
    }
    out
}

/// A recording's start from GetRecordStatus round trips: (asked at, answered
/// at, OBS's duration), all ms. The quickest round trip is the most exact.
pub fn start_from_samples(samples: &[(i64, i64, i64)]) -> Option<i64> {
    samples.iter().min_by_key(|(a, b, _)| b - a).map(|(a, b, d)| (a + b) / 2 - d)
}

/// OBS's default file name "2026-12-03 18-04-05" (local time) as unix ms.
pub fn parse_obs_name(stem: &str) -> Option<i64> {
    let b = stem.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let num = |from: usize, len: usize| -> Option<i32> { std::str::from_utf8(&b[from..from + len]).ok()?.parse().ok() };
    let seps = [(4, b'-'), (7, b'-'), (13, b'-'), (16, b'-')];
    if seps.iter().any(|&(i, c)| b[i] != c) || !matches!(b[10], b' ' | b'_' | b'T') {
        return None;
    }
    // Local wall clock → unix, on Linux and Windows alike (#256).
    let t = crate::platform::unix_from_local(num(0, 4)?, num(5, 2)? as u32, num(8, 2)? as u32, num(11, 2)? as u32, num(14, 2)? as u32, num(17, 2)? as u32)?;
    Some(t * 1000)
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// obs-websocket v5 authentication string.
pub fn obs_auth(password: &str, salt: &str, challenge: &str) -> String {
    use sha2::{Digest, Sha256};
    let secret = b64(&Sha256::digest(format!("{password}{salt}").as_bytes()));
    b64(&Sha256::digest(format!("{secret}{challenge}").as_bytes()))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ------------------------------------------------------------------ files

fn is_video(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn ms_of(t: std::io::Result<std::time::SystemTime>) -> Option<i64> {
    t.ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_millis() as i64)
}

/// Duration from ffprobe, if it is installed and can read the file.
fn probe_duration_ms(path: &Path) -> Option<i64> {
    let out = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .ok()?;
    let s: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    (s > 0.0).then_some((s * 1000.0).round() as i64)
}

/// Add folder files we do not know yet; drop rows whose file is gone.
pub fn scan(conn: &Connection, s: &Settings) -> rusqlite::Result<usize> {
    let known = list(conn)?;
    for r in &known {
        if !Path::new(&r.path).exists() {
            conn.execute("DELETE FROM videos WHERE id = ?1", [r.id])?;
        }
    }
    let Ok(rd) = std::fs::read_dir(&s.dir) else { return Ok(0) };
    let mut added = 0;
    let busy = OBS.lock().unwrap().recording;
    for e in rd.flatten() {
        let p = e.path();
        let Some(ps) = p.to_str() else { continue };
        if !is_video(&p) || known.iter().any(|r| r.path == ps) {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        let Some(mtime) = ms_of(md.modified()) else { continue };
        if now_ms() - mtime < SETTLE_MS || (busy && now_ms() - mtime < 60_000) {
            continue; // still being written; OBS registers its own when it stops
        }
        let duration = probe_duration_ms(&p);
        let named = p.file_stem().and_then(|n| n.to_str()).and_then(parse_obs_name);
        // File creation time is the moment OBS opened it; the name is to the second.
        let start = ms_of(md.created()).filter(|c| named.is_none_or(|n| (c - n).abs() < 5_000)).or(named).or(duration.map(|d| mtime - d));
        let Some(start) = start else { continue };
        upsert(conn, ps, start, duration.or(Some(mtime - start)), md.len() as i64, "file")?;
        added += 1;
    }
    Ok(added)
}

/// Apply the storage limit; returns how many recordings were deleted.
pub fn cleanup(conn: &Connection, s: &Settings) -> rusqlite::Result<usize> {
    if !s.cleanup || s.limit_gb <= 0.0 {
        return Ok(0);
    }
    let recs = list(conn)?;
    let ids = plan_cleanup(&recs, (s.limit_gb * 1e9) as i64);
    for id in &ids {
        if let Some(r) = recs.iter().find(|r| r.id == *id) {
            if std::fs::remove_file(&r.path).is_ok() || !Path::new(&r.path).exists() {
                conn.execute("DELETE FROM videos WHERE id = ?1", [id])?;
            }
        }
    }
    Ok(ids.len())
}

// ------------------------------------------------------------------ OBS client

#[derive(Default, Clone, Serialize)]
pub struct ObsState {
    pub connected: bool,
    pub recording: bool,
    pub error: Option<String>,
    /// Measured start of the recording in progress (unix ms).
    pub rec_start_ms: Option<i64>,
    /// Auto record started the recording in progress.
    pub started_by_us: bool,
    pub obs_version: Option<String>,
    /// The frame rate could not be set (OBS is recording); it is set when the recording stops.
    pub fps_pending: bool,
}

static OBS: Mutex<ObsState> = Mutex::new(ObsState { connected: false, recording: false, error: None, rec_start_ms: None, started_by_us: false, obs_version: None, fps_pending: false });

enum Cmd {
    Start,
    Stop,
    /// The microphone setting changed: apply it now.
    ApplyOpts,
}

/// SetVideoSettings for the recording frame rate (OBS refuses it while an output is active).
pub fn fps_request(fps: u32, id: &str) -> Value {
    json!({ "op": 6, "d": { "requestType": "SetVideoSettings", "requestId": id, "requestData": { "fpsNumerator": fps, "fpsDenominator": 1 } } })
}

/// Whether a GetVideoSettings answer already has the wanted frame rate.
fn fps_matches(video: &Value, fps: u32) -> bool {
    match (video["fpsNumerator"].as_u64(), video["fpsDenominator"].as_u64()) {
        (Some(n), Some(d)) => d > 0 && n == u64::from(fps) * d,
        _ => false,
    }
}

/// Frame rate changes in progress. SetVideoSettings rebuilds OBS's video
/// pipeline, and a recording started during that crashes OBS (#353): so it is
/// only sent when the rate differs, one at a time, and StartRecord waits for
/// its answer.
#[derive(Default)]
struct FpsSync {
    /// A SetVideoSettings is unanswered.
    setting: bool,
    /// The rate was asked for again meanwhile: look once more after the answer.
    recheck: bool,
    /// StartRecord is waiting for the rate to be settled.
    start: bool,
}

/// OBS input kinds that are microphones (pulse_input_capture, alsa_input_capture,
/// wasapi_input_capture, coreaudio_input_capture, ...). Game/desktop audio is
/// `*_output_capture` and is never touched.
pub fn is_mic_kind(kind: &str) -> bool {
    kind.contains("input_capture")
}

/// The SetInputMute requests that make every microphone input match the
/// setting, from a GetInputList answer.
pub fn mic_mute_requests(inputs: &Value, record_mic: bool, tag: &str) -> Vec<Value> {
    inputs
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|i| i["inputKind"].as_str().is_some_and(is_mic_kind))
        .filter_map(|i| i["inputName"].as_str())
        .enumerate()
        .map(|(n, name)| json!({ "op": 6, "d": { "requestType": "SetInputMute", "requestId": format!("{tag}-{n}"), "requestData": { "inputName": name, "inputMuted": !record_mic } } }))
        .collect()
}

/// OBS's state now (awake.rs keeps the screen on while it records or may record).
pub fn obs_state() -> ObsState {
    OBS.lock().unwrap().clone()
}

static CMD: Mutex<Option<mpsc::UnboundedSender<Cmd>>> = Mutex::new(None);

fn send_cmd(c: Cmd) {
    if let Some(tx) = CMD.lock().unwrap().as_ref() {
        let _ = tx.send(c);
    }
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn next_json(ws: &mut Ws) -> Result<Value, String> {
    loop {
        match ws.next().await {
            Some(Ok(Message::Text(t))) => return serde_json::from_str(&t).map_err(|e| e.to_string()),
            Some(Ok(Message::Close(_))) | None => return Err("OBS closed the connection".into()),
            Some(Ok(_)) => continue,
            Some(Err(e)) => return Err(e.to_string()),
        }
    }
}

async fn send_json(ws: &mut Ws, v: Value) -> Result<(), String> {
    ws.send(Message::Text(v.to_string().into())).await.map_err(|e| e.to_string())
}

fn request(kind: &str, id: &str) -> Value {
    json!({ "op": 6, "d": { "requestType": kind, "requestId": id } })
}

/// The recording in progress while its start is being measured.
#[derive(Default)]
struct Measuring {
    samples: Vec<(i64, i64, i64)>,
    asked: HashMap<String, i64>,
    seq: u32,
}

/// One connection to OBS, until it drops or the settings change. `clock` is
/// the wall clock in unix ms (`now_ms`; tests inject a controlled one).
async fn obs_session(db: PathBuf, url: String, password: Option<String>, rx: &mut mpsc::UnboundedReceiver<Cmd>, clock: fn() -> i64) -> Result<(), String> {
    let (mut ws, _) = tokio::time::timeout(Duration::from_secs(5), tokio_tungstenite::connect_async(url.as_str()))
        .await
        .map_err(|_| "OBS did not answer".to_string())?
        .map_err(|e| if e.to_string().contains("refused") { "OBS is not running, or its WebSocket server is off".to_string() } else { format!("OBS not reachable ({e})") })?;
    let hello = next_json(&mut ws).await?;
    let mut identify = json!({ "rpcVersion": 1, "eventSubscriptions": 64 }); // 64 = Outputs
    if let Some(auth) = hello["d"].get("authentication") {
        let pw = password.clone().filter(|p| !p.is_empty()).ok_or("OBS wants a password (Tools → WebSocket Server Settings)")?;
        identify["authentication"] = json!(obs_auth(&pw, auth["salt"].as_str().unwrap_or(""), auth["challenge"].as_str().unwrap_or("")));
    }
    send_json(&mut ws, json!({ "op": 1, "d": identify })).await?;
    let ok = next_json(&mut ws).await?;
    if ok["op"] != 2 {
        return Err("OBS refused the connection (wrong password?)".into());
    }
    {
        let mut o = OBS.lock().unwrap();
        o.connected = true;
        o.error = None;
        o.obs_version = hello["d"]["obsWebSocketVersion"].as_str().map(|v| format!("websocket {v}"));
    }
    let mut m = Measuring::default();
    let mut sync = FpsSync::default();
    // The microphone setting as of the last Start/ApplyMic (the answer to
    // GetInputList is turned into mutes with it).
    let (mut record_mic, mut fps) = { let db = db.clone(); tokio::task::spawn_blocking(move || open(&db).map(|c| { let s = load(&c); (s.record_mic, s.fps) })).await.ok().and_then(|r| r.ok()).unwrap_or((false, 60)) };
    // A recording may already be running (laptrace restarted): measure it too.
    let ask = |m: &mut Measuring| {
        m.seq += 1;
        let id = format!("status-{}", m.seq);
        m.asked.insert(id.clone(), clock());
        request("GetRecordStatus", &id)
    };
    let first = ask(&mut m);
    send_json(&mut ws, first).await?;
    send_json(&mut ws, request("GetInputList", "mic-apply")).await?;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut last_settings = Instant::now();
    loop {
        tokio::select! {
            msg = next_json(&mut ws) => {
                let v = msg?;
                let d = &v["d"];
                match v["op"].as_i64() {
                    Some(5) if d["eventType"] == "RecordStateChanged" => {
                        let state = d["eventData"]["outputState"].as_str().unwrap_or("");
                        if state == "OBS_WEBSOCKET_OUTPUT_STARTED" {
                            m = Measuring::default();
                            let mut o = OBS.lock().unwrap();
                            o.recording = true;
                            o.rec_start_ms = None;
                        } else if state == "OBS_WEBSOCKET_OUTPUT_STOPPED" {
                            let start = start_from_samples(&m.samples);
                            {
                                let mut o = OBS.lock().unwrap();
                                o.recording = false;
                                o.started_by_us = false;
                                o.rec_start_ms = None;
                            }
                            let fps_pending = OBS.lock().unwrap().fps_pending;
                            if fps_pending {
                                send_json(&mut ws, request("GetVideoSettings", "fps-get")).await?;
                            }
                            if let (Some(path), Some(start)) = (d["eventData"]["outputPath"].as_str().map(String::from), start) {
                                let db = db.clone();
                                tokio::task::spawn_blocking(move || register_obs_file(&db, &path, start));
                            }
                            m = Measuring::default();
                        }
                    }
                    Some(7) if d["requestId"].as_str().is_some_and(|i| i == "mic-start" || i == "mic-apply") => {
                        // Microphones first, then the recording, so the file never has a live mic.
                        let tag = d["requestId"].as_str().unwrap_or("");
                        for r in mic_mute_requests(&d["responseData"]["inputs"], record_mic, "mute") {
                            send_json(&mut ws, r).await?;
                        }
                        sync.start |= tag == "mic-start";
                        send_json(&mut ws, request("GetVideoSettings", "fps-get")).await?;
                    }
                    Some(7) if d["requestId"] == "fps-get" => {
                        if sync.setting {
                            sync.recheck = true;
                        } else if !fps_matches(&d["responseData"], fps) {
                            sync.setting = true;
                            send_json(&mut ws, fps_request(fps, "fps-set")).await?;
                        } else {
                            OBS.lock().unwrap().fps_pending = false;
                            if std::mem::take(&mut sync.start) {
                                send_json(&mut ws, request("StartRecord", "StartRecord")).await?;
                            }
                        }
                    }
                    Some(7) if d["requestId"] == "fps-set" => {
                        // A refused change does not stop the recording.
                        OBS.lock().unwrap().fps_pending = d["requestStatus"]["result"] != true;
                        sync.setting = false;
                        if std::mem::take(&mut sync.recheck) {
                            send_json(&mut ws, request("GetVideoSettings", "fps-get")).await?;
                        } else if std::mem::take(&mut sync.start) {
                            send_json(&mut ws, request("StartRecord", "StartRecord")).await?;
                        }
                    }
                    Some(7) => {
                        let id = d["requestId"].as_str().unwrap_or("");
                        if let Some(asked) = m.asked.remove(id) {
                            let r = &d["responseData"];
                            let active = r["outputActive"].as_bool().unwrap_or(false);
                            let mut o = OBS.lock().unwrap();
                            o.recording = active;
                            if active && !r["outputPaused"].as_bool().unwrap_or(false) {
                                if let Some(dur) = r["outputDuration"].as_i64() {
                                    m.samples.push((asked, clock(), dur));
                                    o.rec_start_ms = start_from_samples(&m.samples);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            cmd = rx.recv() => {
                match cmd {
                    Some(Cmd::Stop) => {
                        sync.start = false;
                        send_json(&mut ws, request("StopRecord", "StopRecord")).await?;
                    }
                    Some(c) => {
                        (record_mic, fps) = { let db = db.clone(); tokio::task::spawn_blocking(move || open(&db).map(|c| { let s = load(&c); (s.record_mic, s.fps) })).await.ok().and_then(|r| r.ok()).unwrap_or((record_mic, fps)) };
                        let id = if matches!(c, Cmd::Start) { "mic-start" } else { "mic-apply" };
                        send_json(&mut ws, request("GetInputList", id)).await?;
                    }
                    None => return Ok(()),
                }
            }
            _ = tick.tick() => {
                let recording = OBS.lock().unwrap().recording;
                if recording && m.samples.len() < START_SAMPLES && m.asked.is_empty() {
                    let q = ask(&mut m);
                    send_json(&mut ws, q).await?;
                }
                if last_settings.elapsed() > Duration::from_secs(5) {
                    last_settings = Instant::now();
                    let s = { let db = db.clone(); tokio::task::spawn_blocking(move || open(&db).map(|c| load(&c))).await.ok().and_then(|r| r.ok()) };
                    if s.is_some_and(|s| s.obs_url != url || s.obs_password != password) {
                        return Ok(()); // reconnect with the new settings
                    }
                }
            }
        }
    }
}

fn register_obs_file(db: &Path, path: &str, start: i64) {
    let Ok(conn) = open(db) else { return };
    let p = Path::new(path);
    let bytes = std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0);
    let duration = probe_duration_ms(p).or_else(|| ms_of(std::fs::metadata(p).and_then(|m| m.modified())).map(|m| m - start));
    if let Ok(id) = upsert(&conn, path, start, duration, bytes, "obs") {
        crate::vidcheck::check_one(&conn, id); // did the picture freeze?
    }
    let _ = cleanup(&conn, &load(&conn));
}

/// Background work: the OBS connection, the folder scan, the storage limit
/// and auto record. Off on test servers unless LAPTRACE_VIDEO=on.
pub fn spawn(app: crate::Shared, enabled: bool) {
    let _ = open(&app.db_path); // the table, for the HTTP routes even when disabled
    if !enabled {
        return;
    }
    crate::awake::spawn(app.db_path.clone());
    let (tx, mut rx) = mpsc::unbounded_channel();
    *CMD.lock().unwrap() = Some(tx);
    let db = app.db_path.clone();
    tokio::spawn(async move {
        loop {
            let s = { let db = db.clone(); tokio::task::spawn_blocking(move || open(&db).map(|c| load(&c))).await.ok().and_then(|r| r.ok()).unwrap_or_default() };
            if !s.obs_url.is_empty() {
                let r = obs_session(db.clone(), s.obs_url.clone(), s.obs_password.clone(), &mut rx, now_ms).await;
                let mut o = OBS.lock().unwrap();
                *o = ObsState { error: r.err(), ..ObsState::default() };
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });
    let db = app.db_path.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            let db = db.clone();
            let _ = tokio::task::spawn_blocking(move || -> rusqlite::Result<()> {
                let conn = open(&db)?;
                let s = load(&conn);
                scan(&conn, &s)?;
                cleanup(&conn, &s)?;
                crate::vidcheck::check_pending(&conn, 2);
                Ok(())
            })
            .await;
        }
    });
    // Auto record: game sending telemetry → record; quiet for a while → stop ours.
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        let mut auto = false;
        let mut n = 0u32;
        loop {
            tick.tick().await;
            n += 1;
            if n % 5 == 1 {
                let db = app.db_path.clone();
                auto = tokio::task::spawn_blocking(move || open(&db).map(|c| load(&c).auto_record)).await.ok().and_then(|r| r.ok()).unwrap_or(false);
            }
            let quiet = app.live.lock().unwrap().last_rx.map_or(Duration::MAX, |t| t.elapsed());
            let o = OBS.lock().unwrap().clone();
            if !o.connected {
                continue;
            }
            if auto && !o.recording && quiet < Duration::from_secs(3) {
                OBS.lock().unwrap().started_by_us = true;
                send_cmd(Cmd::Start);
            } else if o.recording && o.started_by_us && quiet > AUTO_STOP_AFTER {
                send_cmd(Cmd::Stop);
            }
        }
    });
}

// ------------------------------------------------------------------ HTTP

type HttpErr = (StatusCode, String);

fn err500<E: std::fmt::Display>(e: E) -> HttpErr {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, HttpErr> + Send + 'static) -> Result<T, HttpErr> {
    tokio::task::spawn_blocking(f).await.map_err(err500)?
}

/// GET /api/video: settings, OBS connection, recordings and space used.
pub async fn status_http(State(app): State<crate::Shared>) -> Result<Json<Value>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let s = load(&conn);
        let recs = list(&conn).map_err(err500)?;
        let total: i64 = recs.iter().map(|r| r.bytes).sum();
        let laps: Vec<(i64, i64)> = conn
            .prepare("SELECT recorded_at - lap_ms, recorded_at FROM laps WHERE source = 'player'")
            .and_then(|mut st| st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .map_err(err500)?;
        let lap_counts: Vec<usize> = recs.iter().map(|r| laps.iter().filter(|(a, b)| find_for_lap(std::slice::from_ref(r), *a, *b).is_some()).count()).collect();
        let checks = crate::vidcheck::all(&conn);
        let rows: Vec<Value> = recs.iter().zip(lap_counts).map(|(r, n)| json!({ "rec": r, "laps": n, "check": checks.get(&r.id) })).collect();
        Ok(Json(json!({
            "settings": s,
            "has_password": s.obs_password.as_ref().is_some_and(|p| !p.is_empty()),
            "obs": OBS.lock().unwrap().clone(),
            "awake": crate::awake::status(),
            "total_bytes": total,
            "recordings": rows,
        })))
    })
    .await
}

/// PUT /api/video/settings. No `obs_password` = keep the stored one; "" clears it.
pub async fn settings_http(State(app): State<crate::Shared>, Json(body): Json<Value>) -> Result<Json<Settings>, HttpErr> {
    let db = app.db_path.clone();
    let s = blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let old = load(&conn);
        let mut s = merge_settings(&old, &body).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        if ![30, 60].contains(&s.fps) {
            return Err((StatusCode::BAD_REQUEST, "frame rate must be 30 or 60".into()));
        }
        if !(0.0..=100_000.0).contains(&s.limit_gb) {
            return Err((StatusCode::BAD_REQUEST, "limit must be 0–100000 GB".into()));
        }
        s.obs_password = s.obs_password.or(old.obs_password);
        save(&conn, &s).map_err(err500)?;
        Ok((s, (old.record_mic, old.fps)))
    })
    .await?;
    if (s.0.record_mic, s.0.fps) != s.1 {
        send_cmd(Cmd::ApplyOpts);
    }
    Ok(Json(s.0))
}

/// The stored settings with the fields present in `body` laid over them:
/// a field the page did not send keeps its value.
fn merge_settings(old: &Settings, body: &Value) -> Result<Settings, String> {
    let mut v = serde_json::to_value(old).map_err(|e| e.to_string())?;
    if let (Some(base), Some(over)) = (v.as_object_mut(), body.as_object()) {
        for (k, val) in over {
            base.insert(k.clone(), val.clone());
        }
    }
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// GET /api/video/lap/{id}: where this lap is in a recording.
pub async fn lap_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<Value>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let (end, lap_ms): (i64, i64) = conn
            .query_row("SELECT recorded_at, lap_ms FROM laps WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(err500)?
            .ok_or((StatusCode::NOT_FOUND, "no such lap".into()))?;
        let recs = list(&conn).map_err(err500)?;
        let r = find_for_lap(&recs, end - lap_ms, end).ok_or((StatusCode::NOT_FOUND, "no recording for this lap".into()))?;
        Ok(Json(json!({
            "recording_id": r.id,
            "url": format!("/api/video/file/{}", r.id),
            "lap_start_s": video_time_s(r, end - lap_ms),
            "duration_s": r.duration_ms.unwrap_or(0) as f64 / 1000.0,
            "offset_ms": r.offset_ms,
            "source": r.source,
        })))
    })
    .await
}

/// GET /api/video/recordings/{id}/laps: the player's laps in this recording,
/// each with `start_s`, where its timer reads 0 in the file.
pub async fn recording_laps_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<Value>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let rec = get(&conn, id).map_err(err500)?.ok_or((StatusCode::NOT_FOUND, "no such recording".into()))?;
        let (from, to) = (rec.start_ms, rec.end_ms());
        let mut rows: std::collections::HashMap<i64, Value> = std::collections::HashMap::new();
        let mut spans = Vec::new();
        conn.prepare(
            "SELECT id, recorded_at - lap_ms, recorded_at, lap_number, lap_ms, valid, kind, track, car FROM laps
             WHERE source = 'player' AND recorded_at > ?1 AND recorded_at - lap_ms < ?2",
        )
        .and_then(|mut st| {
            let it = st.query_map(params![from, to], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    json!({ "id": r.get::<_, i64>(0)?, "lap_number": r.get::<_, i64>(3)?, "lap_ms": r.get::<_, i64>(4)?,
                            "valid": r.get::<_, i64>(5)? != 0, "kind": r.get::<_, String>(6)?, "track": r.get::<_, String>(7)?, "car": r.get::<_, String>(8)? }),
                ))
            })?;
            for row in it {
                let (lid, a, b, v) = row?;
                spans.push((lid, a, b));
                rows.insert(lid, v);
            }
            Ok(())
        })
        .map_err(err500)?;
        let out: Vec<Value> = laps_in(&rec, &spans)
            .into_iter()
            .filter_map(|(lid, t)| {
                let mut v = rows.remove(&lid)?;
                v["start_s"] = json!(t);
                Some(v)
            })
            .collect();
        Ok(Json(Value::Array(out)))
    })
    .await
}

/// GET /api/video/file/{id}: the recording itself, with range requests for seeking.
pub async fn file_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>, req: Request<Body>) -> Response {
    use tower::ServiceExt;
    let db = app.db_path.clone();
    let rec = tokio::task::spawn_blocking(move || open(&db).ok().and_then(|c| get(&c, id).ok().flatten())).await.ok().flatten();
    let Some(rec) = rec else { return StatusCode::NOT_FOUND.into_response() };
    let p = PathBuf::from(&rec.path);
    // Chrome plays Matroska through its WebM demuxer; give it a type it accepts.
    let mime = match p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("mkv") | Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("flv") => "video/x-flv",
        _ => "video/mp4",
    };
    let Ok(r) = tower_http::services::ServeFile::new(&p).oneshot(req).await;
    let mut r = r.into_response();
    if r.status().is_success() {
        r.headers_mut().insert(axum::http::header::CONTENT_TYPE, axum::http::HeaderValue::from_static(mime));
    }
    r
}

#[derive(Deserialize)]
pub struct Patch {
    offset_ms: Option<i64>,
    keep: Option<bool>,
}

/// PUT /api/video/recordings/{id}: sync nudge and keep flag.
pub async fn patch_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>, Json(p): Json<Patch>) -> Result<Json<Recording>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        if let Some(o) = p.offset_ms {
            if o.abs() > 600_000 {
                return Err((StatusCode::BAD_REQUEST, "offset must be within ±10 min".into()));
            }
            conn.execute("UPDATE videos SET offset_ms = ?1 WHERE id = ?2", params![o, id]).map_err(err500)?;
        }
        if let Some(k) = p.keep {
            conn.execute("UPDATE videos SET keep = ?1 WHERE id = ?2", params![k as i64, id]).map_err(err500)?;
        }
        get(&conn, id).map_err(err500)?.map(Json).ok_or((StatusCode::NOT_FOUND, "no such recording".into()))
    })
    .await
}

/// DELETE /api/video/recordings/{id}: delete the file and forget it.
pub async fn delete_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>) -> Result<StatusCode, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let r = get(&conn, id).map_err(err500)?.ok_or((StatusCode::NOT_FOUND, "no such recording".into()))?;
        if Path::new(&r.path).exists() {
            std::fs::remove_file(&r.path).map_err(err500)?;
        }
        conn.execute("DELETE FROM videos WHERE id = ?1", [id]).map_err(err500)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[derive(Deserialize)]
pub struct Import {
    path: String,
    /// Unix ms of the first frame; absent = file creation time.
    start_ms: Option<i64>,
}

/// POST /api/video/import: register a file in the recording folder with a known start.
pub async fn import_http(State(app): State<crate::Shared>, Json(i): Json<Import>) -> Result<Json<Recording>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let s = load(&conn);
        let p = std::fs::canonicalize(&i.path).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        let dir = std::fs::canonicalize(&s.dir).map_err(|e| (StatusCode::BAD_REQUEST, format!("recording folder: {e}")))?;
        if !p.starts_with(&dir) || !is_video(&p) {
            return Err((StatusCode::BAD_REQUEST, "only video files inside the recording folder".into()));
        }
        let md = std::fs::metadata(&p).map_err(err500)?;
        let start = i.start_ms.or_else(|| ms_of(md.created())).ok_or((StatusCode::BAD_REQUEST, "give start_ms".into()))?;
        let duration = probe_duration_ms(&p).or_else(|| ms_of(md.modified()).map(|m| m - start));
        let id = upsert(&conn, p.to_str().unwrap_or_default(), start, duration, md.len() as i64, "import").map_err(err500)?;
        get(&conn, id).map_err(err500)?.map(Json).ok_or((StatusCode::NOT_FOUND, "gone".into()))
    })
    .await
}

/// POST /api/video/scan: look at the recording folder now.
pub async fn scan_http(State(app): State<crate::Shared>) -> Result<Json<Value>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let s = load(&conn);
        let added = scan(&conn, &s).map_err(err500)?;
        let deleted = cleanup(&conn, &s).map_err(err500)?;
        Ok(Json(json!({ "added": added, "deleted": deleted })))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(id: i64, start: i64, dur: i64, bytes: i64, keep: bool) -> Recording {
        Recording { id, path: format!("/v/{id}.mkv"), start_ms: start, duration_ms: Some(dur), bytes, source: "obs".into(), offset_ms: 0, keep }
    }

    #[test]
    fn lap_maps_into_its_recording() {
        let mut r = rec(1, 1_000_000, 600_000, 0, false);
        // Lap saved at 1_100_000 after 90 s: started at 1_010_000 = 10 s into the video.
        assert_eq!(video_time_s(&r, 1_100_000 - 90_000), 10.0);
        r.offset_ms = -120; // the nudge: video runs 120 ms early
        assert!((video_time_s(&r, 1_010_000) - 9.88).abs() < 1e-9);
    }

    #[test]
    fn finds_the_recording_holding_the_lap() {
        let recs = vec![rec(1, 0, 100_000, 0, false), rec(2, 200_000, 100_000, 0, false), rec(3, 290_000, 100_000, 0, false)];
        assert_eq!(find_for_lap(&recs, 210_000, 260_000).map(|r| r.id), Some(2));
        assert_eq!(find_for_lap(&recs, 150_000, 180_000), None, "between recordings");
        // Starts before recording 3 began, but recording 2 holds its start.
        assert_eq!(find_for_lap(&recs, 280_000, 330_000).map(|r| r.id), Some(2));
        // Recording began mid-lap: still the best there is.
        assert_eq!(find_for_lap(&recs, 190_000, 240_000).map(|r| r.id), Some(2));
        let mut unknown = rec(4, 0, 0, 0, false);
        unknown.duration_ms = None;
        assert_eq!(find_for_lap(&[unknown], 10, 20), None);
    }

    #[test]
    fn lists_the_laps_in_a_recording_in_order() {
        let mut r = rec(1, 100_000, 300_000, 0, false);
        r.offset_ms = 50;
        // (id, start, end): 7 before, 3 straddles the start, 5 and 4 inside, 9 after.
        let laps = [(7, 0, 90_000), (5, 250_000, 340_000), (3, 60_000, 150_000), (4, 160_000, 250_000), (9, 400_000, 490_000)];
        let got = laps_in(&r, &laps);
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), vec![3, 4, 5]);
        assert_eq!(got[0].1, 0.0, "a lap begun before the file starts at 0");
        assert!((got[1].1 - 60.05).abs() < 1e-9);
        assert!((got[2].1 - 150.05).abs() < 1e-9);
    }

    #[test]
    fn cleanup_deletes_oldest_until_under_limit_and_spares_kept() {
        let recs = vec![rec(1, 10, 1, 40, true), rec(2, 20, 1, 30, false), rec(3, 30, 1, 30, false), rec(4, 40, 1, 30, false)];
        assert_eq!(plan_cleanup(&recs, 200), Vec::<i64>::new());
        assert_eq!(plan_cleanup(&recs, 100), vec![2], "130 → 100");
        assert_eq!(plan_cleanup(&recs, 99), vec![2, 3], "130 → 70; 1 is kept");
        assert_eq!(plan_cleanup(&recs, 0), vec![2, 3, 4], "kept stays even over the limit");
    }

    #[test]
    fn start_uses_the_quickest_round_trip() {
        // True start 1000. OBS answers instantly in the middle of each round trip.
        let s = [(5000, 5400, 4200), (6000, 6010, 5005), (7000, 7100, 6050)];
        assert_eq!(start_from_samples(&s), Some(1000));
        assert_eq!(start_from_samples(&[]), None);
    }

    #[test]
    fn reads_obs_default_file_names() {
        let a = parse_obs_name("2026-12-03 18-04-05").unwrap();
        let b = parse_obs_name("2026-12-03 19-04-06").unwrap();
        assert_eq!(b - a, 3_601_000);
        assert_eq!(parse_obs_name("2026-12-03_18-04-05 replay"), Some(a));
        assert_eq!(parse_obs_name("my clip"), None);
        assert_eq!(parse_obs_name("2026/12/03 18-04-05"), None);
    }

    #[test]
    fn obs_auth_matches_the_protocol_example() {
        assert_eq!(b64(b"Man"), "TWFu");
        assert_eq!(b64(b"Ma"), "TWE=");
        assert_eq!(b64(b"M"), "TQ==");
        // Same steps as obs-websocket's reference client; checked against Python's hashlib/base64.
        assert_eq!(obs_auth("supersecretpassword", "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=", "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY="), "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=");
    }

    #[test]
    fn omitted_settings_keep_their_stored_value() {
        let old = Settings { record_mic: true, limit_gb: 50.0, ..Settings::default() };
        let s = merge_settings(&old, &json!({ "auto_record": true })).unwrap();
        assert!(s.record_mic && s.auto_record && s.limit_gb == 50.0);
        assert!(!merge_settings(&old, &json!({ "record_mic": false })).unwrap().record_mic);
        assert!(!Settings::default().record_mic, "off by default");
        assert_eq!(Settings::default().fps, 60);
    }

    #[test]
    fn mic_inputs_follow_the_setting() {
        let inputs = json!([
            { "inputName": "Mic/Aux", "inputKind": "pulse_input_capture" },
            { "inputName": "Desktop Audio", "inputKind": "pulse_output_capture" },
            { "inputName": "USB", "inputKind": "alsa_input_capture" },
            { "inputName": "Screen", "inputKind": "pipewire-screen-capture-source" }
        ]);
        let off = mic_mute_requests(&inputs, false, "m");
        let names: Vec<_> = off.iter().map(|r| (r["d"]["requestData"]["inputName"].as_str().unwrap(), r["d"]["requestData"]["inputMuted"].as_bool().unwrap())).collect();
        assert_eq!(names, [("Mic/Aux", true), ("USB", true)]);
        assert!(mic_mute_requests(&inputs, true, "m").iter().all(|r| r["d"]["requestData"]["inputMuted"] == false));
    }

    #[test]
    fn settings_keep_the_password_out_of_json_but_stored() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let s = Settings { obs_password: Some("pw".into()), ..Settings::default() };
        save(&conn, &s).unwrap();
        assert_eq!(load(&conn).obs_password.as_deref(), Some("pw"));
        assert!(!serde_json::to_string(&s).unwrap().contains("pw"));
    }

    #[test]
    fn scan_adds_settled_files_and_drops_missing() {
        let dir = std::env::temp_dir().join(format!("laptrace-video-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("2026-12-03 18-04-05.mkv");
        std::fs::write(&f, b"not really a video").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        // Make it look settled: an hour old.
        let old = std::time::SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(old).unwrap();
        let conn = store::open(Path::new(":memory:")).unwrap();
        create_table(&conn).unwrap();
        let s = Settings { dir: dir.to_string_lossy().into(), ..Settings::default() };
        assert_eq!(scan(&conn, &s).unwrap(), 1);
        assert_eq!(scan(&conn, &s).unwrap(), 0, "known already");
        let r = &list(&conn).unwrap()[0];
        assert_eq!((r.source.as_str(), r.bytes), ("file", 18));
        std::fs::remove_file(&f).unwrap();
        scan(&conn, &s).unwrap();
        assert!(list(&conn).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_removes_files_over_the_limit() {
        let dir = std::env::temp_dir().join(format!("laptrace-video-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = store::open(Path::new(":memory:")).unwrap();
        create_table(&conn).unwrap();
        for i in 0..3 {
            let p = dir.join(format!("{i}.mp4"));
            std::fs::write(&p, vec![0u8; 1000]).unwrap();
            upsert(&conn, p.to_str().unwrap(), i * 1000, Some(500), 1000, "obs").unwrap();
        }
        let s = Settings { dir: dir.to_string_lossy().into(), limit_gb: 2.5e-6, ..Settings::default() }; // 2500 bytes
        assert_eq!(cleanup(&conn, &s).unwrap(), 1);
        assert!(!dir.join("0.mp4").exists() && dir.join("1.mp4").exists());
        assert_eq!(cleanup(&conn, &Settings { cleanup: false, limit_gb: 1e-9, ..s }).unwrap(), 0, "cleanup off");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The fake OBS's clock: it only moves when the fake OBS moves it, so
    /// the test is exact whatever the OS timer resolution (#273: real sleeps
    /// of 3 ms took up to 15 ms on Windows CI).
    static FAKE_NOW: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    fn fake_now() -> i64 {
        FAKE_NOW.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn advance(ms: i64) {
        FAKE_NOW.fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }

    /// A fake OBS that started recording at a known moment: the measured
    /// start must land exactly on it. Each answer takes (before, after) ms
    /// around reading the duration; the lopsided slow ones would pull the
    /// start off, so this also checks the quickest round trip is the one used.
    #[tokio::test]
    async fn measures_the_start_against_a_fake_obs() {
        use tokio::net::TcpListener;
        const DELAYS: [(i64, i64); START_SAMPLES] = [(40, 5), (3, 3), (2, 30), (25, 25), (60, 1)];
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        FAKE_NOW.store(1_764_800_000_000, std::sync::atomic::Ordering::SeqCst);
        let true_start = fake_now() - 7_345;
        let out = std::env::temp_dir().join(format!("laptrace-fakeobs-{}.mkv", std::process::id()));
        std::fs::write(&out, b"x").unwrap();
        let out_s = out.to_string_lossy().to_string();
        let server = tokio::spawn(async move {
            let (sock, _) = l.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
            let salt = "c2FsdA==";
            let challenge = "Y2hhbGxlbmdl";
            ws.send(Message::Text(json!({"op":0,"d":{"obsWebSocketVersion":"5.6.3","rpcVersion":1,"authentication":{"salt":salt,"challenge":challenge}}}).to_string().into())).await.unwrap();
            let id: Value = match ws.next().await.unwrap().unwrap() { Message::Text(t) => serde_json::from_str(&t).unwrap(), m => panic!("{m:?}") };
            assert_eq!(id["d"]["authentication"], obs_auth("pw", salt, challenge));
            ws.send(Message::Text(json!({"op":2,"d":{"negotiatedRpcVersion":1}}).to_string().into())).await.unwrap();
            let mut answered = 0;
            while let Some(Ok(Message::Text(t))) = ws.next().await {
                let v: Value = serde_json::from_str(&t).unwrap();
                if v["d"]["requestType"] == "GetRecordStatus" {
                    let (before, after) = DELAYS[answered];
                    advance(before);
                    let dur = fake_now() - true_start;
                    advance(after);
                    ws.send(Message::Text(json!({"op":7,"d":{"requestType":"GetRecordStatus","requestId":v["d"]["requestId"],"requestStatus":{"result":true,"code":100},
                        "responseData":{"outputActive":true,"outputPaused":false,"outputDuration":dur}}}).to_string().into())).await.unwrap();
                    answered += 1;
                    if answered == START_SAMPLES {
                        ws.send(Message::Text(json!({"op":5,"d":{"eventType":"RecordStateChanged","eventIntent":64,"eventData":{"outputActive":false,"outputState":"OBS_WEBSOCKET_OUTPUT_STOPPED","outputPath":out_s}}}).to_string().into())).await.unwrap();
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        break;
                    }
                }
            }
        });
        let db = std::env::temp_dir().join(format!("laptrace-fakeobs-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);
        // Schema and WAL in place before the session, so the register's own
        // open has nothing to write and the polling reads below never race it.
        drop(open(&db).unwrap());
        let (_tx, mut rx) = mpsc::unbounded_channel();
        let r = obs_session(db.clone(), format!("ws://127.0.0.1:{port}"), Some("pw".into()), &mut rx, fake_now).await;
        assert!(r.is_err(), "ends when the fake OBS hangs up");
        server.await.unwrap();
        // The file is registered on a blocking task: wait for it (a fixed
        // 200 ms was too short under Wine), up to 10 s, reading only.
        let reader = Connection::open(&db).unwrap();
        reader.busy_timeout(Duration::from_secs(5)).unwrap();
        let mut recs = Vec::new();
        for _ in 0..200 {
            recs = list(&reader).unwrap();
            if !recs.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(recs.len(), 1);
        let err = recs[0].start_ms - true_start;
        assert_eq!(err, 0, "measured start off by {err} ms");
        assert_eq!(recs[0].source, "obs");
        drop(reader);
        let _ = std::fs::remove_file(&out);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
        }
    }

    /// Starting a recording mutes (or unmutes) the microphone inputs first and
    /// never touches desktop audio. The fake OBS lists the requests it sees.
    async fn requests_for_start(record_mic: bool) -> Vec<(String, Value)> {
        requests_with_obs(record_mic, None, true).await
    }

    /// `obs_fps` is what GetVideoSettings reports. SetVideoSettings is answered
    /// (with `set_ok`) only after a pause in which nothing may ask to record;
    /// the answer shows up in the list as "fps-answered".
    async fn requests_with_obs(record_mic: bool, obs_fps: Option<u32>, set_ok: bool) -> Vec<(String, Value)> {
        use tokio::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (sock, _) = l.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
            let mut early = std::collections::VecDeque::new();
            ws.send(Message::Text(json!({"op":0,"d":{"obsWebSocketVersion":"5.6.3","rpcVersion":1}}).to_string().into())).await.unwrap();
            let _ = ws.next().await;
            ws.send(Message::Text(json!({"op":2,"d":{"negotiatedRpcVersion":1}}).to_string().into())).await.unwrap();
            let mut seen = Vec::new();
            loop {
                let t = match early.pop_front() {
                    Some(t) => t,
                    None => match ws.next().await { Some(Ok(Message::Text(t))) => t, _ => break },
                };
                let v: Value = serde_json::from_str(&t).unwrap();
                let d = &v["d"];
                let kind = d["requestType"].as_str().unwrap_or("").to_string();
                if kind == "GetRecordStatus" {
                    continue; // unanswered: an answer would touch the shared OBS state other tests read
                }
                seen.push((kind.clone(), d["requestData"].clone()));
                let data = if kind == "GetInputList" {
                    json!({"inputs":[
                        {"inputName":"Mic/Aux","inputKind":"pulse_input_capture"},
                        {"inputName":"Desktop Audio","inputKind":"pulse_output_capture"},
                        {"inputName":"Screen","inputKind":"pipewire-screen-capture-source"}]})
                } else if kind == "GetVideoSettings" {
                    obs_fps.map_or(json!({}), |f| json!({"fpsNumerator":f,"fpsDenominator":1}))
                } else { json!({}) };
                let mut ok = true;
                if kind == "SetVideoSettings" {
                    ok = set_ok;
                    while let Ok(Some(Ok(Message::Text(t)))) = tokio::time::timeout(Duration::from_millis(200), ws.next()).await {
                        assert!(!t.as_str().contains("StartRecord"), "StartRecord before the fps-set answer");
                        early.push_back(t);
                    }
                    seen.push(("fps-answered".into(), Value::Null));
                }
                ws.send(Message::Text(json!({"op":7,"d":{"requestType":kind,"requestId":d["requestId"],"requestStatus":{"result":ok,"code":if ok { 100 } else { 500 }},"responseData":data}}).to_string().into())).await.unwrap();
                if kind == "StartRecord" {
                    break;
                }
            }
            // Hold the socket open so the session cannot end before the test reads.
            tokio::time::sleep(Duration::from_millis(300)).await;
            seen
        });
        let db = std::env::temp_dir().join(format!("laptrace-mic-{}-{port}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);
        let conn = open(&db).unwrap();
        save(&conn, &Settings { record_mic, fps: if record_mic { 30 } else { 60 }, ..Settings::default() }).unwrap();
        drop(conn);
        let (tx, mut rx) = mpsc::unbounded_channel();
        tx.send(Cmd::Start).unwrap();
        let sess = obs_session(db.clone(), format!("ws://127.0.0.1:{port}"), None, &mut rx, fake_now);
        let seen = tokio::select! {
            biased; // the fake hanging up ends the session too: the fake's answer wins
            s = server => s.unwrap(),
            r = sess => panic!("session ended first: {r:?}"),
            _ = tokio::time::sleep(Duration::from_secs(10)) => panic!("timed out"),
        };
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", db.display()));
        }
        seen
    }

    #[tokio::test]
    async fn start_mutes_the_microphone_unless_recording_it() {
        let off = requests_for_start(false).await;
        let mut mutes: Vec<_> = off.iter().filter(|(k, _)| k == "SetInputMute").map(|(_, d)| d.clone()).collect();
        mutes.dedup(); // once on connect, once for the start
        assert_eq!(mutes, [json!({"inputName":"Mic/Aux","inputMuted":true})]);
        let pos = |k: &str| off.iter().position(|(n, _)| n == k).unwrap();
        let fps = |v: &[(String, Value)]| v.iter().filter(|(k, _)| k == "SetVideoSettings").map(|(_, d)| d.clone()).last();
        assert_eq!(fps(&off), Some(json!({"fpsNumerator":60,"fpsDenominator":1})));
        assert_eq!(fps(&requests_for_start(true).await), Some(json!({"fpsNumerator":30,"fpsDenominator":1})));
        assert!(off.iter().rposition(|(n, _)| n == "SetInputMute").unwrap() < pos("StartRecord"), "mute before recording: {off:?}");
        let on = requests_for_start(true).await;
        let mut mutes: Vec<_> = on.iter().filter(|(k, _)| k == "SetInputMute").map(|(_, d)| d.clone()).collect();
        mutes.dedup();
        assert_eq!(mutes, [json!({"inputName":"Mic/Aux","inputMuted":false})]);
    }

    #[tokio::test]
    async fn start_record_waits_for_the_frame_rate_answer() {
        for set_ok in [true, false] {
            let seen = requests_with_obs(false, Some(30), set_ok).await;
            let pos = |k: &str| seen.iter().position(|(n, _)| n == k).unwrap();
            assert!(pos("GetVideoSettings") < pos("SetVideoSettings"), "{seen:?}");
            assert!(pos("fps-answered") < pos("StartRecord"), "{seen:?}");
            assert!(pos("SetInputMute") < pos("StartRecord"), "{seen:?}");
        }
    }

    #[tokio::test]
    async fn matching_frame_rate_is_left_alone() {
        let seen = requests_with_obs(false, Some(60), true).await;
        assert!(seen.iter().all(|(n, _)| n != "SetVideoSettings"), "{seen:?}");
        let pos = |k: &str| seen.iter().position(|(n, _)| n == k).unwrap();
        assert!(pos("GetVideoSettings") < pos("StartRecord"), "{seen:?}");
        assert!(pos("SetInputMute") < pos("StartRecord"), "{seen:?}");
    }
}
