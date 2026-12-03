//! Register all EVO cars (#144): an unattended run that picks each car laptrace
//! has no GUID for once in EVO's car list, so the launcher can pre-select it.
//!
//! What "registered" means. EVO's garage save holds one GUID, the car picked
//! now, and no car name. The name comes from EVO's log: `Set new car <GUID>
//! content\cars\<id>\...`. So a car counts as registered when the log (or an
//! earlier run, kept in laptrace's settings) names its GUID and EVO's
//! guid_map lists it: the rule the launcher uses.
//!
//! The run starts on EVO's main menu and, for each car still to do:
//!
//! 1. sends the configured keys (crate::evoauto's sink: a uinput virtual
//!    keyboard, with KWin asked for the active window before every key);
//! 2. before the confirming key, reads which car EVO opened (`Selected <name>
//!    preset_...`) and stops if it is another one;
//! 3. after it, waits for `Set new car`, and checks the id is this car's, the
//!    GUID is new, guid_map has it and the garage save now selects it;
//! 4. saves car and GUID, so a later run goes on from there.
//!
//! It stops at once on any mismatch, wheel input, another active window, a
//! session, Stop, or a timeout. It writes nothing into EVO's files.
//!
//! EVO's menu keys and the order of its car list are not known: both are
//! settings, to be tuned. A dry run gives the key sequence without sending it.
//!
//! HTTP: GET/PUT /api/evo/register, GET /api/evo/register/dry,
//! POST /api/evo/register/start, POST /api/evo/register/stop.

use crate::evoauto::{self, LogState};
use crate::evocontent::CarRow;
use crate::evoinput;
use crate::evolaunch::{self, Dirs};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const CONFIG_KEY: &str = "evo_register";
const STATE_KEY: &str = "evo_register_state";
const TICK_MS: u64 = 100;
/// The uinput device needs a moment before KWin takes its keys.
const MIN_SETTLE_MS: u64 = 1000;
const STEP_TIMEOUT_MS: u64 = 15_000;
/// The save checks after a pick: garage and guid_map are written around the log line.
const SAVE_WAIT_MS: u64 = 10_000;
const ARROWS: [&str; 4] = ["up", "down", "left", "right"];

pub type Guid = (u64, u64);

// ------------------------------------------------------------------ settings

/// One step, exactly one of: press `key` (`times` times), wait for a `page`,
/// wait for a `log` text, move to the car (`goto`), check the opened car (`check`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub times: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<String>,
    /// A text in EVO's log since the last key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    /// The arrow keys to the car's place in the list.
    #[serde(default, rename = "goto", skip_serializing_if = "std::ops::Not::not")]
    pub go: bool,
    /// EVO's log must say it opened this car.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub check: bool,
    /// Pause before the step.
    #[serde(default)]
    pub delay_ms: u64,
    /// For a wait or check (default 15 s).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Where the list's focus is when it opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum From {
    /// On the first car.
    #[default]
    First,
    /// On the car picked now.
    Current,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Pause on the main menu before the first key.
    pub settle_ms: u64,
    /// Pause between presses of a repeated key.
    pub press_ms: u64,
    /// After a car is done, before the next one.
    pub between_ms: u64,
    /// One car, at most.
    pub car_timeout_s: u64,
    /// The whole run, at most.
    pub timeout_s: u64,
    /// Cars per row in EVO's list (1: a plain list).
    pub columns: usize,
    pub from: From,
    /// Main menu -> the page the car steps start from.
    pub open: Vec<Step>,
    /// One car: from that page to the car picked and the page shown again.
    pub car: Vec<Step>,
    /// Car ids in EVO's order; cars left out follow by brand and name.
    pub order: Vec<String>,
    /// The player has checked the steps in EVO (the defaults are a guess).
    pub tuned: bool,
}

impl Default for Config {
    fn default() -> Config {
        let k = |key: &str, delay_ms, note: &str| Step { key: Some(key.into()), delay_ms, note: note.into(), ..Step::default() };
        Config {
            settle_ms: 3000,
            press_ms: 150,
            between_ms: 2000,
            car_timeout_s: 90,
            timeout_s: 5400,
            columns: 5,
            from: From::First,
            open: vec![k("enter", 0, "Drive"), Step { wait: Some("singleplayer.html".into()), note: "Drive's page opens".into(), ..Step::default() }],
            car: vec![
                k("enter", 2500, "Car tile"),
                Step { log: Some("getAllCars".into()), note: "Car list opens".into(), ..Step::default() },
                Step { go: true, delay_ms: 1500, note: "Go to the car".into(), ..Step::default() },
                k("enter", 500, "Open the car"),
                Step { check: true, timeout_ms: Some(10_000), note: "The right car?".into(), ..Step::default() },
                k("enter", 1500, "Pick it"),
            ],
            order: Vec::new(),
            tuned: false,
        }
    }
}

pub fn validate(c: &Config) -> Result<(), String> {
    let kinds = |s: &Step| [s.key.is_some(), s.wait.is_some(), s.log.is_some(), s.go, s.check].iter().filter(|x| **x).count();
    for (name, steps) in [("open", &c.open), ("car", &c.car)] {
        if steps.len() > 20 {
            return Err(format!("{name}: up to 20 steps"));
        }
        for (i, s) in steps.iter().enumerate() {
            let at = format!("{name} step {}", i + 1);
            if kinds(s) != 1 {
                return Err(format!("{at}: give one of key, wait, log, goto, check"));
            }
            if let Some(k) = &s.key {
                evoinput::key_code(k).ok_or(format!("{at}: unknown key \"{k}\" (keys: {})", evoinput::KEY_NAMES))?;
            }
            if s.times.is_some_and(|t| !(1..=100).contains(&t)) || (s.times.is_some() && s.key.is_none()) {
                return Err(format!("{at}: times is 1-100, on a key"));
            }
            if [&s.wait, &s.log].into_iter().flatten().any(|t| t.trim().is_empty()) {
                return Err(format!("{at}: empty text"));
            }
            if s.delay_ms > 30_000 || s.timeout_ms.is_some_and(|t| t > 60_000) {
                return Err(format!("{at}: delay up to 30 s, timeout up to 60 s"));
            }
            if name == "open" && (s.go || s.check) {
                return Err(format!("{at}: goto and check belong in the car steps"));
            }
        }
    }
    if c.car.iter().filter(|s| s.go).count() != 1 {
        return Err("car: exactly one goto step".into());
    }
    let goto = c.car.iter().position(|s| s.go).unwrap_or(0);
    let check = c.car.iter().position(|s| s.check);
    let last_key = c.car.iter().rposition(|s| s.key.is_some()).unwrap_or(0);
    if c.car.iter().filter(|s| s.check).count() > 1 || check.is_some_and(|k| k < goto || k > last_key) {
        return Err("car: one check step at most, after goto and before the last key".into());
    }
    if last_key < goto {
        return Err("car: a key must follow goto".into());
    }
    if c.settle_ms > 30_000 || c.press_ms > 5_000 || c.between_ms > 60_000 || !(10..=600).contains(&c.car_timeout_s) || !(10..=14_400).contains(&c.timeout_s) {
        return Err("settle up to 30 s, press up to 5 s, between up to 60 s, car timeout 10-600 s, timeout 10-14400 s".into());
    }
    if !(1..=100).contains(&c.columns) {
        return Err("columns: 1-100".into());
    }
    if c.order.iter().collect::<HashSet<_>>().len() != c.order.len() {
        return Err("order: a car is listed twice".into());
    }
    Ok(())
}

/// What laptrace keeps between runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// Car id -> GUID, checked against EVO's saves when it was picked.
    pub cars: BTreeMap<String, String>,
    /// Place in EVO's list -> car id, as EVO opened it.
    pub places: BTreeMap<usize, String>,
}

