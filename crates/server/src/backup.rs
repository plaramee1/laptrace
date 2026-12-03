//! Nightly backup of the lap database, with a copy kept off this PC (#203).
//!
//! `laptrace-server backup` (run by laptrace-backup.timer at 04:30) copies the
//! database with SQLite's online-backup API, so the copy is consistent while
//! the server writes; the source is opened read-only. The copy is checked
//! (`PRAGMA quick_check`), gzipped to `backups/laptrace-YYYYMMDD-HHMMSS.db.gz`
//! (written as a hidden `.part` file, then renamed), and the folder is pruned
//! to the newest backup of each of the last 14 days plus the newest of each of
//! the last 8 weeks. Only file names of that exact shape are ever removed.
//!
//! Then, if a remote copy is set (the `backup_remote` setting: `host:folder`
//! over ssh, or an absolute local folder such as a mounted NAS), the kept
//! `.db.gz` files are mirrored there with rsync. Only `laptrace-*.db.gz` files
//! are touched on the far side. What happened is written to
//! `backups/status.json`, which the Health page reads.
//!
//! `laptrace-server restore <backup> <new.db>` unpacks a backup into a NEW
//! file (it refuses to write over anything) and checks it. Putting it in place
//! of the live database is a manual step: docs/backup.md.

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::health::{Check, Level};

/// Settings key for the remote copy target.
pub const REMOTE_KEY: &str = "backup_remote";
const DAILY: usize = 14;
const WEEKLY: usize = 8;
/// The backup runs nightly; older than this is late (#203).
pub const LATE_H: f64 = 48.0;
const STATUS: &str = "status.json";
const SSH: &str = "ssh -o BatchMode=yes -o ConnectTimeout=10 -o StrictHostKeyChecking=accept-new";

// ---------------------------------------------------------------- names and rotation

/// `laptrace-YYYYMMDD-HHMMSS.db` (the old, uncompressed ones) or `.db.gz`:
/// (stamp "YYYYMMDD-HHMMSS", days since 1970-01-01).
pub fn parse_name(name: &str) -> Option<(String, i64)> {
    let rest = name.strip_prefix("laptrace-")?;
    let stamp = rest.strip_suffix(".db.gz").or_else(|| rest.strip_suffix(".db"))?;
    let b = stamp.as_bytes();
    if b.len() != 15 || b[8] != b'-' || !b.iter().enumerate().all(|(i, c)| i == 8 || c.is_ascii_digit()) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| stamp[r].parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(4..6)?, n(6..8)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((stamp.to_string(), days_from_civil(y, m, d)))
}

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Monday-based week number (1970-01-01 was a Thursday).
fn week(days: i64) -> i64 {
    (days + 3).div_euclid(7)
}

/// The backups to keep among `names`: the newest of each of the newest 14
/// days, and the newest of each of the newest 8 weeks. Names that are not
/// backups are neither kept nor returned for removal by `prune_list`.
pub fn keep(names: &[String]) -> BTreeSet<String> {
    let mut v: Vec<(String, i64, &String)> = names.iter().filter_map(|n| parse_name(n).map(|(s, d)| (s, d, n))).collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(b.2.cmp(a.2)));
    let (mut days, mut weeks, mut out) = (Vec::new(), Vec::new(), BTreeSet::new());
    for (_, d, n) in v {
        if !days.contains(&d) && days.len() < DAILY {
            days.push(d);
            out.insert(n.clone());
        }
        let w = week(d);
        if !weeks.contains(&w) && weeks.len() < WEEKLY {
            weeks.push(w);
            out.insert(n.clone());
        }
    }
    out
}

/// Backup files in `names` that rotation removes.
pub fn prune_list(names: &[String]) -> Vec<String> {
    let k = keep(names);
    let mut v: Vec<String> = names.iter().filter(|n| parse_name(n).is_some() && !k.contains(*n)).cloned().collect();
    v.sort();
    v
}

/// "YYYYMMDD-HHMMSS" in local time.
pub fn local_stamp(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let tm = crate::platform::local_time(secs).unwrap_or(crate::platform::LocalTime { year: 1900, month: 1, day: 0, hour: 0, min: 0, sec: 0, utc_offset_s: 0 });
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", tm.year, tm.month, tm.day, tm.hour, tm.min, tm.sec)
}

