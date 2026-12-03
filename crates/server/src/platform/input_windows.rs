//! Windows input (#255), the real calls: SendInput, the foreground window,
//! winmm joysticks and low-level keyboard/mouse hooks. Same API as
//! crate::evoinput on Linux (`platform::input` is one or the other), so EVO
//! auto-start and car registration run unchanged:
//!
//! * `VirtualKeyboard::create(keys)` / `tap(code, hold)`: nothing to create on
//!   Windows; create checks every key has a scan code.
//! * `Watch::start()`, `hit()`, `watched`, `unreadable`: the wheel (winmm,
//!   polled every 10 ms) plus real keyboard and mouse presses.
//! * `active_window()` and `is_evo()`.
//! * `poll_buttons()`: every joystick's buttons, for the talk button.
//!
//! The logic is in input_win32.rs, tested on every platform with a mock.

// Nothing calls platform::input yet: the callers switch from evoinput once the
// whole server runs on Windows (#256).
#![allow(dead_code, unused_imports)]

use super::input_win32::{self as w, Joy, JoyState, JoyWatch, Key, Win32};
pub use super::input_win32::{KEY_NAMES, Window, is_evo, key_code};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Media::Multimedia::{JOYCAPSW, JOYINFOEX, joyGetDevCapsW, joyGetNumDevs, joyGetPosEx};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, SendInput};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowTextW, GetWindowThreadProcessId, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PostThreadMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_QUIT,
};

/// The real Win32.
pub struct Real;

const JOYERR_NOERROR: u32 = 0;
/// JOY_RETURNX | Y | Z | R | U | V | POV | BUTTONS (windows-sys has no JOY_RETURNALL).
const JOY_RETURNALL: u32 = 0xFF;

impl Win32 for Real {
    fn send(&self, keys: &[Key]) -> Result<(), String> {
        let inputs: Vec<INPUT> = keys
            .iter()
            .map(|k| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: 0, wScan: k.scan, dwFlags: k.flags, time: 0, dwExtraInfo: 0 } } })
            .collect();
        // SAFETY: a valid array of INPUTs and its element size.
        let n = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        if n as usize == inputs.len() {
            Ok(())
        } else {
            Err(format!("{} of {} keys sent ({})", n, inputs.len(), std::io::Error::last_os_error()))
        }
    }

    fn foreground(&self) -> Result<Option<Window>, String> {
        // SAFETY: plain Win32 calls on a window handle; buffers sized as passed.
        unsafe {
            let hwnd: HWND = GetForegroundWindow();
            if hwnd.is_null() {
                return Ok(None);
            }
            let mut buf = [0u16; 512];
            let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            let class = w::wide(&buf[..n.max(0) as usize]);
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            let caption = w::wide(&buf[..n.max(0) as usize]);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let mut name = String::new();
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !h.is_null() {
                let mut path = [0u16; 1024];
                let mut len = path.len() as u32;
                if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut len) != 0 {
                    name = w::exe_name(&w::wide(&path[..len as usize]));
                }
                CloseHandle(h);
            }
            Ok(Some(Window { class, name, caption }))
        }
    }

    fn joysticks(&self) -> Vec<Joy> {
        super::audio_windows::warm_up(); // #263: winmm's first use must not race WASAPI's
        let mut out = Vec::new();
        // SAFETY: winmm fills a JOYCAPSW of the size given.
        let n = unsafe { joyGetNumDevs() };
        for id in 0..n {
            let mut c: JOYCAPSW = unsafe { std::mem::zeroed() };
            if unsafe { joyGetDevCapsW(id as usize, &mut c, std::mem::size_of::<JOYCAPSW>() as u32) } != JOYERR_NOERROR {
                continue;
            }
            if self.poll(id).is_none() {
                continue; // a slot with nothing plugged in
            }
            let (pname, mid, pid) = (c.szPname, c.wMid, c.wPid);
            let ranges = [(c.wXmin, c.wXmax), (c.wYmin, c.wYmax), (c.wZmin, c.wZmax), (c.wRmin, c.wRmax), (c.wUmin, c.wUmax), (c.wVmin, c.wVmax)];
            let name = w::wide(&pname);
            out.push(Joy { id, name: if name.is_empty() { format!("joystick {}", id + 1) } else { name }, vid: mid, pid, ranges });
        }
        out
    }

    fn poll(&self, id: u32) -> Option<JoyState> {
        let mut j: JOYINFOEX = unsafe { std::mem::zeroed() };
        j.dwSize = std::mem::size_of::<JOYINFOEX>() as u32;
        j.dwFlags = JOY_RETURNALL;
        // SAFETY: a JOYINFOEX with dwSize set.
        if unsafe { joyGetPosEx(id, &mut j) } != JOYERR_NOERROR {
            return None;
        }
        Some(JoyState { axes: [j.dwXpos, j.dwYpos, j.dwZpos, j.dwRpos, j.dwUpos, j.dwVpos], buttons: j.dwButtons })
    }
}

/// The window in front. Instant on Windows (KWin's takes a few hundred ms).
pub fn active_window() -> Result<Option<Window>, String> {
    Real.foreground()
}

