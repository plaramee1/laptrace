//! RL driver setup checklist (#219): each one-time and per-drive step, detected
//! live, for the page's Setup tab (`GET /api/mldrive/setup`).
//!
//! | item | how it is detected |
//! | --- | --- |
//! | pad | the virtual pad's input device exists (`/proc/bus/input/devices`), and its event node was created before the game process started (node ctime vs the game's start time from `/proc/<pid>/stat`) |
//! | opened | a `winedevice.exe` process has the pad's event (or js) node open (`/proc/<pid>/fd`) |
//! | bound | a short steering sweep through the pad (`drive bind --axis steer`) while the game's reported steer is sampled: it must follow the sweep. Only with the car stationary in the pits ([`mlruns::calibrate_check`]); else "not checked". A calibration for the car counts as bound too. |
//! | calibrated | a stored calibration for the live game + car (mlruns.rs) |
//! | gearbox | EVO: the Automatic gearbox assist in EVO's own save, when the custom assist preset is in use (evoopts.rs). AC: `autoShifterOn` (physics @264). Else the page asks. |
//! | position | the car is in the pits (graphics `is_in_pit` or the player's `in_pitlane`), or the driver reports it within 3 m of the line |
//!
//! Probe roots for tests: `LAPTRACE_PROC` (default /proc), `LAPTRACE_DEV_INPUT`
//! (default /dev/input); the device list is mlproc's `LAPTRACE_INPUT_DEVICES`.

use crate::mlproc;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use laptrace_proto::{Game, Page};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The game executables whose start time the pad must predate.
pub const GAME_EXES: [&str; 2] = ["assettocorsaevo.exe", "acs.exe"];
/// Seconds of steering sweep for the bind check (mlproc clamps to 5 at least).
pub const CHECK_S: u64 = 6;
/// drive.py's default sweep: one full cycle every 3 s.
const SWEEP_PERIOD_S: f64 = 3.0;
const SAMPLE_EVERY: Duration = Duration::from_millis(50);
/// The game's steer must follow the sweep at least this well (correlation).
const FOLLOW_MIN: f64 = 0.6;
/// And move at least this much (peak to peak, in the game's units).
const MOVE_MIN: f64 = 0.05;
/// On the line: within this of it (the driver's take-over check).
const ON_LINE_M: f32 = 3.0;
/// The pad's node must predate the game by this much: a pad made in the same
/// second as the game started is not trusted to have been seen.
const BEFORE_SLACK_S: f64 = 0.0;

#[derive(Clone, Debug)]
pub struct Roots {
    pub proc_: PathBuf,
    pub dev: PathBuf,
    pub devices: PathBuf,
}

impl Roots {
    pub fn from_env(devices: PathBuf) -> Roots {
        let env = |k: &str, d: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map_or_else(|| PathBuf::from(d), PathBuf::from);
        Roots { proc_: env("LAPTRACE_PROC", "/proc"), dev: env("LAPTRACE_DEV_INPUT", "/dev/input"), devices }
    }
}

// ---------------------------------------------------------------- probes

/// The pad's handler nodes (`event27`, `js3`) from the device list.
pub fn pad_nodes(devices: &str) -> Vec<String> {
    let want = format!("N: Name=\"{}\"", mlproc::DEVICE_NAME);
    for block in devices.split("\n\n") {
        if !block.lines().any(|l| l.trim() == want) {
            continue;
        }
        return block
            .lines()
            .find_map(|l| l.trim().strip_prefix("H: Handlers="))
            .map(|h| h.split_whitespace().filter(|x| x.starts_with("event") || x.starts_with("js")).map(String::from).collect())
            .unwrap_or_default();
    }
    Vec::new()
}

/// Seconds since the epoch a process started: `/proc/<pid>/stat` field 22
/// (clock ticks since boot, 100 per second) plus `btime` from `/proc/stat`.
pub fn start_time(stat: &str, btime: u64) -> Option<f64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let ticks: u64 = rest.split_whitespace().nth(19)?.parse().ok()?;
    Some(btime as f64 + ticks as f64 / 100.0)
}

