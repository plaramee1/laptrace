//! The RL driver's processes, run by the server so the page needs no terminal (#98).
//!
//! Three slots, each at most one child of `python -m laptrace_ml.drive`:
//!
//! * **pad**: `drive pad`, the virtual gamepad daemon. Kept running while it is
//!   wanted (restarted if it dies), and wanted at server start when the setting
//!   `mldrive_pad_autostart` is on (default on) so it exists before any game
//!   starts: games list controllers only at launch.
//! * **bind**: `drive bind --axis steer|throttle|brake --seconds N`, one axis
//!   sweeping through the pad while the game's binding box waits for it.
//! * **live**: `drive live` without `--arm` (preview) or with it (drive).
//!
//! Every child's stdout and stderr lines are kept (the last `KEEP_LINES`) for
//! the page. Stop sends SIGTERM (every `drive` mode releases the pad on it; SIGINT
//! may be ignored when the server was started from a background shell),
//! then SIGKILL after a grace period.
//!
//! Configuration (environment): `LAPTRACE_ML_PYTHON` (default
//! ~/laptrace-ml/venv/bin/python), `LAPTRACE_ML_DIR` (default the
//! `ml/` beside the server binary's repo, else ~/laptrace/ml),
//! `LAPTRACE_ML_MODELS` (default ~/laptrace-ml/models), `LAPTRACE_ML_PAD`
//! = on/off (autostart allowed; default: only the real server on port 8420),
//! `LAPTRACE_INPUT_DEVICES` (default /proc/bus/input/devices; for tests).

use serde::Serialize;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

pub const DEVICE_NAME: &str = "laptrace RL driver";
pub const KEEP_LINES: usize = 200;
const SHOW_LINES: usize = 60;
/// After a stop signal, how long a child gets before SIGKILL. The driver's
/// neutral release (full brake 1 s) fits well inside.
pub const GRACE: Duration = Duration::from_secs(4);
/// A pad that exits within this of starting counts as failing.
const QUICK_EXIT: Duration = Duration::from_secs(5);
/// Give up restarting the pad after this many quick exits in a row.
const MAX_QUICK_EXITS: u32 = 5;
const RESTART_AFTER: Duration = Duration::from_secs(2);
pub const SETTING_AUTOSTART: &str = "mldrive_pad_autostart";

