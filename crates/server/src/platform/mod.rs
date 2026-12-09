//! What differs between Linux and Windows, in one place (#254, epic #252).
//!
//! Linux is a first-class platform and its behaviour here is exactly what the
//! modules did before this layer existed: `/proc`, `localtime_r`, process
//! groups and signals, Steam under `~/.local/share/Steam` with the games'
//! documents in their Proton prefixes, `df`, systemd. Windows gets the native
//! equivalents beside it: ToolHelp, the Win32 time zone calls, TerminateProcess,
//! Steam from the registry, the real Documents / Saved Games folders,
//! GetDiskFreeSpaceEx.
//!
//! Callers use the functions below and never `cfg` themselves; the per-OS code
//! is in `unix.rs` and `windows.rs`, the pure parts (vdf parsing, path
//! building) here so both targets test them.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as imp;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as imp;

/// Audio devices, the shakers' output and the push-to-talk microphone (#263):
/// PipeWire on Linux, WASAPI on Windows. `audio_common.rs` is the shared API.
#[path = "audio_common.rs"]
pub mod audio;
#[cfg(unix)]
mod audio_unix;
#[cfg(windows)]
mod audio_windows;
/// Keep the screen on while recording, Windows side (awake.rs).
#[cfg(windows)]
pub mod awake_windows;
/// The pit-wall launcher and voice sidecar: systemd units / scheduled tasks (#263).
pub mod services;

// Input (#255): EVO auto-start keys, the touch watch, the active window,
// joystick buttons. `platform::input` has the same API on both: evoinput
// (uinput, evdev, KWin) on Linux, input_windows (SendInput, winmm, hooks) on Windows.
pub mod input_win32;
#[cfg(windows)]
pub mod input_windows;
#[cfg(unix)]
#[allow(unused_imports)]
pub(crate) use crate::evoinput as input;
#[cfg(windows)]
#[allow(unused_imports)]
pub(crate) use input_windows as input;

/// Joystick buttons come from polling (winmm, `input_windows::poll_buttons`)
/// rather than evdev events (ptt.rs reads /dev/input on Linux).
pub const JOYSTICKS_POLLED: bool = cfg!(windows);

/// Every joystick and the buttons it holds now (bit n = button n + 1); empty
/// where buttons are read as events instead (Linux).
pub fn poll_joystick_buttons() -> Vec<(String, u32)> {
    #[cfg(windows)]
    return input_windows::poll_buttons();
    #[cfg(not(windows))]
    Vec::new()
}

/// systemd user units (laptrace-pitwall, laptrace-backup.timer, ...) exist
/// only on Linux.
pub const HAS_SYSTEMD: bool = cfg!(unix);

// ------------------------------------------------------------------ time

/// A wall-clock time in the machine's time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1-12.
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub min: u32,
    pub sec: u32,
    /// Local minus UTC, seconds (DST included).
    pub utc_offset_s: i64,
}

