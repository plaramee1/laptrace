//! Is Steam stuck waiting for a click before it starts a game? (#357)
//!
//! A `steam -applaunch` goes through tasks Steam logs in `logs/console_log.txt`
//! under the Steam folder:
//!
//! ```text
//! [..] GameAction [AppID 244210, ActionID 8] : LaunchApp changed task to CreatingProcess with ""
//! [..] GameAction [AppID 244210, ActionID 8] : LaunchApp waiting for user response to CreatingProcess ""
//! ```
//!
//! Usually the "waiting" line is followed straight away by "continues with user
//! response"; when it is not, a dialog is up on the game PC and every later
//! `-applaunch` is ignored until somebody answers it. The night loop asks this
//! when AC did not reach the track in time, and stops the night with the
//! reason instead of burning its remaining restarts.
//!
//! [`pending`] is a pure parser over the log text; [`stall`] reads the tail of
//! the log in the Steam folders laptrace already knows (platform::steam_roots).

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// How much of the end of the log to read.
const TAIL_BYTES: u64 = 512 * 1024;

/// The task Steam is waiting on a person for (e.g. "CreatingProcess"), if the
/// newest launch step for `app` is such a wait.
pub fn pending(log: &str, app: &str) -> Option<String> {
    let action = format!("[AppID {app},");
    let added = format!("Game process added : AppID {app} ");
    let mut waiting = None;
    for line in log.lines() {
        if line.contains(&added) {
            waiting = None; // the game started: any wait before it was answered
            continue;
        }
        if !line.contains("GameAction") || !line.contains(&action) {
            continue;
        }
        const W: &str = "waiting for user response to ";
        waiting = line.find(W).map(|i| {
            let rest = &line[i + W.len()..];
            rest.split(|c: char| c.is_whitespace() || c == '"').next().unwrap_or("").to_string()
        });
    }
    waiting.filter(|t| !t.is_empty())
}

/// What to tell the user about a wait on `task`.
pub fn message(task: &str) -> String {
    format!("Steam is waiting for a click ({task}) — open Steam on the game PC")
}

/// Steam's console log in the first Steam folder that has one.
pub fn log_path() -> Option<PathBuf> {
    crate::platform::steam_roots().into_iter().map(|r| r.join("logs").join("console_log.txt")).find(|p| p.is_file())
}

/// The end of a file, from the first whole line.
fn tail(path: &Path, bytes: u64) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let from = len.saturating_sub(bytes);
    f.seek(SeekFrom::Start(from))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Ok(if from > 0 { text.split_once('\n').map_or(String::new(), |(_, rest)| rest.to_string()) } else { text })
}

