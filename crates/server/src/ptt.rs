//! Push-to-talk read by the server itself (#57).
//!
//! Browsers only give a page gamepad and key input while its window has focus,
//! so the pit wall's talk button never fired while the game had it. The server
//! runs as a user service on the game PC, so it reads the wheel directly:
//!
//! * every `/dev/input/by-id/*-event-joystick` is opened (the seat's uaccess ACL
//!   lets the logged-in user read them) and its raw `struct input_event`s read
//!   in a thread; a device that goes away (wheel off) is reopened when it is back;
//! * the bound button (device by-id name + key code, in the settings table under
//!   "talk") starts `parec` on the chosen PipeWire source (WASAPI on Windows,
//!   crate::platform::audio), 16 kHz mono; letting go
//!   stops it, and the WAV goes through the same ask path as the browser's POST
//!   (crate::talk::ask_audio);
//! * "listening…" and what was heard go to the pit wall on /ws/engineer as
//!   `talk_*` notices (crate::engineer::Hub::notice).
//!
//! HTTP: GET/PUT /api/talk (binding + microphone), POST /api/talk/learn (waits up
//! to 10 s for the next button press on any joystick), DELETE /api/talk/learn,
//! GET /api/talk/sources (PipeWire sources).

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Read;
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const INPUT_DIR: &str = "/dev/input/by-id";
const SETTING: &str = "talk";
/// x86_64 `struct input_event`: 16-byte timeval, u16 type, u16 code, i32 value.
pub const EVENT_SIZE: usize = 24;
pub const EV_KEY: u16 = 1;
/// A press shorter than this is a slip, not a question (same as the browser).
pub const MIN_HOLD: Duration = Duration::from_millis(300);
/// Recording stops by itself after this.
pub const MAX_HOLD: Duration = Duration::from_secs(10);
pub const LEARN_WAIT: Duration = Duration::from_secs(10);
pub const RATE: u32 = 16_000;

// ---------------------------------------------------------------- config

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    /// File name under /dev/input/by-id.
    pub device: String,
    /// Linux key code (BTN_*).
    pub code: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub binding: Option<Binding>,
    /// PipeWire source name, "" = pick automatically.
    #[serde(default)]
    pub mic: String,
}

// ---------------------------------------------------------------- events

/// (type, code, value) of one raw input_event.
pub fn parse_event(b: &[u8; EVENT_SIZE]) -> (u16, u16, i32) {
    (u16::from_ne_bytes([b[16], b[17]]), u16::from_ne_bytes([b[18], b[19]]), i32::from_ne_bytes([b[20], b[21], b[22], b[23]]))
}