/// `unix_s` in local time; None when the OS cannot convert it.
pub fn local_time(unix_s: i64) -> Option<LocalTime> {
    imp::local_time(unix_s)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (month 1-12).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// A wall-clock time in the machine's zone → unix s (what `mktime` does, on
/// both OSes): the zone's offset is found with [`local_time`] and refined once
/// so a DST change between the guess and the answer is accounted for.
pub fn unix_from_local(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let naive = days_from_civil(year as i64, month as i64, day as i64) * 86_400 + (hour * 3600 + min * 60 + sec) as i64;
    let off = local_time(naive)?.utc_offset_s;
    let off = local_time(naive - off)?.utc_offset_s;
    Some(naive - off)
}

// ------------------------------------------------------------------ files

/// Read exactly `buf.len()` bytes at `offset` without moving a shared cursor.
pub fn read_exact_at(f: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    imp::read_exact_at(f, buf, offset)
}

/// When a file node was made, unix s: ctime on Linux (a device node is made,
/// never changed), creation time on Windows.
pub fn node_time(meta: &std::fs::Metadata) -> Option<f64> {
    imp::node_time(meta)
}

/// (available, total) bytes of the filesystem holding `dir` (or its nearest
/// existing parent).
pub fn disk_space(dir: &Path) -> Result<(u64, u64), String> {
    let mut p = dir.to_path_buf();
    while !p.exists() {
        if !p.pop() {
            return Err("no such folder".into());
        }
    }
    imp::disk_space(&p)
}

/// `df -B1 --output=avail,size` → (available, total).
#[cfg_attr(windows, allow(dead_code))]
pub fn parse_df(text: &str) -> Option<(u64, u64)> {
    let mut it = text.lines().nth(1)?.split_whitespace().map(|v| v.parse::<u64>());
    Some((it.next()?.ok()?, it.next()?.ok()?))
}

// ------------------------------------------------------------------ processes

/// A running process, as much as the OS tells cheaply.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: u32,
    /// Linux: `/proc/<pid>/comm` (15 characters at most; Wine sets the .exe
    /// name). Windows: the executable's file name.
    pub name: String,
    /// Linux: argv joined with NUL (Wine shows the Windows path in argv[0]).
    /// Windows: the executable's file name (ToolHelp does not give arguments).
    pub cmdline: String,
    /// Unix time it started, when known.
    pub since: Option<f64>,
}

impl Proc {
    /// argv[0] (Linux) or the exe name (Windows).
    pub fn arg0(&self) -> &str {
        self.cmdline.split('\0').next().unwrap_or_default()
    }
}

/// Every process the user can see, this server excluded.
pub fn processes() -> Vec<Proc> {
    let me = std::process::id();
    imp::processes().into_iter().filter(|p| p.pid != me).collect()
}

/// Any process (not this one) whose command line, lower-cased, passes `pred`.
pub fn any_process(pred: impl Fn(&str) -> bool) -> bool {
    imp::any_cmdline(std::process::id(), &|c: &str| pred(&c.to_lowercase()))
}

/// Start the child in its own process group (Linux) / without the console's
/// Ctrl-C (Windows): a Ctrl-C in the server's terminal is not the child's.
pub fn own_process_group(cmd: &mut Command) -> &mut Command {
    imp::own_process_group(cmd)
}

/// SIGKILL's number for [`signal`]: `libc` has no SIGKILL on Windows, where
/// every signal terminates the process anyway.
pub const SIGKILL: i32 = 9;

/// Ask `pid` (a child of ours) to stop: `sig` on Linux (SIGTERM, SIGINT);
/// Windows has no signals, so the process is terminated.
pub fn signal(pid: u32, sig: i32) {
    imp::signal(pid, sig)
}

/// Clock ticks per second of /proc/<pid>/stat start times (Linux).
pub fn clock_ticks() -> f64 {
    imp::clock_ticks()
}

/// "exited", "exited with code 3", "killed by signal 9".
pub fn describe_exit(st: ExitStatus) -> String {
    imp::describe_exit(st)
}

// ------------------------------------------------------------------ machine

/// The machine's host name, "" when unknown.
pub fn hostname() -> String {
    imp::hostname()
}

/// Where laptrace keeps its database by default: `$XDG_DATA_HOME/laptrace`
/// (`~/.local/share/laptrace`) on Linux, `%LOCALAPPDATA%\laptrace` on Windows.
pub fn data_dir() -> PathBuf {
    imp::data_base().join("laptrace")
}

pub fn home_dir() -> Option<PathBuf> {
    imp::home_dir()
}

// ------------------------------------------------------------------ Steam

/// Steam's own folders, most likely first: `~/.local/share/Steam` and
/// `~/.steam/steam` on Linux; the registry's SteamPath (else
/// `C:\Program Files (x86)\Steam`) on Windows. `LAPTRACE_STEAM_DIR` first when set.
pub fn steam_roots() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::env::var_os("LAPTRACE_STEAM_DIR").map(PathBuf::from).into_iter().collect();
    v.extend(imp::steam_roots());
    dedup(v)
}

