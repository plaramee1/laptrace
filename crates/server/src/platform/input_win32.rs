//! Windows input for EVO auto-start and the talk button (#255), the logic half.
//!
//! What crate::evoinput does on Linux, with Windows' own APIs:
//!
//! * keys: `SendInput` with scan codes (games read scan codes, not virtual
//!   keys) instead of a uinput keyboard. Linux key codes 1..88 ARE the PC
//!   set-1 scan codes, so the sequence's key names map 1:1; the arrows and the
//!   Home/End/Page block are the extended (E0) keys.
//! * the active window: `GetForegroundWindow` + its class, title and exe
//!   instead of a KWin script; the same `is_evo` check before every key.
//! * "the driver touched something": winmm joysticks (the wheel and pedals:
//!   a new button press or an axis 8% from its rest position, as on Linux)
//!   plus low-level keyboard and mouse hooks that skip injected input, so the
//!   keys we send ourselves never count.
//!
//! Everything here is plain logic over the [`Win32`] trait, compiled and
//! tested on every platform with a mock; the real calls are in
//! `input_windows.rs` (cfg(windows)). Linux keeps evoinput.rs, unchanged.
#![cfg_attr(not(windows), allow(dead_code))]

use serde::{Deserialize, Serialize};
use std::time::Duration;

// ------------------------------------------------------------------ keys

/// The same key names as evoinput::key_code, giving Linux key codes (a test
/// on Linux keeps the two identical): the sequence is stored as names, the
/// keyboard takes codes, on both platforms.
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

pub const KEY_NAMES: &str = "enter, esc, space, tab, backspace, up, down, left, right, pageup, pagedown, home, end, a-z, 0-9, f1-f12";

pub const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
pub const KEYEVENTF_KEYUP: u32 = 0x0002;
pub const KEYEVENTF_SCANCODE: u32 = 0x0008;

/// (set-1 scan code, extended) for a Linux key code.
pub fn scan_code(linux: u16) -> Option<(u16, bool)> {
    Some(match linux {
        1..=88 => (linux, false),
        102 => (0x47, true), // home
        103 => (0x48, true), // up
        104 => (0x49, true), // page up
        105 => (0x4B, true), // left
        106 => (0x4D, true), // right
        107 => (0x4F, true), // end
        108 => (0x50, true), // down
        109 => (0x51, true), // page down
        _ => return None,
    })
}

/// One KEYBDINPUT: scan code and dwFlags (wVk stays 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub scan: u16,
    pub flags: u32,
}

