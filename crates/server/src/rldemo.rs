//! One-button demo lap of the RL driver (#220).
//!
//! "Watch the RL driver lap <combo>" chains parts that already exist:
//!
//! 1. **Launch**: EVO launch + auto-start (evolaunch.rs, evoauto.rs #181/#188)
//!    puts the car in the pit box. Skipped when the combo is already live with
//!    the car in the pits (any game: that is how an AC combo runs).
//! 2. **Drive**: the RL driver's Arm with Start from the pits (mldrive.rs,
//!    #210) for `laps` timed laps after the out-lap. Every stop of the arm
//!    switch and of drive.py still applies; this only watches it.
//! 3. **Stop**: the switch off once the laps are recorded (mlreal.rs stores
//!    them as `rl-real` ghost laps), and the driver process gone.
//! 4. **Replay**: the compare page, the player's best (A) against the newest RL
//!    lap of the run (B), playing (ghostplay.ts, #192).
//!
//! Cancel works in every phase: it stops auto-start's keys or the driver. It
//! never closes or otherwise touches the game.
//!
//! The run is a state machine advanced by [`Demo::tick`] against an [`Env`],
//! so tests drive it with fakes; the server's thread uses [`RealEnv`]. A test
//! server (port != 8420) started with `LAPTRACE_RLDEMO_FAKE=1` uses a scripted
//! fake instead, for screenshots without a game.
//!
//! HTTP: `GET /api/rldemo?model=<path>` (the run, and whether it may start),
//! `POST /api/rldemo/start {model, laps}`, `POST /api/rldemo/cancel`.

use crate::mlproc;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Laps the button offers; the default.
pub const MAX_LAPS: u32 = 3;
pub const DEFAULT_LAPS: u32 = 1;
const TICK: Duration = Duration::from_millis(250);
/// Auto-start done: how long until laptrace sees the session live.
const LIVE_WAIT_MS: u64 = 60_000;
/// Launch with no auto-start report at all: give up after this.
const LAUNCH_WAIT_MS: u64 = 10 * 60_000;
/// After Stop: how long the driver gets to release and exit.
const STOP_WAIT_MS: u64 = 8_000;

// ------------------------------------------------------------------ the world outside

/// Auto-start's run, as the demo needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Auto {
    pub doing: String,
    pub finished: bool,
    pub stopped: Option<String>,
}

/// The arm switch, as the demo needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Driver {
    /// The switch is arming or armed.
    pub on: bool,
    /// The driver has taken over.
    pub engaged: bool,
    /// Why the switch last went off.
    pub reason: Option<String>,
    /// The driver's own phase: "pit exit", "handover", "rl".
    pub phase: Option<String>,
    /// Waiting to take over: why.
    pub waiting: Option<String>,
    /// The driver process is running.
    pub running: bool,
}

/// An RL lap recorded during the run.
#[derive(Clone, Debug, PartialEq)]
pub struct RlLap {
    pub id: i64,
    pub timed: bool,
    pub valid: bool,
}

pub trait Env {
    fn now_ms(&self) -> u64;
    /// The model file for this path, if it is one of the listed models: its combo.
    fn model_combo(&self, model: &str) -> Option<String>;
    fn has_pitout(&self, combo: &str) -> bool;
    /// The virtual pad exists (the game must have seen it at launch).
    fn pad(&self) -> bool;
    /// The player's best lap of the combo (the replay's A).
    fn best_lap(&self, combo: &str) -> Option<i64>;
    /// The combo laptrace sees live, and whether the car is in the pits.
    fn live(&self) -> Option<(String, bool)>;
    /// A game process ("ac", "evo", ...) is running.
    fn game_running(&self) -> Option<String>;
    fn autostart_enabled(&self) -> bool;
    /// AC (#281): why the demo cannot start AC for this combo (controls preset, content).
    fn ac_ready(&self, combo: &str) -> Result<(), String>;
    /// Start EVO (auto-start follows it), or AC in a Hotlap (acrl.rs).
    fn launch(&mut self, combo: &str) -> Result<(), String>;
    fn autostart(&self) -> Option<Auto>;
    fn cancel_autostart(&mut self);
    fn arm(&mut self, model: &str) -> Result<(), String>;
    fn driver(&self) -> Driver;
    fn stop_driver(&mut self, reason: &str);
    /// RL laps of the combo recorded since `since_ms`, oldest first.
    fn rl_laps(&self, combo: &str, since_ms: u64) -> Vec<RlLap>;
    /// Before each tick (the screenshot fake moves its clock).
    fn sync(&mut self) {}
}

// ------------------------------------------------------------------ the run

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Launch,
    Drive,
    Stop,
    Replay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Done,
    Cancelled,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    /// Auto-start is running.
    Auto,
    /// Auto-start finished: waiting to see the session live.
    Live { since: u64 },
    /// The switch is on: counting laps.
    Laps,
    /// Stop sent: waiting for the driver to exit.
    Exit { since: u64 },
}

#[derive(Clone, Debug, Serialize)]
pub struct View {
    pub id: u64,
    pub combo: String,
    pub model: String,
    pub laps: u32,
    pub started_ms: u64,
    pub phase: Phase,
    /// The launch was not needed (the combo was live in the pits).
    pub launch_skipped: bool,
    pub doing: String,
    pub laps_done: u32,
    pub outcome: Option<Outcome>,
    pub reason: Option<String>,
    /// The player's best and the RL lap, once there is something to replay.
    pub best_lap: Option<i64>,
    pub rl_lap: Option<i64>,
    pub replay: Option<String>,
}

#[derive(Debug)]
pub struct Demo {
    v: View,
    wait: Wait,
    cancel: bool,
}