pub fn btime(proc_stat: &str) -> Option<u64> {
    proc_stat.lines().find_map(|l| l.strip_prefix("btime ")).and_then(|v| v.trim().parse().ok())
}

fn basename(s: &str) -> &str {
    s.rsplit(['/', '\\']).next().unwrap_or(s)
}

/// Is this command line one of the games? Any of the first arguments' base
/// name (Wine runs the game as `…\acs.exe`, behind a preloader).
pub fn is_game_cmdline(args: &[&str]) -> bool {
    args.iter().take(3).any(|a| GAME_EXES.iter().any(|g| basename(a).eq_ignore_ascii_case(g)))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Holder {
    pub pid: u32,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    /// The earliest start (unix s) of a running game process.
    pub game_start: Option<f64>,
    pub game_name: Option<String>,
    /// Processes with one of the pad's nodes open.
    pub holders: Vec<Holder>,
}

/// One pass over `/proc`: the game's start time and who has the pad open.
pub fn scan_proc(proc_: &Path, nodes: &[PathBuf]) -> Scan {
    let mut s = Scan::default();
    let bt = std::fs::read_to_string(proc_.join("stat")).ok().as_deref().and_then(btime).unwrap_or(0);
    let Ok(rd) = std::fs::read_dir(proc_) else { return s };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        let dir = e.path();
        let cmd = std::fs::read(dir.join("cmdline")).unwrap_or_default();
        let args: Vec<&str> = cmd.split(|b| *b == 0).filter_map(|a| std::str::from_utf8(a).ok()).filter(|a| !a.is_empty()).collect();
        if is_game_cmdline(&args) {
            if let Some(t) = std::fs::read_to_string(dir.join("stat")).ok().and_then(|st| start_time(&st, bt)) {
                if s.game_start.is_none_or(|g| t < g) {
                    s.game_start = Some(t);
                    s.game_name = args.iter().take(3).map(|a| basename(a)).find(|a| GAME_EXES.iter().any(|g| a.eq_ignore_ascii_case(g))).map(String::from);
                }
            }
        }
        if nodes.is_empty() {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(dir.join("fd")) else { continue };
        if fds.flatten().any(|fd| std::fs::read_link(fd.path()).is_ok_and(|t| nodes.contains(&t))) {
            let comm = std::fs::read_to_string(dir.join("comm")).unwrap_or_default().trim().to_string();
            let name = args.first().map(|a| basename(a).to_string()).filter(|n| n.to_ascii_lowercase().contains("winedevice")).unwrap_or(comm);
            s.holders.push(Holder { pid, name });
        }
    }
    s.holders.sort_by_key(|h| h.pid);
    s
}

pub fn is_wine_device(h: &Holder) -> bool {
    h.name.to_ascii_lowercase().contains("winedevice")
}

/// When the node was made (ctime, unix s).
fn node_time(p: &Path) -> Option<f64> {
    crate::platform::node_time(&std::fs::metadata(p).ok()?)
}

// ---------------------------------------------------------------- bind check

/// How well the game's steer follows the pad's sweep `sin(2π t / period)`:
/// the best correlation over a lag of up to one period (the sweep's own start
/// is not known to the millisecond). (correlation, peak to peak).
pub fn follow_score(samples: &[(f64, f64)], period: f64) -> (f64, f64) {
    let vals: Vec<f64> = samples.iter().map(|s| s.1).collect();
    let (lo, hi) = vals.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)));
    let ptp = if vals.is_empty() { 0.0 } else { hi - lo };
    if samples.len() < 10 || ptp <= 0.0 {
        return (0.0, ptp.max(0.0));
    }
    let mut best = f64::NEG_INFINITY;
    for k in 0..40 {
        let lag = period * k as f64 / 40.0;
        let ref_: Vec<f64> = samples.iter().map(|(t, _)| (2.0 * std::f64::consts::PI * (t - lag) / period).sin()).collect();
        best = best.max(corr(&vals, &ref_));
    }
    (best, ptp)
}

fn corr(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        sab += (x - ma) * (y - mb);
        saa += (x - ma).powi(2);
        sbb += (y - mb).powi(2);
    }
    if saa <= 0.0 || sbb <= 0.0 {
        0.0
    } else {
        sab / (saa * sbb).sqrt()
    }
}

