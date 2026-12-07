//! Health page (#102): is every part of laptrace working, and if not, the
//! one-line fix.
//!
//! GET /api/health runs every check at once, each with its own short timeout,
//! and answers within ~3 s even when a part hangs. Results are kept for 2 s so
//! the header dot and the health page polling together cost one round.
//!
//! Checks: game data (which game, bridge version, packet age, and the EVO
//! launch-option hint when a game runs without the bridge), the recording
//! state (#66), laptrace-voice (Kokoro + Whisper, GET /health), Ollama for the
//! debrief (GET /api/tags, and is the model pulled), the shakers, push-to-talk
//! (wheel device and microphone), the pit-wall launcher service, the newest
//! backup and the free disk space.
//!
//! Each `*_check` below is a pure function of what was probed, so the wording
//! and the verdicts are tested without the services.

use axum::extract::State;
use axum::Json;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long one probe may take before it counts as down.
const PROBE: Duration = Duration::from_secs(3);
/// Results are reused this long (the dot and the page poll every 5 s).
const CACHE: Duration = Duration::from_secs(2);
/// Packets older than this mean no game data.
const FRESH: Duration = Duration::from_secs(2);
const DISK_WARN: u64 = 10 << 30;
const DISK_DOWN: u64 = 2 << 30;

/// EVO's Steam launch options that start the bridge: `PROTON_REMOTE_DEBUG_CMD` names the
/// bridge inside EVO's Proton prefix, so it follows LAPTRACE_STEAM_LIBRARY.
pub fn evo_launch() -> String {
    let bridge = crate::evomods::steamapps_dir().join("compatdata/3058630/pfx/drive_c/laptrace/laptrace-bridge.exe");
    format!("PROTON_REMOTE_DEBUG_CMD='{} --game evo --wait-for AssettoCorsaEVO.exe' PROTON_ENABLE_WAYLAND=1 %command%", bridge.display())
}

/// The launch-option line for ACC or AC Rally (bridgecheck.rs), keeping the current options.
fn bridge_line(game: &str) -> String {
    crate::bridgecheck::line_for(game)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Turned off or not in use (no game running): nothing to fix.
    Off,
    Ok,
    Warn,
    Down,
}

#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub id: &'static str,
    pub name: &'static str,
    pub state: Level,
    pub detail: String,
    /// The one-line fix, when something is wrong.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// A page of this site where it is set up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<&'static str>,
}