/// Why the demo cannot start for this model now; None = it can.
pub fn check(env: &dyn Env, model: &str) -> Result<String, String> {
    let combo = env.model_combo(model).ok_or("Pick a model from the list first.")?;
    let ac = is_ac(&combo); // AC starts on track (Hotlap, acrl.rs): the pit exit only from the pits
    if (!ac || env.live().is_some_and(|(l, pits)| l == combo && pits)) && !env.has_pitout(&combo) {
        return Err(format!("No pit-exit path for {combo}: the demo starts from the pits (drive a few pit exits yourself, then extract it)."));
    }
    if env.best_lap(&combo).is_none() {
        return Err(format!("No lap of yours on {combo} to compare with."));
    }
    if !env.pad() {
        return Err("Turn the virtual pad on first (before the game starts).".into());
    }
    if env.driver().on || env.driver().running {
        return Err("The RL driver is already running: stop it first.".into());
    }
    match env.live() {
        Some((live, true)) if live == combo => {}
        Some((live, false)) if live == combo && !ac => return Err("The car is out on track: drive into the pits first (the demo starts from the pits).".into()),
        Some((live, false)) if live == combo => {}
        Some((live, _)) => return Err(format!("{live} is live, not {combo}.")),
        None => {
            if let Some(g) = env.game_running() {
                return Err(format!("{} is running but not in a session: get into the pits, or close it.", crate::rigbusy::label(&g)));
            }
            if ac {
                env.ac_ready(&combo)?;
            } else if !combo.starts_with("evo-") {
                return Err("Only EVO and AC start by themselves: start the session yourself and drive into the pits, then press this.".into());
            }
            if !ac && !env.autostart_enabled() {
                return Err("Turn EVO auto-start on in the launcher first.".into());
            }
        }
    }
    Ok(combo)
}

/// The player's best (A) against the RL lap (B), playing at normal speed.
pub fn replay_href(best: i64, rl: i64) -> String {
    format!("#/compare/{best}/{rl}?play=1")
}

impl Demo {
    /// Check, then start: launch, or straight to driving when the combo is live in the pits.
    pub fn start(env: &mut dyn Env, id: u64, model: &str, laps: Option<u32>) -> Result<Demo, String> {
        let combo = check(env, model)?;
        let laps = laps.unwrap_or(DEFAULT_LAPS).clamp(1, MAX_LAPS);
        let now = env.now_ms();
        let skip = env.live().is_some();
        let mut d = Demo {
            v: View {
                id,
                combo,
                model: model.to_string(),
                laps,
                started_ms: now,
                phase: Phase::Launch,
                launch_skipped: skip,
                doing: String::new(),
                laps_done: 0,
                outcome: None,
                reason: None,
                best_lap: None,
                rl_lap: None,
                replay: None,
            },
            wait: Wait::Auto,
            cancel: false,
        };
        if skip {
            d.drive(env);
        } else if is_ac(&d.v.combo) {
            env.launch(&d.v.combo)?;
            d.wait = Wait::Live { since: now };
            d.v.doing = "Starting AC: a Hotlap, alone".into();
            eprintln!("laptrace-server: RL demo: launching AC (Hotlap) for {}", d.v.combo);
        } else {
            env.launch(&d.v.combo)?;
            d.v.doing = "Starting EVO".into();
            eprintln!("laptrace-server: RL demo: launching EVO for {}", d.v.combo);
        }
        Ok(d)
    }

    pub fn view(&self) -> &View {
        &self.v
    }

    pub fn finished(&self) -> bool {
        self.v.outcome.is_some()
    }

    pub fn cancel(&mut self) {
        if !self.finished() {
            self.cancel = true;
        }
    }

    fn end(&mut self, outcome: Outcome, reason: Option<String>) {
        if let Some(r) = &reason {
            eprintln!("laptrace-server: RL demo {:?} in {:?}: {r}", outcome, self.v.phase);
        }
        self.v.outcome = Some(outcome);
        self.v.reason = reason;
        self.v.doing.clear();
    }

    fn drive(&mut self, env: &mut dyn Env) {
        self.v.phase = Phase::Drive;
        match env.arm(&self.v.model) {
            Ok(()) => {
                self.wait = Wait::Laps;
                self.v.doing = "Arming: the driver waits for the car, then drives out of the pits".into();
            }
            Err(e) => self.end(Outcome::Failed, Some(format!("Could not arm the RL driver: {e}"))),
        }
    }

    fn stop(&mut self, env: &mut dyn Env, reason: &str) {
        self.v.phase = Phase::Stop;
        self.v.doing = "Stopping the driver (throttle off, brake, release)".into();
        env.stop_driver(reason);
        self.wait = Wait::Exit { since: env.now_ms() };
    }

    /// The newest timed lap of the run (valid first), else any; with the player's best.
    fn pick_replay(&mut self, env: &dyn Env) {
        let laps = env.rl_laps(&self.v.combo, self.v.started_ms);
        let pick = laps.iter().rev().find(|l| l.timed && l.valid).or_else(|| laps.iter().rev().find(|l| l.timed)).or(laps.last());
        self.v.rl_lap = pick.map(|l| l.id);
        self.v.best_lap = env.best_lap(&self.v.combo);
        self.v.replay = match (self.v.best_lap, self.v.rl_lap) {
            (Some(b), Some(r)) => Some(replay_href(b, r)),
            _ => None,
        };
    }