pub fn follows(score: (f64, f64)) -> bool {
    score.0 >= FOLLOW_MIN && score.1 >= MOVE_MIN
}

#[derive(Clone, Debug, Serialize)]
pub struct BindCheck {
    pub game: String,
    pub car: String,
    /// unix s.
    pub at: u64,
    pub running: bool,
    pub ok: Option<bool>,
    pub detail: String,
}

fn bind_check() -> &'static Mutex<Option<BindCheck>> {
    static S: OnceLock<Mutex<Option<BindCheck>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

// ---------------------------------------------------------------- checklist

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum State_ {
    Ok,
    Bad,
    /// Could not be checked now (no game, car moving…).
    Unknown,
    /// Running now (the bind check).
    Checking,
    /// Not detectable: the page asks.
    Ask,
}

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub key: &'static str,
    pub label: &'static str,
    pub state: State_,
    pub detail: String,
    /// What to do when it is not ticked.
    pub fix: Option<String>,
}

fn item(key: &'static str, label: &'static str, state: State_, detail: impl Into<String>, fix: Option<&str>) -> Item {
    let ok = state == State_::Ok;
    Item { key, label, state, detail: detail.into(), fix: if ok { None } else { fix.map(String::from) } }
}

/// What the checklist is made from, gathered without locks held.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub device: bool,
    pub node_time: Option<f64>,
    pub scan: Scan,
    /// Telemetry live: game name and car.
    pub game: Option<String>,
    pub car: Option<String>,
    /// mlruns::calibrate_check's refusal, None = stationary in the pits.
    pub not_still: Option<String>,
    pub in_pits: bool,
    pub speed_kmh: f32,
    pub driver_offset_m: Option<f32>,
    /// Axes of the stored calibration for this car, None = none stored.
    pub calib_axes: Option<Vec<String>>,
    /// Automatic gearbox: (on, where it was read).
    pub gearbox: Option<(bool, &'static str)>,
    /// Why the gearbox could not be read (EVO not on its custom preset…).
    pub gearbox_note: Option<String>,
    pub bind: Option<BindCheck>,
}

