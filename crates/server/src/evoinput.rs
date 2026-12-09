//! Desktop I/O for EVO auto-start (#134): a uinput virtual keyboard that sends
//! the menu keys, a watch on the real wheel and keyboards that stops the
//! sequence the moment the player touches anything, and KWin's active window.
//!
//! Nothing here runs unless auto-start (crate::evoauto) asks for it.
//!
//! * `/dev/uinput`: the seat's uaccess ACL gives the logged-in user rw
//!   (`getfacl /dev/uinput` shows `user:<you>:rw-`). The device is made per run and
//!   destroyed when the run ends.
//! * Real input: every `/dev/input/by-id/*-event-{joystick,kbd,mouse}` the user
//!   may read. By default only the joysticks (the wheel) are readable; keyboards and
//!   mice are root-only unless a udev rule gives them uaccess (docs/evo-launcher.md).
//! * Active window: KWin has no D-Bus call for it, so a two-line KWin script is
//!   loaded through `org.kde.kwin.Scripting`, prints the active window with a
//!   unique token, and the line is read back from the user journal (kwin_wayland).

// Windows: the uinput/evdev/KWin parts are cfg(unix); their Windows side is #255.
#![cfg_attr(windows, allow(dead_code))]

use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::collections::HashMap;
#[cfg(unix)]
use std::fs::{File, OpenOptions};
#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
#[cfg(unix)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const EV_SYN: u16 = 0;
pub const EV_KEY: u16 = 1;
pub const EV_ABS: u16 = 3;
const INPUT_DIR: &str = "/dev/input/by-id";

// ------------------------------------------------------------------ keys

/// Linux key code for a key name in the sequence ("enter", "down", "a", "f1"…).
pub fn key_code(name: &str) -> Option<u16> {
    let n = name.trim().to_ascii_lowercase();
    let c = match n.as_str() {
        "enter" | "return" => 28,
        "esc" | "escape" => 1,
        "space" => 57,
        "tab" => 15,
        "backspace" => 14,
        "up" => 103,
        "down" => 108,
        "left" => 105,
        "right" => 106,
        "pageup" => 104,
        "pagedown" => 109,
        "home" => 102,
        "end" => 107,
        _ => {
            const LETTERS: [u16; 26] = [30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44];
            let b = n.as_bytes();
            if b.len() == 1 && b[0].is_ascii_lowercase() {
                LETTERS[(b[0] - b'a') as usize]
            } else if b.len() == 1 && b[0].is_ascii_digit() {
                if b[0] == b'0' { 11 } else { u16::from(b[0] - b'1') + 2 }
            } else if let Some(f) = n.strip_prefix('f').and_then(|x| x.parse::<u16>().ok()) {
                match f {
                    1..=10 => 58 + f,
                    11 => 87,
                    12 => 88,
                    _ => return None,
                }
            } else {
                return None;
            }
        }
    };
    Some(c)
}

/// Every key name the sequence accepts, for the page's hint.
pub const KEY_NAMES: &str = "enter, esc, space, tab, backspace, up, down, left, right, pageup, pagedown, home, end, a-z, 0-9, f1-f12";

// ------------------------------------------------------------------ uinput

const UI_DEV_CREATE: u64 = 0x5501;
const UI_DEV_DESTROY: u64 = 0x5502;
const UI_SET_EVBIT: u64 = 0x4004_5564;
const UI_SET_KEYBIT: u64 = 0x4004_5565;
const BUS_VIRTUAL: u16 = 0x06;
pub const DEVICE_NAME: &str = "laptrace EVO auto-start";

/// `struct uinput_user_dev`: name[80], input_id (4 x u16), ff_effects_max, then
/// absmax/absmin/absfuzz/absflat (64 x i32 each).
pub fn user_dev(name: &str) -> Vec<u8> {
    let mut d = vec![0u8; 80 + 8 + 4 + 4 * 64 * 4];
    let n = name.as_bytes();
    let n = &n[..n.len().min(79)];
    d[..n.len()].copy_from_slice(n);
    d[80..82].copy_from_slice(&BUS_VIRTUAL.to_ne_bytes());
    d[82..84].copy_from_slice(&0x1209u16.to_ne_bytes()); // pid.codes vendor, test range
    d[84..86].copy_from_slice(&0x0001u16.to_ne_bytes());
    d[86..88].copy_from_slice(&1u16.to_ne_bytes());
    d
}

