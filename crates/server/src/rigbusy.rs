//! "A game is running" — the one flag every heavy job on the game PC respects (#202).
//!
//! On 2026-12-02 the PC hard-froze 4 times with AC EVO running beside GPU
//! training and cargo builds, so deploys, training and builds wait for the
//! game to close. And an ssh'd `pgrep -f 'AssettoCorsaEVO.exe|…'` matched its
//! own shell's command line and reported a game when none ran.
//!
//! So the game is found from each process's *name*, never its arguments:
//! `/proc/<pid>/comm` (the kernel's 15-character name; Wine sets it to the
//! .exe name) and the file name of argv[0] (Wine shows the Windows path
//! there). A shell or pgrep whose arguments mention the game is named `bash`
//! or `pgrep`, so it cannot match.
//!
//! GET /api/rig/busy → `{busy, game, name, pid, since, in_session}`.
//! ml/rigbusy.sh does the same scan in bash for deploy.sh and the training
//! scripts (they must work with the server stopped), and
//! ml/laptrace_ml/rigbusy.py for realtrain.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use std::path::Path;
use std::time::Duration;

/// Packets newer than this mean a session is on (car on track, not in menus).
const SESSION_FRESH: Duration = Duration::from_secs(3);

/// A game process on the game PC.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GameProc {
    /// "ac", "acc", "evo", "rally".
    pub game: &'static str,
    pub pid: u32,
    /// Unix time the process started, when /proc tells.
    pub since: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Busy {
    pub busy: bool,
    pub game: Option<&'static str>,
    /// The game's name for people ("AC EVO").
    pub name: Option<&'static str>,
    pub pid: Option<u32>,
    pub since: Option<f64>,
    /// Telemetry is arriving: driving, not in the menus.
    pub in_session: bool,
}

/// The game a process name stands for: the comm name (maybe cut to 15
/// characters) or argv[0], with any Windows or Unix folder stripped.
pub fn game_of_name(name: &str) -> Option<&'static str> {
    let n = name.trim().rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
    if n.is_empty() {
        return None;
    }
    // comm keeps 15 characters: "AssettoCorsaEVO.exe" → "AssettoCorsaEVO".
    let cut = |full: &str| n == full || (n.len() == 15 && full.starts_with(&n));
    if cut("assettocorsaevo.exe") {
        Some("evo")
    } else if cut("ac2-win64-shipping.exe") {
        Some("acc")
    } else if n == "acs.exe" || n == "acs_x86.exe" {
        Some("ac")
    } else if n == "acr.exe" {
        Some("rally")
    } else {
        None
    }
}

pub fn label(game: &str) -> &'static str {
    match game {
        "ac" => "AC",
        "acc" => "ACC",
        "evo" => "AC EVO",
        "rally" => "AC Rally",
        _ => "a game",
    }
}

/// Start time from /proc/<pid>/stat (field 22, clock ticks after boot).
pub fn start_ticks(stat: &str) -> Option<u64> {
    // The name (field 2) may hold spaces and parentheses: split after the last ')'.
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// Boot time (unix s) from /proc/stat's btime line.
pub fn boot_time(proc_stat: &str) -> Option<u64> {
    proc_stat.lines().find_map(|l| l.strip_prefix("btime ")?.trim().parse().ok())
}

fn clk_tck() -> f64 {
    crate::platform::clock_ticks()
}

/// Every game process under `proc_root` (normally /proc). EVO, ACC or AC
/// Rally win over AC: Content Manager's acs.exe may linger beside them.
pub fn scan(proc_root: &Path) -> Option<GameProc> {
    let btime = std::fs::read_to_string(proc_root.join("stat")).ok().and_then(|s| boot_time(&s));
    let tck = clk_tck();
    let mut found: Option<GameProc> = None;
    for e in std::fs::read_dir(proc_root).ok()?.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        let dir = e.path();
        let comm = std::fs::read_to_string(dir.join("comm")).unwrap_or_default();
        let game = game_of_name(&comm).or_else(|| {
            let cmd = std::fs::read(dir.join("cmdline")).ok()?;
            let arg0 = cmd.split(|&b| b == 0).next().unwrap_or_default();
            game_of_name(&String::from_utf8_lossy(arg0))
        });
        let Some(game) = game else { continue };
        if found.as_ref().is_some_and(|f| f.game != "ac") {
            continue;
        }
        let since = std::fs::read_to_string(dir.join("stat"))
            .ok()
            .and_then(|s| start_ticks(&s))
            .zip(btime)
            .map(|(t, b)| b as f64 + t as f64 / tck);
        found = Some(GameProc { game, pid, since });
    }
    found
}

pub fn running() -> Option<GameProc> {
    if cfg!(windows) { pick(&crate::platform::processes()) } else { scan(Path::new("/proc")) }
}

