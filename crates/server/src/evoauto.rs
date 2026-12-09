//! EVO auto-start (#134): after Launch EVO, get from EVO's main menu into the
//! session without the player pressing Drive, then Start.
//!
//! EVO has no command line for this and its menu (cohtml) is inside the
//! encrypted package, so laptrace drives the menu like a person would:
//!
//! 1. it tails EVO's newest `Saved Games/ACE/Logs/log-*.txt` (read-only) until
//!    the main menu line `UIGameModeEvent [object Object] goto menu.html,main/main`,
//!    then waits a settle delay;
//! 2. before every key it asks KWin which window is active, and stops unless it
//!    is EVO's;
//! 3. it sends the configured steps (keys, and waits for a menu page to open)
//!    through a uinput virtual keyboard (crate::evoinput);
//! 4. it stops at once when a real wheel/keyboard input arrives, when the log
//!    shows a session starting anyway, when laptrace sees a live session, or
//!    after a total timeout. Nothing is ever sent once a session is live.
//!
//! Auto-start is opt-in (off by default, kept in the settings table under
//! `evo_autostart`). With it off, the same log watch still runs after every
//! launch, to report the progress (Launched -> Menu -> In session) and which
//! car, track, weather and start time EVO actually used, checked against what
//! was pre-selected.
//!
//! HTTP: GET/PUT /api/evo/autostart (settings + the current run),
//! POST /api/evo/autostart/test (run the steps now: only with EVO on its main
//! menu), POST /api/evo/autostart/stop.

use crate::evoinput::{self, Window};
use crate::evolaunch::{self, Dirs, Mode, WEATHER};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SETTING: &str = "evo_autostart";
/// Poll period while waiting.
const TICK_MS: u64 = 100;
/// The uinput device needs a moment before KWin takes its keys.
const MIN_SETTLE_MS: u64 = 1000;
/// Test sequence: time to switch to EVO after pressing the button.
pub const TEST_GRACE_MS: u64 = 5000;
/// With auto-start off: how long to keep watching for the session after the menu.
const OBSERVE_MS: u64 = 30 * 60 * 1000;
/// After the session starts: how long to wait for the lines that say what it used.
const USED_WAIT_MS: u64 = 3000;
/// After the pit-lane key: how long to wait for EVO's driving page.
const PIT_CONFIRM_MS: u64 = 10_000;
/// A pit-lane "try" step: after each candidate, how long to wait for the driving page.
pub const TRY_WAIT_MS: u64 = 3000;
/// Between the keys of one candidate ("up" then "enter").
const KEY_GAP_MS: u64 = 300;
/// Keys a pit-lane candidate may not hold: Esc opens EVO's "quit the session" dialog.
const NEVER_IN_PIT: [&str; 2] = ["esc", "escape"];
const KEY_HOLD: Duration = Duration::from_millis(80);

// ------------------------------------------------------------------ settings

/// One step of the sequence: press `key`, or wait for EVO to open `wait` (a page
/// such as "singleplayer.html"); `delay_ms` is a pause before the step.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<String>,
    #[serde(default)]
    pub delay_ms: u64,
    /// For a wait: give up after this (default 15 s).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// What the step is for, shown while it runs.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Runs once the session has loaded (EVO's pit-lane menu): a started
    /// session does not stop it, and it ends early if EVO is already driving.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub session: bool,
    /// Pit-lane only (#142): candidate key sequences, tried in order until EVO
    /// shows its driving page; the one that worked is moved first for next time.
    #[serde(default, rename = "try", skip_serializing_if = "Vec::is_empty")]
    pub tries: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    /// Pause after the main menu shows, before the first step.
    pub settle_ms: u64,
    /// Give up if the main menu has not shown this long after Launch.
    pub menu_timeout_s: u64,
    /// From the main menu to the session starting, at most.
    pub timeout_s: u64,
    pub steps: Vec<Step>,
    /// The player has checked the steps in EVO (the default is a guess).
    pub tuned: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config { enabled: false, settle_ms: 3000, menu_timeout_s: 300, timeout_s: 60, steps: default_steps(), tuned: false }
    }
}

/// Enter on the main menu presses Drive, the single-player page opens, Enter
/// presses Start (all three seen working in EVO on 2026-12-01). The session then
/// loads into EVO's pit-lane menu (`ingame.html pitlane/main`), where laptrace
/// tries the keys of [`pit_keys`] until the car is on track (#142).
pub fn default_steps() -> Vec<Step> {
    let mut v = menu_steps();
    v.push(Step { wait: Some(PIT_PAGE.into()), timeout_ms: Some(60_000), note: "The session loads into the pit lane".into(), session: true, ..Step::default() });
    v.push(Step { tries: pit_keys(), delay_ms: 2500, note: "Drive out of the pit lane".into(), session: true, ..Step::default() });
    v
}

/// What to try in the pit-lane menu, in order. From EVO's own menu script
/// (`uiresources/js/components.js`, read from content.kspkg on 2026-12-01):
/// Enter is the UI "confirm" action and presses the focused button; Drive is
/// the page's first, default-focus button, but while nothing has focus (or
/// Drive is still greyed out) a confirm only puts the focus on it. Hence Enter,
/// Enter again, then a move towards the first button before Enter, then Space.
/// Never Esc (it opens "quit the session"), never Down or Right (away from Drive).
pub fn pit_keys() -> Vec<Vec<String>> {
    [&["enter"][..], &["enter"], &["up", "enter"], &["left", "enter"], &["space"]].iter().map(|c| c.iter().map(|k| k.to_string()).collect()).collect()
}

/// The pit-lane steps of PR #181 (one Enter), replaced when untuned.
fn pit_v1_steps() -> Vec<Step> {
    let mut v = menu_steps();
    v.push(Step { wait: Some(PIT_PAGE.into()), timeout_ms: Some(60_000), note: "The session loads into the pit lane".into(), session: true, ..Step::default() });
    v.push(Step { key: Some("enter".into()), delay_ms: 2500, note: "Drive out of the pit lane".into(), session: true, ..Step::default() });
    v
}

/// The candidate that worked moved first, in the step it belongs to; None if
/// it is already first (nothing to save) or not in these steps.
pub fn promote(steps: &[Step], step: usize, cand: &[String]) -> Option<Vec<Step>> {
    let s = steps.get(step)?;
    let i = s.tries.iter().position(|c| c == cand)?;
    if i == 0 {
        return None;
    }
    let mut v = steps.to_vec();
    let c = v[step].tries.remove(i);
    v[step].tries.insert(0, c);
    Some(v)
}

/// The steps before 2026-12-01, which stopped at the pit-lane menu.
fn menu_steps() -> Vec<Step> {
    vec![
        Step { key: Some("enter".into()), note: "Drive".into(), ..Step::default() },
        Step { wait: Some("singleplayer.html".into()), timeout_ms: Some(15_000), note: "Drive's page opens".into(), ..Step::default() },
        Step { key: Some("enter".into()), delay_ms: 2500, note: "Start".into(), ..Step::default() },
    ]
}

/// EVO's menu once a session has loaded, before the car is on track.
pub const PIT_PAGE: &str = "ingame.html pitlane/main";
/// EVO's page while driving.
pub const DRIVING_PAGE: &str = "hud.html";

pub fn validate(c: &Config) -> Result<(), String> {
    if c.steps.is_empty() || c.steps.len() > 20 {
        return Err("1 to 20 steps".into());
    }
    if c.settle_ms > 30_000 || !(10..=1800).contains(&c.menu_timeout_s) || !(5..=600).contains(&c.timeout_s) {
        return Err("settle up to 30 s, menu timeout 10-1800 s, timeout 5-600 s".into());
    }
    for (i, s) in c.steps.iter().enumerate() {
        let n = i + 1;
        let known = |k: &str| evoinput::key_code(k).map(|_| ()).ok_or(format!("step {n}: unknown key \"{k}\" (keys: {})", evoinput::KEY_NAMES));
        match (&s.key, &s.wait, s.tries.is_empty()) {
            (Some(k), None, true) => known(k)?,
            (None, Some(w), true) if !w.trim().is_empty() => {}
            (None, None, false) => {
                if !s.session {
                    return Err(format!("step {n}: \"try\" is for the pit lane only (\"session\": true)"));
                }
                if s.tries.len() > 6 || s.tries.iter().any(|c| c.is_empty() || c.len() > 3) {
                    return Err(format!("step {n}: \"try\" takes 1 to 6 candidates of 1 to 3 keys each"));
                }
                for k in s.tries.iter().flatten() {
                    known(k)?;
                    if NEVER_IN_PIT.contains(&k.trim().to_ascii_lowercase().as_str()) {
                        return Err(format!("step {n}: no {k} in the pit lane (it opens EVO's quit dialog)"));
                    }
                }
            }
            _ => return Err(format!("step {n}: give a key, a page to wait for, or a \"try\" list")),
        }
        if !s.session && c.steps[..i].iter().any(|p| p.session) {
            return Err(format!("step {n}: a menu step cannot follow a pit-lane (\"session\": true) step"));
        }
        if s.delay_ms > 30_000 || s.timeout_ms.is_some_and(|t| t > 60_000) {
            return Err(format!("step {n}: delay up to 30 s, timeout up to 60 s"));
        }
    }
    Ok(())
}