// ---------------------------------------------------------------- the remote target

/// `[user@]host:folder` (rsync over ssh) or an absolute local folder. Kept to
/// plain characters: it is handed to rsync and the far side's shell.
pub fn remote_problem(t: &str) -> Option<&'static str> {
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-/~+@".contains(c));
    if t.starts_with('/') {
        return (!ok(t) || t.contains("..")).then_some("Folder: letters, digits and . _ - / only");
    }
    match t.split_once(':') {
        Some((host, dir)) if ok(host) && !host.starts_with('-') && !host.contains('/') && ok(dir) && !dir.contains(':') => None,
        _ => Some("Use host:folder (an ssh host, e.g. nas:laptrace-backups) or an absolute folder"),
    }
}

pub fn remote_setting(db: &Path) -> Option<String> {
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    crate::store::setting(&c, REMOTE_KEY).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------- the run

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Remote {
    pub target: String,
    pub ok: bool,
    /// rsync's complaint when it failed.
    #[serde(default)]
    pub error: String,
}

/// backups/status.json: the last run.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Status {
    /// Unix ms when the run finished.
    pub at_ms: u64,
    /// The file written, empty when the run failed.
    pub file: String,
    pub bytes: u64,
    /// Why the run failed (no file written).
    #[serde(default)]
    pub error: String,
    pub removed: Vec<String>,
    /// None: no remote copy set.
    pub remote: Option<Remote>,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Copy `db` to `dir`/laptrace-<stamp>.db.gz through SQLite's online backup.
fn snapshot(db: &Path, dir: &Path, stamp: &str) -> Result<(String, u64), String> {
    if !db.exists() {
        return Err(format!("no database at {}", db.display()));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let name = format!("laptrace-{stamp}.db.gz");
    let (raw, part) = (dir.join(format!(".laptrace-{stamp}.db.part")), dir.join(format!(".{name}.part")));
    let res = (|| {
        let src = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| format!("open {}: {e}", db.display()))?;
        let _ = std::fs::remove_file(&raw);
        let mut dst = Connection::open(&raw).map_err(|e| format!("create {}: {e}", raw.display()))?;
        rusqlite::backup::Backup::new(&src, &mut dst)
            .and_then(|b| b.run_to_completion(1024, Duration::from_millis(5), None))
            .map_err(|e| format!("sqlite backup: {e}"))?;
        drop(src);
        let check: String = dst.query_row("PRAGMA quick_check", [], |r| r.get(0)).map_err(|e| format!("quick_check: {e}"))?;
        if check != "ok" {
            return Err(format!("the copy failed quick_check: {check}"));
        }
        // A single self-contained file (no -wal beside it once restored).
        dst.query_row("PRAGMA journal_mode=DELETE", [], |_| Ok(())).map_err(|e| format!("journal_mode: {e}"))?;
        drop(dst);
        let mut input = std::fs::File::open(&raw).map_err(|e| e.to_string())?;
        let out = std::fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
        let mut gz = flate2::write::GzEncoder::new(out, flate2::Compression::default());
        std::io::copy(&mut input, &mut gz).map_err(|e| format!("gzip: {e}"))?;
        let out = gz.finish().map_err(|e| format!("gzip: {e}"))?;
        out.sync_all().map_err(|e| format!("sync: {e}"))?;
        let bytes = out.metadata().map(|m| m.len()).unwrap_or(0);
        std::fs::rename(&part, dir.join(&name)).map_err(|e| format!("rename: {e}"))?;
        Ok((name, bytes))
    })();
    let _ = std::fs::remove_file(&raw);
    let _ = std::fs::remove_file(&part);
    res
}

fn backup_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| parse_name(n).is_some()).collect())
        .unwrap_or_default()
}