/// Read events until the stream ends or fails; `f(code, value)` for each key
/// press (1) and release (0) — autorepeat (2) and axes are skipped.
pub fn read_keys<R: Read>(mut r: R, mut f: impl FnMut(u16, i32)) -> std::io::Error {
    let mut b = [0u8; EVENT_SIZE];
    loop {
        if let Err(e) = r.read_exact(&mut b) {
            return e;
        }
        let (ty, code, value) = parse_event(&b);
        if ty == EV_KEY && (value == 0 || value == 1) {
            f(code, value);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Edge {
    Press,
    Release,
}

/// What a key event (or a device going away, `value` None) means for the bound button.
pub fn edge(binding: Option<&Binding>, held: bool, device: &str, code: u16, value: Option<i32>) -> Option<Edge> {
    let b = binding.filter(|b| b.device == device)?;
    match value {
        None if held => Some(Edge::Release),
        Some(1) if b.code == code && !held => Some(Edge::Press),
        Some(0) if b.code == code && held => Some(Edge::Release),
        _ => None,
    }
}

/// "usb-Gudsen_MOZA_R5_Base_27003E000551333234343336-if02-event-joystick" → "Gudsen MOZA R5 Base".
pub fn device_label(name: &str) -> String {
    let mut n = name.trim_end_matches("-event-joystick");
    if let Some(i) = n.rfind("-if") {
        if n[i + 3..].chars().all(|c| c.is_ascii_digit()) {
            n = &n[..i];
        }
    }
    for p in ["usb-", "bluetooth-", "platform-"] {
        n = n.strip_prefix(p).unwrap_or(n);
    }
    let mut parts: Vec<&str> = n.split('_').filter(|s| !s.is_empty()).collect();
    // A trailing serial number: long, hex only.
    if parts.len() > 1 && parts.last().is_some_and(|s| s.len() >= 8 && s.chars().all(|c| c.is_ascii_hexdigit())) {
        parts.pop();
    }
    if parts.is_empty() { name.to_string() } else { parts.join(" ") }
}

/// Joystick buttons from 1, as most wheel software counts them.
pub fn button_label(code: u16) -> String {
    match code {
        0x120..=0x12f => format!("button {}", code - 0x120 + 1),
        0x2c0..=0x2e7 => format!("button {}", code - 0x2c0 + 17),
        _ => format!("key {code}"),
    }
}

pub fn binding_label(b: &Binding) -> String {
    format!("{} {}", device_label(&b.device), button_label(b.code))
}

// ---------------------------------------------------------------- microphone

/// A microphone; listed by crate::platform::audio (PipeWire on Linux, WASAPI on Windows).
pub use crate::platform::audio::Source;

/// The saved source if it is still there, else a Logitech PRO X headset, else the default.
pub fn pick_source(saved: &str, sources: &[Source], default: &str) -> Option<String> {
    if !saved.is_empty() && sources.iter().any(|s| s.name == saved) {
        return Some(saved.into());
    }
    if let Some(s) = sources.iter().find(|s| {
        // The label too: Windows names an input by its endpoint id (#263).
        let n = format!("{} {}", s.name, s.label).to_lowercase();
        n.contains("pro_x") || n.contains("pro x") || n.contains("logitech")
    }) {
        return Some(s.name.clone());
    }
    if !default.is_empty() {
        return Some(default.into());
    }
    sources.first().map(|s| s.name.clone())
}

fn sources() -> (Vec<Source>, String) {
    crate::platform::audio::sources()
}

/// For the health page (#102): the saved config, the joysticks open now, and the PipeWire inputs + default.
pub fn health_state() -> (Config, Vec<String>, Vec<Source>, String) {
    let (list, default) = sources();
    (ptt().cfg.lock().unwrap().clone(), ptt().open.lock().unwrap().iter().cloned().collect(), list, default)
}

/// 16-bit mono PCM → WAV.
pub fn wav(pcm: &[u8], rate: u32) -> Vec<u8> {
    let n = pcm.len() as u32;
    let mut w = Vec::with_capacity(44 + pcm.len());
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + n).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&n.to_le_bytes());
    w.extend_from_slice(pcm);
    w
}

/// A microphone recording into memory (`parec` on Linux, WASAPI on Windows).
pub type Recording = crate::platform::audio::Capture;

pub fn record(source: Option<String>) -> std::io::Result<Recording> {
    Recording::start(source, RATE)
}

// ---------------------------------------------------------------- state

enum Ev {
    Key { device: String, code: u16, value: i32 },
    Gone(String),
}

#[derive(Default)]
struct Ptt {
    cfg: Mutex<Config>,
    /// Devices open now (by-id names).
    open: Mutex<BTreeSet<String>>,
    learner: Mutex<Option<tokio::sync::oneshot::Sender<Binding>>>,
    listening: Mutex<bool>,
}

fn ptt() -> &'static Ptt {
    static P: OnceLock<Ptt> = OnceLock::new();
    P.get_or_init(Ptt::default)
}

fn debug() -> bool {
    std::env::var_os("LAPTRACE_PTT_DEBUG").is_some()
}