#[derive(Clone, Debug)]
pub struct Config {
    pub python: PathBuf,
    /// Before the subcommand: `-m laptrace_ml.drive` (empty for a fake child).
    pub prefix: Vec<String>,
    pub ml_dir: PathBuf,
    pub models: PathBuf,
    pub server: String,
    pub devices: PathBuf,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// The `ml/` dir: LAPTRACE_ML_DIR, else the one in the repo the server binary
/// was built in (…/target/release/laptrace-server), else ~/laptrace/ml.
pub fn find_ml_dir(env: Option<PathBuf>, exe: Option<PathBuf>) -> PathBuf {
    if let Some(d) = env {
        return d;
    }
    if let Some(exe) = exe {
        for a in exe.ancestors().skip(1) {
            if a.join("ml/laptrace_ml/drive.py").is_file() {
                return a.join("ml");
            }
        }
    }
    home().join("laptrace/ml")
}

impl Config {
    pub fn from_env(http_port: u16) -> Config {
        let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        Config {
            python: env("LAPTRACE_ML_PYTHON").unwrap_or_else(|| home().join("laptrace-ml/venv/bin/python")),
            prefix: vec!["-m".into(), "laptrace_ml.drive".into()],
            ml_dir: find_ml_dir(env("LAPTRACE_ML_DIR"), std::env::current_exe().ok()),
            models: env("LAPTRACE_ML_MODELS").unwrap_or_else(|| home().join("laptrace-ml/models")),
            server: format!("http://localhost:{http_port}"),
            devices: env("LAPTRACE_INPUT_DEVICES").unwrap_or_else(|| PathBuf::from("/proc/bus/input/devices")),
        }
    }
}

/// Does the virtual pad exist as an input device right now?
pub fn device_exists(devices: &Path) -> bool {
    std::fs::read_to_string(devices).is_ok_and(|s| s.contains(&format!("Name=\"{DEVICE_NAME}\"")))
}

// ---------------------------------------------------------------- one child

#[derive(Debug)]
pub struct Run {
    child: Option<Child>,
    pub pid: u32,
    pub started: Instant,
    pub lines: VecDeque<String>,
    /// How it ended, once it has.
    pub exit: Option<String>,
    pub ended: Option<Instant>,
    /// Stop was asked (the exit is expected).
    pub stopping: bool,
    /// The exit code, when it exited on its own (nightlearn.py's 3 = a game started, mlnight).
    pub code: Option<i32>,
}

pub type RunRef = Arc<Mutex<Run>>;

impl Run {
    fn push(&mut self, line: String) {
        if self.lines.len() >= KEEP_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    /// Notice an exit. True while still running.
    pub fn poll(&mut self) -> bool {
        let Some(c) = self.child.as_mut() else { return false };
        match c.try_wait() {
            Ok(None) => true,
            Ok(Some(st)) => {
                self.child = None;
                self.ended = Some(Instant::now());
                self.code = st.code();
                self.exit = Some(describe_exit(st));
                false
            }
            Err(e) => {
                self.child = None;
                self.ended = Some(Instant::now());
                self.exit = Some(format!("lost: {e}"));
                false
            }
        }
    }

    pub fn last_line(&self) -> Option<&str> {
        self.lines.iter().rev().map(|s| s.trim()).find(|s| !s.is_empty())
    }
}

fn describe_exit(st: std::process::ExitStatus) -> String {
    crate::platform::describe_exit(st)
}

/// Start `<python> <prefix> <args>` in the ml dir, its output collected.
pub fn spawn(cfg: &Config, args: &[String]) -> Result<RunRef, String> {
    let mut cmd = Command::new(&cfg.python);
    crate::platform::own_process_group(&mut cmd)
        .args(&cfg.prefix)
        .args(args)
        .current_dir(&cfg.ml_dir)
        .env("PYTHONUNBUFFERED", "1")
        .env(crate::realdriver::ENV, if crate::realdriver::enabled() { "1" } else { "0" }) // drive.py makes no pad without it (#259)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("cannot start {}: {e}", cfg.python.display()))?;
    let out = child.stdout.take();
    let err = child.stderr.take();
    let run = Arc::new(Mutex::new(Run {
        pid: child.id(),
        child: Some(child),
        started: Instant::now(),
        lines: VecDeque::new(),
        exit: None,
        ended: None,
        stopping: false,
        code: None,
    }));
    let what = cfg.prefix.last().map_or("drive", |m| m.trim_start_matches("laptrace_ml."));
    run.lock().unwrap().push(format!("$ {what} {}", args.join(" ")));
    if let Some(o) = out {
        read_lines(o, run.clone());
    }
    if let Some(e) = err {
        read_lines(e, run.clone());
    }
    Ok(run)
}

fn read_lines(r: impl Read + Send + 'static, run: RunRef) {
    std::thread::spawn(move || {
        for line in BufReader::new(r).lines() {
            match line {
                Ok(l) => run.lock().unwrap().push(l),
                Err(_) => break,
            }
        }
    });
}

/// Ask a child to stop with `sig`, then SIGKILL after `grace`. Returns at once;
/// a thread waits.
pub fn stop(run: &RunRef, sig: i32, grace: Duration) {
    let pid = {
        let mut r = run.lock().unwrap();
        if !r.poll() {
            return;
        }
        r.stopping = true;
        r.pid
    };
    crate::platform::signal(pid, sig);
    let run = run.clone();
    std::thread::spawn(move || {
        let end = Instant::now() + grace;
        while Instant::now() < end {
            if !run.lock().unwrap().poll() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut r = run.lock().unwrap();
        if let Some(c) = r.child.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
            r.child = None;
            r.ended = Some(Instant::now());
            r.exit = Some(format!("killed after {} s", grace.as_secs()));
        }
    });
}

/// Block until the run has exited or `timeout` passes. True when it has exited.
pub fn wait_exit(run: &RunRef, timeout: Duration) -> bool {
    let end = Instant::now() + timeout;
    loop {
        if !run.lock().unwrap().poll() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Debug, Serialize, Default, Clone)]
pub struct ProcView {
    pub running: bool,
    pub pid: Option<u32>,
    pub up_s: Option<f64>,
    /// How the last run ended.
    pub exit: Option<String>,
    /// What it is: the axis for bind, "preview"/"drive" for live.
    pub label: Option<String>,
    pub lines: Vec<String>,
}

#[derive(Default)]
pub struct Slot {
    pub run: Option<RunRef>,
    pub label: Option<String>,
}

impl Slot {
    pub fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.lock().unwrap().poll())
    }

