//! The RL driver's unattended night training loop, phase 1 (#357, part of #98).
//!
//! All the real RL runs ended on their first failure, within 41 s, so nobody
//! ever finished a lap. This loop keeps driving instead: **episodes, not runs**.
//!
//! 1. **Window.** Off by default. When turned on (RL driver → Setup → Night
//!    training) it runs only inside its hours (default 01:00–07:00, the
//!    server's local time), only while no game runs that laptrace did not start
//!    itself (rigbusy.rs, the same process-name rule as
//!    ml/laptrace_ml/rigbusy.py), and not again that night once a person was
//!    seen: any real wheel or pedal input (drive.py's existing stop, "real
//!    input: …"), Stop, or the game window losing focus ends the night and
//!    quits the game the loop started.
//! 2. **Episodes.** Each episode is one Arm of the RL driver (mldrive.rs, with
//!    the AC start of ml/laptrace_ml/ac_start.py: a Hotlap, launched onto the
//!    racing line). When it ends:
//!    * the session time ran out while driving → arm again where the car stands;
//!    * off track, a spin, a missed pit exit or launch, lost telemetry, or no
//!      take-over → **recover**: quit the AC it started and start the Hotlap
//!      again through Content Manager (acrl.rs), then drive again;
//!    * a start that never drives (AC not on track in time, the driver
//!      refusing or never taking over) is a failed recovery; after
//!      `give_up_after` of those in a row the loop stops for the night.
//! 3. **AC only** for now (`ac-` models; EVO needs menu automation). The model
//!    is picked in the settings; by default the newest AC model.
//!
//! 4. **AC's controls.** The night drives through the virtual pad, so AC must
//!    use the laptrace RL controls preset (acrl.rs). When a night is cleared to
//!    start and controls.ini is not on the preset, the loop applies it itself
//!    (acrl's apply keeps a backup of the player's controls), never while a
//!    game runs, and remembers it did (setting `mlnight_controls`, so a server
//!    restart still knows). Whenever the night ends (out of hours, Stop, real
//!    input, give-up, turned off, AC would not quit) and AC is closed, it puts
//!    the player's controls back with acrl's restore; on server start it does
//!    the same for a night a previous run left switched. The flag is cleared
//!    only once the restore worked: a refused one (AC or CM still exiting)
//!    is retried every tick, logged once.
//! 5. **Stops at once when AC does not read the pad** (#357). An episode
//!    where the driver asked for throttle and the car never moved (drive.py's
//!    "not reading the laptrace virtual pad" stop, or a run log that shows it:
//!    [`never_moved`]) ends the night with [`PAD_NOT_READ`] instead of cycling
//!    restarts that cannot work. And after quitting AC the loop waits until
//!    every AC and Content Manager process (and the bridge waiting on them) is
//!    gone before the next start, so a restart is never refused with "AC or
//!    Content Manager is running".
//! 6. **Never silent.** Each change of the reason it is not starting is logged
//!    once, and every night leaves a summary (setting `mlnight_last`: started
//!    at, episodes, why it ended or why it never started), shown on the card
//!    as "Last night: …" and pushed through ntfy when that is set up.
//!
//! Every episode is one row of `mlnight_episodes`: model, start, end reason,
//! distance driven before it ended, lap time if one was completed. The Runs
//! tab lists them (`GET /api/mlnight/episodes`, kept without the real-driver
//! feature like the other run views) with a distance-per-episode chart.
//! Phase 2 (vary each attempt, learn between episodes, A/B, generations): mlgen.rs, docs/ml-driver-night.md.
//! Recovery restarts the session inside AC through the pad when it can, and
//! relaunches AC only as the fallback (mlrespawn.rs); each episode says which.
//!
//! The loop is a state machine advanced by [`Night::tick`] against an [`Env`],
//! so the tests drive it with a fake. The server's thread only runs on the real
//! server (port 8420) or with `LAPTRACE_MLNIGHT=on`, so a test server never
//! starts a game.
//!
//! HTTP (gated by realdriver.rs): `GET /api/mlnight`, `PUT /api/mlnight/settings`,
//! `POST /api/mlnight/stop` (stop for tonight). Not gated, read-only: `GET /api/mlnight/episodes`,
//! `GET /api/mlnight/export[?format=csv]` (everything the nights kept, mlmiles.rs).
//!
//! Nothing here deletes night data: episodes, their kept drive logs, the
//! generations and their learning reports stay (mlmiles.rs lists what keeps
//! them safe from the server's other clean-ups).

use crate::mlgen::{Drive, Job, LearnEnd, Lineage, Outcome, Result1, Variation};
use crate::mlproc;
use crate::mlrespawn::{self, CarNow, Reset};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const SETTINGS_KEY: &str = "mlnight";
/// "1" while the loop has AC's controls switched to the RL preset.
const CONTROLS_KEY: &str = "mlnight_controls";
/// The last night's summary ([`LastNight`], JSON).
const LAST_KEY: &str = "mlnight_last";
/// The driver must take over within this after Arm (else: a failed start).
pub const TAKE_OVER_MS: u64 = 120_000;
/// From the launch to the car on track (AC loads through CM).
pub const LIVE_WAIT_MS: u64 = 180_000;
/// After the switch went off: how long the driver gets to release and exit.
pub const EXIT_WAIT_MS: u64 = 10_000;
/// Quitting the game: SIGTERM, then SIGKILL after this, then give up after twice this.
pub const QUIT_WAIT_MS: u64 = 15_000;
/// The virtual pad must exist before the game starts: how long to wait for it.
pub const PAD_WAIT_MS: u64 = 20_000;
/// A failed start waits this long before the next try.
pub const RETRY_MS: u64 = 30_000;
/// The night's stop when AC never moved under the driver's inputs.
pub const PAD_NOT_READ: &str = "AC is not reading the laptrace virtual pad — see RL driver → Setup";
/// Throttle asked for this long with the car still standing: the game is not reading the pad.
pub const NEVER_MOVED_S: f64 = 5.0;
/// Asked throttle that counts for it.
const NEVER_MOVED_GAS: f64 = 0.3;
/// Below this the car "did not move" (km/h).
const NEVER_MOVED_KMH: f64 = 2.0;
/// The longest Arm (mldrive::MAX_S): an episode that drives this long ends as "time".
pub const EPISODE_S: u64 = crate::mldrive::MAX_S;
const TICK: Duration = Duration::from_secs(1);
const MINUTES_PER_DAY: u32 = 24 * 60;

// ------------------------------------------------------------------ settings

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// "HH:MM", local time.
    pub start: String,
    pub end: String,
    /// Failed recoveries in a row before giving up for the night.
    pub give_up_after: u32,
    /// A `<combo>.rl.pt` under the models dir; None = the newest AC model.
    pub model: Option<String>,
    /// Phase 2 (#357, mlgen.rs): exploration temperature per episode (0 = the plain policy, every attempt the same).
    pub explore: f64,
    /// Learn after this many driven episodes of the champion (0 = never).
    pub learn_every: u32,
    /// A candidate drives this many episodes against the champion before it is promoted or rejected.
    pub ab_episodes: u32,
    /// The fine-tune's time limit per generation (minutes).
    pub learn_minutes: u32,
    /// The GPU to train on (finetune_real's --gpu: part of its name, or "cpu").
    pub gpu: String,
    /// Recover by restarting the session in AC (mlrespawn.rs) instead of relaunching it.
    pub respawn: bool,
    /// Relaunch AC anyway after this many in-game restarts in a row (0 = never).
    pub relaunch_every: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            start: "01:00".into(),
            end: "07:00".into(),
            give_up_after: 3,
            model: None,
            explore: 1.0,
            learn_every: 10,
            ab_episodes: 5,
            learn_minutes: 15,
            gpu: "3070".into(),
            respawn: true,
            relaunch_every: 20,
        }
    }
}

/// "HH:MM" -> minutes after midnight.
pub fn parse_hm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

impl Settings {
    pub fn check(&self) -> Result<(), String> {
        let (Some(a), Some(b)) = (parse_hm(&self.start), parse_hm(&self.end)) else {
            return Err("Hours are HH:MM, e.g. 01:00.".into());
        };
        if a == b {
            return Err("Start and end must differ.".into());
        }
        if !(1..=20).contains(&self.give_up_after) {
            return Err("Give up after 1 to 20 failed restarts.".into());
        }
        if !(0.0..=3.0).contains(&self.explore) {
            return Err("Variation is 0 (none) to 3.".into());
        }
        if self.learn_every > 100 {
            return Err("Learn every 0 (never) to 100 episodes.".into());
        }
        if !(1..=20).contains(&self.ab_episodes) {
            return Err("A candidate drives 1 to 20 episodes.".into());
        }
        if !(3..=60).contains(&self.learn_minutes) {
            return Err("Training takes 3 to 60 minutes.".into());
        }
        if self.relaunch_every > 1000 {
            return Err("Relaunch AC every 0 (never) to 1000 restarts.".into());
        }
        if self.gpu.trim().is_empty() || !self.gpu.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ') {
            return Err("GPU: part of its name, e.g. 3070, or cpu.".into());
        }
        Ok(())
    }

    fn window(&self) -> (u32, u32) {
        let d = Settings::default();
        (parse_hm(&self.start).or(parse_hm(&d.start)).unwrap_or(60), parse_hm(&self.end).or(parse_hm(&d.end)).unwrap_or(420))
    }
}

pub fn load(conn: &Connection) -> Settings {
    crate::store::setting(conn, SETTINGS_KEY).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

pub fn save(conn: &Connection, s: &Settings) -> rusqlite::Result<()> {
    crate::store::set_setting(conn, SETTINGS_KEY, &serde_json::to_string(s).unwrap_or_default())
}

/// Did a night switch AC's controls and not put them back yet?
pub fn controls_owned(conn: &Connection) -> bool {
    crate::store::setting(conn, CONTROLS_KEY).as_deref() == Some("1")
}

pub fn load_last(conn: &Connection) -> Option<LastNight> {
    crate::store::setting(conn, LAST_KEY).and_then(|v| serde_json::from_str(&v).ok())
}

// ------------------------------------------------------------------ the night's summary

/// One night, as the card's "Last night: …" line shows it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LastNight {
    /// When the window opened (or the loop was turned on inside it), unix ms.
    pub night_ms: u64,
    /// When the loop first started AC; None: it never started.
    pub started_ms: Option<u64>,
    pub ended_ms: u64,
    pub episodes: u32,
    /// Why it ended, or why it never started.
    pub why: String,
    /// The line after "Last night: ".
    pub text: String,
    /// Phase 2 (#357): the champion generation when the night started and when it ended,
    /// and the furthest each drove that night (m).
    #[serde(default)]
    pub gen_from: Option<u32>,
    #[serde(default)]
    pub gen_to: Option<u32>,
    #[serde(default)]
    pub best_from_m: Option<f64>,
    #[serde(default)]
    pub best_to_m: Option<f64>,
    /// Milestones hit that night (mlmiles.rs), e.g. "first completed lap".
    #[serde(default)]
    pub milestones: Vec<String>,
}

/// The night being collected.
#[derive(Clone, Debug, Default, PartialEq)]
struct Tonight {
    opened_ms: u64,
    started: Option<(u64, u32)>,
    ended: Option<String>,
    blocked: Option<String>,
    /// The champion generation when the first episode started.
    start_gen: Option<u32>,
    /// The furthest each generation drove tonight (m).
    best: Vec<(u32, f64)>,
    /// Milestones hit tonight (mlmiles.rs labels).
    miles: Vec<String>,
}

fn hm(min: u32) -> String {
    format!("{:02}:{:02}", (min / 60) % 24, min % 60)
}

/// "Off." and "Waiting…" read as reasons in the summary.
fn as_reason(why: &str) -> String {
    let w = why.trim().trim_end_matches('.');
    if w == "Off" { "turned off".into() } else { w.to_string() }
}

/// "started 01:02, 7 episodes, gen 0→3, best 70 m → 410 m, ended: training hours are over" / "never started — <reason>".
pub fn summary_text(started_min: Option<u32>, episodes: u32, gens: Option<&str>, why: &str) -> String {
    match started_min {
        Some(m) => {
            let g = gens.map(|g| format!("{g}, ")).unwrap_or_default();
            format!("started {}, {episodes} episode{}, {g}ended: {why}", hm(m), if episodes == 1 { "" } else { "s" })
        }
        None => format!("never started — {why}"),
    }
}

fn dist(m: f64) -> String {
    if m >= 1000.0 { format!("{:.2} km", m / 1000.0) } else { format!("{m:.0} m") }
}

/// "gen 0→3, best 70 m → 410 m" / "gen 2, best 70 m" / "gen 0".
pub fn gens_text(from: u32, to: u32, best_from: Option<f64>, best_to: Option<f64>) -> String {
    if from == to {
        return match best_to.or(best_from) {
            Some(b) => format!("gen {to}, best {}", dist(b)),
            None => format!("gen {to}"),
        };
    }
    match (best_from, best_to) {
        (Some(a), Some(b)) => format!("gen {from}→{to}, best {} → {}", dist(a), dist(b)),
        (None, Some(b)) => format!("gen {from}→{to}, best {}", dist(b)),
        (Some(a), None) => format!("gen {from}→{to}, best {} (gen {from})", dist(a)),
        (None, None) => format!("gen {from}→{to}"),
    }
}

/// Episodes that measure how far the policy gets (the A/B's): it drove and
/// nothing outside the policy ended it.
pub fn counts_for_ab(end: End, engaged: bool) -> bool {
    engaged && matches!(end, End::OffTrack | End::Time | End::Other)
}

// ------------------------------------------------------------------ the window

/// Is local minute `min` inside [start, end)? The window may cross midnight.
pub fn in_window(min: u32, start: u32, end: u32) -> bool {
    if start <= end {
        (start..end).contains(&min)
    } else {
        min >= start || min < end
    }
}

/// Minutes from `min` until the window's end (0 outside it).
pub fn minutes_left(min: u32, start: u32, end: u32) -> u32 {
    if !in_window(min, start, end) {
        return 0;
    }
    (end + MINUTES_PER_DAY - min) % MINUTES_PER_DAY
}

/// A game process, as the loop needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    /// "ac", "evo", "acc", "rally".
    pub game: String,
    pub pid: u32,
    /// Unix ms it started, when known.
    pub since_ms: Option<u64>,
}

/// A process started this soon after the loop's launch is the loop's.
pub const OURS_WITHIN_MS: u64 = 120_000;

/// Did this process start with the loop's launch at `launched_ms`?
pub fn started_with(since_ms: Option<u64>, launched_ms: u64) -> bool {
    since_ms.is_none_or(|s| s + 5_000 >= launched_ms && s <= launched_ms + OURS_WITHIN_MS)
}

/// Is this game the one the loop started (AC, started with its launch)?
pub fn is_ours(g: &Game, launched_ms: Option<u64>) -> bool {
    let Some(l) = launched_ms else { return false };
    g.game == "ac" && started_with(g.since_ms, l)
}

/// Why the loop may not start an episode now, or Ok. `game`: one running;
/// `launched_ms`: when the loop last started AC.
pub fn may_start(s: &Settings, min: u32, now_ms: u64, stopped_until: Option<u64>, game: Option<&Game>, launched_ms: Option<u64>, overtime: bool) -> Result<(), String> {
    if !s.enabled {
        return Err("Off.".into());
    }
    let (a, b) = s.window();
    if !in_window(min, a, b) && !overtime {
        return Err(format!("Waiting for {}.", s.start));
    }
    if stopped_until.is_some_and(|u| now_ms < u) {
        return Err("Stopped for tonight.".into());
    }
    if let Some(g) = game.filter(|g| !is_ours(g, launched_ms)) {
        return Err(format!("{} is running (not started by the night loop): waiting for it to close.", crate::rigbusy::label(&g.game)));
    }
    Ok(())
}

// ------------------------------------------------------------------ how an episode ended

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// Wheel or pedal touched: a person is there. Ends the night.
    RealInput,
    /// Stop pressed, the game window lost focus, the loop turned off or out of hours. Ends the night.
    Stopped,
    /// The session time ran out while driving: drive on.
    Time,
    OffTrack,
    /// Missed the pit exit or the launch onto the line.
    PitExit,
    NoTelemetry,
    /// Armed, but the driver never took over.
    NoTakeOver,
    /// AC never got on track, or the driver could not be armed.
    StartFailed,
    /// The driver asked for throttle and the car never moved: AC is not
    /// reading the pad. Ends the night: restarting cannot fix it.
    PadNotRead,
    Other,
}

impl End {
    pub fn label(self) -> &'static str {
        match self {
            End::RealInput => "real input",
            End::Stopped => "stopped",
            End::Time => "time",
            End::OffTrack => "off track",
            End::PitExit => "pit exit",
            End::NoTelemetry => "no telemetry",
            End::NoTakeOver => "no take-over",
            End::StartFailed => "start failed",
            End::PadNotRead => "pad not read",
            End::Other => "other",
        }
    }

    /// A person is around, or AC cannot be driven: no more episodes tonight.
    pub fn ends_night(self) -> bool {
        matches!(self, End::RealInput | End::Stopped | End::PadNotRead)
    }
}

/// The arm switch's reason (mldrive.rs, drive.py's disarm reasons) -> how it ended.
pub fn classify(reason: &str) -> End {
    let r = reason.to_ascii_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| r.contains(x));
    if has(&["real input"]) {
        End::RealInput
    } else if has(&["not reading the laptrace virtual pad", "not reading the pad"]) {
        End::PadNotRead
    } else if has(&["focus is unknown"]) {
        // #392: the probe could not tell (KWin's answer late in a stalled journal), nobody
        // took the game: restart the episode like any other end, keep the night going.
        End::Other
    } else if has(&["stop pressed", "lost focus", "focus", "night:"]) {
        End::Stopped
    } else if has(&["before the driver could take over", "did not take over"]) {
        End::NoTakeOver
    } else if has(&["session time is up", "time limit"]) {
        End::Time
    } else if has(&["off track", "spin", "yaw"]) {
        End::OffTrack
    } else if has(&["pit exit", "launch"]) {
        End::PitExit
    } else if has(&["telemetry", "not answering"]) {
        End::NoTelemetry
    } else if has(&["could not start", "exited"]) {
        End::StartFailed
    } else {
        End::Other
    }
}

// ------------------------------------------------------------------ episodes

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Episode {
    pub id: i64,
    /// The night it belongs to (when the loop first started AC that night), unix ms.
    pub night_ms: u64,
    pub model: String,
    pub combo: String,
    pub started_ms: u64,
    pub ended_ms: u64,
    pub end: End,
    pub end_label: &'static str,
    pub reason: String,
    /// The driver took over.
    pub engaged: bool,
    /// Metres along the racing line driven by the policy before it ended.
    pub distance_m: Option<f64>,
    /// The fastest timed lap it completed, and whether it was valid.
    pub lap_ms: Option<i32>,
    pub lap_valid: Option<bool>,
    /// Phase 2 (#357): the generation that drove (mlgen.rs) and how the attempt varied.
    pub r#gen: Option<u32>,
    pub seed: Option<u32>,
    pub temp: Option<f64>,
    pub handover_kmh: Option<f64>,
    /// A candidate's A/B episode.
    pub trial: bool,
    /// Milestones (#357, mlmiles.rs): timed laps completed in the episode (None: before they were counted),
    /// the best one's lap row (its recording), and the drive log kept under `<models>/night/<combo>/logs`.
    pub laps: Option<u32>,
    pub lap_id: Option<i64>,
    pub log_path: Option<String>,
    /// How its start was reached (mlrespawn.rs; None: before it was recorded), and how long
    /// that took: from the previous episode's end to the arm (None: the night's first).
    pub reset: Option<Reset>,
    pub reset_ms: Option<u64>,
}