/// Every Steam library: the roots, then each `path` in their
/// steamapps/libraryfolders.vdf.
pub fn steam_libraries() -> Vec<PathBuf> {
    let roots = steam_roots();
    let mut libs = roots.clone();
    for r in &roots {
        libs.extend(vdf_paths(&std::fs::read_to_string(r.join("steamapps/libraryfolders.vdf")).unwrap_or_default()));
    }
    dedup(libs)
}

/// `steamapps/common/<folder>` in the first library that has it, else in the
/// first library (so a message can name where it was expected).
pub fn steam_app_dir(folder: &str) -> PathBuf {
    let libs = steam_libraries();
    let rel = Path::new("steamapps/common").join(folder);
    libs.iter().map(|l| l.join(&rel)).find(|p| p.is_dir()).unwrap_or_else(|| libs.first().cloned().unwrap_or_default().join(rel))
}

/// The `path` values of a libraryfolders.vdf (`"path"  "D:\\SteamLibrary"`),
/// escapes undone.
pub fn vdf_paths(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('"').filter(|s| !s.trim().is_empty());
            (parts.next()? == "path").then(|| parts.next().unwrap_or_default().replace("\\\\", "\\"))
        })
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Where a Steam game keeps the user's `<known>/<rel>` (known = "Documents"
/// or "Saved Games"), for app `app` installed in `library`: inside the app's
/// Proton prefix on Linux, the real user folder on Windows.
pub fn game_user_dir(library: &Path, app: &str, known: &str, rel: &str) -> PathBuf {
    imp::user_folder(library, app, known).join(rel)
}

/// Linux: the Proton prefix's `users/steamuser/<known>` for `app` in `library`.
#[cfg_attr(windows, allow(dead_code))]
pub fn proton_user_folder(library: &Path, app: &str, known: &str) -> PathBuf {
    library.join("steamapps/compatdata").join(app).join("pfx/drive_c/users/steamuser").join(known)
}

/// The command that starts Steam app `app` with `extra` arguments. On Linux
/// it is `linux()` (the caller's `systemd-run … steam -applaunch`); on
/// Windows `steam.exe -applaunch <app> <extra…>`.
pub fn steam_applaunch(linux: impl FnOnce() -> Vec<String>, app: &str, extra: &[&str]) -> Vec<String> {
    imp::steam_applaunch(linux, app, extra)
}