/// The same choice as `scan`, from the platform's process list (Windows).
pub fn pick(procs: &[crate::platform::Proc]) -> Option<GameProc> {
    let mut found: Option<GameProc> = None;
    for p in procs {
        let Some(game) = game_of_name(&p.name).or_else(|| game_of_name(p.arg0())) else { continue };
        if found.as_ref().is_some_and(|f| f.game != "ac") {
            continue;
        }
        found = Some(GameProc { game, pid: p.pid, since: p.since });
    }
    found
}

pub fn busy(game: Option<GameProc>, packet_age: Option<Duration>) -> Busy {
    let in_session = game.is_some() && packet_age.is_some_and(|a| a < SESSION_FRESH);
    Busy {
        busy: game.is_some(),
        game: game.as_ref().map(|g| g.game),
        name: game.as_ref().map(|g| label(g.game)),
        pid: game.as_ref().map(|g| g.pid),
        since: game.and_then(|g| g.since),
        in_session,
    }
}

async fn busy_http(State(app): State<crate::Shared>) -> Json<Busy> {
    let age = app.live.lock().unwrap().last_rx.map(|t| t.elapsed());
    let game = tokio::task::spawn_blocking(running).await.ok().flatten();
    Json(busy(game, age))
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/rig/busy", get(busy_http))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_comm_and_wine_paths() {
        assert_eq!(game_of_name("AssettoCorsaEVO\n"), Some("evo")); // comm, cut to 15
        assert_eq!(game_of_name("Z:\\games\\SteamLibrary\\steamapps\\common\\Assetto Corsa EVO\\AssettoCorsaEVO.exe"), Some("evo"));
        assert_eq!(game_of_name("AC2-Win64-Shipp"), Some("acc"));
        assert_eq!(game_of_name("C:\\x\\acs.exe"), Some("ac"));
        assert_eq!(game_of_name("acs_x86.exe"), Some("ac"));
        assert_eq!(game_of_name("acr.exe"), Some("rally"));
    }

    #[test]
    fn a_shell_naming_the_game_is_not_the_game() {
        // What pgrep -f matched on 2026-12-02: the ssh'd shell's own command line.
        for n in ["bash", "pgrep", "sh", "ssh", "laptrace-bridge.exe", "AssettoCorsaEVO.exe.log", "acs.exe.bak", "AssettoCorsa", ""] {
            assert_eq!(game_of_name(n), None, "{n}");
        }
    }

    #[test]
    fn stat_fields() {
        // The name may hold spaces and ')'.
        let stat = "4242 (Assetto) Corsa) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654 20 21";
        assert_eq!(start_ticks(stat), Some(987654));
        assert_eq!(boot_time("cpu 1 2 3\nbtime 1764700000\nprocesses 9\n"), Some(1764700000));
    }

    fn fake_proc(root: &Path, pid: u32, comm: &str, cmdline: &[u8]) {
        let d = root.join(pid.to_string());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
        std::fs::write(d.join("cmdline"), cmdline).unwrap();
        std::fs::write(d.join("stat"), format!("{pid} ({comm}) S 1 1 1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 {} 0 0", 1000 * 100)).unwrap();
    }

    #[test]
    fn scan_finds_the_game_not_the_shell() {
        let root = std::env::temp_dir().join(format!("laptrace-rigbusy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("stat"), "cpu 0\nbtime 1700000000\n").unwrap();
        std::fs::write(root.join("self"), "").unwrap(); // not a pid: skipped
        fake_proc(&root, 10, "bash", b"bash\0-c\0pgrep -f 'AssettoCorsaEVO.exe|acs.exe'\0");
        assert_eq!(scan(&root), None);
        fake_proc(&root, 11, "acs.exe", b"C:\\ac\\acs.exe\0");
        assert_eq!(scan(&root).map(|g| g.game), Some("ac"));
        // EVO's comm is cut short; argv[0] is the Windows path.
        fake_proc(&root, 12, "AssettoCorsaEVO", b"Z:\\EVO\\AssettoCorsaEVO.exe\0");
        let g = scan(&root).unwrap();
        assert_eq!((g.game, g.pid), ("evo", 12));
        let since = g.since.unwrap();
        assert!((since - (1700000000.0 + 100_000.0 / clk_tck())).abs() < 1e-6, "{since}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn busy_and_in_session() {
        let g = GameProc { game: "evo", pid: 7, since: Some(1.0) };
        let b = busy(Some(g.clone()), Some(Duration::from_millis(100)));
        assert!(b.busy && b.in_session);
        assert_eq!((b.game, b.name), (Some("evo"), Some("AC EVO")));
        assert!(!busy(Some(g), Some(Duration::from_secs(30))).in_session); // in the menus
        let free = busy(None, Some(Duration::from_millis(100)));
        assert!(!free.busy && !free.in_session && free.game.is_none());
    }
}
