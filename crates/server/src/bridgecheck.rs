//! Is the bridge wired into ACC and AC Rally? (crew task bridgeall)
//!
//! On 2026-12-04 ACC showed no telemetry: its Steam launch options had no
//! `PROTON_REMOTE_DEBUG_CMD` and the bridge was not in the game's prefix.
//! This module reads Steam's `userdata/*/config/localconfig.vdf` READ-ONLY
//! (as the EVO launcher does, docs/evo-launcher.md) and reports, per game,
//! whether the launch options start the bridge, plus the exact line to paste.
//! It never edits localconfig.vdf: Steam rewrites it on exit anyway.
//!
//! GET /api/bridge-check → `{games: [GameCheck], running, packet_age_s, no_telemetry}`.
//! `no_telemetry` is set when a game process has run for 20 s and no packet
//! arrived in 20 s: the pit wall says "game running, no telemetry: bridge not
//! started".
//!
//! Linux only: on Windows there is no Proton prefix and no launch option.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// A running game with no packets for this long has no bridge.
pub const SILENT_S: f64 = 20.0;

/// The games whose bridge is wired by Steam launch options.
pub const GAMES: [(&str, &str, &str, &str, &str); 2] = [
    // (id, label, steam app, bridge --wait-for, launcher page)
    ("acc", "ACC", "805550", "AC2-Win64-Shipping.exe", "#/acc/launch"),
    ("rally", "AC Rally", "3917090", "acr.exe", "#/rally/launch"),
];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GameCheck {
    pub game: &'static str,
    pub label: &'static str,
    pub app: &'static str,
    /// The game's Proton prefix exists: it has been started once.
    pub prefix: bool,
    /// laptrace-bridge.exe is in that prefix's drive_c/laptrace.
    pub bridge_installed: bool,
    /// What Steam holds as the game's launch options (None: none set, or Steam's config not found).
    pub options: Option<String>,
    /// localconfig.vdf was found and read.
    pub steam_read: bool,
    /// The launch options start the bridge.
    pub bridge: bool,
    /// The line to paste into Steam › the game › Properties › Launch options.
    pub line: String,
    /// A warning to show, when the game is set up but the bridge is not wired in.
    pub warning: Option<String>,
    pub link: &'static str,
}

/// The LaunchOptions Steam stores for `app` inside its `apps` block.
pub fn launch_options(vdf: &str, app: &str) -> Option<String> {
    crate::evomods::launch_options(vdf, app)
}

/// Do these launch options start the bridge (`PROTON_REMOTE_DEBUG_CMD` naming it)?
pub fn starts_bridge(options: &str) -> bool {
    options.contains("PROTON_REMOTE_DEBUG_CMD") && options.contains("laptrace-bridge")
}

/// The one line to paste for a game, KEEPING its current launch options:
/// the variable goes just before `%command%`, what follows `%command%` stays
/// after it, and options with no `%command%` follow it as arguments.
pub fn launch_line(steamapps: &Path, app: &str, game: &str, wait_for: &str, current: Option<&str>) -> String {
    let exe = steamapps.join("compatdata").join(app).join("pfx/drive_c/laptrace/laptrace-bridge.exe");
    let var = format!("PROTON_REMOTE_DEBUG_CMD='{} --game {game} --wait-for {wait_for}'", exe.display());
    let cur = current.map(str::trim).unwrap_or("");
    if cur.is_empty() {
        return format!("{var} %command%");
    }
    match cur.split_once("%command%") {
        Some((before, after)) => {
            let before = before.trim_end();
            let lead = if before.is_empty() { String::new() } else { format!("{before} ") };
            format!("{lead}{var} %command%{after}")
        }
        None => format!("{var} %command% {cur}"),
    }
}

/// The line for ACC or AC Rally from what Steam holds now (read-only).
pub fn line_for(game: &str) -> String {
    let (id, _, app, wait, _) = GAMES.iter().find(|g| g.0 == game).copied().unwrap_or(GAMES[0]);
    let (_, options) = read_options(&crate::platform::steam_roots(), app);
    launch_line(&crate::evomods::steamapps_dir(), app, id, wait, options.as_deref())
}