/// x86_64 `struct input_event`: zero time (the kernel stamps it), type, code, value.
pub fn input_event(ty: u16, code: u16, value: i32) -> [u8; 24] {
    let mut e = [0u8; 24];
    e[16..18].copy_from_slice(&ty.to_ne_bytes());
    e[18..20].copy_from_slice(&code.to_ne_bytes());
    e[20..24].copy_from_slice(&value.to_ne_bytes());
    e
}

#[cfg(unix)]
fn ioctl(fd: i32, req: u64, arg: libc::c_int) -> std::io::Result<()> {
    // SAFETY: fd is an open uinput file; these requests take an int argument.
    let r = unsafe { libc::ioctl(fd, req as _, arg) };
    if r < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

/// A virtual keyboard that only has the keys it was made with.
pub struct VirtualKeyboard {
    #[cfg(unix)]
    f: File,
}

/// Windows: no uinput; keys come with #255 (SendInput).
#[cfg(windows)]
impl VirtualKeyboard {
    pub fn create(_keys: &[u16]) -> Result<VirtualKeyboard, String> {
        Err("Auto-start keys are Linux only for now (#255)".into())
    }

    pub fn tap(&self, _code: u16, _hold: Duration) -> Result<(), String> {
        Err("Auto-start keys are Linux only for now (#255)".into())
    }
}

#[cfg(unix)]
impl VirtualKeyboard {
    pub fn create(keys: &[u16]) -> Result<VirtualKeyboard, String> {
        let f = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uinput")
            .map_err(|e| format!("cannot open /dev/uinput ({e}): see docs/evo-launcher.md, \"uinput access\""))?;
        let fd = f.as_raw_fd();
        let setup = || -> std::io::Result<()> {
            ioctl(fd, UI_SET_EVBIT, EV_KEY as libc::c_int)?;
            for k in keys {
                ioctl(fd, UI_SET_KEYBIT, *k as libc::c_int)?;
            }
            (&f).write_all(&user_dev(DEVICE_NAME))?;
            ioctl(fd, UI_DEV_CREATE, 0)
        };
        setup().map_err(|e| format!("uinput: {e}"))?;
        Ok(VirtualKeyboard { f })
    }

    fn emit(&self, ty: u16, code: u16, value: i32) -> std::io::Result<()> {
        (&self.f).write_all(&input_event(ty, code, value))
    }

    /// Press, hold, release.
    pub fn tap(&self, code: u16, hold: Duration) -> Result<(), String> {
        let r = (|| {
            self.emit(EV_KEY, code, 1)?;
            self.emit(EV_SYN, 0, 0)?;
            std::thread::sleep(hold);
            self.emit(EV_KEY, code, 0)?;
            self.emit(EV_SYN, 0, 0)
        })();
        r.map_err(|e| format!("uinput key: {e}"))
    }
}

#[cfg(unix)]
impl Drop for VirtualKeyboard {
    fn drop(&mut self) {
        let _ = ioctl(self.f.as_raw_fd(), UI_DEV_DESTROY, 0);
    }
}

// ------------------------------------------------------------------ real input

/// Wheel, keyboard or mouse, from the by-id name.
pub fn device_kind(name: &str) -> Option<&'static str> {
    if name.ends_with("-event-joystick") {
        Some("wheel")
    } else if name.ends_with("-event-kbd") {
        Some("keyboard")
    } else if name.ends_with("-event-mouse") {
        Some("mouse")
    } else {
        None
    }
}

/// An axis counts as touched once it is more than 8% of its range from where it was.
pub fn axis_moved(base: i32, now: i32, min: i32, max: i32) -> bool {
    let range = (i64::from(max) - i64::from(min)).abs().max(1);
    (i64::from(now) - i64::from(base)).abs() * 100 > range * 8
}

