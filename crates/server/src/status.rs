//! One status for the header dot (#225).
//!
//! GET /api/status → `{state, items}`: the game lock (/api/rig/busy), PC
//! health (the newest sample of the #202 log: temperatures and Xid errors),
//! the newest backup, the voice service (laptrace-voice :8422) and the game
//! data / bridge connection, in that order — then any other /api/health
//! check that needs attention (Ollama, shakers, push-to-talk, disk…), so the
//! dot loses nothing by replacing the old Health dot.
//!
//! Each item is ok / warn / down, `off` (not in use: no game running) or
//! `unknown` (nothing to judge by: the health log is off or silent). `state`
//! is the worst of ok / warn / down; unknown and off never colour the dot.
//!
//! Device checks (push-to-talk's wheel and mic, the shakers' audio device)
//! are `off` while no game runs: a wheel powered down between sessions is
//! normal, not a fault (#236). With a game running they keep their own level.
//!
//! Backups: the #203 backup module was not on main when this was written, so
//! the backup item comes from the Health page's backup check (newest file in
//! the backups folder, late after 36 h).
//! TODO(#203): read the backup module's own last-run status once it lands.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::health::{self, Level};
use crate::healthlog::Sample;
use crate::rigbusy::Busy;

/// GPU temperatures (°C) that need a look / are dangerous.
const GPU_WARN: f32 = 83.0;
const GPU_DOWN: f32 = 90.0;
const CPU_WARN: f32 = 85.0;
const CPU_DOWN: f32 = 95.0;
/// A health sample older than this means the log stopped (it samples every 10 s).
const LOG_STALE: f64 = 60.0;
/// Xid lines this recent turn the PC item red.
const XID_WINDOW: f64 = 600.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State3 {
    Unknown,
    Off,
    Ok,
    Warn,
    Down,
}