pub fn checklist(f: &Facts) -> Vec<Item> {
    let mut out = Vec::new();
    // 1. The pad, and before the game.
    let pad = if !f.device {
        item("pad", "Virtual pad on, before the game", State_::Bad, "No virtual pad.", Some("Turn the pad on, then (re)start the game: games only see pads present at launch."))
    } else {
        match (f.scan.game_start, f.node_time) {
            (Some(g), Some(n)) if n + BEFORE_SLACK_S < g => item("pad", "Virtual pad on, before the game", State_::Ok, format!("On, {} before the game started.", ago(g - n)), None),
            (Some(g), Some(n)) => item("pad", "Virtual pad on, before the game", State_::Bad, format!("On, but made {} after the game started: the game cannot see it.", ago(n - g)), Some("Quit the game and start it again (the pad stays on).")),
            (None, _) => item("pad", "Virtual pad on, before the game", State_::Ok, "On. No game running.", None),
            (Some(_), None) => item("pad", "Virtual pad on, before the game", State_::Unknown, "On; could not read when it was made.", Some("If the game was started first, restart the game.")),
        }
    };
    out.push(pad);
    // 2. The game has it open.
    let wine: Vec<&Holder> = f.scan.holders.iter().filter(|h| is_wine_device(h)).collect();
    let others: Vec<String> = f.scan.holders.iter().filter(|h| !is_wine_device(h)).map(|h| h.name.clone()).collect();
    let also = if others.is_empty() { String::new() } else { format!(" Also open in: {}.", others.join(", ")) };
    out.push(if !f.device {
        item("opened", "Game has the pad open", State_::Unknown, "No pad.", Some("Turn the pad on first."))
    } else if !wine.is_empty() {
        item("opened", "Game has the pad open", State_::Ok, format!("Open in {} (pid {}).{also}", wine[0].name, wine[0].pid), None)
    } else if f.scan.game_start.is_none() {
        item("opened", "Game has the pad open", State_::Unknown, format!("No game running.{also}"), Some("Start the game after the pad."))
    } else {
        item("opened", "Game has the pad open", State_::Bad, format!("The game is running but has not opened the pad.{also}"), Some("Steam → the game → Properties → Controller → Disable Steam Input, then restart the game with the pad on."))
    });
    // 3. Bound: the game's steer follows a sweep.
    let fix_bind = "Bind it: Controls → GAMEPAD tab (EVO) or Controls → Wheel (Content Manager), the Steering/Throttle/Brakes buttons below. Then Check with the car stopped in the pits.";
    let same_car = |b: &BindCheck| f.game.as_deref() == Some(b.game.as_str()) && f.car.as_deref() == Some(b.car.as_str());
    let calib_steer = f.calib_axes.as_ref().is_some_and(|a| a.iter().any(|x| x == "steer"));
    out.push(match f.bind.as_ref() {
        Some(b) if b.running => item("bound", "Pad bound in the game", State_::Checking, "Steering moving through the pad, watching the game's steer…", None),
        Some(b) if same_car(b) && b.ok == Some(true) => item("bound", "Pad bound in the game", State_::Ok, b.detail.clone(), None),
        Some(b) if same_car(b) && b.ok == Some(false) => item("bound", "Pad bound in the game", State_::Bad, b.detail.clone(), Some(fix_bind)),
        _ if calib_steer => item("bound", "Pad bound in the game", State_::Ok, "The calibration for this car shows the game follows the pad.", None),
        _ if f.game.is_none() => item("bound", "Pad bound in the game", State_::Unknown, "Not checked: no game live.", Some(fix_bind)),
        _ => match &f.not_still {
            Some(why) => item("bound", "Pad bound in the game", State_::Unknown, format!("Not checked: {}", lower_first(why)), Some(fix_bind)),
            None => item("bound", "Pad bound in the game", State_::Unknown, "Not checked yet. Car stopped in the pits: press Check.", Some(fix_bind)),
        },
    });
    // 4. Calibrated for this car.
    out.push(match (&f.car, &f.calib_axes) {
        (None, _) => item("calibrated", "Calibrated for this car", State_::Unknown, "No game live.", Some("Calibrate below with the car stopped in the pits.")),
        (Some(c), Some(a)) if !a.is_empty() => item("calibrated", "Calibrated for this car", State_::Ok, format!("{c}: {}.", a.join(", ")), None),
        (Some(c), _) => item("calibrated", "Calibrated for this car", State_::Bad, format!("No calibration for {c}."), Some("Car stopped in the pits: Calibrate below, then Use this calibration on its run.")),
    });
    // 5. Automatic gearbox.
    let fix_gear = if f.game.as_deref() == Some("evo") {
        "EVO: Assists → Automatic gearbox on (Custom preset), or tick it in the EVO launcher."
    } else {
        "Turn the automatic gearbox on in the game's assists (AC: Content Manager → Assists)."
    };
    out.push(match f.gearbox {
        Some((true, from)) => item("gearbox", "Automatic gearbox on", State_::Ok, format!("On ({from})."), None),
        Some((false, from)) => item("gearbox", "Automatic gearbox on", State_::Bad, format!("Off ({from})."), Some(fix_gear)),
        None => item("gearbox", "Automatic gearbox on", State_::Ask, f.gearbox_note.clone().unwrap_or_else(|| "Cannot be read from here.".into()), Some(fix_gear)),
    });
    // 6. In the pits or on the line.
    out.push(if f.game.is_none() {
        item("position", "Car in the pits or on the line", State_::Unknown, "No game live.", Some("Practice session, alone: stop in the pit box, or drive onto the racing line."))
    } else if f.in_pits {
        item("position", "Car in the pits or on the line", State_::Ok, if f.speed_kmh < 2.0 { "In the pits, stopped.".to_string() } else { format!("In the pits, {:.0} km/h.", f.speed_kmh) }, None)
    } else if let Some(o) = f.driver_offset_m.filter(|o| o.abs() <= ON_LINE_M) {
        item("position", "Car in the pits or on the line", State_::Ok, format!("On the line ({o:+.1} m)."), None)
    } else if let Some(o) = f.driver_offset_m {
        item("position", "Car in the pits or on the line", State_::Bad, format!("{:.1} m off the line.", o.abs()), Some("Drive into the pits, or onto the racing line (within 3 m)."))
    } else {
        item("position", "Car in the pits or on the line", State_::Unknown, "On track; how far from the line is only known while Preview or the driver runs.", Some("Drive into the pits (Start from the pits), or start Preview to see the offset."))
    });
    out
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default()
}

