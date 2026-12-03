//! Session summary on the iPhone (#72): when a session ends, one short push
//! through an ntfy-compatible server (plain-text POST to `<server>/<topic>`
//! with Title, Click and Tags headers), which the ntfy iOS app shows.
//!
//! - **Session end**, once laps were driven since the last summary: the car
//!   in the pits and stopped for `PIT_STOP_MS`, the game silent for
//!   `GONE_MS`, or `IDLE_MS` without a new lap.
//! - **Summary**: track and car, laps, best and the PB change, the corners
//!   the coach sorted (#49, reported by `practice` through `corner_sorted`),
//!   the cold pressure change for the last stint (#51), and goals (#70, none
//!   until that lands).
//! - **Settings** (settings table, key `notify`): off by default, server
//!   (default https://ntfy.sh), topic, and the site address the push links
//!   to. Nothing is sent anywhere else, and nothing at all while it is off.

use crate::engineer::fmt_lap;
use crate::pressure::{self, Advice};
use crate::sessions::{self, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// In the pits and stopped this long ends the session.
pub const PIT_STOP_MS: u64 = 2 * 60 * 1000;
/// No telemetry this long (game closed) ends the session.
pub const GONE_MS: u64 = 30 * 1000;
/// No new lap this long ends the session.
pub const IDLE_MS: u64 = 10 * 60 * 1000;
/// Below this the car is stopped (km/h).
const STOPPED_KMH: f32 = 2.0;
const SETTING: &str = "notify";

// ------------------------------------------------------------------ detection

/// One reading of the live state, every few seconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tick {
    pub now_ms: u64,
    /// Time since the last telemetry packet; None before any.
    pub rx_age_ms: Option<u64>,
    pub in_pit: bool,
    pub speed_kmh: f32,
    /// Player laps finished since the server started.
    pub laps: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Pits,
    Gone,
    Idle,
}

impl End {
    pub fn why(self) -> &'static str {
        match self {
            End::Pits => "back in the pits",
            End::Gone => "game closed",
            End::Idle => "no lap for 10 min",
        }
    }
}

#[derive(Default)]
pub struct Detector {
    /// Lap count at the last summary (or at start).
    baseline: Option<u32>,
    last_laps: u32,
    last_lap_ms: u64,
    stopped_since: Option<u64>,
}

impl Detector {
    pub fn tick(&mut self, t: &Tick) -> Option<End> {
        let base = *self.baseline.get_or_insert(t.laps);
        if t.laps != self.last_laps {
            self.last_laps = t.laps;
            self.last_lap_ms = t.now_ms;
        }
        if t.laps <= base {
            self.stopped_since = None;
            return None;
        }
        let gone = t.rx_age_ms.is_none_or(|a| a >= GONE_MS);
        let end = if gone {
            Some(End::Gone)
        } else if t.in_pit && t.speed_kmh < STOPPED_KMH {
            let since = *self.stopped_since.get_or_insert(t.now_ms);
            (t.now_ms - since >= PIT_STOP_MS).then_some(End::Pits)
        } else {
            self.stopped_since = None;
            None
        };
        let end = end.or_else(|| (t.now_ms - self.last_lap_ms >= IDLE_MS).then_some(End::Idle));
        if end.is_some() {
            self.baseline = Some(t.laps);
            self.stopped_since = None;
        }
        end
    }
}

/// Corners the coach sorted since the last summary: (turn, seconds gained).
fn sorted_log() -> &'static Mutex<Vec<(u32, f32)>> {
    static LOG: Mutex<Vec<(u32, f32)>> = Mutex::new(Vec::new());
    &LOG
}

/// Called by the practice coach when a focus corner is sorted.
pub fn corner_sorted(turn: u32, gained_s: f32) {
    let mut l = sorted_log().lock().unwrap();
    if l.len() < 50 {
        l.push((turn, gained_s));
    }
}