pub fn key_event(linux: u16, up: bool) -> Option<Key> {
    let (scan, ext) = scan_code(linux)?;
    let mut flags = KEYEVENTF_SCANCODE;
    if ext {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    Some(Key { scan, flags })
}

/// Every key the run will press must be sendable; checked before the first one.
pub fn check_keys(keys: &[u16]) -> Result<(), String> {
    match keys.iter().find(|k| scan_code(**k).is_none()) {
        Some(k) => Err(format!("key code {k} has no Windows scan code")),
        None => Ok(()),
    }
}

// ------------------------------------------------------------------ the calls

/// The Win32 calls this module needs; the real one is input_windows::Real.
pub trait Win32 {
    /// SendInput of these key events, all or an error.
    fn send(&self, keys: &[Key]) -> Result<(), String>;
    /// The foreground window, None when there is none (desktop locked, UAC prompt).
    fn foreground(&self) -> Result<Option<Window>, String>;
    /// The joysticks plugged in now.
    fn joysticks(&self) -> Vec<Joy>;
    /// One joystick's axes and buttons; None when it is gone.
    fn poll(&self, id: u32) -> Option<JoyState>;
}

/// Press, hold, release. The release is sent even when the press failed half way.
pub fn tap<A: Win32 + ?Sized>(api: &A, code: u16, hold: Duration, sleep: impl Fn(Duration)) -> Result<(), String> {
    let down = key_event(code, false).ok_or(format!("key code {code} has no Windows scan code"))?;
    let up = key_event(code, true).unwrap();
    let pressed = api.send(&[down]);
    if pressed.is_ok() {
        sleep(hold);
    }
    let released = api.send(&[up]);
    pressed.and(released).map_err(|e| format!("SendInput: {e}"))
}

// ------------------------------------------------------------------ the window

/// Same shape as evoinput::Window: class = window class, name = exe file
/// name, caption = window title.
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

/// Is this EVO's window? On Windows the exe is AssettoCorsaEVO.exe; the title is checked too.
pub fn is_evo(w: &Window) -> bool {
    let c = format!("{} {}", w.class, w.name).to_ascii_lowercase();
    c.contains("assettocorsaevo") || w.caption.to_ascii_lowercase().contains("assetto corsa evo")
}

/// `C:\...\AssettoCorsaEVO.exe` -> `AssettoCorsaEVO.exe`.
pub fn exe_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// A UTF-16 buffer up to its first NUL.
pub fn wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

// ------------------------------------------------------------------ joysticks

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joy {
    pub id: u32,
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    /// (min, max) of X Y Z R U V.
    pub ranges: [(u32, u32); 6],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JoyState {
    pub axes: [u32; 6],
    pub buttons: u32,
}

/// evoinput::axis_moved: more than 8% of the range from where it was.
pub fn axis_moved(base: u32, now: u32, min: u32, max: u32) -> bool {
    let range = (i64::from(max) - i64::from(min)).abs().max(1);
    (i64::from(now) - i64::from(base)).abs() * 100 > range * 8
}

/// The Linux button code a winmm button index stands for, so ptt's bindings
/// and labels read the same ("button 1" = 0x120, "button 17" = 0x2c0).
pub fn button_code(index: u32) -> u16 {
    if index < 16 { 0x120 + index as u16 } else { 0x2c0 + (index - 16) as u16 }
}

/// Buttons that went down (true) or up (false) between two polls, as Linux codes.
pub fn button_edges(before: u32, now: u32) -> Vec<(u16, bool)> {
    (0..32).filter(|b| (before ^ now) & (1 << b) != 0).map(|b| (button_code(b), now & (1 << b) != 0)).collect()
}

/// What changed between two polls of every joystick's buttons (ptt's talk
/// button on Windows, #263).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ButtonChanges {
    /// Joysticks seen for the first time.
    pub new: Vec<String>,
    /// (joystick, Linux button code, pressed).
    pub edges: Vec<(String, u16, bool)>,
    /// Joysticks gone since the last poll.
    pub gone: Vec<String>,
}

/// Turns repeated `input_windows::poll_buttons` results into ptt's events.
/// Two joysticks with the same name become "name", "name #2", ...
#[derive(Default)]
pub struct ButtonPoller {
    held: Vec<(String, u32)>,
}

impl ButtonPoller {
    pub fn step(&mut self, polled: Vec<(String, u32)>) -> ButtonChanges {
        let mut now: Vec<(String, u32)> = Vec::new();
        for (name, b) in polled {
            let n = now.iter().filter(|(x, _)| *x == name || x.starts_with(&format!("{name} #"))).count();
            now.push((if n == 0 { name } else { format!("{name} #{}", n + 1) }, b));
        }
        let mut c = ButtonChanges::default();
        for (name, b) in &now {
            match self.held.iter().find(|(x, _)| x == name) {
                // Buttons already held when it appears are not presses.
                None => c.new.push(name.clone()),
                Some((_, before)) => c.edges.extend(button_edges(*before, *b).into_iter().map(|(code, down)| (name.clone(), code, down))),
            }
        }
        c.gone = self.held.iter().filter(|(x, _)| !now.iter().any(|(n, _)| n == x)).map(|(x, _)| x.clone()).collect();
        self.held = now;
        c
    }
}

/// The wheel and pedals, polled: their rest positions and the first touch.
pub struct JoyWatch {
    devs: Vec<(Joy, JoyState, u32)>, // (joystick, rest, buttons held last poll)
    pub watched: Vec<String>,
    pub unreadable: Vec<String>,
    pub hit: Option<String>,
}

impl JoyWatch {
    pub fn new<A: Win32 + ?Sized>(api: &A) -> JoyWatch {
        let mut w = JoyWatch { devs: Vec::new(), watched: Vec::new(), unreadable: Vec::new(), hit: None };
        for j in api.joysticks() {
            let label = format!("{} (wheel)", j.name);
            match api.poll(j.id) {
                Some(s) => {
                    w.watched.push(label);
                    w.devs.push((j, s, s.buttons));
                }
                None => w.unreadable.push(label),
            }
        }
        w
    }

    /// One poll of every device; the first touch sticks in `hit`.
    pub fn step<A: Win32 + ?Sized>(&mut self, api: &A) {
        for (j, rest, held) in &mut self.devs {
            let Some(now) = api.poll(j.id) else { continue };
            let pressed = now.buttons & !*held;
            *held = now.buttons;
            let what = if pressed != 0 {
                Some(format!("a wheel button ({})", pressed.trailing_zeros() + 1))
            } else {
                (0..6).find(|&a| j.ranges[a].0 != j.ranges[a].1 && axis_moved(rest.axes[a], now.axes[a], j.ranges[a].0, j.ranges[a].1)).map(|a| format!("a wheel axis ({a})"))
            };
            if let (None, Some(what)) = (&self.hit, what) {
                self.hit = Some(format!("{what} on {} (wheel)", j.name));
            }
        }
    }
}

// ------------------------------------------------------------------ keyboard and mouse hooks

pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_XBUTTONDOWN: u32 = 0x020B;
pub const LLKHF_INJECTED: u32 = 0x10;
pub const LLMHF_INJECTED: u32 = 0x01;

/// A WH_KEYBOARD_LL message: a real key press counts; our own SendInput keys are flagged injected.
pub fn key_touch(msg: u32, flags: u32) -> Option<&'static str> {
    ((msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && flags & LLKHF_INJECTED == 0).then_some("a keyboard button")
}

/// A WH_MOUSE_LL message: a real button press counts (as on Linux, moving does not).
pub fn mouse_touch(msg: u32, flags: u32) -> Option<&'static str> {
    (matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) && flags & LLMHF_INJECTED == 0).then_some("a mouse button")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_poller_events() {
        let mut p = ButtonPoller::default();
        let moza = |b: u32| ("MOZA R5 Base".to_string(), b);
        let c = p.step(vec![moza(0b1)]);
        assert_eq!(c.new, ["MOZA R5 Base"]);
        assert!(c.edges.is_empty(), "held at first sight is not a press");
        let c = p.step(vec![moza(0b101)]);
        assert_eq!(c.edges, [("MOZA R5 Base".to_string(), 0x122, true)]);
        let c = p.step(vec![moza(0b100), ("Pedals".into(), 0), ("Pedals".into(), 0)]);
        assert_eq!(c.edges, [("MOZA R5 Base".to_string(), 0x120, false)]);
        assert_eq!(c.new, ["Pedals", "Pedals #2"]);
        let c = p.step(vec![("Pedals".into(), 0)]);
        assert_eq!(c.gone, ["MOZA R5 Base", "Pedals #2"]);
        assert!(c.edges.is_empty() && c.new.is_empty());
    }
    use std::cell::RefCell;

    #[derive(Default)]
    struct Mock {
        sent: RefCell<Vec<Key>>,
        fail_after: Option<usize>,
        window: Option<Window>,
        joys: Vec<Joy>,
        state: RefCell<Vec<Option<JoyState>>>,
    }

    impl Win32 for Mock {
        fn send(&self, keys: &[Key]) -> Result<(), String> {
            if self.fail_after.is_some_and(|n| self.sent.borrow().len() >= n) {
                return Err("blocked (UIPI)".into());
            }
            self.sent.borrow_mut().extend_from_slice(keys);
            Ok(())
        }
        fn foreground(&self) -> Result<Option<Window>, String> {
            Ok(self.window.clone())
        }
        fn joysticks(&self) -> Vec<Joy> {
            self.joys.clone()
        }
        fn poll(&self, id: u32) -> Option<JoyState> {
            self.state.borrow()[id as usize]
        }
    }

    fn joy(id: u32, name: &str, vid: u16, pid: u16) -> Joy {
        Joy { id, name: name.into(), vid, pid, ranges: [(0, 65535); 6] }
    }

    #[cfg(unix)]
    #[test]
    fn same_key_names_as_linux() {
        assert_eq!(KEY_NAMES, crate::evoinput::KEY_NAMES);
        let mut names: Vec<String> = KEY_NAMES.split(", ").filter(|n| !n.contains('-')).map(String::from).collect();
        names.extend(('a'..='z').chain('0'..='9').map(String::from));
        names.extend((1..=13).map(|f| format!("f{f}")));
        names.extend(["return", "escape", "Enter", "drive", ""].map(String::from));
        for n in &names {
            assert_eq!(key_code(n), crate::evoinput::key_code(n), "{n}");
        }
    }

    #[test]
    fn every_key_name_has_a_scan_code() {
        let mut names: Vec<String> = KEY_NAMES.split(", ").filter(|n| !n.contains('-')).map(String::from).collect();
        names.extend(('a'..='z').chain('0'..='9').map(String::from));
        names.extend((1..=12).map(|f| format!("f{f}")));
        let codes: Vec<u16> = names.iter().map(|n| key_code(n).unwrap()).collect();
        assert!(check_keys(&codes).is_ok());
        assert!(check_keys(&[28, 200]).is_err());
    }

    #[test]
    fn scan_codes() {
        // set-1 make codes (Microsoft's keyboard scan code spec)
        assert_eq!(key_event(key_code("enter").unwrap(), false), Some(Key { scan: 0x1C, flags: KEYEVENTF_SCANCODE }));
        assert_eq!(key_event(key_code("esc").unwrap(), true), Some(Key { scan: 0x01, flags: KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP }));
        assert_eq!(scan_code(key_code("a").unwrap()), Some((0x1E, false)));
        assert_eq!(scan_code(key_code("f12").unwrap()), Some((0x58, false)));
        assert_eq!(scan_code(key_code("down").unwrap()), Some((0x50, true)));
        assert_eq!(key_event(key_code("up").unwrap(), true), Some(Key { scan: 0x48, flags: KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP }));
        assert_eq!(scan_code(key_code("pagedown").unwrap()), Some((0x51, true)));
    }

    #[test]
    fn tap_presses_holds_releases() {
        let m = Mock::default();
        let slept = RefCell::new(Vec::new());
        tap(&m, 108, Duration::from_millis(60), |d| slept.borrow_mut().push(d)).unwrap();
        let s = m.sent.borrow();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].flags & KEYEVENTF_KEYUP, 0);
        assert_ne!(s[1].flags & KEYEVENTF_KEYUP, 0);
        assert_eq!(s[0].scan, s[1].scan);
        assert_eq!(*slept.borrow(), vec![Duration::from_millis(60)]);
        assert!(tap(&m, 999, Duration::ZERO, |_| {}).is_err());
    }

    #[test]
    fn a_failed_send_is_an_error_and_releases() {
        let m = Mock { fail_after: Some(1), ..Default::default() };
        let e = tap(&m, 28, Duration::ZERO, |_| {}).unwrap_err();
        assert!(e.contains("SendInput"), "{e}");
        let m = Mock { fail_after: Some(0), ..Default::default() };
        assert!(tap(&m, 28, Duration::ZERO, |_| panic!("no hold after a failed press")).is_err());
    }

    #[test]
    fn evo_window() {
        let evo = Window { class: "UnrealWindow".into(), name: exe_name(r"D:\SteamLibrary\steamapps\common\Assetto Corsa EVO\AssettoCorsaEVO.exe"), caption: "Assetto Corsa EVO  ".into() };
        assert_eq!(evo.name, "AssettoCorsaEVO.exe");
        assert!(is_evo(&evo));
        assert!(is_evo(&Window { caption: "Assetto Corsa EVO".into(), ..Default::default() }));
        let ff = Window { class: "MozillaWindowClass".into(), name: "firefox.exe".into(), caption: "Laps · laptrace — Mozilla Firefox".into() };
        assert!(!is_evo(&ff));
        assert_eq!(ff.label(), "MozillaWindowClass: Laps · laptrace — Mozilla Firefox");
        let m = Mock { window: Some(evo.clone()), ..Default::default() };
        assert_eq!(m.foreground().unwrap(), Some(evo));
        assert_eq!(wide(&[0x41, 0x42, 0, 0x43]), "AB");
        assert_eq!(exe_name("x.exe"), "x.exe");
    }

    #[test]
    fn wheel_touches() {
        let m = Mock {
            joys: vec![joy(1, "MOZA R5 Base", 0x346E, 0x0004), joy(2, "gone", 1, 2)],
            state: RefCell::new(vec![Some(JoyState::default()), Some(JoyState { axes: [32767, 32767, 0, 0, 0, 0], buttons: 0 }), None]),
            ..Default::default()
        };
        let mut w = JoyWatch::new(&m);
        assert_eq!(w.watched, vec!["MOZA R5 Base (wheel)"]);
        assert_eq!(w.unreadable, vec!["gone (wheel)"]);
        // noise: 3% of the range
        m.state.borrow_mut()[1] = Some(JoyState { axes: [32767 + 2000, 32767, 1500, 0, 0, 0], buttons: 0 });
        w.step(&m);
        assert_eq!(w.hit, None);
        m.state.borrow_mut()[1] = Some(JoyState { axes: [32767, 32767, 9000, 0, 0, 0], buttons: 0 });
        w.step(&m);
        assert_eq!(w.hit.as_deref(), Some("a wheel axis (2) on MOZA R5 Base (wheel)"));
        m.state.borrow_mut()[1] = Some(JoyState { axes: [32767, 32767, 0, 0, 0, 0], buttons: 1 << 3 });
        w.step(&m);
        assert_eq!(w.hit.as_deref(), Some("a wheel axis (2) on MOZA R5 Base (wheel)"), "the first touch sticks");
    }

    #[test]
    fn a_button_held_from_the_start_is_not_a_press() {
        let m = Mock { joys: vec![joy(0, "wheel", 1, 2)], state: RefCell::new(vec![Some(JoyState { buttons: 1, ..Default::default() })]), ..Default::default() };
        let mut w = JoyWatch::new(&m);
        w.step(&m);
        assert_eq!(w.hit, None);
        m.state.borrow_mut()[0] = Some(JoyState { buttons: 1 | 1 << 16, ..Default::default() });
        w.step(&m);
        assert_eq!(w.hit.as_deref(), Some("a wheel button (17) on wheel (wheel)"));
        m.state.borrow_mut()[0] = None; // unplugged
        w.step(&m);
    }

    #[test]
    fn button_codes() {
        assert_eq!([button_code(0), button_code(15), button_code(16), button_code(31)], [0x120, 0x12f, 0x2c0, 0x2cf]);
        assert_eq!(button_edges(0b0101, 0b0110), vec![(0x120, false), (0x121, true)]);
        assert!(button_edges(7, 7).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn buttons_read_like_linux() {
        assert_eq!(crate::ptt::button_label(button_code(0)), "button 1");
        assert_eq!(crate::ptt::button_label(button_code(15)), "button 16");
        assert_eq!(crate::ptt::button_label(button_code(16)), "button 17");
        assert_eq!(crate::ptt::button_label(button_code(31)), "button 32");
    }

    #[test]
    fn hooks_skip_injected_input() {
        assert_eq!(key_touch(WM_KEYDOWN, 0), Some("a keyboard button"));
        assert_eq!(key_touch(WM_SYSKEYDOWN, 0x20), Some("a keyboard button"));
        assert_eq!(key_touch(WM_KEYDOWN, LLKHF_INJECTED), None, "our own SendInput");
        assert_eq!(key_touch(WM_KEYDOWN + 1, 0), None, "key up");
        assert_eq!(mouse_touch(WM_LBUTTONDOWN, 0), Some("a mouse button"));
        assert_eq!(mouse_touch(WM_XBUTTONDOWN, 0), Some("a mouse button"));
        assert_eq!(mouse_touch(WM_LBUTTONDOWN, LLMHF_INJECTED), None);
        assert_eq!(mouse_touch(0x0200, 0), None, "a move");
    }
}