/// What one real event means: Some(reason) when it is the player touching something.
pub fn touched(kind: &str, ty: u16, code: u16, value: i32, axis: Option<&(i32, i32, i32)>) -> Option<String> {
    match ty {
        EV_KEY if value == 1 => Some(format!("a {kind} button")),
        EV_ABS if kind == "wheel" => axis.filter(|(b, lo, hi)| axis_moved(*b, value, *lo, *hi)).map(|_| format!("a {kind} axis ({code})")),
        _ => None,
    }
}

/// The real input devices, read until dropped; `hit` holds the first touch.
pub struct Watch {
    stop: Arc<AtomicBool>,
    hit: Arc<Mutex<Option<String>>>,
    /// Devices read, and those the user may not read.
    pub watched: Vec<String>,
    pub unreadable: Vec<String>,
}

const EVIOCGABS_BASE: u64 = 0x8018_4540;

/// (value, min, max) of each axis the device has.
#[cfg(unix)]
fn abs_info(fd: i32) -> HashMap<u16, (i32, i32, i32)> {
    let mut out = HashMap::new();
    for code in 0u16..64 {
        let mut info = [0i32; 6];
        // SAFETY: EVIOCGABS fills a 24-byte struct input_absinfo.
        let r = unsafe { libc::ioctl(fd, (EVIOCGABS_BASE + u64::from(code)) as _, info.as_mut_ptr()) };
        if r >= 0 && info[2] != info[1] {
            out.insert(code, (info[0], info[1], info[2]));
        }
    }
    out
}

impl Watch {
    pub fn start() -> Watch {
        Watch::start_in(Path::new(INPUT_DIR))
    }

    #[cfg(windows)]
    pub fn start_in(_dir: &Path) -> Watch {
        Watch { stop: Arc::new(AtomicBool::new(false)), hit: Arc::new(Mutex::new(None)), watched: vec![], unreadable: vec![] }
    }

    #[cfg(unix)]
    pub fn start_in(dir: &Path) -> Watch {
        let stop = Arc::new(AtomicBool::new(false));
        let hit = Arc::new(Mutex::new(None));
        let mut watched = Vec::new();
        let mut unreadable = Vec::new();
        let mut names: Vec<String> = std::fs::read_dir(dir).map(|d| d.flatten().filter_map(|e| e.file_name().into_string().ok()).collect()).unwrap_or_default();
        names.sort();
        for name in names {
            let Some(kind) = device_kind(&name) else { continue };
            let label = format!("{} ({kind})", crate::ptt::device_label(name.trim_end_matches("-event-kbd").trim_end_matches("-event-mouse")));
            let f = match OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(dir.join(&name)) {
                Ok(f) => f,
                Err(_) => {
                    unreadable.push(label);
                    continue;
                }
            };
            watched.push(label.clone());
            let (stop, hit) = (stop.clone(), hit.clone());
            std::thread::spawn(move || read_device(f, kind, &label, &stop, &hit));
        }
        Watch { stop, hit, watched, unreadable }
    }

    pub fn hit(&self) -> Option<String> {
        self.hit.lock().unwrap().clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(unix)]
fn read_device(mut f: File, kind: &str, label: &str, stop: &AtomicBool, hit: &Mutex<Option<String>>) {
    let fd = f.as_raw_fd();
    let axes = if kind == "wheel" { abs_info(fd) } else { HashMap::new() };
    let mut buf = [0u8; 24 * 32];
    while !stop.load(Ordering::Relaxed) {
        let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd.
        let r = unsafe { libc::poll(&mut p, 1, 100) };
        if r < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if r == 0 {
            continue;
        }
        if p.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
            return;
        }
        let n = match f.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(_) => return,
        };
        for ev in buf[..n].chunks_exact(24) {
            let (ty, code, value) = crate::ptt::parse_event(ev.try_into().unwrap());
            if let Some(what) = touched(kind, ty, code, value, axes.get(&code)) {
                let mut h = hit.lock().unwrap();
                if h.is_none() {
                    *h = Some(format!("{what} on {label}"));
                }
            }
        }
    }
}

// ------------------------------------------------------------------ KWin

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub caption: String,
}

impl Window {
    pub fn label(&self) -> String {
        if self.caption.is_empty() { self.class.clone() } else { format!("{}: {}", self.class, self.caption) }
    }
}

