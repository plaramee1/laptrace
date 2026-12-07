//! Bass shakers (issue #32): a synthesizer fed from live telemetry, replacing
//! SimHub's ShakeIt. Effects are computed per corner (`effects`), routed to
//! each shaker by where it sits and what it plays (`synth`), and mixed onto
//! the channel it is wired to on one of several audio outputs (`output`:
//! PipeWire sinks on Linux, WASAPI endpoints on Windows).
//!
//! Physics frames arrive on the UDP thread (`Shaker::feed`); a dedicated audio
//! thread renders 5 ms blocks from the latest targets. Nothing plays unless the
//! game is live (graphics status 2) or a test was asked for. Devices are
//! opened on demand and released after 30 s of quiet. A saved change applies
//! on the next block: no restart.

pub mod config;
pub mod effects;
pub mod output;
pub mod profiles;
pub mod simlap;
pub mod synth;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use config::{Config, EffectId};
use effects::{Analyzer, Frame, Targets};
use profiles::Profiles;
use laptrace_proto::Game;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SETTING_KEY: &str = "shaker";
/// Frames per block: 5.3 ms at 48 kHz.
const BLOCK: usize = 256;
/// Telemetry older than this counts as stopped (silence).
const STALE: Duration = Duration::from_millis(300);
/// Release the devices after this long with nothing to play.
const IDLE_CLOSE: Duration = Duration::from_secs(30);
const RETRY_AFTER: Duration = Duration::from_secs(10);
const NO_DEVICE: &str = "No output device chosen: pick one on the Shakers page.";

/// A test from the page: one effect, the identify sweep on one shaker (by
/// index), the simulated lap, or stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestKind {
    Effect(EffectId),
    Shaker(usize),
    Lap,
    Stop,
}

impl TestKind {
    /// How long it plays, seconds (an effect's own test ends itself).
    fn length(self) -> f64 {
        match self {
            TestKind::Effect(_) => 1.5,
            TestKind::Shaker(_) => synth::SWEEP_S,
            TestKind::Lap => simlap::SIM_LAP_S,
            TestKind::Stop => 0.0,
        }
    }
}

/// One output, as the audio thread sees it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct OutputStatus {
    pub open: bool,
    /// The open device's description.
    pub device: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    /// "off", "idle" (devices closed), "playing" (a device open) or "error".
    pub state: &'static str,
    pub error: Option<String>,
    /// The open devices' descriptions.
    pub device: Option<String>,
    /// Per output, in the config's order.
    pub outputs: Vec<OutputStatus>,
    /// Output level per shaker, 0–1.
    pub levels: Vec<f32>,
    /// Current strength per effect, 0–1 (after gain, before master).
    pub effects: serde_json::Map<String, serde_json::Value>,
    /// Live telemetry arriving (the car is on track).
    pub driving: bool,
    /// The live car (`game|car`) and the profile playing for it (#73).
    pub car: Option<String>,
    pub profile: Option<String>,
    /// The test playing, how far in and what it is doing ("simulated lap · kerb").
    pub test: Option<TestKind>,
    pub test_at: Option<f64>,
    pub test_len: Option<f64>,
    pub test_what: Option<String>,
}

#[derive(Default)]
struct LiveState {
    analyzer: Analyzer,
    targets: Targets,
    last_frame: Option<Instant>,
    live: bool,
}

/// One configured output's device, opened or waiting to retry.
#[derive(Default)]
struct Port {
    out: Option<output::Output>,
    device: String,
    channels: usize,
    retry_at: Option<Instant>,
    error: Option<String>,
}

pub struct Shaker {
    start: Instant,
    db_path: PathBuf,
    /// False on test servers: never open a device.
    play: bool,
    /// Default config and per-car profiles; `config()` is what plays now.
    profiles: Mutex<Profiles>,
    live: Mutex<LiveState>,
    test: Mutex<Option<(TestKind, Instant)>>,
    status: Mutex<Status>,
}