/// Opens the joysticks, watches the bound button, records and asks.
pub fn spawn(app: crate::Shared) {
    let cfg: Config = crate::store::open(&app.db_path)
        .ok()
        .and_then(|c| crate::store::setting(&c, SETTING))
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    *ptt().cfg.lock().unwrap() = cfg;
    let (tx, rx) = mpsc::channel::<Ev>();
    // Windows polls winmm for the buttons (#255, #263); Linux reads evdev.
    let scanner: fn(mpsc::Sender<Ev>) = if crate::platform::JOYSTICKS_POLLED { scan_polled } else { scan };
    std::thread::Builder::new().name("ptt-scan".into()).spawn(move || scanner(tx)).expect("ptt thread");
    let rt = tokio::runtime::Handle::current();
    std::thread::Builder::new().name("ptt".into()).spawn(move || dispatch(rx, app, rt)).expect("ptt thread");
}

/// Every 2 s: open joysticks that are not open yet, each read in its own thread.
fn scan(tx: mpsc::Sender<Ev>) {
    loop {
        let names: Vec<String> = std::fs::read_dir(INPUT_DIR)
            .map(|d| d.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.ends_with("-event-joystick")).collect())
            .unwrap_or_default();
        for name in names {
            if ptt().open.lock().unwrap().contains(&name) {
                continue;
            }
            let path = std::path::Path::new(INPUT_DIR).join(&name);
            match std::fs::File::open(&path) {
                Ok(f) => {
                    let target = std::fs::read_link(&path).map(|t| t.display().to_string()).unwrap_or_default();
                    eprintln!("talk: reading {} ({target})", device_label(&name));
                    ptt().open.lock().unwrap().insert(name.clone());
                    let tx = tx.clone();
                    std::thread::spawn(move || {
                        let e = read_keys(f, |code, value| {
                            if debug() {
                                eprintln!("talk: {name}: key {code} = {value}");
                            }
                            let _ = tx.send(Ev::Key { device: name.clone(), code, value });
                        });
                        eprintln!("talk: {} closed ({e})", device_label(&name));
                        ptt().open.lock().unwrap().remove(&name);
                        let _ = tx.send(Ev::Gone(name));
                    });
                }
                // Logged once: the name is retried quietly every scan.
                Err(e) => {
                    static WARNED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
                    if WARNED.lock().unwrap().insert(name.clone()) {
                        eprintln!("talk: cannot open {}: {e}", path.display());
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Windows: every 20 ms, poll every joystick's buttons and send the edges.
/// Devices are named by their winmm product name ("MOZA R5 Base").
fn scan_polled(tx: mpsc::Sender<Ev>) {
    let mut poller = crate::platform::input_win32::ButtonPoller::default();
    loop {
        let c = poller.step(crate::platform::poll_joystick_buttons());
        for name in c.new {
            eprintln!("talk: reading {name}");
            ptt().open.lock().unwrap().insert(name);
        }
        for (device, code, down) in c.edges {
            if debug() {
                eprintln!("talk: {device}: key {code} = {}", down as i32);
            }
            let _ = tx.send(Ev::Key { device, code, value: down as i32 });
        }
        for name in c.gone {
            eprintln!("talk: {name} closed");
            ptt().open.lock().unwrap().remove(&name);
            let _ = tx.send(Ev::Gone(name));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn dispatch(rx: mpsc::Receiver<Ev>, app: crate::Shared, rt: tokio::runtime::Handle) {
    let mut held = false;
    let mut rec: Option<(Recording, Instant)> = None;
    loop {
        let ev = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(ev) => Some(ev),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        // Learning: the first press on any joystick is the talk button.
        if let Some(Ev::Key { device, code, value: 1 }) = &ev {
            if let Some(l) = ptt().learner.lock().unwrap().take() {
                let b = Binding { device: device.clone(), code: *code };
                eprintln!("talk: learned {}", binding_label(&b));
                let _ = l.send(b);
                held = false;
                continue;
            }
        }
        let binding = ptt().cfg.lock().unwrap().binding.clone();
        let e = match &ev {
            Some(Ev::Key { device, code, value }) => edge(binding.as_ref(), held, device, *code, Some(*value)),
            Some(Ev::Gone(device)) => edge(binding.as_ref(), held, device, 0, None),
            None => None,
        };
        match e {
            Some(Edge::Press) => {
                held = true;
                let saved = ptt().cfg.lock().unwrap().mic.clone();
                let (list, default) = sources();
                let source = pick_source(&saved, &list, &default);
                match record(source) {
                    Ok(r) => {
                        eprintln!("talk: listening on {}", r.source.as_deref().unwrap_or("the default source"));
                        rec = Some((r, Instant::now()));
                        *ptt().listening.lock().unwrap() = true;
                        app.engineer.notice("talk_listening", "listening…".into());
                    }
                    Err(e) => {
                        eprintln!("talk: parec: {e}");
                        app.engineer.notice("talk_error", format!("Microphone error: {e}"));
                    }
                }
            }
            Some(Edge::Release) => held = false,
            None => {}
        }
        // Let go, or held too long: stop and ask.
        let stop = rec.as_ref().is_some_and(|(_, t)| !held || t.elapsed() >= MAX_HOLD);
        if stop {
            let (r, t) = rec.take().unwrap();
            let held_for = t.elapsed();
            let pcm = r.stop();
            *ptt().listening.lock().unwrap() = false;
            if held_for < MIN_HOLD || pcm.len() < (RATE as usize * 2) / 10 {
                app.engineer.notice("talk_idle", String::new());
                continue;
            }
            eprintln!("talk: {:.1} s of audio ({} ms held)", pcm.len() as f32 / (RATE * 2) as f32, held_for.as_millis());
            app.engineer.notice("talk_thinking", "…".into());
            let app = app.clone();
            rt.spawn(async move {
                match crate::talk::ask_audio(&app, "audio/wav".into(), Bytes::from(wav(&pcm, RATE))).await {
                    Ok(r) => app.engineer.notice("talk_heard", format!("“{}” → {}", if r.heard.is_empty() { "…" } else { &r.heard }, r.answer.msg.text)),
                    Err((_, e)) => app.engineer.notice("talk_error", format!("Engineer could not hear: {e}")),
                }
            });
        }
    }
}

// ---------------------------------------------------------------- HTTP

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/talk", get(get_talk).put(put_talk))
        .route("/api/talk/learn", axum::routing::post(learn).delete(cancel_learn))
        .route("/api/talk/sources", get(get_sources))
}

#[derive(Serialize)]
struct BindingView {
    device: String,
    code: u16,
    label: String,
}

#[derive(Serialize)]
struct Device {
    name: String,
    label: String,
}

#[derive(Serialize)]
struct TalkView {
    binding: Option<BindingView>,
    mic: String,
    /// Joysticks the server has open now.
    devices: Vec<Device>,
    learning: bool,
    listening: bool,
}

fn view() -> TalkView {
    let p = ptt();
    let cfg = p.cfg.lock().unwrap().clone();
    TalkView {
        binding: cfg.binding.map(|b| BindingView { label: binding_label(&b), device: b.device, code: b.code }),
        mic: cfg.mic,
        devices: p.open.lock().unwrap().iter().map(|n| Device { label: device_label(n), name: n.clone() }).collect(),
        learning: p.learner.lock().unwrap().is_some(),
        listening: *p.listening.lock().unwrap(),
    }
}

type HttpErr = (StatusCode, Json<serde_json::Value>);
fn http_err(code: StatusCode, msg: &str) -> HttpErr {
    (code, Json(serde_json::json!({ "error": msg })))
}

async fn save(app: &crate::Shared, cfg: Config) -> Result<(), HttpErr> {
    let path = app.db_path.clone();
    let json = serde_json::to_string(&cfg).unwrap_or_default();
    *ptt().cfg.lock().unwrap() = cfg;
    tokio::task::spawn_blocking(move || crate::store::open(&path).and_then(|c| crate::store::set_setting(&c, SETTING, &json)))
        .await
        .map_err(|_| http_err(StatusCode::INTERNAL_SERVER_ERROR, "save failed"))?
        .map_err(|e| http_err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()))
}

async fn get_talk() -> Json<TalkView> {
    Json(view())
}

async fn put_talk(State(app): State<crate::Shared>, Json(cfg): Json<Config>) -> Result<Json<TalkView>, HttpErr> {
    save(&app, cfg).await?;
    Ok(Json(view()))
}

async fn learn(State(app): State<crate::Shared>) -> Result<Json<TalkView>, HttpErr> {
    if ptt().open.lock().unwrap().is_empty() {
        return Err(http_err(StatusCode::CONFLICT, "No wheel found: is it on?"));
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    *ptt().learner.lock().unwrap() = Some(tx);
    match tokio::time::timeout(LEARN_WAIT, rx).await {
        Ok(Ok(b)) => {
            let cfg = Config { binding: Some(b), ..ptt().cfg.lock().unwrap().clone() };
            save(&app, cfg).await?;
            Ok(Json(view()))
        }
        // Cancelled (DELETE, or a newer learn replaced this one).
        Ok(Err(_)) => Err(http_err(StatusCode::GONE, "Cancelled")),
        Err(_) => {
            ptt().learner.lock().unwrap().take();
            Err(http_err(StatusCode::REQUEST_TIMEOUT, "No button pressed"))
        }
    }
}

async fn cancel_learn() -> StatusCode {
    ptt().learner.lock().unwrap().take();
    StatusCode::NO_CONTENT
}

#[derive(Serialize)]
struct SourcesView {
    sources: Vec<Source>,
    /// What "automatic" picks now.
    auto: Option<String>,
}

async fn get_sources() -> Json<SourcesView> {
    let (list, default) = tokio::task::spawn_blocking(sources).await.unwrap_or_default();
    let auto = pick_source("", &list, &default);
    Json(SourcesView { sources: list, auto })
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const MOZA: &str = "usb-Gudsen_MOZA_R5_Base_27003E000551333234343336-if02-event-joystick";

    fn ev(ty: u16, code: u16, value: i32) -> Vec<u8> {
        let mut b = vec![0u8; 16]; // timeval
        b[0] = 7;
        b.extend_from_slice(&ty.to_ne_bytes());
        b.extend_from_slice(&code.to_ne_bytes());
        b.extend_from_slice(&value.to_ne_bytes());
        b
    }

    #[test]
    fn reads_key_events_from_a_stream() {
        // A button press with SYN reports, an axis move, an autorepeat, the release, then a torn event.
        let mut s = Vec::new();
        for (t, c, v) in [(1, 0x122, 1), (0, 0, 0), (3, 0, 32000), (1, 0x122, 2), (1, 0x122, 0), (0, 0, 0)] {
            s.extend(ev(t, c, v));
        }
        s.extend(&ev(1, 0x123, 1)[..10]);
        let mut got = Vec::new();
        let e = read_keys(std::io::Cursor::new(s), |c, v| got.push((c, v)));
        assert_eq!(got, vec![(0x122, 1), (0x122, 0)]);
        assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn bound_button_edges() {
        let b = Binding { device: MOZA.into(), code: 0x125 };
        let bb = Some(&b);
        assert_eq!(edge(bb, false, MOZA, 0x125, Some(1)), Some(Edge::Press));
        assert_eq!(edge(bb, true, MOZA, 0x125, Some(1)), None);
        assert_eq!(edge(bb, true, MOZA, 0x125, Some(0)), Some(Edge::Release));
        assert_eq!(edge(bb, false, MOZA, 0x125, Some(0)), None);
        // Another button, another device, no binding.
        assert_eq!(edge(bb, false, MOZA, 0x126, Some(1)), None);
        assert_eq!(edge(bb, false, "usb-Other-event-joystick", 0x125, Some(1)), None);
        assert_eq!(edge(None, false, MOZA, 0x125, Some(1)), None);
        // The wheel switched off mid-question counts as letting go.
        assert_eq!(edge(bb, true, MOZA, 0, None), Some(Edge::Release));
        assert_eq!(edge(bb, false, MOZA, 0, None), None);
    }

    #[test]
    fn labels() {
        assert_eq!(device_label(MOZA), "Gudsen MOZA R5 Base");
        assert_eq!(device_label("usb-Thrustmaster_T300RS_Racing_wheel-event-joystick"), "Thrustmaster T300RS Racing wheel");
        assert_eq!(button_label(0x120), "button 1");
        assert_eq!(button_label(0x12f), "button 16");
        assert_eq!(button_label(0x2c0), "button 17");
        assert_eq!(binding_label(&Binding { device: MOZA.into(), code: 0x124 }), "Gudsen MOZA R5 Base button 5");
    }

    #[test]
    fn sources_and_choice() {
        let src = |name: &str, label: &str| Source { name: name.into(), label: label.into() };
        let s = [
            src("alsa_input.pci-0000_0d_00.4.analog-stereo", "Built-in Audio Analog Stereo"),
            src("alsa_input.usb-Logitech_PRO_X_000000000000-00.mono-fallback", "PRO X Mono"),
        ];
        let prox = "alsa_input.usb-Logitech_PRO_X_000000000000-00.mono-fallback";
        let onboard = "alsa_input.pci-0000_0d_00.4.analog-stereo";
        assert_eq!(pick_source("", &s, onboard).as_deref(), Some(prox));
        assert_eq!(pick_source(onboard, &s, prox).as_deref(), Some(onboard));
        assert_eq!(pick_source("unplugged", &s, onboard).as_deref(), Some(prox));
        assert_eq!(pick_source("", &s[..1], onboard).as_deref(), Some(onboard));
        assert_eq!(pick_source("", &s[..1], "").as_deref(), Some(onboard));
        assert_eq!(pick_source("", &[], ""), None);
        // Windows: endpoint ids, the headset found by its label.
        let w = [src("{0.0.1.00000000}.{aaaa}", "Microphone (Realtek Audio)"), src("{0.0.1.00000000}.{bbbb}", "Microphone (PRO X Wireless Gaming Headset)")];
        assert_eq!(pick_source("", &w, "{0.0.1.00000000}.{aaaa}").as_deref(), Some("{0.0.1.00000000}.{bbbb}"));
    }

    #[test]
    fn wav_header() {
        let w = wav(&[1, 0, 2, 0], RATE);
        assert_eq!(w.len(), 48);
        assert_eq!(&w[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()), 40);
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()), 4);
    }

    #[test]
    fn config_round_trip() {
        let c: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c, Config::default());
        let c = Config { binding: Some(Binding { device: MOZA.into(), code: 300 }), mic: "x".into() };
        assert_eq!(serde_json::from_str::<Config>(&serde_json::to_string(&c).unwrap()).unwrap(), c);
    }

    /// On the game PC, with PipeWire: records a second from the picked source the way a
    /// press does, and leaves the WAV in /tmp for posting to /api/engineer/ask.
    /// `cargo test -p laptrace-server ptt -- --ignored`
    #[test]
    #[ignore]
    fn records_from_pipewire() {
        let (list, default) = sources();
        let source = pick_source("", &list, &default);
        eprintln!("sources {list:?}, default {default:?} -> {source:?}");
        let r = record(source).expect("record");
        std::thread::sleep(Duration::from_millis(1500));
        let pcm = r.stop();
        eprintln!("{} bytes = {:.2} s", pcm.len(), pcm.len() as f32 / (RATE * 2) as f32);
        assert!(pcm.len() > RATE as usize * 2, "at least a second of audio");
        std::fs::write("/tmp/pttserver-test.wav", wav(&pcm, RATE)).unwrap();
    }
}