pub fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS mlnight_episodes (
            id INTEGER PRIMARY KEY,
            night_ms INTEGER NOT NULL,
            model TEXT NOT NULL,
            combo TEXT NOT NULL,
            started_ms INTEGER NOT NULL,
            ended_ms INTEGER NOT NULL,
            end_kind TEXT NOT NULL,
            reason TEXT NOT NULL,
            engaged INTEGER NOT NULL,
            distance_m REAL,
            lap_ms INTEGER,
            lap_valid INTEGER
        )",
    )?;
    // Phase 2 (#357): added to older tables.
    let have: Vec<String> = conn.prepare("PRAGMA table_info(mlnight_episodes)")?.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<_>>()?;
    for (col, ty) in [("gen", "INTEGER"), ("seed", "INTEGER"), ("temp", "REAL"), ("handover_kmh", "REAL"), ("trial", "INTEGER NOT NULL DEFAULT 0"), ("laps", "INTEGER"), ("lap_id", "INTEGER"), ("log_path", "TEXT"), ("reset", "TEXT"), ("reset_ms", "INTEGER")] {
        if !have.iter().any(|h| h == col) {
            conn.execute_batch(&format!("ALTER TABLE mlnight_episodes ADD COLUMN {col} {ty}"))?;
        }
    }
    Ok(())
}

fn end_of(kind: &str) -> End {
    [End::RealInput, End::Stopped, End::Time, End::OffTrack, End::PitExit, End::NoTelemetry, End::NoTakeOver, End::StartFailed, End::PadNotRead]
        .into_iter()
        .find(|e| e.label() == kind)
        .unwrap_or(End::Other)
}