impl From<Level> for State3 {
    fn from(l: Level) -> Self {
        match l {
            Level::Off => State3::Off,
            Level::Ok => State3::Ok,
            Level::Warn => State3::Warn,
            Level::Down => State3::Down,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub state: State3,
    pub detail: String,
    /// The one-line fix (a command), when something is wrong.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// The page of this site where it is looked at or set up.
    pub link: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub state: State3,
    pub items: Vec<Item>,
}

fn item(id: &str, name: &str, state: State3, detail: impl Into<String>, link: &str) -> Item {
    Item { id: id.into(), name: name.into(), state, detail: detail.into(), fix: None, link: link.into() }
}

/// The game lock: information, never a problem.
pub fn lock_item(b: &Busy, now: f64) -> Item {
    let detail = match (b.name, b.since) {
        (None, _) => "No game running: builds and training may run".to_string(),
        (Some(n), since) => {
            let mins = since.map(|s| ((now - s) / 60.0).max(0.0).round() as i64);
            let run = match mins {
                Some(m) if m >= 60 => format!("{n} running for {} h {} min", m / 60, m % 60),
                Some(m) => format!("{n} running for {m} min"),
                None => format!("{n} running"),
            };
            let what = if b.in_session { "driving" } else { "in the menus" };
            format!("{run}, {what}: builds and training wait")
        }
    };
    item("lock", "Game lock", State3::Ok, detail, "#/health")
}

/// PC health from the newest sample of the health log.
/// `enabled`: LAPTRACE_HEALTHLOG is not off. `recent`: samples of the last minutes, oldest first.
pub fn rig_item(enabled: bool, recent: &[Sample], now: f64) -> Item {
    let c = |s, d: String| item("pc", "PC health", s, d, "#/health");
    if !enabled {
        return c(State3::Unknown, "Health log is off (LAPTRACE_HEALTHLOG=off)".into());
    }
    let Some(last) = recent.last().filter(|s| now - s.t < LOG_STALE) else {
        return c(State3::Unknown, "No health sample in the last minute".into());
    };
    let xid: Vec<&String> = recent.iter().filter(|s| now - s.t < XID_WINDOW).flat_map(|s| &s.xid).collect();
    if let Some(x) = xid.last() {
        let mut it = c(State3::Down, format!("GPU driver error (Xid) in the last 10 min: {x}"));
        it.fix = Some("Close the game and heavy jobs; reboot the PC if it keeps happening".into());
        return it;
    }
    let mut state = State3::Ok;
    let mut hot = Vec::new();
    for g in &last.gpus {
        if let Some(t) = g.temp_c {
            let s = if t >= GPU_DOWN { State3::Down } else if t >= GPU_WARN { State3::Warn } else { State3::Ok };
            state = state.max(s);
            hot.push(format!("{} {t:.0} °C", if g.name.is_empty() { format!("GPU {}", g.i) } else { g.name.clone() }));
        }
    }
    if let Some(t) = last.cpu_c {
        let s = if t >= CPU_DOWN { State3::Down } else if t >= CPU_WARN { State3::Warn } else { State3::Ok };
        state = state.max(s);
        hot.push(format!("CPU {t:.0} °C"));
    }
    let detail = if hot.is_empty() { "No temperature sensors read".to_string() } else { hot.join(", ") };
    let mut it = c(state, detail);
    if state >= State3::Warn {
        it.fix = Some("Stop GPU training or builds while it is this hot".into());
    }
    it
}

/// A Health page check as a status item, under its own id.
pub fn from_check(c: &health::Check, id: &str, name: &str, link: &str) -> Item {
    Item {
        id: id.into(),
        name: name.into(),
        state: c.state.into(),
        detail: c.detail.clone(),
        fix: c.fix.clone(),
        link: c.link.map(String::from).unwrap_or_else(|| link.into()),
    }
}

/// Health checks that judge a device being plugged in and powered (#236).
const DEVICE_CHECKS: [&str; 2] = ["talk", "shaker"];

/// A device check while no game runs: a missing device is `off`, not a fault.
/// Warnings that are settings (no talk button bound) and ok stay as they are.
pub fn device_item(c: &health::Check, game_running: bool) -> Item {
    let mut it = from_check(c, c.id, c.name, "#/health");
    if !game_running && it.state == State3::Down {
        it.state = State3::Off;
        it.detail = format!("{} (no game running)", it.detail);
        it.fix = None;
    }
    it
}

/// The five items in order, then the other Health checks needing attention.
/// `game_running`: a game process exists (the game lock is held).
pub fn assemble(lock: Item, pc: Item, checks: &[health::Check], game_running: bool) -> Status {
    let find = |id: &str| checks.iter().find(|c| c.id == id);
    let missing = |id: &str, name: &str| item(id, name, State3::Unknown, "No answer from the health checks", "#/health");
    let mut items = vec![lock, pc];
    items.push(find("backup").map_or_else(|| missing("backup", "Backups"), |c| from_check(c, "backup", "Backups", "#/health")));
    items.push(find("voice").map_or_else(|| missing("voice", "Voice"), |c| from_check(c, "voice", "Voice", "#/health")));
    items.push(find("game").map_or_else(|| missing("bridge", "Bridge"), |c| from_check(c, "bridge", "Bridge", "#/launch")));
    for c in checks {
        if matches!(c.id, "backup" | "voice" | "game") || c.state < Level::Warn {
            continue;
        }
        let it = if DEVICE_CHECKS.contains(&c.id) { device_item(c, game_running) } else { from_check(c, c.id, c.name, "#/health") };
        items.push(it);
    }
    Status { state: overall(&items), items }
}

/// The worst of ok / warn / down; unknown and off count as ok.
pub fn overall(items: &[Item]) -> State3 {
    items.iter().map(|i| i.state).max().unwrap_or(State3::Ok).max(State3::Ok)
}

fn now_s() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

async fn status_http(State(app): State<crate::Shared>) -> Json<Status> {
    let age: Option<Duration> = app.live.lock().unwrap().last_rx.map(|t| t.elapsed());
    let dir = crate::healthlog::dir_for(&app.db_path);
    let enabled = !std::env::var("LAPTRACE_HEALTHLOG").is_ok_and(|v| v == "off");
    let now = now_s();
    let launch = tokio::task::spawn_blocking(|| crate::bridgecheck::check_all(&crate::evomods::steamapps_dir(), &crate::platform::steam_roots()));
    let (game, recent, h) = tokio::join!(
        tokio::task::spawn_blocking(crate::rigbusy::running),
        tokio::task::spawn_blocking(move || crate::healthlog::read_since(&dir, now - XID_WINDOW)),
        health::cached(&app),
    );
    let busy = crate::rigbusy::busy(game.ok().flatten(), age);
    let recent = recent.unwrap_or_default();
    let mut st = assemble(lock_item(&busy, now), rig_item(enabled, &recent, now), &h.checks, busy.busy);
    if let Ok(games) = launch.await {
        st.items.extend(crate::bridgecheck::status_items(&games));
        st.state = overall(&st.items);
    }
    Json(st)
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/status", get(status_http))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::healthlog::Gpu;

    fn busy(name: Option<&'static str>, since: Option<f64>, in_session: bool) -> Busy {
        Busy { busy: name.is_some(), game: name.map(|_| "evo"), name, pid: name.map(|_| 42), since, in_session }
    }

    fn sample(t: f64, gpu: Option<f32>, cpu: Option<f32>, xid: &[&str]) -> Sample {
        Sample {
            t,
            gpus: gpu.map(|c| vec![Gpu { i: 0, name: "RTX 4090".into(), temp_c: Some(c), ..Default::default() }]).unwrap_or_default(),
            cpu_c: cpu,
            xid: xid.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    fn check(id: &'static str, name: &'static str, state: Level) -> health::Check {
        health::Check { id, name, state, detail: format!("{name} detail"), fix: None, link: None }
    }

    #[test]
    fn lock_is_information_only() {
        let i = lock_item(&busy(None, None, false), 1000.0);
        assert_eq!(i.state, State3::Ok);
        assert!(i.detail.starts_with("No game running"));
        let i = lock_item(&busy(Some("AC EVO"), Some(1000.0 - 75.0 * 60.0), true), 1000.0);
        assert_eq!(i.state, State3::Ok);
        assert_eq!(i.detail, "AC EVO running for 1 h 15 min, driving: builds and training wait");
        let i = lock_item(&busy(Some("AC EVO"), None, false), 1000.0);
        assert_eq!(i.detail, "AC EVO running, in the menus: builds and training wait");
    }

    #[test]
    fn rig_unknown_when_log_off_or_silent() {
        assert_eq!(rig_item(false, &[], 100.0).state, State3::Unknown);
        assert_eq!(rig_item(true, &[], 100.0).state, State3::Unknown);
        assert_eq!(rig_item(true, &[sample(10.0, Some(50.0), None, &[])], 100.0).state, State3::Unknown);
    }

    #[test]
    fn rig_temperatures() {
        let i = rig_item(true, &[sample(95.0, Some(60.0), Some(55.0), &[])], 100.0);
        assert_eq!(i.state, State3::Ok);
        assert_eq!(i.detail, "RTX 4090 60 °C, CPU 55 °C");
        assert!(i.fix.is_none());
        assert_eq!(rig_item(true, &[sample(95.0, Some(85.0), None, &[])], 100.0).state, State3::Warn);
        assert_eq!(rig_item(true, &[sample(95.0, Some(91.0), None, &[])], 100.0).state, State3::Down);
        let i = rig_item(true, &[sample(95.0, None, Some(96.0), &[])], 100.0);
        assert_eq!(i.state, State3::Down);
        assert!(i.fix.is_some());
    }

    #[test]
    fn recent_xid_is_red_old_one_is_not() {
        let s = [sample(500.0, Some(50.0), None, &["NVRM: Xid (PCI:0000:01:00): 79"]), sample(995.0, Some(50.0), None, &[])];
        let i = rig_item(true, &s, 1000.0);
        assert_eq!(i.state, State3::Down);
        assert!(i.detail.contains("Xid"));
        let s = [sample(100.0, Some(50.0), None, &["NVRM: Xid 79"]), sample(995.0, Some(50.0), None, &[])];
        assert_eq!(rig_item(true, &s, 1000.0).state, State3::Ok);
    }

    #[test]
    fn assemble_orders_items_and_adds_other_problems() {
        let checks = vec![
            check("game", "Game data", Level::Off),
            check("voice", "Voice (Kokoro + Whisper)", Level::Down),
            check("ollama", "Ollama", Level::Warn),
            check("shaker", "Shakers", Level::Ok),
            check("backup", "Backups", Level::Ok),
        ];
        let lock = lock_item(&busy(None, None, false), 0.0);
        let pc = rig_item(false, &[], 0.0);
        let s = assemble(lock, pc, &checks, false);
        let ids: Vec<&str> = s.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["lock", "pc", "backup", "voice", "bridge", "ollama"]);
        assert_eq!(s.items[4].link, "#/launch");
        assert_eq!(s.items[4].state, State3::Off);
        assert_eq!(s.state, State3::Down);
    }

    #[test]
    fn unknown_and_off_never_colour_the_dot() {
        let lock = lock_item(&busy(None, None, false), 0.0);
        let s = assemble(lock, rig_item(false, &[], 0.0), &[], false);
        assert_eq!(s.items.len(), 5);
        assert!(s.items[2..].iter().all(|i| i.state == State3::Unknown));
        assert_eq!(s.state, State3::Ok);
    }

    fn wheel_missing() -> health::Check {
        health::Check::new("talk", "Push-to-talk", Level::Down, "Gudsen MOZA R5 Base not found".to_string())
            .fix("Turn the wheel base on: it is picked up within 2 s")
    }

    #[test]
    fn missing_wheel_without_game_is_off() {
        let lock = lock_item(&busy(None, None, false), 0.0);
        let s = assemble(lock, rig_item(false, &[], 0.0), &[wheel_missing()], false);
        let talk = s.items.iter().find(|i| i.id == "talk").expect("talk item listed");
        assert_eq!(talk.state, State3::Off);
        assert!(talk.detail.contains("not found"), "{}", talk.detail);
        assert!(talk.fix.is_none());
        assert_eq!(s.state, State3::Ok, "the dot is not red");
    }

    #[test]
    fn missing_wheel_with_game_is_down() {
        let lock = lock_item(&busy(Some("AC EVO"), Some(0.0), true), 60.0);
        let s = assemble(lock, rig_item(false, &[], 0.0), &[wheel_missing()], true);
        let talk = s.items.iter().find(|i| i.id == "talk").expect("talk item listed");
        assert_eq!(talk.state, State3::Down);
        assert!(talk.fix.is_some());
        assert_eq!(s.state, State3::Down);
    }

    #[test]
    fn shaker_device_follows_the_same_rule() {
        let err = health::Check::new("shaker", "Shakers", Level::Down, "Audio device error: x".to_string());
        assert_eq!(device_item(&err, false).state, State3::Off);
        assert_eq!(device_item(&err, true).state, State3::Down);
        let unbound = health::Check::new("talk", "Push-to-talk", Level::Warn, "No talk button set".to_string());
        assert_eq!(device_item(&unbound, false).state, State3::Warn, "a missing setting is not a missing device");
    }
}