/// Is this EVO's window? Proton names X11 windows `steam_app_<id>`; the exe
/// and title are checked too.
pub fn is_evo(w: &Window) -> bool {
    let c = format!("{} {}", w.class, w.name).to_ascii_lowercase();
    c.contains(&format!("steam_app_{}", crate::evomods::APP_ID)) || c.contains("assettocorsaevo") || w.caption.to_ascii_lowercase().contains("assetto corsa evo")
}

/// The JS KWin runs: one journal line `<token> <json or null>`.
pub fn kwin_script(token: &str) -> String {
    format!(
        "var w = workspace.activeWindow;\nprint(\"{token} \" + JSON.stringify(w ? {{class: String(w.resourceClass), name: String(w.resourceName), caption: String(w.caption)}} : null));\n"
    )
}

/// The probe's answer in the journal: None = not there yet, Some(None) = no active window.
pub fn parse_probe(journal: &str, token: &str) -> Option<Option<Window>> {
    let line = journal.lines().find(|l| l.contains(token))?;
    let json = line[line.find(token)? + token.len()..].trim();
    if json == "null" {
        return Some(None);
    }
    serde_json::from_str::<Window>(json).ok().map(Some)
}

/// `(0,)` -> 0; gdbus's answer to loadScript.
pub fn parse_script_id(out: &str) -> Option<i64> {
    out.trim().trim_start_matches('(').split(',').next()?.trim().parse().ok()
}

#[cfg(unix)]
fn cmd(program: &str) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        // SAFETY of the fallback: the user bus lives at a fixed place under XDG_RUNTIME_DIR.
        let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{}", unsafe { libc::getuid() }));
        c.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={rt}/bus"));
    }
    c.stdin(std::process::Stdio::null());
    c
}