fn read_json<T: Default + serde::de::DeserializeOwned>(db: &Path, key: &str) -> T {
    crate::store::open(db).ok().and_then(|c| crate::store::setting(&c, key)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write_json<T: Serialize>(db: &Path, key: &str, v: &T) -> Result<(), String> {
    let json = serde_json::to_string(v).map_err(|e| e.to_string())?;
    crate::store::open(db).and_then(|c| crate::store::set_setting(&c, key, &json)).map_err(|e| e.to_string())
}

pub fn load(db: &Path) -> Config {
    read_json(db, CONFIG_KEY)
}

/// Cars earlier runs registered, for the launcher (EVO's logs can go away).
pub fn saved(db: &Path) -> BTreeMap<String, Guid> {
    guids(&read_json::<Saved>(db, STATE_KEY))
}

fn guids(s: &Saved) -> BTreeMap<String, Guid> {
    s.cars.iter().filter_map(|(id, g)| Some((id.clone(), evolaunch::parse_guid(g)?))).collect()
}

// ------------------------------------------------------------------ cars

/// The cars EVO has given a GUID: logs over saved, and only GUIDs guid_map lists.
pub fn registered(saved: &BTreeMap<String, Guid>, logs: &[String], guid_map: &[u8]) -> BTreeMap<String, Guid> {
    let known = evolaunch::known_guids(guid_map);
    let mut out = saved.clone();
    out.extend(evolaunch::log_cars(logs));
    out.retain(|_, g| known.is_empty() || known.contains(g));
    out
}

fn read_logs(dir: &Path) -> Vec<String> {
    let mut v: Vec<(String, String)> = std::fs::read_dir(dir)
        .map(|r| r.flatten().filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), String::from_utf8_lossy(&std::fs::read(e.path()).ok()?).into_owned()))).collect())
        .unwrap_or_default();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

/// EVO's car list, as laptrace expects it: what EVO showed first, then the
/// configured order, then brand and name.
pub fn list_order(rows: &[CarRow], order: &[String], places: &BTreeMap<usize, String>) -> Vec<CarRow> {
    let by_id: BTreeMap<&str, &CarRow> = rows.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut rest: Vec<&CarRow> = rows.iter().collect();
    rest.sort_by_key(|r| {
        let at = order.iter().position(|o| *o == r.id).unwrap_or(usize::MAX);
        (at, r.brand.to_lowercase(), r.name.to_lowercase())
    });
    let fixed: BTreeMap<usize, &CarRow> = places.iter().filter(|(p, _)| **p < rows.len()).filter_map(|(p, id)| Some((*p, *by_id.get(id.as_str())?))).collect();
    let taken: BTreeSet<&str> = fixed.values().map(|r| r.id.as_str()).collect();
    let mut rest = rest.into_iter().filter(|r| !taken.contains(r.id.as_str()));
    (0..rows.len()).filter_map(|i| fixed.get(&i).copied().or_else(|| rest.next())).cloned().collect()
}

/// The arrow keys from one place in the list to another: rows first, then along the row.
pub fn moves(columns: usize, from: usize, to: usize) -> Vec<(&'static str, usize)> {
    let c = columns.max(1);
    let mut out = Vec::new();
    let mut go = |a: usize, b: usize, less: &'static str, more: &'static str| {
        if a != b {
            out.push((if b > a { more } else { less }, a.abs_diff(b)));
        }
    };
    go(from / c, to / c, "up", "down");
    go(from % c, to % c, "left", "right");
    out
}

fn start_place(cfg: &Config, list: &[CarRow], current: Option<&str>) -> Result<usize, String> {
    match cfg.from {
        From::First => Ok(0),
        From::Current => current
            .and_then(|id| list.iter().position(|r| r.id == id))
            .ok_or("\"from\": \"current\" needs the car EVO has now, and laptrace does not know it.".into()),
    }
}

/// The key sequence as text, nothing sent.
pub fn dry_run(cfg: &Config, list: &[CarRow], todo: &[String], mut current: Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    let one = |s: &Step, car: Option<(&CarRow, usize, usize)>| {
        let what = if let Some(k) = &s.key {
            format!("press {k}{}", s.times.filter(|t| *t > 1).map_or(String::new(), |t| format!(" x{t}")))
        } else if let Some(p) = &s.wait {
            format!("wait for page {p}")
        } else if let Some(t) = &s.log {
            format!("wait for \"{t}\" in EVO's log")
        } else if let (true, Some((_, from, to))) = (s.go, car) {
            let m = moves(cfg.columns, from, to);
            if m.is_empty() { "no arrows".into() } else { m.iter().map(|(k, n)| format!("press {k} x{n}")).collect::<Vec<_>>().join(", ") }
        } else if let (true, Some((c, ..))) = (s.check, car) {
            format!("check EVO opened {}", c.name)
        } else {
            String::new()
        };
        let pause = if s.delay_ms > 0 { format!("{:.1} s, ", s.delay_ms as f64 / 1000.0) } else { String::new() };
        let note = if s.note.is_empty() { String::new() } else { format!("  ({})", s.note) };
        format!("  {pause}{what}{note}")
    };
    out.push(format!("On EVO's main menu, after {:.1} s:", cfg.settle_ms.max(MIN_SETTLE_MS) as f64 / 1000.0));
    out.extend(cfg.open.iter().map(|s| one(s, None)));
    for (i, id) in todo.iter().enumerate() {
        let Some(to) = list.iter().position(|r| r.id == *id) else { continue };
        let from = match start_place(cfg, list, current.as_deref()) {
            Ok(f) => f,
            Err(e) => {
                out.push(format!("Stop: {e}"));
                return out;
            }
        };
        out.push(format!("{}/{}  {} (place {})", i + 1, todo.len(), list[to].name, to + 1));
        out.extend(cfg.car.iter().map(|s| one(s, Some((&list[to], from, to)))));
        out.push("  check the save: new GUID in the log, guid_map and garage".into());
        current = Some(id.clone());
    }
    out
}

/// `Selected Audi R8 LMS GT3 Evo II preset_r8gt3_mech_1 ...` -> the car's name.
pub fn opened_car(line: &str) -> Option<&str> {
    let rest = &line[line.find("[gameface] [info] Selected ")? + "[gameface] [info] Selected ".len()..];
    rest.find(" preset_").map(|i| rest[..i].trim())
}

// ------------------------------------------------------------------ the run

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Done {
    pub id: String,
    pub name: String,
    pub guid: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub started_ms: u64,
    /// Cars this run is to do.
    pub total: usize,
    pub done: Vec<Done>,
    /// The car being picked now (or the one it stopped on).
    pub car: Option<String>,
    pub car_name: Option<String>,
    pub doing: String,
    pub keys_sent: usize,
    pub stopped: Option<String>,
    pub finished: bool,
    pub log: Option<String>,
    pub notes: Vec<String>,
}

/// The desktop (crate::evoauto) plus what this run reads and keeps.
pub trait Env: evoauto::Env {
    fn garage(&mut self) -> Option<Vec<u8>>;
    fn guid_map(&mut self) -> Option<Vec<u8>>;
    /// Keep a registered car / a place learnt. Err stops the run.
    fn keep(&mut self, s: &Saved) -> Result<(), String>;
    fn show(&mut self, p: &Progress);
}

pub struct Job {
    pub cfg: Config,
    pub list: Vec<CarRow>,
    pub todo: Vec<String>,
    pub registered: BTreeMap<String, Guid>,
    pub saved: Saved,
}

struct Runner<'a, 'e> {
    env: &'a mut (dyn Env + 'e),
    job: &'a mut Job,
    st: LogState,
    p: Progress,
    /// EVO's log lines since the last key.
    recent: Vec<String>,
    /// `Set new car` since this car began.
    set_car: Option<(String, String)>,
    want: Option<String>,
    run_end: u64,
    car_end: u64,
}

impl Runner<'_, '_> {
    fn pull(&mut self) {
        for l in self.env.lines() {
            if let Some(e) = evoauto::parse_line(&l) {
                if let evoauto::Ev::Car(g, id) = &e {
                    self.set_car = Some((g.clone(), id.clone()));
                }
                self.st.apply(e);
            }
            self.recent.push(l);
        }
        if self.p.log.is_none() {
            self.p.log = self.env.log_name();
        }
    }