pub fn load(db: &Path) -> Config {
    let c: Config = crate::store::open(db).ok().and_then(|c| crate::store::setting(&c, SETTING)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    upgrade(c)
}

/// Untouched old default steps get the current pit-lane steps.
pub fn upgrade(mut c: Config) -> Config {
    if !c.tuned && (c.steps == menu_steps() || c.steps == pit_v1_steps()) {
        c.steps = default_steps();
    }
    c
}

fn describe(s: &Step) -> String {
    let what = match (&s.key, &s.wait) {
        (Some(k), _) => format!("press {k}"),
        (_, Some(w)) => format!("wait for {w}"),
        _ if !s.tries.is_empty() => format!("try {}", s.tries.iter().map(|c| c.join(" + ")).collect::<Vec<_>>().join(", then ")),
        _ => String::new(),
    };
    if s.note.is_empty() { what } else { format!("{} ({what})", s.note) }
}

// ------------------------------------------------------------------ EVO's log

/// What a session-start line says EVO used:
/// `Game Started! GameModeType_PRACTICE | Laguna Seca GP Time Attack Practice  600 seconds @2014/8/15 10:45:0 | ks_mazda_mx5_nd_cup | GameModeSelectionWeatherType_CLEAR | 0 opponents | …`
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Started {
    /// "PRACTICE", "INSTANT_RACE", …
    pub mode: String,
    pub event: String,
    /// "600 seconds", "5 laps"
    pub length: String,
    /// "10:45"
    pub time: Option<String>,
    /// Car id ("ks_mazda_mx5_nd_cup").
    pub car: String,
    /// "CLEAR", "SCATTERED_CLOUDS", …
    pub weather: String,
    pub opponents: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ev {
    /// The main menu is shown.
    Menu,
    /// A UI page loads: ("singleplayer.html", "singleplayer/main").
    Page(String, String),
    /// The player's car: (GUID, car id).
    Car(String, String),
    SessionRequest,
    Started(Started),
    /// A track scene loads ("laguna_seca"); the menu's showroom is not one.
    Scene(String),
}

pub fn parse_started(rest: &str) -> Option<Started> {
    let parts: Vec<&str> = rest.split(" | ").map(str::trim).collect();
    let mode = parts.first()?.strip_prefix("GameModeType_")?.to_string();
    let desc = parts.get(1).copied().unwrap_or("");
    let (left, when) = desc.split_once('@').unwrap_or((desc, ""));
    let left = left.trim();
    let (event, length) = match left.rsplit_once("  ") {
        Some((e, l)) => (e.trim().to_string(), l.trim().to_string()),
        None => (left.to_string(), String::new()),
    };
    let time = when.split_whitespace().nth(1).and_then(|t| {
        let mut p = t.split(':');
        let (h, m) = (p.next()?.parse::<u32>().ok()?, p.next()?.parse::<u32>().ok()?);
        Some(format!("{h}:{m:02}"))
    });
    Some(Started {
        mode,
        event,
        length,
        time,
        car: parts.get(2).map(|s| s.to_string()).unwrap_or_default(),
        weather: parts.get(3).map(|s| s.trim_start_matches("GameModeSelectionWeatherType_").to_string()).unwrap_or_default(),
        opponents: parts.get(4).and_then(|s| s.strip_suffix(" opponents")).and_then(|n| n.trim().parse().ok()),
    })
}

pub fn parse_line(l: &str) -> Option<Ev> {
    if l.contains("UIGameModeEvent [object Object] goto menu.html,main/main") {
        return Some(Ev::Menu);
    }
    if l.contains("[gameface]") {
        if let Some(i) = l.find("Loading page ") {
            let mut w = l[i + "Loading page ".len()..].split_whitespace();
            let page = w.next()?.trim_start_matches('/').to_string();
            return Some(Ev::Page(page, w.next().unwrap_or("").to_string()));
        }
    }
    if let Some(i) = l.find("Set new car ") {
        let mut w = l[i + "Set new car ".len()..].split_whitespace();
        let (g, path) = (w.next()?, w.next()?);
        let id = path.strip_prefix("content\\cars\\")?.split('\\').next()?;
        return Some(Ev::Car(g.to_string(), id.to_string()));
    }
    if l.contains("] Request session start") {
        return Some(Ev::SessionRequest);
    }
    if let Some(i) = l.find("Game Started! ") {
        return parse_started(&l[i + "Game Started! ".len()..]).map(Ev::Started);
    }
    if let Some(i) = l.find("Loading started: content\\tracks\\") {
        let t = l[i + "Loading started: content\\tracks\\".len()..].split('\\').next()?;
        if t != "interns" {
            return Some(Ev::Scene(t.to_string()));
        }
    }
    None
}

/// Where EVO is, from its log so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogState {
    pub page: Option<(String, String)>,
    pub menu: bool,
    pub session: bool,
    /// The player's car now, and at the session start.
    pub car: Option<(String, String)>,
    pub started_car: Option<(String, String)>,
    pub started: Option<Started>,
    pub scene: Option<String>,
}

impl LogState {
    pub fn apply(&mut self, e: Ev) {
        match e {
            Ev::Menu => {
                self.menu = true;
                self.page = Some(("menu.html".into(), "main/main".into()));
            }
            Ev::Page(p, s) => self.page = Some((p, s)),
            Ev::Car(g, id) => self.car = Some((g, id)),
            Ev::SessionRequest => self.session = true,
            Ev::Started(s) => {
                self.session = true;
                self.started_car = self.car.clone();
                self.started = Some(s);
            }
            Ev::Scene(t) => {
                self.session = true;
                self.scene = Some(t);
            }
        }
    }

    pub fn feed<S: AsRef<str>>(&mut self, lines: &[S]) {
        for l in lines {
            if let Some(e) = parse_line(l.as_ref()) {
                self.apply(e);
            }
        }
    }

    pub fn at_menu(&self) -> bool {
        self.page.as_ref().is_some_and(|(p, s)| p == "menu.html" && s == "main/main")
    }

    /// Is EVO on this page ("singleplayer.html" or "singleplayer.html singleplayer/main")?
    pub fn on_page(&self, want: &str) -> bool {
        let want = want.trim().trim_start_matches('/');
        self.page.as_ref().is_some_and(|(p, s)| p == want || format!("{p} {s}") == want)
    }

    pub fn page_label(&self) -> String {
        self.page.as_ref().map_or("none yet".into(), |(p, s)| format!("{p} {s}"))
    }
}

/// Reads a growing log from where it last stopped; only whole lines.
pub struct LogTail {
    pub path: PathBuf,
    pos: u64,
    rest: Vec<u8>,
}

impl LogTail {
    pub fn new(path: PathBuf) -> LogTail {
        LogTail { path, pos: 0, rest: Vec::new() }
    }

    pub fn poll(&mut self) -> Vec<String> {
        let Ok(mut f) = std::fs::File::open(&self.path) else { return Vec::new() };
        if f.seek(SeekFrom::Start(self.pos)).is_err() {
            return Vec::new();
        }
        let mut b = Vec::new();
        let n = f.read_to_end(&mut b).unwrap_or(0);
        self.pos += n as u64;
        self.rest.extend_from_slice(&b[..n]);
        let Some(end) = self.rest.iter().rposition(|c| *c == b'\n') else { return Vec::new() };
        let whole: Vec<u8> = self.rest.drain(..=end).collect();
        String::from_utf8_lossy(&whole).lines().map(str::to_string).collect()
    }
}

/// The newest `log-*.txt` changed at or after `since_ms` (log names sort by start time).
pub fn newest_log(dir: &Path, since_ms: u64) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("log-") && n.ends_with(".txt")))
        .filter(|e| e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).is_some_and(|d| d.as_millis() as u64 >= since_ms))
        .map(|e| e.path())
        .max()
}

// ------------------------------------------------------------------ what EVO used

/// What laptrace pre-selected (EVO's saves at launch).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Expected {
    pub mode: Option<Mode>,
    /// "Laguna Seca|GP"
    pub track: Option<String>,
    /// Garage GUID.
    pub car: Option<(u64, u64)>,
    pub weather: Option<u64>,
    pub time: Option<(u64, u64)>,
}