    pub fn view(&self) -> ProcView {
        let Some(run) = &self.run else { return ProcView::default() };
        let mut r = run.lock().unwrap();
        let running = r.poll();
        let skip = r.lines.len().saturating_sub(SHOW_LINES);
        ProcView {
            running,
            pid: running.then_some(r.pid),
            up_s: running.then(|| r.started.elapsed().as_secs_f64()),
            exit: r.exit.clone(),
            label: self.label.clone(),
            lines: r.lines.iter().skip(skip).cloned().collect(),
        }
    }

    pub fn start(&mut self, cfg: &Config, args: &[String], label: Option<String>) -> Result<(), String> {
        if self.running() {
            return Err("already running".into());
        }
        self.run = Some(spawn(cfg, args)?);
        self.label = label;
        Ok(())
    }

    pub fn stop(&self, sig: i32) {
        if let Some(r) = &self.run {
            stop(r, sig, GRACE);
        }
    }
}

// ---------------------------------------------------------------- the pad supervisor

#[derive(Default)]
pub struct Pad {
    pub slot: Slot,
    pub wanted: bool,
    quick_exits: u32,
    last_start: Option<Instant>,
    /// Why it is not running although wanted.
    pub note: Option<String>,
    pub restarts: u32,
}

impl Pad {
    /// One supervisor step: keep the pad running while wanted. `device` = the
    /// pad's input device exists (someone else's pad, when we have no child).
    pub fn tick(&mut self, cfg: &Config, now: Instant, device: bool) {
        let running = self.slot.running();
        if !self.wanted || running {
            if running && self.slot.run.as_ref().is_some_and(|r| r.lock().unwrap().started.elapsed() > QUICK_EXIT) {
                self.quick_exits = 0;
            }
            return;
        }
        if device {
            self.note = Some("a pad started outside laptrace is running (a terminal `drive pad`?): using it".into());
            return;
        }
        if self.last_start.is_some_and(|t| now.duration_since(t) < RESTART_AFTER) {
            return;
        }
        let mut last = None;
        if let Some(r) = &self.slot.run {
            let r = r.lock().unwrap();
            if r.ended.zip(Some(r.started)).is_some_and(|(e, s)| e.duration_since(s) < QUICK_EXIT) {
                self.quick_exits += 1;
            }
            last = r.last_line().map(str::to_string);
        }
        if self.quick_exits >= MAX_QUICK_EXITS {
            self.wanted = false;
            self.note = Some(format!("the pad keeps exiting, turned off: {}", last.unwrap_or_default()));
            return;
        }
        let had_run = self.slot.run.is_some();
        self.last_start = Some(now);
        match self.slot.start(cfg, &["pad".into()], None) {
            Ok(()) => {
                self.note = None;
                if had_run {
                    self.restarts += 1;
                    if let Some(r) = &self.slot.run {
                        r.lock().unwrap().push(format!("(restarted: the pad had stopped: {})", last.unwrap_or_default()));
                    }
                }
            }
            Err(e) => {
                self.quick_exits += 1;
                self.note = Some(e);
            }
        }
    }