    fn say(&mut self, doing: String) {
        self.p.doing = doing;
        self.env.show(&self.p);
    }

    fn name(&self, id: &str) -> String {
        self.job.list.iter().find(|r| r.id == id).map_or(id.to_string(), |r| r.name.clone())
    }

    /// Why the run must stop now.
    fn guard(&mut self) -> Result<(), String> {
        if self.env.cancelled() {
            return Err("Stopped by hand.".into());
        }
        if let Some(t) = self.env.touched() {
            return Err(format!("You touched {t}."));
        }
        if self.st.session {
            return Err("EVO is starting a session.".into());
        }
        if self.env.live() {
            return Err("laptrace sees a live session.".into());
        }
        if let (Some((_, got)), Some(want)) = (&self.set_car, &self.want) {
            if got != want {
                return Err(format!("EVO picked {}, not {}.", self.name(got), self.name(want)));
            }
        }
        let now = self.env.now_ms();
        if now > self.run_end {
            return Err(format!("The run took longer than {} min.", self.job.cfg.timeout_s / 60));
        }
        if now > self.car_end {
            return Err(format!("This car took longer than {} s.", self.job.cfg.car_timeout_s));
        }
        Ok(())
    }

    fn pause(&mut self, ms: u64) -> Result<(), String> {
        let end = self.env.now_ms() + ms;
        loop {
            self.pull();
            self.guard()?;
            let now = self.env.now_ms();
            if now >= end {
                return Ok(());
            }
            self.env.sleep_ms(TICK_MS.min(end - now));
        }
    }

    /// Wait until `done` gives something, with the guard on every tick.
    fn wait<T>(&mut self, ms: u64, mut done: impl FnMut(&mut Self) -> Option<T>) -> Result<Option<T>, String> {
        let end = self.env.now_ms() + ms;
        loop {
            self.pull();
            self.guard()?;
            if let Some(x) = done(self) {
                return Ok(Some(x));
            }
            if self.env.now_ms() >= end {
                return Ok(None);
            }
            self.env.sleep_ms(TICK_MS);
        }
    }

    fn press(&mut self, key: &str, times: usize) -> Result<(), String> {
        let code = evoinput::key_code(key).ok_or(format!("unknown key {key}"))?;
        for i in 0..times {
            if i > 0 {
                self.pause(self.job.cfg.press_ms)?;
            }
            match self.env.active() {
                Ok(Some(w)) if evoinput::is_evo(&w) => {}
                Ok(Some(w)) => return Err(format!("EVO is not the active window ({}).", w.label())),
                Ok(None) => return Err("No window is active.".into()),
                Err(e) => return Err(format!("Cannot ask KWin for the active window: {e}")),
            }
            // the KWin check takes a moment: look again right before the key
            self.pull();
            self.guard()?;
            self.recent.clear();
            self.env.key(code)?;
            self.p.keys_sent += 1;
        }
        Ok(())
    }

    fn step(&mut self, s: &Step, car: Option<(&CarRow, usize, usize)>) -> Result<(), String> {
        let what = if s.note.is_empty() { s.key.clone().map_or("waiting".into(), |k| format!("press {k}")) } else { s.note.clone() };
        self.say(what);
        self.pause(s.delay_ms)?;
        let ms = s.timeout_ms.unwrap_or(STEP_TIMEOUT_MS);
        if let Some(k) = &s.key {
            self.press(k, s.times.unwrap_or(1) as usize)?;
        } else if let Some(page) = &s.wait {
            if self.wait(ms, |r| r.st.on_page(page).then_some(()))?.is_none() {
                return Err(format!("EVO did not open {page} within {} s (it is on {}): the steps need tuning.", ms / 1000, self.st.page_label()));
            }
        } else if let Some(t) = &s.log {
            if self.wait(ms, |r| r.recent.iter().any(|l| l.contains(t.as_str())).then_some(()))?.is_none() {
                return Err(format!("\"{t}\" did not show in EVO's log within {} s: the steps need tuning.", ms / 1000));
            }
        } else if let (true, Some((_, from, to))) = (s.go, car) {
            for (k, n) in moves(self.job.cfg.columns, from, to) {
                self.press(k, n)?;
            }
        } else if let (true, Some((c, _, to))) = (s.check, car) {
            let got = self.wait(ms, |r| r.recent.iter().rev().find_map(|l| opened_car(l).map(str::to_string)))?;
            let Some(got) = got else {
                return Err(format!("EVO did not open a car within {} s: the steps need tuning.", ms / 1000));
            };
            if got != c.name {
                let learnt = self.learn(to, &got);
                return Err(format!("Place {} in EVO's list is {got}, not {}. Nothing was picked.{learnt}", to + 1, c.name));
            }
            self.keep_place(to, c.id.clone())?;
        }
        Ok(())
    }

    fn keep_place(&mut self, at: usize, id: String) -> Result<(), String> {
        self.job.saved.places.insert(at, id);
        self.env.keep(&self.job.saved)
    }

    /// EVO opened another car than expected at this place: remember it for the next run.
    fn learn(&mut self, at: usize, name: &str) -> String {
        let Some(id) = self.job.list.iter().find(|r| r.name == name).map(|r| r.id.clone()) else {
            return " laptrace does not know that car.".into();
        };
        if let Some((p, _)) = self.job.saved.places.iter().find(|(p, i)| **i == id && **p != at) {
            let p = p + 1;
            self.job.saved.places.clear();
            let _ = self.env.keep(&self.job.saved);
            return format!(" It also opened for place {p}, so the arrow steps or columns are wrong; the places learnt so far are forgotten.");
        }
        match self.keep_place(at, id) {
            Ok(()) => " Remembered: press Start again to go on with the corrected order.".into(),
            Err(e) => format!(" ({e})"),
        }
    }

    fn one_car(&mut self, id: &str) -> Result<(), String> {
        let list = self.job.list.clone();
        let cfg = self.job.cfg.clone();
        let to = list.iter().position(|r| r.id == id).ok_or(format!("{id} is not in the car list."))?;
        let row = &list[to];
        self.p.car = Some(id.to_string());
        self.p.car_name = Some(row.name.clone());
        self.car_end = self.env.now_ms() + cfg.car_timeout_s * 1000;
        // which car EVO has now, for lists that open on it
        let current = self.env.garage().as_deref().and_then(evolaunch::selected_car).and_then(|g| self.job.registered.iter().find(|(_, x)| **x == g).map(|(i, _)| i.clone()));
        let from = start_place(&cfg, &list, current.as_deref())?;
        self.set_car = None;
        self.want = Some(id.to_string());
        self.recent.clear();
        for s in &cfg.car {
            self.step(s, Some((row, from, to)))?;
        }

        self.say("Checking EVO's saves".into());
        let left = self.car_end.saturating_sub(self.env.now_ms());
        let Some((g, _)) = self.wait(left, |r| r.set_car.clone())? else {
            return Err(format!("EVO did not pick a car within {} s: the steps need tuning.", cfg.car_timeout_s));
        };
        let guid = evolaunch::parse_guid(&g).ok_or(format!("EVO's GUID {g} is not readable."))?;
        if let Some((other, _)) = self.job.registered.iter().find(|(i, x)| **x == guid && *i != id) {
            return Err(format!("EVO gave {} the GUID of {}.", row.name, self.name(other)));
        }
        let mut seen = (false, false);
        let ok = self.wait(SAVE_WAIT_MS, |r| {
            let garage = r.env.garage().as_deref().and_then(evolaunch::selected_car) == Some(guid);
            let known = r.env.guid_map().is_some_and(|m| evolaunch::known_guids(&m).contains(&guid));
            seen = (garage, known);
            (garage && known).then_some(())
        })?;
        if ok.is_none() {
            let file = if seen.0 { "guid_map" } else { "garage save" };
            return Err(format!("EVO's log says it picked {}, but its {file} does not have that GUID.", row.name));
        }

        let text = evolaunch::fmt_guid(guid);
        self.job.registered.insert(id.to_string(), guid);
        self.job.saved.cars.insert(id.to_string(), text.clone());
        let kept = self.job.saved.clone();
        self.env.keep(&kept).map_err(|e| format!("Cannot save the car in laptrace: {e}"))?;
        self.p.done.push(Done { id: id.into(), name: row.name.clone(), guid: text.clone() });
        eprintln!("evo: registered {id} {text}");
        self.want = None;

        self.say("Waiting for the car to load".into());
        let tag = format!("[{text}]");
        // `recent` starts at the key that picked the car, so the line is in it
        if self.wait(STEP_TIMEOUT_MS * 2, |r| r.recent.iter().any(|l| l.contains(&tag) && l.contains("Load Completed")).then_some(()))?.is_none() {
            return Err(format!("{} is registered, but EVO did not finish loading it.", row.name));
        }
        self.pause(cfg.between_ms)
    }