/// Is Steam waiting for a click before it starts `app`? The reason to show, or None.
pub fn stall(app: &str) -> Option<String> {
    let text = tail(&log_path()?, TAIL_BYTES).ok()?;
    pending(&text, app).map(|t| message(&t))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AC: &str = "244210";

    /// From the game PC's console_log.txt on 2026-12-06 (paths shortened).
    const STUCK: &str = r#"[2026-12-06 11:34:08] GameAction [AppID 244210, ActionID 7] : LaunchApp changed task to CreatingProcess with ""
[2026-12-06 11:34:08] GameAction [AppID 244210, ActionID 7] : LaunchApp waiting for user response to CreatingProcess ""
[2026-12-06 11:34:08] GameAction [AppID 244210, ActionID 7] : LaunchApp continues with user response "CreatingProcess"
[2026-12-06 11:34:08] Game process added : AppID 244210 "/steam/steamrt64/steam-launch-wrapper -- /steam/steamrt64/reaper SteamLaunch AppId=244210 -- proton waitforexitandrun 'AssettoCorsa.exe'", ProcID 3430027, IP 0.0.0.0:0
[2026-12-06 11:34:54] Game process removed: AppID 244210 "/steam/steamrt64/steam-launch-wrapper -- proton waitforexitandrun 'AssettoCorsa.exe'", ProcID 3430328
[2026-12-06 11:35:45] ExecCommandLine: "'~/.steam/root/ubuntu12_32/steam' '-applaunch' '244210' 'acmanager://race/config?configFile=C:/users/steamuser/Documents/Assetto+Corsa/cfg/race.ini'"
[2026-12-06 11:35:45] GameAction [AppID 244210, ActionID 8] : LaunchApp changed task to CheckShaderDepotManifest with ""
[2026-12-06 11:35:50] GameAction [AppID 244210, ActionID 8] : LaunchApp waiting for user response to ShowInterstitials ""
[2026-12-06 11:35:50] GameAction [AppID 244210, ActionID 8] : LaunchApp continues with user response "ShowInterstitials"
[2026-12-06 11:35:51] GameAction [AppID 244210, ActionID 8] : LaunchApp changed task to ProcessingShaderCache with ""
[2026-12-06 11:35:51] GameAction [AppID 244210, ActionID 8] : LaunchApp waiting for user response to ProcessingShaderCache ""
[2026-12-06 11:36:52] GameAction [AppID 244210, ActionID 8] : LaunchApp changed task to SiteLicenseSeatCheckout with ""
[2026-12-06 11:36:52] GameAction [AppID 244210, ActionID 8] : LaunchApp changed task to DelayLaunch with ""
[2026-12-06 11:36:52] GameAction [AppID 244210, ActionID 8] : LaunchApp changed task to CreatingProcess with ""
[2026-12-06 11:36:52] GameAction [AppID 244210, ActionID 8] : LaunchApp waiting for user response to CreatingProcess ""
[2026-12-06 11:39:16] ExecCommandLine: "'~/.steam/root/ubuntu12_32/steam' '-applaunch' '244210' 'acmanager://race/config?configFile=C:/users/steamuser/Documents/Assetto+Corsa/cfg/race.ini'"
[2026-12-06 11:42:47] ExecCommandLine: "'~/.steam/root/ubuntu12_32/steam' '-applaunch' '244210' 'acmanager://race/config?configFile=C:/users/steamuser/Documents/Assetto+Corsa/cfg/race.ini'"
"#;

    #[test]
    fn the_stuck_launch_of_2026_12_06() {
        assert_eq!(pending(STUCK, AC).as_deref(), Some("CreatingProcess"));
        assert_eq!(message("CreatingProcess"), "Steam is waiting for a click (CreatingProcess) — open Steam on the game PC");
        // Another game's id: nothing.
        assert_eq!(pending(STUCK, "3058630"), None);
    }

    #[test]
    fn waits_answered_at_once_or_a_started_game_are_fine() {
        // Cut before the hang: every wait so far was answered, the game started.
        let started: String = STUCK.lines().take(5).map(|l| format!("{l}\n")).collect();
        assert_eq!(pending(&started, AC), None);
        // The shader cache wait that went on by itself a minute later.
        let shader: String = STUCK.lines().take(12).map(|l| format!("{l}\n")).collect();
        assert_eq!(pending(&shader, AC), None);
        // While it lasts, the shader cache wait is a wait too.
        let in_shader: String = STUCK.lines().take(11).map(|l| format!("{l}\n")).collect();
        assert_eq!(pending(&in_shader, AC).as_deref(), Some("ProcessingShaderCache"));
        assert_eq!(pending("", AC), None);
    }

    #[test]
    fn a_wait_then_the_game_starts_is_cleared() {
        let text = format!("{STUCK}[2026-12-06 11:50:00] GameAction [AppID 244210, ActionID 8] : LaunchApp continues with user response \"CreatingProcess\"\n");
        assert_eq!(pending(&text, AC), None);
        let text = format!("{STUCK}[2026-12-06 11:50:00] Game process added : AppID 244210 \"wrapper\", ProcID 1, IP 0.0.0.0:0\n");
        assert_eq!(pending(&text, AC), None);
    }

    #[test]
    fn tail_starts_on_a_whole_line() {
        let dir = std::env::temp_dir().join(format!("laptrace-steamlog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("console_log.txt");
        std::fs::write(&p, STUCK).unwrap();
        let t = tail(&p, 700).unwrap();
        assert!(t.len() < STUCK.len());
        assert!(t.starts_with("[2026-12-06 "), "{t}");
        assert_eq!(pending(&t, AC).as_deref(), Some("CreatingProcess"));
        assert_eq!(tail(&p, 1 << 20).unwrap(), STUCK);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