    pub fn set(&mut self, on: bool) {
        self.wanted = on;
        self.quick_exits = 0;
        self.last_start = None;
        self.note = None;
        if !on {
            self.slot.stop(libc::SIGTERM);
        }
    }
}

// ---------------------------------------------------------------- the server's procs

pub struct Procs {
    pub cfg: Config,
    pub pad: Pad,
    pub bind: Slot,
    pub live: Slot,
    pub autostart: bool,
    pub db_path: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct PadView {
    #[serde(flatten)]
    pub proc: ProcView,
    pub wanted: bool,
    pub device: bool,
    pub autostart: bool,
    pub note: Option<String>,
    pub restarts: u32,
}

#[derive(Debug, Serialize)]
pub struct ProcsView {
    pub pad: PadView,
    pub bind: ProcView,
    pub live: ProcView,
    pub python: String,
    pub python_found: bool,
    pub ml_dir: String,
    pub models: String,
}

impl Procs {
    pub fn new(cfg: Config) -> Procs {
        Procs { cfg, pad: Pad::default(), bind: Slot::default(), live: Slot::default(), autostart: true, db_path: None }
    }

    pub fn device(&self) -> bool {
        device_exists(&self.cfg.devices)
    }

    pub fn tick(&mut self, now: Instant) {
        let dev = self.device();
        self.pad.tick(&self.cfg, now, dev);
    }

    pub fn view(&self) -> ProcsView {
        ProcsView {
            pad: PadView {
                proc: self.pad.slot.view(),
                wanted: self.pad.wanted,
                device: self.device(),
                autostart: self.autostart,
                note: self.pad.note.clone(),
                restarts: self.pad.restarts,
            },
            bind: self.bind.view(),
            live: self.live.view(),
            python: self.cfg.python.display().to_string(),
            python_found: self.cfg.python.exists(),
            ml_dir: self.cfg.ml_dir.display().to_string(),
            models: self.cfg.models.display().to_string(),
        }
    }

    /// Sweep one axis through the pad.
    pub fn bind(&mut self, axis: &str, seconds: u64) -> Result<(), String> {
        if !matches!(axis, "steer" | "throttle" | "brake") {
            return Err(format!("unknown axis {axis}"));
        }
        if !self.device() {
            return Err("Turn the virtual pad on first.".into());
        }
        if self.live.running() && self.live.label.as_deref() == Some("drive") {
            return Err("The RL driver is running: stop it first.".into());
        }
        if self.bind.running() {
            return Err("Another axis is moving: stop it first.".into());
        }
        let secs = seconds.clamp(5, 300).to_string();
        let args = ["bind", "--axis", axis, "--seconds", secs.as_str()].map(String::from);
        self.bind.start(&self.cfg, &args, Some(axis.to_string()))
    }

    pub fn preview(&mut self, model: Option<&str>) -> Result<(), String> {
        if self.live.running() {
            return Err(if self.live.label.as_deref() == Some("drive") { "The RL driver is running." } else { "The preview is already running." }.into());
        }
        let mut args = vec!["live".to_string(), "--server".into(), self.cfg.server.clone(), "--print-hz".into(), "4".into()];
        self.model_args(model, &mut args)?;
        args.extend(crate::mlruns::log_args(self.db_path.as_deref(), "preview")); // run log (#98)
        self.live.start(&self.cfg, &args, Some("preview".into()))
    }