/// Every joystick, with the buttons held now (bit n = button n + 1;
/// input_win32::button_edges turns two polls into ptt's Linux button codes).
pub fn poll_buttons() -> Vec<(String, u32)> {
    Real.joysticks().into_iter().filter_map(|j| Some((j.name, Real.poll(j.id)?.buttons))).collect()
}

// ------------------------------------------------------------------ keys

pub struct VirtualKeyboard;

impl VirtualKeyboard {
    pub fn create(keys: &[u16]) -> Result<VirtualKeyboard, String> {
        w::check_keys(keys)?;
        Ok(VirtualKeyboard)
    }

    pub fn tap(&self, code: u16, hold: Duration) -> Result<(), String> {
        w::tap(&Real, code, hold, std::thread::sleep)
    }
}

// ------------------------------------------------------------------ real input

/// Where the hook procedures write: one Watch at a time (auto-start runs one sequence at a time).
static HOOK_HIT: Mutex<Option<Arc<Mutex<Option<String>>>>> = Mutex::new(None);

fn hook_hit(what: Option<&'static str>) {
    let Some(what) = what else { return };
    if let Ok(g) = HOOK_HIT.lock()
        && let Some(hit) = g.as_ref()
    {
        let mut h = hit.lock().unwrap();
        if h.is_none() {
            *h = Some(what.to_string());
        }
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for WH_KEYBOARD_LL, lparam is a KBDLLHOOKSTRUCT.
        let k = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        hook_hit(w::key_touch(wparam as u32, k.flags));
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for WH_MOUSE_LL, lparam is an MSLLHOOKSTRUCT.
        let m = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        hook_hit(w::mouse_touch(wparam as u32, m.flags));
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// The real input devices, read until dropped; `hit` holds the first touch.
pub struct Watch {
    stop: Arc<AtomicBool>,
    hit: Arc<Mutex<Option<String>>>,
    hook_thread: u32,
    pub watched: Vec<String>,
    pub unreadable: Vec<String>,
}

impl Watch {
    pub fn start() -> Watch {
        let stop = Arc::new(AtomicBool::new(false));
        let hit = Arc::new(Mutex::new(None));
        let joys = JoyWatch::new(&Real);
        let (mut watched, mut unreadable) = (joys.watched.clone(), joys.unreadable.clone());
        {
            let (stop, hit) = (stop.clone(), hit.clone());
            std::thread::spawn(move || {
                let mut joys = joys;
                while !stop.load(Ordering::Relaxed) {
                    joys.step(&Real);
                    if let Some(h) = joys.hit.take() {
                        let mut g = hit.lock().unwrap();
                        if g.is_none() {
                            *g = Some(h);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
        }
        // Keyboard and mouse: low-level hooks need a message loop on their thread.
        *HOOK_HIT.lock().unwrap() = Some(hit.clone());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: hooks installed and removed on this thread, which pumps messages until WM_QUIT.
            unsafe {
                let module = GetModuleHandleW(std::ptr::null());
                let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), module, 0);
                let ms = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0);
                let _ = tx.send((GetCurrentThreadId(), !kb.is_null(), !ms.is_null()));
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
                if !kb.is_null() {
                    UnhookWindowsHookEx(kb);
                }
                if !ms.is_null() {
                    UnhookWindowsHookEx(ms);
                }
            }
        });
        let (hook_thread, kb, ms) = rx.recv_timeout(Duration::from_secs(2)).unwrap_or((0, false, false));
        for (ok, label) in [(kb, "keyboards"), (ms, "mice")] {
            if ok { watched.push(label.to_string()) } else { unreadable.push(label.to_string()) }
        }
        Watch { stop, hit, hook_thread, watched, unreadable }
    }

    pub fn hit(&self) -> Option<String> {
        self.hit.lock().unwrap().clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(mut g) = HOOK_HIT.lock()
            && g.as_ref().is_some_and(|h| Arc::ptr_eq(h, &self.hit))
        {
            *g = None;
        }
        if self.hook_thread != 0 {
            // SAFETY: ends the hook thread's message loop.
            unsafe { PostThreadMessageW(self.hook_thread, WM_QUIT, 0, 0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Under Wine or on Windows: the calls link and answer without sending a key.
    #[test]
    fn calls_answer() {
        let _ = active_window().expect("foreground");
        let _ = poll_buttons();
        assert!(VirtualKeyboard::create(&[28, 108]).is_ok());
        assert!(VirtualKeyboard::create(&[200]).is_err());
        let w = Watch::start();
        assert!(w.hit().is_none() || !w.watched.is_empty());
        drop(w);
        assert!(HOOK_HIT.lock().unwrap().is_none());
        // one test: HOOK_HIT is global
        let hit = Arc::new(Mutex::new(None));
        *HOOK_HIT.lock().unwrap() = Some(hit.clone());
        hook_hit(None);
        assert_eq!(*hit.lock().unwrap(), None);
        hook_hit(Some("a keyboard button"));
        hook_hit(Some("a mouse button"));
        assert_eq!(hit.lock().unwrap().as_deref(), Some("a keyboard button"));
        *HOOK_HIT.lock().unwrap() = None;
    }
}