    pub fn tick(&mut self, env: &mut dyn Env) {
        if self.finished() {
            return;
        }
        let now = env.now_ms();
        if self.cancel {
            self.cancel = false;
            match self.wait {
                Wait::Auto | Wait::Live { .. } => {
                    env.cancel_autostart();
                    self.end(Outcome::Cancelled, Some("Cancelled while starting the game (the game is left as it is).".into()));
                }
                Wait::Laps => {
                    self.stop(env, "demo cancelled");
                    // waits for the driver to be gone, then ends as cancelled in Drive
                    self.v.phase = Phase::Drive;
                    self.v.reason = Some("Cancelled while driving.".into());
                }
                Wait::Exit { .. } => self.v.reason = Some("Cancelled while stopping.".into()),
            }
            return;
        }
        match self.wait {
            Wait::Auto => match env.autostart() {
                Some(a) if a.finished => match a.stopped {
                    Some(why) => self.end(Outcome::Failed, Some(format!("Auto-start stopped: {why}"))),
                    None => {
                        self.wait = Wait::Live { since: now };
                        self.v.doing = "In the pits: waiting for laptrace to see the car".into();
                    }
                },
                Some(a) => self.v.doing = format!("Auto-start: {}", a.doing),
                None if now.saturating_sub(self.v.started_ms) > LAUNCH_WAIT_MS => self.end(Outcome::Failed, Some("Auto-start never reported.".into())),
                None => {}
            },
            Wait::Live { since } => match env.live() {
                Some((live, _)) if live != self.v.combo => {
                    self.end(Outcome::Failed, Some(format!("The game started {live}, not {}: pick the car and track in the launcher.", self.v.combo)))
                }
                Some((_, true)) => self.drive(env),
                Some((_, false)) if is_ac(&self.v.combo) => self.drive(env), // the Hotlap spot, on track
                Some((_, false)) => self.end(Outcome::Failed, Some("The car is not in the pits: the demo starts from the pits.".into())),
                None if now.saturating_sub(since) > live_wait_ms(&self.v.combo) => {
                    self.end(Outcome::Failed, Some(format!("laptrace did not see the session within {} s.", live_wait_ms(&self.v.combo) / 1000)))
                }
                None => {}
            },
            Wait::Laps => {
                let laps = env.rl_laps(&self.v.combo, self.v.started_ms);
                self.v.laps_done = laps.iter().filter(|l| l.timed).count() as u32;
                let d = env.driver();
                if self.v.laps_done >= self.v.laps {
                    let n = self.v.laps;
                    self.stop(env, &format!("demo: {n} lap{} done", if n > 1 { "s" } else { "" }));
                } else if !d.on {
                    // Any stop of the switch or the driver ends the demo; what it drove is still shown.
                    let why = d.reason.unwrap_or_else(|| "the driver stopped".into());
                    self.v.phase = Phase::Replay;
                    self.pick_replay(env);
                    let out = if self.v.replay.is_some() { Outcome::Done } else { Outcome::Failed };
                    self.end(out, Some(format!("The driver stopped before {} lap{}: {why}", self.v.laps, if self.v.laps > 1 { "s" } else { "" })));
                } else {
                    self.v.doing = match (&d.phase, &d.waiting) {
                        (_, Some(w)) if !d.engaged => format!("Waiting to take over: {w}"),
                        _ if !d.engaged => "Arming: click into the game".into(),
                        (Some(p), _) if p == "launch" => "Launching onto the racing line".into(),
                        (Some(p), _) if p != "rl" => format!("Leaving the pits ({})", phase_word(p)),
                        _ if laps.is_empty() => "Out-lap".into(),
                        _ => format!("Lap {} of {}", self.v.laps_done + 1, self.v.laps),
                    };
                }
            }
            Wait::Exit { since } => {
                if env.driver().running && now.saturating_sub(since) < STOP_WAIT_MS {
                    return;
                }
                if self.v.reason.is_some() {
                    let r = self.v.reason.take();
                    return self.end(Outcome::Cancelled, r);
                }
                self.v.phase = Phase::Replay;
                self.pick_replay(env);
                match self.v.replay {
                    Some(_) => self.end(Outcome::Done, None),
                    None => self.end(Outcome::Failed, Some("No RL lap or best lap to replay.".into())),
                }
            }
        }
    }
}

fn is_ac(combo: &str) -> bool {
    combo.starts_with("ac-")
}

/// From the launch to telemetry: AC loads through CM, slower than EVO's auto-start.
fn live_wait_ms(combo: &str) -> u64 {
    if is_ac(combo) { crate::acrl::LIVE_WAIT.as_millis() as u64 } else { LIVE_WAIT_MS }
}

fn phase_word(p: &str) -> &str {
    match p {
        "pit exit" => "pit exit",
        "handover" => "handing over to the policy",
        other => other,
    }
}

// ------------------------------------------------------------------ the real world

/// data.py's combo_id: game-track-layout-car, each part slugged.
pub fn combo_id(game: &str, track: &str, layout: &str, car: &str) -> String {
    let slug = |s: &str| s.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect::<String>().trim_matches('_').to_lowercase();
    [game, track, if layout.is_empty() { "default" } else { layout }, car].map(slug).join("-")
}

pub struct RealEnv {
    app: crate::Shared,
}

impl RealEnv {
    fn conn(&self) -> Option<rusqlite::Connection> {
        crate::store::open(&self.app.db_path).ok()
    }
}