impl Check {
    pub(crate) fn new(id: &'static str, name: &'static str, state: Level, detail: impl Into<String>) -> Check {
        Check { id, name, state, detail: detail.into(), fix: None, link: None }
    }
    pub(crate) fn fix(mut self, f: impl Into<String>) -> Check {
        self.fix = Some(f.into());
        self
    }
    fn link(mut self, l: &'static str) -> Check {
        self.link = Some(l);
        self
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Health {
    /// The worst state among the checks.
    pub state: Level,
    pub checks: Vec<Check>,
}

// ---------------------------------------------------------------- verdicts

pub(crate) fn ago(secs: f64) -> String {
    if secs < 60.0 {
        format!("{secs:.1} s ago")
    } else if secs < 3600.0 {
        format!("{} min ago", (secs / 60.0).round())
    } else if secs < 48.0 * 3600.0 {
        format!("{} h ago", (secs / 3600.0).round())
    } else {
        format!("{} days ago", (secs / 86400.0).floor())
    }
}

fn game_label(g: &str) -> &'static str {
    match g {
        "ac" => "AC",
        "acc" => "ACC",
        "evo" => "AC EVO",
        "rally" => "AC Rally",
        _ => "game",
    }
}

/// What the server last heard from the game, and which game is running on the game PC.
#[derive(Clone, Debug, Default)]
pub struct GameProbe {
    /// Game of the last packet ("ac", "acc", "evo").
    pub game: Option<&'static str>,
    pub age: Option<Duration>,
    pub bridge: Option<u8>,
    /// Cars-page layout, when the CSP app sent one recently.
    pub csp: Option<i32>,
    /// The CSP app's cars page arrived recently (AC only).
    pub cars_fresh: bool,
    /// Game found among the PC's processes ("ac", "acc", "evo").
    pub running: Option<&'static str>,
}

pub fn game_check(p: &GameProbe) -> Check {
    let c = |s, d: String| Check::new("game", "Game data", s, d);
    let fresh = p.age.is_some_and(|a| a < FRESH);
    if let (true, Some(g)) = (fresh, p.game) {
        let mut parts = vec![game_label(g).to_string()];
        if let Some(b) = p.bridge {
            parts.push(format!("bridge v{b}"));
        }
        if let Some(v) = p.csp {
            parts.push(format!("in-game app v{v}"));
        }
        parts.push(format!("last packet {}", ago(p.age.unwrap_or_default().as_secs_f64())));
        let detail = parts.join(" · ");
        let warnings = crate::versions::warnings(p.bridge, p.csp);
        if let Some(w) = warnings.first() {
            return c(Level::Warn, detail).fix(w.clone());
        }
        if g == "ac" && !p.cars_fresh {
            return c(Level::Warn, format!("{detail} · in-game app not sending (no car list or setup)"))
                .fix("Restart AC with CSP on; the deploy installs the laptrace app into CSP");
        }
        return c(Level::Ok, detail);
    }
    let last = p.age.map(|a| format!(" (last packet {})", ago(a.as_secs_f64()))).unwrap_or_default();
    match p.running {
        Some("evo") => c(Level::Down, format!("AC EVO is running but no data is arriving{last}"))
            .fix(format!("Bridge not started: set EVO's Steam launch options to {}", evo_launch())),
        Some("ac") => c(Level::Down, format!("AC is running but no data is arriving{last}"))
            .fix("Bridge not running: quit and restart Content Manager, which starts it"),
        Some("acc") => c(Level::Down, format!("ACC is running but no data is arriving{last}"))
            .fix(format!("Bridge not started: set ACC's Steam launch options to {}", bridge_line("acc"))),
        Some("rally") => c(Level::Down, format!("AC Rally is running but no data is arriving{last}"))
            .fix(format!("Bridge not started: set AC Rally's Steam launch options to {}", bridge_line("rally"))),
        _ => c(Level::Off, format!("No game running{last}")),
    }
}

pub fn recording_check(paused: bool, skip: Option<&str>) -> Check {
    let c = |s, d: &str| Check::new("recording", "Recording", s, d).link("#/pitwall");
    if paused {
        c(Level::Warn, "Paused by hand: laps are not saved").fix("Click the REC chip on the pit wall to resume")
    } else if let Some(r) = skip {
        c(Level::Off, r)
    } else {
        c(Level::Ok, "Laps are saved")
    }
}

/// `probe`: the voice sidecar's GET /health (status, body) or why it failed.
pub fn voice_check(probe: &Result<(u16, Vec<u8>), String>) -> Check {
    let c = |s, d: String| Check::new("voice", "Voice (Kokoro + Whisper)", s, d);
    // Windows: start-laptrace.ps1 runs the voice beside the server (#256, #263).
    let restart = if crate::platform::HAS_SYSTEMD {
        "systemctl --user restart laptrace-voice"
    } else {
        r"Restart laptrace (Start menu > laptrace); its log is %LOCALAPPDATA%\laptrace\voice.log"
    };
    let body = match probe {
        Ok((200, b)) => serde_json::from_slice::<serde_json::Value>(b).unwrap_or_default(),
        Ok((code, _)) => return c(Level::Down, format!("laptrace-voice answered HTTP {code}")).fix(restart),
        Err(e) => return c(Level::Down, format!("laptrace-voice not answering: {e}")).fix(restart),
    };
    if body["ok"] != true {
        return c(Level::Down, "laptrace-voice says it is not ready".into()).fix(restart);
    }
    let device = body["device"].as_str().unwrap_or("?");
    match body["whisper"].as_str() {
        Some(w) => c(Level::Ok, format!("Kokoro on {device} · Whisper {w}")),
        None => c(Level::Warn, format!("Kokoro on {device} · Whisper off: push-to-talk cannot hear"))
            .fix("Start the voice without --whisper none (deploy/laptrace-voice.service), then restart it"),
    }
}

/// `probe`: Ollama's GET /api/tags; `model`: the debrief model.
pub fn ollama_check(probe: &Result<(u16, Vec<u8>), String>, url: &str, model: &str) -> Check {
    let c = |s, d: String| Check::new("ollama", "Ollama (debrief)", s, d);
    let restart = "systemctl --user restart ollama";
    let body = match probe {
        Ok((200, b)) => serde_json::from_slice::<serde_json::Value>(b).unwrap_or_default(),
        Ok((code, _)) => return c(Level::Down, format!("Ollama at {url} answered HTTP {code}")).fix(restart),
        Err(e) => return c(Level::Down, format!("Ollama not answering at {url}: {e}")).fix(restart),
    };
    let names: Vec<&str> = body["models"].as_array().map(|a| a.iter().filter_map(|m| m["name"].as_str()).collect()).unwrap_or_default();
    let want = if model.contains(':') { model.to_string() } else { format!("{model}:latest") };
    if names.iter().any(|n| *n == want) {
        c(Level::Ok, format!("{model} ready"))
    } else {
        c(Level::Warn, format!("Ollama is up but {model} is not pulled")).fix(format!("ollama pull {model}"))
    }
}

pub fn shaker_check(s: &crate::shaker::Status) -> Check {
    let c = |st, d: String| Check::new("shaker", "Shakers", st, d).link("#/shaker");
    match s.state {
        "off" => c(Level::Off, "Turned off".into()),
        "error" => c(Level::Down, format!("Audio device error: {}", s.error.as_deref().unwrap_or("unknown")))
            .fix("Check the shaker amp is on, then pick its output on the Shakers page"),
        "playing" => c(Level::Ok, format!("Playing on {}", s.device.as_deref().unwrap_or("the default output"))),
        _ => c(Level::Ok, "Ready (the device opens when you drive)".into()),
    }
}

/// Push-to-talk read by the server (ptt.rs): the bound wheel button and the mic.
pub fn talk_check(binding: Option<&crate::ptt::Binding>, open: &[String], saved_mic: &str, sources: &[crate::ptt::Source], default_mic: &str) -> Check {
    let c = |s, d: String| Check::new("talk", "Push-to-talk", s, d).link("#/pitwall");
    let Some(b) = binding else {
        return c(Level::Warn, "No talk button set".into()).fix("On the pit wall, click Set talk button, then press the wheel button");
    };
    let button = crate::ptt::binding_label(b);
    if !open.iter().any(|d| *d == b.device) {
        return c(Level::Down, format!("{} not found", crate::ptt::device_label(&b.device)))
            .fix("Turn the wheel base on: it is picked up within 2 s");
    }
    let Some(mic) = crate::ptt::pick_source(saved_mic, sources, default_mic) else {
        return c(Level::Down, format!("{button} · no microphone found")).fix("Plug the headset in");
    };
    let label = sources.iter().find(|s| s.name == mic).map_or(mic.as_str(), |s| s.label.as_str());
    if !saved_mic.is_empty() && saved_mic != mic {
        return c(Level::Warn, format!("{button} · saved mic is gone, using {label}"))
            .fix("Plug the saved mic in, or pick another on the pit wall");
    }
    c(Level::Ok, format!("{button} · mic {label}"))
}

/// `active`: what `systemctl --user is-active laptrace-pitwall.service` printed
/// (on Windows, the scheduled task's state in the same words: platform::services).
pub fn pitwall_check(enabled: bool, active: &Result<String, String>) -> Check {
    let c = |s, d: String| Check::new("pitwall", "Pit-wall launcher", s, d);
    let restart = crate::platform::services::restart_command("laptrace-pitwall.service");
    let restart = restart.as_str();
    match active {
        Ok(a) if a == "active" => {
            if enabled {
                c(Level::Ok, "Opens the pit wall when the game connects".into())
            } else {
                c(Level::Off, "Service running, auto-open turned off".into())
            }
        }
        Ok(a) if !enabled => c(Level::Off, format!("Auto-open turned off (service {a})")),
        // Windows: the launcher is optional, installed by a script (#263).
        Ok(a) if a.is_empty() && !crate::platform::HAS_SYSTEMD => {
            c(Level::Off, "Not installed".into()).fix(r"In the laptrace folder: powershell -ExecutionPolicy Bypass -File pitwall-launcher.ps1 -Install")
        }
        Ok(a) => c(Level::Down, format!("Service {}", if a.is_empty() { "not found" } else { a })).fix(restart),
        Err(e) => c(Level::Down, format!("Cannot ask {}: {e}", crate::platform::services::MANAGER)).fix(restart),
    }
}

/// `space`: (available, total) bytes of the filesystem holding the backups.
pub fn disk_check(space: &Result<(u64, u64), String>) -> Check {
    let c = |s, d: String| Check::new("disk", "Disk space", s, d);
    match space {
        Err(e) => c(Level::Warn, format!("Cannot read free space: {e}")),
        Ok((avail, total)) => {
            let d = format!("{} free of {}", bytes(*avail), bytes(*total));
            let fix = "Free some space: old backups, Steam shader caches";
            if *avail < DISK_DOWN {
                c(Level::Down, d).fix(fix)
            } else if *avail < DISK_WARN {
                c(Level::Warn, d).fix(fix)
            } else {
                c(Level::Ok, d)
            }
        }
    }
}

pub(crate) fn bytes(n: u64) -> String {
    let n = n as f64;
    if n >= (1u64 << 30) as f64 {
        format!("{:.0} GB", n / (1u64 << 30) as f64)
    } else if n >= (1u64 << 20) as f64 {
        format!("{:.0} MB", n / (1u64 << 20) as f64)
    } else {
        format!("{:.0} KB", n / 1024.0)
    }
}

pub fn overall(checks: &[Check]) -> Level {
    checks.iter().map(|c| c.state).max().unwrap_or(Level::Off).max(Level::Ok)
}

// ---------------------------------------------------------------- probes

/// One blocking GET with short timeouts.
pub fn http_get(url: &str, path: &str) -> Result<(u16, Vec<u8>), String> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    let (host, port) = crate::debrief::host_port(url).ok_or_else(|| format!("{url} is not an http://host:port URL"))?;
    let addrs: Vec<_> = (host.as_str(), port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    let mut s = addrs
        .iter()
        .find_map(|a| TcpStream::connect_timeout(a, Duration::from_millis(1500)).ok())
        .ok_or_else(|| format!("nothing listening on {host}:{port}"))?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok();
    s.set_write_timeout(Some(Duration::from_secs(2))).ok();
    let head = format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n");
    s.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    crate::debrief::parse_response(&raw).ok_or_else(|| "unreadable HTTP response".into())
}

/// The game among the PC's processes, from each process's executable name
/// (Wine shows the Windows path in argv[0]).
pub fn running_game() -> Option<&'static str> {
    let mut found = None;
    for p in crate::platform::processes() {
        if let Some(g) = game_of_exe(p.arg0()) {
            found = Some(g);
            if g != "ac" {
                break; // Content Manager may stay open beside EVO.
            }
        }
    }
    found
}

