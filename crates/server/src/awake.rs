//! Keep the screen on while laptrace records (Settings → Video, "Keep the
//! screen on while recording", default on).
//!
//! Found on the build PC: with nobody at the desk the desktop turned the
//! monitors off after its idle timeout (DPMS), the compositor stopped
//! drawing, and OBS's PipeWire screen capture kept handing out the last frame.
//! 84 of 85 unattended recordings were one frozen desktop picture with live
//! game audio. Worse, the capture does not recover when the screen comes back
//! on: on KDE Plasma 6 it stayed on the picture from when the screen first went
//! off, for hours, through screens on and new recordings (OBS's own "inhibit
//! sleep" only holds while it records). So the screen must not go off at all
//! while laptrace may record: while OBS is recording (any recording laptrace
//! sees, not only the ones it started), while OBS is connected with Auto record
//! on (laptrace will start one when a game runs), and while the night training
//! loop is running, laptrace asks the desktop not to blank the screen, and
//! wakes it if it is already off:
//!
//! - Linux: `org.freedesktop.ScreenSaver.Inhibit` on the session bus (KDE
//!   Plasma, GNOME, Xfce, LXQt, ...); else `org.gnome.SessionManager.Inhibit`
//!   with the idle flag; else `systemd-inhibit --what=idle`. The D-Bus cookie
//!   belongs to laptrace's bus connection, so the desktop drops it by itself if
//!   the server dies; the systemd-inhibit child exits when its stdin closes.
//! - Windows: `SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED)`
//!   on a thread that lives as long as the hold (platform/awake_windows.rs).
//!
//! Waking a screen that is already off: `SimulateUserActivity` on the same
//! D-Bus service, then whichever of `kscreen-doctor --dpms on` (KDE),
//! `wlopm --on '*'` (wlroots), `swaymsg 'output * dpms on'`,
//! `xset dpms force on` (X11) is installed, until /sys/class/drm says every
//! connected output is on. docs/video.md has what works where.
//!
//! The supervisor polls every 2 s and compares what is wanted with what is
//! held, so every way a recording can end (OBS stopped, OBS closed, the
//! connection dropped, the setting turned off) releases the hold.

use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What the Video page shows about the hold.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// The screen is being kept on now.
    pub held: bool,
    /// Why: "recording", "auto record" or "night training".
    pub why: Option<String>,
    /// How: "ScreenSaver", "GNOME session", "systemd-inhibit", "Windows".
    pub how: Option<String>,
    /// The last attempt failed (nothing to hold the screen with).
    pub error: Option<String>,
}

static STATUS: Mutex<Status> = Mutex::new(Status { held: false, why: None, how: None, error: None });

pub fn status() -> Status {
    STATUS.lock().unwrap().clone()
}

/// Why the screen must stay on, or None. `setting`: Keep the screen on while
/// recording; `standby`: OBS is connected and Auto record is on.
pub fn want(setting: bool, recording: bool, standby: bool, night: bool) -> Option<&'static str> {
    if !setting {
        None
    } else if recording {
        Some("recording")
    } else if night {
        Some("night training")
    } else if standby {
        Some("auto record")
    } else {
        None
    }
}

/// Some connected output is off, from (status, dpms) pairs of /sys/class/drm/*.
pub fn any_off(outputs: &[(String, String)]) -> bool {
    outputs.iter().any(|(st, d)| st.trim() == "connected" && d.trim() == "Off")
}

/// /sys/class/drm/*/{status,dpms}; empty where there is no such folder (Windows, containers).
pub fn drm_outputs() -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir("/sys/class/drm") else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let p = e.path();
            Some((std::fs::read_to_string(p.join("status")).ok()?, std::fs::read_to_string(p.join("dpms")).ok()?))
        })
        .collect()
}

