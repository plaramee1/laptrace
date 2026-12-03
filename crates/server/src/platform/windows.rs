//! Windows side of crate::platform: Win32 through windows-sys, no shell tools.

use super::{LocalTime, Proc};
use std::ffi::OsString;
use std::fs::File;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::FileExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE, SYSTEMTIME};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, TerminateProcess, CREATE_NEW_PROCESS_GROUP, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};

/// 100 ns intervals between 1601-01-01 and 1970-01-01.
const EPOCH_DIFF: i64 = 116_444_736_000_000_000;

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn from_wide(w: &[u16]) -> String {
    let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    OsString::from_wide(&w[..n]).to_string_lossy().into_owned()
}

fn filetime(t100: i64) -> FILETIME {
    FILETIME { dwLowDateTime: t100 as u32, dwHighDateTime: (t100 >> 32) as u32 }
}

fn ft_value(f: &FILETIME) -> i64 {
    ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64
}

pub fn local_time(unix_s: i64) -> Option<LocalTime> {
    let utc_ft = filetime(unix_s.checked_mul(10_000_000)?.checked_add(EPOCH_DIFF)?);
    // SAFETY: plain out-parameters on the stack.
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&utc_ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return None;
        }
        let mut local_ft: FILETIME = std::mem::zeroed();
        if SystemTimeToFileTime(&local, &mut local_ft) == 0 {
            return None;
        }
        let offset = (ft_value(&local_ft) - ft_value(&utc_ft)) / 10_000_000;
        Some(LocalTime {
            year: local.wYear as i32,
            month: local.wMonth as u32,
            day: local.wDay as u32,
            hour: local.wHour as u32,
            min: local.wMinute as u32,
            sec: local.wSecond as u32,
            utc_offset_s: offset,
        })
    }
}

pub fn read_exact_at(f: &File, mut buf: &mut [u8], mut offset: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        match f.seek_read(buf, offset) {
            Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "failed to fill whole buffer")),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub fn node_time(m: &std::fs::Metadata) -> Option<f64> {
    let t = m.created().or_else(|_| m.modified()).ok()?;
    t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs_f64())
}

pub fn disk_space(p: &Path) -> Result<(u64, u64), String> {
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut avail, mut total) = (0u64, 0u64);
    // SAFETY: w is NUL-terminated; the outputs are ours.
    let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut avail, &mut total, std::ptr::null_mut()) };
    if ok == 0 { Err(std::io::Error::last_os_error().to_string()) } else { Ok((avail, total)) }
}

fn start_time(pid: u32) -> Option<f64> {
    // SAFETY: the handle is checked and closed; the FILETIMEs are ours.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut c: FILETIME = std::mem::zeroed();
        let (mut e, mut k, mut u): (FILETIME, FILETIME, FILETIME) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
        let ok = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        CloseHandle(h);
        (ok != 0 && ft_value(&c) > EPOCH_DIFF).then(|| (ft_value(&c) - EPOCH_DIFF) as f64 / 1e7)
    }
}

fn snapshot() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    // SAFETY: ToolHelp snapshot walked with a correctly sized entry, then closed.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            out.push((e.th32ProcessID, from_wide(&e.szExeFile)));
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

pub fn processes() -> Vec<Proc> {
    snapshot().into_iter().map(|(pid, exe)| Proc { pid, name: exe.clone(), cmdline: exe, since: start_time(pid) }).collect()
}

pub fn any_cmdline(me: u32, pred: &dyn Fn(&str) -> bool) -> bool {
    snapshot().iter().any(|(pid, exe)| *pid != me && pred(exe))
}

pub fn own_process_group(cmd: &mut Command) -> &mut Command {
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP)
}

pub fn signal(pid: u32, _sig: i32) {
    // SAFETY: the handle is checked and closed.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

pub fn describe_exit(st: ExitStatus) -> String {
    match st.code() {
        Some(0) => "exited".into(),
        Some(c) => format!("exited with code {c}"),
        None => "exited".into(),
    }
}

/// No /proc on Windows; only rigbusy's /proc reader asks.
pub fn clock_ticks() -> f64 {
    100.0
}

pub fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default().to_ascii_lowercase()
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

pub fn data_base() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).or_else(|| home_dir().map(|h| h.join("AppData/Local"))).unwrap_or_else(|| PathBuf::from("."))
}

fn registry_string(subkey: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(subkey), wide(value));
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: buf and len describe a writable buffer; strings are NUL-terminated.
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut len) };
    (r == 0).then(|| from_wide(&buf)).filter(|s| !s.is_empty())
}

pub fn steam_roots() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = registry_string("Software\\Valve\\Steam", "SteamPath").map(|s| PathBuf::from(s.replace('/', "\\"))).into_iter().collect();
    v.push(PathBuf::from("C:\\Program Files (x86)\\Steam"));
    v
}

/// The user's real `Documents` / `Saved Games` (the shell's default places
/// under %USERPROFILE%; a OneDrive-redirected Documents is not followed yet).
pub fn user_folder(_library: &Path, _app: &str, known: &str) -> PathBuf {
    home_dir().unwrap_or_default().join(known)
}

pub fn steam_applaunch(_linux: impl FnOnce() -> Vec<String>, app: &str, extra: &[&str]) -> Vec<String> {
    let root = steam_roots().into_iter().find(|r| r.join("steam.exe").is_file()).unwrap_or_else(|| PathBuf::from("C:\\Program Files (x86)\\Steam"));
    let mut c = vec![root.join("steam.exe").display().to_string(), "-applaunch".into(), app.to_string()];
    c.extend(extra.iter().map(|s| s.to_string()));
    c
}