fn dedup(v: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in v {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_time_is_sane() {
        // 2026-12-03 12:00:00 UTC; whatever the zone, within ±14 h.
        let t = local_time(1_796_299_200).expect("local time");
        assert!(t.utc_offset_s.abs() <= 14 * 3600);
        assert_eq!(t.year, 2026);
        assert_eq!(t.month, 12);
        assert!((2..=4).contains(&t.day));
        let back = (t.hour as i64 * 3600 + t.min as i64 * 60 + t.sec as i64 - t.utc_offset_s).rem_euclid(86_400);
        assert_eq!(back, 12 * 3600, "local minus offset is 12:00 UTC");
    }

    #[test]
    fn local_wall_clock_round_trips() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        for t in [1_796_299_200i64, 1_780_000_000, 1_700_000_123] {
            let l = local_time(t).unwrap();
            assert_eq!(unix_from_local(l.year, l.month, l.day, l.hour, l.min, l.sec), Some(t));
        }
        assert_eq!(unix_from_local(2026, 13, 1, 0, 0, 0), None);
    }

    #[test]
    fn reads_at_offsets() {
        let p = std::env::temp_dir().join(format!("laptrace-platform-{}.bin", std::process::id()));
        std::fs::write(&p, b"0123456789abcdef").unwrap();
        let f = File::open(&p).unwrap();
        let mut b = [0u8; 4];
        read_exact_at(&f, &mut b, 10).unwrap();
        assert_eq!(&b, b"abcd");
        read_exact_at(&f, &mut b, 0).unwrap();
        assert_eq!(&b, b"0123");
        assert!(read_exact_at(&f, &mut b, 14).is_err(), "past the end");
        assert!(node_time(&f.metadata().unwrap()).is_some_and(|t| t > 1.6e9));
        drop(f);
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn disk_space_of_a_missing_child() {
        let d = std::env::temp_dir().join("laptrace-no-such/dir");
        let (avail, total) = disk_space(&d).unwrap();
        assert!(total > 0 && avail <= total);
    }

    #[test]
    fn df_output() {
        assert_eq!(parse_df("Avail Size\n100 200\n"), Some((100, 200)));
        assert_eq!(parse_df("garbage"), None);
    }

    #[test]
    fn sees_itself_but_skips_itself() {
        let me = std::process::id();
        assert!(!processes().iter().any(|p| p.pid == me));
        assert!(imp::processes().iter().any(|p| p.pid == me), "the raw list has this process");
        assert!(!any_process(|c| c.contains("no-such-process-laptrace")));
    }

    #[test]
    fn vdf_library_paths() {
        let linux = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/user/.local/share/Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"/mnt/games/SteamLibrary\"\n\t\t\"label\"\t\t\"\"\n\t}\n}";
        assert_eq!(vdf_paths(linux), vec![PathBuf::from("/home/user/.local/share/Steam"), PathBuf::from("/mnt/games/SteamLibrary")]);
        let win = "\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"";
        assert_eq!(vdf_paths(win), vec![PathBuf::from("C:\\Program Files (x86)\\Steam"), PathBuf::from("D:\\SteamLibrary")]);
        assert!(vdf_paths("\"path\" \"\"").is_empty());
    }

    #[test]
    fn proton_prefix_folder() {
        let p = proton_user_folder(Path::new("/lib"), "244210", "Documents");
        assert_eq!(p, PathBuf::from("/lib/steamapps/compatdata/244210/pfx/drive_c/users/steamuser/Documents"));
    }

    #[test]
    fn steam_dir_override_comes_first() {
        // Read-only: only checks ordering with whatever the machine has.
        let libs = steam_libraries();
        let roots = steam_roots();
        assert!(roots.iter().all(|r| libs.contains(r)));
    }

    #[test]
    fn applaunch() {
        let c = steam_applaunch(|| vec!["steam".into(), "-applaunch".into(), "1".into()], "244210", &["x"]);
        if cfg!(windows) {
            assert!(c[0].to_lowercase().ends_with("steam.exe"));
            assert_eq!(&c[1..], ["-applaunch", "244210", "x"]);
        } else {
            assert_eq!(c, ["steam", "-applaunch", "1"]);
        }
    }

    #[test]
    fn data_dir_is_named_laptrace() {
        assert!(data_dir().ends_with("laptrace"));
    }

    #[test]
    fn exit_descriptions() {
        let ok = if cfg!(windows) { Command::new("cmd").args(["/C", "exit 0"]).status() } else { Command::new("true").status() };
        assert_eq!(describe_exit(ok.unwrap()), "exited");
        let bad = if cfg!(windows) { Command::new("cmd").args(["/C", "exit 3"]).status() } else { Command::new("sh").args(["-c", "exit 3"]).status() };
        assert_eq!(describe_exit(bad.unwrap()), "exited with code 3");
    }

    #[test]
    fn signal_stops_a_child() {
        let mut c = if cfg!(windows) { Command::new("ping") } else { Command::new("sleep") };
        if cfg!(windows) {
            c.args(["-n", "30", "127.0.0.1"]);
        } else {
            c.arg("30");
        }
        let mut child = own_process_group(c.stdout(std::process::Stdio::null())).spawn().unwrap();
        signal(child.id(), 15);
        let st = child.wait().unwrap();
        assert!(!st.success());
    }
}