pub fn insert(conn: &Connection, e: &Episode) -> rusqlite::Result<i64> {
    create_table(conn)?;
    conn.execute(
        "INSERT INTO mlnight_episodes (night_ms, model, combo, started_ms, ended_ms, end_kind, reason, engaged, distance_m, lap_ms, lap_valid, gen, seed, temp, handover_kmh, trial, laps, lap_id, log_path, reset, reset_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
        params![
            e.night_ms as i64,
            e.model,
            e.combo,
            e.started_ms as i64,
            e.ended_ms as i64,
            e.end.label(),
            e.reason,
            e.engaged,
            e.distance_m,
            e.lap_ms,
            e.lap_valid,
            e.r#gen,
            e.seed,
            e.temp,
            e.handover_kmh,
            e.trial,
            e.laps,
            e.lap_id,
            e.log_path,
            e.reset.map(Reset::key),
            e.reset_ms.map(|m| m as i64)
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// The newest `limit` episodes (-1: all of them), oldest first.
pub fn list(conn: &Connection, limit: i64) -> rusqlite::Result<Vec<Episode>> {
    list_where(conn, "1", "", limit)
}

/// Every episode of `combo`, oldest first (milestones, export).
pub fn list_combo(conn: &Connection, combo: &str) -> rusqlite::Result<Vec<Episode>> {
    list_where(conn, "combo = ?2", combo, -1)
}

fn list_where(conn: &Connection, filter: &str, arg: &str, limit: i64) -> rusqlite::Result<Vec<Episode>> {
    create_table(conn)?;
    let mut st = conn.prepare(&format!(
        "SELECT id, night_ms, model, combo, started_ms, ended_ms, end_kind, reason, engaged, distance_m, lap_ms, lap_valid, gen, seed, temp, handover_kmh, trial, laps, lap_id, log_path, reset, reset_ms
           FROM mlnight_episodes WHERE {filter} AND ?2 = ?2 ORDER BY started_ms DESC, id DESC LIMIT ?1"
    ))?;
    let mut v: Vec<Episode> = st
        .query_map(params![limit, arg], |r| {
            let end = end_of(&r.get::<_, String>(6)?);
            Ok(Episode {
                id: r.get(0)?,
                night_ms: r.get::<_, i64>(1)? as u64,
                model: r.get(2)?,
                combo: r.get(3)?,
                started_ms: r.get::<_, i64>(4)? as u64,
                ended_ms: r.get::<_, i64>(5)? as u64,
                end,
                end_label: end.label(),
                reason: r.get(7)?,
                engaged: r.get(8)?,
                distance_m: r.get(9)?,
                lap_ms: r.get(10)?,
                lap_valid: r.get(11)?,
                r#gen: r.get(12)?,
                seed: r.get(13)?,
                temp: r.get(14)?,
                handover_kmh: r.get(15)?,
                trial: r.get(16)?,
                laps: r.get(17)?,
                lap_id: r.get(18)?,
                log_path: r.get(19)?,
                reset: r.get::<_, Option<String>>(20)?.as_deref().and_then(Reset::from_key),
                reset_ms: r.get::<_, Option<i64>>(21)?.map(|m| m.max(0) as u64),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    v.reverse();
    Ok(v)
}

/// Distance the policy drove in a run log's frames: from the first engaged
/// frame to the last, along the line (`dist` unwrapped across the start line).
pub fn distance_of(d: &crate::mlruns::Detail) -> Option<f64> {
    let dist = d.cols.get("dist")?;
    let e = d.cols.get("e")?;
    let engaged: Vec<f64> = dist.iter().zip(e).filter(|(_, e)| e.is_some_and(|e| e > 0.5)).filter_map(|(d, _)| *d).collect();
    let (first, last) = (engaged.first()?, engaged.last()?);
    Some((last - first).max(0.0))
}

/// Did the car stand still while the driver asked for throttle? From a run
/// log's frames: the driving frames (`e`) asking for at least
/// NEVER_MOVED_GAS (`cg`) add up to NEVER_MOVED_S or more, and the speed (`v`)
/// never reached NEVER_MOVED_KMH in any driving frame. What the game read
/// then, for the reason; None when it moved or was not asked long enough.
/// (2026-12-06: 40 s of full throttle, AC reading gas 0, brake 1, 0 km/h.)
pub fn never_moved(d: &crate::mlruns::Detail) -> Option<String> {
    let col = |k: &str| d.cols.get(k).cloned().unwrap_or_default();
    let (t, e, v, cg, gg, gb) = (col("t"), col("e"), col("v"), col("cg"), col("gg"), col("gb"));
    let (mut asked_s, mut top, mut prev_t) = (0.0f64, 0.0f64, None::<f64>);
    let (mut gas, mut brake, mut n) = (0.0, 0.0, 0usize);
    for i in 0..t.len() {
        let (Some(ti), Some(ei)) = (t[i], e.get(i).copied().flatten()) else { continue };
        if ei < 0.5 {
            prev_t = None;
            continue;
        }
        top = top.max(v.get(i).copied().flatten().unwrap_or(0.0));
        if cg.get(i).copied().flatten().unwrap_or(0.0) >= NEVER_MOVED_GAS {
            if let Some(p) = prev_t {
                asked_s += (ti - p).clamp(0.0, 1.0);
            }
            gas += gg.get(i).copied().flatten().unwrap_or(0.0);
            brake += gb.get(i).copied().flatten().unwrap_or(0.0);
            n += 1;
            prev_t = Some(ti);
        } else {
            prev_t = None;
        }
    }
    (asked_s >= NEVER_MOVED_S && top < NEVER_MOVED_KMH && n > 0).then(|| {
        format!("asked for throttle for {asked_s:.0} s and the car never moved (the game read gas {:.2}, brake {:.2}, {top:.0} km/h)", gas / n as f64, brake / n as f64)
    })
}

// ------------------------------------------------------------------ the world outside

/// The arm switch and the driver process, as the loop needs them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Driver {
    /// The switch is arming or armed.
    pub on: bool,
    pub engaged: bool,
    /// Why the switch last went off.
    pub reason: Option<String>,
    /// The driver process is running.
    pub running: bool,
}

pub trait Env {
    fn now_ms(&self) -> u64;
    /// Minutes after local midnight.
    fn local_min(&self) -> u32;
    fn game(&self) -> Option<Game>;
    /// The combo laptrace sees live.
    fn live_combo(&self) -> Option<String>;
    fn pad(&self) -> bool;
    fn pad_on(&mut self);
    /// Why AC cannot be started for this combo (controls preset, content), or Ok.
    fn ac_ready(&self, combo: &str) -> Result<(), String>;
    /// Start AC in a Hotlap through CM (acrl.rs).
    fn launch(&mut self, combo: &str) -> Result<(), String>;
    /// Steam is holding the launch for a click (steamlog.rs): the reason to show.
    fn steam_stall(&self) -> Option<String>;
    /// Any AC or Content Manager process is still there (the launch refuses then: aclaunch::ac_running).
    fn ac_open(&self) -> bool;
    /// The drive run started at `since_ms` asked for throttle and the car never moved: what the game read ([`never_moved`]).
    fn never_moved(&self, since_ms: u64) -> Option<String>;
    /// Quit AC and Content Manager started with the launch at `launched_ms`: SIGTERM, or SIGKILL with `force`.
    fn quit_game(&mut self, launched_ms: u64, force: bool);
    /// Arm the RL driver with `model`; `var`: how this attempt varies (mlgen.rs, drive.py's --explore-*).
    fn arm(&mut self, model: &str, var: &Variation) -> Result<(), String>;
    fn driver(&self) -> Driver;
    fn stop_driver(&mut self, reason: &str);
    /// The policy's distance in the drive run started at `since_ms`.
    fn distance_m(&self, since_ms: u64) -> Option<f64>;
    /// The timed laps of `combo` the RL driver completed since `since_ms`: how many, and the fastest.
    fn laps(&self, combo: &str, since_ms: u64) -> crate::mlmiles::Laps;
    fn save(&mut self, e: &Episode);
    /// Milestones (mlmiles.rs): detect, store (once per combo) and push the new ones of `combo`; returns them.
    fn milestones(&mut self, combo: &str) -> Vec<crate::mlmiles::Milestone>;
    /// controls.ini holds the laptrace RL preset (acrl.rs).
    fn controls_applied(&self) -> bool;
    /// Back the player's controls up and write the preset (acrl::apply).
    fn apply_controls(&mut self) -> Result<(), String>;
    /// Put the player's controls back (acrl::restore).
    fn restore_controls(&mut self) -> Result<(), String>;
    /// Remember (across restarts) that the loop switched the controls.
    fn set_controls_owned(&mut self, on: bool);
    /// Keep the night's summary (and push it when ntfy is set up).
    fn save_last(&mut self, l: &LastNight);
    /// One line in the server's log.
    fn log(&mut self, line: &str);
    /// Phase 2 (#357): the generations of every base model (setting `mlnight_gens`).
    fn gens_load(&self) -> Vec<Lineage>;
    fn gens_save(&mut self, all: &[Lineage]);
    /// `<models>/night/<combo>`: the generations and the drive logs they learn from.
    fn night_dir(&self, combo: &str) -> PathBuf;
    /// Start nightlearn.py's cycle.
    fn learn_start(&mut self, job: &Job) -> Result<(), String>;
    /// None while it runs (or none ran); how it ended, once.
    fn learn_poll(&mut self) -> Option<LearnEnd>;
    /// Its newest output line.
    fn learn_line(&self) -> Option<String>;
    fn learn_stop(&mut self);
    /// The player's car from telemetry (position, speed); None without fresh telemetry.
    fn car_now(&self) -> Option<CarNow>;
    /// Press AC's Restart session through the virtual pad (mlrespawn.rs).
    fn press_restart(&mut self) -> Result<(), String>;
}

// ------------------------------------------------------------------ the loop

/// The model to drive and its combo.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub model: String,
    pub combo: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Open {
    started_ms: u64,
    engaged: bool,
    /// What drives (None: it never got to arming).
    drive: Option<Drive>,
    /// How its start was reached, and how long that took (mlrespawn.rs).
    reset: Reset,
    reset_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Next {
    /// Quit AC, then start it again (after a pause when the start failed).
    Restart,
    /// Quit AC and stop (for the night, or until turned on again).
    Rest,
    /// Quit AC, then learn a new generation (mlgen.rs), then drive on.
    Learn,
    /// Restart the session in AC through the pad (mlrespawn.rs), then drive again.
    Respawn,
}

#[derive(Clone, Debug, PartialEq)]
enum St {
    Idle,
    /// Waiting for the virtual pad before starting AC.
    Pad { since: u64 },
    /// AC started: waiting for the car on track.
    Launch { since: u64 },
    /// Armed: an episode is on.
    Episode(Open),
    /// The switch went off: waiting for the driver to exit.
    Exit { since: u64, next: Next },
    /// Quitting AC.
    Quit { since: u64, next: Next, forced: bool },
    /// Learning between episodes, with AC closed: `gen` None until nightlearn.py started.
    Learn { since: u64, r#gen: Option<u32> },
    /// Restart session pressed: waiting for the car back at the spawn. `away`: it was far from it then.
    Respawn { since: u64, away: bool },
}

#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct View {
    /// "off", "waiting", "starting", "driving", "recovering", "stopping".
    pub state: &'static str,
    pub doing: String,
    pub night_ms: Option<u64>,
    pub episodes: u32,
    /// Failed recoveries in a row.
    pub fails: u32,
    pub stopped_until_ms: Option<u64>,
    pub stopped_reason: Option<String>,
    pub last_end: Option<String>,
    /// The loop has AC's controls on the RL preset (put back when the night ends).
    pub controls_switched: bool,
    /// The cycle's progress bar (mlprogress.rs): collecting, learning, A/B. Filled by the page.
    pub progress: Option<crate::mlprogress::Progress>,
}

#[derive(Debug)]
pub struct Night {
    st: St,
    doing: String,
    /// When the loop last started AC (to tell its AC from the player's).
    launched_ms: Option<u64>,
    night_ms: Option<u64>,
    episodes: u32,
    fails: u32,
    retry_at: Option<u64>,
    stopped_until: Option<u64>,
    stopped_reason: Option<String>,
    last_end: Option<String>,
    /// Stop asked from the page: applied at the next tick.
    stop_asked: Option<String>,
    /// The loop switched AC's controls to the RL preset and owes the player theirs.
    controls_owned: bool,
    /// Server start found them switched by an earlier run: put them back first.
    restore_first: bool,
    /// Putting the controls back failed with this (logged once; retried each tick).
    restore_err: Option<String>,
    /// The last reason it was not starting, as logged.
    last_block: Option<String>,
    tonight: Option<Tonight>,
    /// Phase 2 (#357): the generations of the model being driven (mlgen.rs), loaded with the plan.
    gens: Option<Lineage>,
    /// The variations' RNG (mlgen::splitmix), seeded from the clock.
    rng: u64,
    /// Where AC's Hotlap put the car after its last start (mlrespawn.rs): the in-game restart's target.
    spawn: Option<(f64, f64)>,
    /// In-game restarts since AC last started.
    since_launch: u32,
    /// How the next episode's start is being reached, and when the last one ended.
    reset: Reset,
    reset_from: Option<u64>,
    /// In-game restarts are off for the rest of the night, and why.
    respawn_off: Option<String>,
    /// In-game restarts in a row that did not bring the car back.
    respawn_fails: u32,
}

impl Default for Night {
    fn default() -> Self {
        Night {
            st: St::Idle,
            doing: "Off.".into(),
            launched_ms: None,
            night_ms: None,
            episodes: 0,
            fails: 0,
            retry_at: None,
            stopped_until: None,
            stopped_reason: None,
            last_end: None,
            stop_asked: None,
            controls_owned: false,
            restore_first: false,
            restore_err: None,
            last_block: None,
            tonight: None,
            gens: None,
            rng: 0,
            spawn: None,
            since_launch: 0,
            reset: Reset::Launch,
            reset_from: None,
            respawn_off: None,
            respawn_fails: 0,
        }
    }
}

impl Night {
    pub fn view(&self) -> View {
        View {
            state: match &self.st {
                St::Idle if self.doing == "Off." => "off",
                St::Idle => "waiting",
                St::Pad { .. } | St::Launch { .. } => "starting",
                St::Episode(_) => "driving",
                St::Exit { next: Next::Rest, .. } | St::Quit { next: Next::Rest, .. } => "stopping",
                St::Exit { next: Next::Learn, .. } | St::Quit { next: Next::Learn, .. } | St::Learn { .. } => "learning",
                St::Exit { .. } | St::Quit { .. } | St::Respawn { .. } => "recovering",
            },
            doing: self.doing.clone(),
            night_ms: self.night_ms,
            episodes: self.episodes,
            fails: self.fails,
            stopped_until_ms: self.stopped_until,
            stopped_reason: self.stopped_reason.clone(),
            last_end: self.last_end.clone(),
            controls_switched: self.controls_owned,
            progress: None,
        }
    }

    /// Server start: an earlier run left AC's controls switched (setting `mlnight_controls`).
    pub fn recover(&mut self, owned: bool) {
        self.controls_owned = owned;
        self.restore_first = owned;
    }

    /// The server's thread must keep ticking (even while turned off).
    pub fn wants_tick(&self) -> bool {
        self.active() || self.stop_asked.is_some() || self.controls_owned || self.tonight.is_some()
    }

    /// Not starting, because `why`: say it, and log it once per change.
    fn block(&mut self, env: &mut dyn Env, why: String) {
        if self.last_block.as_deref() != Some(why.as_str()) {
            env.log(&format!("night training: not starting: {why}"));
            self.last_block = Some(why.clone());
        }
        if let Some(t) = self.tonight.as_mut() {
            t.blocked = Some(why.clone());
        }
        self.doing = why;
    }

    fn ended(&mut self, why: &str) {
        if let Some(t) = self.tonight.as_mut() {
            t.ended = Some(why.to_string());
        }
    }

    /// The generations of the plan's model: loaded (or started) when the plan changes.
    fn sync_gens(&mut self, env: &mut dyn Env, plan: Option<&Plan>) {
        let Some(p) = plan else { return };
        if self.gens.as_ref().is_some_and(|l| l.base == p.model) {
            return;
        }
        let mut l = env.gens_load().into_iter().find(|l| l.base == p.model).unwrap_or_else(|| Lineage::new(&p.model, &p.combo, env.now_ms()));
        if !matches!(self.st, St::Learn { .. }) {
            // A cycle that was running when the server stopped is gone.
            let k = 1;
            let stale: Vec<u32> = l.gens.iter().filter(|g| g.status == crate::mlgen::Status::Training).map(|g| g.n).collect();
            for n in stale {
                l.finish_training(n, Outcome::Failed("interrupted (the server restarted)".into()), k);
            }
        }
        self.gens = Some(l);
        self.save_gens(env);
    }

    fn save_gens(&mut self, env: &mut dyn Env) {
        if let Some(l) = &self.gens {
            let mut all = env.gens_load();
            crate::mlgen::upsert(&mut all, l);
            env.gens_save(&all);
        }
    }

    /// The generations, for the page (None until a plan loaded them).
    pub fn gens(&self) -> Option<&Lineage> {
        self.gens.as_ref()
    }

    /// Roll back (or forward) to generation `n` (the page's "Drive gen N").
    pub fn set_champion(&mut self, env: &mut dyn Env, plan: Option<&Plan>, n: u32) -> Result<(), String> {
        self.sync_gens(env, plan);
        let l = self.gens.as_mut().ok_or("no model to drive")?;
        l.set_champion(n)?;
        env.log(&format!("night training: gen {n} drives from now on (chosen by hand)"));
        self.save_gens(env);
        Ok(())
    }

    /// AC is closed: start nightlearn.py on a new generation.
    fn start_learn(&mut self, env: &mut dyn Env, s: &Settings, plan: Option<&Plan>) {
        let now = env.now_ms();
        let Some(p) = plan else {
            self.st = St::Idle;
            return;
        };
        self.sync_gens(env, Some(p));
        let dir = env.night_dir(&p.combo);
        let Some((n, out, parent)) = self.gens.as_mut().and_then(|l| l.start_training(&dir, now)) else {
            self.st = St::Idle;
            return;
        };
        let job = Job { combo: p.combo.clone(), parent_run: parent, out, logs: dir.join("logs"), gpu: s.gpu.clone(), minutes: s.learn_minutes };
        match env.learn_start(&job) {
            Ok(()) => {
                let from = self.gens.as_ref().map_or(0, |l| l.champion);
                env.log(&format!("night training: learning gen {n} from gen {from} ({})", job.out.display()));
                self.st = St::Learn { since: now, r#gen: Some(n) };
                self.doing = format!("Learning gen {n} from gen {from}");
            }
            Err(e) => {
                if let Some(l) = self.gens.as_mut() {
                    l.finish_training(n, Outcome::Failed(format!("could not start: {e}")), s.ab_episodes);
                }
                env.log(&format!("night training: could not start learning: {e}"));
                self.st = St::Idle;
            }
        }
        self.save_gens(env);
    }

    /// The learning process ended: a candidate goes on trial, else the champion drives on.
    fn finish_learn(&mut self, env: &mut dyn Env, s: &Settings, n: u32, end: LearnEnd) {
        let o = crate::mlgen::outcome(end.code, end.cycle, &end.last_line);
        let line = self.gens.as_mut().map(|l| l.finish_training(n, o, s.ab_episodes)).unwrap_or_default();
        env.log(&format!("night training: {line}"));
        self.save_gens(env);
        self.st = St::Idle;
    }

    /// The window is over: keep the night's summary.
    fn finish_night(&mut self, env: &mut dyn Env) {
        let Some(t) = self.tonight.take() else { return };
        let why = match &t.started {
            Some(_) => t.ended.clone().unwrap_or_else(|| "training hours are over".into()),
            None => t.blocked.as_deref().map(as_reason).unwrap_or_else(|| "it was never cleared to start".into()),
        };
        let best = |g: u32| t.best.iter().find(|b| b.0 == g).map(|b| b.1);
        let (from, to) = (t.start_gen, self.gens.as_ref().map(|l| l.champion));
        let gens = from.zip(to).map(|(a, b)| gens_text(a, b, best(a), best(b)));
        let mut text = summary_text(t.started.map(|s| s.1), self.episodes, gens.as_deref(), &why);
        if !t.miles.is_empty() {
            text.push_str(&format!(" · new: {}", t.miles.join(", ")));
        }
        let l = LastNight {
            night_ms: t.opened_ms,
            started_ms: t.started.map(|s| s.0),
            ended_ms: env.now_ms(),
            episodes: self.episodes,
            text,
            milestones: t.miles.clone(),
            why,
            gen_from: from,
            gen_to: to.filter(|_| from.is_some()),
            best_from_m: from.and_then(best),
            best_to_m: to.filter(|_| from.is_some()).and_then(best),
        };
        env.log(&format!("night training: last night: {}", l.text));
        env.save_last(&l);
    }

    /// Give the player their controls back once the night is over and AC closed.
    fn settle_controls(&mut self, env: &mut dyn Env, s: &Settings, plan: Option<&Plan>) {
        if !self.controls_owned || self.st != St::Idle {
            return;
        }
        let game = env.game();
        let cleared = plan.is_some() && may_start(s, env.local_min(), env.now_ms(), self.stopped_until, game.as_ref(), self.launched_ms, self.overtime()).is_ok();
        if cleared && !self.restore_first {
            return;
        }
        if game.as_ref().is_some_and(|g| g.game == "ac") {
            return; // AC reads its controls at start and acrl refuses while it runs: after it closes
        }
        if env.controls_applied() {
            // The flag is cleared only once they are back: a failure (AC or CM
            // still exiting after the quit) keeps it and tries again next tick.
            if let Err(e) = env.restore_controls() {
                if self.restore_err.as_deref() != Some(e.as_str()) {
                    env.log(&format!("night training: could not put AC's controls back yet (trying again): {e}"));
                    self.restore_err = Some(e);
                }
                return;
            }
            let again = if self.restore_err.take().is_some() { " (after retrying)" } else { "" };
            env.log(&format!("night training: AC's controls put back to the player's{again}"));
        } else {
            env.log("night training: AC's controls were changed since the night switched them: left as they are");
        }
        self.restore_first = false;
        self.restore_err = None;
        self.controls_owned = false;
        env.set_controls_owned(false);
    }

    pub fn active(&self) -> bool {
        self.st != St::Idle
    }

    /// Stop for tonight (the page's button): applied at the next tick.
    pub fn ask_stop(&mut self, reason: &str) {
        self.stop_asked = Some(reason.to_string());
    }

    fn ours_running(&self, env: &dyn Env) -> bool {
        env.game().is_some_and(|g| is_ours(&g, self.launched_ms))
    }

    /// No more episodes until the window's end.
    fn block_night(&mut self, s: &Settings, env: &mut dyn Env, reason: &str) {
        let (a, b) = s.window();
        let left = minutes_left(env.local_min(), a, b).max(1);
        self.stopped_until = Some(env.now_ms() + u64::from(left) * 60_000);
        self.stopped_reason = Some(reason.to_string());
        self.ended(reason);
        env.log(&format!("night training stopped for tonight: {reason}"));
    }

    /// Close the open episode with how it ended.
    fn close(&mut self, env: &mut dyn Env, s: &Settings, plan: &Plan, open: &Open, reason: &str, end: End) {
        let now = env.now_ms();
        let laps = if open.engaged { env.laps(&plan.combo, open.started_ms) } else { crate::mlmiles::Laps::default() };
        let lap = laps.best;
        let d = open.drive.as_ref();
        let e = Episode {
            id: 0,
            night_ms: self.night_ms.unwrap_or(open.started_ms),
            model: d.map_or_else(|| plan.model.clone(), |d| d.model.clone()),
            combo: plan.combo.clone(),
            started_ms: open.started_ms,
            ended_ms: now,
            end,
            end_label: end.label(),
            reason: reason.to_string(),
            engaged: open.engaged,
            distance_m: if open.engaged { env.distance_m(open.started_ms) } else { None },
            lap_ms: lap.map(|l| l.0),
            lap_valid: lap.map(|l| l.1),
            r#gen: d.map(|d| d.r#gen),
            seed: d.filter(|d| d.var.temp > 0.0).map(|d| d.var.seed),
            temp: d.map(|d| d.var.temp),
            handover_kmh: d.and_then(|d| d.var.handover_kmh),
            trial: d.is_some_and(|d| d.trial),
            laps: open.engaged.then_some(laps.count),
            lap_id: lap.map(|l| l.2),
            log_path: None,
            reset: Some(open.reset),
            reset_ms: open.drive.as_ref().and(open.reset_ms),
        };
        env.save(&e);
        self.reset_from = Some(now);
        self.episodes += 1;
        if e.engaged {
            for m in env.milestones(&plan.combo).into_iter().filter(|m| m.fresh) {
                env.log(&format!("night training: milestone: {}", m.text));
                if let Some(t) = self.tonight.as_mut() {
                    t.miles.push(m.label.clone());
                }
            }
        }
        if let (Some(d), Some(m)) = (d, e.distance_m.filter(|_| e.engaged)) {
            if let Some(t) = self.tonight.as_mut() {
                match t.best.iter_mut().find(|b| b.0 == d.r#gen) {
                    Some(b) => b.1 = b.1.max(m),
                    None => t.best.push((d.r#gen, m)),
                }
            }
        }
        if let (Some(d), true) = (d, counts_for_ab(end, e.engaged)) {
            let r = Result1 { var: d.var.clone(), distance_m: e.distance_m.unwrap_or(0.0), lap_ms: e.lap_ms };
            let verdict = self.gens.as_mut().and_then(|l| l.record(d.r#gen, r, s.ab_episodes));
            if let Some((g, ok, why)) = verdict {
                env.log(&format!("night training: gen {g} {}: {why}", if ok { "promoted" } else { "rejected" }));
            }
            self.save_gens(env);
        }
        self.last_end = Some(format!("{}: {reason}", end.label()));
        eprintln!("laptrace-server: night training episode {} ended ({}): {reason}", self.episodes, end.label());
    }

    /// A start that never drove: count it, and give up after K in a row.
    fn failed_start(&mut self, s: &Settings, env: &mut dyn Env) -> Next {
        self.fails += 1;
        if self.fails >= s.give_up_after {
            let why = format!("gave up after {} failed restarts in a row", self.fails);
            self.block_night(s, env, &why);
            Next::Rest
        } else {
            self.retry_at = Some(env.now_ms() + RETRY_MS);
            Next::Restart
        }
    }

    /// Leave the current state for `next`: stop the driver, quit AC.
    fn wind_down(&mut self, env: &mut dyn Env, next: Next) {
        let now = env.now_ms();
        match &self.st {
            St::Episode(_) => {
                self.st = St::Exit { since: now, next };
                return;
            }
            St::Exit { since, .. } => {
                self.st = St::Exit { since: *since, next };
                return;
            }
            St::Quit { since, forced, .. } => {
                self.st = St::Quit { since: *since, next, forced: *forced };
                return;
            }
            _ => {}
        }
        self.quit_or_idle(env, next);
    }

    fn quit_or_idle(&mut self, env: &mut dyn Env, next: Next) {
        let now = env.now_ms();
        if next == Next::Respawn {
            self.start_respawn(env);
            return;
        }
        if next != Next::Restart {
            // Stopping or learning: the next start is a fresh one, not a recovery.
            self.reset = Reset::Launch;
            self.reset_from = None;
        }
        let gone = if next == Next::Learn { St::Learn { since: now, r#gen: None } } else { St::Idle };
        let Some(l) = self.launched_ms else {
            self.st = gone;
            return;
        };
        // Also when another game hides it (rigbusy reports EVO over AC): only processes started with the launch.
        env.quit_game(l, false);
        // Also while only CM, Proton or the bridge are still exiting: the next start waits for them.
        if self.ours_running(env) || env.ac_open() {
            self.doing = match next {
                Next::Rest => "Quitting AC".into(),
                Next::Learn => "Quitting AC to learn".into(),
                _ => "Restarting AC: quitting it first".into(),
            };
            self.st = St::Quit { since: now, next, forced: false };
        } else {
            self.st = gone;
        }
    }

    /// The driver is gone: press Restart session in AC, or relaunch it when that cannot work.
    fn start_respawn(&mut self, env: &mut dyn Env) {
        let now = env.now_ms();
        if !self.ours_running(env) {
            self.reset = Reset::Relaunch;
            self.quit_or_idle(env, Next::Restart);
            return;
        }
        let away = env.car_now().zip(self.spawn).is_some_and(|(c, sp)| c.dist(sp) > mlrespawn::AWAY_M);
        match env.press_restart() {
            Ok(()) => {
                eprintln!("laptrace-server: night training: restart session pressed in AC");
                self.st = St::Respawn { since: now, away };
                self.doing = "Restarting the session in AC".into();
            }
            Err(e) => {
                env.log(&format!("night training: could not restart the session in AC ({e}): restarting AC"));
                self.reset = Reset::Fallback;
                self.quit_or_idle(env, Next::Restart);
            }
        }
    }

    /// Restart session was pressed: the car back at the spawn arms again; not back in time relaunches AC.
    fn respawn_wait(&mut self, env: &mut dyn Env, since: u64, away: bool) {
        let now = env.now_ms();
        let back = self.spawn.zip(env.car_now()).is_some_and(|(sp, c)| mlrespawn::back_at_start(sp, &c, away, now.saturating_sub(since)));
        if back {
            self.respawn_fails = 0;
            self.since_launch += 1;
            self.reset = Reset::InGame;
            self.st = St::Launch { since: now };
            self.doing = "Session restarted in AC: arming".into();
        } else if now.saturating_sub(since) > mlrespawn::WAIT_MS {
            self.respawn_fails += 1;
            let why = format!("the in-game restart did not bring the car back within {} s", mlrespawn::WAIT_MS / 1000);
            if self.respawn_fails >= mlrespawn::FAILS_OFF {
                env.log(&format!("night training: {why} ({} times in a row): only relaunching AC for the rest of the night", self.respawn_fails));
                self.respawn_off = Some(why);
            } else {
                env.log(&format!("night training: {why}: restarting AC"));
            }
            self.reset = Reset::Fallback;
            self.quit_or_idle(env, Next::Restart);
        }
    }

    /// Stop everything with `reason`; `night` = not again tonight.
    /// A generation is learning or on trial: the hours ending do not cut it off (the
    /// window is a preference, not a limit); the night ends once it is decided.
    fn overtime(&self) -> bool {
        matches!(self.st, St::Learn { .. } | St::Exit { next: Next::Learn, .. } | St::Quit { next: Next::Learn, .. })
            || self.gens.as_ref().is_some_and(|l| l.trial().is_some())
    }

    fn shut(&mut self, s: &Settings, env: &mut dyn Env, plan: Option<&Plan>, reason: &str, night: bool) {
        if night {
            self.block_night(s, env, reason);
        } else {
            self.stopped_reason = Some(reason.to_string());
            self.ended(reason);
        }
        if let St::Learn { r#gen, .. } = self.st.clone() {
            env.learn_stop();
            if let (Some(n), Some(l)) = (r#gen, self.gens.as_mut()) {
                l.finish_training(n, Outcome::Failed(format!("stopped: {reason}")), s.ab_episodes);
                env.log(&format!("night training: learning gen {n} stopped: {reason}"));
            }
            self.save_gens(env);
            self.st = St::Idle;
        }
        if let St::Episode(open) = self.st.clone() {
            env.stop_driver(&format!("night: {reason}"));
            if let Some(p) = plan {
                self.close(env, s, p, &open, reason, End::Stopped);
            }
        }
        self.wind_down(env, Next::Rest);
    }

    pub fn tick(&mut self, env: &mut dyn Env, s: &Settings, plan: Option<&Plan>) {
        let now = env.now_ms();
        let min = env.local_min();
        let (a, b) = s.window();
        if self.stopped_until.is_some_and(|u| now >= u) {
            self.stopped_until = None;
        }
        if s.enabled && in_window(min, a, b) && self.tonight.is_none() {
            self.tonight = Some(Tonight { opened_ms: now, ..Tonight::default() });
        }
        if !in_window(min, a, b) && !self.active() {
            self.finish_night(env);
            // A new night starts fresh.
            self.night_ms = None;
            self.fails = 0;
            self.episodes = 0;
            self.retry_at = None;
            self.respawn_off = None;
            self.respawn_fails = 0;
        }
        if self.rng == 0 {
            self.rng = now | 1;
        }
        self.sync_gens(env, plan);
        let running_states = !matches!(self.st, St::Idle | St::Exit { next: Next::Rest, .. } | St::Quit { next: Next::Rest, .. });
        if let Some(r) = self.stop_asked.take() {
            if running_states || self.active() {
                self.shut(s, env, plan, &r, true);
            } else {
                self.block_night(s, env, &r);
            }
        } else if running_states {
            let foreign = env.game().filter(|g| !is_ours(g, self.launched_ms));
            if !s.enabled {
                self.shut(s, env, plan, "turned off", false);
            } else if !in_window(min, a, b) && !self.overtime() {
                self.shut(s, env, plan, "training hours are over", false);
            } else if let Some(g) = foreign {
                let why = format!("{} started", crate::rigbusy::label(&g.game));
                self.shut(s, env, plan, &why, true);
            } else if plan.is_none() {
                self.shut(s, env, plan, "no AC model", false);
            }
        }

        self.settle_controls(env, s, plan);

        match self.st.clone() {
            St::Idle => self.idle(env, s, plan, now, min),
            St::Pad { since } => {
                let Some(p) = plan else {
                    self.st = St::Idle;
                    return;
                };
                if env.pad() {
                    self.launch(env, s, p);
                } else if now.saturating_sub(since) > PAD_WAIT_MS {
                    self.st = St::Idle;
                    self.doing = "The virtual pad would not start.".into();
                    self.block_night(s, env, "the virtual pad would not start");
                }
            }
            St::Launch { since } => {
                let Some(p) = plan.cloned() else { return };
                if env.live_combo().as_deref() == Some(p.combo.as_str()) {
                    let fresh = crate::mlgen::draw(&mut self.rng, s.explore);
                    let drive = match self.gens.as_ref() {
                        Some(l) => l.next_drive(s.ab_episodes, fresh),
                        None => Drive { model: p.model.clone(), r#gen: 0, var: fresh, trial: false },
                    };
                    let (reset, reset_ms) = (self.reset, self.reset_from.map(|f| now.saturating_sub(f)));
                    if reset.fresh_ac() {
                        // AC just put the car at the Hotlap spawn: where an in-game restart brings it back.
                        self.spawn = mlrespawn::spawn_of(env.car_now());
                        self.since_launch = 0;
                    }
                    self.reset = Reset::Relaunch; // until a recovery says otherwise
                    match env.arm(&drive.model, &drive.var) {
                        Ok(()) => {
                            let who = if drive.trial { format!("gen {} on trial", drive.r#gen) } else { format!("gen {}", drive.r#gen) };
                            self.doing = format!("Episode {} ({who}): waiting for the driver to take over", self.episodes + 1);
                            self.st = St::Episode(Open { started_ms: now, engaged: false, drive: Some(drive), reset, reset_ms });
                        }
                        Err(e) => {
                            let open = Open { started_ms: now, engaged: false, drive: Some(drive), reset, reset_ms };
                            let reason = format!("could not arm the RL driver: {e}");
                            self.close(env, s, &p, &open, &reason, End::StartFailed);
                            let next = self.failed_start(s, env);
                            self.quit_or_idle(env, next);
                        }
                    }
                } else if now.saturating_sub(since) > LIVE_WAIT_MS {
                    let open = Open { started_ms: since, engaged: false, drive: None, reset: self.reset, reset_ms: None };
                    if let Some(why) = env.steam_stall() {
                        // Every later -applaunch is ignored until somebody answers Steam: stop now.
                        self.close(env, s, &p, &open, &format!("AC did not reach the track in time: {why}"), End::StartFailed);
                        self.block_night(s, env, &why);
                        self.doing = format!("Stopped for tonight: {why}");
                        self.quit_or_idle(env, Next::Rest);
                    } else {
                        self.close(env, s, &p, &open, "AC did not reach the track in time", End::StartFailed);
                        let next = self.failed_start(s, env);
                        self.quit_or_idle(env, next);
                    }
                }
            }
            St::Episode(mut open) => {
                let Some(p) = plan.cloned() else { return };
                let d = env.driver();
                if d.engaged && !open.engaged {
                    open.engaged = true;
                    self.fails = 0; // back to driving: the recovery worked
                    self.doing = format!("Episode {}: driving", self.episodes + 1);
                }
                if !d.on {
                    let mut reason = d.reason.unwrap_or_else(|| "the driver stopped".into());
                    let mut end = classify(&reason);
                    if end == End::Time && !open.engaged {
                        end = End::NoTakeOver;
                    }
                    if open.engaged && !end.ends_night() {
                        if let Some(why) = env.never_moved(open.started_ms) {
                            reason = format!("{reason}; {why}");
                            end = End::PadNotRead;
                        }
                    }
                    self.close(env, s, &p, &open, &reason, end);
                    let next = if end == End::PadNotRead && open.reset == Reset::InGame {
                        // CSP may hold the car (start menu) after an in-game restart: relaunch instead, and only that tonight.
                        let why = "the car never moved after an in-game restart".to_string();
                        env.log(&format!("night training: {why}: relaunching AC, and only that for the rest of the night"));
                        self.respawn_off = Some(why);
                        self.reset = Reset::Fallback;
                        Next::Restart
                    } else if end == End::PadNotRead {
                        env.log(&format!("night training: {PAD_NOT_READ}: {reason}"));
                        self.block_night(s, env, PAD_NOT_READ);
                        Next::Rest
                    } else if end.ends_night() {
                        self.block_night(s, env, &reason);
                        Next::Rest
                    } else if !open.engaged {
                        self.failed_start(s, env)
                    } else {
                        Next::Restart
                    };
                    // Recover in AC when it can (mlrespawn.rs), else relaunch it.
                    let next = if next == Next::Restart && end != End::PadNotRead {
                        match mlrespawn::relaunch_instead(s.respawn, self.respawn_off.is_some(), end, self.spawn.is_some(), self.since_launch, s.relaunch_every) {
                            None => {
                                self.retry_at = None;
                                Next::Respawn
                            }
                            Some(r) => {
                                self.reset = r;
                                Next::Restart
                            }
                        }
                    } else {
                        next
                    };
                    // Phase 2: enough driven episodes of the champion -> learn (AC closed first).
                    let next = if matches!(next, Next::Restart | Next::Respawn) && self.gens.as_ref().is_some_and(|l| l.learn_due(s.learn_every)) { Next::Learn } else { next };
                    self.doing = match next {
                        Next::Rest if end == End::PadNotRead => format!("Stopping for tonight: {PAD_NOT_READ}"),
                        Next::Rest => format!("Stopping for tonight: {reason}"),
                        Next::Restart if self.reset == Reset::Scheduled => format!("Recovering ({}): relaunching AC after {} in-game restarts", end.label(), self.since_launch),
                        Next::Restart => format!("Recovering ({}): restarting AC", end.label()),
                        Next::Respawn => format!("Recovering ({}): restarting the session in AC", end.label()),
                        Next::Learn => format!("{} episodes driven: quitting AC to learn", s.learn_every),
                    };
                    self.st = St::Exit { since: now, next };
                } else {
                    if !open.engaged && now.saturating_sub(open.started_ms) > TAKE_OVER_MS {
                        env.stop_driver(&format!("did not take over within {} s", TAKE_OVER_MS / 1000));
                    }
                    self.st = St::Episode(open);
                }
            }
            St::Exit { since, next } => {
                if !env.driver().running || now.saturating_sub(since) > EXIT_WAIT_MS {
                    self.quit_or_idle(env, next);
                }
            }
            St::Quit { since, next, forced } => {
                // Gone means every AC and CM process (and the bridge waiting on them): the next launch refuses otherwise.
                let ours = self.ours_running(env);
                if !ours && !env.ac_open() {
                    self.st = if next == Next::Learn { St::Learn { since: now, r#gen: None } } else { St::Idle };
                    if next == Next::Rest {
                        self.doing = self.stopped_reason.clone().map_or("Stopped.".into(), |r| format!("Stopped: {r}"));
                    }
                } else if !forced && now.saturating_sub(since) > QUIT_WAIT_MS {
                    env.quit_game(self.launched_ms.unwrap_or(0), true);
                    self.st = St::Quit { since, next, forced: true };
                } else if now.saturating_sub(since) > 2 * QUIT_WAIT_MS {
                    self.st = St::Idle;
                    if ours {
                        self.block_night(s, env, "AC would not quit");
                        self.doing = "AC would not quit: stopped for tonight.".into();
                    } // else only a process the loop did not start is left: Idle waits for it before starting
                } else if !ours {
                    self.doing = "Waiting for AC and Content Manager to close".into();
                }
            }
            St::Learn { since, r#gen: None } => {
                if env.ac_open() || env.game().is_some() {
                    self.doing = "Waiting for AC to close before learning".into();
                    if now.saturating_sub(since) > 2 * QUIT_WAIT_MS {
                        self.st = St::Idle; // something still holds AC: drive on, learn after the next episodes
                    }
                } else {
                    self.start_learn(env, s, plan);
                }
            }
            St::Respawn { since, away } => self.respawn_wait(env, since, away),
            St::Learn { r#gen: Some(n), .. } => match env.learn_poll() {
                Some(end) => self.finish_learn(env, s, n, end),
                None => {
                    let from = self.gens.as_ref().map_or(0, |l| l.champion);
                    self.doing = match env.learn_line() {
                        Some(l) => format!("Learning gen {n} from gen {from}: {l}"),
                        None => format!("Learning gen {n} from gen {from}"),
                    };
                }
            },
        }
    }

    fn idle(&mut self, env: &mut dyn Env, s: &Settings, plan: Option<&Plan>, now: u64, min: u32) {
        let game = env.game();
        if game.as_ref().is_some_and(|g| is_ours(g, self.launched_ms)) && (self.stopped_until.is_some() || !s.enabled) {
            // Our AC is still up after a stop: quit it.
            self.quit_or_idle(env, Next::Rest);
            return;
        }
        if let Err(why) = may_start(s, min, now, self.stopped_until, game.as_ref(), self.launched_ms, self.overtime()) {
            let why = match (&self.stopped_reason, self.stopped_until) {
                (Some(r), Some(_)) => format!("Stopped for tonight: {r}"),
                _ => why,
            };
            self.block(env, why);
            return;
        }
        let Some(p) = plan else {
            self.block(env, "No AC model: train one first (the night loop drives AC only).".into());
            return;
        };
        if let Some(t) = self.retry_at.filter(|t| now < *t) {
            self.doing = format!("Restarting in {} s", (t - now).div_ceil(1000));
            return;
        }
        let d = env.driver();
        if d.on || d.running {
            self.block(env, "The RL driver is in use: waiting.".into());
            return;
        }
        if game.is_none() && env.ac_open() {
            // AC or CM still closing (or the bridge waiting on them): switching the controls and the launch would be refused.
            self.block(env, "Waiting for AC and Content Manager to close.".into());
            return;
        }
        if !env.controls_applied() {
            // Never while a game runs (AC reads its controls at start; the player may be in one).
            if game.is_some() || env.live_combo().is_some() {
                self.block(env, "AC's controls are not the laptrace RL ones and a game is running: waiting for it to close.".into());
                return;
            }
            if let Err(e) = env.apply_controls() {
                self.block(env, format!("Could not switch AC to the laptrace RL controls: {e}"));
                return;
            }
            self.controls_owned = true;
            env.set_controls_owned(true);
            env.log("night training: switched AC's controls to the laptrace RL preset (the player's are backed up, put back when the night ends)");
        }
        if let Err(e) = env.ac_ready(&p.combo) {
            self.block(env, e);
            return;
        }
        self.retry_at = None;
        if game.is_some() {
            // Our own AC still running (Rearm after a failed start found it): arm in it.
            self.reset = Reset::DriveOn;
            self.st = St::Launch { since: now };
            return;
        }
        if !env.pad() {
            env.pad_on();
            self.st = St::Pad { since: now };
            self.doing = "Starting the virtual pad (before AC)".into();
            return;
        }
        self.launch(env, s, p);
    }

    fn launch(&mut self, env: &mut dyn Env, s: &Settings, p: &Plan) {
        let now = env.now_ms();
        if self.night_ms.is_none() {
            self.reset = Reset::Launch;
            self.reset_from = None;
        }
        self.night_ms.get_or_insert(now);
        self.spawn = None;
        self.since_launch = 0;
        self.stopped_reason = None;
        match env.launch(&p.combo) {
            Ok(()) => {
                self.launched_ms = Some(now);
                self.last_block = None;
                let min = env.local_min();
                let champion = self.gens.as_ref().map(|l| l.champion);
                if let Some(t) = self.tonight.as_mut() {
                    t.started.get_or_insert((now, min));
                    if t.start_gen.is_none() {
                        t.start_gen = champion;
                    }
                }
                self.st = St::Launch { since: now };
                self.doing = format!("Starting AC: a Hotlap at {}", p.combo);
                eprintln!("laptrace-server: night training: starting AC for {}", p.combo);
            }
            Err(e) => {
                let open = Open { started_ms: now, engaged: false, drive: None, reset: self.reset, reset_ms: None };
                self.close(env, s, p, &open, &format!("could not start AC: {e}"), End::StartFailed);
                let next = self.failed_start(s, env);
                self.st = St::Idle;
                if next == Next::Rest {
                    self.doing = format!("Stopped for tonight: {}", self.stopped_reason.clone().unwrap_or_default());
                }
            }
        }
    }
}

// ------------------------------------------------------------------ the real world

struct RealEnv {
    app: crate::Shared,
}

impl RealEnv {
    fn conn(&self) -> Option<Connection> {
        crate::store::open(&self.app.db_path).ok()
    }

    /// The drive run log started with the episode at `since_ms`.
    fn run_log(&self, since_ms: u64) -> Option<PathBuf> {
        let dir = crate::mlruns::runs_dir(&self.app.db_path);
        let run = crate::mlruns::list(&dir)
            .into_iter()
            .filter(|r| r.mode == "drive" && r.started.is_some_and(|t| (t * 1000.0) as u64 + 3_000 >= since_ms))
            .min_by(|a, b| a.started.partial_cmp(&b.started).unwrap_or(std::cmp::Ordering::Equal))?;
        Some(dir.join(format!("{}.jsonl", run.id)))
    }

    fn models(&self) -> PathBuf {
        mlproc::procs().lock().unwrap().cfg.models.clone()
    }
}

/// nightlearn.py's process (one at a time) and the generation dir it writes.
fn learn_slot() -> &'static Mutex<Option<(mlproc::RunRef, PathBuf)>> {
    static L: OnceLock<Mutex<Option<(mlproc::RunRef, PathBuf)>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(None))
}

/// nightlearn.py's progress file (nightprogress.py) while it runs.
fn learn_progress() -> Option<String> {
    let dir = learn_slot().lock().unwrap().as_ref().map(|(_, out)| out.clone())?;
    std::fs::read_to_string(dir.join("progress.json")).ok()
}

/// Content Manager's or AC's own process names (file name, lower case).
fn is_ac_process(name: &str) -> bool {
    let n = name.trim().rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
    matches!(n.as_str(), "acs.exe" | "acs_x86.exe" | "assettocorsa.exe" | "content manager.exe" | "content manager safe.exe")
}

impl Env for RealEnv {
    fn now_ms(&self) -> u64 {
        crate::evolaunch::now_ms()
    }
    fn local_min(&self) -> u32 {
        let s = (self.now_ms() / 1000) as i64;
        crate::platform::local_time(s).map_or(0, |t| t.hour * 60 + t.min)
    }
    fn game(&self) -> Option<Game> {
        crate::rigbusy::running().map(|g| Game { game: g.game.to_string(), pid: g.pid, since_ms: g.since.map(|s| (s * 1000.0) as u64) })
    }
    fn live_combo(&self) -> Option<String> {
        let l = self.app.live.lock().unwrap();
        if !l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return None;
        }
        let st = l.statics.as_ref()?;
        Some(crate::rldemo::combo_id(l.game.map_or("ac", laptrace_proto::Game::name), &st.track, &st.track_config, &st.car))
    }
    fn pad(&self) -> bool {
        mlproc::procs().lock().unwrap().device()
    }
    fn pad_on(&mut self) {
        let mut p = mlproc::procs().lock().unwrap();
        p.pad.set(true);
        p.tick(std::time::Instant::now());
    }
    fn ac_ready(&self, combo: &str) -> Result<(), String> {
        crate::acrl::ready(&self.app, combo)
    }
    fn launch(&mut self, combo: &str) -> Result<(), String> {
        crate::acrl::launch_hotlap(&self.app, combo).map(|_| ())
    }
    fn steam_stall(&self) -> Option<String> {
        crate::steamlog::stall(crate::aclaunch::APP_ID)
    }
    fn ac_open(&self) -> bool {
        crate::aclaunch::ac_running()
    }
    fn never_moved(&self, since_ms: u64) -> Option<String> {
        never_moved(&crate::mlruns::read_detail(&self.run_log(since_ms)?)?)
    }
    fn quit_game(&mut self, launched_ms: u64, force: bool) {
        let sig = if force { crate::platform::SIGKILL } else { libc::SIGTERM };
        for p in crate::platform::processes() {
            let started = p.since.map(|s| (s * 1000.0) as u64);
            // A process whose start time is unknown is left alone: it may be the player's.
            if (is_ac_process(&p.name) || is_ac_process(p.arg0())) && started.is_some() && started_with(started, launched_ms) {
                eprintln!("laptrace-server: night training: quitting {} (pid {}){}", p.name, p.pid, if force { " by force" } else { "" });
                crate::platform::signal(p.pid, sig);
            }
        }
    }
    fn arm(&mut self, model: &str, var: &Variation) -> Result<(), String> {
        crate::mldrive::arm_with(Some(model.to_string()), EPISODE_S, true, &var.args()).map_err(|(_, e)| e)
    }
    fn driver(&self) -> Driver {
        let v = crate::mldrive::view_now();
        let running = {
            let p = mlproc::procs().lock().unwrap();
            p.live.running() && p.live.label.as_deref() == Some("drive")
        };
        Driver { on: v.phase != "off", engaged: v.engaged, reason: v.reason, running }
    }
    fn stop_driver(&mut self, reason: &str) {
        crate::mldrive::stop_now(reason);
    }
    fn distance_m(&self, since_ms: u64) -> Option<f64> {
        distance_of(&crate::mlruns::read_detail(&self.run_log(since_ms)?)?)
    }
    fn laps(&self, combo: &str, since_ms: u64) -> crate::mlmiles::Laps {
        self.conn().map(|c| crate::mlmiles::episode_laps(&c, combo, since_ms)).unwrap_or_default()
    }
    fn save(&mut self, e: &Episode) {
        let mut e = e.clone();
        // Phase 2: keep its drive log for learning and later analysis (the runs dir keeps only the newest 50).
        if let Some(src) = e.engaged.then(|| self.run_log(e.started_ms)).flatten() {
            let dir = crate::mlgen::night_dir(&self.models(), &e.combo).join("logs");
            let kept = dir.join(src.file_name().unwrap_or_default());
            match std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(&src, &kept)) {
                Ok(_) => e.log_path = Some(kept.display().to_string()),
                Err(err) => eprintln!("laptrace-server: night training: could not keep the drive log {}: {err}", src.display()),
            }
        }
        if let Some(c) = self.conn() {
            if let Err(err) = insert(&c, &e) {
                eprintln!("laptrace-server: night training: could not save the episode: {err}");
            }
        }
    }
    fn milestones(&mut self, combo: &str) -> Vec<crate::mlmiles::Milestone> {
        let Some(c) = self.conn() else { return Vec::new() };
        let found = crate::mlmiles::update(&c, combo).unwrap_or_else(|e| {
            eprintln!("laptrace-server: night training: milestones not updated: {e}");
            Vec::new()
        });
        crate::mlmiles::push(&c, &found);
        found
    }
    fn controls_applied(&self) -> bool {
        crate::acrl::applied(&self.app)
    }
    fn apply_controls(&mut self) -> Result<(), String> {
        crate::acrl::apply(&crate::acrl::Dirs::new(&self.app), crate::aclaunch::ac_running()).map(|w| {
            eprintln!("laptrace-server: AC controls: laptrace RL preset written by the night loop (backup {:?}, {:?})", w.backup, w.changed);
        })
    }
    fn restore_controls(&mut self) -> Result<(), String> {
        crate::acrl::restore(&crate::acrl::Dirs::new(&self.app), crate::aclaunch::ac_running()).map(|w| {
            eprintln!("laptrace-server: AC controls: backup {:?} restored by the night loop", w.backup);
        })
    }
    fn set_controls_owned(&mut self, on: bool) {
        if let Some(c) = self.conn() {
            if let Err(e) = crate::store::set_setting(&c, CONTROLS_KEY, if on { "1" } else { "0" }) {
                eprintln!("laptrace-server: night training: could not save the controls flag: {e}");
            }
        }
    }
    fn save_last(&mut self, l: &LastNight) {
        let Some(c) = self.conn() else { return };
        if let Err(e) = crate::store::set_setting(&c, LAST_KEY, &serde_json::to_string(l).unwrap_or_default()) {
            eprintln!("laptrace-server: night training: could not save the night's summary: {e}");
        }
        let n = crate::notify::load(&c);
        if !n.enabled || n.problem().is_some() {
            return;
        }
        let link = if n.link.trim().is_empty() { crate::notify::default_link(8420) } else { n.link.trim().to_string() };
        let m = crate::notify::Summary { title: "Night training".into(), body: format!("Last night: {}", l.text), click: format!("{}/#/ml-driver", link.trim_end_matches('/')), tags: "robot".into() };
        std::thread::spawn(move || {
            if let Err(e) = crate::notify::send(&n, &m) {
                eprintln!("laptrace-server: night training push not sent: {e}");
            }
        });
    }
    fn log(&mut self, line: &str) {
        eprintln!("laptrace-server: {line}");
    }
    fn gens_load(&self) -> Vec<Lineage> {
        self.conn().map(|c| crate::mlgen::load_all(&c)).unwrap_or_default()
    }
    fn gens_save(&mut self, all: &[Lineage]) {
        if let Some(c) = self.conn() {
            if let Err(e) = crate::mlgen::save_all(&c, all) {
                eprintln!("laptrace-server: night training: could not save the generations: {e}");
            }
        }
    }
    fn night_dir(&self, combo: &str) -> PathBuf {
        crate::mlgen::night_dir(&self.models(), combo)
    }
    fn learn_start(&mut self, job: &Job) -> Result<(), String> {
        let mut slot = learn_slot().lock().unwrap();
        if slot.as_ref().is_some_and(|(r, _)| r.lock().unwrap().poll()) {
            return Err("a learning process is already running".into());
        }
        let mut cfg = mlproc::procs().lock().unwrap().cfg.clone();
        cfg.prefix = vec!["-m".into(), "laptrace_ml.nightlearn".into()];
        let run = mlproc::spawn(&cfg, &job.args(&self.app.db_path))?;
        *slot = Some((run, job.out.clone()));
        Ok(())
    }
    fn learn_poll(&mut self) -> Option<LearnEnd> {
        let mut slot = learn_slot().lock().unwrap();
        let (run, out) = slot.as_ref()?;
        let end = {
            let mut r = run.lock().unwrap();
            if r.poll() {
                return None;
            }
            for l in r.lines.iter().rev().take(20) {
                eprintln!("laptrace-server: night training: learn | {l}");
            }
            LearnEnd {
                code: r.code,
                cycle: std::fs::read_to_string(out.join("cycle.json")).ok().and_then(|t| serde_json::from_str(&t).ok()),
                last_line: r.last_line().unwrap_or_default().to_string(),
            }
        };
        *slot = None;
        Some(end)
    }
    fn learn_line(&self) -> Option<String> {
        let slot = learn_slot().lock().unwrap();
        let (run, _) = slot.as_ref()?;
        let r = run.lock().unwrap();
        r.last_line().map(|l| l.chars().take(140).collect())
    }
    fn learn_stop(&mut self) {
        if let Some((run, _)) = learn_slot().lock().unwrap().take() {
            mlproc::stop(&run, libc::SIGTERM, Duration::from_secs(10));
        }
    }
    fn car_now(&self) -> Option<CarNow> {
        let l = self.app.live.lock().unwrap();
        if !l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return None;
        }
        let (g, p) = (l.graphics.as_ref()?, l.physics.as_ref()?);
        Some(CarNow { x: f64::from(g.coords[0]), z: f64::from(g.coords[2]), kmh: f64::from(p.speed_kmh) })
    }
    fn press_restart(&mut self) -> Result<(), String> {
        if !mlproc::procs().lock().unwrap().device() {
            return Err("the virtual pad is not running".into());
        }
        // AC read its controls when it started, and the loop writes them only while it is closed.
        if !crate::acrl::applied(&self.app) {
            return Err("AC's controls have no restart button (they are not the current laptrace RL preset)".into());
        }
        mlrespawn::press(mlrespawn::BUTTON_RTHUMB)
    }
}

/// The model to drive: the one in the settings if it is listed, else the newest AC model.
/// Automatic never picks a night generation (`night/` under the models dir): those drive as
/// generations of the base they came from, or when picked by hand.
pub fn plan_of(s: &Settings, models: &[mlproc::Model]) -> Option<Plan> {
    let ac = |m: &&mlproc::Model| m.combo.starts_with("ac-");
    let m = match s.model.as_deref().filter(|m| !m.is_empty()) {
        Some(want) => models.iter().filter(ac).find(|m| m.path == want),
        None => models.iter().filter(ac).filter(|m| m.dir != "night").max_by_key(|m| m.mtime),
    }?;
    Some(Plan { model: m.path.clone(), combo: m.combo.clone() })
}

fn night() -> &'static Mutex<Night> {
    static N: OnceLock<Mutex<Night>> = OnceLock::new();
    N.get_or_init(|| Mutex::new(Night::default()))
}

/// The loop's thread.
fn spawn(app: crate::Shared) {
    std::thread::spawn(move || {
        let mut env = RealEnv { app };
        night().lock().unwrap().recover(env.conn().is_some_and(|c| controls_owned(&c)));
        let mut models: (std::time::Instant, Vec<mlproc::Model>) = (std::time::Instant::now() - Duration::from_secs(3600), Vec::new());
        loop {
            let s = env.conn().map(|c| load(&c)).unwrap_or_default();
            let mut n = night().lock().unwrap();
            if s.enabled || n.wants_tick() {
                if models.0.elapsed() > Duration::from_secs(60) {
                    let root = mlproc::procs().lock().unwrap().cfg.models.clone();
                    models = (std::time::Instant::now(), mlproc::list_models(&root));
                }
                let plan = plan_of(&s, &models.1);
                n.tick(&mut env, &s, plan.as_ref());
            } else {
                n.doing = "Off.".into();
            }
            drop(n);
            std::thread::sleep(TICK);
        }
    });
}

// ------------------------------------------------------------------ HTTP

#[derive(Serialize)]
struct Page {
    settings: Settings,
    night: View,
    /// AC models to pick from: (path, label).
    models: Vec<(String, String)>,
    /// The model it would drive now.
    plan: Option<String>,
    /// The loop runs in this server (real server, real-car driving on).
    runs_here: bool,
    /// The last finished night.
    last_night: Option<LastNight>,
    /// Phase 2: the generations of the model it drives (mlgen.rs).
    gens: Option<crate::mlgen::GenView>,
    /// The milestones of the combo it drives (mlmiles.rs), in the order they were hit.
    milestones: Vec<crate::mlmiles::Milestone>,
}

/// The generations of `plan`'s model: the loop's own when it holds them, else the stored ones.
fn gens_view(conn: Option<&Connection>, s: &Settings, plan: Option<&Plan>) -> Option<crate::mlgen::GenView> {
    let p = plan?;
    let mine = night().lock().unwrap().gens().filter(|l| l.base == p.model).cloned();
    let l = mine.or_else(|| conn.map(crate::mlgen::load_all).and_then(|all| all.into_iter().find(|l| l.base == p.model)))?;
    Some(crate::mlgen::view(&l, s.learn_every, s.ab_episodes))
}

fn page(db: &Path) -> Page {
    let conn = crate::store::open(db).ok();
    let s = conn.as_ref().map(load).unwrap_or_default();
    let last_night = conn.as_ref().and_then(load_last);
    let root = mlproc::procs().lock().unwrap().cfg.models.clone();
    let models = mlproc::list_models(&root);
    let plan = plan_of(&s, &models);
    let gens = gens_view(conn.as_ref(), &s, plan.as_ref());
    let milestones = conn.as_ref().zip(plan.as_ref()).map(|(c, p)| crate::mlmiles::list(c, Some(&p.combo))).unwrap_or_default();
    let plan = plan.map(|p| p.model);
    let mut night = night().lock().unwrap().view();
    if !s.enabled && night.state == "waiting" {
        night.state = "off";
    }
    let eps = if night.night_ms.is_some() { conn.as_ref().and_then(|c| list(c, 40).ok()).unwrap_or_default() } else { vec![] };
    night.progress = crate::mlprogress::build(&crate::mlprogress::Inputs {
        state: night.state,
        doing: &night.doing,
        gens: gens.as_ref(),
        learn_every: s.learn_every,
        learn_file: if night.state == "learning" { learn_progress() } else { None },
        night_ms: night.night_ms,
        eps: &eps,
        now_ms: crate::evolaunch::now_ms(),
    });
    Page {
        settings: s,
        night,
        models: models.into_iter().filter(|m| m.combo.starts_with("ac-")).map(|m| (m.path, format!("{} · {}", m.combo, m.dir))).collect(),
        plan,
        runs_here: RUNS_HERE.get().copied().unwrap_or(false),
        last_night,
        gens,
        milestones,
    }
}

/// The night loop is starting AC, driving or recovering (launcher.rs: the pit
/// wall must not open and take the game's focus, #357).
pub fn busy_now() -> bool {
    night().lock().unwrap().active()
}

static RUNS_HERE: OnceLock<bool> = OnceLock::new();

/// main.rs hook: start the loop's thread when it may run here.
pub fn init(app: crate::Shared, real_server: bool) {
    let on = std::env::var("LAPTRACE_MLNIGHT").map_or(real_server, |v| v == "on") && crate::realdriver::enabled();
    let _ = RUNS_HERE.set(on);
    if on {
        spawn(app);
    }
}

type Err = (StatusCode, String);

async fn view_http(State(app): State<crate::Shared>) -> Result<Json<Page>, Err> {
    tokio::task::spawn_blocking(move || Json(page(&app.db_path))).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn settings_http(State(app): State<crate::Shared>, Json(s): Json<Settings>) -> Result<Json<Page>, Err> {
    s.check().map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    tokio::task::spawn_blocking(move || {
        let c = crate::store::open(&app.db_path).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        save(&c, &s).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        if s.enabled {
            // Turning it on again clears a stop for tonight.
            let mut n = night().lock().unwrap();
            n.stopped_until = None;
            n.stopped_reason = None;
            n.fails = 0;
        }
        Ok(Json(page(&app.db_path)))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

#[derive(Deserialize)]
struct ChampionBody {
    r#gen: u32,
}

/// Drive generation N from now on (a rollback to the base or an earlier promoted one).
async fn champion_http(State(app): State<crate::Shared>, Json(b): Json<ChampionBody>) -> Result<Json<Page>, Err> {
    tokio::task::spawn_blocking(move || {
        let c = crate::store::open(&app.db_path).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let s = load(&c);
        let root = mlproc::procs().lock().unwrap().cfg.models.clone();
        let plan = plan_of(&s, &mlproc::list_models(&root));
        let mut env = RealEnv { app: app.clone() };
        night().lock().unwrap().set_champion(&mut env, plan.as_ref(), b.r#gen).map_err(|e| (StatusCode::CONFLICT, e))?;
        Ok(Json(page(&app.db_path)))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

async fn stop_http(State(app): State<crate::Shared>) -> Result<Json<Page>, Err> {
    night().lock().unwrap().ask_stop("Stop pressed for tonight");
    view_http(State(app)).await
}

#[derive(Serialize)]
struct Episodes {
    episodes: Vec<Episode>,
    /// Phase 2: the generations of the model the loop drives (or would).
    gens: Vec<crate::mlgen::Gen>,
    /// Every combo's milestones (mlmiles.rs): the chart marks those of the episodes it shows.
    milestones: Vec<crate::mlmiles::Milestone>,
}

async fn episodes_http(State(app): State<crate::Shared>) -> Result<Json<Episodes>, Err> {
    tokio::task::spawn_blocking(move || {
        let c = crate::store::open(&app.db_path).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let s = load(&c);
        let root = mlproc::procs().lock().unwrap().cfg.models.clone();
        let plan = plan_of(&s, &mlproc::list_models(&root));
        let gens = gens_view(Some(&c), &s, plan.as_ref()).map(|v| v.gens).unwrap_or_default();
        let milestones = crate::mlmiles::list(&c, None);
        list(&c, 500).map(|episodes| Json(Episodes { episodes, gens, milestones })).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// The loop's settings and switch (real-car driving only, realdriver.rs GATED).
pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/mlnight", get(view_http))
        .route("/api/mlnight/settings", put(settings_http))
        .route("/api/mlnight/stop", post(stop_http))
        .route("/api/mlnight/champion", post(champion_http))
}

/// The episode log and its export: read-only, kept without the feature like the Runs list.
pub fn episode_routes() -> Router<crate::Shared> {
    Router::new().route("/api/mlnight/episodes", get(episodes_http)).route("/api/mlnight/export", get(crate::mlmiles::export_http))
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    const COMBO: &str = "ac-road_america-default-ks_mazda_mx5_cup";
    const MODEL: &str = "/m/2026-12-04/ac-road_america-default-ks_mazda_mx5_cup.rl.pt";

    fn plan() -> Plan {
        Plan { model: MODEL.into(), combo: COMBO.into() }
    }

    fn on() -> Settings {
        Settings { enabled: true, ..Settings::default() }
    }

    /// A PC in memory: AC loads when launched, the driver does what the test says.
    struct Fake {
        t: u64,
        min: u32,
        game: Option<Game>,
        live: Option<String>,
        pad: bool,
        ready: Result<(), String>,
        launches: u32,
        launch_err: Option<String>,
        /// AC on track this long after a launch (None: never).
        load_ms: Option<u64>,
        launched_at: Option<u64>,
        quits: Vec<bool>,
        /// AC ignores SIGTERM.
        stubborn: bool,
        arms: u32,
        arm_err: Option<String>,
        driver: Driver,
        stops: Vec<String>,
        saved: Vec<Episode>,
        distance: Option<f64>,
        /// controls.ini holds the RL preset.
        controls: bool,
        apply_err: Option<String>,
        applies: u32,
        restores: u32,
        /// The persisted "the loop switched them" flag.
        owned: Option<bool>,
        lasts: Vec<LastNight>,
        logs: Vec<String>,
        /// AC survives even SIGKILL.
        unkillable: bool,
        /// Steam waits for a click: AC never starts.
        steam_wait: Option<String>,
        /// restore_controls fails this many more times first.
        restore_fails: u32,
        /// After AC quits, CM, the bridge and Proton linger until this time (the launch refuses meanwhile).
        closing_until: Option<u64>,
        /// How long they linger after a quit.
        linger_ms: u64,
        /// The run log says the car never moved.
        never: Option<String>,
        /// What each arm drove: (model, variation).
        armed: Vec<(String, Variation)>,
        /// The stored generations (setting mlnight_gens).
        lineages: Vec<Lineage>,
        /// Learning: the jobs started, the result after `learn_polls` polls, a refusal.
        jobs: Vec<Job>,
        learn_result: Option<LearnEnd>,
        learn_polls: u32,
        learn_running: bool,
        learn_stops: u32,
        /// Distance per episode, in turn (else `distance`).
        distances: Vec<f64>,
        /// Laps per episode, in turn (else none).
        lap_runs: Vec<crate::mlmiles::Laps>,
        /// The stored milestones and what detection reads (the player's PB, the track's length).
        miles: Vec<crate::mlmiles::Milestone>,
        miles_ctx: crate::mlmiles::Ctx,
        /// Telemetry has the car's position (else car_now is None: no in-game restart).
        car_on: bool,
        car: Option<CarNow>,
        /// Restart session presses, a refusal, and how long until the car is back (None: never).
        presses: u32,
        press_err: Option<String>,
        respawn_ms: Option<u64>,
        respawn_at: Option<u64>,
    }

    const SPAWN: (f64, f64) = (-310.0, 120.0);

    impl Fake {
        fn new() -> Fake {
            Fake {
                t: 1_000_000,
                min: 90, // 01:30
                game: None,
                live: None,
                pad: true,
                ready: Ok(()),
                launches: 0,
                launch_err: None,
                load_ms: Some(30_000),
                launched_at: None,
                quits: Vec::new(),
                stubborn: false,
                arms: 0,
                arm_err: None,
                driver: Driver::default(),
                stops: Vec::new(),
                saved: Vec::new(),
                distance: Some(812.0),
                controls: false,
                apply_err: None,
                applies: 0,
                restores: 0,
                owned: None,
                lasts: Vec::new(),
                logs: Vec::new(),
                unkillable: false,
                steam_wait: None,
                restore_fails: 0,
                closing_until: None,
                linger_ms: 0,
                never: None,
                armed: Vec::new(),
                lineages: Vec::new(),
                jobs: Vec::new(),
                learn_result: None,
                learn_polls: 0,
                learn_running: false,
                learn_stops: 0,
                distances: Vec::new(),
                lap_runs: Vec::new(),
                miles: Vec::new(),
                miles_ctx: crate::mlmiles::Ctx::default(),
                car_on: false,
                car: None,
                presses: 0,
                press_err: None,
                respawn_ms: Some(1_500),
                respawn_at: None,
            }
        }

        /// The car stopped somewhere off the track, far from the spawn.
        fn car_off(&mut self) {
            self.car = Some(CarNow { x: SPAWN.0 + 70.0, z: SPAWN.1 + 9.0, kmh: 0.0 });
        }

        fn blocks(&self) -> usize {
            self.logs.iter().filter(|l| l.contains("not starting")).count()
        }

        fn advance(&mut self, ms: u64) {
            self.t += ms;
            if let (Some(at), Some(load)) = (self.launched_at, self.load_ms) {
                if self.t >= at + load && self.game.as_ref().is_some_and(|g| g.game == "ac") {
                    if self.live.is_none() && self.car_on {
                        self.car = Some(CarNow { x: SPAWN.0, z: SPAWN.1, kmh: 0.0 }); // AC's Hotlap spawn
                    }
                    self.live = Some(COMBO.into());
                }
            }
            if self.respawn_at.is_some_and(|r| self.t >= r) {
                self.respawn_at = None;
                self.car = Some(CarNow { x: SPAWN.0 + 0.4, z: SPAWN.1 - 0.2, kmh: 0.0 });
            }
        }

        /// The driver ends the episode with `reason` (the switch off, the process gone).
        fn driver_off(&mut self, reason: &str) {
            self.driver = Driver { on: false, engaged: false, reason: Some(reason.into()), running: false };
        }
    }

    impl Env for Fake {
        fn now_ms(&self) -> u64 {
            self.t
        }
        fn local_min(&self) -> u32 {
            self.min
        }
        fn game(&self) -> Option<Game> {
            self.game.clone()
        }
        fn live_combo(&self) -> Option<String> {
            self.live.clone()
        }
        fn pad(&self) -> bool {
            self.pad
        }
        fn pad_on(&mut self) {
            self.pad = true;
        }
        fn ac_ready(&self, _combo: &str) -> Result<(), String> {
            if !self.controls {
                return Err("AC: use the laptrace RL controls first (RL driver → Setup → AC controls).".into());
            }
            self.ready.clone()
        }
        fn launch(&mut self, _combo: &str) -> Result<(), String> {
            if let Some(e) = &self.launch_err {
                return Err(e.clone());
            }
            if self.ac_open() {
                return Err("AC or Content Manager is running. Close it first.".into()); // write_hotlap's refusal
            }
            self.launches += 1;
            if self.steam_wait.is_some() {
                return Ok(()); // steam -applaunch returns; nothing starts
            }
            self.launched_at = Some(self.t);
            self.game = Some(Game { game: "ac".into(), pid: 4000 + self.launches, since_ms: Some(self.t + 500) });
            Ok(())
        }
        fn steam_stall(&self) -> Option<String> {
            self.steam_wait.as_deref().map(crate::steamlog::message)
        }
        fn ac_open(&self) -> bool {
            self.game.as_ref().is_some_and(|g| g.game == "ac") || self.closing_until.is_some_and(|u| self.t < u)
        }
        fn never_moved(&self, _since_ms: u64) -> Option<String> {
            self.never.clone()
        }
        fn quit_game(&mut self, _launched_ms: u64, force: bool) {
            self.quits.push(force);
            if !self.unkillable && (force || !self.stubborn) && self.game.as_ref().is_some_and(|g| g.game == "ac") {
                self.game = None;
                self.live = None;
                self.car = None;
                self.respawn_at = None;
                self.launched_at = None;
                self.closing_until = Some(self.t + self.linger_ms);
            }
        }
        fn arm(&mut self, model: &str, var: &Variation) -> Result<(), String> {
            if let Some(e) = &self.arm_err {
                return Err(e.clone());
            }
            self.armed.push((model.to_string(), var.clone()));
            self.arms += 1;
            self.driver = Driver { on: true, engaged: false, reason: None, running: true };
            Ok(())
        }
        fn driver(&self) -> Driver {
            self.driver.clone()
        }
        fn stop_driver(&mut self, reason: &str) {
            self.stops.push(reason.into());
            self.driver_off(reason);
        }
        fn distance_m(&self, _since_ms: u64) -> Option<f64> {
            self.distances.get(self.saved.len()).copied().or(self.distance)
        }
        fn laps(&self, _combo: &str, _since_ms: u64) -> crate::mlmiles::Laps {
            self.lap_runs.get(self.saved.len()).copied().unwrap_or_default()
        }
        fn save(&mut self, e: &Episode) {
            let mut e = e.clone();
            e.id = self.saved.len() as i64 + 1;
            self.saved.push(e);
        }
        fn milestones(&mut self, combo: &str) -> Vec<crate::mlmiles::Milestone> {
            let have: Vec<crate::mlmiles::Kind> = self.miles.iter().map(|m| m.kind).collect();
            let hist: Vec<Episode> = self.saved.iter().filter(|e| e.combo == combo).cloned().collect();
            let found: Vec<crate::mlmiles::Milestone> = crate::mlmiles::detect(&hist, &self.miles_ctx, &have)
                .into_iter()
                .map(|h| crate::mlmiles::Milestone {
                    id: 0,
                    combo: combo.into(),
                    kind: h.kind,
                    label: h.kind.label().into(),
                    text: crate::mlmiles::text_of(h.kind, h.value, hist[h.ep].r#gen, self.miles_ctx.pb_ms),
                    episode_id: hist[h.ep].id,
                    r#gen: hist[h.ep].r#gen,
                    model: hist[h.ep].model.clone(),
                    at_ms: hist[h.ep].ended_ms,
                    value: h.value,
                    pb_ms: None,
                    lap_id: None,
                    log_path: None,
                    video_id: None,
                    fresh: h.ep + 1 == hist.len(),
                })
                .collect();
            self.miles.extend(found.iter().cloned());
            found
        }
        fn controls_applied(&self) -> bool {
            self.controls
        }
        fn apply_controls(&mut self) -> Result<(), String> {
            assert!(self.game.is_none(), "applied while a game runs");
            if let Some(e) = &self.apply_err {
                return Err(e.clone());
            }
            self.applies += 1;
            self.controls = true;
            Ok(())
        }
        fn restore_controls(&mut self) -> Result<(), String> {
            assert!(!self.game.as_ref().is_some_and(|g| g.game == "ac"), "restored while AC runs");
            if self.restore_fails > 0 {
                self.restore_fails -= 1;
                return Err("AC or Content Manager is running. Close it first.".into());
            }
            self.restores += 1;
            self.controls = false;
            Ok(())
        }
        fn set_controls_owned(&mut self, on: bool) {
            self.owned = Some(on);
        }
        fn save_last(&mut self, l: &LastNight) {
            self.lasts.push(l.clone());
        }
        fn log(&mut self, line: &str) {
            self.logs.push(line.to_string());
        }
        fn gens_load(&self) -> Vec<Lineage> {
            self.lineages.clone()
        }
        fn gens_save(&mut self, all: &[Lineage]) {
            self.lineages = all.to_vec();
        }
        fn night_dir(&self, combo: &str) -> PathBuf {
            PathBuf::from("/m/night").join(combo)
        }
        fn learn_start(&mut self, job: &Job) -> Result<(), String> {
            assert!(!self.ac_open(), "learning while AC runs");
            assert!(self.game.is_none(), "learning while a game runs");
            self.jobs.push(job.clone());
            self.learn_running = true;
            Ok(())
        }
        fn learn_poll(&mut self) -> Option<LearnEnd> {
            if !self.learn_running {
                return None;
            }
            if self.learn_polls > 0 {
                self.learn_polls -= 1;
                return None;
            }
            self.learn_running = false;
            self.learn_result.take()
        }
        fn learn_line(&self) -> Option<String> {
            self.learn_running.then(|| "PPO update 12".to_string())
        }
        fn learn_stop(&mut self) {
            self.learn_stops += 1;
            self.learn_running = false;
        }
        fn car_now(&self) -> Option<CarNow> {
            self.live.as_ref().and(self.car)
        }
        fn press_restart(&mut self) -> Result<(), String> {
            assert!(!self.driver.running, "pressed while the driver still drives");
            self.presses += 1;
            if let Some(e) = &self.press_err {
                return Err(e.clone());
            }
            self.respawn_at = self.respawn_ms.map(|ms| self.t + ms);
            Ok(())
        }
    }

    fn tick(n: &mut Night, f: &mut Fake, s: &Settings, ms: u64) {
        f.advance(ms);
        n.tick(f, s, Some(&plan()));
    }

    /// Ticks until AC is on track and the driver armed.
    fn to_episode(n: &mut Night, f: &mut Fake, s: &Settings) {
        for _ in 0..400 {
            tick(n, f, s, 1000);
            if matches!(n.st, St::Episode(_)) {
                return;
            }
        }
        panic!("no episode: {:?} / {}", n.st, n.doing);
    }

    fn engage(n: &mut Night, f: &mut Fake, s: &Settings) {
        f.driver.engaged = true;
        tick(n, f, s, 1000);
        assert_eq!(n.view().state, "driving");
    }

    #[test]
    fn hours_cross_midnight() {
        let (a, b) = (parse_hm("23:30").unwrap(), parse_hm("02:00").unwrap());
        assert!(in_window(23 * 60 + 45, a, b));
        assert!(in_window(30, a, b));
        assert!(!in_window(120, a, b));
        assert!(!in_window(12 * 60, a, b));
        assert_eq!(minutes_left(23 * 60 + 45, a, b), 135);
        assert_eq!(minutes_left(12 * 60, a, b), 0);
        let (a, b) = (60, 420);
        assert!(in_window(60, a, b) && in_window(419, a, b));
        assert!(!in_window(420, a, b) && !in_window(59, a, b));
        assert_eq!(parse_hm("24:00"), None);
        assert_eq!(parse_hm("7:05"), Some(425));
    }

    #[test]
    fn settings_default_off_one_to_seven() {
        let s = Settings::default();
        assert!(!s.enabled);
        assert_eq!((s.start.as_str(), s.end.as_str()), ("01:00", "07:00"));
        assert!(s.check().is_ok());
        assert!(Settings { end: "01:00".into(), ..s.clone() }.check().is_err());
        assert!(Settings { start: "1am".into(), ..s.clone() }.check().is_err());
        assert!(Settings { give_up_after: 0, ..s }.check().is_err());
        // Old or partial JSON reads with defaults.
        let p: Settings = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert!(p.enabled && p.give_up_after == 3);
    }

    #[test]
    fn window_gating_time_rigbusy_and_foreign_game() {
        let s = on();
        let now = 1_000_000;
        assert!(may_start(&s, 90, now, None, None, None, false).is_ok());
        assert_eq!(may_start(&Settings::default(), 90, now, None, None, None, false).unwrap_err(), "Off.");
        assert!(may_start(&s, 8 * 60, now, None, None, None, false).unwrap_err().contains("Waiting for 01:00"));
        assert!(may_start(&s, 90, now, Some(now + 1), None, None, false).unwrap_err().contains("Stopped for tonight"));
        assert!(may_start(&s, 90, now, Some(now), None, None, false).is_ok());
        // A game the player started (rigbusy): wait. The loop's own AC: fine.
        let evo = Game { game: "evo".into(), pid: 9, since_ms: Some(now - 10_000) };
        assert!(may_start(&s, 90, now, None, Some(&evo), None, false).unwrap_err().contains("AC EVO is running"));
        assert!(may_start(&s, 90, now, None, Some(&evo), Some(now - 60_000), false).is_err());
        let ac_mine = Game { game: "ac".into(), pid: 9, since_ms: Some(now - 50_000) };
        assert!(may_start(&s, 90, now, None, Some(&ac_mine), Some(now - 60_000), false).is_ok());
        // An AC that was already running before the loop's launch is not its own.
        let ac_his = Game { game: "ac".into(), pid: 9, since_ms: Some(now - 600_000) };
        assert!(may_start(&s, 90, now, None, Some(&ac_his), Some(now - 60_000), false).is_err());
        assert!(may_start(&s, 90, now, None, Some(&ac_his), None, false).is_err());
    }

    #[test]
    fn idle_outside_hours_and_with_a_foreign_game() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.min = 12 * 60;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.launches, 0);
        assert!(n.doing.contains("Waiting for 01:00"));
        f.min = 90;
        f.game = Some(Game { game: "evo".into(), pid: 7, since_ms: Some(1) });
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.launches, 0);
        assert!(n.doing.contains("AC EVO is running"), "{}", n.doing);
        f.game = None;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.launches, 1);
        assert_eq!(n.view().state, "starting");
    }

    #[test]
    fn pad_first_then_ac() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.pad = false;
        tick(&mut n, &mut f, &s, 1000);
        assert!(f.pad);
        assert_eq!(f.launches, 0);
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.launches, 1);
    }

    #[test]
    fn ac_not_ready_waits_and_says_why() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.ready = Err("AC: use the laptrace RL controls first".into());
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.launches, 0);
        assert!(n.doing.contains("laptrace RL controls"));
    }

    // ---------------------------------------------------------------- AC's controls (night 1 ran 0 episodes)

    /// To an engaged episode with the controls switched by the loop.
    fn switched_and_driving(n: &mut Night, f: &mut Fake, s: &Settings) {
        assert!(!f.controls, "the player's wheel preset");
        to_episode(n, f, s);
        engage(n, f, s);
        assert_eq!((f.applies, f.owned), (1, Some(true)));
        assert!(n.view().controls_switched);
    }

    /// Tick until idle with the controls back (or panic).
    fn until_restored(n: &mut Night, f: &mut Fake, s: &Settings) {
        for _ in 0..120 {
            tick(n, f, s, 1000);
            if f.restores > 0 {
                break;
            }
        }
        assert_eq!(f.restores, 1, "{} / {:?}", n.doing, n.st);
        assert!(!f.controls);
        assert_eq!(f.owned, Some(false));
        assert!(!n.view().controls_switched);
    }

    #[test]
    fn switches_the_controls_at_night_start_and_puts_them_back_when_hours_are_over() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        switched_and_driving(&mut n, &mut f, &s);
        f.min = 7 * 60;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.restores, 0, "not while AC runs");
        until_restored(&mut n, &mut f, &s);
        assert!(f.game.is_none());
        // A recovery inside the night keeps them: only the night's end restores.
        let mut n = Night::default();
        let mut f = Fake::new();
        switched_and_driving(&mut n, &mut f, &s);
        f.driver_off("driver: off track: four wheels out");
        tick(&mut n, &mut f, &s, 1000);
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.launches, f.applies, f.restores), (2, 1, 0));
    }

    #[test]
    fn puts_the_controls_back_on_every_end_of_the_night() {
        type Ender = fn(&mut Night, &mut Fake, &mut Settings);
        let cases: [(&str, Ender); 5] = [
            ("stop", |n, _f, _s| n.ask_stop("Stop pressed for tonight")),
            ("real input", |_n, f, _s| f.driver_off("driver: real input: axis 0 on Gudsen MOZA R9 Base")),
            ("turned off", |_n, _f, s| s.enabled = false),
            ("hours over", |_n, f, _s| f.min = 7 * 60 + 5),
            ("give up", |_n, f, s| {
                s.give_up_after = 1;
                f.driver_off("driver: did not take over within 90 s: hands off");
            }),
        ];
        for (name, end) in cases {
            let mut s = on();
            let mut n = Night::default();
            let mut f = Fake::new();
            if name == "give up" {
                to_episode(&mut n, &mut f, &s);
                assert_eq!(f.applies, 1);
            } else {
                switched_and_driving(&mut n, &mut f, &s);
            }
            end(&mut n, &mut f, &mut s);
            f.advance(1000);
            if s.enabled || n.wants_tick() {
                n.tick(&mut f, &s, Some(&plan()));
            }
            for _ in 0..120 {
                f.advance(1000);
                assert!(s.enabled || n.wants_tick(), "{name}: the thread must keep ticking while it owes the controls");
                n.tick(&mut f, &s, Some(&plan()));
                if f.restores > 0 {
                    break;
                }
            }
            assert_eq!(f.restores, 1, "{name}: {}", n.doing);
            assert!(!f.controls && f.owned == Some(false), "{name}");
            assert!(f.game.is_none(), "{name}");
        }
    }

    #[test]
    fn ac_that_would_not_quit_gets_the_controls_back_once_it_closes() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.unkillable = true;
        switched_and_driving(&mut n, &mut f, &s);
        f.driver_off("driver: off track: four wheels out");
        for _ in 0..(2 * QUIT_WAIT_MS / 1000 + 5) {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(n.stopped_reason.as_deref(), Some("AC would not quit"));
        assert_eq!(f.restores, 0, "never while AC runs");
        assert!(f.controls);
        f.game = None; // closed at last
        until_restored(&mut n, &mut f, &s);
    }

    #[test]
    fn a_refused_restore_keeps_the_flag_and_is_tried_again() {
        // 2026-12-06 11:34:45: AC was still exiting after the quit; the restore was refused and never retried.
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        switched_and_driving(&mut n, &mut f, &s);
        f.restore_fails = 3;
        n.ask_stop("Stop pressed for tonight");
        for _ in 0..30 {
            tick(&mut n, &mut f, &s, 1000);
            if f.restore_fails == 0 {
                break;
            }
        }
        assert_eq!(f.restore_fails, 0, "{}", n.doing);
        assert_eq!(f.restores, 0);
        assert!(f.controls, "still on the RL preset");
        assert_eq!(f.owned, Some(true), "the persisted flag stays while they are not back");
        assert!(n.view().controls_switched && n.wants_tick());
        until_restored(&mut n, &mut f, &s);
        let fails = f.logs.iter().filter(|l| l.contains("could not put AC's controls back")).count();
        assert_eq!(fails, 1, "logged once, not every tick: {:?}", f.logs);
        assert!(f.logs.iter().any(|l| l.contains("put back to the player's (after retrying)")));
        // Nothing more to do: no more restores.
        for _ in 0..5 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.restores, 1);
    }

    #[test]
    fn steam_waiting_for_a_click_stops_the_night_at_once() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.steam_wait = Some("CreatingProcess".into());
        for _ in 0..(LIVE_WAIT_MS / 1000 + 5) {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.launches, 1, "no more restarts");
        let why = "Steam is waiting for a click (CreatingProcess) — open Steam on the game PC";
        assert_eq!(n.stopped_reason.as_deref(), Some(why));
        assert!(n.stopped_until.is_some());
        assert_eq!(f.saved.len(), 1);
        assert_eq!(f.saved[0].end, End::StartFailed);
        assert!(f.saved[0].reason.contains(why), "{}", f.saved[0].reason);
        for _ in 0..200 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.launches, 1);
        assert!(n.doing.contains(why), "{}", n.doing);
        // The morning summary says why.
        f.min = 7 * 60 + 1;
        tick(&mut n, &mut f, &s, 1000);
        assert!(f.lasts.last().unwrap().why.contains("Steam is waiting for a click"), "{:?}", f.lasts);
        // Without a Steam wait, a slow start is an ordinary failed start (retried).
        let mut n = Night::default();
        let mut f = Fake::new();
        f.load_ms = None;
        for _ in 0..(LIVE_WAIT_MS / 1000 + RETRY_MS / 1000 + 10) {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.launches, 2);
        assert_eq!(n.stopped_reason, None);
    }

    #[test]
    fn startup_recovery_puts_back_what_an_earlier_run_switched() {
        // Out of hours: put back, nothing started.
        let s = on();
        let mut n = Night::default();
        n.recover(true);
        assert!(n.wants_tick());
        let mut f = Fake::new();
        f.controls = true;
        f.min = 12 * 60;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!((f.restores, f.owned, f.launches), (1, Some(false), 0));
        assert!(!n.wants_tick());
        // Inside the hours: put back, then switched again for this night (a fresh backup of the player's own).
        let mut n = Night::default();
        n.recover(true);
        let mut f = Fake::new();
        f.controls = true;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!((f.restores, f.applies, f.launches, f.owned), (1, 1, 1, Some(true)));
        // Changed by the player since: left alone.
        let mut n = Night::default();
        n.recover(true);
        let mut f = Fake::new();
        f.min = 12 * 60;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!((f.restores, f.owned), (0, Some(false)));
        assert!(f.logs.iter().any(|l| l.contains("left as they are")));
    }

    #[test]
    fn never_switches_the_controls_while_a_game_runs() {
        let s = on();
        // The player's game: may_start already waits.
        let mut n = Night::default();
        let mut f = Fake::new();
        f.game = Some(Game { game: "ac".into(), pid: 7, since_ms: Some(1) });
        for _ in 0..5 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!((f.applies, f.launches), (0, 0));
        // Live telemetry with no game seen (a remote sim, or AC in another prefix): not either.
        let mut n = Night::default();
        let mut f = Fake::new();
        f.live = Some(COMBO.into());
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.applies, 0);
        assert!(n.doing.contains("a game is running"), "{}", n.doing);
        f.live = None;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!((f.applies, f.launches), (1, 1));
        // A person was seen tonight: no switch either.
        let mut n = Night::default();
        let mut f = Fake::new();
        n.ask_stop("Stop pressed for tonight");
        for _ in 0..5 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.applies, 0);
    }

    #[test]
    fn a_night_that_never_starts_says_why_the_next_morning() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.apply_err = Some("controls.ini not found: start AC once (or set up your controls in Content Manager) first.".into());
        for _ in 0..600 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.launches, 0);
        assert_eq!(f.blocks(), 1, "logged once, not every second: {:?}", f.logs);
        f.min = 7 * 60;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.lasts.len(), 1);
        let l = &f.lasts[0];
        assert_eq!(l.started_ms, None);
        assert_eq!(l.text, "never started — Could not switch AC to the laptrace RL controls: controls.ini not found: start AC once (or set up your controls in Content Manager) first");
        assert!(n.doing.contains("Waiting for 01:00"));
        // Once only.
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.lasts.len(), 1);
        // Turned off all night.
        let mut n = Night::default();
        let mut f = Fake::new();
        tick(&mut n, &mut f, &s, 1000);
        let off = Settings::default();
        n.tick(&mut f, &off, Some(&plan()));
        f.min = 7 * 60;
        assert!(n.wants_tick());
        n.tick(&mut f, &off, Some(&plan()));
        assert!(f.lasts[0].text.ends_with("ended: turned off") || f.lasts[0].text == "never started — turned off", "{}", f.lasts[0].text);
    }

    #[test]
    fn a_night_that_drove_keeps_its_summary() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        switched_and_driving(&mut n, &mut f, &s);
        f.driver_off("driver: off track: four wheels out");
        tick(&mut n, &mut f, &s, 1000);
        to_episode(&mut n, &mut f, &s);
        f.driver_off("driver: real input: axis 0");
        tick(&mut n, &mut f, &s, 1000);
        until_restored(&mut n, &mut f, &s);
        f.min = 7 * 60;
        tick(&mut n, &mut f, &s, 1000);
        let l = &f.lasts[0];
        assert_eq!(l.episodes, 2);
        assert!(l.started_ms.is_some());
        assert_eq!(l.text, "started 01:30, 2 episodes, gen 0, best 812 m, ended: driver: real input: axis 0 · new: first 500 m");
        assert_eq!(l.milestones, vec!["first 500 m".to_string()]);
    }

    /// Milestones (mlmiles.rs): found after each driven episode, logged once, listed in the night's summary.
    #[test]
    fn milestones_are_flagged_once_and_listed_in_the_summary() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.miles_ctx = crate::mlmiles::Ctx { pb_ms: Some(90_000), track_m: Some(2400.0) };
        f.distances = vec![300.0, 1300.0, 2600.0];
        f.lap_runs = vec![crate::mlmiles::Laps::default(), crate::mlmiles::Laps::default(), crate::mlmiles::Laps { count: 1, best: Some((94_000, true, 42)) }];
        switched_and_driving(&mut n, &mut f, &s);
        for _ in 0..2 {
            f.driver_off("driver: off track: four wheels out");
            tick(&mut n, &mut f, &s, 1000);
            to_episode(&mut n, &mut f, &s);
            engage(&mut n, &mut f, &s);
        }
        f.driver_off("driver: real input: axis 0");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved.iter().map(|e| (e.laps, e.lap_ms, e.lap_id)).collect::<Vec<_>>(), vec![(Some(0), None, None), (Some(0), None, None), (Some(1), Some(94_000), Some(42))]);
        let flagged: Vec<&String> = f.logs.iter().filter(|l| l.contains("milestone")).collect();
        assert_eq!(flagged.len(), 5, "{flagged:?}");
        assert!(flagged[0].ends_with("First 500 m: 1.30 km (gen 0)"), "{flagged:?}");
        assert!(flagged[4].contains("First lap within 5% of your PB: 1:34.000 (your PB 1:30.000, +4.4%)"), "{flagged:?}");
        until_restored(&mut n, &mut f, &s);
        f.min = 7 * 60;
        tick(&mut n, &mut f, &s, 1000);
        let l = &f.lasts[0];
        assert_eq!(l.milestones, ["first 500 m", "first 1 km", "first half lap", "first full lap", "first lap within 5% of your PB"]);
        assert!(l.text.ends_with(" · new: first 500 m, first 1 km, first half lap, first full lap, first lap within 5% of your PB"), "{}", l.text);
    }

    #[test]
    fn a_changed_blocking_reason_logs_one_line() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.controls = true;
        f.ready = Err(format!("{COMBO} is not in AC's content."));
        for _ in 0..30 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.blocks(), 1);
        f.game = Some(Game { game: "evo".into(), pid: 7, since_ms: Some(1) });
        for _ in 0..30 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.blocks(), 2, "{:?}", f.logs);
        assert!(f.logs.last().unwrap().contains("AC EVO is running"));
    }

    #[test]
    fn summary_lines() {
        assert_eq!(summary_text(Some(65), 1, None, "training hours are over"), "started 01:05, 1 episode, ended: training hours are over");
        assert_eq!(summary_text(None, 0, None, "turned off"), "never started — turned off");
        assert_eq!(
            summary_text(Some(65), 37, Some(&gens_text(0, 3, Some(70.0), Some(410.0))), "training hours are over"),
            "started 01:05, 37 episodes, gen 0→3, best 70 m → 410 m, ended: training hours are over"
        );
        assert_eq!(gens_text(2, 2, Some(70.4), None), "gen 2, best 70 m");
        assert_eq!(gens_text(0, 1, None, Some(1250.0)), "gen 0→1, best 1.25 km");
        assert_eq!(as_reason("Off."), "turned off");
    }

    #[test]
    fn off_track_recovers_and_drives_again() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.arms, 1);
        engage(&mut n, &mut f, &s);
        f.driver_off("driver: off track: 1.2 m past the left edge");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved.len(), 1);
        let e = &f.saved[0];
        assert_eq!(e.end, End::OffTrack);
        assert!(e.engaged);
        assert_eq!(e.distance_m, Some(812.0));
        assert_eq!(e.model, MODEL);
        assert_eq!(n.view().state, "recovering");
        // The driver is gone: quit AC, then start it again and drive.
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.quits, vec![false]);
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.launches, 2);
        assert_eq!(f.arms, 2);
        assert_eq!(n.fails, 0);
    }

    // ---------------------------------------------------------------- in-game restart (mlrespawn.rs)

    fn respawning() -> (Night, Fake, Settings) {
        let mut f = Fake::new();
        f.car_on = true;
        (Night::default(), f, on())
    }

    /// Engaged, then off the track far from the spawn.
    fn off_far(n: &mut Night, f: &mut Fake, s: &Settings, reason: &str) {
        to_episode(n, f, s);
        engage(n, f, s);
        f.car_off();
        f.driver_off(reason);
        tick(n, f, s, 1000);
    }

    #[test]
    fn off_track_restarts_the_session_in_ac_and_drives_again() {
        let (mut n, mut f, s) = respawning();
        off_far(&mut n, &mut f, &s, "driver: off track: 0.8 m past the left edge");
        assert_eq!(n.spawn, Some(SPAWN), "the Hotlap spawn, from AC's start");
        assert_eq!(n.view().state, "recovering");
        assert!(n.doing.contains("restarting the session in AC"), "{}", n.doing);
        tick(&mut n, &mut f, &s, 1000); // the driver is gone: press
        assert_eq!(f.presses, 1);
        assert!(f.quits.is_empty(), "AC stays up");
        assert_eq!(n.view().state, "recovering");
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.launches, f.arms, f.presses), (1, 2, 1));
        assert!(f.quits.is_empty());
        // The second episode ends too: both rows say how their start was reached.
        engage(&mut n, &mut f, &s);
        f.car_off();
        f.driver_off("driver: spin: heading 70 deg off the line");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved.len(), 2);
        assert_eq!((f.saved[0].reset, f.saved[0].reset_ms), (Some(Reset::Launch), None));
        assert_eq!(f.saved[1].reset, Some(Reset::InGame));
        let took = f.saved[1].reset_ms.unwrap();
        assert!((1_000..=5_000).contains(&took), "end -> exit -> press -> back -> arm: {took} ms");
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.launches, f.presses, n.since_launch), (1, 2, 2));
        assert_eq!(n.fails, 0);
    }

    #[test]
    fn a_restart_that_does_not_bring_the_car_back_relaunches_ac() {
        let (mut n, mut f, s) = respawning();
        f.respawn_ms = None; // the press does nothing
        off_far(&mut n, &mut f, &s, "driver: off track: four wheels out");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.presses, 1);
        for _ in 0..(mlrespawn::WAIT_MS / 1000) {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert!(f.quits.is_empty(), "not before {} s", mlrespawn::WAIT_MS / 1000);
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.quits, vec![false], "the fallback: quit and start AC again");
        assert!(f.logs.iter().any(|l| l.contains("did not bring the car back within 15 s: restarting AC")), "{:?}", f.logs);
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.launches, 2);
        engage(&mut n, &mut f, &s);
        f.car_off();
        f.driver_off("driver: off track: four wheels out");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved[1].reset, Some(Reset::Fallback));
        assert!(n.respawn_off.is_none(), "one miss is not enough to give up on it");
        // A second miss in a row: in-game restarts are off for the night, AC is relaunched every time.
        for _ in 0..(mlrespawn::WAIT_MS / 1000 + 3) {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.presses, 2);
        assert!(n.respawn_off.is_some());
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.car_off();
        f.driver_off("driver: off track: four wheels out");
        tick(&mut n, &mut f, &s, 1000);
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.presses, f.launches), (2, 4), "no press: straight to a relaunch");
        engage(&mut n, &mut f, &s);
        f.driver_off("driver: off track: four wheels out");
        tick(&mut n, &mut f, &s, 1000);
        let resets: Vec<_> = f.saved.iter().map(|e| e.reset.unwrap()).collect();
        assert_eq!(resets, [Reset::Launch, Reset::Fallback, Reset::Fallback, Reset::Relaunch]);
        // The next night tries again.
        f.min = 7 * 60;
        for _ in 0..60 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert!(n.respawn_off.is_none());
    }

    #[test]
    fn lost_telemetry_and_failed_starts_relaunch_ac() {
        for reason in ["driver: no telemetry for 900 ms", "the driver exited: Traceback"] {
            let (mut n, mut f, s) = respawning();
            off_far(&mut n, &mut f, &s, reason);
            to_episode(&mut n, &mut f, &s);
            assert_eq!((f.presses, f.launches), (0, 2), "{reason}");
        }
        // never took over: a failed start, relaunched (and counted)
        let (mut n, mut f, s) = respawning();
        to_episode(&mut n, &mut f, &s);
        f.driver_off("the driver did not take over");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(n.fails, 1);
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.presses, f.launches), (0, 2));
    }

    #[test]
    fn a_missed_launch_restarts_in_ac_without_the_retry_pause() {
        let (mut n, mut f, s) = respawning();
        to_episode(&mut n, &mut f, &s);
        f.car = Some(CarNow { x: SPAWN.0 + 25.0, z: SPAWN.1, kmh: 0.0 });
        f.driver_off("driver: launch: 3 wheels off the track");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(n.fails, 1, "it never drove: still a failed start");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.presses, 1);
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.launches, 1);
        assert!(f.saved[0].reset_ms.is_none());
    }

    #[test]
    fn relaunches_every_m_in_game_restarts() {
        let (mut n, mut f, mut s) = respawning();
        s.relaunch_every = 2;
        off_far(&mut n, &mut f, &s, "driver: off track: x");
        for _ in 0..2 {
            to_episode(&mut n, &mut f, &s);
            engage(&mut n, &mut f, &s);
            f.car_off();
            f.driver_off("driver: off track: x");
            tick(&mut n, &mut f, &s, 1000);
        }
        assert!(n.doing.contains("relaunching AC after 2 in-game restarts"), "{}", n.doing);
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.presses, f.launches), (2, 2));
        engage(&mut n, &mut f, &s);
        f.car_off();
        f.driver_off("driver: off track: x");
        tick(&mut n, &mut f, &s, 1000);
        let resets: Vec<_> = f.saved.iter().map(|e| e.reset.unwrap()).collect();
        assert_eq!(resets, [Reset::Launch, Reset::InGame, Reset::InGame, Reset::Scheduled]);
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.presses, f.launches), (3, 2), "after the relaunch: in AC again");
    }

    #[test]
    fn turned_off_in_the_settings_always_relaunches() {
        let (mut n, mut f, mut s) = respawning();
        s.respawn = false;
        off_far(&mut n, &mut f, &s, "driver: off track: x");
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.presses, f.launches), (0, 2));
    }

    #[test]
    fn a_refused_press_relaunches_at_once() {
        let (mut n, mut f, s) = respawning();
        f.press_err = Some("the virtual pad is not running".into());
        off_far(&mut n, &mut f, &s, "driver: off track: x");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!((f.presses, f.quits.len()), (1, 1));
        assert!(f.logs.iter().any(|l| l.contains("could not restart the session in AC (the virtual pad is not running)")));
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.launches, 2);
    }

    /// CSP may hold the car on its start menu after a restart: that is not "AC does not read the pad".
    #[test]
    fn a_car_that_never_moved_after_an_in_game_restart_relaunches_instead_of_ending_the_night() {
        let (mut n, mut f, s) = respawning();
        off_far(&mut n, &mut f, &s, "driver: off track: x");
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.driver_off("driver: AC is not reading the laptrace virtual pad (5 s of throttle, standing)");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved[1].end, End::PadNotRead);
        assert!(n.stopped_until.is_none(), "the night goes on");
        assert!(n.respawn_off.is_some());
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.presses, f.launches), (1, 2));
        // after the relaunch the same stop ends the night as before
        engage(&mut n, &mut f, &s);
        f.driver_off("driver: AC is not reading the laptrace virtual pad (5 s of throttle, standing)");
        tick(&mut n, &mut f, &s, 1000);
        assert!(n.stopped_until.is_some());
    }

    #[test]
    fn the_night_ending_while_restarting_in_ac_quits_it_and_gives_the_controls_back() {
        let (mut n, mut f, s) = respawning();
        f.respawn_ms = None;
        off_far(&mut n, &mut f, &s, "driver: off track: x");
        tick(&mut n, &mut f, &s, 1000);
        assert!(matches!(n.st, St::Respawn { .. }));
        f.min = 7 * 60;
        until_restored(&mut n, &mut f, &s);
        assert!(f.game.is_none());
        assert_eq!(f.presses, 1);
    }

    #[test]
    fn no_position_in_telemetry_means_no_in_game_restart() {
        let mut f = Fake::new(); // car_on false: car_now is None
        let mut n = Night::default();
        let s = on();
        off_far(&mut n, &mut f, &s, "driver: off track: x");
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.presses, f.launches), (0, 2));
        assert_eq!(n.spawn, None);
    }

    #[test]
    fn settings_for_the_in_game_restart() {
        let d = Settings::default();
        assert!(d.respawn);
        assert_eq!(d.relaunch_every, 20);
        assert!(Settings { relaunch_every: 0, ..d.clone() }.check().is_ok());
        assert!(Settings { relaunch_every: 1001, ..d }.check().is_err());
        let p: Settings = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert!(p.respawn && p.relaunch_every == 20, "older settings read with the defaults");
    }

    /// 2026-12-06 12:49-12:56: engaged, full throttle for 40 s, AC read gas 0,
    /// brake 1, 0 km/h (its start menu held the car); the run ended on lost
    /// telemetry and the loop restarted AC again and again.
    #[test]
    fn a_car_that_never_moved_ends_the_night_at_once() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.never = Some("asked for throttle for 40 s and the car never moved (the game read gas 0.00, brake 1.00, 0 km/h)".into());
        f.driver_off("driver: no telemetry for 201 ms");
        tick(&mut n, &mut f, &s, 1000);
        let e = &f.saved[0];
        assert_eq!(e.end, End::PadNotRead);
        assert_eq!(e.end_label, "pad not read");
        assert!(e.reason.starts_with("driver: no telemetry for 201 ms; asked for throttle for 40 s"), "{}", e.reason);
        assert_eq!(n.view().state, "stopping");
        assert_eq!(n.view().stopped_reason.as_deref(), Some(PAD_NOT_READ));
        assert!(n.doing.contains("not reading the laptrace virtual pad"), "{}", n.doing);
        assert!(f.logs.iter().any(|l| l.contains(PAD_NOT_READ) && l.contains("gas 0.00, brake 1.00")), "{:?}", f.logs);
        for _ in 0..300 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.launches, 1, "no restart: restarting cannot fix it");
        assert_eq!(f.saved.len(), 1);
        assert!(f.game.is_none(), "its AC quit");
        assert!(n.doing.starts_with(&format!("Stopped for tonight: {PAD_NOT_READ}")), "{}", n.doing);
        // and the night's summary says why
        n.tick(&mut f, &Settings { enabled: false, ..s.clone() }, Some(&plan()));
        f.min = 7 * 60 + 1;
        n.tick(&mut f, &s, Some(&plan()));
        assert!(f.lasts.last().is_some_and(|l| l.why == PAD_NOT_READ), "{:?}", f.lasts);
    }

    #[test]
    fn the_drivers_own_pad_not_read_stop_ends_the_night_too() {
        let reason = "driver: AC is not reading the laptrace virtual pad: asked throttle 0.60 for 5.0 s at 0 km/h, the game read gas 0.00, brake 1.00";
        assert_eq!(classify(reason), End::PadNotRead);
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.driver_off(reason);
        for _ in 0..120 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.saved[0].end, End::PadNotRead);
        assert_eq!(f.launches, 1);
        assert_eq!(n.stopped_reason.as_deref(), Some(PAD_NOT_READ));
    }

    #[test]
    fn a_car_that_moved_is_never_called_pad_not_read() {
        // engaged and moving, then off track: a normal recovery even though the check is asked
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.driver_off("driver: off track: 1.2 m past the left edge");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved[0].end, End::OffTrack);
        assert_eq!(n.view().state, "recovering");
    }

    /// 2026-12-06: after quitting AC the restart came while CM (and the
    /// bridge waiting on it) were still exiting: "start failed: could not start
    /// AC: AC or Content Manager is running".
    #[test]
    fn waits_for_ac_and_cm_to_exit_before_starting_again() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.linger_ms = 12_000;
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.driver_off("driver: spin: heading 70 deg off the line");
        tick(&mut n, &mut f, &s, 1000);
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.quits, vec![false]);
        assert!(f.game.is_none() && f.ac_open(), "acs.exe gone, CM still closing");
        assert_eq!(n.view().state, "recovering", "still quitting while CM closes");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(n.doing, "Waiting for AC and Content Manager to close");
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.launches, 2);
        assert!(f.saved.iter().all(|e| e.end != End::StartFailed), "{:?}", f.saved.iter().map(|e| &e.reason).collect::<Vec<_>>());
        assert_eq!(n.fails, 0);
        assert_eq!(f.quits, vec![false], "no force: it was exiting");
    }

    #[test]
    fn a_slow_exit_past_the_quit_wait_still_never_fails_a_start() {
        // CM lingers past the quit wait (forced, then given up on): idle waits for it instead of launching into a refusal
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.linger_ms = 3 * QUIT_WAIT_MS;
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.driver_off("driver: off track: four wheels out");
        for _ in 0..(3 * QUIT_WAIT_MS / 1000 - 2) {
            tick(&mut n, &mut f, &s, 1000);
            assert_eq!(f.launches, 1);
        }
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.launches, 2);
        assert!(f.saved.iter().all(|e| e.end != End::StartFailed));
        assert!(n.stopped_until.is_none(), "not stopped: AC itself did quit");
    }

    #[test]
    fn never_moved_reads_the_run_log() {
        use crate::mlruns::{read_detail, Detail};
        let dir = std::env::temp_dir().join(format!("laptrace-mlnight-never-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |name: &str, frames: &dyn Fn(f64) -> String| -> Detail {
            let mut t = String::from(r#"{"kind":"header","started":1796579347.05,"mode":"drive","game":"ac","line_m":2360.0}"#);
            t.push('\n');
            for i in 0..1212 {
                t.push_str(&frames(i as f64 / 30.0));
                t.push('\n');
            }
            t.push_str(r#"{"kind":"end","reason":"no telemetry for 201 ms","frames":1212,"seconds":41.22}"#);
            let p = dir.join(format!("{name}.jsonl"));
            std::fs::write(&p, t).unwrap();
            read_detail(&p).unwrap()
        };
        // 20261206T174905: waiting 6.5 s, then "launch" engaged with full throttle, standing
        let stuck = run("stuck", &|t| {
            if t < 6.5 {
                format!(r#"{{"t":{t},"st":1645.16,"v":0.0,"gs":0.0,"gg":0.0,"gb":1.0,"e":0}}"#)
            } else {
                format!(r#"{{"t":{t},"st":1645.16,"v":0.0,"gs":0.0,"gg":0.0,"gb":1.0,"cs":0.002,"cg":1.0,"cb":0.0,"e":1,"ph":"launch"}}"#)
            }
        });
        let why = never_moved(&stuck).unwrap();
        assert!(why.starts_with("asked for throttle for 34 s and the car never moved"), "{why}");
        assert!(why.ends_with("(the game read gas 0.00, brake 1.00, 0 km/h)"), "{why}");
        // the same run once the car rolls
        let moved = run("moved", &|t| format!(r#"{{"t":{t},"st":1645.16,"v":{},"gg":1.0,"gb":0.0,"cg":1.0,"e":1}}"#, t * 4.0));
        assert_eq!(never_moved(&moved), None);
        // standing but only asked for 3 s (a launch that stopped early): not enough to say
        let short = run("short", &|t| format!(r#"{{"t":{t},"v":0.0,"gg":0.0,"gb":1.0,"cg":{},"e":1}}"#, if t < 3.0 { 1.0 } else { 0.0 }));
        assert_eq!(never_moved(&short), None);
        // throttle asked only while not driving (e=0) does not count
        let idle = run("idle", &|t| format!(r#"{{"t":{t},"v":0.0,"cg":1.0,"e":0}}"#));
        assert_eq!(never_moved(&idle), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_failure_kind_recovers() {
        for reason in ["driver: spin: heading 70 deg off the line", "driver: pit exit: 2.4 m off the path", "driver: launch: 3 wheels off the track", "driver: no telemetry for 900 ms", "the driver exited: Traceback"] {
            let s = on();
            let mut n = Night::default();
            let mut f = Fake::new();
            to_episode(&mut n, &mut f, &s);
            engage(&mut n, &mut f, &s);
            f.driver_off(reason);
            tick(&mut n, &mut f, &s, 1000);
            assert_ne!(f.saved[0].end, End::RealInput, "{reason}");
            to_episode(&mut n, &mut f, &s);
            assert_eq!(f.launches, 2, "{reason}");
            assert!(n.stopped_until.is_none(), "{reason}");
        }
    }

    /// #386: arming again where the car stood left it rolling mid-lap with nobody
    /// driving; it coasted off and the next episode never took over. Time up
    /// restarts the session like any other end.
    #[test]
    fn time_up_restarts_the_session_in_ac() {
        let (mut n, mut f, s) = respawning();
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.car_off();
        f.driver_off("session time is up");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved[0].end, End::Time);
        tick(&mut n, &mut f, &s, 1000); // the driver is gone: press
        assert_eq!(f.presses, 1);
        assert!(f.quits.is_empty(), "AC stays up");
        to_episode(&mut n, &mut f, &s);
        assert_eq!((f.launches, f.arms, f.presses), (1, 2, 1));
    }

    #[test]
    fn time_up_without_in_game_restarts_relaunches_ac() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.driver_off("session time is up");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved[0].end, End::Time);
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.launches, 2);
    }

    #[test]
    fn real_input_stops_the_night_and_quits_its_ac() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.driver_off("driver: real input: axis 0 on Gudsen MOZA R9 Base");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved[0].end, End::RealInput);
        assert_eq!(n.view().state, "stopping");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.quits, vec![false]);
        assert!(f.game.is_none());
        // Not again tonight, even with everything idle; the stop lasts until 07:00.
        for _ in 0..120 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.launches, 1);
        assert!(n.doing.starts_with("Stopped for tonight: driver: real input"), "{}", n.doing);
        let until = n.stopped_until.unwrap();
        assert!(until >= 1_000_000 + 330 * 60_000 - 200_000 && until <= 1_000_000 + 330 * 60_000 + 200_000, "{until}");
        // The next night it starts again.
        f.t = until + 1;
        f.min = 7 * 60 + 1;
        n.tick(&mut f, &s, Some(&plan()));
        f.min = 90;
        f.t += 18 * 3600 * 1000;
        n.tick(&mut f, &s, Some(&plan()));
        assert_eq!(f.launches, 2);
    }

    #[test]
    fn focus_lost_or_stop_pressed_also_ends_the_night() {
        for reason in ["the game window lost focus (firefox)", "Stop pressed"] {
            let s = on();
            let mut n = Night::default();
            let mut f = Fake::new();
            to_episode(&mut n, &mut f, &s);
            engage(&mut n, &mut f, &s);
            f.driver_off(reason);
            tick(&mut n, &mut f, &s, 1000);
            tick(&mut n, &mut f, &s, 1000);
            assert_eq!(f.saved[0].end, End::Stopped, "{reason}");
            assert!(n.stopped_until.is_some());
            assert!(f.game.is_none());
        }
    }

    #[test]
    fn stop_button_while_driving() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        n.ask_stop("Stop pressed for tonight");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.stops, vec!["night: Stop pressed for tonight".to_string()]);
        assert_eq!(f.saved[0].end, End::Stopped);
        tick(&mut n, &mut f, &s, 1000);
        assert!(f.game.is_none());
        assert!(n.stopped_until.is_some());
    }

    #[test]
    fn gives_up_after_k_failed_restarts() {
        let s = Settings { give_up_after: 3, ..on() };
        let mut n = Night::default();
        let mut f = Fake::new();
        // Each start arms, but the driver never takes over.
        for k in 1..=3 {
            to_episode(&mut n, &mut f, &s);
            f.driver_off("driver: did not take over within 90 s: the car is 4.1 m from the racing line");
            tick(&mut n, &mut f, &s, 1000);
            assert_eq!(n.fails, k);
            assert_eq!(f.saved.last().unwrap().end, End::NoTakeOver);
            if k < 3 {
                assert!(n.stopped_until.is_none());
            }
        }
        assert!(n.stopped_reason.as_deref().unwrap().contains("gave up after 3 failed restarts"));
        for _ in 0..200 {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.launches, 3);
        assert!(f.game.is_none());
    }

    #[test]
    fn a_drive_in_between_resets_the_count() {
        let s = Settings { give_up_after: 2, ..on() };
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        f.driver_off("driver: did not take over within 90 s: hands off");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(n.fails, 1);
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        assert_eq!(n.fails, 0);
        f.driver_off("driver: off track: four wheels out");
        tick(&mut n, &mut f, &s, 1000);
        to_episode(&mut n, &mut f, &s);
        f.driver_off("driver: did not take over within 90 s: hands off");
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(n.fails, 1);
        assert!(n.stopped_until.is_none());
    }

    #[test]
    fn ac_never_on_track_and_launch_errors_count_as_failed_starts() {
        let s = Settings { give_up_after: 2, ..on() };
        let mut n = Night::default();
        let mut f = Fake::new();
        f.load_ms = None;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.launches, 1);
        for _ in 0..(LIVE_WAIT_MS / 1000 + 2) {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.saved.last().unwrap().end, End::StartFailed);
        assert_eq!(n.fails, 1);
        f.launch_err = Some("steam failed".into());
        for _ in 0..(RETRY_MS / 1000 + 20) {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(n.fails, 2);
        assert!(n.stopped_until.is_some());
        assert!(f.saved.last().unwrap().reason.contains("steam failed"));
    }

    #[test]
    fn the_driver_must_take_over_in_time() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        for _ in 0..(TAKE_OVER_MS / 1000 + 2) {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.stops.len(), 1);
        assert!(f.saved.last().unwrap().end == End::NoTakeOver);
        assert_eq!(n.fails, 1);
    }

    #[test]
    fn out_of_hours_ends_the_episode_and_quits() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.min = 7 * 60;
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.saved[0].end, End::Stopped);
        assert!(f.saved[0].reason.contains("hours are over"));
        tick(&mut n, &mut f, &s, 1000);
        assert!(f.game.is_none());
        assert_eq!(n.view().state, "waiting");
    }

    #[test]
    fn turned_off_quits_but_does_not_block_the_night() {
        let mut s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        s.enabled = false;
        tick(&mut n, &mut f, &s, 1000);
        tick(&mut n, &mut f, &s, 1000);
        assert!(f.game.is_none());
        assert!(n.stopped_until.is_none());
        s.enabled = true;
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.launches, 2);
    }

    #[test]
    fn a_foreign_game_mid_night_stops_it_and_leaves_that_game_alone() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.game = Some(Game { game: "evo".into(), pid: 77, since_ms: Some(f.t) });
        tick(&mut n, &mut f, &s, 1000);
        assert!(n.stopped_until.is_some());
        assert_eq!(f.saved[0].end, End::Stopped);
        tick(&mut n, &mut f, &s, 1000);
        // Its own AC is told to quit (only processes started with its launch); EVO stays.
        assert_eq!(f.quits, vec![false]);
        assert_eq!(f.game.as_ref().unwrap().game, "evo");
    }

    #[test]
    fn stubborn_ac_is_killed_then_given_up_on() {
        let s = on();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.stubborn = true;
        to_episode(&mut n, &mut f, &s);
        engage(&mut n, &mut f, &s);
        f.driver_off("driver: off track: four wheels out");
        tick(&mut n, &mut f, &s, 1000);
        tick(&mut n, &mut f, &s, 1000);
        assert_eq!(f.quits, vec![false]);
        for _ in 0..(QUIT_WAIT_MS / 1000 + 2) {
            tick(&mut n, &mut f, &s, 1000);
        }
        assert_eq!(f.quits, vec![false, true]);
        assert!(f.game.is_none());
        to_episode(&mut n, &mut f, &s);
        assert_eq!(f.launches, 2);
    }

    #[test]
    fn classify_the_switch_reasons() {
        assert_eq!(classify("driver: real input: axis 2"), End::RealInput);
        assert_eq!(classify("Stop pressed"), End::Stopped);
        assert_eq!(classify("the game window lost focus (x)"), End::Stopped);
        assert_eq!(classify("session time is up"), End::Time);
        assert_eq!(classify("driver: the game window's focus is unknown"), End::Other);
        assert_eq!(classify("driver: the game window is not focused"), End::Stopped);
        assert_eq!(classify("session time is up before the driver could take over"), End::NoTakeOver);
        assert_eq!(classify("driver: did not take over within 90 s: x"), End::NoTakeOver);
        assert_eq!(classify("driver: off track: four wheels out"), End::OffTrack);
        assert_eq!(classify("driver: yaw rate 3.1 rad/s"), End::OffTrack);
        assert_eq!(classify("driver: pit exit: 2.1 m off the path"), End::PitExit);
        assert_eq!(classify("driver: telemetry stale (900 ms old)"), End::NoTelemetry);
        assert_eq!(classify("driver: no telemetry for 700 ms"), End::NoTelemetry);
        assert_eq!(classify("the driver exited: boom"), End::StartFailed);
        assert_eq!(classify("something new"), End::Other);
    }

    #[test]
    fn episodes_round_trip_in_the_database() {
        let c = Connection::open_in_memory().unwrap();
        for (i, end) in [End::OffTrack, End::Time].into_iter().enumerate() {
            let e = Episode {
                id: 0,
                night_ms: 5,
                model: MODEL.into(),
                combo: COMBO.into(),
                started_ms: 10 + i as u64,
                ended_ms: 20 + i as u64,
                end,
                end_label: end.label(),
                reason: "r".into(),
                engaged: true,
                distance_m: Some(100.0 * (i + 1) as f64),
                lap_ms: (i == 1).then_some(151_234),
                lap_valid: (i == 1).then_some(true),
                r#gen: Some(i as u32),
                seed: Some(4_000_000_000),
                temp: Some(1.0),
                handover_kmh: (i == 1).then_some(47.5),
                trial: i == 1,
                laps: Some(i as u32 * 3),
                lap_id: (i == 1).then_some(77),
                log_path: (i == 1).then(|| "/m/night/x/logs/a.jsonl".to_string()),
                reset: Some([Reset::Launch, Reset::InGame][i]),
                reset_ms: (i == 1).then_some(6_250),
            };
            insert(&c, &e).unwrap();
        }
        let v = list(&c, 10).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].end, End::OffTrack);
        assert_eq!(v[1].lap_ms, Some(151_234));
        assert_eq!(v[1].distance_m, Some(200.0));
        assert_eq!(list(&c, 1).unwrap()[0].end, End::Time);
        assert_eq!((v[1].r#gen, v[1].seed, v[1].handover_kmh, v[1].trial), (Some(1), Some(4_000_000_000), Some(47.5), true));
        assert_eq!((v[1].laps, v[1].lap_id, v[1].log_path.as_deref()), (Some(3), Some(77), Some("/m/night/x/logs/a.jsonl")));
        assert_eq!((v[0].reset, v[0].reset_ms, v[1].reset, v[1].reset_ms), (Some(Reset::Launch), None, Some(Reset::InGame), Some(6_250)));
        assert_eq!(list_combo(&c, COMBO).unwrap().len(), 2);
        assert!(list_combo(&c, "ac-other").unwrap().is_empty());
    }

    /// A phase-1 table (no gen/seed columns) gets them, and its rows read back.
    #[test]
    fn an_older_episode_table_is_migrated() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE mlnight_episodes (id INTEGER PRIMARY KEY, night_ms INTEGER NOT NULL, model TEXT NOT NULL, combo TEXT NOT NULL,
             started_ms INTEGER NOT NULL, ended_ms INTEGER NOT NULL, end_kind TEXT NOT NULL, reason TEXT NOT NULL, engaged INTEGER NOT NULL,
             distance_m REAL, lap_ms INTEGER, lap_valid INTEGER);
             INSERT INTO mlnight_episodes VALUES (1, 5, 'm', 'c', 10, 20, 'off track', 'r', 1, 69.5, NULL, NULL);",
        )
        .unwrap();
        let v = list(&c, 10).unwrap();
        assert_eq!((v[0].distance_m, v[0].r#gen, v[0].trial), (Some(69.5), None, false));
        assert_eq!((v[0].reset, v[0].reset_ms), (None, None));
        create_table(&c).unwrap(); // twice is fine
    }

    #[test]
    fn plan_picks_the_setting_or_the_newest_ac_model() {
        let m = |path: &str, combo: &str, mtime: u64| mlproc::Model { path: path.into(), combo: combo.into(), dir: "d".into(), label: "l".into(), mtime };
        let models = vec![m("/m/a.rl.pt", COMBO, 10), m("/m/b.rl.pt", "ac-other", 20), m("/m/e.rl.pt", "evo-x", 30)];
        assert_eq!(plan_of(&Settings::default(), &models).unwrap().model, "/m/b.rl.pt");
        let s = Settings { model: Some("/m/a.rl.pt".into()), ..Settings::default() };
        assert_eq!(plan_of(&s, &models).unwrap().combo, COMBO);
        let s = Settings { model: Some("/m/e.rl.pt".into()), ..Settings::default() };
        assert!(plan_of(&s, &models).is_none());
        assert!(plan_of(&Settings::default(), &[]).is_none());
        // Automatic never picks a night generation; by hand it may.
        let mut with_gen = models.clone();
        with_gen.push(mlproc::Model { path: "/m/night/ac-other/gen-001/work/rl/ac-other.rl.pt".into(), combo: "ac-other".into(), dir: "night".into(), label: "l".into(), mtime: 99 });
        assert_eq!(plan_of(&Settings::default(), &with_gen).unwrap().model, "/m/b.rl.pt");
        let s = Settings { model: Some("/m/night/ac-other/gen-001/work/rl/ac-other.rl.pt".into()), ..Settings::default() };
        assert_eq!(plan_of(&s, &with_gen).unwrap().model, "/m/night/ac-other/gen-001/work/rl/ac-other.rl.pt");
    }

    // ------------------------------------------------------------------ phase 2 (#357): vary, learn, A/B

    /// A model inside a run (finetune_real's layout): it can learn.
    const LMODEL: &str = "/m/2026-12-03-sim2real/work/rl/ac-road_america-default-ks_mazda_mx5_cup.rl.pt";

    fn lplan() -> Plan {
        Plan { model: LMODEL.into(), combo: COMBO.into() }
    }

    fn lt(n: &mut Night, f: &mut Fake, s: &Settings) {
        f.advance(1000);
        n.tick(f, s, Some(&lplan()));
    }

    fn l_episode(n: &mut Night, f: &mut Fake, s: &Settings) {
        for _ in 0..400 {
            lt(n, f, s);
            if matches!(n.st, St::Episode(_)) {
                return;
            }
        }
        panic!("no episode: {:?} / {}", n.st, n.doing);
    }

    fn drive_off(n: &mut Night, f: &mut Fake, s: &Settings) {
        f.driver.engaged = true;
        lt(n, f, s);
        f.driver_off("driver: off track: 0.8 m past the left edge");
        lt(n, f, s);
    }

    fn until_learning(n: &mut Night, f: &mut Fake, s: &Settings) {
        for _ in 0..200 {
            lt(n, f, s);
            if matches!(n.st, St::Learn { r#gen: Some(_), .. }) {
                return;
            }
        }
        panic!("not learning: {:?} / {}", n.st, n.doing);
    }

    fn learning() -> Settings {
        Settings { enabled: true, learn_every: 3, ab_episodes: 2, ..Settings::default() }
    }

    fn candidate(model: &str) -> LearnEnd {
        LearnEnd {
            code: Some(0),
            cycle: Some(crate::mlgen::Cycle { status: "trained".into(), accepted: true, why: "corrected-car lap DNF -> 1:42.100".into(), model: Some(model.into()) }),
            last_line: String::new(),
        }
    }

    #[test]
    fn every_attempt_varies_and_is_recorded() {
        let s = learning();
        let mut n = Night::default();
        let mut f = Fake::new();
        for _ in 0..3 {
            l_episode(&mut n, &mut f, &s);
            drive_off(&mut n, &mut f, &s);
        }
        let seeds: Vec<u32> = f.armed.iter().map(|a| a.1.seed).collect();
        assert!(seeds[0] != seeds[1] && seeds[1] != seeds[2], "{seeds:?}");
        assert!(f.armed.iter().all(|a| a.1.temp == 1.0 && a.1.handover_kmh.is_some_and(|k| (40.0..=55.0).contains(&k))));
        for (e, a) in f.saved.iter().zip(&f.armed) {
            assert_eq!((e.r#gen, e.seed, e.temp, e.handover_kmh, e.trial), (Some(0), Some(a.1.seed), Some(1.0), a.1.handover_kmh, false));
        }
        // Temperature 0: the plain policy, nothing recorded as varied.
        let s = Settings { explore: 0.0, ..learning() };
        let (mut n, mut f) = (Night::default(), Fake::new());
        l_episode(&mut n, &mut f, &s);
        drive_off(&mut n, &mut f, &s);
        assert!(f.armed[0].1.args().is_empty());
        assert_eq!((f.saved[0].seed, f.saved[0].handover_kmh), (None, None));
    }

    #[test]
    fn learns_with_ac_closed_then_ab_then_promotes() {
        let s = learning();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.distances = vec![70.0, 69.5, 70.2, 300.0, 410.0, 500.0];
        for _ in 0..3 {
            l_episode(&mut n, &mut f, &s);
            drive_off(&mut n, &mut f, &s);
        }
        assert_eq!(n.view().state, "learning", "{}", n.doing);
        until_learning(&mut n, &mut f, &s);
        assert!(f.game.is_none() && !f.ac_open(), "AC quit before learning");
        let gen1 = format!("/m/night/{COMBO}/gen-001/work/rl/{COMBO}.rl.pt");
        assert_eq!(
            f.jobs,
            vec![Job {
                combo: COMBO.into(),
                parent_run: "/m/2026-12-03-sim2real".into(),
                out: format!("/m/night/{COMBO}/gen-001").into(),
                logs: format!("/m/night/{COMBO}/logs").into(),
                gpu: "3070".into(),
                minutes: 15,
            }]
        );
        f.learn_polls = 2;
        lt(&mut n, &mut f, &s);
        assert!(n.doing.contains("Learning gen 1 from gen 0: PPO update 12"), "{}", n.doing);
        f.learn_result = Some(candidate(&gen1));
        // The candidate drives the champion's last two attempts again, same seeds.
        l_episode(&mut n, &mut f, &s);
        assert_eq!(f.armed[3], (gen1.clone(), f.armed[1].1.clone()));
        assert!(n.doing.contains("gen 1 on trial"), "{}", n.doing);
        drive_off(&mut n, &mut f, &s);
        l_episode(&mut n, &mut f, &s);
        assert_eq!(f.armed[4], (gen1.clone(), f.armed[2].1.clone()));
        drive_off(&mut n, &mut f, &s);
        assert!(f.logs.iter().any(|l| l.starts_with("night training: gen 1 promoted: went further: 70 m → 355 m")), "{:?}", f.logs);
        let l = &f.lineages[0];
        assert_eq!((l.champion, l.get_gen(1).unwrap().status), (1, crate::mlgen::Status::Promoted));
        assert_eq!(l.get_gen(0).unwrap().model, LMODEL, "the base is never replaced");
        assert_eq!(f.saved.iter().map(|e| (e.r#gen, e.trial)).collect::<Vec<_>>()[3..], [(Some(1), true), (Some(1), true)]);
        // From now on gen 1 drives, with new variations.
        l_episode(&mut n, &mut f, &s);
        assert_eq!(f.armed[5].0, gen1);
        assert!(!f.armed[..5].iter().any(|a| a.1 == f.armed[5].1));
        drive_off(&mut n, &mut f, &s);
        // Its two A/B episodes and this one: learning again, now from gen 1.
        until_learning(&mut n, &mut f, &s);
        assert_eq!(f.jobs[1].parent_run, PathBuf::from(format!("/m/night/{COMBO}/gen-001")));
        assert_eq!(f.jobs[1].out, PathBuf::from(format!("/m/night/{COMBO}/gen-002")));
        // The hours end mid-learning: the generation still finishes (the window is a
        // preference); with no candidate the night then ends, and the summary has the generations.
        f.min = 7 * 60;
        f.learn_polls = 10;
        f.learn_result = Some(LearnEnd { code: Some(0), cycle: Some(crate::mlgen::Cycle { status: "trained".into(), accepted: false, why: "not faster".into(), model: None }), last_line: String::new() });
        for _ in 0..8 {
            lt(&mut n, &mut f, &s);
        }
        assert_eq!(f.learn_stops, 0, "not cut off by the hours");
        assert_eq!(f.lineages[0].get_gen(2).unwrap().status, crate::mlgen::Status::Training);
        for _ in 0..30 {
            lt(&mut n, &mut f, &s);
        }
        assert_eq!(f.lineages[0].get_gen(2).unwrap().status, crate::mlgen::Status::NoCandidate);
        let last = f.lasts.last().unwrap();
        assert_eq!((last.gen_from, last.gen_to, last.best_from_m, last.best_to_m), (Some(0), Some(1), Some(70.2), Some(500.0)));
        assert!(last.text.contains("6 episodes, gen 0→1, best 70 m → 500 m, ended: training hours are over"), "{}", last.text);
    }

    #[test]
    fn a_losing_or_missing_candidate_leaves_the_champion() {
        let s = learning();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.distances = vec![70.0, 70.0, 70.0, 40.0, 30.0];
        for _ in 0..3 {
            l_episode(&mut n, &mut f, &s);
            drive_off(&mut n, &mut f, &s);
        }
        until_learning(&mut n, &mut f, &s);
        f.learn_result = Some(candidate(&format!("/m/night/{COMBO}/gen-001/work/rl/{COMBO}.rl.pt")));
        for _ in 0..2 {
            l_episode(&mut n, &mut f, &s);
            drive_off(&mut n, &mut f, &s);
        }
        let l = f.lineages[0].clone();
        assert_eq!((l.champion, l.get_gen(1).unwrap().status), (0, crate::mlgen::Status::Rejected));
        l_episode(&mut n, &mut f, &s);
        assert_eq!(f.armed.last().unwrap().0, LMODEL);
        // The fine-tune finds nothing: no trial, counted again from zero.
        let (mut n, mut f) = (Night::default(), Fake::new());
        for _ in 0..3 {
            l_episode(&mut n, &mut f, &s);
            drive_off(&mut n, &mut f, &s);
        }
        until_learning(&mut n, &mut f, &s);
        f.learn_result = Some(LearnEnd {
            code: Some(0),
            cycle: Some(crate::mlgen::Cycle { status: "trained".into(), accepted: false, why: "not faster".into(), model: None }),
            last_line: String::new(),
        });
        l_episode(&mut n, &mut f, &s);
        assert_eq!(f.armed.last().unwrap().0, LMODEL);
        let l = &f.lineages[0];
        assert_eq!((l.get_gen(1).unwrap().status, l.since_learn), (crate::mlgen::Status::NoCandidate, 0));
        // A model outside a run cannot learn: it just drives on.
        let (mut n, mut f) = (Night::default(), Fake::new());
        for _ in 0..4 {
            to_episode(&mut n, &mut f, &s);
            engage(&mut n, &mut f, &s);
            f.driver_off("driver: off track");
            tick(&mut n, &mut f, &s, 1000);
        }
        assert!(f.jobs.is_empty());
    }

    #[test]
    fn a_game_started_while_learning_stops_it_and_the_night() {
        let s = learning();
        let mut n = Night::default();
        let mut f = Fake::new();
        for _ in 0..3 {
            l_episode(&mut n, &mut f, &s);
            drive_off(&mut n, &mut f, &s);
        }
        until_learning(&mut n, &mut f, &s);
        f.game = Some(Game { game: "evo".into(), pid: 77, since_ms: Some(f.t) });
        lt(&mut n, &mut f, &s);
        assert_eq!(f.learn_stops, 1);
        assert_eq!(f.lineages[0].get_gen(1).unwrap().why, "stopped: AC EVO started");
        assert!(n.stopped_until.is_some());
        assert!(!n.active());
    }

    #[test]
    fn a_rollback_picks_an_earlier_generation() {
        let s = learning();
        let mut n = Night::default();
        let mut f = Fake::new();
        f.distances = vec![70.0, 70.0, 70.0, 300.0, 300.0];
        for _ in 0..3 {
            l_episode(&mut n, &mut f, &s);
            drive_off(&mut n, &mut f, &s);
        }
        until_learning(&mut n, &mut f, &s);
        let gen1 = format!("/m/night/{COMBO}/gen-001/work/rl/{COMBO}.rl.pt");
        f.learn_result = Some(candidate(&gen1));
        for _ in 0..2 {
            l_episode(&mut n, &mut f, &s);
            drive_off(&mut n, &mut f, &s);
        }
        assert_eq!(f.lineages[0].champion, 1);
        assert!(n.set_champion(&mut f, Some(&lplan()), 5).is_err());
        assert!(n.set_champion(&mut f, Some(&lplan()), 0).is_err(), "the fake's base file does not exist");
        // The rule itself (with real files) is mlgen's set_champion test; here the loop keeps what it has.
        assert_eq!(f.lineages[0].champion, 1);
    }

    #[test]
    fn distance_counts_engaged_frames_only() {
        let mut cols = std::collections::BTreeMap::new();
        cols.insert("dist".to_string(), vec![Some(0.0), Some(10.0), Some(50.0), Some(400.0), None, Some(410.0)]);
        cols.insert("e".to_string(), vec![Some(0.0), Some(1.0), Some(1.0), Some(1.0), Some(1.0), Some(0.0)]);
        let d = crate::mlruns::Detail {
            summary: Default::default(),
            line_m: None,
            stride: 1,
            cols,
            phase: vec![],
            ghost: None,
            ghost_v: vec![],
        };
        assert_eq!(distance_of(&d), Some(390.0));
    }

    #[test]
    fn ac_process_names() {
        assert!(is_ac_process("acs.exe"));
        assert!(is_ac_process("Z:\\steam\\steamapps\\common\\assettocorsa\\AssettoCorsa.exe"));
        assert!(is_ac_process("Content Manager.exe"));
        assert!(!is_ac_process("AssettoCorsaEVO.exe"));
        assert!(!is_ac_process("bash"));
    }
}
