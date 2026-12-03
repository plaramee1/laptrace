//! PC health log (#202): the evidence the next freeze leaves behind.
//!
//! On 2026-12-02 the PC hard-froze 4 times (AC EVO + GPU training + cargo) and the
//! journal simply stopped, with no kernel or NVRM line. So every 10 s this
//! samples per GPU (temperature, power, SM and memory clocks, load, VRAM, any
//! new Xid line in the kernel log), the CPU temperature, the load average,
//! free RAM and swap, and which game runs — and appends it as one JSON line to
//! an hourly file under `~/.local/share/laptrace/health/`, fsynced each time,
//! so the last samples before a freeze are on disk. Files older than 24 h are
//! removed.
//!
//! Every sample carries the boot id (/proc/sys/kernel/random/boot_id), so after
//! a reboot the page shows the last samples of the previous boot beside the
//! current ones. A server restart without a reboot keeps the same boot id and
//! simply continues the log.
//!
//! GET /api/rig/health?hours=N (1–24) → `{boot, now, samples, previous}`.
//! Off with LAPTRACE_HEALTHLOG=off; the folder can be moved with
//! LAPTRACE_HEALTH_DIR (test servers). Notes: the health log doc in docs/.

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const EVERY: Duration = Duration::from_secs(10);
/// Hours kept on disk.
pub const KEEP_H: u64 = 24;
/// Samples of the previous boot shown (15 min).
const PREVIOUS_N: usize = 90;
/// Most points sent to a chart.
const MAX_POINTS: usize = 1000;
/// nvidia-smi or journalctl taking longer than this is given up (a wedged GPU
/// can make nvidia-smi hang).
const TOOL_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Gpu {
    pub i: u32,
    pub name: String,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
    pub sm_mhz: Option<f32>,
    pub mem_mhz: Option<f32>,
    pub util: Option<f32>,
    pub vram_mb: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    /// Unix time, seconds.
    pub t: f64,
    pub boot: String,
    pub load: [f32; 3],
    pub mem_avail_mb: u32,
    pub mem_total_mb: u32,
    pub swap_used_mb: u32,
    pub cpu_c: Option<f32>,
    pub gpus: Vec<Gpu>,
    /// Kernel lines naming an Xid (NVIDIA driver error) since the last sample.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub xid: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
}

// ---------------------------------------------------------------- parsing

fn num(s: &str) -> Option<f32> {
    s.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// `nvidia-smi --query-gpu=index,name,temperature.gpu,power.draw,clocks.sm,clocks.mem,utilization.gpu,memory.used --format=csv,noheader,nounits`
pub fn parse_nvidia(csv: &str) -> Vec<Gpu> {
    csv.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').map(str::trim).collect();
            if f.len() < 8 {
                return None;
            }
            Some(Gpu {
                i: f[0].parse().ok()?,
                name: f[1].trim_start_matches("NVIDIA ").trim_start_matches("GeForce ").to_string(),
                temp_c: num(f[2]),
                power_w: num(f[3]),
                sm_mhz: num(f[4]),
                mem_mhz: num(f[5]),
                util: num(f[6]),
                vram_mb: num(f[7]),
            })
        })
        .collect()
}

pub const NVIDIA_QUERY: &str = "--query-gpu=index,name,temperature.gpu,power.draw,clocks.sm,clocks.mem,utilization.gpu,memory.used";

pub fn parse_loadavg(s: &str) -> [f32; 3] {
    let mut it = s.split_whitespace().map(|v| v.parse().unwrap_or(0.0));
    [it.next().unwrap_or(0.0), it.next().unwrap_or(0.0), it.next().unwrap_or(0.0)]
}

/// (available, total, swap used) in MB from /proc/meminfo.
pub fn parse_meminfo(s: &str) -> (u32, u32, u32) {
    let kb = |key: &str| -> u64 {
        s.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.split_whitespace().next()?.parse().ok())
            .unwrap_or(0)
    };
    let mb = |k: u64| (k / 1024) as u32;
    (mb(kb("MemAvailable")), mb(kb("MemTotal")), mb(kb("SwapTotal").saturating_sub(kb("SwapFree"))))
}

/// The CPU temperature among hwmon sensors (name, temp1_input in m°C):
/// AMD's k10temp (Tctl) or Intel's coretemp (package), else none.
pub fn pick_cpu_temp(sensors: &[(String, i64)]) -> Option<f32> {
    ["k10temp", "zenpower", "coretemp"]
        .iter()
        .find_map(|want| sensors.iter().find(|(n, _)| n == want))
        .map(|(_, m)| *m as f32 / 1000.0)
}

