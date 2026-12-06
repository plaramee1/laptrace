//! The RL driver's arm switch (#98 phase 2).
//!
//! `ml/laptrace_ml/drive.py` drives the real car through a virtual gamepad.
//! It needs two things to drive: its own `--arm` flag, and this switch armed
//! from the web (the "RL driver" page). The switch:
//!
//! * **Arm** starts a countdown (`COUNTDOWN_S`, time to click into the game),
//!   then stays armed for at most the session time asked for (`MAX_S` cap).
//! * **Stop**, the time running out, the game window losing focus while
//!   armed, or the driver reporting that it disarmed itself turn it off, with
//!   the reason kept for the page.
//! * The driver posts a heartbeat several times a second
//!   (`POST /api/mldrive/heartbeat`) and is told `armed`, why not, and whether
//!   the game window has focus. A driver that hears nothing disarms itself.
//!
//! * Since the page runs the driver itself (mlproc.rs), **Arm** also starts
//!   `drive live --arm`, and Stop ends it after its neutral release. Once armed
//!   the driver waits for the car to be ready (out of the pits, on the line,
//!   40 km/h, hands off) and reports `waiting`; the session time is the wait
//!   budget until it takes over, then starts again for the drive itself.
//!
//! Focus is KWin's active window (crate::evoinput::active_window), probed only
//! while the switch is arming or armed. laptrace's own pit wall window (the
//! launcher's Chromium app, [`is_pitwall_window`]) counts as focused: it is
//! not a person (#357). Nothing here touches the game or any input device.

use crate::evoinput::{self, Window};
use crate::mlproc;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Seconds between Arm and the driver being allowed to drive.
pub const COUNTDOWN_S: u64 = 5;
/// Default and largest session length (seconds).
pub const DEFAULT_S: u64 = 120;
pub const MAX_S: u64 = 600;
/// A focus answer older than this is unknown.
const FOCUS_FRESH: Duration = Duration::from_secs(2);
/// The driver counts as running while its heartbeats are this recent.
const DRIVER_FRESH: Duration = Duration::from_secs(2);
const FOCUS_EVERY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Off,
    Arming { go_at: Instant, until: Instant },
    /// `engaged`: the driver has taken over (its time limit restarted then).
    Armed { until: Instant, engaged: bool },
}

/// What the driver says about itself in each heartbeat.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DriverStatus {
    /// "waiting", "driving" or "disarmed".
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub reason: Option<String>,
    /// Armed but not taking over yet: why (in the pits, too slow, ...).
    #[serde(default)]
    pub waiting: Option<String>,
    #[serde(default)]
    pub combo: Option<String>,
    #[serde(default)]
    pub speed_kmh: Option<f32>,
    #[serde(default)]
    pub steer: Option<f32>,
    #[serde(default)]
    pub gas: Option<f32>,
    #[serde(default)]
    pub brake: Option<f32>,
    #[serde(default)]
    pub station_m: Option<f32>,
    #[serde(default)]
    pub offset_m: Option<f32>,
    /// The calibration it applies (mlruns.rs), "none" without.
    #[serde(default)]
    pub calib: Option<String>,
    /// While driving: "pit exit", "handover" or "rl" (pitout.py).
    #[serde(default)]
    pub phase: Option<String>,
}

#[derive(Debug)]
pub struct Arm {
    phase: Phase,
    max_s: u64,
    /// Why the switch last went off.
    reason: Option<String>,
    driver: Option<(DriverStatus, Instant)>,
    /// Game window has focus, the window's label, when probed.
    focus: Option<(bool, String, Instant)>,
}

/// The reply to a heartbeat.
#[derive(Debug, Serialize, PartialEq)]
pub struct Reply {
    pub armed: bool,
    /// Seconds until armed, during the countdown.
    pub arming_in_s: Option<f64>,
    /// Seconds of the session left, while armed.
    pub left_s: Option<f64>,
    pub reason: Option<String>,
    /// None = not known (not probed yet, or the probe is failing).
    pub focused: Option<bool>,
}

/// The page's view.
#[derive(Debug, Serialize)]
pub struct View {
    pub phase: &'static str,
    /// Armed and the driver has taken over.
    pub engaged: bool,
    pub countdown_s: Option<f64>,
    pub left_s: Option<f64>,
    pub max_s: u64,
    pub reason: Option<String>,
    pub driver: Option<DriverStatus>,
    pub driver_seen_ms: Option<u128>,
    pub focused: Option<bool>,
    pub window: Option<String>,
}