impl Env for RealEnv {
    fn now_ms(&self) -> u64 {
        crate::evolaunch::now_ms()
    }
    fn model_combo(&self, model: &str) -> Option<String> {
        let root = mlproc::procs().lock().unwrap().cfg.models.clone();
        mlproc::list_models(&root).into_iter().find(|m| m.path == model).map(|m| m.combo)
    }
    fn has_pitout(&self, combo: &str) -> bool {
        let root = mlproc::procs().lock().unwrap().cfg.models.clone();
        crate::mldrive::find_pitout(&root, combo).is_some()
    }
    fn pad(&self) -> bool {
        mlproc::procs().lock().unwrap().device()
    }
    fn best_lap(&self, combo: &str) -> Option<i64> {
        let c = self.conn()?;
        let mut st = c
            .prepare("SELECT id, game, track, layout, car FROM laps WHERE source = 'player' AND valid = 1 AND kind = 'timed' AND excluded = 0 ORDER BY lap_ms, id")
            .ok()?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))).ok()?;
        rows.flatten().find(|(_, g, t, l, c)| combo_id(g, t, l, c) == combo).map(|r| r.0)
    }
    fn live(&self) -> Option<(String, bool)> {
        let l = self.app.live.lock().unwrap();
        if !l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return None;
        }
        let st = l.statics.as_ref()?;
        let combo = combo_id(l.game.map_or("ac", laptrace_proto::Game::name), &st.track, &st.track_config, &st.car);
        let pits = l.graphics.as_ref().is_some_and(|g| g.is_in_pit != 0)
            || l.cars.as_ref().and_then(|c| c.cars.iter().find(|x| !x.ai)).is_some_and(|c| c.in_pitlane);
        Some((combo, pits))
    }
    fn game_running(&self) -> Option<String> {
        crate::rigbusy::running().map(|g| g.game.to_string())
    }
    fn autostart_enabled(&self) -> bool {
        crate::evoauto::load(&self.app.db_path).enabled
    }
    fn ac_ready(&self, combo: &str) -> Result<(), String> {
        crate::acrl::ready(&self.app, combo)
    }
    fn launch(&mut self, combo: &str) -> Result<(), String> {
        if is_ac(combo) {
            return crate::acrl::launch_hotlap(&self.app, combo).map(|_| ());
        }
        let t = crate::evolaunch::launch(false)?;
        crate::evoauto::on_launch(&self.app, t, true);
        Ok(())
    }
    fn autostart(&self) -> Option<Auto> {
        crate::evoauto::progress().map(|p| Auto { doing: p.doing, finished: p.finished, stopped: p.stopped })
    }
    fn cancel_autostart(&mut self) {
        crate::evoauto::cancel();
    }
    fn arm(&mut self, model: &str) -> Result<(), String> {
        crate::mldrive::arm_now(Some(model.to_string()), crate::mldrive::MAX_S, true).map_err(|(_, e)| e)
    }
    fn driver(&self) -> Driver {
        let v = crate::mldrive::view_now();
        let running = {
            let p = mlproc::procs().lock().unwrap();
            p.live.running() && p.live.label.as_deref() == Some("drive")
        };
        Driver {
            on: v.phase != "off",
            engaged: v.engaged,
            reason: v.reason,
            phase: v.driver.as_ref().and_then(|d| d.phase.clone()),
            waiting: v.driver.as_ref().and_then(|d| d.waiting.clone()),
            running,
        }
    }
    fn stop_driver(&mut self, reason: &str) {
        crate::mldrive::stop_now(reason);
    }
    fn rl_laps(&self, combo: &str, since_ms: u64) -> Vec<RlLap> {
        let Some(c) = self.conn() else { return Vec::new() };
        crate::mlreal::rl_laps(&c, 50)
            .unwrap_or_default()
            .into_iter()
            .rev()
            .filter(|l| l.recorded_at >= since_ms as i64 && combo_id(&l.game, &l.track, &l.layout, &l.car) == combo)
            .map(|l| RlLap { id: l.id, timed: l.kind == "timed", valid: l.valid })
            .collect()
    }
}

// ------------------------------------------------------------------ a scripted fake (tests, screenshots)

/// A game, a launcher and a driver that only exist in memory; time moves
/// only by [`Fake::advance`], which also applies the script.
#[derive(Debug, Clone)]
pub struct Fake {
    pub t: Arc<Mutex<u64>>,
    pub combo: String,
    pub pitout: bool,
    pub best: Option<i64>,
    pub pad: bool,
    pub auto_on: bool,
    /// What the game is doing.
    pub live: Option<(String, bool)>,
    pub game: Option<String>,
    pub launched: u32,
    pub launched_combo: Option<String>,
    pub launch_err: Option<String>,
    pub ac_ready: Result<(), String>,
    pub auto: Option<Auto>,
    pub auto_cancelled: bool,
    pub driver: Driver,
    pub armed: u32,
    pub stops: Vec<String>,
    pub laps: Vec<(u64, RlLap)>,
    /// Scripted: (from ms, what changes) applied as time passes.
    pub script: Vec<(u64, Change)>,
}

#[derive(Debug, Clone)]
pub enum Change {
    Auto(Auto),
    Live(Option<(String, bool)>),
    Engaged(Option<String>),
    Lap(RlLap),
    /// A safety stop (tests only so far).
    #[cfg_attr(not(test), allow(dead_code))]
    DriverOff(String),
}

impl Fake {
    pub fn new(combo: &str) -> Fake {
        Fake {
            t: Arc::new(Mutex::new(1_000_000)),
            combo: combo.into(),
            pitout: true,
            best: Some(7),
            pad: true,
            auto_on: true,
            live: None,
            game: None,
            launched: 0,
            launched_combo: None,
            launch_err: None,
            ac_ready: Ok(()),
            auto: None,
            auto_cancelled: false,
            driver: Driver::default(),
            armed: 0,
            stops: Vec::new(),
            laps: Vec::new(),
            script: Vec::new(),
        }
    }

    pub fn advance(&mut self, ms: u64) {
        *self.t.lock().unwrap() += ms;
        self.apply();
    }

    fn apply(&mut self) {
        let now = *self.t.lock().unwrap();
        while self.script.first().is_some_and(|(at, _)| *at <= now) {
            let (_, c) = self.script.remove(0);
            match c {
                Change::Auto(a) => self.auto = Some(a),
                Change::Live(l) => self.live = l,
                Change::Engaged(p) => {
                    if self.driver.on {
                        self.driver.engaged = true;
                        self.driver.phase = p;
                    }
                }
                Change::Lap(l) => self.laps.push((now, l)),
                Change::DriverOff(r) => {
                    self.driver.on = false;
                    self.driver.running = false;
                    self.driver.reason = Some(r);
                }
            }
        }
    }

}