pub fn game_of_exe(arg0: &str) -> Option<&'static str> {
    let name = arg0.rsplit(['/', '\\']).next().unwrap_or(arg0).to_ascii_lowercase();
    match name.as_str() {
        "assettocorsaevo.exe" => Some("evo"),
        "ac2-win64-shipping.exe" => Some("acc"),
        "acs.exe" | "acs_x86.exe" => Some("ac"),
        "acr.exe" => Some("rally"),
        _ => None,
    }
}

/// `df` on the folder (or its nearest existing parent).
fn disk_space(dir: &Path) -> Result<(u64, u64), String> {
    crate::platform::disk_space(dir)
}

#[cfg(test)]
use crate::platform::parse_df;

pub fn backups_dir(db_path: &Path) -> PathBuf {
    std::env::var_os("LAPTRACE_BACKUPS")
        .map(PathBuf::from)
        .unwrap_or_else(|| db_path.parent().unwrap_or(Path::new(".")).join("backups"))
}

/// Runs a blocking probe with the probe timeout.
async fn probe<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::time::timeout(PROBE, tokio::task::spawn_blocking(f)).await.ok()?.ok()
}

async fn run(app: &crate::Shared) -> Health {
    let (game, rec) = {
        let l = app.live.lock().unwrap();
        let age = l.last_rx.map(|t| t.elapsed());
        let cars_fresh = l.cars_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(10));
        let g = GameProbe {
            game: l.game.map(laptrace_proto::Game::name),
            age,
            bridge: l.bridge_version,
            csp: l.csp_layout.filter(|_| cars_fresh),
            cars_fresh,
            running: None,
        };
        (g, (l.rec_paused, l.rec_skip.clone()))
    };
    let voice_url = app.engineer.voice_url().to_string();
    let ollama_url = std::env::var("LAPTRACE_OLLAMA").unwrap_or_else(|_| crate::debrief::DEFAULT_URL.into());
    let model = std::env::var("LAPTRACE_DEBRIEF_MODEL").unwrap_or_else(|_| crate::debrief::DEFAULT_MODEL.into());
    let dir = backups_dir(&app.db_path);
    let enabled = {
        let p = app.db_path.clone();
        probe(move || crate::store::open(&p).map(|c| crate::launcher::load(&c).enabled).unwrap_or(true))
    };
    let (vu, ou, d1, d2, db1) = (voice_url.clone(), ollama_url.clone(), dir.clone(), dir.clone(), app.db_path.clone());
    let timed_out = || Err::<(u16, Vec<u8>), String>(format!("no answer in {} s", PROBE.as_secs()));
    let (running, voice, ollama, talk, pit, enabled, newest, space) = tokio::join!(
        probe(running_game),
        probe(move || http_get(&vu, "/health")),
        probe(move || http_get(&ou, "/api/tags")),
        probe(crate::ptt::health_state),
        probe(|| crate::platform::services::state("laptrace-pitwall.service")),
        enabled,
        probe(move || (crate::backup::newest(&d1), crate::backup::read_status(&d1), crate::backup::remote_setting(&db1))),
        probe(move || disk_space(&d2)),
    );
    let mut checks = Vec::new();
    checks.push(game_check(&GameProbe { running: running.flatten(), ..game }));
    checks.push(recording_check(rec.0, rec.1.as_deref()));
    checks.push(voice_check(&voice.unwrap_or_else(timed_out)));
    checks.push(ollama_check(&ollama.unwrap_or_else(timed_out), &ollama_url, &model));
    checks.push(shaker_check(&app.shaker.status()));
    checks.push(match talk {
        Some((cfg, open, sources, default)) => talk_check(cfg.binding.as_ref(), &open, &cfg.mic, &sources, &default),
        None => Check::new("talk", "Push-to-talk", Level::Warn, format!("No answer from {}", crate::platform::audio::BACKEND)),
    });
    checks.push(pitwall_check(enabled.unwrap_or(true), &pit.unwrap_or_else(|| Err("no answer".into()))));
    checks.push(match newest {
        Some((n, st, remote)) => crate::backup::health_check(&dir, n, remote.as_deref(), st.as_ref()),
        None => Check::new("backup", "Backups", Level::Warn, "Reading the backups folder timed out"),
    });
    checks.push(disk_check(&space.unwrap_or_else(|| Err("df timed out".into()))));
    Health { state: overall(&checks), checks }
}