    fn all(&mut self) -> Result<(), String> {
        let settle = self.job.cfg.settle_ms.max(MIN_SETTLE_MS);
        self.say(format!("Waiting {:.1} s for the menu to settle", settle as f64 / 1000.0));
        self.pause(settle)?;
        if !self.st.at_menu() {
            return Err(format!("EVO left its main menu ({}).", self.st.page_label()));
        }
        for s in self.job.cfg.open.clone() {
            self.step(&s, None)?;
        }
        for id in self.job.todo.clone() {
            self.one_car(&id)?;
        }
        Ok(())
    }
}

/// The whole run. `grace_ms`: time to switch to EVO before the first key.
pub fn run(env: &mut dyn Env, job: &mut Job, grace_ms: u64) -> Progress {
    let t0 = env.now_ms();
    let end = t0 + grace_ms + job.cfg.timeout_s * 1000;
    let p = Progress { started_ms: t0, total: job.todo.len(), ..Progress::default() };
    let car_end = t0 + grace_ms + job.cfg.car_timeout_s * 1000;
    let mut r = Runner { env, job, st: LogState::default(), p, recent: Vec::new(), set_car: None, want: None, run_end: end, car_end };
    let res = (|| {
        r.pull();
        if !r.st.at_menu() {
            return Err(format!("EVO is not on its main menu (it is on {}).", r.st.page_label()));
        }
        // earlier sessions in this log do not count
        r.st.session = false;
        r.recent.clear();
        r.say(format!("Switch to EVO now: keys in {} s", grace_ms / 1000));
        let until = r.env.now_ms() + grace_ms;
        while r.env.now_ms() < until {
            if r.env.cancelled() {
                return Err("Stopped by hand.".into());
            }
            r.env.sleep_ms(TICK_MS);
        }
        let keys = r.job.cfg.open.iter().chain(&r.job.cfg.car).filter_map(|s| s.key.as_deref()).chain(ARROWS);
        let codes: BTreeSet<u16> = keys.filter_map(evoinput::key_code).collect();
        let notes = r.env.arm(&codes.into_iter().collect::<Vec<_>>())?;
        r.p.notes.extend(notes);
        r.all()
    })();
    r.env.disarm();
    match res {
        Ok(()) => {
            r.p.car = None;
            r.p.car_name = None;
            r.p.doing = "Done".into();
        }
        Err(e) => {
            eprintln!("evo: register run stopped: {e}");
            r.p.stopped = Some(e);
        }
    }
    r.p.finished = true;
    r.env.show(&r.p);
    r.p
}

// ------------------------------------------------------------------ the real desktop

struct Real {
    desk: evoauto::RealEnv,
    dirs: Dirs,
    db: std::path::PathBuf,
    run: Arc<RunState>,
}

impl evoauto::Env for Real {
    fn now_ms(&self) -> u64 {
        self.desk.now_ms()
    }
    fn sleep_ms(&mut self, ms: u64) {
        self.desk.sleep_ms(ms);
    }
    fn lines(&mut self) -> Vec<String> {
        self.desk.lines()
    }
    fn log_name(&self) -> Option<String> {
        self.desk.log_name()
    }
    fn arm(&mut self, keys: &[u16]) -> Result<Vec<String>, String> {
        self.desk.arm(keys)
    }
    fn disarm(&mut self) {
        self.desk.disarm();
    }
    fn touched(&mut self) -> Option<String> {
        self.desk.touched()
    }
    fn active(&mut self) -> Result<Option<evoinput::Window>, String> {
        self.desk.active()
    }
    fn live(&self) -> bool {
        self.desk.live()
    }
    fn key(&mut self, code: u16) -> Result<(), String> {
        self.desk.key(code)
    }
    fn cancelled(&self) -> bool {
        self.run.cancel.load(Ordering::Relaxed)
    }
    fn report(&mut self, _: &evoauto::Progress) {}
}

impl Env for Real {
    fn garage(&mut self) -> Option<Vec<u8>> {
        std::fs::read(self.dirs.saved.join(evolaunch::garage_rel(&self.dirs.saved)?)).ok()
    }
    fn guid_map(&mut self) -> Option<Vec<u8>> {
        std::fs::read(self.dirs.saved.join(evolaunch::GUID_MAP)).ok()
    }
    fn keep(&mut self, s: &Saved) -> Result<(), String> {
        write_json(&self.db, STATE_KEY, s)
    }
    fn show(&mut self, p: &Progress) {
        *self.run.progress.lock().unwrap() = p.clone();
    }
}

struct RunState {
    progress: Mutex<Progress>,
    cancel: AtomicBool,
}

static RUN: Mutex<Option<Arc<RunState>>> = Mutex::new(None);

/// A run is going.
pub fn busy() -> bool {
    RUN.lock().unwrap().as_ref().is_some_and(|r| !r.progress.lock().unwrap().finished)
}

/// Everything a run or a dry run starts from, read from EVO's files (read-only).
fn job(db: &Path) -> Job {
    let dirs = Dirs::new(db);
    let saved: Saved = read_json(db, STATE_KEY);
    let cfg = load(db);
    let rows = crate::evocontent::load(db).cars;
    let map = std::fs::read(dirs.saved.join(evolaunch::GUID_MAP)).unwrap_or_default();
    let registered = registered(&guids(&saved), &read_logs(&dirs.saved.join("Logs")), &map);
    let list = list_order(&rows, &cfg.order, &saved.places);
    let todo = list.iter().filter(|r| !registered.contains_key(&r.id)).map(|r| r.id.clone()).collect();
    Job { cfg, list, todo, registered, saved }
}

fn start(app: &crate::Shared, limit: Option<usize>) -> Result<(), String> {
    let db = app.db_path.clone();
    let dirs = Dirs::new(&db);
    evoauto::test_check(&dirs.saved)?;
    if evoauto::live_session(app) {
        return Err("laptrace sees a live session.".into());
    }
    if evoauto::sending() {
        return Err("Auto-start is running. Stop it first.".into());
    }
    let garage = evolaunch::garage_rel(&dirs.saved).and_then(|r| std::fs::read(dirs.saved.join(r)).ok());
    if garage.as_deref().and_then(evolaunch::selected_car).is_none() {
        return Err("No single EVO profile with a readable garage save, so a pick cannot be checked.".into());
    }
    let mut j = job(&db);
    validate(&j.cfg)?;
    if let Some(n) = limit {
        j.todo.truncate(n.max(1));
    }
    if j.list.is_empty() {
        return Err("No car list: EVO's content tables could not be read.".into());
    }
    if j.todo.is_empty() {
        return Err("Every car is registered.".into());
    }
    let mut g = RUN.lock().unwrap();
    if g.as_ref().is_some_and(|r| !r.progress.lock().unwrap().finished) {
        return Err("The run is already going.".into());
    }
    let first = Progress { started_ms: evolaunch::now_ms(), total: j.todo.len(), doing: "Reading EVO's log".into(), ..Progress::default() };
    let run_state = Arc::new(RunState { progress: Mutex::new(first), cancel: AtomicBool::new(false) });
    *g = Some(run_state.clone());
    drop(g);
    let app = app.clone();
    std::thread::Builder::new()
        .name("evo-register".into())
        .spawn(move || {
            // the desktop's own progress is not shown; Stop goes through `cancelled`
            let desk_state = Arc::new(evoauto::RunState { progress: Mutex::new(evoauto::Progress::new(0, true, true, 0)), cancel: AtomicBool::new(false) });
            let desk = evoauto::RealEnv::new(app, dirs.saved.join("Logs"), 0, desk_state);
            let mut env = Real { desk, dirs, db, run: run_state.clone() };
            let p = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut env, &mut j, evoauto::TEST_GRACE_MS)));
            // a panic must not leave the page saying it still runs
            if p.is_err() {
                let mut g = run_state.progress.lock().unwrap_or_else(|e| e.into_inner());
                g.stopped = Some("The run failed (see the server log).".into());
                g.finished = true;
            }
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ http

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/evo/register", get(get_http).put(put_http))
        .route("/api/evo/register/dry", get(dry_http))
        .route("/api/evo/register/start", post(start_http))
        .route("/api/evo/register/stop", post(stop_http))
}