    /// `extra`: more flags (`--pit-start`, mldrive.rs).
    pub fn drive(&mut self, model: Option<&str>, max_s: u64, extra: &[&str]) -> Result<(), String> {
        if self.live.running() {
            return Err("The driver is already running.".into());
        }
        let s = max_s.to_string();
        let mut args = ["live", "--server", self.cfg.server.as_str(), "--arm", "--max-s", s.as_str(), "--wait-s", s.as_str()].map(String::from).to_vec();
        args.extend(extra.iter().map(|x| x.to_string()));
        self.model_args(model, &mut args)?;
        args.extend(crate::mlruns::log_args(self.db_path.as_deref(), "drive")); // run log (#98)
        self.live.start(&self.cfg, &args, Some("drive".into()))
    }

    fn model_args(&self, model: Option<&str>, args: &mut Vec<String>) -> Result<(), String> {
        args.extend(["--models".into(), self.cfg.models.display().to_string()]);
        if let Some(m) = model.filter(|m| !m.is_empty()) {
            let p = Path::new(m);
            // Only a model from the list: a path inside the models dir.
            if !m.ends_with(".rl.pt") || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) || !p.starts_with(&self.cfg.models) {
                return Err(format!("not a model under {}: {m}", self.cfg.models.display()));
            }
            args.extend(["--model".into(), m.to_string()]);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- models

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Model {
    pub path: String,
    pub combo: String,
    /// The first folder under the models dir (the training date, or e.g. "dev").
    pub dir: String,
    pub label: String,
    /// Unix seconds.
    pub mtime: u64,
}

/// Every <combo>.rl.pt under `root`, newest first.
pub fn list_models(root: &Path) -> Vec<Model> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(p);
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(combo) = name.strip_suffix(".rl.pt") else { continue };
            let rel = p.strip_prefix(root).unwrap_or(&p);
            let dir = rel.components().next().filter(|_| rel.components().count() > 1).map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
            let mtime = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            let label = if dir.is_empty() { combo.to_string() } else { format!("{dir} · {combo}") };
            out.push(Model { path: p.display().to_string(), combo: combo.to_string(), dir, label, mtime });
        }
    }
    out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then(b.path.cmp(&a.path)));
    out
}

// ---------------------------------------------------------------- the server's instance

static PROCS: OnceLock<Mutex<Procs>> = OnceLock::new();

pub fn procs() -> &'static Mutex<Procs> {
    PROCS.get_or_init(|| Mutex::new(Procs::new(Config::from_env(crate::DEFAULT_HTTP_PORT))))
}