#[cfg(unix)]
fn gdbus(path: &str, method: &str, args: &[&str]) -> Result<String, String> {
    let o = cmd("gdbus")
        .args(["call", "--session", "--timeout", "2", "--dest", "org.kde.KWin", "--object-path", path, "--method", method])
        .args(args)
        .output()
        .map_err(|e| format!("gdbus: {e}"))?;
    if !o.status.success() {
        return Err(format!("{method}: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Windows: the foreground window comes with #255.
#[cfg(windows)]
pub fn active_window() -> Result<Option<Window>, String> {
    Err("Active window is Linux (KWin) only for now (#255)".into())
}

/// The window KWin says is active. Takes a few hundred ms.
#[cfg(unix)]
pub fn active_window() -> Result<Option<Window>, String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let token = format!("LAPTRACE-ACTIVE-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let file = std::env::temp_dir().join(format!("{}.js", token.to_ascii_lowercase()));
    std::fs::write(&file, kwin_script(&token)).map_err(|e| format!("kwin script: {e}"))?;
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()).saturating_sub(2);
    let name = token.to_ascii_lowercase();
    let run = (|| {
        let id = parse_script_id(&gdbus("/Scripting", "org.kde.kwin.Scripting.loadScript", &[&file.display().to_string(), &name])?).ok_or("KWin did not load the script")?;
        if id < 0 {
            return Err("KWin refused the script".to_string());
        }
        gdbus(&format!("/Scripting/Script{id}"), "org.kde.kwin.Script.run", &[])?;
        // 5 s: KWin answers in ~0.1 s, but with a game running a probe took 1.3 s and
        // a run of them missed the old 2 s (#392).
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(100));
            let o = cmd("journalctl").args(["--user", "-o", "cat", "-t", "kwin_wayland", "--since", &format!("@{since}")]).output().map_err(|e| format!("journalctl: {e}"))?;
            if let Some(w) = parse_probe(&String::from_utf8_lossy(&o.stdout), &token) {
                return Ok(w);
            }
        }
        Err("KWin did not answer within 5 s".to_string())
    })();
    let _ = gdbus("/Scripting", "org.kde.kwin.Scripting.unloadScript", &[&name]);
    let _ = std::fs::remove_file(&file);
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names() {
        assert_eq!(key_code("Enter"), Some(28));
        assert_eq!(key_code("esc"), Some(1));
        assert_eq!(key_code("down"), Some(108));
        assert_eq!(key_code("a"), Some(30));
        assert_eq!(key_code("z"), Some(44));
        assert_eq!(key_code("1"), Some(2));
        assert_eq!(key_code("0"), Some(11));
        assert_eq!(key_code("f1"), Some(59));
        assert_eq!(key_code("f12"), Some(88));
        assert_eq!(key_code("f13"), None);
        assert_eq!(key_code("drive"), None);
    }

    #[test]
    fn uinput_structs() {
        let d = user_dev(DEVICE_NAME);
        assert_eq!(d.len(), 1116, "sizeof(struct uinput_user_dev)");
        assert_eq!(&d[..DEVICE_NAME.len()], DEVICE_NAME.as_bytes());
        assert_eq!(u16::from_ne_bytes([d[80], d[81]]), BUS_VIRTUAL);
        let e = input_event(EV_KEY, 28, 1);
        assert_eq!(crate::ptt::parse_event(&e), (EV_KEY, 28, 1));
    }

    #[test]
    fn what_counts_as_touching() {
        assert_eq!(touched("wheel", EV_KEY, 0x120, 1, None).as_deref(), Some("a wheel button"));
        assert_eq!(touched("keyboard", EV_KEY, 28, 2, None), None, "autorepeat");
        assert_eq!(touched("keyboard", EV_KEY, 28, 0, None), None, "release");
        let throttle = (0, 0, 65535);
        assert_eq!(touched("wheel", EV_ABS, 2, 3000, Some(&throttle)), None, "noise");
        assert!(touched("wheel", EV_ABS, 2, 9000, Some(&throttle)).is_some(), "pedal pressed");
        assert!(touched("wheel", EV_ABS, 2, 9000, None).is_none(), "axis without range");
        assert!(touched("mouse", EV_ABS, 0, 9000, Some(&throttle)).is_none());
        assert_eq!(device_kind("usb-Gudsen_MOZA_R5_Base_27003E000551333234343336-if02-event-joystick"), Some("wheel"));
        assert_eq!(device_kind("usb-Dell_Dell_USB_Entry_Keyboard-event-kbd"), Some("keyboard"));
        assert_eq!(device_kind("usb-Dell_Dell_USB_Entry_Keyboard-hidraw"), None);
    }

    #[test]
    fn kwin_probe() {
        // as read from a KDE desktop, 2026-11-30
        let j = "something else\nLAPTRACE-ACTIVE-9-1 {\"class\":\"firefox\",\"name\":\"firefox-bin\",\"caption\":\"Laps · laptrace — Mozilla Firefox\"}\n";
        let w = parse_probe(j, "LAPTRACE-ACTIVE-9-1").unwrap().unwrap();
        assert_eq!(w.class, "firefox");
        assert!(!is_evo(&w));
        assert_eq!(parse_probe(j, "LAPTRACE-ACTIVE-9-2"), None);
        assert_eq!(parse_probe("LAPTRACE-ACTIVE-9-3 null", "LAPTRACE-ACTIVE-9-3"), Some(None));
        assert!(is_evo(&Window { class: "steam_app_3058630".into(), ..Default::default() }));
        assert!(is_evo(&Window { name: "assettocorsaevo.exe".into(), ..Default::default() }));
        assert!(is_evo(&Window { caption: "Assetto Corsa EVO".into(), ..Default::default() }));
        assert_eq!(parse_script_id("(0,)\n"), Some(0));
        assert_eq!(parse_script_id("(-1,)"), Some(-1));
        assert!(kwin_script("T").contains("print(\"T \""));
    }

    #[test]
    fn watch_skips_what_it_cannot_read() {
        let dir = std::env::temp_dir().join(format!("laptrace-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("usb-X_Y-hidraw"), b"").unwrap();
        let w = Watch::start_in(&dir);
        assert!(w.watched.is_empty() && w.unreadable.is_empty() && w.hit().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// On the game PC only (`cargo test -- --ignored`): makes the device and destroys it, sending no key.
    #[test]
    #[ignore]
    fn rig_uinput_device_can_be_made() {
        let kb = VirtualKeyboard::create(&[28, 108]).expect("uinput");
        drop(kb);
    }

    /// On the game PC only: KWin answers with the active window.
    #[test]
    #[ignore]
    fn rig_kwin_active_window() {
        let w = active_window().expect("kwin");
        eprintln!("active window: {w:?}");
    }
}