#[derive(Serialize)]
struct CarView {
    id: String,
    name: String,
    registered: bool,
}

#[derive(Serialize)]
struct View {
    config: Config,
    defaults: Config,
    keys: &'static str,
    /// In the order laptrace expects in EVO's list.
    cars: Vec<CarView>,
    /// Places in EVO's list checked so far.
    places: usize,
    progress: Option<Progress>,
}

fn view(db: &Path) -> View {
    let progress = RUN.lock().unwrap().as_ref().map(|r| r.progress.lock().unwrap().clone());
    let j = job(db);
    View {
        cars: j.list.iter().map(|r| CarView { id: r.id.clone(), name: r.name.clone(), registered: j.registered.contains_key(&r.id) }).collect(),
        places: j.saved.places.len(),
        config: j.cfg,
        defaults: Config::default(),
        keys: evoinput::KEY_NAMES,
        progress,
    }
}

type Fail = (StatusCode, String);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, Fail> + Send + 'static) -> Result<Json<T>, Fail> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map(Json)
}

async fn get_http(State(app): State<crate::Shared>, axum::extract::Query(q): axum::extract::Query<BTreeMap<String, String>>) -> Result<Json<serde_json::Value>, Fail> {
    let db = app.db_path.clone();
    // the page polls progress alone: the full view reads every EVO log
    if q.contains_key("progress") {
        let p = RUN.lock().unwrap().as_ref().map(|r| r.progress.lock().unwrap().clone());
        return Ok(Json(serde_json::json!({ "progress": p })));
    }
    blocking(move || serde_json::to_value(view(&db)).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))).await
}

/// Does this change which car a place in the list is?
fn moves_places(a: &Config, b: &Config) -> bool {
    (&a.columns, &a.from, &a.open, &a.car, &a.order) != (&b.columns, &b.from, &b.open, &b.car, &b.order)
}

async fn put_http(State(app): State<crate::Shared>, Json(cfg): Json<Config>) -> Result<Json<View>, Fail> {
    validate(&cfg).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if busy() {
        return Err((StatusCode::CONFLICT, "The run is going. Stop it first.".into()));
    }
    let db = app.db_path.clone();
    blocking(move || {
        let fail = |e| (StatusCode::INTERNAL_SERVER_ERROR, e);
        if moves_places(&load(&db), &cfg) {
            let mut s: Saved = read_json(&db, STATE_KEY);
            s.places.clear();
            write_json(&db, STATE_KEY, &s).map_err(fail)?;
        }
        write_json(&db, CONFIG_KEY, &cfg).map_err(fail)?;
        Ok(view(&db))
    })
    .await
}