impl Shaker {
    /// Load the settings and start the audio thread (which opens the devices
    /// once straight away, so a broken setup shows in the log and on the page).
    /// `play` false: never open an audio device (test servers on other ports,
    /// or LAPTRACE_SHAKER=off), so a scratch copy can't drive the real shakers.
    pub fn start(db_path: PathBuf, play: bool) -> Arc<Shaker> {
        let conn = crate::store::open(&db_path).ok();
        let get = |k| conn.as_ref().and_then(|c| crate::store::setting(c, k));
        let profiles = Profiles::load(get(SETTING_KEY).as_deref(), get(profiles::SETTING_KEY).as_deref());
        let s = Arc::new(Shaker {
            start: Instant::now(),
            db_path,
            play,
            profiles: Mutex::new(profiles),
            live: Mutex::default(),
            test: Mutex::default(),
            status: Mutex::new(Status { state: "idle", ..Status::default() }),
        });
        if !play {
            s.status.lock().unwrap().state = "off";
            s.status.lock().unwrap().error = Some("Shakers are off on this server (a test server, or LAPTRACE_SHAKER=off).".into());
            return s;
        }
        let t = s.clone();
        std::thread::Builder::new().name("shaker".into()).spawn(move || t.run()).expect("start shaker thread");
        s
    }

    /// A physics page arrived. `status` is the graphics status (2 = live).
    pub fn feed(&self, game: Game, body: &[u8], status: Option<i32>, max_rpm: Option<i32>) {
        let t = self.start.elapsed().as_secs_f64();
        let Some(f) = Frame::decode(game, body, t, status == Some(2), max_rpm) else { return };
        let mut l = self.live.lock().unwrap();
        l.targets = l.analyzer.step(&f);
        l.live = f.live;
        l.last_frame = Some(Instant::now());
    }

    pub fn config(&self) -> Config {
        self.profiles.lock().unwrap().active()
    }

    /// The game's current car (from its static page): switches to that car's
    /// profile, or back to the default.
    pub fn set_car(&self, game: Game, car: &str) {
        if car.is_empty() {
            return;
        }
        let k = profiles::key(game.name(), car);
        let mut p = self.profiles.lock().unwrap();
        if p.car.as_deref() == Some(k.as_str()) {
            return;
        }
        if p.set_car(k.clone()) {
            match p.active_key() {
                Some(_) => eprintln!("laptrace-server: shaker: {k}: playing its own profile"),
                None => eprintln!("laptrace-server: shaker: {k}: playing the default"),
            }
        }
    }

    pub fn status(&self) -> Status {
        let mut s = self.status.lock().unwrap().clone();
        let p = self.profiles.lock().unwrap();
        s.car = p.car.clone();
        s.profile = p.active_key().map(String::from);
        if let Some((kind, started)) = *self.test.lock().unwrap() {
            let at = started.elapsed().as_secs_f64();
            s.test = Some(kind);
            s.test_at = Some((at * 10.0).round() / 10.0);
            s.test_len = Some(kind.length());
            s.test_what = Some(match kind {
                TestKind::Lap => format!("Simulated lap · {}", simlap::phase(at)),
                TestKind::Shaker(k) => format!("Sweep on {}", p.active().shakers.get(k).map_or("a shaker", |s| s.name.as_str())),
                TestKind::Effect(id) => format!("Testing {}", key(id)),
                TestKind::Stop => String::new(),
            });
        }
        s
    }

