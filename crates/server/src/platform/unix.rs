//! Linux side of crate::platform: what the modules did before the layer existed.

use super::{LocalTime, Proc};
use std::fs::File;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

pub fn local_time(unix_s: i64) -> Option<LocalTime> {
    let secs = unix_s as libc::time_t;
    // SAFETY: localtime_r only writes into the tm we own.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return None;
    }
    Some(LocalTime {
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1) as u32,
        day: tm.tm_mday as u32,
        hour: tm.tm_hour as u32,
        min: tm.tm_min as u32,
        sec: tm.tm_sec as u32,
        utc_offset_s: tm.tm_gmtoff as i64,
    })
}

pub fn read_exact_at(f: &File, buf: &mut [u8], offset: u64) -> std::io::Result<()> {
    f.read_exact_at(buf, offset)
}

pub fn node_time(m: &std::fs::Metadata) -> Option<f64> {
    Some(m.ctime() as f64 + m.ctime_nsec() as f64 / 1e9)
}

pub fn disk_space(p: &Path) -> Result<(u64, u64), String> {
    let out = Command::new("df").args(["-B1", "--output=avail,size"]).arg(p).output().map_err(|e| e.to_string())?;
    super::parse_df(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| "unreadable df output".into())
}

fn clk_tck() -> f64 {
    // SAFETY: sysconf has no preconditions.
    let t = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if t > 0 { t as f64 } else { 100.0 }
}

/// Clock ticks per second, for /proc/<pid>/stat start times.
pub fn clock_ticks() -> f64 {
    clk_tck()
}

pub fn processes() -> Vec<Proc> {
    let root = Path::new("/proc");
    let btime = std::fs::read_to_string(root.join("stat")).ok().and_then(|s| crate::rigbusy::boot_time(&s));
    let tck = clk_tck();
    let Ok(dir) = std::fs::read_dir(root) else { return vec![] };
    dir.flatten()
        .filter_map(|e| {
            let pid = e.file_name().to_str()?.parse::<u32>().ok()?;
            let d = e.path();
            let name = std::fs::read_to_string(d.join("comm")).unwrap_or_default().trim_end().to_string();
            let cmdline = String::from_utf8_lossy(&std::fs::read(d.join("cmdline")).unwrap_or_default()).into_owned();
            let since = std::fs::read_to_string(d.join("stat"))
                .ok()
                .and_then(|s| crate::rigbusy::start_ticks(&s))
                .zip(btime)
                .map(|(t, b)| b as f64 + t as f64 / tck);
            Some(Proc { pid, name, cmdline, since })
        })
        .collect()
}

/// The scan the launchers always did: each numeric /proc entry but ours, its
/// raw cmdline only (cheap: no comm or stat reads).
pub fn any_cmdline(me: u32, pred: &dyn Fn(&str) -> bool) -> bool {
    let me = me.to_string();
    std::fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
        let name = e.file_name();
        let pid = name.to_string_lossy();
        pid.bytes().all(|b| b.is_ascii_digit()) && pid != me && std::fs::read(e.path().join("cmdline")).is_ok_and(|c| pred(&String::from_utf8_lossy(&c)))
    })
}

pub fn own_process_group(cmd: &mut Command) -> &mut Command {
    cmd.process_group(0)
}

pub fn signal(pid: u32, sig: i32) {
    // SAFETY: kill(2) on our own child's pid.
    unsafe { libc::kill(pid as i32, sig) };
}

pub fn describe_exit(st: ExitStatus) -> String {
    match (st.code(), st.signal()) {
        (Some(0), _) => "exited".into(),
        (Some(c), _) => format!("exited with code {c}"),
        (None, Some(s)) => format!("killed by signal {s}"),
        _ => "exited".into(),
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|h| h.trim().to_string())
        .unwrap_or_default()
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn data_base() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn steam_roots() -> Vec<PathBuf> {
    home_dir().map(|h| vec![h.join(".local/share/Steam"), h.join(".steam/steam")]).unwrap_or_default()
}

pub fn user_folder(library: &Path, app: &str, known: &str) -> PathBuf {
    super::proton_user_folder(library, app, known)
}

pub fn steam_applaunch(linux: impl FnOnce() -> Vec<String>, _app: &str, _extra: &[&str]) -> Vec<String> {
    linux()
}