// ------------------------------------------------------------------ the message

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Goal {
    pub text: String,
    pub met: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Summary {
    pub title: String,
    pub body: String,
    pub click: String,
    pub tags: String,
}

/// "ks_ferrari_296_gt3" → "Ferrari 296 GT3" (as web/src/api.ts `pretty`).
pub fn pretty(id: &str) -> String {
    let mut s = id;
    for p in ["ks_", "rt_", "rss_", "vrc_", "urd_", "acf_"] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest;
            break;
        }
    }
    s.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            if w.len() <= 3 && w.chars().any(|c| c.is_ascii_digit()) {
                w.to_uppercase()
            } else {
                let mut c = w.chars();
                c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn secs(ms: i32) -> String {
    format!("{:.3}", ms.abs() as f32 / 1000.0)
}

/// The push for a session: `s` its laps (oldest first), `all` every player lap.
pub fn compose(s: &[&PlayerLap], all: &[PlayerLap], sorted: &[(u32, f32)], psi: Option<&Advice>, goals: &[Goal], link_base: &str) -> Summary {
    let first = s[0];
    let mut place = pretty(&first.track);
    if !first.layout.is_empty() && !first.track.ends_with(&first.layout) {
        place += &format!(" {}", pretty(&first.layout));
    }
    let title = format!("{place} - {}", pretty(&first.car));
    let st = sessions::stats(s.iter().copied());
    let valid = s.iter().filter(|l| l.counts()).count();
    let mut lines = Vec::new();
    let laps = if s.len() == 1 { "1 lap".to_string() } else { format!("{} laps", s.len()) };
    lines.push(match st.best_ms {
        Some(b) => format!("{laps}, {valid} valid · best {}", fmt_lap(b)),
        None => format!("{laps}, none valid"),
    });
    // PB before this session: same car/track, finished before its first lap started.
    let start = first.recorded_at - first.lap_ms as i64;
    let pb_before = sessions::stats(all.iter().filter(|l| l.combo() == first.combo() && l.recorded_at <= start)).best_ms;
    let mut tags = vec!["checkered_flag"];
    match (st.best_ms, pb_before) {
        (Some(b), Some(pb)) if b < pb => {
            lines.push(format!("New PB {} (−{})", fmt_lap(b), secs(pb - b)));
            tags.push("trophy");
        }
        (Some(b), None) => {
            lines.push(format!("First PB {}", fmt_lap(b)));
            tags.push("trophy");
        }
        (Some(b), Some(pb)) => lines.push(format!("PB {} · best +{}", fmt_lap(pb), secs(b - pb))),
        (None, _) => {}
    }
    if !sorted.is_empty() {
        let v: Vec<String> = sorted.iter().map(|(n, g)| format!("turn {n} (−{g:.2} s)")).collect();
        lines.push(format!("Sorted: {}", v.join(", ")));
    }
    if let Some(a) = psi {
        if a.change.iter().any(Option::is_some) {
            lines.push(pressure::debrief(a).0);
        } else {
            lines.push("Pressures on target".into());
        }
    }
    for g in goals {
        lines.push(format!("Goal {}: {}", if g.met { "met" } else { "missed" }, g.text));
    }
    Summary { title, body: lines.join("\n"), click: format!("{}/#/sessions/{}", link_base.trim_end_matches('/'), first.id), tags: tags.join(",") }
}

/// The summary of the session with key `key`, or of the newest session when
/// None; None when there is no such session.
pub fn summary_for(conn: &rusqlite::Connection, db: &std::path::Path, key: Option<i64>, sorted: &[(u32, f32)], link_base: &str) -> Option<(i64, Summary)> {
    let all = store::player_laps(conn).ok()?;
    let groups = sessions::group_sessions(&all, SESSION_GAP_MS);
    let s = match key {
        Some(k) => groups.iter().find(|s| s[0].id == k)?,
        None => groups.first()?,
    };
    let psi = pressure::for_session(s, pressure::target(db, &s[0].game, &s[0].car)).advice;
    let end_ms = s.last().map_or(0, |l| l.recorded_at);
    Some((end_ms, compose(s, &all, sorted, psi.as_ref(), &[], link_base)))
}

// ------------------------------------------------------------------ settings and sending

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_server")]
    pub server: String,
    #[serde(default)]
    pub topic: String,
    /// The site address the push opens (empty = this machine's name).
    #[serde(default)]
    pub link: String,
}