/// The launch options of `app` from the first `userdata/*/config/localconfig.vdf` that has them.
/// Returns (found a localconfig.vdf, options).
pub fn read_options(steam_roots: &[PathBuf], app: &str) -> (bool, Option<String>) {
    let mut read = false;
    for root in steam_roots {
        let Ok(dir) = std::fs::read_dir(root.join("userdata")) else { continue };
        let mut users: Vec<_> = dir.flatten().map(|e| e.path()).collect();
        users.sort();
        for u in users {
            if let Ok(vdf) = std::fs::read_to_string(u.join("config/localconfig.vdf")) {
                read = true;
                if let Some(o) = launch_options(&vdf, app) {
                    return (true, Some(o));
                }
            }
        }
    }
    (read, None)
}

/// The check for one game. `steamapps`: the Steam library's steamapps folder.
pub fn check(game: (&'static str, &'static str, &'static str, &'static str, &'static str), steamapps: &Path, steam_roots: &[PathBuf]) -> GameCheck {
    let (id, label, app, wait_for, link) = game;
    let prefix_dir = steamapps.join("compatdata").join(app).join("pfx/drive_c/laptrace");
    let prefix = steamapps.join("compatdata").join(app).join("pfx").is_dir();
    let bridge_installed = prefix_dir.join("laptrace-bridge.exe").is_file();
    let (steam_read, options) = read_options(steam_roots, app);
    let bridge = options.as_deref().is_some_and(starts_bridge);
    let line = launch_line(steamapps, app, id, wait_for, options.as_deref());
    // Only a game that has been started once (its prefix exists) is nagged about; and
    // only when Steam's own config could be read, so a missing file is not "no bridge".
    let warning = if cfg!(windows) || !prefix || !steam_read || bridge {
        None
    } else if !bridge_installed {
        Some(format!("{label}'s launch options do not start the bridge, and the bridge is not in its prefix yet: deploy laptrace, then paste the line below."))
    } else {
        Some(format!("{label}'s launch options do not start the bridge, so no telemetry reaches laptrace. Paste the line below into Steam."))
    };
    GameCheck { game: id, label, app, prefix, bridge_installed, options, steam_read, bridge, line, warning, link }
}

pub fn check_all(steamapps: &Path, steam_roots: &[PathBuf]) -> Vec<GameCheck> {
    GAMES.iter().map(|g| check(*g, steamapps, steam_roots)).collect()
}

/// Status-dot items (crate::status) for the games whose launch options lack the bridge.
pub fn status_items(games: &[GameCheck]) -> Vec<crate::status::Item> {
    games
        .iter()
        .filter_map(|g| {
            Some(crate::status::Item {
                id: format!("bridge-{}", g.game),
                name: format!("{} bridge", g.label),
                state: crate::status::State3::Warn,
                detail: g.warning.clone()?,
                fix: Some(g.line.clone()),
                link: g.link.into(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NoTelemetry {
    pub game: &'static str,
    pub label: &'static str,
    pub seconds: u64,
    pub message: String,
    /// The page that explains the fix.
    pub link: &'static str,
}

/// "Game running, no telemetry": a game process that has run `SILENT_S` with
/// no packet for `SILENT_S`. `since`: when the process started (unknown: assume long ago).
pub fn no_telemetry(game: Option<&'static str>, since: Option<f64>, packet_age: Option<f64>, now: f64) -> Option<NoTelemetry> {
    let game = game?;
    let silent = packet_age.map_or(true, |a| a >= SILENT_S);
    let up = since.map_or(f64::INFINITY, |s| now - s);
    if !silent || up < SILENT_S {
        return None;
    }
    let (label, link) = match game {
        "acc" => ("ACC", "#/acc/launch"),
        "rally" => ("AC Rally", "#/rally/launch"),
        "evo" => ("AC EVO", "#/evo/launch"),
        _ => ("AC", "#/ac/launch"),
    };
    Some(NoTelemetry {
        game,
        label,
        seconds: packet_age.unwrap_or(up.min(86_400.0)).max(SILENT_S) as u64,
        message: "game running, no telemetry: bridge not started".into(),
        link,
    })
}

#[derive(Serialize)]
struct Answer {
    games: Vec<GameCheck>,
    running: Option<&'static str>,
    packet_age_s: Option<f64>,
    no_telemetry: Option<NoTelemetry>,
}

fn steamapps() -> PathBuf {
    crate::evomods::steamapps_dir()
}

fn now_s() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

async fn http(State(app): State<crate::Shared>) -> Json<Answer> {
    let age = app.live.lock().unwrap().last_rx.map(|t| t.elapsed().as_secs_f64());
    let (games, proc) = tokio::join!(
        tokio::task::spawn_blocking(|| check_all(&steamapps(), &crate::platform::steam_roots())),
        tokio::task::spawn_blocking(crate::rigbusy::running),
    );
    let proc = proc.ok().flatten();
    let nt = no_telemetry(proc.as_ref().map(|p| p.game), proc.as_ref().and_then(|p| p.since), age, now_s());
    Json(Answer { games: games.unwrap_or_default(), running: proc.map(|p| p.game), packet_age_s: age, no_telemetry: nt })
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/bridge-check", get(http))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("laptrace-bridgecheck-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const WITHOUT: &str = include_str!("../tests/fixtures/localconfig-no-bridge.vdf");
    const WITH: &str = include_str!("../tests/fixtures/localconfig-bridge.vdf");

    /// A fake Steam root with one user's localconfig.vdf, and a library with prefixes.
    fn fake_steam(vdf: Option<&str>, prefixes: &[&str], bridge_in: &[&str]) -> (PathBuf, PathBuf, PathBuf) {
        let root = tmp(&format!("{}{}", vdf.map_or(0, str::len), prefixes.len()));
        let steam = root.join("Steam");
        if let Some(v) = vdf {
            std::fs::create_dir_all(steam.join("userdata/42/config")).unwrap();
            std::fs::write(steam.join("userdata/42/config/localconfig.vdf"), v).unwrap();
        }
        let apps = steam.join("steamapps");
        for p in prefixes {
            std::fs::create_dir_all(apps.join("compatdata").join(p).join("pfx/drive_c")).unwrap();
        }
        for p in bridge_in {
            let d = apps.join("compatdata").join(p).join("pfx/drive_c/laptrace");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("laptrace-bridge.exe"), b"MZ").unwrap();
        }
        (root, steam, apps)
    }

    #[test]
    fn reads_launch_options_per_app() {
        assert_eq!(launch_options(WITHOUT, "805550").as_deref(), Some("-nolog %command%"));
        assert_eq!(launch_options(WITHOUT, "3917090"), None);
        assert!(launch_options(WITH, "805550").unwrap().contains("--game acc"));
        assert!(launch_options(WITH, "3917090").unwrap().contains("--game rally"));
    }

    #[test]
    fn bridge_detection() {
        assert!(!starts_bridge("-nolog %command%"));
        assert!(!starts_bridge("PROTON_ENABLE_WAYLAND=1 %command%"));
        assert!(starts_bridge(&launch_options(WITH, "805550").unwrap()));
        // Naming the exe without the variable Proton reads does nothing.
        assert!(!starts_bridge("echo laptrace-bridge.exe %command%"));
    }

    #[test]
    fn line_names_the_game_prefix() {
        let l = launch_line(Path::new("/lib/steamapps"), "805550", "acc", "AC2-Win64-Shipping.exe", None);
        assert_eq!(
            l,
            "PROTON_REMOTE_DEBUG_CMD='/lib/steamapps/compatdata/805550/pfx/drive_c/laptrace/laptrace-bridge.exe --game acc --wait-for AC2-Win64-Shipping.exe' %command%"
        );
        assert!(starts_bridge(&l));
    }

    #[test]
    fn line_keeps_existing_options() {
        let line = |cur: Option<&str>| launch_line(Path::new("/lib/steamapps"), "805550", "acc", "AC2-Win64-Shipping.exe", cur);
        let var = "PROTON_REMOTE_DEBUG_CMD='/lib/steamapps/compatdata/805550/pfx/drive_c/laptrace/laptrace-bridge.exe --game acc --wait-for AC2-Win64-Shipping.exe'";
        assert_eq!(line(Some("PROTON_ENABLE_WAYLAND=1 %command%")), format!("PROTON_ENABLE_WAYLAND=1 {var} %command%"));
        assert_eq!(line(Some("-nolog %command%")), format!("-nolog {var} %command%"));
        assert_eq!(line(Some("A=1 %command% -windowed -nolog")), format!("A=1 {var} %command% -windowed -nolog"));
        assert_eq!(line(Some("%command% -nolog")), format!("{var} %command% -nolog"));
        assert_eq!(line(Some("-nolog")), format!("{var} %command% -nolog"));
        assert_eq!(line(Some("  ")), format!("{var} %command%"));
        assert_eq!(line(None), format!("{var} %command%"));
        assert!(starts_bridge(&line(Some("A=1 %command% -x"))));
    }

    #[test]
    #[cfg(not(windows))]
    fn warns_when_options_lack_the_bridge() {
        let (root, steam, apps) = fake_steam(Some(WITHOUT), &["805550", "3917090"], &["805550"]);
        let acc = check(GAMES[0], &apps, &[steam.clone()]);
        assert!(acc.prefix && acc.bridge_installed && acc.steam_read && !acc.bridge);
        assert!(acc.warning.as_deref().unwrap().contains("do not start the bridge"));
        assert!(!acc.warning.as_deref().unwrap().contains("not in its prefix"));
        let rally = check(GAMES[1], &apps, &[steam]);
        assert!(!rally.bridge_installed);
        assert!(rally.warning.as_deref().unwrap().contains("not in its prefix"));
        assert!(rally.line.contains("compatdata/3917090/") && rally.line.contains("--game rally --wait-for acr.exe"));
        // Read-only: the vdf is untouched.
        assert_eq!(std::fs::read_to_string(steam_vdf(&root)).unwrap(), WITHOUT);
        let _ = std::fs::remove_dir_all(root);
    }

    fn steam_vdf(root: &Path) -> PathBuf {
        root.join("Steam/userdata/42/config/localconfig.vdf")
    }

    #[test]
    fn no_warning_when_wired_or_not_set_up() {
        let (root, steam, apps) = fake_steam(Some(WITH), &["805550", "3917090"], &["805550", "3917090"]);
        for g in GAMES {
            let c = check(g, &apps, &[steam.clone()]);
            assert!(c.bridge && c.warning.is_none(), "{}", g.0);
        }
        let _ = std::fs::remove_dir_all(root);
        // No prefix: the game was never started, nothing to warn about.
        let (root, steam, apps) = fake_steam(Some(WITHOUT), &[], &[]);
        assert!(check(GAMES[0], &apps, &[steam]).warning.is_none());
        let _ = std::fs::remove_dir_all(root);
        // No Steam config readable: unknown, not "missing".
        let (root, steam, apps) = fake_steam(None, &["805550"], &[]);
        let c = check(GAMES[0], &apps, &[steam]);
        assert!(!c.steam_read && c.warning.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    #[cfg(not(windows))]
    fn status_dot_items() {
        let (root, steam, apps) = fake_steam(Some(WITHOUT), &["805550"], &[]);
        let items = status_items(&check_all(&apps, &[steam]));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "bridge-acc");
        assert_eq!(items[0].state, crate::status::State3::Warn);
        assert!(items[0].fix.as_deref().unwrap().starts_with("-nolog PROTON_REMOTE_DEBUG_CMD="));
        assert_eq!(items[0].link, "#/acc/launch");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn silent_running_game() {
        let now = 10_000.0;
        // Running 60 s, never a packet.
        let n = no_telemetry(Some("acc"), Some(now - 60.0), None, now).unwrap();
        assert_eq!(n.message, "game running, no telemetry: bridge not started");
        assert_eq!(n.link, "#/acc/launch");
        // Packet 25 s ago.
        assert!(no_telemetry(Some("rally"), Some(now - 600.0), Some(25.0), now).is_some());
        // Packets flowing, game just started, or no game.
        assert!(no_telemetry(Some("acc"), Some(now - 600.0), Some(1.0), now).is_none());
        assert!(no_telemetry(Some("acc"), Some(now - 5.0), None, now).is_none());
        assert!(no_telemetry(None, None, None, now).is_none());
        // Start time unknown counts as long running.
        assert!(no_telemetry(Some("evo"), None, Some(30.0), now).is_some());
    }
}