pub async fn health_http(State(app): State<crate::Shared>) -> Json<Health> {
    Json(cached(&app).await)
}

/// The checks, reused for CACHE (also read by /api/status, #225).
pub async fn cached(app: &crate::Shared) -> Health {
    static LAST: Mutex<Option<(Instant, Health)>> = Mutex::new(None);
    if let Some((t, h)) = LAST.lock().unwrap().as_ref() {
        if t.elapsed() < CACHE {
            return h.clone();
        }
    }
    let h = run(app).await;
    *LAST.lock().unwrap() = Some((Instant::now(), h.clone()));
    h
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ptt::{Binding, Source};

    const MOZA: &str = "usb-Gudsen_MOZA_R5_Base_27003E000551333234343336-if02-event-joystick";

    fn fresh(game: &'static str) -> GameProbe {
        GameProbe {
            game: Some(game),
            age: Some(Duration::from_millis(30)),
            bridge: Some(crate::versions::BRIDGE),
            csp: if game == "ac" { Some(crate::versions::CSP_LAYOUT) } else { None },
            cars_fresh: game == "ac",
            running: Some(game),
        }
    }

    #[test]
    fn game_data_flowing_is_ok_with_version_and_age() {
        let c = game_check(&fresh("ac"));
        assert_eq!(c.state, Level::Ok);
        assert!(c.detail.starts_with("AC · bridge v"), "{}", c.detail);
        assert!(c.detail.contains("last packet 0.0 s ago"), "{}", c.detail);
        assert_eq!(game_check(&fresh("evo")).state, Level::Ok);
    }

    #[test]
    fn old_bridge_is_a_warning_with_the_restart_fix() {
        let c = game_check(&GameProbe { bridge: Some(0), ..fresh("ac") });
        assert_eq!(c.state, Level::Warn);
        assert!(c.fix.unwrap().contains("restart Content Manager"));
    }

    #[test]
    fn ac_without_the_csp_app_is_a_warning() {
        let c = game_check(&GameProbe { csp: None, cars_fresh: false, ..fresh("ac") });
        assert_eq!(c.state, Level::Warn);
        assert!(c.detail.contains("in-game app not sending"));
    }

    #[test]
    fn evo_without_bridge_gives_the_launch_options() {
        let c = game_check(&GameProbe { running: Some("evo"), ..Default::default() });
        assert_eq!(c.state, Level::Down);
        assert!(c.detail.contains("AC EVO is running"));
        let fix = c.fix.unwrap();
        assert!(fix.contains("launch options") && fix.contains("--game evo") && fix.contains("%command%"), "{fix}");
    }

    #[test]
    fn ac_without_bridge_and_no_game() {
        let c = game_check(&GameProbe { running: Some("ac"), age: Some(Duration::from_secs(600)), ..Default::default() });
        assert_eq!(c.state, Level::Down);
        assert!(c.detail.contains("last packet 10 min ago"), "{}", c.detail);
        let c = game_check(&GameProbe::default());
        assert_eq!(c.state, Level::Off);
        assert_eq!(c.detail, "No game running");
    }

    #[test]
    fn exe_names_from_wine_paths() {
        assert_eq!(game_of_exe("C:\\Program Files (x86)\\Steam\\steamapps\\common\\assettocorsa\\acs.exe"), Some("ac"));
        assert_eq!(game_of_exe("Z:\\games\\SteamLibrary\\steamapps\\common\\Assetto Corsa EVO\\AssettoCorsaEVO.exe"), Some("evo"));
        assert_eq!(game_of_exe("/usr/bin/AC2-Win64-Shipping.exe"), Some("acc"));
        assert_eq!(game_of_exe("C:\\laptrace\\laptrace-bridge.exe"), None);
        assert_eq!(game_of_exe("/usr/bin/bash"), None);
    }

    #[test]
    fn recording_states() {
        assert_eq!(recording_check(false, None).state, Level::Ok);
        let c = recording_check(true, None);
        assert_eq!(c.state, Level::Warn);
        assert!(c.fix.unwrap().contains("REC"));
        assert_eq!(recording_check(false, Some("Not recording: free roam")).state, Level::Off);
    }

    #[test]
    fn voice_states() {
        let ok = Ok((200, br#"{"ok": true, "device": "cuda", "whisper": "small.en"}"#.to_vec()));
        let c = voice_check(&ok);
        assert_eq!((c.state, c.detail.as_str()), (Level::Ok, "Kokoro on cuda · Whisper small.en"));
        let c = voice_check(&Ok((200, br#"{"ok": true, "device": "cpu", "whisper": null}"#.to_vec())));
        assert_eq!(c.state, Level::Warn);
        let c = voice_check(&Err("nothing listening on 127.0.0.1:8422".into()));
        assert_eq!(c.state, Level::Down);
        let want = if cfg!(windows) { r"Restart laptrace (Start menu > laptrace); its log is %LOCALAPPDATA%\laptrace\voice.log" } else { "systemctl --user restart laptrace-voice" };
        assert_eq!(c.fix.as_deref(), Some(want));
        assert_eq!(voice_check(&Ok((500, vec![]))).state, Level::Down);
    }

    #[test]
    fn ollama_states() {
        let tags = Ok((200, br#"{"models":[{"name":"qwen3:8b"},{"name":"gpt-oss:20b"}]}"#.to_vec()));
        assert_eq!(ollama_check(&tags, "http://localhost:11434", "gpt-oss:20b").state, Level::Ok);
        let c = ollama_check(&tags, "http://localhost:11434", "gpt-oss:120b");
        assert_eq!(c.state, Level::Warn);
        assert_eq!(c.fix.as_deref(), Some("ollama pull gpt-oss:120b"));
        let c = ollama_check(&Ok((200, br#"{"models":[{"name":"llama3:latest"}]}"#.to_vec())), "u", "llama3");
        assert_eq!(c.state, Level::Ok);
        assert_eq!(ollama_check(&Err("x".into()), "u", "m").state, Level::Down);
    }

    fn status(state: &'static str) -> crate::shaker::Status {
        crate::shaker::Status {
            state,
            error: (state == "error").then(|| "no such sink".into()),
            device: (state == "playing").then(|| "USB amp".into()),
            levels: vec![],
            effects: Default::default(),
            driving: false,
            car: None,
            profile: None,
            ..Default::default()
        }
    }

    #[test]
    fn shaker_states() {
        assert_eq!(shaker_check(&status("off")).state, Level::Off);
        assert_eq!(shaker_check(&status("idle")).state, Level::Ok);
        assert_eq!(shaker_check(&status("playing")).detail, "Playing on USB amp");
        let c = shaker_check(&status("error"));
        assert_eq!(c.state, Level::Down);
        assert!(c.detail.contains("no such sink"));
    }

    fn mics() -> Vec<Source> {
        vec![
            Source { name: "alsa_input.builtin".into(), label: "Built-in Audio".into() },
            Source { name: "alsa_input.usb-Logitech_PRO_X".into(), label: "PRO X Mono".into() },
        ]
    }

    #[test]
    fn talk_states() {
        let b = Binding { device: MOZA.into(), code: 642 };
        let open = vec![MOZA.to_string()];
        let c = talk_check(Some(&b), &open, "", &mics(), "alsa_input.builtin");
        assert_eq!(c.state, Level::Ok);
        assert!(c.detail.contains("mic PRO X Mono"), "{}", c.detail);

        let c = talk_check(Some(&b), &[], "", &mics(), "");
        assert_eq!(c.state, Level::Down);
        assert!(c.detail.contains("MOZA R5 Base not found"), "{}", c.detail);

        assert_eq!(talk_check(None, &open, "", &mics(), "").state, Level::Warn);
        assert_eq!(talk_check(Some(&b), &open, "", &[], "").state, Level::Down);
        let c = talk_check(Some(&b), &open, "alsa_input.gone", &mics(), "");
        assert_eq!(c.state, Level::Warn);
        assert!(c.detail.contains("saved mic is gone"));
    }

    #[test]
    fn pitwall_states() {
        assert_eq!(pitwall_check(true, &Ok("active".into())).state, Level::Ok);
        let c = pitwall_check(true, &Ok("inactive".into()));
        assert_eq!(c.state, Level::Down);
        let want = if cfg!(windows) { "Stop-ScheduledTask laptrace-pitwall; Start-ScheduledTask laptrace-pitwall" } else { "systemctl --user restart laptrace-pitwall.service" };
        assert_eq!(c.fix.as_deref(), Some(want));
        // No such task on Windows: optional, Off with the install line; on Linux a missing unit is Down.
        let missing = pitwall_check(true, &Ok(String::new()));
        assert_eq!(missing.state, if cfg!(windows) { Level::Off } else { Level::Down });
        assert_eq!(pitwall_check(false, &Ok("inactive".into())).state, Level::Off);
        assert_eq!(pitwall_check(true, &Err("no systemctl".into())).state, Level::Down);
    }

    #[test]
    fn backup_and_disk_states() {
        // the backup card is tested in backup.rs
        assert_eq!(parse_df("    Avail    1B-blocks\n670530256896 998037782528\n"), Some((670530256896, 998037782528)));
        let c = disk_check(&Ok((670530256896, 998037782528)));
        assert_eq!((c.state, c.detail.as_str()), (Level::Ok, "624 GB free of 929 GB"));
        assert_eq!(disk_check(&Ok((5 << 30, 100 << 30))).state, Level::Warn);
        assert_eq!(disk_check(&Ok((1 << 30, 100 << 30))).state, Level::Down);
    }

    #[test]
    fn overall_is_the_worst_but_never_off() {
        let a = recording_check(false, None);
        let b = recording_check(true, None);
        assert_eq!(overall(&[a.clone(), b]), Level::Warn);
        assert_eq!(overall(&[recording_check(false, Some("x"))]), Level::Ok);
        assert_eq!(overall(&[a, voice_check(&Err("x".into()))]), Level::Down);
    }
}