fn default_server() -> String {
    "https://ntfy.sh".into()
}

impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: false, server: default_server(), topic: String::new(), link: String::new() }
    }
}

impl Settings {
    /// What is wrong with the settings for sending, if anything.
    pub fn problem(&self) -> Option<&'static str> {
        let s = self.server.trim();
        if !(s.starts_with("https://") || s.starts_with("http://")) || s.len() < 10 {
            return Some("Server must be an http:// or https:// address");
        }
        let t = self.topic.trim();
        if t.is_empty() {
            return Some("Pick a topic");
        }
        if t.len() > 64 || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Some("Topic: letters, digits, - and _ only (max 64)");
        }
        None
    }

    pub fn url(&self) -> String {
        format!("{}/{}", self.server.trim().trim_end_matches('/'), self.topic.trim())
    }
}

/// Stored settings, defaults when none.
pub fn load(conn: &rusqlite::Connection) -> Settings {
    store::setting(conn, SETTING).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

/// `http://<host>.local:<port>`: how the iPhone reaches this machine on the home network.
pub fn default_link(port: u16) -> String {
    let host = Some(crate::platform::hostname()).filter(|h| !h.is_empty()).unwrap_or_else(|| "localhost".into());
    let host = if host.contains('.') || host == "localhost" { host } else { format!("{host}.local") };
    format!("http://{host}:{port}")
}

fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A header value as is when plain ASCII, else RFC 2047 encoded (ntfy decodes it).
pub fn header_value(v: &str) -> String {
    let v = v.replace(['\r', '\n'], " ");
    if v.is_ascii() {
        v
    } else {
        format!("=?UTF-8?B?{}?=", base64(v.as_bytes()))
    }
}

/// POST the summary (curl, so no TLS stack in the server). Blocking.
pub fn send(s: &Settings, m: &Summary) -> Result<(), String> {
    if let Some(p) = s.problem() {
        return Err(p.into());
    }
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("curl")
        .args(["-sS", "--max-time", "15", "-o", "/dev/null", "-w", "%{http_code}", "-X", "POST"])
        .args(["-H", &format!("Title: {}", header_value(&m.title))])
        .args(["-H", &format!("Click: {}", header_value(&m.click))])
        .args(["-H", &format!("Tags: {}", header_value(&m.tags))])
        .args(["-H", "Content-Type: text/plain; charset=utf-8", "--data-binary", "@-", &s.url()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    child.stdin.take().unwrap().write_all(m.body.as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let code = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && code.starts_with('2') {
        Ok(())
    } else if code.is_empty() || code == "000" {
        Err(format!("could not reach {}: {}", s.server.trim(), String::from_utf8_lossy(&out.stderr).trim()))
    } else {
        Err(format!("{} answered HTTP {code}", s.server.trim()))
    }
}

// ------------------------------------------------------------------ live loop and routes

static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();

fn link_of(s: &Settings) -> String {
    if s.link.trim().is_empty() { default_link(*PORT.get().unwrap_or(&8420)) } else { s.link.trim().to_string() }
}

/// Watches the live state for a session end and sends its summary.
pub fn spawn(app: crate::Shared, http_port: u16) {
    let _ = PORT.set(http_port);
    tokio::spawn(async move {
        let start = Instant::now();
        let mut det = Detector::default();
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tick.tick().await;
            let t = {
                let l = app.live.lock().unwrap();
                Tick {
                    now_ms: start.elapsed().as_millis() as u64,
                    rx_age_ms: l.last_rx.map(|r| r.elapsed().as_millis() as u64),
                    in_pit: l.graphics.as_ref().is_some_and(|g| g.is_in_pit != 0),
                    speed_kmh: l.physics.as_ref().map_or(0.0, |p| p.speed_kmh),
                    laps: l.recorder.laps_recorded,
                }
            };
            let Some(end) = det.tick(&t) else { continue };
            let sorted = std::mem::take(&mut *sorted_log().lock().unwrap());
            let db = app.db_path.clone();
            tokio::task::spawn_blocking(move || {
                // Let the writer store the last lap first.
                std::thread::sleep(Duration::from_secs(3));
                let Ok(conn) = store::open(&db) else { return };
                let s = load(&conn);
                if !s.enabled {
                    return;
                }
                let Some((end_ms, mut m)) = summary_for(&conn, &db, None, &sorted, &link_of(&s)) else { return };
                m.body += &crate::mastery::push_lines(&conn);
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
                if now - end_ms > 2 * IDLE_MS as i64 {
                    return; // the newest session is an old one: nothing was stored this time
                }
                match send(&s, &m) {
                    Ok(()) => eprintln!("laptrace-server: session summary sent ({})", end.why()),
                    Err(e) => eprintln!("laptrace-server: session summary not sent: {e}"),
                }
            });
        }
    });
}

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/notify/settings", get(settings_get).put(settings_put))
        .route("/api/notify/test", post(test))
        .route("/api/notify/preview", get(preview_latest))
        .route("/api/notify/preview/{key}", get(preview))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, StatusCode> + Send + 'static) -> Result<T, StatusCode> {
    tokio::task::spawn_blocking(f).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(Serialize)]
struct SettingsOut {
    #[serde(flatten)]
    s: Settings,
    /// The link used when `link` is empty.
    default_link: String,
}

async fn settings_get(State(app): State<crate::Shared>) -> Result<Json<SettingsOut>, StatusCode> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(SettingsOut { s: load(&conn), default_link: link_of(&Settings::default()) }))
    })
    .await
}