impl Default for Arm {
    fn default() -> Self {
        Arm { phase: Phase::Off, max_s: DEFAULT_S, reason: None, driver: None, focus: None }
    }
}

impl Arm {
    /// Advance the clock: countdown -> armed -> time limit.
    pub fn tick(&mut self, now: Instant) {
        if let Phase::Arming { go_at, until } = self.phase {
            if now >= go_at {
                self.phase = Phase::Armed { until, engaged: false };
            }
        }
        match self.phase {
            Phase::Armed { until, engaged } if now >= until => {
                self.off(if engaged { "session time is up" } else { "session time is up before the driver could take over" })
            }
            _ => {}
        }
        if matches!(self.phase, Phase::Armed { .. }) {
            if let Some((false, w, at)) = &self.focus {
                if now.duration_since(*at) < FOCUS_FRESH {
                    let why = if w.is_empty() { "the game window lost focus".to_string() } else { format!("the game window lost focus ({w})") };
                    self.off(&why);
                }
            }
        }
    }

    fn off(&mut self, reason: &str) {
        self.phase = Phase::Off;
        self.reason = Some(reason.to_string());
        self.focus = None;
    }

    /// Start the countdown. Arming again while on changes nothing.
    pub fn arm(&mut self, now: Instant, max_s: Option<u64>) -> bool {
        self.tick(now);
        if self.phase != Phase::Off {
            return false;
        }
        self.max_s = max_s.unwrap_or(DEFAULT_S).clamp(10, MAX_S);
        let go_at = now + Duration::from_secs(COUNTDOWN_S);
        self.phase = Phase::Arming { go_at, until: go_at + Duration::from_secs(self.max_s) };
        self.reason = None;
        self.focus = None;
        true
    }

    pub fn stop(&mut self, reason: &str) {
        if self.phase != Phase::Off || self.reason.is_none() {
            self.off(reason);
        }
    }

    pub fn is_on(&self) -> bool {
        self.phase != Phase::Off
    }

    pub fn set_focus(&mut self, now: Instant, focused: bool, window: String) {
        if self.is_on() {
            self.focus = Some((focused, window, now));
        }
        self.tick(now);
    }

    fn focused(&self, now: Instant) -> Option<bool> {
        self.focus.as_ref().filter(|(_, _, at)| now.duration_since(*at) < FOCUS_FRESH).map(|(f, _, _)| *f)
    }

    /// A heartbeat from the driver: keep its status, and if it disarmed
    /// itself, turn the switch off with its reason.
    pub fn heartbeat(&mut self, now: Instant, s: DriverStatus) -> Reply {
        self.tick(now);
        if s.state == "disarmed" && self.is_on() {
            self.off(&format!("driver: {}", s.reason.clone().unwrap_or_else(|| "disarmed".into())));
        }
        if let Phase::Armed { engaged: false, .. } = self.phase {
            if s.state == "driving" {
                // The session length counts from the take-over; the wait had its own.
                self.phase = Phase::Armed { until: now + Duration::from_secs(self.max_s), engaged: true };
            }
        }
        self.driver = Some((s, now));
        self.reply(now)
    }

    pub fn reply(&self, now: Instant) -> Reply {
        let secs = |t: Instant| t.saturating_duration_since(now).as_secs_f64();
        Reply {
            armed: matches!(self.phase, Phase::Armed { .. }),
            arming_in_s: match self.phase {
                Phase::Arming { go_at, .. } => Some(secs(go_at)),
                _ => None,
            },
            left_s: match self.phase {
                Phase::Armed { until, .. } => Some(secs(until)),
                _ => None,
            },
            reason: self.reason.clone(),
            focused: self.focused(now),
        }
    }

    pub fn view(&self, now: Instant) -> View {
        let r = self.reply(now);
        let fresh = self.driver.as_ref().filter(|(_, at)| now.duration_since(*at) < DRIVER_FRESH);
        View {
            phase: match self.phase {
                Phase::Off => "off",
                Phase::Arming { .. } => "arming",
                Phase::Armed { .. } => "armed",
            },
            engaged: matches!(self.phase, Phase::Armed { engaged: true, .. }),
            countdown_s: r.arming_in_s,
            left_s: r.left_s,
            max_s: self.max_s,
            reason: self.reason.clone(),
            driver: fresh.map(|(s, _)| s.clone()),
            driver_seen_ms: self.driver.as_ref().map(|(_, at)| now.duration_since(*at).as_millis()),
            focused: r.focused,
            window: self.focus.as_ref().map(|(_, w, _)| w.clone()).filter(|w| !w.is_empty()),
        }
    }
}