fn ago(s: f64) -> String {
    let s = s.max(0.0);
    if s < 90.0 {
        format!("{s:.0} s")
    } else if s < 5400.0 {
        format!("{:.0} min", s / 60.0)
    } else {
        format!("{:.1} h", s / 3600.0)
    }
}

// ---------------------------------------------------------------- gathering

/// EVO's Automatic gearbox from its own assist save (only when the custom
/// preset is the one in use: otherwise the file is not what EVO drives with).
fn evo_gearbox(db: &Path) -> Result<bool, String> {
    let saved = crate::evolaunch::Dirs::new(db).saved;
    let rd = |rel: &str| std::fs::read(saved.join(rel)).ok();
    let st = crate::evoopts::assist_state(rd(crate::evoopts::ASSIST_FILE).as_deref(), rd(crate::evoopts::ASSIST_CURRENT).as_deref());
    if let Some(n) = st.note.filter(|_| !st.writable) {
        return Err(n);
    }
    st.values.iter().find(|a| a.key == "gearbox").map(|a| a.value == 1).ok_or_else(|| "EVO's assist save has no gearbox setting.".into())
}

/// AC's `autoShifterOn` (physics @264).
fn ac_auto_shifter(raw: &[u8]) -> Option<bool> {
    raw.get(264..268).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) != 0)
}

fn gather(app: &crate::App) -> Facts {
    let mut f = Facts::default();
    let (devices, db) = {
        let p = mlproc::procs().lock().unwrap();
        (p.cfg.devices.clone(), app.db_path.clone())
    };
    let roots = Roots::from_env(devices);
    let list = std::fs::read_to_string(&roots.devices).unwrap_or_default();
    f.device = list.contains(&format!("Name=\"{}\"", mlproc::DEVICE_NAME));
    let nodes: Vec<PathBuf> = pad_nodes(&list).iter().map(|n| roots.dev.join(n)).collect();
    f.node_time = nodes.iter().find(|n| n.file_name().is_some_and(|x| x.to_string_lossy().starts_with("event"))).and_then(|n| node_time(n));
    f.scan = scan_proc(&roots.proc_, &nodes);
    let mut ac_shift = None;
    {
        let l = app.live.lock().unwrap();
        let connected = l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) && l.physics.is_some() && l.graphics.is_some();
        if connected {
            f.game = Some(l.game.map(Game::name).unwrap_or("ac").to_string());
            f.car = l.statics.as_ref().map(|s| s.car.clone()).filter(|c| !c.is_empty());
        }
        let g = l.graphics.as_ref();
        let player_in_lane = l.cars.as_ref().and_then(|c| c.cars.iter().find(|x| !x.ai && !x.remote)).is_some_and(|c| c.in_pitlane);
        f.in_pits = g.is_some_and(|g| g.is_in_pit != 0) || player_in_lane;
        f.speed_kmh = l.physics.as_ref().map_or(0.0, |p| p.speed_kmh);
        f.not_still = crate::mlruns::calibrate_check(connected, g.map_or(0, |g| g.status), f.in_pits, f.speed_kmh);
        if connected && l.game.is_none_or(|g| g == Game::Ac) {
            ac_shift = ac_auto_shifter(&l.raw[Page::Physics as usize - 1]);
        }
    }
    f.driver_offset_m = crate::mldrive::driver_now().and_then(|d| d.offset_m);
    if let (Some(g), Some(c)) = (&f.game, &f.car) {
        if let Ok(conn) = crate::store::open(&db) {
            f.calib_axes = crate::mlruns::get_calib(&conn, g, c).map(|v| {
                crate::mlruns::AXES.iter().filter(|a| v.get(**a).is_some_and(|x| !x.is_null())).map(|a| a.to_string()).collect()
            });
        }
    }
    let evo = f.game.as_deref() == Some("evo") || (f.game.is_none() && f.scan.game_name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(GAME_EXES[0])));
    if evo {
        match evo_gearbox(&db) {
            Ok(on) => f.gearbox = Some((on, "EVO's assist save")),
            Err(e) => f.gearbox_note = Some(e),
        }
    } else if let Some(on) = ac_shift {
        f.gearbox = Some((on, "the game reports"));
    } else {
        f.gearbox_note = Some("No game live: cannot read it.".into());
    }
    f.bind = bind_check().lock().unwrap().clone();
    f
}