/// The desktop variables a display tool needs, from `systemctl --user
/// show-environment` output, for the ones missing from our own environment (a
/// server started from a shell over ssh has none of them).
#[cfg_attr(windows, allow(dead_code))]
pub fn missing_display_env(show_env: &str, have: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    const WANT: [&str; 4] = ["WAYLAND_DISPLAY", "DISPLAY", "XDG_RUNTIME_DIR", "SWAYSOCK"];
    show_env
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| WANT.contains(k) && !have(k))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Background task: hold or release as wanted. `db`: for the setting.
pub fn spawn(db: PathBuf) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        let (mut setting, mut auto) = (true, false);
        let mut n = 0u32;
        let mut held: Option<(imp::Holder, &'static str)> = None;
        let mut failed_at: Option<Instant> = None;
        loop {
            tick.tick().await;
            if n % 5 == 0 {
                let db = db.clone();
                (setting, auto) = tokio::task::spawn_blocking(move || crate::store::open(&db).map(|c| crate::video::load(&c)).map(|s| (s.keep_awake, s.auto_record))).await.ok().and_then(|r| r.ok()).unwrap_or((setting, auto));
            }
            n = n.wrapping_add(1);
            let obs = crate::video::obs_state();
            let wanted = want(setting, obs.recording, auto && obs.connected, crate::mlnight::busy_now());
            match (wanted, held.take()) {
                (Some(why), None) => {
                    if failed_at.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                        continue;
                    }
                    match imp::hold(&format!("laptrace: {why}")).await {
                        Ok(h) => {
                            eprintln!("laptrace-server: keeping the screen on ({why}, {})", h.how());
                            *STATUS.lock().unwrap() = Status { held: true, why: Some(why.into()), how: Some(h.how().into()), error: None };
                            failed_at = None;
                            if let Some(w) = imp::wake().await {
                                eprintln!("laptrace-server: the screen was off: woke it ({w})");
                            }
                            held = Some((h, why));
                        }
                        Err(e) => {
                            if failed_at.is_none() && STATUS.lock().unwrap().error.as_deref() != Some(e.as_str()) {
                                eprintln!("laptrace-server: could not keep the screen on: {e}");
                            }
                            failed_at = Some(Instant::now());
                            *STATUS.lock().unwrap() = Status { error: Some(e), ..Status::default() };
                        }
                    }
                }
                (Some(why), Some((h, _))) => {
                    STATUS.lock().unwrap().why = Some(why.into());
                    held = Some((h, why));
                    // Turned off anyway (a hotkey, a monitor's own timer, a lock screen): on again.
                    if n % 15 == 0 && any_off(&drm_outputs()) {
                        if let Some(w) = imp::wake().await {
                            eprintln!("laptrace-server: the screen went off while recording: woke it ({w})");
                        }
                    }
                }
                (None, Some((h, _))) => {
                    imp::release(h).await;
                    eprintln!("laptrace-server: the screen may sleep again");
                    *STATUS.lock().unwrap() = Status::default();
                }
                (None, None) => failed_at = None,
            }
        }
    });
}

#[cfg(windows)]
use crate::platform::awake_windows as imp;

#[cfg(unix)]
mod imp {
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    const SS: [(&str, &str, &str); 2] = [
        ("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver", "org.freedesktop.ScreenSaver"),
        ("org.freedesktop.ScreenSaver", "/ScreenSaver", "org.freedesktop.ScreenSaver"),
    ];
    const GNOME: (&str, &str, &str) = ("org.gnome.SessionManager", "/org/gnome/SessionManager", "org.gnome.SessionManager");
    /// GNOME's inhibit flag "idle" (session goes idle → screen blank).
    const GNOME_IDLE: u32 = 8;

    pub enum Holder {
        /// The cookie lives as long as this connection.
        Dbus { conn: zbus::Connection, at: (&'static str, &'static str, &'static str), uninhibit: &'static str, cookie: u32 },
        Logind(Child),
    }

    impl Holder {
        pub fn how(&self) -> &'static str {
            match self {
                Holder::Dbus { at, .. } if at.0 == GNOME.0 => "GNOME session",
                Holder::Dbus { .. } => "ScreenSaver",
                Holder::Logind(_) => "systemd-inhibit",
            }
        }
    }