/// Is this window a game the driver may drive: AC (Proton app 244210, acs.exe)
/// or EVO? Matched on the window's class and name only, so a browser tab
/// titled "Assetto Corsa" is not mistaken for the game.
pub fn is_game_window(w: &Window) -> bool {
    let c = format!("{} {}", w.class, w.name).to_ascii_lowercase();
    c.contains(&format!("steam_app_{}", crate::aclaunch::APP_ID))
        || c.contains("acs.exe")
        || c.split_whitespace().any(|p| p == "acs")
        || c.contains(&format!("steam_app_{}", crate::evomods::APP_ID))
        || c.contains("assettocorsaevo")
}

/// The profile folder name deploy/pitwall-launcher/pitwall-launcher.sh opens
/// the pit wall with (`PROFILE_NAME`). Chromium makes the app window's id from
/// it (`chrome-<host>__-PitWall`), which is also what the KWin rule matches.
pub const PITWALL_PROFILE: &str = "PitWall";

/// Is this laptrace's own pit wall window, opened by the launcher (#71)? It is
/// not a person at the wheel, so taking focus does not end a drive (#357).
/// Matched on the Chromium app id's shape, whatever host the launcher uses.
pub fn is_pitwall_window(w: &Window) -> bool {
    let c = w.class.trim().to_ascii_lowercase();
    let suffix = format!("__-{}", PITWALL_PROFILE.to_ascii_lowercase());
    (c.starts_with("chrome-") || c.starts_with("chromium-")) && c.ends_with(&suffix)
}

/// Focus for the arm switch: the game, or laptrace's own pit wall, counts as
/// still at the game; anything else is a person (or something) taking over.
pub fn counts_as_focused(w: &Window) -> bool {
    is_game_window(w) || is_pitwall_window(w)
}

/// The arm switch is arming or armed (launcher.rs: no pit wall pops up over the game).
pub fn is_on_now() -> bool {
    let mut a = arm_state().lock().unwrap();
    a.tick(Instant::now());
    a.is_on()
}

/// The driver's last fresh heartbeat (mlsetup.rs: how far from the line).
pub fn driver_now() -> Option<DriverStatus> {
    arm_state().lock().unwrap().view(Instant::now()).driver
}

fn arm_state() -> &'static Mutex<Arm> {
    static S: OnceLock<Mutex<Arm>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Arm::default()))
}

/// Probe KWin's active window while the switch is on; one thread at a time.
fn spawn_focus_watch() {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        // Test servers only: pretend the game has focus (screenshots of a drive with fake data).
        let fake = std::env::var("LAPTRACE_ML_FOCUS").is_ok_and(|v| v == "game");
        while arm_state().lock().unwrap().is_on() {
            let probe = if fake { Ok(Some(Window { class: "assettocorsaevo".into(), name: "fake focus".into(), caption: String::new() })) } else { evoinput::active_window() };
            let (focused, label) = match probe {
                Ok(Some(w)) => (counts_as_focused(&w), w.label()),
                Ok(None) => (false, "no window".to_string()),
                Err(e) => {
                    // Unknown focus: the driver treats a long unknown as not focused.
                    eprintln!("laptrace-server: RL driver focus probe: {e}");
                    std::thread::sleep(FOCUS_EVERY);
                    continue;
                }
            };
            arm_state().lock().unwrap().set_focus(Instant::now(), focused, label);
            std::thread::sleep(FOCUS_EVERY);
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
}

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/mldrive", get(view_http))
        .route("/api/mldrive/arm", post(arm_http))
        .route("/api/mldrive/stop", post(stop_http))
        .route("/api/mldrive/heartbeat", post(heartbeat_http))
        .route("/api/mldrive/models", get(models_http))
        .route("/api/mldrive/pad", post(pad_http))
        .route("/api/mldrive/pad/autostart", axum::routing::put(autostart_http))
        .route("/api/mldrive/bind", post(bind_http))
        .route("/api/mldrive/bind/stop", post(bind_stop_http))
        .route("/api/mldrive/preview", post(preview_http))
        .route("/api/mldrive/preview/stop", post(preview_stop_http))
        .route("/api/mldrive/pitout", get(pitout_http))
}