impl Env for Fake {
    fn now_ms(&self) -> u64 {
        *self.t.lock().unwrap()
    }
    fn model_combo(&self, model: &str) -> Option<String> {
        model.strip_suffix(".rl.pt").map(|m| m.rsplit('/').next().unwrap_or(m).to_string()).filter(|c| *c == self.combo)
    }
    fn has_pitout(&self, _: &str) -> bool {
        self.pitout
    }
    fn pad(&self) -> bool {
        self.pad
    }
    fn best_lap(&self, _: &str) -> Option<i64> {
        self.best
    }
    fn live(&self) -> Option<(String, bool)> {
        self.live.clone()
    }
    fn game_running(&self) -> Option<String> {
        self.game.clone()
    }
    fn autostart_enabled(&self) -> bool {
        self.auto_on
    }
    fn ac_ready(&self, _: &str) -> Result<(), String> {
        self.ac_ready.clone()
    }
    fn launch(&mut self, combo: &str) -> Result<(), String> {
        if let Some(e) = &self.launch_err {
            return Err(e.clone());
        }
        self.launched += 1;
        self.launched_combo = Some(combo.into());
        if is_ac(combo) {
            self.game = Some("ac".into());
            return Ok(());
        }
        self.game = Some("evo".into());
        self.auto = Some(Auto { doing: "Waiting for EVO's main menu".into(), ..Auto::default() });
        Ok(())
    }
    fn autostart(&self) -> Option<Auto> {
        self.auto.clone()
    }
    fn cancel_autostart(&mut self) {
        self.auto_cancelled = true;
        if let Some(a) = &mut self.auto {
            a.finished = true;
            a.stopped = Some("Stopped by hand.".into());
        }
    }
    fn arm(&mut self, _: &str) -> Result<(), String> {
        self.armed += 1;
        self.driver = Driver { on: true, running: true, waiting: Some("the car is in the pits".into()), ..Driver::default() };
        Ok(())
    }
    fn driver(&self) -> Driver {
        self.driver.clone()
    }
    fn stop_driver(&mut self, reason: &str) {
        self.stops.push(reason.into());
        self.driver.on = false;
        self.driver.running = false;
        self.driver.reason = Some(reason.into());
    }
    fn rl_laps(&self, _: &str, since_ms: u64) -> Vec<RlLap> {
        self.laps.iter().filter(|(t, _)| *t >= since_ms).map(|(_, l)| l.clone()).collect()
    }
}

/// The screenshot fake: a clock that runs, and a script relative to the start.
struct ScreenshotEnv {
    f: Fake,
    t0: std::time::Instant,
    base: u64,
}

impl ScreenshotEnv {
    fn new(combo: &str) -> ScreenshotEnv {
        let mut f = Fake::new(combo);
        f.best = Some(1);
        let base = *f.t.lock().unwrap();
        ScreenshotEnv { f, t0: std::time::Instant::now(), base }
    }
    fn sync(&mut self) {
        let now = self.base + self.t0.elapsed().as_millis() as u64;
        let cur = *self.f.t.lock().unwrap();
        if now > cur {
            self.f.advance(now - cur);
        }
    }
}

impl Env for ScreenshotEnv {
    fn sync(&mut self) {
        ScreenshotEnv::sync(self)
    }
    fn now_ms(&self) -> u64 {
        self.f.now_ms()
    }
    fn model_combo(&self, model: &str) -> Option<String> {
        let root = mlproc::procs().lock().unwrap().cfg.models.clone();
        mlproc::list_models(&root).into_iter().find(|m| m.path == model).map(|m| m.combo).or_else(|| self.f.model_combo(model))
    }
    fn has_pitout(&self, c: &str) -> bool {
        self.f.has_pitout(c)
    }
    fn pad(&self) -> bool {
        true
    }
    fn best_lap(&self, c: &str) -> Option<i64> {
        self.f.best_lap(c)
    }
    fn live(&self) -> Option<(String, bool)> {
        self.f.live()
    }
    fn game_running(&self) -> Option<String> {
        self.f.game_running()
    }
    fn autostart_enabled(&self) -> bool {
        true
    }
    fn ac_ready(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn launch(&mut self, c: &str) -> Result<(), String> {
        self.f.launch(c)?;
        let t = self.f.now_ms();
        let combo = self.f.combo.clone();
        if is_ac(c) {
            self.f.script = vec![(t + 8_000, Change::Live(Some((combo, false))))]; // AC loads, the car on the Hotlap spot
            return Ok(());
        }
        let auto = |doing: &str| Change::Auto(Auto { doing: doing.into(), ..Auto::default() });
        self.f.script = vec![
            (t + 4_000, auto("Waiting 3.0 s for the menu to settle")),
            (t + 7_000, auto("Pit-lane key 1/5: enter")),
            (t + 10_000, Change::Auto(Auto { doing: "In session".into(), finished: true, stopped: None })),
            (t + 11_000, Change::Live(Some((combo, true)))),
        ];
        Ok(())
    }
    fn autostart(&self) -> Option<Auto> {
        self.f.autostart()
    }
    fn cancel_autostart(&mut self) {
        self.f.cancel_autostart()
    }
    fn arm(&mut self, m: &str) -> Result<(), String> {
        self.f.arm(m)?;
        let t = self.f.now_ms();
        let first = if is_ac(&self.f.combo) { "launch" } else { "pit exit" };
        self.f.script.extend([
            (t + 6_000, Change::Engaged(Some(first.into()))),
            (t + 14_000, Change::Engaged(Some("rl".into()))),
            (t + 20_000, Change::Lap(RlLap { id: 2, timed: false, valid: false })),
            (t + 30_000, Change::Lap(RlLap { id: 2, timed: true, valid: true })),
        ]);
        Ok(())
    }
    fn driver(&self) -> Driver {
        self.f.driver()
    }
    fn stop_driver(&mut self, r: &str) {
        self.f.stop_driver(r)
    }
    fn rl_laps(&self, c: &str, s: u64) -> Vec<RlLap> {
        self.f.rl_laps(c, s)
    }
}

// ------------------------------------------------------------------ the server's run

struct Running {
    demo: Demo,
    env: Box<dyn Env + Send>,
}

static RUN: Mutex<Option<Running>> = Mutex::new(None);
static NEXT_ID: Mutex<u64> = Mutex::new(1);

/// The scripted fake: asked for, and never on the real server (port 8420).
fn fake_mode() -> bool {
    std::env::var("LAPTRACE_RLDEMO_FAKE").is_ok_and(|v| v == "1") && mlproc::procs().lock().unwrap().cfg.server != format!("http://localhost:{}", crate::DEFAULT_HTTP_PORT)
}

fn env_for(app: &crate::Shared, model: &str) -> Box<dyn Env + Send> {
    if fake_mode() {
        let combo = std::path::Path::new(model).file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".rl.pt")).unwrap_or("evo-fake").to_string();
        Box::new(ScreenshotEnv::new(&combo))
    } else {
        Box::new(RealEnv { app: app.clone() })
    }
}