/// Mirror the kept `.db.gz` backups to `target`. rsync only deletes files on
/// the far side that match the include pattern (excluded files are protected).
fn push(dir: &Path, target: &str) -> Result<(), String> {
    if let Some(p) = remote_problem(target) {
        return Err(p.into());
    }
    if target.starts_with('/') {
        std::fs::create_dir_all(target).map_err(|e| format!("{target}: {e}"))?;
    }
    let out = Command::new("rsync")
        .args(["-a", "--timeout=120", "--delete", "--include=laptrace-*.db.gz", "--exclude=*", "-e", SSH])
        .arg(format!("{}/", dir.display()))
        .arg(format!("{}/", target.trim_end_matches('/')))
        .output()
        .map_err(|e| format!("rsync: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(rsync_error(&String::from_utf8_lossy(&out.stderr)))
}

/// The line of rsync's stderr that says why: ssh's own complaint ("Could not
/// resolve hostname", "Permission denied") before rsync's generic summary.
pub fn rsync_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let line = lines.iter().find(|l| !l.starts_with("rsync")).or(lines.last()).copied().unwrap_or("rsync failed");
    line.chars().take(300).collect()
}

/// One backup: snapshot, prune, push, status.json. `remote` None = local only.
pub fn run(db: &Path, dir: &Path, remote: Option<&str>, now: SystemTime) -> Status {
    let mut st = Status::default();
    match snapshot(db, dir, &local_stamp(now)) {
        Ok((file, bytes)) => {
            st.file = file;
            st.bytes = bytes;
            for n in prune_list(&backup_names(dir)) {
                if std::fs::remove_file(dir.join(&n)).is_ok() {
                    st.removed.push(n);
                }
            }
            st.remote = remote.map(|t| match push(dir, t) {
                Ok(()) => Remote { target: t.into(), ok: true, error: String::new() },
                Err(e) => Remote { target: t.into(), ok: false, error: e },
            });
        }
        Err(e) => st.error = e,
    }
    st.at_ms = now_ms();
    if let Ok(j) = serde_json::to_vec_pretty(&st) {
        let tmp = dir.join(".status.json.part");
        if std::fs::write(&tmp, j).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join(STATUS));
        }
    }
    st
}

pub fn read_status(dir: &Path) -> Option<Status> {
    serde_json::from_slice(&std::fs::read(dir.join(STATUS)).ok()?).ok()
}

// ---------------------------------------------------------------- restore