// ---------------------------------------------------------------- http

#[derive(Serialize)]
pub struct SetupView {
    pub game: Option<String>,
    pub car: Option<String>,
    pub items: Vec<Item>,
    /// The bind check may start now (car stationary in the pits, pad on).
    pub can_check: bool,
    pub check_s: u64,
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/mldrive/setup", get(view_http)).route("/api/mldrive/setup/bindcheck", post(bindcheck_http))
}

async fn view_http(State(app): State<crate::Shared>) -> Result<Json<SetupView>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let f = gather(&app);
        let busy = f.bind.as_ref().is_some_and(|b| b.running);
        Json(SetupView { can_check: f.device && f.not_still.is_none() && !busy, items: checklist(&f), game: f.game, car: f.car, check_s: CHECK_S })
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// Sweep the steering through the pad for a few seconds and watch the game's
/// steer. Refused unless the car is stationary in the pits.
async fn bindcheck_http(State(app): State<crate::Shared>) -> Result<Json<BindCheck>, (StatusCode, String)> {
    let (game, car, refuse) = {
        let l = app.live.lock().unwrap();
        let connected = l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) && l.physics.is_some() && l.graphics.is_some();
        let g = l.graphics.as_ref();
        let lane = l.cars.as_ref().and_then(|c| c.cars.iter().find(|x| !x.ai && !x.remote)).is_some_and(|c| c.in_pitlane);
        let refuse = crate::mlruns::calibrate_check(connected, g.map_or(0, |g| g.status), g.is_some_and(|g| g.is_in_pit != 0) || lane, l.physics.as_ref().map_or(0.0, |p| p.speed_kmh));
        (l.game.map(Game::name).unwrap_or("ac").to_string(), l.statics.as_ref().map(|s| s.car.clone()).unwrap_or_default(), refuse)
    };
    if let Some(why) = refuse {
        return Err((StatusCode::CONFLICT, why));
    }
    let prev = {
        let mut b = bind_check().lock().unwrap();
        if b.as_ref().is_some_and(|b| b.running) {
            return Err((StatusCode::CONFLICT, "Already checking.".into()));
        }
        b.replace(BindCheck { game, car, at: now_s(), running: true, ok: None, detail: String::new() })
    };
    let started = tokio::task::spawn_blocking(|| mlproc::procs().lock().unwrap().bind("steer", CHECK_S))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
    if let Err(e) = started {
        *bind_check().lock().unwrap() = prev;
        return Err((StatusCode::CONFLICT, e));
    }
    tokio::spawn(async move {
        let t0 = Instant::now();
        let mut samples = Vec::new();
        let mut moved = false;
        while t0.elapsed() < Duration::from_secs(CHECK_S) {
            tokio::time::sleep(SAMPLE_EVERY).await;
            let l = app.live.lock().unwrap();
            if let Some(p) = l.physics.as_ref() {
                samples.push((t0.elapsed().as_secs_f64(), p.steer as f64));
                moved |= p.speed_kmh > 2.0;
            }
        }
        let score = follow_score(&samples, SWEEP_PERIOD_S);
        let ok = follows(score) && !moved;
        let detail = if moved {
            "The car moved during the check: stop in the pits and check again.".to_string()
        } else if ok {
            format!("The game's steering followed the sweep (match {:.2}).", score.0)
        } else if score.1 < MOVE_MIN {
            "The game's steering did not move with the pad: not bound (or another controls preset is loaded).".to_string()
        } else {
            format!("The game's steering moved but did not follow the sweep (match {:.2}).", score.0)
        };
        let mut b = bind_check().lock().unwrap();
        if let Some(b) = b.as_mut() {
            b.running = false;
            b.ok = if moved { None } else { Some(ok) };
            b.detail = detail;
            b.at = now_s();
        }
    });
    Ok(Json(bind_check().lock().unwrap().clone().expect("just set")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICES: &str = "I: Bus=0003 Vendor=346e Product=0006\nN: Name=\"Gudsen MOZA R9 Base\"\nH: Handlers=event5 js0\n\nI: Bus=0003 Vendor=045e Product=028e Version=0114\nN: Name=\"laptrace RL driver\"\nP: Phys=\nH: Handlers=event27 js3 \nB: EV=b\n";

    #[test]
    fn finds_the_pads_nodes() {
        assert_eq!(pad_nodes(DEVICES), vec!["event27", "js3"]);
        assert!(pad_nodes("N: Name=\"other\"\nH: Handlers=event1\n").is_empty());
    }

    #[test]
    fn process_start_time() {
        // comm with a space and a ')' in it; field 22 = 12345 ticks.
        let stat = "4242 (wine (x) dev) S 1 4242 4242 0 -1 4194560 100 0 0 0 0 0 0 0 20 0 1 0 12345 1000 10";
        assert_eq!(start_time(stat, 1_700_000_000), Some(1_700_000_123.45));
        assert_eq!(btime("cpu 1 2 3\nbtime 1700000000\nprocesses 9\n"), Some(1_700_000_000));
    }

    #[test]
    fn game_command_lines() {
        assert!(is_game_cmdline(&["C:\\Program Files\\AC EVO\\AssettoCorsaEVO.exe"]));
        assert!(is_game_cmdline(&["/home/user/.steam/wine64-preloader", "Z:\\steam\\assettocorsa\\acs.exe"]));
        assert!(!is_game_cmdline(&["/usr/bin/pacs.exe"]));
        assert!(!is_game_cmdline(&["pgrep", "-f", "acs.exe|x"]));
    }

    #[cfg(unix)] // /proc/<pid>/fd symlinks
    fn fake_proc(root: &Path, pid: u32, args: &[&str], comm: &str, ticks: u64, fd_to: Option<&Path>) {
        let d = root.join(pid.to_string());
        std::fs::create_dir_all(d.join("fd")).unwrap();
        std::fs::write(d.join("cmdline"), args.join("\0") + "\0").unwrap();
        std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
        std::fs::write(d.join("stat"), format!("{pid} ({comm}) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {ticks} 1 1")).unwrap();
        if let Some(t) = fd_to {
            std::os::unix::fs::symlink(t, d.join("fd/7")).unwrap();
        }
    }

    #[test]
    #[cfg(unix)] // fake_proc
    fn scans_proc_for_the_game_and_the_pads_holders() {
        let root = std::env::temp_dir().join(format!("mlsetup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("stat"), "btime 1000\n").unwrap();
        let node = PathBuf::from("/dev/input/event27");
        fake_proc(&root, 10, &["C:\\x\\AssettoCorsaEVO.exe"], "AssettoCorsaEVO", 5000, None);
        fake_proc(&root, 11, &["C:\\windows\\system32\\winedevice.exe"], "winedevice.exe", 4000, Some(&node));
        fake_proc(&root, 12, &["/usr/bin/steam"], "steam", 100, Some(&node));
        fake_proc(&root, 13, &["/usr/bin/bash"], "bash", 100, Some(Path::new("/dev/null")));
        let s = scan_proc(&root, &[node]);
        assert_eq!(s.game_start, Some(1050.0));
        assert_eq!(s.game_name.as_deref(), Some("AssettoCorsaEVO.exe"));
        assert_eq!(s.holders, vec![Holder { pid: 11, name: "winedevice.exe".into() }, Holder { pid: 12, name: "steam".into() }]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn sweep(lag: f64, gain: f64, noise: f64) -> Vec<(f64, f64)> {
        (0..120).map(|i| {
            let t = i as f64 * 0.05;
            (t, gain * (2.0 * std::f64::consts::PI * (t - lag) / 3.0).sin() + noise * ((i * 7919 % 13) as f64 / 13.0 - 0.5))
        }).collect()
    }

    #[test]
    fn steer_following_the_sweep_counts_as_bound() {
        assert!(follows(follow_score(&sweep(0.4, 0.8, 0.05), 3.0)));
        assert!(follows(follow_score(&sweep(1.1, 0.3, 0.0), 3.0)));
        // Not moving, or moving on its own.
        assert!(!follows(follow_score(&sweep(0.0, 0.0, 0.01), 3.0)));
        let wander: Vec<(f64, f64)> = (0..120).map(|i| (i as f64 * 0.05, if i < 60 { 0.2 } else { -0.2 })).collect();
        let s = follow_score(&wander, 3.0);
        assert!(!follows(s), "{s:?}");
        assert!(!follows(follow_score(&[], 3.0)));
    }

    fn state(items: &[Item], key: &str) -> State_ {
        items.iter().find(|i| i.key == key).unwrap().state.clone()
    }

    #[test]
    fn checklist_from_facts() {
        // Nothing on.
        let f = Facts::default();
        let c = checklist(&f);
        assert_eq!(c.len(), 6);
        assert_eq!(state(&c, "pad"), State_::Bad);
        assert_eq!(state(&c, "opened"), State_::Unknown);
        assert_eq!(state(&c, "position"), State_::Unknown);
        assert!(c[0].fix.is_some());

        // Pad made after the game: bad; not opened by Wine.
        let mut f = Facts { device: true, node_time: Some(2000.0), game: Some("evo".into()), car: Some("ferrari_296".into()), ..Facts::default() };
        f.scan.game_start = Some(1500.0);
        f.scan.holders = vec![Holder { pid: 5, name: "steam".into() }];
        f.not_still = Some("The car is moving (80 km/h): stop in the pits first.".into());
        let c = checklist(&f);
        assert_eq!(state(&c, "pad"), State_::Bad);
        assert_eq!(state(&c, "opened"), State_::Bad);
        assert!(c[1].detail.contains("steam"));
        assert_eq!(state(&c, "bound"), State_::Unknown);
        assert!(c[2].detail.starts_with("Not checked"));
        assert_eq!(state(&c, "calibrated"), State_::Bad);
        assert_eq!(state(&c, "gearbox"), State_::Ask);
        assert_eq!(state(&c, "position"), State_::Unknown);

        // All good.
        f.node_time = Some(1000.0);
        f.scan.holders.push(Holder { pid: 9, name: "winedevice.exe".into() });
        f.calib_axes = Some(vec!["steer".into(), "gas".into()]);
        f.gearbox = Some((true, "EVO's assist save"));
        f.in_pits = true;
        f.not_still = None;
        let c = checklist(&f);
        for i in &c {
            assert_eq!(i.state, State_::Ok, "{i:?}");
            assert!(i.fix.is_none());
        }

        // A failed bind check for this car wins over the calibration.
        f.bind = Some(BindCheck { game: "evo".into(), car: "ferrari_296".into(), at: 0, running: false, ok: Some(false), detail: "did not move".into() });
        assert_eq!(state(&checklist(&f), "bound"), State_::Bad);
        // Another car's check does not count.
        f.bind.as_mut().unwrap().car = "other".into();
        assert_eq!(state(&checklist(&f), "bound"), State_::Ok);
        // On track, the driver says 1.2 m off the line.
        f.in_pits = false;
        f.driver_offset_m = Some(1.2);
        assert_eq!(state(&checklist(&f), "position"), State_::Ok);
        f.driver_offset_m = Some(-7.0);
        assert_eq!(state(&checklist(&f), "position"), State_::Bad);
    }

    #[test]
    fn ac_auto_shifter_at_264() {
        let mut raw = vec![0u8; 300];
        assert_eq!(ac_auto_shifter(&raw), Some(false));
        raw[264] = 1;
        assert_eq!(ac_auto_shifter(&raw), Some(true));
        assert_eq!(ac_auto_shifter(&raw[..200]), None);
    }
}