fn spawn_ticker() {
    std::thread::Builder::new()
        .name("rldemo".into())
        .spawn(|| loop {
            std::thread::sleep(TICK);
            let mut g = RUN.lock().unwrap();
            let Some(r) = g.as_mut() else { return };
            r.env.sync();
            r.demo.tick(r.env.as_mut());
            if r.demo.finished() {
                return;
            }
        })
        .ok();
}

#[derive(Serialize)]
pub struct Page {
    /// The current or last run.
    pub demo: Option<View>,
    /// The combo the model is for, when the demo may start now.
    pub combo: Option<String>,
    /// Why it may not start now.
    pub refused: Option<String>,
    pub max_laps: u32,
}

#[derive(Deserialize)]
struct PageQuery {
    model: Option<String>,
}

fn page(app: &crate::Shared, model: Option<&str>) -> Page {
    let demo = RUN.lock().unwrap().as_ref().map(|r| r.demo.view().clone());
    let busy = demo.as_ref().is_some_and(|d| d.outcome.is_none());
    let (combo, refused) = match model.filter(|m| !m.is_empty()) {
        _ if busy => (None, Some("The demo is running.".to_string())),
        None => (None, Some("Pick a model first.".into())),
        Some(m) => match check(env_for(app, m).as_ref(), m) {
            Ok(c) => (Some(c), None),
            Err(e) => (None, Some(e)),
        },
    };
    Page { demo, combo, refused, max_laps: MAX_LAPS }
}

async fn view_http(State(app): State<crate::Shared>, Query(q): Query<PageQuery>) -> Json<Page> {
    Json(tokio::task::spawn_blocking(move || page(&app, q.model.as_deref())).await.unwrap_or(Page { demo: None, combo: None, refused: Some("server error".into()), max_laps: MAX_LAPS }))
}

#[derive(Deserialize)]
struct StartBody {
    model: String,
    laps: Option<u32>,
}