/// Unpack `src` (`.db.gz` or `.db`) into the NEW file `dest` and check it.
/// Answers the number of laps in it.
pub fn restore(src: &Path, dest: &Path) -> Result<i64, String> {
    for p in [dest.to_path_buf(), PathBuf::from(format!("{}-wal", dest.display())), PathBuf::from(format!("{}-journal", dest.display()))] {
        if p.exists() {
            return Err(format!("{} already exists: restore writes a new file only (move the old one aside first)", p.display()));
        }
    }
    let mut input = std::fs::File::open(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let res = (|| {
        let mut out = std::fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
        let mut head = [0u8; 2];
        let n = input.read(&mut head).map_err(|e| e.to_string())?;
        let rest: Box<dyn Read> = Box::new(std::io::Cursor::new(head[..n].to_vec()).chain(input));
        if head == [0x1f, 0x8b] {
            std::io::copy(&mut flate2::read::GzDecoder::new(rest), &mut out).map_err(|e| format!("gunzip: {e}"))?;
        } else {
            std::io::copy(&mut { rest }, &mut out).map_err(|e| e.to_string())?;
        }
        out.flush().and_then(|_| out.sync_all()).map_err(|e| e.to_string())?;
        drop(out);
        let c = Connection::open_with_flags(&part, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| format!("open: {e}"))?;
        let check: String = c.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(|e| format!("not a laptrace database: {e}"))?;
        if check != "ok" {
            return Err(format!("integrity_check: {check}"));
        }
        let laps: i64 = c.query_row("SELECT count(*) FROM laps", [], |r| r.get(0)).map_err(|e| format!("not a laptrace database: {e}"))?;
        drop(c);
        if dest.exists() {
            return Err(format!("{} appeared meanwhile; not overwritten", dest.display()));
        }
        std::fs::rename(&part, dest).map_err(|e| format!("rename: {e}"))?;
        Ok(laps)
    })();
    let _ = std::fs::remove_file(&part);
    res
}

// ---------------------------------------------------------------- command line

const USAGE: &str = "laptrace-server backup [--db PATH] [--dir FOLDER] [--remote host:folder|none]
laptrace-server restore BACKUP NEW.db";

fn flag(args: &[String], f: &str) -> Option<String> {
    args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned()
}

/// `backup` / `restore` subcommands; None when `args` is the server's.
pub fn cli(args: &[String], default_db: PathBuf) -> Option<i32> {
    match args.get(1).map(String::as_str) {
        Some("backup") => {
            let db = flag(args, "--db").map(PathBuf::from).unwrap_or(default_db);
            let dir = flag(args, "--dir").map(PathBuf::from).unwrap_or_else(|| crate::health::backups_dir(&db));
            let remote = match flag(args, "--remote").as_deref() {
                Some("none") => None,
                Some(t) => Some(t.to_string()),
                None => remote_setting(&db),
            };
            let st = run(&db, &dir, remote.as_deref(), SystemTime::now());
            if !st.error.is_empty() {
                eprintln!("backup failed: {}", st.error);
                return Some(1);
            }
            println!("backed up {} ({}) to {}", st.file, crate::health::bytes(st.bytes), dir.display());
            for r in &st.removed {
                println!("removed old {r}");
            }
            match &st.remote {
                None => println!("no remote copy set (Health page, or --remote host:folder)"),
                Some(r) if r.ok => println!("copied to {}", r.target),
                Some(r) => {
                    eprintln!("remote copy to {} failed: {}", r.target, r.error);
                    return Some(2);
                }
            }
            Some(0)
        }
        Some("restore") => match (args.get(2), args.get(3)) {
            (Some(src), Some(dest)) if !src.starts_with('-') && !dest.starts_with('-') => match restore(Path::new(src), Path::new(dest)) {
                Ok(laps) => {
                    println!("restored {src} to {dest}: {laps} laps, integrity ok");
                    Some(0)
                }
                Err(e) => {
                    eprintln!("restore failed: {e}");
                    Some(1)
                }
            },
            _ => {
                eprintln!("usage:\n{USAGE}");
                Some(2)
            }
        },
        _ => None,
    }
}

// ---------------------------------------------------------------- health

/// The newest backup's name, age and size.
pub fn newest(dir: &Path) -> Option<(String, Duration, u64)> {
    let now = SystemTime::now();
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            parse_name(&name)?;
            let m = e.metadata().ok()?;
            let age = now.duration_since(m.modified().ok()?).unwrap_or_default();
            Some((name, age, m.len()))
        })
        .min_by_key(|(_, age, _)| *age)
}

/// The Health card: last backup time and size, and the remote copy.
/// `remote`: the target set now; `status`: the last run.
pub fn health_check(dir: &Path, newest: Option<(String, Duration, u64)>, remote: Option<&str>, status: Option<&Status>) -> Check {
    let c = |s, d: String| Check::new("backup", "Backups", s, d);
    let run = "systemctl --user enable --now laptrace-backup.timer && systemctl --user start laptrace-backup.service";
    let Some((name, age, size)) = newest else {
        let why = status.filter(|s| !s.error.is_empty()).map(|s| format!(": {}", s.error)).unwrap_or_default();
        return c(Level::Down, format!("No backup in {}{why}", dir.display())).fix(run);
    };
    let d = format!("{name} · {} · {}", crate::health::ago(age.as_secs_f64()), crate::health::bytes(size));
    if age.as_secs_f64() / 3600.0 > LATE_H {
        let why = status.filter(|s| !s.error.is_empty()).map(|s| format!(" (last run: {})", s.error)).unwrap_or_default();
        return c(Level::Warn, format!("Last backup is late: {d}{why}")).fix(run);
    }
    let Some(target) = remote else {
        return c(Level::Warn, format!("{d} · local only: no remote copy set (below)"));
    };
    match status.and_then(|s| s.remote.as_ref()).filter(|r| r.target == target) {
        Some(r) if r.ok => c(Level::Ok, format!("{d} · copied to {target}")),
        Some(r) => {
            let host = target.split_once(':').map(|(h, _)| h).filter(|_| !target.starts_with('/'));
            let ch = c(Level::Warn, format!("{d} · copy to {target} failed: {}", r.error));
            match host {
                Some(h) => ch.fix(format!("ssh -o BatchMode=yes {h} true")),
                None => ch,
            }
        }
        None => c(Level::Warn, format!("{d} · not copied to {target} yet (next run, or Back up now)")),
    }
}