    async fn call_u32<B>(conn: &zbus::Connection, at: (&str, &str, &str), method: &str, body: &B) -> Result<u32, String>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        let fut = conn.call_method(Some(at.0), at.1, Some(at.2), method, body);
        let reply = tokio::time::timeout(Duration::from_secs(3), fut).await.map_err(|_| "no answer".to_string())?.map_err(|e| e.to_string())?;
        reply.body().deserialize::<u32>().map_err(|e| e.to_string())
    }

    pub async fn hold(why: &str) -> Result<Holder, String> {
        let mut errs = Vec::new();
        match zbus::Connection::session().await {
            Ok(conn) => {
                for at in SS {
                    match call_u32(&conn, at, "Inhibit", &("laptrace", why)).await {
                        Ok(cookie) => return Ok(Holder::Dbus { conn, at, uninhibit: "UnInhibit", cookie }),
                        Err(e) => errs.push(format!("ScreenSaver: {e}")),
                    }
                }
                match call_u32(&conn, GNOME, "Inhibit", &("laptrace", 0u32, why, GNOME_IDLE)).await {
                    Ok(cookie) => return Ok(Holder::Dbus { conn, at: GNOME, uninhibit: "Uninhibit", cookie }),
                    Err(e) => errs.push(format!("GNOME: {e}")),
                }
            }
            Err(e) => errs.push(format!("session bus: {e}")),
        }
        // Holds while `cat` waits on our stdin: it ends when we close it or die.
        let child = Command::new("systemd-inhibit")
            .args(["--what=idle", "--who=laptrace", &format!("--why={why}"), "--mode=block", "cat"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(mut c) => {
                tokio::time::sleep(Duration::from_millis(300)).await;
                match c.try_wait() {
                    Ok(None) => return Ok(Holder::Logind(c)),
                    _ => errs.push("systemd-inhibit refused".into()),
                }
            }
            Err(e) => errs.push(format!("systemd-inhibit: {e}")),
        }
        Err(errs.join("; "))
    }

    pub async fn release(h: Holder) {
        match h {
            Holder::Dbus { conn, at, uninhibit, cookie } => {
                let body = (cookie,);
                let fut = conn.call_method(Some(at.0), at.1, Some(at.2), uninhibit, &body);
                let _ = tokio::time::timeout(Duration::from_secs(3), fut).await;
                // Dropping the connection releases it anyway.
            }
            Holder::Logind(mut c) => {
                drop(c.stdin.take()); // EOF: cat exits, the inhibit ends
                tokio::time::sleep(Duration::from_millis(200)).await;
                if !matches!(c.try_wait(), Ok(Some(_))) {
                    let _ = c.kill();
                }
                let _ = tokio::task::spawn_blocking(move || c.wait()).await;
            }
        }
    }

    fn off_now() -> bool {
        super::any_off(&super::drm_outputs())
    }

    async fn wait_on() -> bool {
        for _ in 0..25 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if !off_now() {
                return true;
            }
        }
        false
    }

    /// Turn the screen back on if an output is off. What worked, or None.
    pub async fn wake() -> Option<String> {
        if !off_now() {
            return None;
        }
        let mut tried = Vec::new();
        if let Ok(conn) = zbus::Connection::session().await {
            // KDE: the screen the power manager turned off for idleness comes back on.
            let fut = conn.call_method(Some(SS[0].0), SS[0].1, Some(SS[0].2), "SimulateUserActivity", &());
            let ok = matches!(tokio::time::timeout(Duration::from_secs(3), fut).await, Ok(Ok(_)));
            if ok && wait_on().await {
                return Some("SimulateUserActivity".into());
            }
            tried.push(format!("SimulateUserActivity ({})", if ok { "still off" } else { "refused" }));
            // GNOME: ending the screen shield's blank turns the screen on.
            let fut = conn.call_method(Some("org.gnome.ScreenSaver"), "/org/gnome/ScreenSaver", Some("org.gnome.ScreenSaver"), "SetActive", &(false,));
            let ok = matches!(tokio::time::timeout(Duration::from_secs(3), fut).await, Ok(Ok(_)));
            if ok && wait_on().await {
                return Some("GNOME ScreenSaver.SetActive(false)".into());
            }
            tried.push(format!("GNOME SetActive ({})", if ok { "still off" } else { "refused" }));
        }
        let env = tokio::task::spawn_blocking(|| {
            let out = Command::new("systemctl").args(["--user", "show-environment"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            super::missing_display_env(&out, |k| std::env::var_os(k).is_some())
        })
        .await
        .unwrap_or_default();
        let cmds: [&[&str]; 4] = [&["kscreen-doctor", "--dpms", "on"], &["wlopm", "--on", "*"], &["swaymsg", "output * dpms on"], &["xset", "dpms", "force", "on"]];
        for c in cmds {
            let env = env.clone();
            let ran = tokio::task::spawn_blocking(move || Command::new(c[0]).args(&c[1..]).envs(env).stdout(Stdio::null()).stderr(Stdio::null()).status()).await;
            match ran {
                Ok(Ok(st)) if st.success() => {
                    if wait_on().await {
                        return Some(c.join(" "));
                    }
                    tried.push(format!("{} (still off)", c[0]));
                }
                Ok(Ok(st)) => tried.push(format!("{} ({st})", c[0])),
                _ => {} // not installed
            }
        }
        eprintln!("laptrace-server: the screen is off and nothing turned it on: tried {} (see docs/video.md)", tried.join(", "));
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wanted_while_recording_or_night_and_setting_on() {
        assert_eq!(want(true, true, false, false), Some("recording"));
        assert_eq!(want(true, false, false, true), Some("night training"));
        assert_eq!(want(true, true, true, true), Some("recording"));
        assert_eq!(want(true, false, true, false), Some("auto record"), "OBS connected, Auto record on: a recording may start any time");
        assert_eq!(want(true, false, false, false), None);
        assert_eq!(want(false, true, true, true), None, "setting off");
    }

    #[test]
    fn display_env_fills_only_what_is_missing() {
        let show = "LANG=C\nWAYLAND_DISPLAY=wayland-1\nDISPLAY=:0\nXDG_RUNTIME_DIR=/run/user/1000\n";
        let got = missing_display_env(show, |k| k == "DISPLAY");
        assert_eq!(got, vec![("WAYLAND_DISPLAY".to_string(), "wayland-1".to_string()), ("XDG_RUNTIME_DIR".to_string(), "/run/user/1000".to_string())]);
        assert!(missing_display_env("", |_| false).is_empty());
    }

    #[test]
    fn off_only_counts_connected_outputs() {
        let o = |s: &str, d: &str| (format!("{s}\n"), format!("{d}\n"));
        assert!(!any_off(&[o("disconnected", "Off"), o("connected", "On")]));
        assert!(any_off(&[o("connected", "On"), o("connected", "Off")]));
        assert!(!any_off(&[]));
    }
}