    /// Persist the default and the profiles.
    async fn persist(&self) -> Result<(), (StatusCode, String)> {
        let (d, saved) = {
            let p = self.profiles.lock().unwrap();
            (serde_json::to_string(&p.default).unwrap_or_default(), p.saved_json())
        };
        let path = self.db_path.clone();
        tokio::task::spawn_blocking(move || {
            let conn = crate::store::open(&path).map_err(|e| e.to_string())?;
            crate::store::set_setting(&conn, SETTING_KEY, &d).map_err(|e| e.to_string())?;
            crate::store::set_setting(&conn, profiles::SETTING_KEY, &saved).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
    }

    fn set_status(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap());
    }

    /// The test in progress, how far into it we are and when it started;
    /// clears a finished one.
    fn current_test(&self) -> Option<(TestKind, f64, Instant)> {
        let mut t = self.test.lock().unwrap();
        let (kind, started) = (*t)?;
        let el = started.elapsed().as_secs_f64();
        let done = match kind {
            TestKind::Effect(id) => effects::test_targets(id, el).is_none(),
            k => el > k.length(),
        };
        if done {
            *t = None;
            return None;
        }
        Some((kind, el, started))
    }

    fn run(self: Arc<Self>) {
        let mut ports: Vec<Port> = Vec::new();
        let mut synth = synth::Synth::new();
        let mut probe = true;
        let mut quiet_since = Instant::now();
        let mut levels: Vec<f32> = Vec::new();
        let mut rendered: Vec<Vec<f32>> = Vec::new();
        let mut buf: Vec<f32> = Vec::new();
        // The simulated lap's own analyzer, and the test it belongs to.
        let mut sim: Option<(Instant, Analyzer)> = None;
        let nap = || std::thread::sleep(Duration::from_millis(10));
        loop {
            let cfg = self.config();
            let (mut targets, driving) = {
                let l = self.live.lock().unwrap();
                let fresh = l.live && l.last_frame.is_some_and(|t| t.elapsed() < STALE);
                (if fresh { l.targets.clone() } else { Targets::default() }, fresh)
            };
            let test = self.current_test();
            let mut sweep = None;
            let mut sweep_hz = synth::SWEEP_HZ.0;
            let merge = |t: &Targets, into: &mut Targets| {
                for (a, b) in into.amp.iter_mut().flatten().zip(t.amp.iter().flatten()) {
                    *a = a.max(*b);
                }
                into.rpm_frac = into.rpm_frac.max(t.rpm_frac);
            };
            match test {
                Some((TestKind::Effect(id), el, _)) => {
                    if let Some(tt) = effects::test_targets(id, el) {
                        merge(&tt, &mut targets);
                    }
                }
                Some((TestKind::Shaker(k), el, _)) => {
                    sweep = Some(k);
                    sweep_hz = synth::sweep_hz(el);
                }
                Some((TestKind::Lap, el, started)) => {
                    if !matches!(&sim, Some((s, _)) if *s == started) {
                        sim = Some((started, Analyzer::default()));
                    }
                    let a = &mut sim.as_mut().unwrap().1;
                    let tt = a.step(&simlap::frame(el, self.start.elapsed().as_secs_f64()));
                    merge(&tt, &mut targets);
                }
                _ => sim = None,
            }

            if !cfg.enabled {
                if ports.iter().any(|p| p.out.is_some()) {
                    eprintln!("laptrace-server: shaker: turned off, released the audio devices");
                }
                ports.clear();
                probe = false;
                self.set_status(|s| *s = Status { state: "off", driving, ..Status::default() });
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }

            // Follow the outputs as configured: a changed device or channel count reopens.
            ports.resize_with(cfg.outputs.len(), Port::default);
            for (p, o) in ports.iter_mut().zip(&cfg.outputs) {
                if p.device != o.device || p.channels != o.channels {
                    *p = Port { device: o.device.clone(), channels: o.channels, ..Port::default() };
                }
            }
            let wanted = driving || test.is_some() || probe;
            if wanted {
                for p in ports.iter_mut().filter(|p| p.out.is_none() && !p.device.is_empty()) {
                    if p.retry_at.is_some_and(|t| Instant::now() < t) && test.is_none() {
                        continue;
                    }
                    match output::Output::open(&p.device, p.channels) {
                        Ok(o) => {
                            eprintln!("laptrace-server: shaker: playing to {} ({}), {} channels, 48 kHz", o.sink.name, o.sink.description, o.channels);
                            p.out = Some(o);
                            p.error = None;
                            p.retry_at = None;
                            quiet_since = Instant::now();
                        }
                        Err(e) => {
                            if p.error.as_deref() != Some(e.as_str()) {
                                eprintln!("laptrace-server: shaker: cannot open the audio device: {e}");
                            }
                            p.error = Some(e);
                            p.retry_at = Some(Instant::now() + RETRY_AFTER);
                        }
                    }
                }
                probe = false;
            }
            let any_open = ports.iter().any(|p| p.out.is_some());
            let report = |s: &mut Status, ports: &[Port]| {
                s.outputs = ports
                    .iter()
                    .map(|p| OutputStatus { open: p.out.is_some(), device: p.out.as_ref().map(|o| o.sink.description.clone()), error: p.error.clone() })
                    .collect();
                let names: Vec<String> = ports.iter().filter_map(|p| p.out.as_ref().map(|o| o.sink.description.clone())).collect();
                s.device = (!names.is_empty()).then(|| names.join(", "));
                let no_device = !ports.iter().any(|p| !p.device.is_empty());
                s.error = ports.iter().find_map(|p| p.error.clone()).or_else(|| no_device.then(|| NO_DEVICE.to_string()));
                s.state = if s.error.is_some() { "error" } else if names.is_empty() { "idle" } else { "playing" };
            };
            if !any_open {
                if test.is_some() && ports.iter().all(|p| p.device.is_empty() || p.error.is_some()) {
                    *self.test.lock().unwrap() = None; // nothing to play it on
                }
                self.set_status(|s| {
                    s.driving = driving;
                    s.levels = vec![0.0; cfg.shakers.len()];
                    s.effects.clear();
                    report(s, &ports);
                });
                nap();
                continue;
            }

            let routed = synth::route(&targets, &cfg, sweep);
            let volume = if cfg.muted { 0.0 } else { cfg.master / 100.0 };
            let peak = synth.render(&routed, &synth::freqs(&cfg, targets.rpm_frac, sweep_hz), volume, &cfg.shakers, BLOCK, &mut rendered);
            for (i, p) in ports.iter_mut().enumerate() {
                let Some(o) = p.out.as_mut() else { continue };
                synth::mix(&cfg.shakers, i, o.channels, &rendered, BLOCK, &mut buf);
                if let Err(e) = o.write(&buf) {
                    eprintln!("laptrace-server: shaker: audio output stopped: {e}");
                    p.out = None;
                    p.error = Some(format!("audio output stopped: {e}"));
                    p.retry_at = Some(Instant::now() + RETRY_AFTER);
                }
            }
            levels.resize(cfg.shakers.len(), 0.0);
            for (l, p) in levels.iter_mut().zip(&peak) {
                *l = p.max(*l * 0.93);
            }
            let fx = synth.effect_levels();
            self.set_status(|s| {
                s.driving = driving;
                s.levels = levels.iter().map(|l| (l * 1000.0).round() / 1000.0).collect();
                s.effects = EffectId::ALL.iter().map(|id| (key(*id), serde_json::json!((fx[id.index()] * 1000.0).round() / 1000.0))).collect();
                report(s, &ports);
            });
            if driving || test.is_some() || peak.iter().any(|&p| p > 0.0) {
                quiet_since = Instant::now();
            } else if quiet_since.elapsed() > IDLE_CLOSE {
                for p in ports.iter_mut() {
                    p.out = None;
                }
                eprintln!("laptrace-server: shaker: quiet for {} s, released the audio devices", IDLE_CLOSE.as_secs());
                self.set_status(|s| report(s, &ports));
            }
        }
    }
}

fn key(id: EffectId) -> String {
    serde_json::to_value(id).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}

// ---------------------------------------------------------------- HTTP

/// Layouts the page offers as a starting point (they keep the outputs' devices).
fn presets() -> serde_json::Value {
    use config::{Position as P, Shaker as S};
    let (_, two) = config::example_two_shakers();
    let corners: Vec<S> = [(P::Fl, "Front left"), (P::Fr, "Front right"), (P::Rl, "Rear left"), (P::Rr, "Rear right")]
        .iter()
        .enumerate()
        .map(|(i, (p, n))| S::new(n, 0, i, *p))
        .collect();
    serde_json::json!([
        { "name": "Two shakers: pedals + seat", "channels": 2, "shakers": two },
        { "name": "One shaker for everything", "channels": 1, "shakers": [S::new("Shaker", 0, 0, P::All)] },
        { "name": "Four corners", "channels": 4, "shakers": corners },
    ])
}

/// Settings and status together, for the page's first load.
pub async fn get_http(State(app): State<crate::Shared>) -> Json<serde_json::Value> {
    let (default, list) = {
        let p = app.shaker.profiles.lock().unwrap();
        (p.default.clone(), p.list())
    };
    Json(serde_json::json!({
        "config": app.shaker.config(),
        "status": app.shaker.status(),
        "defaults": Config::default(),
        "presets": presets(),
        "default": default,
        "profiles": list,
    }))
}

pub async fn status_http(State(app): State<crate::Shared>) -> Json<Status> {
    Json(app.shaker.status())
}

/// Save the default config (what cars without a profile play).
pub async fn put_config_http(State(app): State<crate::Shared>, Json(c): Json<Config>) -> Result<Json<Config>, (StatusCode, String)> {
    let c = c.normalized();
    app.shaker.profiles.lock().unwrap().default = c.clone();
    app.shaker.persist().await?;
    Ok(Json(c))
}

#[derive(Deserialize)]
pub struct SaveProfile {
    /// `game|car`; the live car when missing.
    #[serde(default)]
    key: Option<String>,
}

/// Save what plays now as the profile for the live car (or the given key).
pub async fn save_profile_http(State(app): State<crate::Shared>, Json(body): Json<SaveProfile>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    {
        let mut p = app.shaker.profiles.lock().unwrap();
        let key = body.key.filter(|k| k.contains('|')).or_else(|| p.car.clone());
        let Some(key) = key else {
            return Err((StatusCode::CONFLICT, "No car yet: load a car in the game first.".into()));
        };
        p.save_as(key);
    }
    app.shaker.persist().await?;
    Ok(get_http(State(app)).await)
}

/// Edit a saved profile (from the page while it plays): the tuning goes to
/// the profile, the output settings to the default.
pub async fn put_profile_http(State(app): State<crate::Shared>, Path(key): Path<String>, Json(c): Json<Config>) -> Result<Json<Config>, (StatusCode, String)> {
    let c = c.normalized();
    if !app.shaker.profiles.lock().unwrap().edit(&key, c) {
        return Err((StatusCode::NOT_FOUND, format!("No profile for {key}.")));
    }
    app.shaker.persist().await?;
    Ok(Json(app.shaker.config()))
}

pub async fn delete_profile_http(State(app): State<crate::Shared>, Path(key): Path<String>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !app.shaker.profiles.lock().unwrap().remove(&key) {
        return Err((StatusCode::NOT_FOUND, format!("No profile for {key}.")));
    }
    app.shaker.persist().await?;
    Ok(get_http(State(app)).await)
}

/// Start a test: one effect, the identify sweep on one shaker, the simulated
/// lap — or stop the one playing.
pub async fn test_http(State(app): State<crate::Shared>, Json(kind): Json<TestKind>) -> Result<Json<Status>, (StatusCode, String)> {
    if kind == TestKind::Stop {
        *app.shaker.test.lock().unwrap() = None;
        return Ok(Json(app.shaker.status()));
    }
    let cfg = app.shaker.config();
    if !app.shaker.play {
        return Err((StatusCode::CONFLICT, "This server does not play to the shakers (a test server, or LAPTRACE_SHAKER=off).".into()));
    }
    if !cfg.enabled {
        return Err((StatusCode::CONFLICT, "Shakers are off: turn them on first.".into()));
    }
    if cfg.muted || cfg.master <= 0.0 {
        return Err((StatusCode::CONFLICT, "Muted: raise the volume or unmute to hear the test.".into()));
    }
    if let TestKind::Shaker(k) = kind {
        let Some(s) = cfg.shakers.get(k) else { return Err((StatusCode::NOT_FOUND, format!("No shaker {}.", k + 1))) };
        if cfg.outputs.get(s.output).is_none_or(|o| o.device.is_empty()) {
            return Err((StatusCode::CONFLICT, format!("{}: its output has no device chosen.", s.name)));
        }
    }
    if !cfg.outputs.iter().any(|o| !o.device.is_empty()) {
        return Err((StatusCode::CONFLICT, NO_DEVICE.into()));
    }
    *app.shaker.test.lock().unwrap() = Some((kind, Instant::now()));
    Ok(Json(app.shaker.status()))
}

#[derive(Deserialize)]
pub struct CheckBody {
    device: String,
    #[serde(default)]
    channels: Option<usize>,
}

/// "Check": open a device for a moment (a short silence), close it again,
/// and say what it is.
pub async fn check_http(State(app): State<crate::Shared>, Json(b): Json<CheckBody>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if b.device.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "Pick a device first.".into()));
    }
    if !app.shaker.play {
        return Err((StatusCode::CONFLICT, "This server does not open audio devices (a test server, or LAPTRACE_SHAKER=off).".into()));
    }
    let channels = b.channels.unwrap_or(2).clamp(1, config::MAX_CHANNELS);
    tokio::task::spawn_blocking(move || {
        let mut o = output::Output::open(b.device.trim(), channels)?;
        let silence = vec![0.0f32; 4800 * channels];
        o.write(&silence).map_err(|e| e.to_string())?;
        Ok::<_, String>(serde_json::json!({ "device": o.sink.name, "description": o.sink.description, "channels": o.sink.channels, "opened": channels }))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(Json)
    .map_err(|e| (StatusCode::BAD_GATEWAY, e))
}

pub async fn devices_http() -> Result<Json<Vec<output::Sink>>, (StatusCode, String)> {
    tokio::task::spawn_blocking(output::list_sinks)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| (StatusCode::SERVICE_UNAVAILABLE, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kind_json() {
        assert_eq!(serde_json::from_str::<TestKind>(r#"{"effect":"gear"}"#).unwrap(), TestKind::Effect(EffectId::Gear));
        assert_eq!(serde_json::from_str::<TestKind>(r#"{"shaker":1}"#).unwrap(), TestKind::Shaker(1));
        assert_eq!(serde_json::from_str::<TestKind>(r#""lap""#).unwrap(), TestKind::Lap);
        assert_eq!(serde_json::from_str::<TestKind>(r#""stop""#).unwrap(), TestKind::Stop);
        assert_eq!(key(EffectId::Lockup), "lockup");
    }
}