pub fn expected(d: &Dirs) -> Expected {
    let read = |rel: &str| std::fs::read(d.saved.join(rel)).ok();
    let last = read(evolaunch::LAST_FILE);
    let mode = last.as_deref().and_then(evolaunch::last_mode);
    let cur = mode.and_then(|m| read(m.file())).as_deref().and_then(evolaunch::current);
    Expected {
        mode,
        track: cur.as_ref().and_then(|c| c.track.clone()),
        time: cur.and_then(|c| c.time),
        weather: last.as_deref().and_then(evolaunch::last_weather),
        car: evolaunch::garage_rel(&d.saved).and_then(|r| read(&r)).as_deref().and_then(evolaunch::selected_car),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Used {
    #[serde(flatten)]
    pub started: Started,
    /// The car's name, for the page.
    pub car_name: String,
    pub car_guid: Option<String>,
    pub scene: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    pub what: &'static str,
    pub wanted: String,
    pub got: String,
    pub ok: bool,
}

/// "Scattered clouds" -> "SCATTERED_CLOUDS", EVO's enum spelling.
fn weather_enum(name: &str) -> String {
    name.to_ascii_uppercase().replace(' ', "_")
}

fn mode_label(m: &str) -> String {
    match m {
        "PRACTICE" => "Practice".into(),
        "INSTANT_RACE" => "Race".into(),
        m => m.to_string(),
    }
}

/// Pre-selected against used, for each value laptrace wrote.
pub fn compare(e: &Expected, u: &Used) -> Vec<Check> {
    let s = &u.started;
    let mut out = Vec::new();
    if let Some(m) = e.mode {
        let want = match m {
            Mode::Practice => "PRACTICE",
            Mode::Race => "INSTANT_RACE",
        };
        out.push(Check { what: "session", wanted: mode_label(want), got: mode_label(&s.mode), ok: s.mode == want });
    }
    if let Some(t) = &e.track {
        let want = t.replace('|', " ").trim().to_string();
        out.push(Check { what: "track", ok: s.event == want || s.event.starts_with(&format!("{want} ")), wanted: want, got: s.event.clone() });
    }
    if let Some(g) = e.car {
        let got = u.car_guid.as_deref().and_then(evolaunch::parse_guid);
        let name = crate::evomods::car_name(&s.car);
        let ok = got == Some(g);
        out.push(Check { what: "car", wanted: if ok { name.clone() } else { evolaunch::fmt_guid(g) }, got: name, ok });
    }
    if let Some(w) = e.weather {
        let want = WEATHER.get(w as usize).copied().unwrap_or("?");
        let got = WEATHER.iter().find(|n| weather_enum(n) == s.weather).map_or(s.weather.clone(), |n| n.to_string());
        out.push(Check { what: "weather", ok: weather_enum(want) == s.weather, wanted: want.into(), got });
    }
    if let Some((h, m)) = e.time {
        let want = format!("{h}:{m:02}");
        let got = s.time.clone().unwrap_or_default();
        out.push(Check { what: "start time", ok: got == want, wanted: want, got });
    }
    out
}

// ------------------------------------------------------------------ the run

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Launched,
    Menu,
    Keys,
    Session,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Progress {
    pub started_ms: u64,
    /// The Test sequence button, not a launch.
    pub test: bool,
    /// Keys are sent in this run (auto-start on, or a test).
    pub auto: bool,
    pub stage: Stage,
    pub doing: String,
    /// Step running now (from 1), of `steps`.
    pub step: usize,
    pub steps: usize,
    pub keys_sent: usize,
    /// Why it stopped early.
    pub stopped: Option<String>,
    pub finished: bool,
    /// EVO log file being read.
    pub log: Option<String>,
    pub used: Option<Used>,
    pub checks: Vec<Check>,
    pub notes: Vec<String>,
    /// The pit-lane candidate that put the car on track, and how many were tried.
    pub pit_key: Option<Vec<String>>,
    pub pit_tried: usize,
    /// The working candidate was saved as the first to try next time.
    pub pit_saved: bool,
}

impl Progress {
    pub fn new(started_ms: u64, test: bool, auto: bool, steps: usize) -> Progress {
        Progress {
            started_ms,
            test,
            auto,
            stage: if test { Stage::Menu } else { Stage::Launched },
            doing: if test { "Reading EVO's log".into() } else { "Waiting for EVO's main menu".into() },
            step: 0,
            steps,
            keys_sent: 0,
            stopped: None,
            finished: false,
            log: None,
            used: None,
            checks: Vec::new(),
            notes: Vec::new(),
            pit_key: None,
            pit_tried: 0,
            pit_saved: false,
        }
    }
}

/// Everything the run touches outside itself, so it can be tested without a desktop.
pub trait Env {
    fn now_ms(&self) -> u64;
    fn sleep_ms(&mut self, ms: u64);
    /// New whole lines of EVO's log since the last call.
    fn lines(&mut self) -> Vec<String>;
    fn log_name(&self) -> Option<String>;
    /// Make the virtual keyboard and start watching real input. Ok: notes for the page.
    fn arm(&mut self, keys: &[u16]) -> Result<Vec<String>, String>;
    fn disarm(&mut self);
    /// First real input since `arm`.
    fn touched(&mut self) -> Option<String>;
    fn active(&mut self) -> Result<Option<Window>, String>;
    /// laptrace sees a live session (bridge sending, car on track).
    fn live(&self) -> bool;
    fn key(&mut self, code: u16) -> Result<(), String>;
    fn cancelled(&self) -> bool;
    fn report(&mut self, p: &Progress);
    /// Save `new` steps in place of `old` (a pit-lane key that worked moved
    /// first); false if not saved (the settings changed meanwhile, or no store).
    fn remember(&mut self, _old: &[Step], _new: &[Step]) -> bool {
        false
    }
}

struct Runner<'a, 'e> {
    env: &'a mut (dyn Env + 'e),
    cfg: &'a Config,
    expected: &'a Expected,
    st: LogState,
    p: Progress,
    /// Running the session (pit-lane) steps.
    pit: bool,
}

impl Runner<'_, '_> {
    fn pull(&mut self) {
        let lines = self.env.lines();
        self.st.feed(&lines);
        if self.p.log.is_none() {
            self.p.log = self.env.log_name();
        }
        if let Some(s) = &self.st.started {
            let u = Used { started: s.clone(), car_name: crate::evomods::car_name(&s.car), car_guid: self.st.started_car.as_ref().map(|c| c.0.clone()), scene: self.st.scene.clone() };
            if self.p.used.as_ref() != Some(&u) {
                if self.p.used.is_none() {
                    eprintln!("evo: session started: {} {} | {} | {} | {} | scene {}", s.mode, s.event, s.car, s.weather, s.time.as_deref().unwrap_or("?"), u.scene.as_deref().unwrap_or("?"));
                }
                self.p.checks = compare(self.expected, &u);
                self.p.used = Some(u);
            }
        }
    }

    fn report(&mut self) {
        self.env.report(&self.p);
    }

    fn finish(mut self, stopped: Option<String>) -> Progress {
        if let Some(r) = &stopped {
            eprintln!("evo: auto-start stopped: {r}");
            for c in self.p.checks.iter().filter(|c| !c.ok) {
                eprintln!("evo: pre-selected {} {} but EVO used {}", c.what, c.wanted, c.got);
            }
        }
        self.p.stopped = stopped;
        self.p.finished = true;
        self.report();
        self.p
    }

    /// Why no key may be sent now.
    fn guard(&mut self, deadline: u64) -> Option<String> {
        if self.env.cancelled() {
            return Some("Stopped by hand.".into());
        }
        if let Some(t) = self.env.touched() {
            return Some(format!("You touched {t}, so auto-start stopped."));
        }
        // in the pit lane the session has started and laptrace may see it live
        if !self.pit && self.st.session {
            return Some("EVO is already starting a session.".into());
        }
        if !self.pit && self.env.live() {
            return Some("laptrace sees a live session.".into());
        }
        if self.env.now_ms() > deadline {
            return Some(format!("Took longer than {} s.", self.cfg.timeout_s));
        }
        None
    }

    /// After the menu keys: wait for EVO to start the session.
    fn wait_session(&mut self, deadline: u64) -> Result<(), String> {
        loop {
            self.pull();
            if self.st.session {
                return Ok(());
            }
            if self.env.cancelled() {
                return Err("Stopped by hand.".into());
            }
            if let Some(t) = self.env.touched() {
                return Err(format!("You touched {t}, so auto-start stopped."));
            }
            if self.env.now_ms() > deadline {
                return Err(format!("Keys sent, but no session started (EVO is on {}): the steps need tuning.", self.st.page_label()));
            }
            self.env.sleep_ms(TICK_MS);
        }
    }

    /// Wait, reading the log and checking the guard every tick.
    fn pause(&mut self, ms: u64, deadline: u64) -> Result<(), String> {
        let end = self.env.now_ms() + ms;
        loop {
            self.pull();
            if let Some(r) = self.guard(deadline) {
                return Err(r);
            }
            let now = self.env.now_ms();
            if now >= end {
                return Ok(());
            }
            self.env.sleep_ms(TICK_MS.min(end - now));
        }
    }

    /// Wait for a log condition (no guard); false on timeout or cancel.
    fn wait_for(&mut self, ms: u64, done: impl Fn(&LogState, &Progress) -> bool) -> bool {
        let end = self.env.now_ms() + ms;
        loop {
            self.pull();
            if done(&self.st, &self.p) {
                return true;
            }
            if self.env.cancelled() || self.env.now_ms() >= end {
                return false;
            }
            self.env.sleep_ms(TICK_MS * 2);
        }
    }

    fn steps(&mut self, mut deadline: u64) -> Result<(), String> {
        let settle = self.cfg.settle_ms.max(MIN_SETTLE_MS);
        self.p.doing = format!("Waiting {:.1} s for the menu to settle", settle as f64 / 1000.0);
        self.report();
        self.pause(settle, deadline)?;
        if !self.st.at_menu() {
            return Err(format!("EVO left its main menu ({}).", self.st.page_label()));
        }
        let cfg = self.cfg;
        for (i, s) in cfg.steps.iter().enumerate() {
            self.p.step = i + 1;
            self.p.doing = describe(s);
            self.report();
            if s.session && !self.pit {
                // the menu keys must start the session within the menu budget...
                self.wait_session(deadline)?;
                // ...then loading into the pit lane gets its own
                self.pit = true;
                deadline = self.env.now_ms() + cfg.timeout_s * 1000 + s.timeout_ms.unwrap_or(0);
            } else if !s.session && self.pit {
                return Err(format!("step {}: a menu step cannot follow a pit-lane step", i + 1));
            }
            self.pause(s.delay_ms, deadline)?;
            if self.pit && self.st.on_page(DRIVING_PAGE) {
                return Ok(()); // already on track (pressed by hand)
            }
            if let Some(k) = &s.key {
                self.press(k, deadline)?;
            } else if !s.tries.is_empty() {
                return self.try_pit(i, s, deadline);
            } else if let Some(page) = &s.wait {
                let ms = s.timeout_ms.unwrap_or(15_000);
                let end = self.env.now_ms() + ms;
                loop {
                    self.pull();
                    if self.st.on_page(page) {
                        break;
                    }
                    if self.pit && self.st.on_page(DRIVING_PAGE) {
                        return Ok(());
                    }
                    if let Some(r) = self.guard(deadline) {
                        return Err(r);
                    }
                    if self.env.now_ms() >= end {
                        return Err(format!("EVO did not open {page} within {} s (it is on {}): the steps need tuning.", ms / 1000, self.st.page_label()));
                    }
                    self.env.sleep_ms(TICK_MS);
                }
            }
        }
        Ok(())
    }

    /// One key, with every guard: EVO active, no touch, not cancelled, in time.
    fn press(&mut self, k: &str, deadline: u64) -> Result<(), String> {
        let code = evoinput::key_code(k).ok_or(format!("unknown key {k}"))?;
        match self.env.active() {
            Ok(Some(w)) if evoinput::is_evo(&w) => {}
            Ok(Some(w)) => return Err(format!("EVO is not the active window ({}).", w.label())),
            Ok(None) => return Err("No window is active.".into()),
            Err(e) => return Err(format!("Cannot ask KWin for the active window: {e}")),
        }
        // the KWin check takes a moment: look again right before the key
        self.pull();
        if let Some(r) = self.guard(deadline) {
            return Err(r);
        }
        self.env.key(code)?;
        self.p.keys_sent += 1;
        Ok(())
    }

    /// The pit-lane "try" step (#142): each candidate in turn, then up to
    /// TRY_WAIT_MS for EVO's driving page; the first that gets there is kept
    /// and saved as the first to try next time. Ends the steps.
    fn try_pit(&mut self, i: usize, s: &Step, deadline: u64) -> Result<(), String> {
        let n = s.tries.len();
        for (ci, cand) in s.tries.iter().enumerate() {
            self.p.pit_tried = ci + 1;
            self.p.doing = format!("Pit-lane key {}/{n}: {}", ci + 1, cand.join(" + "));
            self.report();
            for (ki, k) in cand.iter().enumerate() {
                if ki > 0 {
                    self.pause(KEY_GAP_MS, deadline)?;
                }
                if self.st.on_page(DRIVING_PAGE) {
                    return Ok(()); // on track already (pressed by hand)
                }
                self.press(k, deadline)?;
            }
            let end = self.env.now_ms() + TRY_WAIT_MS;
            loop {
                self.pull();
                if self.st.on_page(DRIVING_PAGE) {
                    eprintln!("evo: pit-lane key {} worked ({} of {n})", cand.join(" + "), ci + 1);
                    self.p.pit_key = Some(cand.clone());
                    if let Some(new) = promote(&self.cfg.steps, i, cand) {
                        self.p.pit_saved = self.env.remember(&self.cfg.steps, &new);
                    }
                    return Ok(());
                }
                if let Some(r) = self.guard(deadline) {
                    return Err(r);
                }
                let now = self.env.now_ms();
                if now >= end {
                    break;
                }
                self.env.sleep_ms(TICK_MS.min(end - now));
            }
        }
        let tried = s.tries.iter().map(|c| c.join(" + ")).collect::<Vec<_>>().join(", ");
        Err(format!("The session loaded, but none of the {n} pit-lane keys put the car on track ({tried}; EVO is on {}). Press Drive yourself; the pit-lane keys need tuning.", self.st.page_label()))
    }

    /// The session has started: wait briefly for the lines that say what it used.
    fn in_session(mut self, stopped: Option<String>) -> Progress {
        self.p.stage = Stage::Session;
        self.p.doing = "In session".into();
        self.report();
        self.wait_for(USED_WAIT_MS, |st, _| st.started.is_some() && st.scene.is_some());
        self.finish(stopped)
    }
}

/// One auto-start (or, with auto-start off, a watch) after a launch, or a test.
pub fn run(env: &mut dyn Env, cfg: &Config, test: bool, expected: &Expected) -> Progress {
    let auto = cfg.enabled || test;
    let t0 = env.now_ms();
    let p = Progress::new(t0, test, auto, cfg.steps.len());
    let mut r = Runner { env, cfg, expected, st: LogState::default(), p, pit: false };
    r.report();

    if test {
        r.pull();
        if !r.st.at_menu() {
            let why = format!("EVO is not on its main menu (it is on {}).", r.st.page_label());
            return r.finish(Some(why));
        }
        // earlier sessions in this log do not count
        r.st.session = false;
        r.st.started = None;
        r.st.scene = None;
        r.p.doing = format!("Switch to EVO now: keys in {} s", TEST_GRACE_MS / 1000);
        r.report();
        let end = r.env.now_ms() + TEST_GRACE_MS;
        while r.env.now_ms() < end {
            if r.env.cancelled() {
                return r.finish(Some("Stopped by hand.".into()));
            }
            r.env.sleep_ms(TICK_MS);
        }
    } else {
        let end = t0 + cfg.menu_timeout_s * 1000;
        loop {
            r.pull();
            if r.st.menu || r.st.session {
                break;
            }
            if r.env.cancelled() {
                return r.finish(Some("Stopped by hand.".into()));
            }
            if r.env.now_ms() > end {
                let why = if r.p.log.is_none() { "no new EVO log appeared" } else { "its log never showed it" };
                return r.finish(Some(format!("EVO's main menu did not show up within {} s ({why}).", cfg.menu_timeout_s)));
            }
            r.env.sleep_ms(TICK_MS * 2);
        }
        r.p.stage = Stage::Menu;
        r.report();
    }

    if !auto || r.st.session {
        if !r.st.session {
            r.p.doing = "Auto-start is off: press Drive, then Start in EVO".into();
            r.report();
            if !r.wait_for(OBSERVE_MS, |st, _| st.session) {
                let why = if r.env.cancelled() { "Stopped." } else { "No session started." };
                return r.finish(Some(why.into()));
            }
        }
        return r.in_session(None);
    }

    let deadline = r.env.now_ms() + cfg.timeout_s * 1000;
    let mut codes: Vec<u16> = cfg.steps.iter().flat_map(|s| s.key.iter().chain(s.tries.iter().flatten())).filter_map(|k| evoinput::key_code(k)).collect();
    codes.sort_unstable();
    codes.dedup();
    match r.env.arm(&codes) {
        Ok(notes) => r.p.notes.extend(notes),
        Err(e) => return r.finish(Some(e)),
    }
    r.p.stage = Stage::Keys;
    let res = r.steps(deadline);
    r.env.disarm();
    if let Err(e) = res {
        return if r.st.session { r.in_session(Some(e)) } else { r.finish(Some(e)) };
    }
    r.p.doing = "Keys sent; waiting for the session to load".into();
    r.report();
    let left = deadline.saturating_sub(r.env.now_ms()).max(5000);
    if !r.wait_for(left, |st, _| st.session) {
        let why = if r.env.cancelled() { "Stopped by hand.".to_string() } else { format!("Keys sent, but no session started (EVO is on {}): the steps need tuning.", r.st.page_label()) };
        return r.finish(Some(why));
    }
    if r.pit {
        r.p.doing = "Waiting for the car to leave the pit-lane menu".into();
        r.report();
        if !r.wait_for(PIT_CONFIRM_MS, |st, _| st.on_page(DRIVING_PAGE)) {
            let why = format!("The session loaded, but the car is not on track (EVO is on {}): the pit-lane key needs tuning.", r.st.page_label());
            return r.in_session(Some(why));
        }
    }
    r.in_session(None)
}

// ------------------------------------------------------------------ the real desktop

pub struct RunState {
    pub progress: Mutex<Progress>,
    pub cancel: AtomicBool,
}

static RUN: Mutex<Option<Arc<RunState>>> = Mutex::new(None);

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The bridge is sending EVO data and the car is on track (live) or moving.
pub(crate) fn live_session(app: &crate::Shared) -> bool {
    let l = app.live.lock().unwrap();
    l.game == Some(laptrace_proto::Game::Evo)
        && l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        && (l.graphics.as_ref().is_some_and(|g| g.status == 2) || l.physics.as_ref().is_some_and(|p| p.speed_kmh > 2.0))
}

pub(crate) struct RealEnv {
    app: crate::Shared,
    logs: PathBuf,
    since_ms: u64,
    tail: Option<LogTail>,
    kb: Option<evoinput::VirtualKeyboard>,
    watch: Option<evoinput::Watch>,
    state: Arc<RunState>,
}

impl RealEnv {
    /// Also used by the register-all-cars run (#144).
    pub(crate) fn new(app: crate::Shared, logs: PathBuf, since_ms: u64, state: Arc<RunState>) -> RealEnv {
        RealEnv { app, logs, since_ms, tail: None, kb: None, watch: None, state }
    }
}

/// A run that will send keys is going.
pub(crate) fn sending() -> bool {
    RUN.lock().unwrap().as_ref().is_some_and(|r| {
        let p = r.progress.lock().unwrap();
        p.auto && !p.finished
    })
}

impl Env for RealEnv {
    fn now_ms(&self) -> u64 {
        now_ms()
    }
    fn sleep_ms(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
    fn lines(&mut self) -> Vec<String> {
        if self.tail.is_none() {
            self.tail = newest_log(&self.logs, self.since_ms).map(LogTail::new);
        }
        self.tail.as_mut().map(LogTail::poll).unwrap_or_default()
    }
    fn log_name(&self) -> Option<String> {
        self.tail.as_ref().and_then(|t| t.path.file_name()).map(|n| n.to_string_lossy().into_owned())
    }
    fn arm(&mut self, keys: &[u16]) -> Result<Vec<String>, String> {
        self.kb = Some(evoinput::VirtualKeyboard::create(keys)?);
        let w = evoinput::Watch::start();
        let mut notes = Vec::new();
        if !w.watched.iter().any(|d| d.ends_with("(wheel)")) {
            notes.push("No wheel found to watch.".into());
        }
        if !w.unreadable.is_empty() {
            notes.push(format!("Not watched (no read access, see docs/evo-launcher.md): {}.", w.unreadable.join(", ")));
        }
        self.watch = Some(w);
        Ok(notes)
    }
    fn disarm(&mut self) {
        self.kb = None;
        self.watch = None;
    }
    fn touched(&mut self) -> Option<String> {
        self.watch.as_ref().and_then(evoinput::Watch::hit)
    }
    fn active(&mut self) -> Result<Option<Window>, String> {
        evoinput::active_window()
    }
    fn live(&self) -> bool {
        live_session(&self.app)
    }
    fn key(&mut self, code: u16) -> Result<(), String> {
        self.kb.as_ref().ok_or("no virtual keyboard")?.tap(code, KEY_HOLD)
    }
    fn cancelled(&self) -> bool {
        self.state.cancel.load(Ordering::Relaxed)
    }
    fn report(&mut self, p: &Progress) {
        *self.state.progress.lock().unwrap() = p.clone();
    }
    fn remember(&mut self, old: &[Step], new: &[Step]) -> bool {
        let Ok(c) = crate::store::open(&self.app.db_path) else { return false };
        let mut cfg = load(&self.app.db_path);
        if cfg.steps != old {
            return false; // edited meanwhile: theirs wins
        }
        cfg.steps = new.to_vec();
        let json = serde_json::to_string(&cfg).unwrap_or_default();
        crate::store::set_setting(&c, SETTING, &json).is_ok()
    }
}

/// Start a run in its own thread. A launch replaces any earlier run; a test
/// refuses while one is going.
/// `keys: false` only watches, whatever the setting (a free roam launch: the steps are for Practice and Race).
pub fn start(app: &crate::Shared, test: bool, since_ms: u64, keys: bool) -> Result<(), String> {
    if crate::registercars::busy() {
        return Err("The register-cars run is going. Stop it first.".into());
    }
    let mut cfg = load(&app.db_path);
    cfg.enabled &= keys;
    let mut g = RUN.lock().unwrap();
    if let Some(old) = g.as_ref() {
        if !old.progress.lock().unwrap().finished {
            if test {
                return Err("Auto-start is already running.".into());
            }
            old.cancel.store(true, Ordering::Relaxed);
        }
    }
    let state = Arc::new(RunState { progress: Mutex::new(Progress::new(now_ms(), test, cfg.enabled || test, cfg.steps.len())), cancel: AtomicBool::new(false) });
    *g = Some(state.clone());
    let dirs = Dirs::new(&app.db_path);
    let app = app.clone();
    std::thread::Builder::new()
        .name("evo-autostart".into())
        .spawn(move || {
            let exp = expected(&dirs);
            let mut env = RealEnv::new(app, dirs.saved.join("Logs"), since_ms, state.clone());
            let p = run(&mut env, &cfg, test, &exp);
            *state.progress.lock().unwrap() = p;
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The current or last run's progress (rldemo.rs).
pub(crate) fn progress() -> Option<Progress> {
    RUN.lock().unwrap().as_ref().map(|r| r.progress.lock().unwrap().clone())
}

/// Stop the current run's keys, as the Stop button (rldemo.rs).
pub(crate) fn cancel() {
    if let Some(r) = RUN.lock().unwrap().as_ref() {
        r.cancel.store(true, Ordering::Relaxed);
    }
}

/// Called by Launch EVO once Steam was asked to start it.
pub fn on_launch(app: &crate::Shared, launched_ms: u64, keys: bool) {
    // the log may be made a moment before our clock says we launched
    if let Err(e) = start(app, false, launched_ms.saturating_sub(5000), keys) {
        eprintln!("evo: auto-start: {e}");
    }
}

// ------------------------------------------------------------------ http

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/evo/autostart", get(get_http).put(put_http))
        .route("/api/evo/autostart/test", post(test_http))
        .route("/api/evo/autostart/stop", post(stop_http))
}

#[derive(Serialize)]
struct View {
    config: Config,
    progress: Option<Progress>,
    keys: &'static str,
    defaults: Vec<Step>,
}

fn view(db: &Path) -> View {
    View { config: load(db), progress: RUN.lock().unwrap().as_ref().map(|r| r.progress.lock().unwrap().clone()), keys: evoinput::KEY_NAMES, defaults: default_steps() }
}

fn conflict(e: String) -> (StatusCode, String) {
    (StatusCode::CONFLICT, e)
}

async fn get_http(State(app): State<crate::Shared>) -> Json<View> {
    Json(view(&app.db_path))
}

async fn put_http(State(app): State<crate::Shared>, Json(cfg): Json<Config>) -> Result<Json<View>, (StatusCode, String)> {
    validate(&cfg).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let db = app.db_path.clone();
    let json = serde_json::to_string(&cfg).unwrap_or_default();
    tokio::task::spawn_blocking(move || crate::store::open(&db).and_then(|c| crate::store::set_setting(&c, SETTING, &json)).map(|_| view(&db)))
        .await
        .map_err(|e| conflict(e.to_string()))?
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Only with EVO running and its log on the main menu.
pub(crate) fn test_check(saved: &Path) -> Result<(), String> {
    if !evolaunch::evo_running() {
        return Err("EVO is not running.".into());
    }
    let log = newest_log(&saved.join("Logs"), 0).ok_or("No EVO log found.")?;
    let mut st = LogState::default();
    st.feed(&LogTail::new(log).poll());
    if !st.at_menu() {
        return Err(format!("EVO is not on its main menu (it is on {}).", st.page_label()));
    }
    Ok(())
}

async fn test_http(State(app): State<crate::Shared>) -> Result<Json<View>, (StatusCode, String)> {
    let db = app.db_path.clone();
    let saved = Dirs::new(&db).saved;
    tokio::task::spawn_blocking(move || {
        test_check(&saved)?;
        if live_session(&app) {
            return Err("laptrace sees a live session.".into());
        }
        start(&app, true, 0, true)?;
        Ok(Json(view(&db)))
    })
    .await
    .map_err(|e| conflict(e.to_string()))?
    .map_err(conflict)
}

async fn stop_http(State(app): State<crate::Shared>) -> Json<View> {
    if let Some(r) = RUN.lock().unwrap().as_ref() {
        r.cancel.store(true, Ordering::Relaxed);
    }
    Json(view(&app.db_path))
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines copied from the game PC's log of the first real launch; one is not UTF-8, as in EVO's own logs.
    const LOG: &[u8] = include_bytes!("../testdata/evo/log-261130-200715.txt");
    const MENU: &str = "[2026-11-30 20:07:46.217] [gameface] [info] UIGameModeEvent [object Object] goto menu.html,main/main ";
    const SP: &str = "[2026-11-30 20:07:59.561] [gameface] [info] Loading page singleplayer.html singleplayer/main transition:  true ";
    const REQUEST: &str = "[2026-11-30 20:08:58.550] [dataUtils] [info] Request session start";
    const STARTED: &str = "[2026-11-30 20:08:58.551] [gameplay] [info] Game Started! GameModeType_PRACTICE | Laguna Seca GP Time Attack Practice  600 seconds @2014/8/15 10:45:0 | ks_mazda_mx5_nd_cup | GameModeSelectionWeatherType_CLEAR | 0 opponents | AssistPresetListType_CUSTOM";
    const SCENE: &str = "[2026-11-30 20:08:58.582] [dataUtils] [info] [LoadingProfiler] ===== Loading started: content\\tracks\\laguna_seca\\laguna_seca.scene =====";
    // EVO 2026-12-01: the session loads into the pit-lane menu; Enter there opens the HUD
    const PIT: &str = "[2026-12-01 15:42:59.233] [gameface] [info] Loading page ingame.html pitlane/main transition:  true ";
    const HUD: &str = "[2026-12-01 15:43:10.128] [gameface] [info] Loading page hud.html main/main transition:  true ";
    const CAR: &str = "[2026-11-30 20:08:23.561] [gameplay] [info] ACEVO-2629 onSetPlayerCurrentCarCommand: Set new car 440d059f-e70d-b3fc-717c-f009b552b993 content\\cars\\ks_mazda_mx5_nd_cup\\presets\\preset_mx5ndcup_mech_2.mechanicalcarpreset";
    const MAZDA: (u64, u64) = (0x440d059fe70db3fc, 0x717cf009b552b993);

    #[test]
    fn reads_the_real_log() {
        let text = String::from_utf8_lossy(LOG);
        let lines: Vec<&str> = text.lines().collect();
        let evs: Vec<Ev> = lines.iter().filter_map(|l| parse_line(l)).collect();
        assert!(evs.contains(&Ev::Menu));
        assert!(evs.contains(&Ev::Page("singleplayer.html".into(), "singleplayer/main".into())));
        assert!(evs.contains(&Ev::Scene("laguna_seca".into())));
        assert!(!evs.iter().any(|e| matches!(e, Ev::Scene(s) if s == "interns")), "the showroom is not a session");
        // the main menu line comes before any session line
        let menu = evs.iter().position(|e| *e == Ev::Menu).unwrap();
        let session = evs.iter().position(|e| *e == Ev::SessionRequest).unwrap();
        assert!(menu < session);
        let mut st = LogState::default();
        st.feed(&lines);
        assert_eq!(st.started_car, Some(("440d059f-e70d-b3fc-717c-f009b552b993".into(), "ks_mazda_mx5_nd_cup".into())));
        let s = st.started.clone().unwrap();
        assert_eq!(
            s,
            Started {
                mode: "PRACTICE".into(),
                event: "Laguna Seca GP Time Attack Practice".into(),
                length: "600 seconds".into(),
                time: Some("10:45".into()),
                car: "ks_mazda_mx5_nd_cup".into(),
                weather: "CLEAR".into(),
                opponents: Some(0),
            }
        );
        // after the session, EVO went back to the single-player page, not the main menu
        assert!(!st.at_menu());
        assert!(st.on_page("singleplayer.html"));
        // up to the main menu only: at the menu
        let mut st = LogState::default();
        st.feed(&lines[..lines.iter().position(|l| l.contains("goto menu.html,main/main")).unwrap() + 2]);
        assert!(st.at_menu() && st.menu && !st.session);
        assert_eq!(parse_line("[x] [gameface] [info] UIGameModeEvent [object Object] goto_origin menu.html,main/main "), None);
    }

    #[test]
    fn tail_reads_whole_lines_only() {
        let p = std::env::temp_dir().join(format!("laptrace-evo-tail-{}.txt", std::process::id()));
        std::fs::write(&p, b"one\ntw").unwrap();
        let mut t = LogTail::new(p.clone());
        assert_eq!(t.poll(), vec!["one"]);
        assert!(t.poll().is_empty());
        std::fs::OpenOptions::new().append(true).open(&p).and_then(|mut f| std::io::Write::write_all(&mut f, b"o\nthree\xff\n")).unwrap();
        assert_eq!(t.poll(), vec!["two".to_string(), "three\u{fffd}".to_string()]);
        let dir = p.parent().unwrap();
        assert!(newest_log(dir, u64::MAX).is_none());
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn compares_pick_with_what_evo_used() {
        let mut st = LogState::default();
        st.feed(&[CAR, REQUEST, STARTED, SCENE]);
        let u = Used { started: st.started.clone().unwrap(), car_name: String::new(), car_guid: st.started_car.map(|c| c.0), scene: st.scene };
        let e = Expected { mode: Some(Mode::Practice), track: Some("Laguna Seca|GP".into()), car: Some(MAZDA), weather: Some(0), time: Some((10, 45)) };
        let c = compare(&e, &u);
        assert_eq!(c.len(), 5);
        assert!(c.iter().all(|c| c.ok), "{c:?}");
        let e = Expected { mode: Some(Mode::Race), track: Some("Kyalami|GP".into()), car: Some((1, 2)), weather: Some(5), time: Some((15, 0)) };
        let c = compare(&e, &u);
        assert!(c.iter().all(|c| !c.ok), "{c:?}");
        assert_eq!((c[0].wanted.as_str(), c[0].got.as_str()), ("Race", "Practice"));
        assert_eq!((c[3].wanted.as_str(), c[3].got.as_str()), ("Rain", "Clear"));
        assert_eq!(weather_enum("Scattered clouds"), "SCATTERED_CLOUDS");
    }

    #[test]
    fn settings() {
        let d = Config::default();
        assert!(!d.enabled && !d.tuned);
        validate(&d).unwrap();
        let j = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&j).unwrap(), d);
        assert_eq!(serde_json::from_str::<Config>("{\"enabled\":true}").unwrap(), Config { enabled: true, ..Config::default() });
        let bad = |steps: Vec<Step>| validate(&Config { steps, ..Config::default() }).is_err();
        assert!(bad(vec![]));
        assert!(bad(vec![Step { key: Some("drive".into()), ..Step::default() }]));
        assert!(bad(vec![Step { key: Some("enter".into()), wait: Some("x".into()), ..Step::default() }]));
        assert!(bad(vec![Step::default()]));
        assert!(bad(vec![Step { key: Some("enter".into()), delay_ms: 60_000, ..Step::default() }]));
        assert!(validate(&Config { timeout_s: 1, ..Config::default() }).is_err());
    }

    // ---------------------------------------------------------- a fake desktop

    struct Fake {
        t: u64,
        /// (time, line): lines EVO writes.
        pending: Vec<(u64, String)>,
        /// Lines EVO writes after the n-th key: (delay, line).
        on_key: Vec<Vec<(u64, String)>>,
        keys: Vec<(u64, u16)>,
        window: Window,
        touch_at: Option<u64>,
        live_at: Option<u64>,
        cancel_at: Option<u64>,
        uinput: Result<(), String>,
        armed: bool,
        armed_at: Option<u64>,
        reports: Vec<Progress>,
        /// Steps saved by `remember`.
        saved: Option<Vec<Step>>,
        /// After this many keys, this window is the active one.
        window_after: Option<(usize, Window)>,
    }

    fn evo() -> Window {
        Window { class: "steam_app_3058630".into(), name: "assettocorsaevo.exe".into(), caption: "Assetto Corsa EVO".into() }
    }

    fn fake(lines: &[(u64, &str)]) -> Fake {
        Fake {
            t: 0,
            pending: lines.iter().map(|(t, l)| (*t, l.to_string())).collect(),
            // Drive opens the single-player page, Start starts the session
            // ...which loads into the pit lane, where Enter puts the car on track
            on_key: vec![vec![(400, SP.into())], vec![(30, REQUEST.into()), (31, STARTED.into()), (60, SCENE.into()), (6_000, PIT.into())], vec![(70, HUD.into())]],
            keys: Vec::new(),
            window: evo(),
            touch_at: None,
            live_at: None,
            cancel_at: None,
            uinput: Ok(()),
            armed: false,
            armed_at: None,
            reports: Vec::new(),
            saved: None,
            window_after: None,
        }
    }

    impl Env for Fake {
        fn now_ms(&self) -> u64 {
            self.t
        }
        fn sleep_ms(&mut self, ms: u64) {
            self.t += ms.max(1);
        }
        fn lines(&mut self) -> Vec<String> {
            let t = self.t;
            let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending).into_iter().partition(|(at, _)| *at <= t);
            self.pending = later;
            now.into_iter().map(|(_, l)| l).collect()
        }
        fn log_name(&self) -> Option<String> {
            Some("log-261130-200715.txt".into())
        }
        fn arm(&mut self, _keys: &[u16]) -> Result<Vec<String>, String> {
            self.uinput.clone()?;
            self.armed = true;
            self.armed_at = Some(self.t);
            Ok(vec!["Not watched: keyboard.".into()])
        }
        fn disarm(&mut self) {
            self.armed = false;
        }
        fn touched(&mut self) -> Option<String> {
            self.touch_at.filter(|t| self.armed && self.t >= *t).map(|_| "a wheel button on MOZA R5 Base (wheel)".into())
        }
        fn active(&mut self) -> Result<Option<Window>, String> {
            self.t += 300; // KWin round trip
            match &self.window_after {
                Some((n, w)) if self.keys.len() >= *n => Ok(Some(w.clone())),
                _ => Ok(Some(self.window.clone())),
            }
        }
        fn live(&self) -> bool {
            self.live_at.is_some_and(|t| self.t >= t)
        }
        fn key(&mut self, code: u16) -> Result<(), String> {
            assert!(self.armed, "a key outside the armed window");
            self.keys.push((self.t, code));
            let n = self.keys.len() - 1;
            if let Some(ls) = self.on_key.get(n) {
                let t = self.t;
                self.pending.extend(ls.iter().map(|(d, l)| (t + d, l.clone())));
            }
            Ok(())
        }
        fn cancelled(&self) -> bool {
            self.cancel_at.is_some_and(|t| self.t >= t)
        }
        fn report(&mut self, p: &Progress) {
            if self.reports.last() != Some(p) {
                self.reports.push(p.clone());
            }
        }
        fn remember(&mut self, _old: &[Step], new: &[Step]) -> bool {
            self.saved = Some(new.to_vec());
            true
        }
    }

    fn on() -> Config {
        Config { enabled: true, ..Config::default() }
    }

    fn launch(f: &mut Fake, cfg: &Config) -> Progress {
        let e = Expected { mode: Some(Mode::Practice), track: Some("Laguna Seca|GP".into()), car: Some(MAZDA), weather: Some(0), time: Some((10, 45)) };
        run(f, cfg, false, &e)
    }

    #[test]
    fn drives_from_menu_to_session() {
        let mut f = fake(&[(30_000, MENU), (30_001, CAR)]);
        let p = launch(&mut f, &on());
        assert_eq!(p.stopped, None, "{p:?}");
        assert!(p.finished);
        assert_eq!(p.stage, Stage::Session);
        assert_eq!(f.keys.iter().map(|k| k.1).collect::<Vec<_>>(), vec![28, 28, 28]);
        // first key after the settle delay, second after Drive's page plus its delay
        assert!(f.keys[0].0 >= 33_000, "{:?}", f.keys);
        assert!(f.keys[1].0 >= f.keys[0].0 + 400 + 2500);
        // third once the pit lane is up, plus its delay
        assert!(f.keys[2].0 >= f.keys[1].0 + 6_000 + 2500, "{:?}", f.keys);
        assert_eq!(p.keys_sent, 3);
        // the first pit-lane key worked: nothing to save
        assert_eq!((p.pit_key.clone(), p.pit_tried, p.pit_saved), (Some(vec!["enter".to_string()]), 1, false));
        assert!(f.saved.is_none());
        let u = p.used.unwrap();
        assert_eq!((u.started.car.as_str(), u.scene.as_deref()), ("ks_mazda_mx5_nd_cup", Some("laguna_seca")));
        assert!(p.checks.iter().all(|c| c.ok) && p.checks.len() == 5);
        assert_eq!(p.notes, vec!["Not watched: keyboard."]);
        assert!(!f.armed, "keyboard and watch let go");
        // the strip went Launched -> Menu -> Keys -> Session
        let stages: Vec<Stage> = f.reports.iter().map(|r| r.stage).fold(Vec::new(), |mut v, s| {
            if v.last() != Some(&s) {
                v.push(s);
            }
            v
        });
        assert_eq!(stages, vec![Stage::Launched, Stage::Menu, Stage::Keys, Stage::Session]);
    }

    #[test]
    fn no_pit_lane_key_works_says_so() {
        let mut f = fake(&[(30_000, MENU), (30_001, CAR)]);
        f.on_key.truncate(2); // no key in the pit lane leaves it
        let p = launch(&mut f, &on());
        // every listed key once, and nothing more: enter, enter, up+enter, left+enter, space
        assert_eq!(f.keys.iter().skip(2).map(|k| k.1).collect::<Vec<_>>(), vec![28, 28, 103, 28, 105, 28, 57]);
        assert_eq!((p.keys_sent, p.pit_tried, p.pit_key.as_ref()), (9, 5, None));
        assert_eq!(p.stage, Stage::Session);
        let why = p.stopped.as_deref().unwrap();
        assert!(why.starts_with("The session loaded, but none of the 5 pit-lane keys put the car on track (enter, enter, up + enter, left + enter, space; EVO is on ingame.html pitlane/main)"), "{why}");
        assert!(why.contains("Press Drive yourself"));
        assert!(p.used.is_some() && f.saved.is_none());
        // each candidate got its wait for the driving page
        let k = &f.keys;
        assert!(k[3].0 >= k[2].0 + TRY_WAIT_MS && k[4].0 >= k[3].0 + TRY_WAIT_MS, "{k:?}");
        assert!(k[5].0 >= k[4].0 + KEY_GAP_MS && k[5].0 < k[4].0 + TRY_WAIT_MS, "{k:?}");
    }

    #[test]
    fn third_pit_lane_key_works_and_is_remembered() {
        let mut f = fake(&[(30_000, MENU), (30_001, CAR)]);
        // enter, enter do nothing; up + enter puts the car on track
        f.on_key.truncate(2);
        f.on_key.extend([vec![], vec![], vec![], vec![(70, HUD.into())]]);
        let cfg = on();
        let p = launch(&mut f, &cfg);
        assert_eq!(p.stopped, None, "{p:?}");
        assert_eq!(f.keys.iter().skip(2).map(|k| k.1).collect::<Vec<_>>(), vec![28, 28, 103, 28]);
        assert_eq!((p.pit_key.clone(), p.pit_tried, p.pit_saved), (Some(vec!["up".to_string(), "enter".to_string()]), 3, true));
        let saved = f.saved.clone().unwrap();
        let tries = &saved.last().unwrap().tries;
        assert_eq!(tries[0], vec!["up", "enter"]);
        assert_eq!(tries.len(), 5);
        assert_eq!(saved[..saved.len() - 1], cfg.steps[..cfg.steps.len() - 1]);
        // the next launch tries it first, and it still needs the player's "tuned"
        let next = Config { steps: saved, ..cfg };
        validate(&next).unwrap();
        assert!(!next.tuned);
        let mut f = fake(&[(30_000, MENU), (30_001, CAR)]);
        f.on_key.truncate(2);
        f.on_key.extend([vec![], vec![(70, HUD.into())]]);
        let p = launch(&mut f, &next);
        assert_eq!((p.stopped.as_deref(), p.pit_tried, p.keys_sent), (None, 1, 4), "{p:?}");
        assert!(f.saved.is_none(), "already first");
    }

    #[test]
    fn pit_lane_tries_keep_the_guards() {
        // touching the wheel between candidates stops it
        let mut f = fake(&[(30_000, MENU), (30_001, CAR)]);
        f.on_key.truncate(2);
        let pit_key = |f: &Fake| f.keys.get(2).map(|k| k.0);
        let mut probe = fake(&[(30_000, MENU), (30_001, CAR)]);
        probe.on_key.truncate(2);
        launch(&mut probe, &on());
        f.touch_at = Some(pit_key(&probe).unwrap() + 1000);
        let p = launch(&mut f, &on());
        assert_eq!(f.keys.len(), 3, "{:?}", f.keys);
        assert!(p.stopped.unwrap().contains("touched"));
        // The player switches to another window once the pit lane is up
        let mut f = fake(&[(30_000, MENU), (30_001, CAR)]);
        f.on_key.truncate(2);
        f.window_after = Some((2, Window { class: "firefox".into(), name: "firefox-bin".into(), caption: "laptrace".into() }));
        let p = launch(&mut f, &on());
        assert_eq!(f.keys.len(), 2);
        assert_eq!(p.stopped.as_deref(), Some("EVO is not the active window (firefox: laptrace)."));
        // Stop
        let mut f = fake(&[(30_000, MENU), (30_001, CAR)]);
        f.on_key.truncate(2);
        f.cancel_at = Some(pit_key(&probe).unwrap() + 500);
        let p = launch(&mut f, &on());
        assert_eq!((f.keys.len(), p.stopped.as_deref()), (3, Some("Stopped by hand.")));
    }

    #[test]
    fn pit_lane_try_settings() {
        let d = default_steps();
        let t = d.last().unwrap();
        assert!(t.session && t.key.is_none() && t.tries == pit_keys());
        assert!(serde_json::to_string(t).unwrap().contains("\"try\":[[\"enter\"],[\"enter\"],[\"up\",\"enter\"]"));
        assert!(describe(t).contains("try enter, then enter, then up + enter"));
        let with = |f: &dyn Fn(&mut Step)| {
            let mut steps = default_steps();
            f(steps.last_mut().unwrap());
            validate(&Config { steps, ..Config::default() })
        };
        assert!(with(&|_| {}).is_ok());
        assert!(with(&|s| s.session = false).is_err(), "menu steps cannot try");
        assert!(with(&|s| s.tries.push(vec!["esc".into()])).unwrap_err().contains("quit dialog"));
        assert!(with(&|s| s.tries.push(vec!["drive".into()])).is_err());
        assert!(with(&|s| s.tries.push(vec![])).is_err());
        assert!(with(&|s| s.tries = vec![vec!["enter".into()]; 7]).is_err());
        assert!(with(&|s| s.key = Some("enter".into())).is_err());
        // the PR #181 default (one Enter) is replaced when untuned
        let v1 = Config { steps: pit_v1_steps(), ..Config::default() };
        assert_eq!(upgrade(v1.clone()).steps, default_steps());
        assert_eq!(upgrade(Config { tuned: true, ..v1.clone() }).steps, pit_v1_steps());
        assert_eq!(promote(&d, d.len() - 1, &["enter".to_string()]), None);
        assert_eq!(promote(&d, 0, &["enter".to_string()]), None);
        let p = promote(&d, d.len() - 1, &["space".to_string()]).unwrap();
        assert_eq!(p.last().unwrap().tries[0], vec!["space"]);
        assert_eq!(p.last().unwrap().tries[1], vec!["enter"]);
    }

    #[test]
    fn pit_lane_runs_while_laptrace_sees_the_session_live() {
        let mut f = fake(&[(30_000, MENU), (30_001, CAR)]);
        f.live_at = Some(39_000); // telemetry live while the pit-lane menu is up
        let p = launch(&mut f, &on());
        assert_eq!((p.stopped.as_deref(), p.keys_sent), (None, 3), "{p:?}");
    }

    #[test]
    fn pit_lane_pressed_by_hand_ends_quietly() {
        let mut f = fake(&[(30_000, MENU), (30_001, CAR)]);
        f.on_key[1].push((6_500, HUD.into())); // the player pressed Drive in the pit lane first
        let p = launch(&mut f, &on());
        assert_eq!((p.stopped.as_deref(), p.keys_sent), (None, 2), "{p:?}");
    }

    #[test]
    fn old_untuned_steps_get_the_pit_lane() {
        let old = Config { enabled: true, steps: menu_steps(), ..Config::default() };
        assert_eq!(upgrade(old.clone()).steps, default_steps());
        let tuned = Config { tuned: true, ..old };
        assert_eq!(upgrade(tuned.clone()), tuned);
        assert!(validate(&Config::default()).is_ok());
        let mut bad = default_steps();
        bad.push(Step { key: Some("enter".into()), ..Step::default() });
        assert!(validate(&Config { steps: bad, ..Config::default() }).is_err());
    }

    #[test]
    fn off_by_default_only_watches() {
        let mut f = fake(&[(30_000, MENU), (40_000, CAR), (80_000, REQUEST), (80_001, STARTED), (80_030, SCENE)]);
        let p = launch(&mut f, &Config::default());
        assert!(f.keys.is_empty() && f.armed_at.is_none());
        assert_eq!((p.stage, p.stopped.as_deref(), p.auto), (Stage::Session, None, false));
        assert!(p.used.is_some() && p.checks.iter().all(|c| c.ok));
    }

    #[test]
    fn stops_when_the_wheel_is_touched() {
        let mut f = fake(&[(30_000, MENU)]);
        f.touch_at = Some(31_000);
        let p = launch(&mut f, &on());
        assert!(f.keys.is_empty());
        assert!(p.stopped.unwrap().starts_with("You touched a wheel button"));
        // and between keys
        let mut f = fake(&[(30_000, MENU)]);
        f.touch_at = Some(34_000);
        let p = launch(&mut f, &on());
        assert_eq!(f.keys.len(), 1);
        assert!(p.stopped.unwrap().contains("touched"));
    }

    #[test]
    fn stops_when_evo_is_not_active() {
        let mut f = fake(&[(30_000, MENU)]);
        f.window = Window { class: "firefox".into(), name: "firefox-bin".into(), caption: "Laps · laptrace".into() };
        let p = launch(&mut f, &on());
        assert!(f.keys.is_empty());
        assert_eq!(p.stopped.as_deref(), Some("EVO is not the active window (firefox: Laps · laptrace)."));
        assert_eq!(p.stage, Stage::Keys);
    }

    #[test]
    fn never_sends_keys_into_a_session() {
        // The player pressed Drive and Start themselves during the settle delay
        let mut f = fake(&[(30_000, MENU), (31_000, SP), (32_000, REQUEST), (32_001, STARTED), (32_030, SCENE)]);
        let p = launch(&mut f, &on());
        assert!(f.keys.is_empty());
        assert_eq!(p.stage, Stage::Session);
        assert_eq!(p.stopped.as_deref(), Some("EVO is already starting a session."));
        assert!(p.used.is_some());
        // laptrace sees the car on track
        let mut f = fake(&[(30_000, MENU)]);
        f.live_at = Some(10_000);
        let p = launch(&mut f, &on());
        assert!(f.keys.is_empty());
        assert_eq!(p.stopped.as_deref(), Some("laptrace sees a live session."));
    }

    #[test]
    fn stops_when_a_page_does_not_open() {
        let mut f = fake(&[(30_000, MENU)]);
        f.on_key = vec![]; // Enter does nothing on this menu
        let p = launch(&mut f, &on());
        assert_eq!(f.keys.len(), 1);
        let why = p.stopped.unwrap();
        assert!(why.starts_with("EVO did not open singleplayer.html within 15 s (it is on menu.html main/main)"), "{why}");
    }

    #[test]
    fn stops_after_the_timeout_and_on_stop() {
        let mut f = fake(&[(30_000, MENU)]);
        f.on_key = vec![vec![(400, SP.into())]]; // Start does nothing
        let p = launch(&mut f, &Config { timeout_s: 10, ..on() });
        assert_eq!(f.keys.len(), 2);
        assert!(p.stopped.unwrap().starts_with("Keys sent, but no session started (EVO is on singleplayer.html"));
        assert!(f.t <= 30_000 + 10_000 + 5_000);
        // a long sequence runs into the total timeout
        let steps = vec![Step { key: Some("down".into()), delay_ms: 4000, ..Step::default() }; 5];
        let mut f = fake(&[(30_000, MENU)]);
        let p = launch(&mut f, &Config { timeout_s: 10, steps, ..on() });
        assert_eq!(p.stopped.as_deref(), Some("Took longer than 10 s."));
        assert!(f.keys.len() < 3);
        let mut f = fake(&[(30_000, MENU)]);
        f.cancel_at = Some(31_000);
        assert_eq!(launch(&mut f, &on()).stopped.as_deref(), Some("Stopped by hand."));
        assert!(f.keys.is_empty());
        let mut f = fake(&[]);
        let p = launch(&mut f, &Config { menu_timeout_s: 20, ..on() });
        assert_eq!(p.stage, Stage::Launched);
        assert!(p.stopped.unwrap().starts_with("EVO's main menu did not show up within 20 s"));
    }

    #[test]
    fn no_uinput_no_keys() {
        let mut f = fake(&[(30_000, MENU)]);
        f.uinput = Err("cannot open /dev/uinput (Permission denied)".into());
        let p = launch(&mut f, &on());
        assert!(f.keys.is_empty());
        assert!(p.stopped.unwrap().contains("/dev/uinput"));
    }

    #[test]
    fn test_sequence_needs_the_main_menu() {
        // EVO back on the single-player page after a session
        let mut f = fake(&[(0, MENU), (0, SP)]);
        let p = run(&mut f, &Config::default(), true, &Expected::default());
        assert!(f.keys.is_empty());
        assert_eq!(p.stopped.as_deref(), Some("EVO is not on its main menu (it is on singleplayer.html singleplayer/main)."));
        // on the menu, after an earlier session in the same log: runs, with time to switch to EVO first
        let mut f = fake(&[(0, REQUEST), (0, STARTED), (0, MENU)]);
        let p = run(&mut f, &Config::default(), true, &Expected::default());
        assert_eq!((p.stopped.as_deref(), p.stage, p.test), (None, Stage::Session, true));
        assert!(f.armed_at.unwrap() >= TEST_GRACE_MS);
        assert_eq!(f.keys.len(), 3);
    }
}
