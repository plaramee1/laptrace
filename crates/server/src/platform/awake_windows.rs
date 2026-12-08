//! Keep the screen on while recording, Windows side (awake.rs).
//!
//! `SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED)`
//! holds for the thread that called it, so the hold is a thread of its own
//! that sets the state, waits until it is told to let go, and clears it. If
//! the server dies the thread dies with it and Windows drops the request.

use std::sync::mpsc;
use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT};

pub struct Holder {
    stop: mpsc::Sender<()>,
    thread: std::thread::JoinHandle<()>,
}

impl Holder {
    pub fn how(&self) -> &'static str {
        "Windows"
    }
}

pub async fn hold(_why: &str) -> Result<Holder, String> {
    let (stop, rx) = mpsc::channel::<()>();
    let (ok_tx, ok_rx) = mpsc::channel::<bool>();
    let thread = std::thread::spawn(move || {
        // SAFETY: plain Win32 call, no pointers.
        let prev = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
        let _ = ok_tx.send(prev != 0);
        let _ = rx.recv(); // until released (or the Holder is dropped)
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    });
    match ok_rx.recv() {
        Ok(true) => Ok(Holder { stop, thread }),
        _ => Err("SetThreadExecutionState refused".into()),
    }
}

pub async fn release(h: Holder) {
    let _ = h.stop.send(());
    let _ = tokio::task::spawn_blocking(move || h.thread.join()).await;
}

/// A display that is already off: ES_DISPLAY_REQUIRED alone does not turn it
/// back on, a (zero) mouse move does. Windows does not say whether it was off,
/// so this never reports a wake.
pub async fn wake() -> Option<String> {
    let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: 0 } } };
    // SAFETY: one valid INPUT, its size given.
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
    None
}