async fn start_http(State(app): State<crate::Shared>, Json(b): Json<StartBody>) -> Result<Json<Page>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || {
        {
            let mut g = RUN.lock().unwrap();
            if g.as_ref().is_some_and(|r| !r.demo.finished()) {
                return Err((StatusCode::CONFLICT, "The demo is already running.".to_string()));
            }
            let mut env = env_for(&app, &b.model);
            let id = {
                let mut n = NEXT_ID.lock().unwrap();
                *n += 1;
                *n - 1
            };
            let demo = Demo::start(env.as_mut(), id, &b.model, b.laps).map_err(|e| (StatusCode::CONFLICT, e))?;
            *g = Some(Running { demo, env });
        }
        spawn_ticker();
        Ok(Json(page(&app, Some(&b.model))))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

async fn cancel_http(State(app): State<crate::Shared>) -> Json<Page> {
    if let Some(r) = RUN.lock().unwrap().as_mut() {
        r.demo.cancel();
    }
    Json(tokio::task::spawn_blocking(move || page(&app, None)).await.unwrap_or(Page { demo: None, combo: None, refused: None, max_laps: MAX_LAPS }))
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/rldemo", get(view_http)).route("/api/rldemo/start", post(start_http)).route("/api/rldemo/cancel", post(cancel_http))
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    const COMBO: &str = "evo-kyalami-gp-ferrari_296_gt3";
    const MODEL: &str = "/m/2026-12-02/evo-kyalami-gp-ferrari_296_gt3.rl.pt";

    fn tick(d: &mut Demo, f: &mut Fake, ms: u64) {
        f.advance(ms);
        d.tick(f);
    }

    fn auto_done(f: &mut Fake) {
        f.auto = Some(Auto { doing: "In session".into(), finished: true, stopped: None });
    }

    /// Launch -> pits -> armed -> out-lap -> lap -> stop -> replay.
    fn to_driving(f: &mut Fake) -> Demo {
        let mut d = Demo::start(f, 1, MODEL, Some(1)).unwrap();
        assert_eq!(f.launched, 1);
        assert_eq!(d.view().phase, Phase::Launch);
        tick(&mut d, f, 250);
        assert!(d.view().doing.starts_with("Auto-start:"), "{}", d.view().doing);
        auto_done(f);
        tick(&mut d, f, 250);
        assert_eq!(d.view().phase, Phase::Launch);
        f.live = Some((COMBO.into(), true));
        tick(&mut d, f, 250);
        assert_eq!(d.view().phase, Phase::Drive);
        assert_eq!(f.armed, 1);
        d
    }

    #[test]
    fn the_whole_demo() {
        let mut f = Fake::new(COMBO);
        let mut d = to_driving(&mut f);
        tick(&mut d, &mut f, 250);
        assert!(d.view().doing.starts_with("Waiting to take over"), "{}", d.view().doing);
        f.driver.engaged = true;
        f.driver.phase = Some("pit exit".into());
        tick(&mut d, &mut f, 250);
        assert!(d.view().doing.starts_with("Leaving the pits"));
        f.driver.phase = Some("rl".into());
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().doing, "Out-lap");
        f.laps.push((*f.t.lock().unwrap(), RlLap { id: 40, timed: false, valid: false }));
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().doing, "Lap 1 of 1");
        assert!(f.stops.is_empty());
        f.laps.push((*f.t.lock().unwrap(), RlLap { id: 41, timed: true, valid: true }));
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().phase, Phase::Stop);
        assert_eq!(f.stops, vec!["demo: 1 lap done".to_string()]);
        tick(&mut d, &mut f, 250);
        let v = d.view();
        assert_eq!(v.outcome, Some(Outcome::Done));
        assert_eq!(v.phase, Phase::Replay);
        assert_eq!(v.laps_done, 1);
        assert_eq!(v.replay.as_deref(), Some("#/compare/7/41?play=1"));
        assert!(!v.launch_skipped);
        // A finished demo stays as it is.
        tick(&mut d, &mut f, 250);
        assert_eq!(f.stops.len(), 1);
    }

    #[test]
    fn already_in_the_pits_skips_the_launch() {
        let mut f = Fake::new(COMBO);
        f.live = Some((COMBO.into(), true));
        f.game = Some("evo".into());
        let d = Demo::start(&mut f, 1, MODEL, Some(2)).unwrap();
        assert_eq!(f.launched, 0);
        assert_eq!(f.armed, 1);
        assert!(d.view().launch_skipped);
        assert_eq!(d.view().phase, Phase::Drive);
        assert_eq!(d.view().laps, 2);
        // AC too, when it is live in the pits.
        let ac = "ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup";
        let mut f = Fake::new(ac);
        f.live = Some((ac.into(), true));
        assert!(Demo::start(&mut f, 1, &format!("/m/{ac}.rl.pt"), None).is_ok());
    }

    #[test]
    fn laps_are_clamped() {
        let mut f = Fake::new(COMBO);
        f.live = Some((COMBO.into(), true));
        assert_eq!(Demo::start(&mut f, 1, MODEL, Some(99)).unwrap().view().laps, MAX_LAPS);
        let mut f = Fake::new(COMBO);
        f.live = Some((COMBO.into(), true));
        assert_eq!(Demo::start(&mut f, 1, MODEL, Some(0)).unwrap().view().laps, 1);
    }

    #[test]
    fn refusals() {
        let refused = |f: &mut Fake, model: &str| Demo::start(f, 1, model, None).unwrap_err();
        let mut f = Fake::new(COMBO);
        assert!(refused(&mut f, "/m/other.rl.pt").contains("Pick a model"));
        f.pitout = false;
        assert!(refused(&mut f, MODEL).contains("No pit-exit path"));
        let mut f = Fake::new(COMBO);
        f.best = None;
        assert!(refused(&mut f, MODEL).contains("No lap of yours"));
        let mut f = Fake::new(COMBO);
        f.pad = false;
        assert!(refused(&mut f, MODEL).contains("virtual pad"));
        let mut f = Fake::new(COMBO);
        f.driver.on = true;
        assert!(refused(&mut f, MODEL).contains("already running"));
        let mut f = Fake::new(COMBO);
        f.live = Some((COMBO.into(), false));
        assert!(refused(&mut f, MODEL).contains("into the pits"));
        let mut f = Fake::new(COMBO);
        f.live = Some(("evo-other".into(), true));
        assert!(refused(&mut f, MODEL).contains("evo-other is live"));
        let mut f = Fake::new(COMBO);
        f.game = Some("evo".into());
        assert!(refused(&mut f, MODEL).contains("not in a session"));
        let mut f = Fake::new(COMBO);
        f.auto_on = false;
        assert!(refused(&mut f, MODEL).contains("auto-start on"));
        let acc = "acc-x-default-y";
        let mut f = Fake::new(acc);
        assert!(refused(&mut f, &format!("/m/{acc}.rl.pt")).contains("start by themselves"));
        // AC starts itself in a Hotlap (#281), once its controls are set: acrl.rs tests the rest
        let ac = "ac-x-default-y";
        let mut f = Fake::new(ac);
        f.ac_ready = Err("AC: use the laptrace RL controls first".into());
        assert!(refused(&mut f, &format!("/m/{ac}.rl.pt")).contains("laptrace RL controls"));
        // nothing was started by any refusal
        assert_eq!((f.launched, f.armed), (0, 0));
        let mut f = Fake::new(COMBO);
        f.launch_err = Some("EVO is already running.".into());
        assert_eq!(refused(&mut f, MODEL), "EVO is already running.");
    }

    #[test]
    fn cancel_while_launching() {
        let mut f = Fake::new(COMBO);
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        tick(&mut d, &mut f, 250);
        d.cancel();
        tick(&mut d, &mut f, 250);
        assert!(f.auto_cancelled);
        assert_eq!(d.view().outcome, Some(Outcome::Cancelled));
        assert_eq!(d.view().phase, Phase::Launch);
        assert_eq!(f.armed, 0);
        // cancelling after the end changes nothing
        d.cancel();
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().outcome, Some(Outcome::Cancelled));
    }

    #[test]
    fn cancel_while_waiting_for_the_session() {
        let mut f = Fake::new(COMBO);
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        auto_done(&mut f);
        tick(&mut d, &mut f, 250);
        assert!(d.view().doing.contains("waiting for laptrace"));
        d.cancel();
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().outcome, Some(Outcome::Cancelled));
        assert_eq!(f.armed, 0);
    }

    #[test]
    fn cancel_while_driving_stops_the_driver() {
        let mut f = Fake::new(COMBO);
        let mut d = to_driving(&mut f);
        f.driver.engaged = true;
        tick(&mut d, &mut f, 250);
        d.cancel();
        tick(&mut d, &mut f, 250);
        assert_eq!(f.stops, vec!["demo cancelled".to_string()]);
        assert_eq!(d.view().phase, Phase::Drive, "it ended while driving");
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().outcome, Some(Outcome::Cancelled));
        assert_eq!(d.view().reason.as_deref(), Some("Cancelled while driving."));
        assert!(d.view().replay.is_none());
    }

    #[test]
    fn cancel_while_stopping_skips_the_replay() {
        let mut f = Fake::new(COMBO);
        let mut d = to_driving(&mut f);
        f.laps.push((*f.t.lock().unwrap(), RlLap { id: 41, timed: true, valid: true }));
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().phase, Phase::Stop);
        f.driver.running = true; // still releasing
        d.cancel();
        tick(&mut d, &mut f, 250);
        f.driver.running = false;
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().outcome, Some(Outcome::Cancelled));
        assert!(d.view().replay.is_none());
    }

    #[test]
    fn a_safety_stop_ends_the_demo_and_shows_what_it_drove() {
        let mut f = Fake::new(COMBO);
        let mut d = to_driving(&mut f);
        f.driver.engaged = true;
        f.laps.push((*f.t.lock().unwrap(), RlLap { id: 40, timed: false, valid: false }));
        f.driver.on = false;
        f.driver.reason = Some("driver: wheel moved".into());
        tick(&mut d, &mut f, 250);
        let v = d.view();
        assert_eq!(v.outcome, Some(Outcome::Done));
        assert_eq!(v.replay.as_deref(), Some("#/compare/7/40?play=1"));
        assert!(v.reason.as_deref().unwrap().contains("wheel moved"));
        assert!(f.stops.is_empty(), "the switch is already off");
        // With nothing recorded it failed.
        let mut f = Fake::new(COMBO);
        let mut d = to_driving(&mut f);
        f.driver.on = false;
        f.driver.reason = Some("the game window lost focus".into());
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().outcome, Some(Outcome::Failed));
        assert!(d.view().reason.as_deref().unwrap().contains("lost focus"));
    }

    #[test]
    fn launch_failures() {
        // auto-start stops
        let mut f = Fake::new(COMBO);
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        f.auto = Some(Auto { doing: String::new(), finished: true, stopped: Some("You touched the wheel, so auto-start stopped.".into()) });
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().outcome, Some(Outcome::Failed));
        assert!(d.view().reason.as_deref().unwrap().contains("touched the wheel"));
        // the wrong combo starts
        let mut f = Fake::new(COMBO);
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        auto_done(&mut f);
        tick(&mut d, &mut f, 250);
        f.live = Some(("evo-laguna_seca-gp-mx5".into(), true));
        tick(&mut d, &mut f, 250);
        assert!(d.view().reason.as_deref().unwrap().contains("not evo-kyalami"));
        assert_eq!(f.armed, 0);
        // the session never shows
        let mut f = Fake::new(COMBO);
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        auto_done(&mut f);
        tick(&mut d, &mut f, 250);
        tick(&mut d, &mut f, LIVE_WAIT_MS + 1);
        assert!(d.view().reason.as_deref().unwrap().contains("did not see the session"));
        // auto-start never reports
        let mut f = Fake::new(COMBO);
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        f.auto = None;
        tick(&mut d, &mut f, LAUNCH_WAIT_MS + 1);
        assert_eq!(d.view().outcome, Some(Outcome::Failed));
    }

    #[test]
    fn a_driver_that_will_not_exit_still_ends() {
        let mut f = Fake::new(COMBO);
        let mut d = to_driving(&mut f);
        f.laps.push((*f.t.lock().unwrap(), RlLap { id: 41, timed: true, valid: false }));
        tick(&mut d, &mut f, 250);
        f.driver.running = true;
        tick(&mut d, &mut f, 250);
        assert!(d.view().outcome.is_none());
        tick(&mut d, &mut f, STOP_WAIT_MS);
        assert_eq!(d.view().outcome, Some(Outcome::Done));
        assert_eq!(d.view().rl_lap, Some(41), "an invalid timed lap is still replayed");
    }

    #[test]
    fn the_scripted_fake_runs_through() {
        let mut f = Fake::new(COMBO);
        let t = *f.t.lock().unwrap();
        f.script = vec![(t + 1000, Change::Auto(Auto { doing: "x".into(), finished: true, stopped: None })), (t + 2000, Change::Live(Some((COMBO.into(), true))))];
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        for _ in 0..12 {
            tick(&mut d, &mut f, 250);
        }
        assert_eq!(d.view().phase, Phase::Drive);
        let t = *f.t.lock().unwrap();
        f.script = vec![(t + 500, Change::Engaged(Some("rl".into()))), (t + 1000, Change::Lap(RlLap { id: 5, timed: true, valid: true }))];
        for _ in 0..8 {
            tick(&mut d, &mut f, 250);
        }
        assert_eq!(d.view().replay.as_deref(), Some("#/compare/7/5?play=1"));
        // DriverOff is a safety stop
        let mut f = Fake::new(COMBO);
        f.live = Some((COMBO.into(), true));
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        let t = *f.t.lock().unwrap();
        f.script = vec![(t + 100, Change::DriverOff("session time is up".into()))];
        tick(&mut d, &mut f, 250);
        assert!(d.view().reason.as_deref().unwrap().contains("session time is up"));
    }

    #[test]
    fn combo_ids_match_data_py() {
        assert_eq!(combo_id("evo", "Kyalami", "GP", "ferrari_296_gt3"), COMBO);
        assert_eq!(combo_id("ac", "rt_lime_rock_park", "no_chicane", "ks_mazda_mx5_cup"), "ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup");
        assert_eq!(combo_id("ac", "ks_vallelunga", "", "abarth 500"), "ac-ks_vallelunga-default-abarth_500");
        assert_eq!(combo_id("evo", "Laguna Seca!", "", "x"), "evo-laguna_seca-default-x");
    }

    #[test]
    fn replay_link() {
        assert_eq!(replay_href(3, 9), "#/compare/3/9?play=1");
    }
}