/// Kernel log lines naming an Xid (`NVRM: Xid (PCI:0000:01:00): 79, …`).
pub fn xid_lines(log: &str) -> Vec<String> {
    log.lines().filter(|l| l.contains("Xid")).map(|l| l.trim().chars().take(240).collect()).collect()
}

// ---------------------------------------------------------------- the ring

/// The hourly file a time falls in.
pub fn segment(dir: &Path, t: f64) -> PathBuf {
    dir.join(format!("h-{}.jsonl", (t / 3600.0).floor() as u64))
}

fn segment_hour(p: &Path) -> Option<u64> {
    p.file_name()?.to_str()?.strip_prefix("h-")?.strip_suffix(".jsonl")?.parse().ok()
}

/// Segments, oldest first.
fn segments(dir: &Path) -> Vec<(u64, PathBuf)> {
    let mut v: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| Some((segment_hour(&e.path())?, e.path()))).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Remove segments wholly older than KEEP_H before `now`.
pub fn prune(dir: &Path, now: f64) {
    let first = (now / 3600.0).floor() as u64 - KEEP_H;
    for (h, p) in segments(dir) {
        if h < first {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Append one sample and fsync it. A line torn by a freeze is closed first so
/// the new sample stays readable.
pub fn append(dir: &Path, s: &Sample) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = segment(dir, s.t);
    let new = !path.exists();
    let mut f = std::fs::OpenOptions::new().create(true).append(true).read(true).open(&path)?;
    let mut line = serde_json::to_string(s).map_err(std::io::Error::other)?;
    line.push('\n');
    let len = f.metadata()?.len();
    if len > 0 {
        let mut last = [0u8];
        f.seek(SeekFrom::Start(len - 1))?;
        f.read_exact(&mut last)?;
        if last[0] != b'\n' {
            line.insert(0, '\n');
        }
    }
    f.write_all(line.as_bytes())?;
    f.sync_data()?;
    if new {
        // The new file's name must survive too.
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

/// Every readable sample from `since` on, oldest first.
pub fn read_since(dir: &Path, since: f64) -> Vec<Sample> {
    let first = (since / 3600.0).floor() as u64;
    let mut out = Vec::new();
    for (h, p) in segments(dir) {
        if h < first {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        out.extend(text.lines().filter_map(|l| serde_json::from_str::<Sample>(l).ok()).filter(|s| s.t >= since));
    }
    out.sort_by(|a, b| a.t.total_cmp(&b.t));
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct Previous {
    pub boot: String,
    /// The last sample's time: the machine froze or shut down after it.
    pub last_t: f64,
    pub samples: Vec<Sample>,
}

/// The last samples of the boot before `boot`, from samples oldest first.
pub fn previous_boot(all: &[Sample], boot: &str) -> Option<Previous> {
    let end = all.iter().rposition(|s| s.boot != boot)?;
    let prev = &all[end].boot;
    let mut start = end;
    while start > 0 && all[start - 1].boot == *prev && end - (start - 1) < PREVIOUS_N {
        start -= 1;
    }
    Some(Previous { boot: prev.clone(), last_t: all[end].t, samples: all[start..=end].to_vec() })
}

/// At most `max` samples, evenly picked, keeping the newest (and any with an Xid).
pub fn thin(all: Vec<Sample>, max: usize) -> Vec<Sample> {
    if all.len() <= max || max == 0 {
        return all;
    }
    let step = all.len().div_ceil(max);
    let n = all.len();
    all.into_iter().enumerate().filter(|(i, s)| (n - 1 - i) % step == 0 || !s.xid.is_empty()).map(|(_, s)| s).collect()
}

// ---------------------------------------------------------------- probes

fn now_s() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

pub fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id").map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Run a tool, giving up after TOOL_TIMEOUT.
fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let mut child = Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return reader.join().ok().filter(|_| st.success()),
            Ok(None) if t0.elapsed() < TOOL_TIMEOUT => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn hwmon() -> Vec<(String, i64)> {
    let Ok(rd) = std::fs::read_dir("/sys/class/hwmon") else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let name = std::fs::read_to_string(e.path().join("name")).ok()?.trim().to_string();
            let t = std::fs::read_to_string(e.path().join("temp1_input")).ok()?.trim().parse().ok()?;
            Some((name, t))
        })
        .collect()
}

pub fn take(boot: &str, since: f64) -> Sample {
    let t = now_s();
    let (mem_avail_mb, mem_total_mb, swap_used_mb) = parse_meminfo(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default());
    let gpus = run("nvidia-smi", &[NVIDIA_QUERY, "--format=csv,noheader,nounits"]).map(|s| parse_nvidia(&s)).unwrap_or_default();
    let since_arg = format!("@{}", since.floor() as u64);
    let xid = run("journalctl", &["-k", "-q", "--no-pager", "-o", "short-iso", "--since", &since_arg]).map(|s| xid_lines(&s)).unwrap_or_default();
    Sample {
        t,
        boot: boot.to_string(),
        load: parse_loadavg(&std::fs::read_to_string("/proc/loadavg").unwrap_or_default()),
        mem_avail_mb,
        mem_total_mb,
        swap_used_mb,
        cpu_c: pick_cpu_temp(&hwmon()),
        gpus,
        xid,
        game: crate::rigbusy::running().map(|g| g.game.to_string()),
    }
}

// ---------------------------------------------------------------- service

static DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn dir_for(db_path: &Path) -> PathBuf {
    std::env::var_os("LAPTRACE_HEALTH_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| db_path.parent().unwrap_or(Path::new(".")).join("health"))
}

/// Start the sampler thread (unless LAPTRACE_HEALTHLOG=off).
pub fn spawn(db_path: &Path) {
    let dir = dir_for(db_path);
    let _ = DIR.set(dir.clone());
    if std::env::var("LAPTRACE_HEALTHLOG").is_ok_and(|v| v == "off") {
        return;
    }
    std::thread::Builder::new()
        .name("healthlog".into())
        .spawn(move || {
            let boot = boot_id();
            let mut last = now_s() - EVERY.as_secs_f64();
            let mut n = 0u64;
            loop {
                let s = take(&boot, last);
                last = s.t;
                if let Err(e) = append(&dir, &s) {
                    if n % 360 == 0 {
                        eprintln!("healthlog: {}: {e}", dir.display());
                    }
                }
                if n % 360 == 0 {
                    prune(&dir, s.t);
                }
                n += 1;
                std::thread::sleep(EVERY);
            }
        })
        .expect("healthlog thread");
}

#[derive(Deserialize)]
struct Q {
    hours: Option<f64>,
}

#[derive(Serialize)]
pub struct Log {
    pub boot: String,
    pub now: f64,
    pub every_s: u64,
    pub samples: Vec<Sample>,
    pub previous: Option<Previous>,
}

pub fn log(dir: &Path, boot: &str, now: f64, hours: f64) -> Log {
    let hours = hours.clamp(0.1, KEEP_H as f64);
    let all = read_since(dir, now - KEEP_H as f64 * 3600.0);
    let previous = previous_boot(&all, boot);
    let from = now - hours * 3600.0;
    let samples = thin(all.into_iter().filter(|s| s.t >= from && s.boot == boot).collect(), MAX_POINTS);
    Log { boot: boot.to_string(), now, every_s: EVERY.as_secs(), samples, previous }
}

async fn log_http(State(_): State<crate::Shared>, Query(q): Query<Q>) -> Json<Log> {
    let dir = DIR.get().cloned().unwrap_or_else(|| PathBuf::from("health"));
    let hours = q.hours.unwrap_or(1.0);
    let l = tokio::task::spawn_blocking(move || log(&dir, &boot_id(), now_s(), hours)).await.expect("healthlog read");
    Json(l)
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/rig/health", get(log_http))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("laptrace-healthlog-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn s(t: f64, boot: &str) -> Sample {
        Sample { t, boot: boot.into(), load: [1.0, 2.0, 3.0], mem_total_mb: 64000, ..Default::default() }
    }

    #[test]
    fn nvidia_csv_from_rig() {
        let g = parse_nvidia("0, NVIDIA GeForce RTX 3070 Ti, 52, 79.16, 1815, 9251, 33, 2791\n1, NVIDIA GeForce RTX 5070 Ti, 51, [N/A], 2482, 13801, 0, 2135\n");
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].name, "RTX 3070 Ti");
        assert_eq!((g[0].temp_c, g[0].power_w, g[0].sm_mhz, g[0].util), (Some(52.0), Some(79.16), Some(1815.0), Some(33.0)));
        assert_eq!((g[1].i, g[1].power_w, g[1].vram_mb), (1, None, Some(2135.0)));
        assert!(parse_nvidia("No devices were found\n").is_empty());
    }

    #[test]
    fn proc_files_and_sensors() {
        assert_eq!(parse_loadavg("4.23 4.69 4.68 3/2052 274207\n"), [4.23, 4.69, 4.68]);
        let mi = "MemTotal:       65536000 kB\nMemFree:  100 kB\nMemAvailable:   32768000 kB\nSwapTotal: 8388608 kB\nSwapFree: 7340032 kB\n";
        assert_eq!(parse_meminfo(mi), (32000, 64000, 1024));
        let sensors = vec![("nvme".to_string(), 40850), ("k10temp".to_string(), 61250)];
        assert_eq!(pick_cpu_temp(&sensors), Some(61.25));
        assert_eq!(pick_cpu_temp(&sensors[..1]), None);
        let log = "Dec 02 kernel: usb 1-1: new device\nDec 02 kernel: NVRM: Xid (PCI:0000:01:00): 79, pid=1234, GPU has fallen off the bus.\n";
        assert_eq!(xid_lines(log), vec!["Dec 02 kernel: NVRM: Xid (PCI:0000:01:00): 79, pid=1234, GPU has fallen off the bus.".to_string()]);
    }

    #[test]
    fn appended_samples_survive_a_restart_and_a_torn_line() {
        let dir = tmp("ring");
        let t0 = 1_764_700_000.0;
        append(&dir, &s(t0, "A")).unwrap();
        append(&dir, &s(t0 + 10.0, "A")).unwrap();
        // A freeze tears the last write in half.
        let seg = segment(&dir, t0 + 20.0);
        let mut f = std::fs::OpenOptions::new().append(true).open(&seg).unwrap();
        f.write_all(br#"{"t":1764700020.0,"boot":"A","lo"#).unwrap();
        drop(f);
        // The "restarted" process reads what is on disk and carries on.
        append(&dir, &s(t0 + 30.0, "B")).unwrap();
        let got = read_since(&dir, t0 - 1.0);
        assert_eq!(got.iter().map(|s| s.t).collect::<Vec<_>>(), vec![t0, t0 + 10.0, t0 + 30.0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn segments_are_hourly_and_pruned_after_a_day() {
        let dir = tmp("prune");
        let now = 1_764_700_000.0;
        for h in [30.0, 25.0, 23.0, 1.0, 0.0] {
            append(&dir, &s(now - h * 3600.0, "A")).unwrap();
        }
        assert_eq!(segments(&dir).len(), 5);
        prune(&dir, now);
        let left = read_since(&dir, 0.0);
        assert_eq!(left.len(), 3, "{:?}", left.iter().map(|s| (now - s.t) / 3600.0).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_previous_boot_is_its_last_samples() {
        let mut all: Vec<Sample> = (0..200).map(|i| s(i as f64 * 10.0, "old")).collect();
        all.extend((0..5).map(|i| s(5000.0 + i as f64 * 10.0, "now")));
        let p = previous_boot(&all, "now").unwrap();
        assert_eq!(p.boot, "old");
        assert_eq!(p.last_t, 1990.0);
        assert_eq!(p.samples.len(), PREVIOUS_N);
        assert_eq!(p.samples.last().unwrap().t, 1990.0);
        assert!(previous_boot(&all[200..], "now").is_none());
    }

    #[test]
    fn log_splits_boots_and_thins() {
        let dir = tmp("log");
        let now = 1_764_700_000.0;
        for i in 0..30 {
            append(&dir, &s(now - 7200.0 + i as f64 * 10.0, "old")).unwrap();
        }
        for i in 0..20 {
            append(&dir, &s(now - 200.0 + i as f64 * 10.0, "now")).unwrap();
        }
        let l = log(&dir, "now", now, 1.0);
        assert_eq!(l.samples.len(), 20);
        assert!(l.samples.iter().all(|s| s.boot == "now"));
        assert_eq!(l.previous.as_ref().map(|p| p.samples.len()), Some(30));
        let mut many: Vec<Sample> = (0..2500).map(|i| s(i as f64, "x")).collect();
        many[3].xid = vec!["Xid 79".into()];
        let t = thin(many, MAX_POINTS);
        assert!(t.len() <= MAX_POINTS + 1);
        assert_eq!(t.last().unwrap().t, 2499.0);
        assert!(t.iter().any(|s| !s.xid.is_empty()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