// ---------------------------------------------------------------- http

#[derive(Serialize)]
pub struct Info {
    remote: String,
    dir: String,
    status: Option<Status>,
    running: bool,
}

#[derive(Deserialize)]
pub struct RemoteBody {
    remote: String,
}

static RUNNING: AtomicBool = AtomicBool::new(false);

fn info(db: &Path) -> Info {
    let dir = crate::health::backups_dir(db);
    Info { remote: remote_setting(db).unwrap_or_default(), dir: dir.display().to_string(), status: read_status(&dir), running: RUNNING.load(Ordering::SeqCst) }
}

/// GET /api/backup: the remote target and the last run.
pub async fn get_http(State(app): State<crate::Shared>) -> Json<Info> {
    let db = app.db_path.clone();
    Json(tokio::task::spawn_blocking(move || info(&db)).await.unwrap_or_else(|_| Info { remote: String::new(), dir: String::new(), status: None, running: false }))
}

/// PUT /api/backup {remote}: set the remote target ("" = local only).
pub async fn put_http(State(app): State<crate::Shared>, Json(b): Json<RemoteBody>) -> Result<Json<Info>, (StatusCode, String)> {
    let t = b.remote.trim().to_string();
    if !t.is_empty() {
        if let Some(p) = remote_problem(&t) {
            return Err((StatusCode::BAD_REQUEST, p.into()));
        }
    }
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let c = crate::store::open(&db).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        crate::store::set_setting(&c, REMOTE_KEY, &t).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(info(&db)))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// POST /api/backup/run: back up now (same as the nightly run).
pub async fn run_http(State(app): State<crate::Shared>) -> Result<Json<Status>, (StatusCode, String)> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err((StatusCode::CONFLICT, "A backup is already running".into()));
    }
    let db = app.db_path.clone();
    let r = tokio::task::spawn_blocking(move || {
        let dir = crate::health::backups_dir(&db);
        run(&db, &dir, remote_setting(&db).as_deref(), SystemTime::now())
    })
    .await;
    RUNNING.store(false, Ordering::SeqCst);
    r.map(Json).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Inverse of days_from_civil (Hinnant).
    fn civil_from_days(z: i64) -> (i64, i64, i64) {
        let z = z + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + era * 400 + i64::from(m <= 2), m, d)
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("laptrace-backup-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_and_dates() {
        assert_eq!(parse_name("laptrace-20261202-043038.db.gz"), Some(("20261202-043038".into(), days_from_civil(2026, 12, 2))));
        assert!(parse_name("laptrace-20261202-043038.db").is_some());
        for bad in ["laptrace.db", "laptrace-20261202.db", "laptrace-2026120x-043038.db", "status.json", ".laptrace-20261202-043038.db.part", "laptrace-20261302-043038.db"] {
            assert_eq!(parse_name(bad), None, "{bad}");
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
        assert_eq!(civil_from_days(days_from_civil(2026, 2, 28) + 1), (2026, 3, 1));
        // 2026-11-30 is a Monday, 2026-11-29 a Sunday.
        assert_eq!(week(days_from_civil(2026, 11, 30)), week(days_from_civil(2026, 12, 6)));
        assert_ne!(week(days_from_civil(2026, 11, 29)), week(days_from_civil(2026, 11, 30)));
        assert_eq!(local_stamp(UNIX_EPOCH + Duration::from_secs(86400 * 365)).len(), 15);
    }

    #[test]
    fn keeps_14_daily_and_8_weekly() {
        // One backup a night for 120 nights ending 2026-12-02, plus a second one on the last day.
        let end = days_from_civil(2026, 12, 2);
        let mut v = Vec::new();
        for i in 0..120 {
            let (y, m, d) = civil_from_days(end - i);
            v.push(format!("laptrace-{y:04}{m:02}{d:02}-043000.db{}", if i % 2 == 0 { ".gz" } else { "" }));
        }
        v.push("laptrace-20261202-210000.db.gz".into());
        v.push("notes.txt".into());
        let k = keep(&v);
        // 14 days (the last day's later backup wins) + older Mondays..Sundays newest: weeks beyond the daily window
        assert!(k.contains("laptrace-20261202-210000.db.gz"));
        assert!(!k.contains("laptrace-20261202-043000.db.gz"));
        assert!(k.contains("laptrace-20261119-043000.db.gz") || k.contains("laptrace-20261119-043000.db"));
        assert!(!k.iter().any(|n| n.starts_with("laptrace-20261118")), "day 15 is not a week's newest");
        let weeks: BTreeSet<i64> = k.iter().map(|n| week(parse_name(n).unwrap().1)).collect();
        assert_eq!(weeks.len(), 8);
        let days: BTreeSet<i64> = k.iter().map(|n| parse_name(n).unwrap().1).collect();
        assert_eq!(k.len(), days.len(), "one per day");
        // 14 daily (covering 3 weeks) + the newest of the 5 older weeks = 19
        assert_eq!(k.len(), 19);
        let gone = prune_list(&v);
        assert_eq!(gone.len() + k.len(), v.len() - 1);
        assert!(!gone.contains(&"notes.txt".to_string()));
        // Fewer than 14: everything is kept.
        let few = names(&["laptrace-20261201-043000.db", "laptrace-20261202-043000.db.gz"]);
        assert!(prune_list(&few).is_empty());
    }

    #[test]
    fn remote_targets() {
        for ok in ["nas:laptrace-backups", "user@nas.local:Backups/laptrace", "nas:~/laptrace", "/mnt/nas/laptrace"] {
            assert_eq!(remote_problem(ok), None, "{ok}");
        }
        let e = "ssh: Could not resolve hostname nosuch.invalid: Name or service not known\r\nrsync: connection unexpectedly closed (0 bytes received so far) [sender]\nrsync error: unexplained error (code 255) at io.c(232) [sender=3.4.1]\n";
        assert_eq!(rsync_error(e), "ssh: Could not resolve hostname nosuch.invalid: Name or service not known");
        assert_eq!(rsync_error("rsync error: x\n"), "rsync error: x");
        assert_eq!(rsync_error(""), "rsync failed");
        for bad in ["nas", "-oProxyCommand=x:y", "nas:a b", "nas:$(rm)", "nas:a;b", "/mnt/../etc", "a:b:c", "relative/dir", "nas:"] {
            assert!(remote_problem(bad).is_some(), "{bad}");
        }
    }

    fn fake_db(path: &Path, laps: i64) {
        let c = crate::store::open(path).unwrap();
        c.execute_batch("CREATE TABLE IF NOT EXISTS pad (x BLOB)").unwrap();
        for i in 0..laps {
            c.execute("INSERT INTO pad (x) VALUES (?1)", [vec![(i % 251) as u8; 4096]]).unwrap();
            c.execute(
                "INSERT INTO laps (game, track, car, lap_number, lap_ms, sector_ms, valid, kind, sample_count, samples, recorded_at) VALUES ('ac','t','c',?1,?2,'[]',1,'timed',0,x'00',?2)",
                [i, 90_000 + i],
            )
            .unwrap();
        }
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: pushes with rsync (#256)")]
    fn backup_rotate_push_restore() {
        let root = scratch("run");
        let db = root.join("laptrace.db");
        fake_db(&db, 50);
        let live = crate::store::open(&db).unwrap();
        let laps: i64 = live.query_row("SELECT count(*) FROM laps", [], |r| r.get(0)).unwrap();
        // The server keeps writing (WAL open) while the backup runs.
        live.execute("INSERT INTO pad (x) VALUES (x'01')", []).unwrap();
        let dir = root.join("backups");
        std::fs::create_dir_all(&dir).unwrap();
        // Old nightly backups (uncompressed, from the old script) and something that is not ours.
        for d in 1..=40 {
            let n = format!("laptrace-2026{:02}{:02}-043000.db", 9 + (d - 1) / 28, 1 + (d - 1) % 28);
            std::fs::write(dir.join(n), b"old").unwrap();
        }
        std::fs::write(dir.join("keep-me.txt"), b"x").unwrap();
        let far = root.join("far");
        std::fs::create_dir_all(&far).unwrap();
        std::fs::write(far.join("laptrace-20200101-000000.db.gz"), b"stale").unwrap();
        std::fs::write(far.join("other.txt"), b"not ours").unwrap();

        let st = run(&db, &dir, Some(far.to_str().unwrap()), SystemTime::now());
        assert_eq!(st.error, "", "{st:?}");
        assert!(st.file.ends_with(".db.gz") && st.bytes > 0);
        assert!(dir.join(&st.file).exists());
        assert!(dir.join("keep-me.txt").exists());
        assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".part")));
        let left = backup_names(&dir);
        assert_eq!(left.len(), keep(&left).len());
        assert!(!st.removed.is_empty());
        assert_eq!(read_status(&dir), Some(st.clone()));
        // Mirrored: our new file arrives, the far side's stale backup goes, its other files stay.
        assert_eq!(st.remote, Some(Remote { target: far.display().to_string(), ok: true, error: String::new() }));
        assert!(far.join(&st.file).exists());
        assert!(!far.join("laptrace-20200101-000000.db.gz").exists());
        assert!(far.join("other.txt").exists());

        // Restore into a scratch file.
        let dest = root.join("restored.db");
        assert_eq!(restore(&dir.join(&st.file), &dest), Ok(laps));
        let r = Connection::open(&dest).unwrap();
        let pad: i64 = r.query_row("SELECT count(*) FROM pad", [], |x| x.get(0)).unwrap();
        assert_eq!(pad, 51, "the row written while WAL was open is in the copy");
        drop(r);
        // Never over an existing file, nor over a stale -wal.
        assert!(restore(&dir.join(&st.file), &dest).unwrap_err().contains("already exists"));
        assert!(restore(&dir.join(&st.file), &db).is_err());
        std::fs::write(root.join("x.db-wal"), b"").unwrap();
        assert!(restore(&dir.join(&st.file), &root.join("x.db")).is_err());
        // Not a database.
        assert!(restore(&dir.join("keep-me.txt"), &root.join("y.db")).is_err());
        assert!(!root.join("y.db").exists() && !root.join("y.db.part").exists());

        // A failing remote is reported, the local backup still made.
        let st2 = run(&db, &dir, Some("nosuchhost.invalid:x"), SystemTime::now() + Duration::from_secs(1));
        assert_eq!(st2.error, "");
        let rem = st2.remote.unwrap();
        assert!(!rem.ok && !rem.error.is_empty());
        // No database: an error, no file.
        let st3 = run(&root.join("missing.db"), &dir, None, SystemTime::now());
        assert!(st3.error.contains("no database"));
        assert!(st3.file.is_empty());
        drop(live);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn health_card() {
        let dir = Path::new("/home/user/.local/share/laptrace/backups");
        let n = || Some(("laptrace-20261130-043312.db.gz".to_string(), Duration::from_secs(11 * 3600), 17 << 20));
        let ok = Status { remote: Some(Remote { target: "nas:lt".into(), ok: true, error: String::new() }), ..Status::default() };
        let c = health_check(dir, n(), Some("nas:lt"), Some(&ok));
        assert_eq!((c.state, c.detail.as_str()), (Level::Ok, "laptrace-20261130-043312.db.gz · 11 h ago · 17 MB · copied to nas:lt"));
        let c = health_check(dir, n(), None, Some(&ok));
        assert_eq!(c.state, Level::Warn);
        assert!(c.detail.ends_with("local only: no remote copy set (below)"));
        let bad = Status { remote: Some(Remote { target: "nas:lt".into(), ok: false, error: "Permission denied".into() }), ..Status::default() };
        let c = health_check(dir, n(), Some("nas:lt"), Some(&bad));
        assert_eq!(c.state, Level::Warn);
        assert_eq!(c.fix.as_deref(), Some("ssh -o BatchMode=yes nas true"));
        // Target changed since the last run.
        assert!(health_check(dir, n(), Some("nas:x"), Some(&ok)).detail.contains("not copied to nas:x yet"));
        // Late: over 48 h.
        let late = Some(("x.db.gz".to_string(), Duration::from_secs(49 * 3600), 1));
        assert_eq!(health_check(dir, late, Some("nas:lt"), Some(&ok)).state, Level::Warn);
        assert_eq!(health_check(dir, Some(("x".into(), Duration::from_secs(47 * 3600), 1)), Some("nas:lt"), Some(&ok)).state, Level::Ok);
        assert_eq!(health_check(dir, None, None, None).state, Level::Down);
    }
}