async fn dry_http(State(app): State<crate::Shared>) -> Result<String, Fail> {
    let db = app.db_path.clone();
    let lines = tokio::task::spawn_blocking(move || {
        let j = job(&db);
        let saved = Dirs::new(&db).saved;
        let current = evolaunch::garage_rel(&saved)
            .and_then(|r| std::fs::read(saved.join(r)).ok())
            .as_deref()
            .and_then(evolaunch::selected_car)
            .and_then(|g| j.registered.iter().find(|(_, x)| **x == g).map(|(i, _)| i.clone()));
        dry_run(&j.cfg, &j.list, &j.todo, current)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(lines.join("\n"))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct StartBody {
    /// Only this many cars (1 to try the steps).
    limit: Option<usize>,
}

async fn start_http(State(app): State<crate::Shared>, Json(b): Json<StartBody>) -> Result<Json<View>, Fail> {
    blocking(move || {
        start(&app, b.limit).map_err(|e| (StatusCode::CONFLICT, e))?;
        Ok(view(&app.db_path))
    })
    .await
}

async fn stop_http() -> StatusCode {
    if let Some(r) = RUN.lock().unwrap().as_ref() {
        r.cancel.store(true, Ordering::Relaxed);
    }
    StatusCode::NO_CONTENT
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evoinput::Window;

    /// the game PC's own files, 2026-11-30: the garage after the MX-5 pick, guid_map, the
    /// log of that pick by hand, and the log of the launch before it.
    const GARAGE_BMW: &[u8] = include_bytes!("../testdata/evo/garage.drivergarage");
    const GARAGE_MX5: &[u8] = include_bytes!("../testdata/evo/garage-mx5.drivergarage");
    const MAP: &[u8] = include_bytes!("../testdata/evo/guid_map.carhashguid");
    const PICK: &[u8] = include_bytes!("../testdata/evo/log-carpick.txt");
    const LOG: &[u8] = include_bytes!("../testdata/evo/log-261130-200715.txt");
    const CARS: &[u8] = include_bytes!("../testdata/evo/cars.table");

    const MENU: &str = "[2026-11-30 20:07:46.217] [gameface] [info] UIGameModeEvent [object Object] goto menu.html,main/main ";
    const SP: &str = "[2026-11-30 20:07:59.561] [gameface] [info] Loading page singleplayer.html singleplayer/main transition:  true ";
    const REQUEST: &str = "[2026-11-30 20:08:58.550] [dataUtils] [info] Request session start";

    fn rows() -> Vec<CarRow> {
        crate::evocontent::cars(CARS)
    }

    fn texts() -> Vec<String> {
        [LOG, PICK].iter().map(|b| String::from_utf8_lossy(b).into_owned()).collect()
    }

    // ---------------------------------------------------------- what is registered

    #[test]
    fn unregistered_cars_from_the_real_files() {
        let logs = texts();
        let reg = registered(&BTreeMap::new(), &logs, MAP);
        // the log names two cars, and guid_map has both
        assert_eq!(reg.keys().map(String::as_str).collect::<Vec<_>>(), ["ks_ferrari_296_gt3", "ks_mazda_mx5_nd_cup"]);
        // the garage save after the pick selects the same GUID the log gave the MX-5
        assert_eq!(evolaunch::selected_car(GARAGE_MX5), Some(reg["ks_mazda_mx5_nd_cup"]));
        assert_ne!(evolaunch::selected_car(GARAGE_BMW), Some(reg["ks_mazda_mx5_nd_cup"]));
        let list = list_order(&rows(), &[], &BTreeMap::new());
        assert_eq!(list.len(), 71);
        assert_eq!(list.iter().filter(|r| !reg.contains_key(&r.id)).count(), 69);
    }

    #[test]
    fn a_saved_car_counts_without_logs_unless_guid_map_lost_it() {
        let mx5 = evolaunch::selected_car(GARAGE_MX5).unwrap();
        let saved = BTreeMap::from([("ks_mazda_mx5_nd_cup".to_string(), mx5), ("ks_abarth_695_biposto".to_string(), (1, 2))]);
        let reg = registered(&saved, &[], MAP);
        assert_eq!(reg.len(), 1, "the GUID (1, 2) is not in guid_map");
        assert!(reg.contains_key("ks_mazda_mx5_nd_cup"));
    }

    #[test]
    fn reads_the_real_car_pick() {
        let text = String::from_utf8_lossy(PICK);
        let opened: Vec<&str> = text.lines().filter_map(opened_car).collect();
        assert_eq!(opened, ["Ferrari 296 GT3", "Mazda MX-5 ND Cup", "Mazda MX-5 ND Cup", "Mazda MX-5 ND Cup"]);
        assert!(text.contains("getAllCars"), "the default steps wait for this");
        let names: Vec<String> = rows().into_iter().map(|r| r.name).collect();
        assert!(opened.iter().all(|o| names.iter().any(|n| n == o)), "the log's names are the table's");
        assert_eq!(names.iter().collect::<HashSet<_>>().len(), 71, "names are unique");
        let g = evolaunch::fmt_guid(evolaunch::selected_car(GARAGE_MX5).unwrap());
        assert!(text.lines().any(|l| l.contains(&format!("[{g}]")) && l.contains("Load Completed")));
        assert_eq!(opened_car("[..] [gameface] [info] Selected session Race true false"), None);
        assert_eq!(opened_car("[..] [gameface] [info] Selected Kyalami GP 20 "), None);
    }

    // ---------------------------------------------------------- order and moves

    #[test]
    fn list_order_takes_places_then_order_then_names() {
        let ids = |v: &[CarRow]| v.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        let l = ids(&list_order(&rows(), &[], &BTreeMap::new()));
        assert_eq!(l[0], "ks_abarth_695_biposto");
        // Datsun is a Nissan in EVO's table: after the Mini, before the Peugeot
        let at = |x: &str| l.iter().position(|i| i == x).unwrap();
        assert!(at("ks_datsun_240z_fairlady") > at("ks_mini_jcs_1990") && at("ks_datsun_240z_fairlady") < at("ks_peugeot_205_t16"));
        let l = ids(&list_order(&rows(), &["ks_toyota_gr86".into()], &BTreeMap::from([(1, "ks_porsche_935".into()), (900, "ks_ferrari_f2004".into())])));
        assert_eq!(&l[..3], ["ks_toyota_gr86", "ks_porsche_935", "ks_abarth_695_biposto"]);
        assert_eq!(l.iter().collect::<HashSet<_>>().len(), 71);
    }

    #[test]
    fn arrows() {
        assert_eq!(moves(5, 0, 0), vec![]);
        assert_eq!(moves(5, 0, 13), vec![("down", 2), ("right", 3)]);
        assert_eq!(moves(5, 13, 1), vec![("up", 2), ("left", 2)]);
        assert_eq!(moves(1, 4, 9), vec![("down", 5)]);
        assert_eq!(moves(100, 4, 9), vec![("right", 5)]);
    }

    #[test]
    fn settings() {
        assert_eq!(validate(&Config::default()), Ok(()));
        let j = serde_json::to_string(&Config::default()).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&j).unwrap(), Config::default());
        assert!(serde_json::from_str::<Config>(r#"{"car":[{"kye":"enter"}]}"#).is_err(), "a typo is not a step that does nothing");
        let with = |f: &dyn Fn(&mut Config)| {
            let mut c = Config::default();
            f(&mut c);
            validate(&c)
        };
        assert!(with(&|c| c.car[0].key = Some("drive".into())).unwrap_err().contains("unknown key"));
        assert!(with(&|c| c.car[0].check = true).is_err(), "two kinds in one step");
        assert!(with(&|c| c.car.retain(|s| !s.go)).unwrap_err().contains("goto"));
        assert!(with(&|c| c.car.swap(4, 5)).unwrap_err().contains("check"), "the check must come before the last key");
        assert_eq!(with(&|c| c.car.retain(|s| !s.check)), Ok(()), "the save is still checked");
        assert!(with(&|c| c.open.push(Step { go: true, ..Step::default() })).is_err());
        assert!(with(&|c| c.columns = 0).is_err());
        assert!(with(&|c| c.order = vec!["a".into(), "a".into()]).is_err());
        assert!(moves_places(&Config::default(), &Config { columns: 4, ..Config::default() }));
        assert!(!moves_places(&Config::default(), &Config { tuned: true, between_ms: 1, ..Config::default() }));
    }

    #[test]
    fn dry_run_prints_the_sequence() {
        let list = list_order(&rows(), &[], &BTreeMap::new());
        let todo = vec![list[0].id.clone(), list[13].id.clone()];
        let out = dry_run(&Config::default(), &list, &todo, None);
        assert_eq!(
            out,
            [
                "On EVO's main menu, after 3.0 s:",
                "  press enter  (Drive)",
                "  wait for page singleplayer.html  (Drive's page opens)",
                "1/2  Abarth 695 Biposto (place 1)",
                "  2.5 s, press enter  (Car tile)",
                "  wait for \"getAllCars\" in EVO's log  (Car list opens)",
                "  1.5 s, no arrows  (Go to the car)",
                "  0.5 s, press enter  (Open the car)",
                "  check EVO opened Abarth 695 Biposto  (The right car?)",
                "  1.5 s, press enter  (Pick it)",
                "  check the save: new GUID in the log, guid_map and garage",
                "2/2  Audi Sport quattro (place 14)",
                "  2.5 s, press enter  (Car tile)",
                "  wait for \"getAllCars\" in EVO's log  (Car list opens)",
                "  1.5 s, press down x2, press right x3  (Go to the car)",
                "  0.5 s, press enter  (Open the car)",
                "  check EVO opened Audi Sport quattro  (The right car?)",
                "  1.5 s, press enter  (Pick it)",
                "  check the save: new GUID in the log, guid_map and garage",
            ]
        );
        let cur = Config { from: From::Current, ..Config::default() };
        let out = dry_run(&cur, &list, &todo, Some(list[13].id.clone()));
        assert!(out.iter().any(|l| l.contains("press up x2, press left x3")) && out.iter().any(|l| l.contains("press down x2, press right x3")), "{out:#?}");
        assert!(dry_run(&cur, &list, &todo, None).last().unwrap().starts_with("Stop:"));
    }

    // ---------------------------------------------------------- a fake EVO

    /// EVO's menus as the real log shows them, driven by the mocked key sink.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Screen {
        Main,
        Single,
        List,
        Car(usize),
    }

    struct Fake {
        t: u64,
        pending: Vec<(u64, String)>,
        screen: Screen,
        focus: usize,
        columns: usize,
        /// EVO's real order.
        evo: Vec<CarRow>,
        garage: Vec<u8>,
        map: Vec<u8>,
        keys: Vec<(u64, u16)>,
        armed: bool,
        saved: Saved,
        shown: Vec<Progress>,
        // what goes wrong, and when
        window: Vec<(u64, Window)>,
        touch_at: Option<u64>,
        live_at: Option<u64>,
        cancel_at: Option<u64>,
        uinput: Result<(), String>,
        /// The pick shows in the log but not in the garage / guid_map.
        no_garage: bool,
        no_map: bool,
        /// Confirming picks this car instead.
        wrong_pick: Option<usize>,
        /// EVO gives every car this GUID.
        one_guid: Option<Guid>,
        /// Confirming does nothing.
        dead_confirm: bool,
        never_loads: bool,
    }

    fn evo_window() -> Window {
        Window { class: "steam_app_3058630".into(), name: "assettocorsaevo.exe".into(), caption: "Assetto Corsa EVO".into() }
    }

    fn guid_of(i: usize) -> Guid {
        (0x4400_0000_0000_0000 + i as u64, 0x7100_0000_0000_0000 + i as u64)
    }

    fn map_of(gs: &[Guid]) -> Vec<u8> {
        use crate::evolaunch::pb::{Field, Val, encode};
        let f: Vec<Field> = gs
            .iter()
            .map(|g| {
                let pg = encode(&[Field { num: 1, val: Val::Varint(g.0) }, Field { num: 2, val: Val::Varint(g.1) }]);
                Field { num: 1, val: Val::Len(encode(&[Field { num: 1, val: Val::Varint(g.0) }, Field { num: 2, val: Val::Len(pg) }])) }
            })
            .collect();
        encode(&f)
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                t: 0,
                pending: vec![(0, MENU.into())],
                screen: Screen::Main,
                focus: 0,
                columns: 5,
                evo: list_order(&rows(), &[], &BTreeMap::new()),
                garage: GARAGE_BMW.to_vec(),
                map: map_of(&(0..71).map(guid_of).collect::<Vec<_>>()),
                keys: Vec::new(),
                armed: false,
                saved: Saved::default(),
                shown: Vec::new(),
                window: vec![(0, evo_window())],
                touch_at: None,
                live_at: None,
                cancel_at: None,
                uinput: Ok(()),
                no_garage: false,
                no_map: false,
                wrong_pick: None,
                one_guid: None,
                dead_confirm: false,
                never_loads: false,
            }
        }
        fn log(&mut self, after: u64, l: String) {
            self.pending.push((self.t + after, l));
        }
        fn page(&mut self, l: &str) {
            self.log(200, l.into());
        }
        fn pick(&mut self, i: usize) {
            let g = self.one_guid.unwrap_or(guid_of(i));
            if !self.no_garage {
                self.garage = evolaunch::edit_garage(&self.garage, g).unwrap();
            }
            if self.no_map {
                self.map = map_of(&[(1, 1)]);
            }
            let id = self.evo[i].id.clone();
            let (a, b) = (format!("{:016x}", g.0), format!("{:016x}", g.1));
            let dashed = format!("{}-{}-{}-{}-{}", &a[..8], &a[8..12], &a[12..], &b[..4], &b[4..]);
            self.log(100, format!("[x] [gameplay] [info] ACEVO-2629 onSetPlayerCurrentCarCommand: Set new car {dashed} content\\cars\\{id}\\presets\\p_mech_1.mechanicalcarpreset"));
            if !self.never_loads {
                self.log(1500, format!("[x] [gameplay] [info] [VehicleSystem][{a}-{b}][false] Load Completed"));
            }
        }
    }

    impl evoauto::Env for Fake {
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
            now.into_iter().map(|x| x.1).collect()
        }
        fn log_name(&self) -> Option<String> {
            Some("log-261130-200715.txt".into())
        }
        fn arm(&mut self, _: &[u16]) -> Result<Vec<String>, String> {
            self.uinput.clone()?;
            self.armed = true;
            Ok(vec!["Not watched: keyboard.".into()])
        }
        fn disarm(&mut self) {
            self.armed = false;
        }
        fn touched(&mut self) -> Option<String> {
            self.touch_at.filter(|t| self.armed && self.t >= *t).map(|_| "a wheel axis (0) on MOZA R5 Base (wheel)".into())
        }
        fn active(&mut self) -> Result<Option<Window>, String> {
            self.t += 50;
            Ok(self.window.iter().rev().find(|(t, _)| *t <= self.t).map(|x| x.1.clone()))
        }
        fn live(&self) -> bool {
            self.live_at.is_some_and(|t| self.t >= t)
        }
        fn key(&mut self, code: u16) -> Result<(), String> {
            assert!(self.armed, "a key outside the armed window");
            self.keys.push((self.t, code));
            let enter = code == 28;
            match self.screen {
                Screen::Main if enter => {
                    self.screen = Screen::Single;
                    self.page(SP);
                }
                Screen::Single if enter => {
                    self.screen = Screen::List;
                    self.focus = 0;
                    self.log(200, "[x] [gameface] [info] getAllCars All all ".into());
                    self.log(250, "[x] [gameface] [info] Selected Ferrari 296 GT3 preset_296gt3_mech_1 preset_296gt3_visual_1 ".into());
                }
                Screen::List if enter => {
                    let n = self.evo[self.focus].name.clone();
                    self.screen = Screen::Car(self.focus);
                    self.log(100, format!("[x] [gameface] [info] Selected {n} preset_x_mech_1 preset_x_visual_1 "));
                }
                Screen::List => match code {
                    103 => self.focus -= self.columns,
                    108 => self.focus += self.columns,
                    105 => self.focus -= 1,
                    106 => self.focus += 1,
                    _ => {}
                },
                Screen::Car(i) if enter && !self.dead_confirm => {
                    self.screen = Screen::Single;
                    self.pick(self.wrong_pick.unwrap_or(i));
                }
                _ => {}
            }
            Ok(())
        }
        fn cancelled(&self) -> bool {
            self.cancel_at.is_some_and(|t| self.t >= t)
        }
        fn report(&mut self, _: &evoauto::Progress) {}
    }

    impl Env for Fake {
        fn garage(&mut self) -> Option<Vec<u8>> {
            Some(self.garage.clone())
        }
        fn guid_map(&mut self) -> Option<Vec<u8>> {
            Some(self.map.clone())
        }
        fn keep(&mut self, s: &Saved) -> Result<(), String> {
            self.saved = s.clone();
            Ok(())
        }
        fn show(&mut self, p: &Progress) {
            self.shown.push(p.clone());
        }
    }

    /// A job as `job()` builds one, from what an earlier run kept.
    fn a_job(saved: &Saved, map: &[u8], limit: usize) -> Job {
        let registered = registered(&guids(saved), &[], map);
        let list = list_order(&rows(), &[], &saved.places);
        let todo = list.iter().filter(|r| !registered.contains_key(&r.id)).map(|r| r.id.clone()).take(limit).collect();
        Job { cfg: Config::default(), list, todo, registered, saved: saved.clone() }
    }

    fn go(f: &mut Fake, limit: usize) -> Progress {
        let mut j = a_job(&f.saved.clone(), &f.map.clone(), limit);
        run(f, &mut j, 5000)
    }

    #[test]
    fn registers_every_car() {
        let mut f = Fake::new();
        let p = go(&mut f, 71);
        assert_eq!(p.stopped, None);
        assert!(p.finished && p.car.is_none());
        assert_eq!((p.total, p.done.len(), f.saved.cars.len()), (71, 71, 71));
        assert_eq!(f.saved.cars["ks_abarth_695_biposto"], evolaunch::fmt_guid(guid_of(0)));
        assert!(!f.armed, "keyboard and watch let go");
        assert!(f.keys[0].0 >= 5000 + 3000, "grace, then settle");
        assert!(f.t < 5400 * 1000, "inside the run's own timeout: {}", f.t);
        assert_eq!(p.notes, ["Not watched: keyboard."]);
        // a second run has nothing left
        assert!(a_job(&f.saved, &f.map, 71).todo.is_empty());
    }

    #[test]
    fn one_car_sends_exactly_these_keys() {
        let mut f = Fake::new();
        let mut j = a_job(&Saved::default(), &f.map, 71);
        j.todo = vec![j.list[13].id.clone()];
        let p = run(&mut f, &mut j, 5000);
        assert_eq!(p.stopped, None);
        assert_eq!(f.keys.iter().map(|k| k.1).collect::<Vec<_>>(), [28, 28, 108, 108, 106, 106, 106, 28, 28]);
        assert_eq!(p.keys_sent, 9);
    }

    #[test]
    fn from_the_current_car() {
        let mut f = Fake::new();
        let mut j = a_job(&Saved::default(), &f.map, 0);
        j.cfg.from = From::Current;
        j.todo = vec![j.list[7].id.clone()];
        // laptrace does not know the BMW in the garage: no key for the car
        let p = run(&mut f, &mut j, 5000);
        assert!(p.stopped.unwrap().contains("does not know it"));
        assert_eq!(f.keys.len(), 1, "only Drive");
    }

    #[test]
    fn stops_on_the_wheel_and_resumes() {
        let mut f = Fake::new();
        f.touch_at = Some(60_000);
        let p = go(&mut f, 71);
        assert_eq!(p.stopped.as_deref(), Some("You touched a wheel axis (0) on MOZA R5 Base (wheel)."));
        let n = p.done.len();
        assert!(n > 0 && n < 71);
        assert!(f.keys.last().unwrap().0 < 60_000, "no key after the touch");
        assert!(!f.armed);
        // the next run starts at the car it stopped on
        let stopped_on = p.car.unwrap();
        f.touch_at = None;
        f.screen = Screen::Main;
        f.pending = vec![(0, MENU.into())];
        let j = a_job(&f.saved, &f.map, 71);
        assert_eq!((j.todo.len(), &j.todo[0]), (71 - n, &stopped_on));
        let p = go(&mut f, 71);
        assert_eq!((p.stopped, p.done.len()), (None, 71 - n));
        assert_eq!(f.saved.cars.len(), 71);
    }

    #[test]
    fn stops_when_evo_is_not_active() {
        let mut f = Fake::new();
        f.window.push((20_000, Window { class: "firefox".into(), name: "firefox".into(), caption: "Laps".into() }));
        let p = go(&mut f, 71);
        assert_eq!(p.stopped.as_deref(), Some("EVO is not the active window (firefox: Laps)."));
        assert!(f.keys.last().unwrap().0 <= 20_000);
        let mut f = Fake::new();
        f.window.clear();
        assert_eq!(go(&mut f, 71).stopped.as_deref(), Some("No window is active."));
        assert!(f.keys.is_empty());
    }

    #[test]
    fn stops_on_a_session_stop_and_no_uinput() {
        let mut f = Fake::new();
        f.pending.push((20_000, REQUEST.into()));
        assert_eq!(go(&mut f, 71).stopped.as_deref(), Some("EVO is starting a session."));
        assert!(f.keys.last().unwrap().0 < 20_000);
        let mut f = Fake::new();
        f.live_at = Some(20_000);
        assert_eq!(go(&mut f, 71).stopped.as_deref(), Some("laptrace sees a live session."));
        let mut f = Fake::new();
        f.cancel_at = Some(20_000);
        assert_eq!(go(&mut f, 71).stopped.as_deref(), Some("Stopped by hand."));
        let mut f = Fake::new();
        f.cancel_at = Some(2_000); // during the time to switch to EVO
        assert_eq!(go(&mut f, 71).stopped.as_deref(), Some("Stopped by hand."));
        assert!(f.keys.is_empty());
        let mut f = Fake::new();
        f.uinput = Err("cannot open /dev/uinput".into());
        assert_eq!(go(&mut f, 71).stopped.as_deref(), Some("cannot open /dev/uinput"));
        assert!(f.keys.is_empty());
    }

    #[test]
    fn needs_the_main_menu_and_ignores_an_old_session() {
        let mut f = Fake::new();
        f.pending.push((0, SP.into()));
        assert!(go(&mut f, 71).stopped.unwrap().starts_with("EVO is not on its main menu (it is on singleplayer.html"));
        assert!(f.keys.is_empty());
        let mut f = Fake::new();
        f.pending.insert(0, (0, REQUEST.into()));
        assert_eq!(go(&mut f, 1).stopped, None);
    }

    #[test]
    fn wrong_order_picks_nothing_learns_the_place_and_goes_on() {
        let mut f = Fake::new();
        f.evo.swap(2, 40);
        let want = f.evo[40].clone();
        let there = f.evo[2].clone();
        let p = go(&mut f, 71);
        assert_eq!(p.done.len(), 2);
        assert_eq!(p.stopped.unwrap(), format!("Place 3 in EVO's list is {}, not {}. Nothing was picked. Remembered: press Start again to go on with the corrected order.", there.name, want.name));
        assert_eq!(f.saved.cars.len(), 2);
        assert_eq!(f.saved.places[&2], there.id);
        // Start again until done: each stop fixes one place, and never a wrong pick
        let mut runs = 1;
        while f.saved.cars.len() < 71 {
            f.screen = Screen::Main;
            f.pending = vec![(0, MENU.into())];
            go(&mut f, 71);
            runs += 1;
            assert!(runs < 80);
        }
        assert!(f.saved.cars.iter().all(|(id, g)| *g == evolaunch::fmt_guid(guid_of(f.evo.iter().position(|r| r.id == *id).unwrap()))));
    }

    #[test]
    fn arrows_that_do_not_move_are_noticed() {
        let mut f = Fake::new();
        f.columns = 0; // up and down do nothing
        let mut j = a_job(&Saved::default(), &f.map, 71);
        j.todo = vec![j.list[0].id.clone(), j.list[5].id.clone()];
        let p = run(&mut f, &mut j, 5000);
        assert_eq!(p.done.len(), 1);
        let why = p.stopped.unwrap();
        assert!(why.contains("It also opened for place 1"), "{why}");
        assert!(f.saved.places.is_empty());
        assert_eq!(f.saved.cars.len(), 1, "the registered car stays");
    }

    #[test]
    fn stops_when_the_save_does_not_match() {
        let mut f = Fake::new();
        f.no_garage = true;
        let p = go(&mut f, 71);
        assert!(p.stopped.unwrap().contains("its garage save does not have that GUID"));
        assert!(f.saved.cars.is_empty() && p.done.is_empty());
        let mut f = Fake::new();
        f.no_map = true;
        assert!(go(&mut f, 71).stopped.unwrap().contains("its guid_map does not have that GUID"));
        assert!(f.saved.cars.is_empty());
        // EVO picked another car than the one it opened
        let mut f = Fake::new();
        f.wrong_pick = Some(9);
        assert_eq!(go(&mut f, 71).stopped.as_deref(), Some("EVO picked Audi R8 LMS GT4 Evo, not Abarth 695 Biposto."));
        assert!(f.saved.cars.is_empty());
        // the same GUID for two cars
        let mut f = Fake::new();
        f.one_guid = Some(guid_of(0));
        let p = go(&mut f, 71);
        assert_eq!((p.done.len(), p.stopped.as_deref()), (1, Some("EVO gave Alfa Romeo 75 Turbo Evoluzione the GUID of Abarth 695 Biposto.")));
    }

    #[test]
    fn stops_on_timeouts() {
        let mut f = Fake::new();
        f.dead_confirm = true;
        let why = go(&mut f, 71).stopped.unwrap();
        assert!(why.contains("did not pick a car within 90 s") || why.contains("longer than 90 s"), "{why}");
        assert!(f.t < 120_000);
        let mut f = Fake::new();
        f.never_loads = true;
        let p = go(&mut f, 71);
        assert_eq!((p.done.len(), f.saved.cars.len()), (1, 1), "verified before it loads");
        assert!(p.stopped.unwrap().contains("did not finish loading"));
        // a menu that does not answer
        let mut f = Fake::new();
        f.screen = Screen::Car(0);
        f.dead_confirm = true;
        assert!(go(&mut f, 71).stopped.unwrap().starts_with("EVO did not open singleplayer.html within 15 s"));
        assert_eq!(f.keys.len(), 1);
        // the whole run
        let mut f = Fake::new();
        let mut j = a_job(&Saved::default(), &f.map, 71);
        j.cfg.timeout_s = 60;
        let p = run(&mut f, &mut j, 5000);
        assert_eq!(p.stopped.as_deref(), Some("The run took longer than 1 min."));
        assert!(p.done.len() > 1 && f.t < 70_000);
    }

    #[test]
    fn kept_in_the_settings_table() {
        let dir = std::env::temp_dir().join(format!("laptrace-register-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("t.db");
        assert_eq!(load(&db), Config::default());
        assert!(saved(&db).is_empty());
        let mut s = Saved::default();
        s.cars.insert("ks_porsche_935".into(), evolaunch::fmt_guid((7, 8)));
        s.places.insert(3, "ks_porsche_935".into());
        write_json(&db, STATE_KEY, &s).unwrap();
        assert_eq!(read_json::<Saved>(&db, STATE_KEY), s);
        assert_eq!(saved(&db), BTreeMap::from([("ks_porsche_935".to_string(), (7, 8))]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
