//! Bass shakers (issue #32): a synthesizer fed from live telemetry, replacing
//! SimHub's ShakeIt. Effects are computed per corner (`effects`), routed to
//! output channels by position and mixed (`synth`), and played through
//! PipeWire on one named sink (`output`).
//!
//! Physics frames arrive on the UDP thread (`Shaker::feed`); a dedicated audio
//! thread renders 5 ms blocks from the latest targets. Nothing plays unless the
//! game is live (graphics status 2) or a test was asked for. The device is
//! opened on demand and released after 30 s of quiet.

pub mod config;
pub mod effects;
pub mod output;
pub mod profiles;
pub mod synth;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use config::{Config, EffectId, Position};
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
/// Release the device after this long with nothing to play.
const IDLE_CLOSE: Duration = Duration::from_secs(30);
const RETRY_AFTER: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestKind {
    Effect(EffectId),
    Position(Position),
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Status {
    /// "off", "idle" (device closed), "playing" (device open) or "error".
    pub state: &'static str,
    pub error: Option<String>,
    /// The open sink's description.
    pub device: Option<String>,
    /// Output level per channel, 0–1.
    pub levels: Vec<f32>,
    /// Current strength per effect, 0–1 (after gain, before master).
    pub effects: serde_json::Map<String, serde_json::Value>,
    /// Live telemetry arriving (the car is on track).
    pub driving: bool,
    /// The live car (`game|car`) and the profile playing for it (#73).
    pub car: Option<String>,
    pub profile: Option<String>,
}

#[derive(Default)]
struct LiveState {
    analyzer: Analyzer,
    targets: Targets,
    last_frame: Option<Instant>,
    live: bool,
}

pub struct Shaker {
    start: Instant,
    db_path: PathBuf,
    /// Default config and per-car profiles; `config()` is what plays now.
    profiles: Mutex<Profiles>,
    live: Mutex<LiveState>,
    test: Mutex<Option<(TestKind, Instant)>>,
    status: Mutex<Status>,
}

impl Shaker {
    /// Load the settings and start the audio thread (which opens the device once
    /// straight away, so a broken setup shows in the log and on the page).
    /// `play` false: never open an audio device (test servers on other ports,
    /// or LAPTRACE_SHAKER=off), so a scratch copy can't drive the real shakers.
    pub fn start(db_path: PathBuf, play: bool) -> Arc<Shaker> {
        let conn = crate::store::open(&db_path).ok();
        let get = |k| conn.as_ref().and_then(|c| crate::store::setting(c, k));
        let profiles = Profiles::load(get(SETTING_KEY).as_deref(), get(profiles::SETTING_KEY).as_deref());
        let s = Arc::new(Shaker {
            start: Instant::now(),
            db_path,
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

    /// The test in progress and how far into it we are; clears a finished one.
    fn current_test(&self) -> Option<(TestKind, f64)> {
        let mut t = self.test.lock().unwrap();
        let (kind, started) = (*t)?;
        let el = started.elapsed().as_secs_f64();
        let done = match kind {
            TestKind::Effect(id) => effects::test_targets(id, el).is_none(),
            TestKind::Position(_) => el > 1.0,
        };
        if done {
            *t = None;
            return None;
        }
        Some((kind, el))
    }

    fn run(self: Arc<Self>) {
        let mut out: Option<output::Output> = None;
        let mut synth = synth::Synth::default();
        let mut probe = true;
        let mut quiet_since = Instant::now();
        let mut retry_at: Option<Instant> = None;
        let mut levels: Vec<f32> = Vec::new();
        let mut buf: Vec<f32> = Vec::new();
        let nap = || std::thread::sleep(Duration::from_millis(10));
        loop {
            let cfg = self.config();
            let (mut targets, driving) = {
                let l = self.live.lock().unwrap();
                let fresh = l.live && l.last_frame.is_some_and(|t| t.elapsed() < STALE);
                (if fresh { l.targets.clone() } else { Targets::default() }, fresh)
            };
            let test = self.current_test();
            let mut test_position = None;
            match test {
                Some((TestKind::Effect(id), el)) => {
                    if let Some(tt) = effects::test_targets(id, el) {
                        for (a, b) in targets.amp.iter_mut().flatten().zip(tt.amp.iter().flatten()) {
                            *a = a.max(*b);
                        }
                        targets.rpm_frac = targets.rpm_frac.max(tt.rpm_frac);
                    }
                }
                Some((TestKind::Position(p), _)) => test_position = Some(p),
                None => {}
            }

            if !cfg.enabled {
                if out.take().is_some() {
                    eprintln!("laptrace-server: shaker: turned off, released the audio device");
                }
                probe = false;
                self.set_status(|s| *s = Status { state: "off", driving, ..Status::default() });
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            if out.as_ref().is_some_and(|o| o.sink.name != cfg.device || o.channels != cfg.channels.len()) {
                out = None; // device or channel count changed: reopen
                retry_at = None;
            }
            if out.is_none() {
                let wanted = driving || test.is_some() || probe;
                let waiting = retry_at.is_some_and(|t| Instant::now() < t) && test.is_none();
                if !wanted || waiting {
                    self.set_status(|s| {
                        s.driving = driving;
                        s.levels = vec![0.0; cfg.channels.len()];
                        s.effects.clear();
                        if s.state != "error" {
                            s.state = "idle";
                            s.device = None;
                        }
                    });
                    nap();
                    continue;
                }
                match output::Output::open(&cfg.device, cfg.channels.len()) {
                    Ok(o) => {
                        eprintln!(
                            "laptrace-server: shaker: playing to {} ({}), {} channels {:?}, 48 kHz",
                            o.sink.name, o.sink.description, o.channels, cfg.channels
                        );
                        let desc = o.sink.description.clone();
                        self.set_status(|s| {
                            s.state = "playing";
                            s.error = None;
                            s.device = Some(desc);
                        });
                        out = Some(o);
                        synth = synth::Synth::default();
                        quiet_since = Instant::now();
                        retry_at = None;
                        probe = false;
                    }
                    Err(e) => {
                        if self.status().error.as_deref() != Some(e.as_str()) {
                            eprintln!("laptrace-server: shaker: cannot open the audio device: {e}");
                        }
                        self.set_status(|s| {
                            s.state = "error";
                            s.error = Some(e);
                            s.device = None;
                            s.effects.clear();
                        });
                        *self.test.lock().unwrap() = None;
                        retry_at = Some(Instant::now() + RETRY_AFTER);
                        probe = false;
                        continue;
                    }
                }
            }
            let o = out.as_mut().unwrap();
            let ch = o.channels;
            let routed = synth::route(&targets, &cfg, test_position);
            let volume = if cfg.muted { 0.0 } else { cfg.master / 100.0 };
            buf.resize(BLOCK * ch, 0.0);
            let peak = synth.render(&routed, &synth::freqs(&cfg, targets.rpm_frac), volume, ch, &mut buf);
            if let Err(e) = o.write(&buf) {
                eprintln!("laptrace-server: shaker: audio output stopped: {e}");
                out = None;
                self.set_status(|s| {
                    s.state = "error";
                    s.error = Some(format!("audio output stopped: {e}"));
                });
                retry_at = Some(Instant::now() + RETRY_AFTER);
                continue;
            }
            levels.resize(ch, 0.0);
            for (l, p) in levels.iter_mut().zip(peak) {
                *l = p.max(*l * 0.93);
            }
            let fx = synth.effect_levels();
            self.set_status(|s| {
                s.driving = driving;
                s.levels = levels.clone();
                s.effects = EffectId::ALL.iter().map(|id| (key(*id), serde_json::json!((fx[id.index()] * 1000.0).round() / 1000.0))).collect();
            });
            if driving || test.is_some() || peak.iter().any(|&p| p > 0.0) {
                quiet_since = Instant::now();
            } else if quiet_since.elapsed() > IDLE_CLOSE {
                out = None;
                eprintln!("laptrace-server: shaker: quiet for {} s, released the audio device", IDLE_CLOSE.as_secs());
                self.set_status(|s| {
                    s.state = "idle";
                    s.device = None;
                });
            }
        }
    }
}

fn key(id: EffectId) -> String {
    serde_json::to_value(id).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
}

// ---------------------------------------------------------------- HTTP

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

/// Play one effect (or a tone on one position) for about a second.
pub async fn test_http(State(app): State<crate::Shared>, Json(kind): Json<TestKind>) -> Result<Json<Status>, (StatusCode, String)> {
    let cfg = app.shaker.config();
    if !cfg.enabled {
        return Err((StatusCode::CONFLICT, "Shakers are off.".into()));
    }
    if cfg.muted || cfg.master <= 0.0 {
        return Err((StatusCode::CONFLICT, "Muted: raise the volume or unmute to hear the test.".into()));
    }
    *app.shaker.test.lock().unwrap() = Some((kind, Instant::now()));
    Ok(Json(app.shaker.status()))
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
        assert_eq!(serde_json::from_str::<TestKind>(r#"{"position":"rear"}"#).unwrap(), TestKind::Position(Position::Rear));
        assert_eq!(key(EffectId::Lockup), "lockup");
    }
}