/// At server start: the configuration, the autostart setting, and the
/// supervisor. `real` = the real server (port 8420): only it starts the pad by
/// itself unless LAPTRACE_ML_PAD says otherwise, so a test server never
/// creates a gamepad.
pub fn init(http_port: u16, real: bool, db_path: &Path) {
    let autostart = crate::store::open(db_path).ok().and_then(|c| crate::store::setting(&c, SETTING_AUTOSTART)).as_deref() != Some("false");
    let allowed = std::env::var("LAPTRACE_ML_PAD").map_or(real, |v| v == "on") && crate::realdriver::enabled(); // #259
    {
        let mut p = Procs::new(Config::from_env(http_port));
        p.autostart = autostart;
        p.db_path = Some(db_path.to_path_buf());
        if autostart && allowed {
            p.pad.wanted = true;
        }
        let _ = PROCS.set(Mutex::new(p));
    }
    std::thread::spawn(|| loop {
        let live_ended = {
            let mut p = procs().lock().unwrap();
            p.tick(Instant::now());
            // A drive that ended by itself (refused to start, crashed): once.
            match (&p.live.label, &p.live.run) {
                (Some(l), Some(r)) if l == "drive" => {
                    let mut r = r.lock().unwrap();
                    if !r.poll() && !r.stopping {
                        r.stopping = true;
                        Some(r.last_line().unwrap_or_default().to_string())
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };
        if let Some(last) = live_ended {
            crate::mldrive::driver_exited(&last);
        }
        std::thread::sleep(Duration::from_millis(500));
    });
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let mut p = procs().lock().unwrap();
    if let Some(db) = &p.db_path {
        let c = crate::store::open(db).map_err(|e| e.to_string())?;
        crate::store::set_setting(&c, SETTING_AUTOSTART, if on { "true" } else { "false" }).map_err(|e| e.to_string())?;
    }
    p.autostart = on;
    Ok(())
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
        let d = std::env::temp_dir().join(format!("laptrace-mlproc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }

    /// A fake `drive`: a shell script. `pad` writes the device into the fake
    /// /proc file and waits for a signal; `crash` dies at once; others print.
    fn fake(dir: &Path) -> Config {
        let devices = dir.join("devices");
        let script = dir.join("fake-drive.sh");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
DEV='{dev}'
case "$1" in
  pad)
    echo 'N: Name="{name}"' > "$DEV"
    trap 'echo "gamepad removed"; rm -f "$DEV"; exit 0' INT TERM
    echo "pad up"
    while true; do sleep 0.05; done ;;
  crash) echo "boom" >&2; exit 3 ;;
  stubborn) trap '' INT TERM; echo stubborn; while true; do sleep 0.05; done ;;
  *) echo "args: $*"; trap 'echo "released"; exit 0' INT TERM; i=0; while true; do i=$((i+1)); echo "line $i"; sleep 0.05; done ;;
esac
"#,
                dev = devices.display(),
                name = DEVICE_NAME
            ),
        )
        .unwrap();
        Command::new("chmod").arg("+x").arg(&script).status().unwrap();
        Config { python: script, prefix: vec![], ml_dir: dir.to_path_buf(), models: dir.join("models"), server: "http://localhost:1".into(), devices }
    }

    fn until(mut f: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: fake python is a shell script (#256)")]
    fn child_lines_are_collected_and_stop_is_graceful() {
        let t = tmp("lines");
        let cfg = fake(&t.0);
        let mut s = Slot::default();
        s.start(&cfg, &["live".into(), "--x".into()], Some("preview".into())).unwrap();
        assert!(s.start(&cfg, &["live".into()], None).is_err(), "one at a time");
        assert!(until(|| s.view().lines.iter().any(|l| l == "line 3")));
        let v = s.view();
        assert!(v.running && v.pid.is_some());
        assert_eq!(v.lines[0], "$ drive live --x");
        assert_eq!(v.lines[1], "args: live --x");
        assert_eq!(v.label.as_deref(), Some("preview"));
        s.stop(libc::SIGTERM);
        assert!(wait_exit(s.run.as_ref().unwrap(), Duration::from_secs(3)));
        let v = s.view();
        assert!(!v.running);
        assert_eq!(v.exit.as_deref(), Some("exited"));
        assert!(until(|| s.view().lines.last().map(String::as_str) == Some("released")));
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: fake python is a shell script (#256)")]
    fn a_child_that_ignores_signals_is_killed() {
        let t = tmp("kill");
        let cfg = fake(&t.0);
        let run = spawn(&cfg, &["stubborn".into()]).unwrap();
        assert!(until(|| run.lock().unwrap().lines.iter().any(|l| l == "stubborn")));
        stop(&run, libc::SIGTERM, Duration::from_millis(300));
        assert!(wait_exit(&run, Duration::from_secs(3)));
        assert_eq!(run.lock().unwrap().exit.as_deref(), Some("killed after 0 s"));
    }

    #[test]
    fn lines_are_capped() {
        let mut r = Run { child: None, pid: 0, started: Instant::now(), lines: VecDeque::new(), exit: None, ended: None, stopping: false, code: None };
        for i in 0..KEEP_LINES + 10 {
            r.push(format!("{i}"));
        }
        assert_eq!(r.lines.len(), KEEP_LINES);
        assert_eq!(r.lines[0], "10");
        assert_eq!(r.last_line(), Some(&*format!("{}", KEEP_LINES + 9)));
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: fake python is a shell script (#256)")]
    fn missing_python_is_an_error_not_a_panic() {
        let t = tmp("nopy");
        let mut cfg = fake(&t.0);
        cfg.python = t.0.join("nope");
        let mut s = Slot::default();
        assert!(s.start(&cfg, &["pad".into()], None).unwrap_err().contains("cannot start"));
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: fake python is a shell script (#256)")]
    fn pad_is_kept_running_and_restarted() {
        let t = tmp("pad");
        let cfg = fake(&t.0);
        let mut p = Procs::new(cfg.clone());
        let t0 = Instant::now();
        p.tick(t0);
        assert!(!p.pad.slot.running(), "not wanted, not started");
        p.pad.set(true);
        p.tick(t0);
        assert!(until(|| p.device()), "the fake pad makes its device");
        let first = p.pad.slot.run.as_ref().unwrap().lock().unwrap().pid;
        // It dies: the supervisor starts it again (after RESTART_AFTER).
        crate::platform::signal(first, 9);
        assert!(until(|| !p.pad.slot.running()));
        let _ = std::fs::remove_file(&cfg.devices); // SIGKILL left the fake device behind
        p.tick(Instant::now() + RESTART_AFTER);
        assert!(p.pad.slot.running());
        assert_eq!(p.pad.restarts, 1);
        assert_ne!(p.pad.slot.run.as_ref().unwrap().lock().unwrap().pid, first);
        assert!(until(|| p.device()));
        // Off: SIGTERM, and the device goes away.
        p.pad.set(false);
        assert!(until(|| !p.device() && !p.pad.slot.running()));
        assert!(p.pad.slot.view().lines.iter().any(|l| l == "gamepad removed"));
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: fake python is a shell script (#256)")]
    fn a_pad_started_elsewhere_is_left_alone() {
        let t = tmp("ext");
        let cfg = fake(&t.0);
        std::fs::write(&cfg.devices, format!("N: Name=\"{DEVICE_NAME}\"\n")).unwrap();
        let mut p = Procs::new(cfg);
        p.pad.set(true);
        p.tick(Instant::now());
        assert!(!p.pad.slot.running());
        assert!(p.pad.note.as_deref().unwrap().contains("outside laptrace"));
        assert!(p.view().pad.device);
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: fake python is a shell script (#256)")]
    fn a_pad_that_keeps_dying_is_given_up() {
        let t = tmp("crash");
        let mut cfg = fake(&t.0);
        // Every start crashes: point "pad" at the crash branch.
        let script = t.0.join("crash.sh");
        std::fs::write(&script, "#!/bin/sh\necho 'cannot bind 127.0.0.1:8429' >&2\nexit 1\n").unwrap();
        Command::new("chmod").arg("+x").arg(&script).status().unwrap();
        cfg.python = script;
        let mut p = Procs::new(cfg);
        p.pad.set(true);
        let mut now = Instant::now();
        for _ in 0..(MAX_QUICK_EXITS + 2) {
            p.tick(now);
            if let Some(r) = p.pad.slot.run.clone() {
                wait_exit(&r, Duration::from_secs(2));
                std::thread::sleep(Duration::from_millis(50)); // its stderr line
            }
            now += RESTART_AFTER;
        }
        assert!(!p.pad.wanted);
        assert!(p.pad.note.as_deref().unwrap().contains("keeps exiting"), "{:?}", p.pad.note);
        assert!(p.pad.note.as_deref().unwrap().contains("cannot bind"), "{:?}", p.pad.note);
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: fake python is a shell script (#256)")]
    fn bind_needs_the_pad_and_one_axis_at_a_time() {
        let t = tmp("bind");
        let cfg = fake(&t.0);
        let mut p = Procs::new(cfg.clone());
        assert_eq!(p.bind("steer", 30).unwrap_err(), "Turn the virtual pad on first.");
        std::fs::write(&cfg.devices, format!("N: Name=\"{DEVICE_NAME}\"\n")).unwrap();
        assert!(p.bind("wheel", 30).is_err());
        p.bind("throttle", 1000).unwrap();
        assert!(until(|| p.bind.view().lines.iter().any(|l| l == "args: bind --axis throttle --seconds 300")));
        assert_eq!(p.bind.view().label.as_deref(), Some("throttle"));
        assert!(p.bind("brake", 30).is_err());
        p.bind.stop(libc::SIGTERM);
        assert!(wait_exit(p.bind.run.as_ref().unwrap(), Duration::from_secs(3)));
        p.bind("brake", 30).unwrap();
        p.bind.stop(libc::SIGTERM);
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: fake python is a shell script (#256)")]
    fn preview_and_drive_args() {
        let t = tmp("live");
        let cfg = fake(&t.0);
        let mut p = Procs::new(cfg.clone());
        let model = cfg.models.join("2026-12-02/work/rl/ac-x.rl.pt").display().to_string();
        assert!(p.preview(Some("/etc/passwd")).is_err());
        assert!(p.preview(Some(&format!("{}/../x.rl.pt", cfg.models.display()))).is_err());
        p.preview(Some(&model)).unwrap();
        let want = format!("args: live --server http://localhost:1 --print-hz 4 --models {} --model {model}", cfg.models.display());
        assert!(until(|| p.live.view().lines.iter().any(|l| *l == want)), "{:?}", p.live.view().lines);
        assert!(p.drive(None, 60, &[]).is_err(), "preview still running");
        p.live.stop(libc::SIGTERM);
        assert!(wait_exit(p.live.run.as_ref().unwrap(), Duration::from_secs(3)));
        p.drive(None, 90, &["--pit-start"]).unwrap();
        let want = format!("args: live --server http://localhost:1 --arm --max-s 90 --wait-s 90 --pit-start --models {}", cfg.models.display());
        assert!(until(|| p.live.view().lines.iter().any(|l| *l == want)), "{:?}", p.live.view().lines);
        assert_eq!(p.live.view().label.as_deref(), Some("drive"));
        std::fs::write(&cfg.devices, format!("N: Name=\"{DEVICE_NAME}\"\n")).unwrap();
        assert!(p.bind("steer", 10).unwrap_err().contains("RL driver is running"));
        p.live.stop(libc::SIGTERM);
    }

    #[test]
    fn models_newest_first_with_their_folder() {
        let t = tmp("models");
        let root = t.0.join("models");
        let a = root.join("2026-11-30/work/rl");
        let b = root.join("2026-12-02/work/rl");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("ac-old.rl.pt"), b"x").unwrap();
        std::fs::write(a.join("ac-old.rl.json"), b"{}").unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(b.join("evo-new.rl.pt"), b"x").unwrap();
        std::fs::write(root.join("top.rl.pt"), b"x").unwrap();
        let m = list_models(&root);
        assert_eq!(m.len(), 3);
        assert!(m[0].mtime >= m[2].mtime);
        let old = m.iter().find(|x| x.combo == "ac-old").unwrap();
        assert_eq!(old.dir, "2026-11-30");
        assert_eq!(old.label, "2026-11-30 · ac-old");
        assert_eq!(m.last().unwrap().combo, "ac-old");
        assert_eq!(m.iter().find(|x| x.combo == "top").unwrap().label, "top");
        assert!(list_models(&t.0.join("missing")).is_empty());
    }

    #[test]
    fn ml_dir_from_env_exe_or_default() {
        let t = tmp("mldir");
        assert_eq!(find_ml_dir(Some("/x/ml".into()), None), PathBuf::from("/x/ml"));
        let repo = t.0.join("repo");
        std::fs::create_dir_all(repo.join("ml/laptrace_ml")).unwrap();
        std::fs::write(repo.join("ml/laptrace_ml/drive.py"), "").unwrap();
        assert_eq!(find_ml_dir(None, Some(repo.join("target/release/laptrace-server"))), repo.join("ml"));
        assert!(find_ml_dir(None, Some(t.0.join("elsewhere/bin/x"))).ends_with("laptrace/ml"));
    }
}