#[derive(Deserialize)]
struct PitoutQuery {
    combo: String,
}

/// The newest `<combo>.pitout.json` under the models dir (pitout.py extract),
/// as written: the pit-exit path, its speeds, the racing line and edges
/// around it, and the departures it came from. 404 when there is none.
async fn pitout_http(axum::extract::Query(q): axum::extract::Query<PitoutQuery>) -> Result<([(axum::http::HeaderName, &'static str); 1], String), StatusCode> {
    let root = mlproc::procs().lock().unwrap().cfg.models.clone();
    let body = tokio::task::spawn_blocking(move || find_pitout(&root, &q.combo).and_then(|p| std::fs::read_to_string(p).ok()))
        .await
        .ok()
        .flatten()
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(([(axum::http::header::CONTENT_TYPE, "application/json")], body))
}

/// Newest `<combo>.pitout.json` up to three levels under `root`; None for a
/// combo id that is not a plain slug (no paths from the query string).
pub fn find_pitout(root: &std::path::Path, combo: &str) -> Option<std::path::PathBuf> {
    if combo.is_empty() || !combo.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    let name = format!("{combo}.pitout.json");
    let mut best: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((d, depth)) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() && depth < 3 {
                dirs.push((p, depth + 1));
            } else if md.is_file() && p.file_name().is_some_and(|n| n == name.as_str()) {
                let t = md.modified().unwrap_or(std::time::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(bt, _)| t > *bt) {
                    best = Some((t, p));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

/// The switch and the processes, for the page.
#[derive(Serialize)]
pub struct Full {
    #[serde(flatten)]
    pub view: View,
    pub procs: mlproc::ProcsView,
}

fn full() -> Full {
    let view = {
        let mut a = arm_state().lock().unwrap();
        let now = Instant::now();
        a.tick(now);
        a.view(now)
    };
    Full { view, procs: mlproc::procs().lock().unwrap().view() }
}

async fn view_http() -> Json<Full> {
    Json(full())
}

type Answer = Result<Json<Full>, (StatusCode, String)>;

fn conflict(e: impl Into<String>) -> (StatusCode, String) {
    (StatusCode::CONFLICT, e.into())
}

/// Run blocking process work off the async threads, then answer with the page's view.
async fn blocking(f: impl FnOnce() -> Result<(), (StatusCode, String)> + Send + 'static) -> Answer {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(full()))
}

/// The driver started by the page ended by itself (it refused to start, the
/// model was missing, it crashed): turn the switch off with its last line.
pub fn driver_exited(last: &str) {
    let mut a = arm_state().lock().unwrap();
    if a.is_on() {
        let why = if last.is_empty() { "the driver exited".to_string() } else { format!("the driver exited: {last}") };
        a.stop(&why);
    }
}

#[derive(Deserialize, Default)]
struct ArmBody {
    max_s: Option<u64>,
    model: Option<String>,
    /// Start from the pit box / pit lane along the pit-exit path (`--pit-start`).
    #[serde(default)]
    pit_start: bool,
}

/// Arm: stop a preview or a bind sweep, start the switch's countdown, and
/// start `drive live --arm` unless a driver (say from a terminal) already
/// answers the switch.
async fn arm_http(body: Option<Json<ArmBody>>) -> Answer {
    let b = body.map(|Json(b)| b).unwrap_or_default();
    blocking(move || arm_now(b.model, b.max_s.unwrap_or(DEFAULT_S), b.pit_start)).await
}

/// Arm, blocking (also the one-button demo, rldemo.rs).
pub(crate) fn arm_now(model: Option<String>, max_s: u64, pit_start: bool) -> Result<(), (StatusCode, String)> {
    arm_with(model, max_s, pit_start, &[])
}

/// Arm with more `drive live` flags: the night loop's per-episode variation (#357, mlgen.rs).
pub(crate) fn arm_with(model: Option<String>, max_s: u64, pit_start: bool, more: &[String]) -> Result<(), (StatusCode, String)> {
    let b = ArmBody { max_s: Some(max_s), model, pit_start };
    {
        let external = {
            let a = arm_state().lock().unwrap();
            a.view(Instant::now()).driver.is_some_and(|d| d.state != "disarmed")
        };
        let mut waits = Vec::new();
        {
            let p = mlproc::procs().lock().unwrap();
            if p.bind.running() {
                p.bind.stop(libc::SIGTERM);
                waits.extend(p.bind.run.clone());
            }
            if p.live.running() && matches!(p.live.label.as_deref(), Some("preview" | "calibrate")) {
                p.live.stop(libc::SIGTERM);
                waits.extend(p.live.run.clone());
            }
        }
        for r in &waits {
            mlproc::wait_exit(r, mlproc::GRACE);
        }
        let spawn = {
            let p = mlproc::procs().lock().unwrap();
            let own = !external && !p.live.running();
            if own && !p.device() {
                return Err(conflict("Turn the virtual pad on first (before the game starts)."));
            }
            own
        };
        let now = Instant::now();
        let max_s = {
            let mut a = arm_state().lock().unwrap();
            if !a.arm(now, b.max_s) {
                return Err(conflict("Already armed."));
            }
            a.max_s
        };
        eprintln!("laptrace-server: RL driver arming ({max_s} s session)");
        spawn_focus_watch();
        if spawn {
            let mut extra: Vec<&str> = if b.pit_start { vec!["--pit-start"] } else { vec![] };
            extra.extend(more.iter().map(String::as_str));
            let started = mlproc::procs().lock().unwrap().drive(b.model.as_deref(), max_s, &extra);
            if let Err(e) = started {
                arm_state().lock().unwrap().stop(&format!("could not start the driver: {e}"));
                return Err((StatusCode::INTERNAL_SERVER_ERROR, e));
            }
        }
        Ok(())
    }
}

/// Stop: the switch off now (the driver releases: no throttle, full brake 1 s,
/// then rest), and the driver process ended once it has, or by signal.
async fn stop_http() -> Answer {
    stop_now("Stop pressed");
    Ok(Json(full()))
}

/// The switch, now (rldemo.rs).
pub(crate) fn view_now() -> View {
    full().view
}

/// Stop with a reason (also rldemo.rs).
pub(crate) fn stop_now(reason: &str) {
    arm_state().lock().unwrap().stop(reason);
    let run = {
        let p = mlproc::procs().lock().unwrap();
        p.live.running().then(|| p.live.run.clone()).flatten()
    };
    if let Some(run) = run {
        run.lock().unwrap().stopping = true;
        std::thread::spawn(move || {
            // It exits by itself within a heartbeat plus the 1 s release.
            if !mlproc::wait_exit(&run, Duration::from_secs(3)) {
                mlproc::stop(&run, libc::SIGTERM, mlproc::GRACE);
            }
        });
    }
}

async fn heartbeat_http(Json(s): Json<DriverStatus>) -> Json<Reply> {
    crate::mlreal::on_driver(&s); // laps it drives are not the player's
    let mut a = arm_state().lock().unwrap();
    Json(a.heartbeat(Instant::now(), s))
}

#[derive(Serialize)]
struct Models {
    root: String,
    models: Vec<mlproc::Model>,
}

async fn models_http() -> Json<Models> {
    let root = mlproc::procs().lock().unwrap().cfg.models.clone();
    let models = tokio::task::spawn_blocking({
        let root = root.clone();
        move || mlproc::list_models(&root)
    })
    .await
    .unwrap_or_default();
    Json(Models { root: root.display().to_string(), models })
}

#[derive(Deserialize)]
struct OnBody {
    on: bool,
}

async fn pad_http(Json(b): Json<OnBody>) -> Answer {
    blocking(move || {
        let mut p = mlproc::procs().lock().unwrap();
        if !b.on && p.live.running() && p.live.label.as_deref() == Some("drive") {
            return Err(conflict("The RL driver is using the pad: stop it first."));
        }
        p.pad.set(b.on);
        p.tick(Instant::now());
        Ok(())
    })
    .await
}

async fn autostart_http(Json(b): Json<OnBody>) -> Answer {
    blocking(move || mlproc::set_autostart(b.on).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))).await
}

#[derive(Deserialize)]
struct BindBody {
    axis: String,
    seconds: Option<u64>,
}

async fn bind_http(Json(b): Json<BindBody>) -> Answer {
    blocking(move || mlproc::procs().lock().unwrap().bind(&b.axis, b.seconds.unwrap_or(60)).map_err(conflict)).await
}

async fn bind_stop_http() -> Answer {
    mlproc::procs().lock().unwrap().bind.stop(libc::SIGTERM);
    Ok(Json(full()))
}

#[derive(Deserialize, Default)]
struct PreviewBody {
    model: Option<String>,
}

async fn preview_http(body: Option<Json<PreviewBody>>) -> Answer {
    let b = body.map(|Json(b)| b).unwrap_or_default();
    blocking(move || mlproc::procs().lock().unwrap().preview(b.model.as_deref()).map_err(conflict)).await
}

async fn preview_stop_http() -> Answer {
    let p = mlproc::procs().lock().unwrap();
    if p.live.label.as_deref() == Some("preview") {
        p.live.stop(libc::SIGTERM);
    }
    drop(p);
    Ok(Json(full()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn countdown_then_armed_then_time_limit() {
        let t0 = Instant::now();
        let mut a = Arm::default();
        assert!(!a.reply(t0).armed);
        assert!(a.arm(t0, Some(60)));
        let r = a.reply(t0);
        assert!(!r.armed);
        assert_eq!(r.arming_in_s, Some(COUNTDOWN_S as f64));
        // Arming twice does nothing.
        assert!(!a.arm(t0 + s(1), Some(600)));
        a.tick(t0 + s(COUNTDOWN_S));
        let r = a.reply(t0 + s(COUNTDOWN_S));
        assert!(r.armed);
        assert_eq!(r.left_s, Some(60.0));
        a.tick(t0 + s(COUNTDOWN_S + 60));
        assert!(!a.reply(t0 + s(COUNTDOWN_S + 60)).armed);
        assert_eq!(a.reason.as_deref(), Some("session time is up before the driver could take over"));
    }

    #[test]
    fn session_length_is_capped() {
        let t0 = Instant::now();
        let mut a = Arm::default();
        a.arm(t0, Some(100_000));
        assert_eq!(a.max_s, MAX_S);
        let mut b = Arm::default();
        b.arm(t0, None);
        assert_eq!(b.max_s, DEFAULT_S);
    }

    #[test]
    fn stop_turns_it_off_with_a_reason() {
        let t0 = Instant::now();
        let mut a = Arm::default();
        a.arm(t0, None);
        a.tick(t0 + s(COUNTDOWN_S));
        a.stop("Stop pressed");
        let v = a.view(t0 + s(COUNTDOWN_S));
        assert_eq!(v.phase, "off");
        assert_eq!(v.reason.as_deref(), Some("Stop pressed"));
        // And it can be armed again.
        assert!(a.arm(t0 + s(COUNTDOWN_S + 1), None));
    }

    #[test]
    fn focus_lost_only_counts_once_armed() {
        let t0 = Instant::now();
        let mut a = Arm::default();
        a.arm(t0, None);
        // During the countdown the player is still clicking from the browser to the game.
        a.set_focus(t0 + s(1), false, "firefox".into());
        assert!(a.is_on());
        let at = t0 + s(COUNTDOWN_S);
        a.set_focus(at, true, "steam_app_244210".into());
        assert!(a.reply(at).armed);
        assert_eq!(a.reply(at).focused, Some(true));
        a.set_focus(at + s(1), false, "firefox: laptrace".into());
        let v = a.view(at + s(1));
        assert_eq!(v.phase, "off");
        assert!(v.reason.unwrap().contains("lost focus (firefox: laptrace)"));
    }

    #[test]
    fn stale_focus_is_unknown() {
        let t0 = Instant::now();
        let mut a = Arm::default();
        a.arm(t0, None);
        a.set_focus(t0, true, "acs".into());
        assert_eq!(a.reply(t0 + s(1)).focused, Some(true));
        assert_eq!(a.reply(t0 + s(3)).focused, None);
    }

    #[test]
    fn driver_disarming_itself_turns_the_switch_off() {
        let t0 = Instant::now();
        let mut a = Arm::default();
        a.arm(t0, None);
        let at = t0 + s(COUNTDOWN_S);
        let r = a.heartbeat(at, DriverStatus { state: "driving".into(), ..Default::default() });
        assert!(r.armed);
        let r = a.heartbeat(at, DriverStatus { state: "disarmed".into(), reason: Some("wheel moved".into()), ..Default::default() });
        assert!(!r.armed);
        assert_eq!(r.reason.as_deref(), Some("driver: wheel moved"));
        assert_eq!(a.view(at).driver.unwrap().state, "disarmed");
        assert!(a.view(at + s(3)).driver.is_none());
    }

    #[test]
    fn the_session_restarts_when_the_driver_takes_over() {
        let t0 = Instant::now();
        let mut a = Arm::default();
        a.arm(t0, Some(60));
        let at = t0 + s(COUNTDOWN_S);
        let r = a.heartbeat(at, DriverStatus { state: "waiting".into(), waiting: Some("the car is in the pits".into()), ..Default::default() });
        assert!(r.armed);
        let v = a.view(at);
        assert!(!v.engaged);
        assert_eq!(v.driver.unwrap().waiting.as_deref(), Some("the car is in the pits"));
        // 50 s of waiting, then it takes over: 60 s from now.
        let go = at + s(50);
        a.heartbeat(go, DriverStatus { state: "driving".into(), ..Default::default() });
        let v = a.view(go);
        assert!(v.engaged);
        assert_eq!(v.left_s, Some(60.0));
        a.tick(go + s(59));
        assert!(a.reply(go + s(59)).armed);
        a.tick(go + s(60));
        assert_eq!(a.view(go + s(60)).reason.as_deref(), Some("session time is up"));
    }

    #[test]
    fn waiting_too_long_runs_out() {
        let t0 = Instant::now();
        let mut a = Arm::default();
        a.arm(t0, Some(30));
        a.tick(t0 + s(COUNTDOWN_S + 30));
        assert!(a.reason.as_deref().unwrap().contains("before the driver could take over"));
    }

    #[test]
    fn pitout_newest_and_slug_only() {
        let root = std::env::temp_dir().join(format!("laptrace-pitout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (d, body) in [("2026-12-01-pitout", "old"), ("2026-12-02-pitout", "new")] {
            std::fs::create_dir_all(root.join(d)).unwrap();
            std::fs::write(root.join(d).join("evo-kyalami-gp-x.pitout.json"), body).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        let p = find_pitout(&root, "evo-kyalami-gp-x").unwrap();
        assert_eq!(std::fs::read_to_string(p).unwrap(), "new");
        assert!(find_pitout(&root, "evo-other").is_none());
        assert!(find_pitout(&root, "../evo-kyalami-gp-x").is_none());
        assert!(find_pitout(&root, "").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn game_windows() {
        let w = |class: &str, name: &str, caption: &str| Window { class: class.into(), name: name.into(), caption: caption.into() };
        assert!(is_game_window(&w("steam_app_244210", "acs.exe", "Assetto Corsa")));
        assert!(is_game_window(&w("acs.exe", "acs.exe", "")));
        assert!(is_game_window(&w(&format!("steam_app_{}", crate::evomods::APP_ID), "", "")));
        assert!(is_game_window(&w("AssettoCorsaEVO.exe", "", "")));
        assert!(!is_game_window(&w("firefox", "firefox", "Assetto Corsa - laptrace")));
        assert!(!is_game_window(&w("org.kde.konsole", "konsole", "acs")));
    }

    #[test]
    fn the_pit_wall_window_is_not_a_person() {
        let w = |class: &str, caption: &str| Window { class: class.into(), name: String::new(), caption: caption.into() };
        // The window that ended the 2026-12-06 test drive after 35 s.
        let pw = w("chrome-localhost__-PitWall", "Pit wall · laptrace");
        assert!(is_pitwall_window(&pw) && counts_as_focused(&pw));
        assert!(!is_game_window(&pw));
        // Another host or Chromium build, same launcher profile.
        assert!(is_pitwall_window(&w("chromium-192.168.1.20__-PitWall", "")));
        // A plain browser on the pit wall, another app window, or another profile: a person.
        assert!(!counts_as_focused(&w("google-chrome", "Pit wall · laptrace")));
        assert!(!counts_as_focused(&w("firefox", "Pit wall · laptrace")));
        assert!(!counts_as_focused(&w("chrome-localhost__-Default", "laptrace")));
        assert!(counts_as_focused(&w("steam_app_244210", "")));
    }

    #[test]
    fn pitwall_profile_matches_the_launcher() {
        let script = include_str!("../../../deploy/pitwall-launcher/pitwall-launcher.sh");
        assert!(script.contains(&format!("PROFILE_NAME={PITWALL_PROFILE}\n")), "keep PITWALL_PROFILE and the launcher's PROFILE_NAME in step");
        let rule = include_str!("../../../deploy/pitwall-launcher/kwinrule.ini");
        assert!(rule.contains(&format!("wmclass=chrome-localhost__-{PITWALL_PROFILE}")));
    }
}