async fn settings_put(State(app): State<crate::Shared>, Json(s): Json<Settings>) -> Result<Json<SettingsOut>, (StatusCode, String)> {
    if s.enabled {
        if let Some(p) = s.problem() {
            return Err((StatusCode::BAD_REQUEST, p.into()));
        }
    }
    let db = app.db_path.clone();
    let json = serde_json::to_string(&s).unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&db).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        store::set_setting(&conn, SETTING, &json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(SettingsOut { s, default_link: link_of(&Settings::default()) }))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// POST /api/notify/test with the settings to try (sent even when off).
async fn test(Json(s): Json<Settings>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let m = Summary {
        title: "laptrace".into(),
        body: "Test: session summaries will arrive here.".into(),
        click: format!("{}/#/sessions", link_of(&s).trim_end_matches('/')),
        tags: "checkered_flag".into(),
    };
    tokio::task::spawn_blocking(move || send(&s, &m))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(|()| Json(serde_json::json!({ "ok": true })))
        .map_err(|e| (StatusCode::BAD_GATEWAY, e))
}

/// The message a session would send (without the coach's corners, which are live only).
async fn preview(State(app): State<crate::Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<Summary>, StatusCode> {
    preview_of(app, Some(key)).await
}

async fn preview_latest(State(app): State<crate::Shared>) -> Result<Json<Summary>, StatusCode> {
    preview_of(app, None).await
}

async fn preview_of(app: crate::Shared, key: Option<i64>) -> Result<Json<Summary>, StatusCode> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let link = link_of(&load(&conn));
        summary_for(&conn, &db, key, &[], &link).map(|(_, m)| Json(m)).ok_or(StatusCode::NOT_FOUND)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60 * 1000;

    fn t(now_ms: u64, laps: u32, in_pit: bool, speed: f32) -> Tick {
        Tick { now_ms, rx_age_ms: Some(10), in_pit, speed_kmh: speed, laps }
    }

    #[test]
    fn nothing_before_a_lap_is_driven() {
        let mut d = Detector::default();
        assert_eq!(d.tick(&t(0, 3, true, 0.0)), None, "laps from before the start do not count");
        assert_eq!(d.tick(&t(5 * MIN, 3, true, 0.0)), None);
        assert_eq!(d.tick(&Tick { rx_age_ms: None, ..t(20 * MIN, 3, false, 0.0) }), None);
    }

    #[test]
    fn ends_after_two_minutes_stopped_in_the_pits() {
        let mut d = Detector::default();
        d.tick(&t(0, 0, false, 200.0));
        assert_eq!(d.tick(&t(MIN, 1, false, 200.0)), None);
        assert_eq!(d.tick(&t(2 * MIN, 1, true, 40.0)), None, "pit lane, still rolling");
        assert_eq!(d.tick(&t(2 * MIN + 5000, 1, true, 0.0)), None);
        assert_eq!(d.tick(&t(4 * MIN, 1, true, 0.0)), None, "1:55 stopped");
        assert_eq!(d.tick(&t(4 * MIN + 5000, 1, true, 0.0)), Some(End::Pits));
        assert_eq!(d.tick(&t(6 * MIN, 1, true, 0.0)), None, "only once");
        // Out again: a new session after the next lap.
        assert_eq!(d.tick(&t(7 * MIN, 2, false, 150.0)), None);
        assert_eq!(d.tick(&t(8 * MIN, 2, true, 0.0)), None);
        assert_eq!(d.tick(&t(10 * MIN, 2, true, 0.0)), Some(End::Pits));
    }

    #[test]
    fn leaving_the_box_resets_the_clock() {
        let mut d = Detector::default();
        d.tick(&t(0, 0, false, 0.0));
        d.tick(&t(MIN, 1, true, 0.0));
        d.tick(&t(2 * MIN, 1, false, 60.0));
        assert_eq!(d.tick(&t(2 * MIN + 5000, 1, true, 0.0)), None);
        assert_eq!(d.tick(&t(4 * MIN, 1, true, 0.0)), None);
        assert_eq!(d.tick(&t(4 * MIN + 5000, 1, true, 0.0)), Some(End::Pits));
    }

    #[test]
    fn ends_when_the_game_goes_quiet() {
        let mut d = Detector::default();
        d.tick(&t(0, 0, false, 0.0));
        d.tick(&t(MIN, 2, false, 200.0));
        assert_eq!(d.tick(&Tick { rx_age_ms: Some(5_000), ..t(MIN + 5000, 2, false, 0.0) }), None, "a hiccup");
        assert_eq!(d.tick(&Tick { rx_age_ms: Some(GONE_MS), ..t(MIN + 30_000, 2, false, 0.0) }), Some(End::Gone));
    }

    #[test]
    fn ends_after_ten_minutes_without_a_lap() {
        let mut d = Detector::default();
        d.tick(&t(0, 0, false, 0.0));
        d.tick(&t(MIN, 1, false, 100.0));
        assert_eq!(d.tick(&t(10 * MIN, 1, false, 100.0)), None);
        assert_eq!(d.tick(&t(11 * MIN, 1, false, 100.0)), Some(End::Idle));
    }

    fn lap(id: i64, end_min: i64, ms: i32, valid: bool) -> PlayerLap {
        PlayerLap {
            id,
            game: "ac".into(),
            track: "ks_kyalami".into(),
            layout: String::new(),
            car: "ks_ferrari_296_gt3".into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 4500.0,
            recorded_at: end_min * 60_000,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn advice(change: [Option<f32>; 4]) -> Advice {
        Advice { window: pressure::Window::default(), target: 27.5, hot: [26.0; 4], change, laps: vec![] }
    }

    #[test]
    fn new_pb_sorted_corner_and_pressures() {
        let all = vec![lap(1, 0, 113_000, true), lap(2, 100, 112_900, true), lap(3, 102, 112_300, true), lap(4, 104, 112_500, false)];
        let s: Vec<&PlayerLap> = all[1..].iter().collect();
        let a = advice([Some(2.0), Some(2.0), None, None]);
        let m = compose(&s, &all, &[(7, 0.31)], Some(&a), &[], "http://gamepc.local:8420/");
        assert_eq!(m.title, "Kyalami - Ferrari 296 GT3");
        assert_eq!(m.click, "http://gamepc.local:8420/#/sessions/2");
        assert_eq!(m.tags, "checkered_flag,trophy");
        let lines: Vec<&str> = m.body.lines().collect();
        assert_eq!(lines[0], "3 laps, 2 valid · best 1:52.300");
        assert_eq!(lines[1], "New PB 1:52.300 (−0.700)");
        assert_eq!(lines[2], "Sorted: turn 7 (−0.31 s)");
        assert!(lines[3].starts_with("Cold psi for 27.5 hot: FL +2.0 FR +2.0 RL ok RR ok"), "{}", lines[3]);
    }

    #[test]
    fn slower_than_pb_first_pb_and_goals() {
        let all = vec![lap(1, 0, 112_000, true), lap(2, 100, 112_400, true)];
        let s: Vec<&PlayerLap> = all[1..].iter().collect();
        let m = compose(&s, &all, &[], Some(&advice([None; 4])), &[Goal { text: "1:52.0".into(), met: false }], "http://x:1");
        assert_eq!(m.body, "1 lap, 1 valid · best 1:52.400\nPB 1:52.000 · best +0.400\nPressures on target\nGoal missed: 1:52.0");
        assert_eq!(m.tags, "checkered_flag");

        let first = vec![lap(5, 0, 90_000, true)];
        let s: Vec<&PlayerLap> = first.iter().collect();
        let m = compose(&s, &first, &[], None, &[], "http://x:1");
        assert_eq!(m.body, "1 lap, 1 valid · best 1:30.000\nFirst PB 1:30.000");

        let bad = vec![lap(6, 0, 90_000, false)];
        let s: Vec<&PlayerLap> = bad.iter().collect();
        assert_eq!(compose(&s, &bad, &[], None, &[], "").body, "1 lap, none valid");
    }

    #[test]
    fn layout_joins_the_track() {
        let mut l = lap(1, 0, 90_000, true);
        l.track = "ks_nordschleife".into();
        l.layout = "endurance".into();
        let all = vec![l];
        let s: Vec<&PlayerLap> = all.iter().collect();
        assert_eq!(compose(&s, &all, &[], None, &[], "").title, "Nordschleife Endurance - Ferrari 296 GT3");
    }

    #[test]
    fn settings_check() {
        let mut s = Settings::default();
        assert!(!s.enabled);
        assert_eq!(s.problem(), Some("Pick a topic"));
        s.topic = "laptrace-Xk3_9q".into();
        assert_eq!(s.problem(), None);
        assert_eq!(s.url(), "https://ntfy.sh/laptrace-Xk3_9q");
        s.server = "https://ntfy.example.org/ ".into();
        assert_eq!(s.url(), "https://ntfy.example.org/laptrace-Xk3_9q");
        s.topic = "a/b".into();
        assert!(s.problem().is_some());
        s.topic = "ok".into();
        s.server = "ntfy.sh".into();
        assert!(s.problem().is_some());
        let old: Settings = serde_json::from_str(r#"{"topic":"t"}"#).unwrap();
        assert_eq!(old.server, "https://ntfy.sh");
    }

    #[test]
    fn headers_stay_ascii() {
        assert_eq!(header_value("laptrace"), "laptrace");
        assert_eq!(header_value("a\nb"), "a b");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(header_value("Kyalami · 296"), format!("=?UTF-8?B?{}?=", base64("Kyalami · 296".as_bytes())));
    }

    #[test]
    fn pretty_names() {
        assert_eq!(pretty("ks_laguna_seca"), "Laguna Seca");
        assert_eq!(pretty("ks_porsche_911_gt3_rs"), "Porsche 911 GT3 Rs");
    }
}
