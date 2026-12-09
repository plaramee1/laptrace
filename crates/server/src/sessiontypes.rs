//! Every session type in the launcher (#143): pick one, press Drive, you are in it.
//!
//! **Assetto Corsa** (`aclaunch.rs` writes race.ini, this writes its sessions).
//! Each type is written the way Content Manager does it (gro-ove/actools,
//! `AcTools/Processes/Game.Properties.cs`, the `*Properties` classes) and, where
//! CM has no such mode, the way AC's own launcher does
//! (`launcher/themes/default/js/ui.js` in the game folder, `_defineSession`):
//!
//! | Type | race.ini | Based on |
//! | --- | --- | --- |
//! | Practice | `SESSION_0` Practice, `TYPE=1`, `SPAWN_SET=PIT`, alone | CM `PracticeProperties` |
//! | Hotlap | `SESSION_0` Hotlap, `TYPE=4`, `SPAWN_SET=HOTLAP_START`, ghost car on, `[GROOVE]` 10/1/1, alone | CM `HotlapProperties` (and ui.js `hotlap`: groove 1/1) |
//! | Qualify | `SESSION_0` Qualifying, `TYPE=2`, `DURATION_MINUTES`, `SPAWN_SET=PIT`, AI cars | CM `WeekendProperties` qualifying section; CM `TrackdayProperties` for a lone timed session with AI |
//! | Race by laps | `SESSION_0` Quick Race, `TYPE=3`, `LAPS`, `DURATION_MINUTES=0`, `SPAWN_SET=START`, `STARTING_POSITION` | CM `RaceProperties` |
//! | Race by time | the same with `LAPS=0` and `DURATION_MINUTES` = the length; `[RACE] RACE_LAPS=0` | CM `RaceProperties` writes its `Duration` into the race session's `DURATION_MINUTES`; laps 0 + time is how AC's server sets a timed race |
//! | Race weekend | `SESSION_0` Practice (`TYPE=1`, PIT), `SESSION_1` Qualifying (`TYPE=2`, PIT), `SESSION_2` Race (`TYPE=3`, START, `LAPS`), no grid slot | CM `WeekendProperties` (a 0-minute practice or qualifying is left out, as CM does) |
//!
//! AI count and strength are the launcher's own (`[CAR_n] AI_LEVEL`,
//! `AI_AGGRESSION`, per car as CM's `SetBots`; `[RACE] AI_LEVEL=90` as CM's
//! `RaceProperties`), now for qualifying and the weekend too.
//!
//! **AC EVO.** EVO has no session in a text file: each type is a
//! `GameModes/GameModeType_<X>.gamemodesave` that EVO writes the first time the
//! player starts that mode, and laptrace only edits such a file byte-exact
//! (evolaunch.rs). [`GAME_MODE_TYPES`] is the `GameModeType` enum embedded in
//! `AssettoCorsaEVO.exe` (build 25170311). Every template on disk is detected;
//! a type without one is listed greyed with "Start this mode once in EVO".
//! Practice and Race keep their own writer (evolaunch.rs, evoopts.rs: laps, AI
//! count, AI strength and aggressiveness); any other template is driven here:
//! `LastGameMode.type` (so EVO's menu opens on it), the weather, the car, and
//! the track in every session of the template, chosen from the track items EVO
//! itself wrote into that mode's save (and our backups of it). When that save's
//! item is byte for byte one EVO's content tables build for Practice or Race,
//! the mode uses the same items, so every layout of that kind is offered.
//!
//! **Remembered.** The last session type picked per game is kept in the
//! settings table (`launcher_session_types`).

use crate::aclaunch::{Current, Ini, Mode, Pick, Race};
use crate::evolaunch::pb::{self, Val};
use crate::evolaunch::{self, Dirs, Source, Track, Written};
use crate::store;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

// ------------------------------------------------------------------ AC

/// CM's `WeekendProperties` defaults, and a lone qualifying as long as its qualifying.
pub const WEEKEND_PRACTICE: u32 = 10;
pub const WEEKEND_QUALIFY: u32 = 15;
pub const QUALIFY: u32 = 15;
pub const MINUTES_MAX: u32 = 600;

/// Session lengths for a pick, in minutes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lengths {
    /// The race, when it is by time (0 = by laps).
    pub minutes: u32,
    pub practice_minutes: u32,
    pub qualify_minutes: u32,
}

/// The pick's lengths; what it leaves out comes from race.ini, else the defaults.
pub fn ac_lengths(p: &Pick, cur: &Current, mode: Mode) -> Result<Lengths, String> {
    let carry = |picked: Option<u32>, now: Option<u32>, dflt: u32| picked.or(now).unwrap_or(dflt);
    let l = Lengths {
        minutes: if matches!(mode, Mode::Race | Mode::Weekend) { carry(p.minutes, cur.minutes, 0) } else { 0 },
        practice_minutes: if mode == Mode::Weekend { carry(p.practice_minutes, cur.practice_minutes, WEEKEND_PRACTICE) } else { 0 },
        qualify_minutes: match mode {
            Mode::Weekend => carry(p.qualify_minutes, cur.qualify_minutes, WEEKEND_QUALIFY),
            // a lone qualifying needs a length; the file's 0 (none in a weekend) is no length
            Mode::Qualify => carry(p.qualify_minutes, cur.qualify_minutes.filter(|m| *m > 0), QUALIFY),
            _ => 0,
        },
    };
    for (what, m) in [("Race", l.minutes), ("Practice", l.practice_minutes), ("Qualifying", l.qualify_minutes)] {
        if m > MINUTES_MAX {
            return Err(format!("{what} of {m} minutes: up to {MINUTES_MAX}."));
        }
    }
    if mode == Mode::Qualify && l.qualify_minutes == 0 {
        return Err("Qualifying needs a length: 1 minute or more.".into());
    }
    Ok(l)
}

/// Write the sessions of `r.mode` into race.ini (the rest is aclaunch::edit's).
pub fn ac_sessions(f: &mut Ini, r: &Race) {
    let s = |v: &str| v.to_string();
    match r.mode {
        Mode::Practice => f.replace("SESSION_0", &[("NAME", s("Practice")), ("TYPE", s("1")), ("DURATION_MINUTES", s("0")), ("SPAWN_SET", s("PIT"))]),
        Mode::Hotlap => {
            // CM HotlapProperties: ghost car on and recorded, no advantage; SetGroove() defaults
            for (k, v) in [("RECORDING", "1"), ("PLAYING", "1"), ("SECONDS_ADVANTAGE", "0"), ("LOAD", "1")] {
                f.set("GHOST_CAR", k, v);
            }
            f.replace("GROOVE", &[("VIRTUAL_LAPS", s("10")), ("MAX_LAPS", s("1")), ("STARTING_LAPS", s("1"))]);
            f.replace("SESSION_0", &[("NAME", s("Hotlap")), ("TYPE", s("4")), ("DURATION_MINUTES", s("0")), ("SPAWN_SET", s("HOTLAP_START"))]);
        }
        Mode::Race => {
            f.set("RACE", "AI_LEVEL", 90); // CM's RaceProperties; every AI car has its own level
            f.set("RACE", "RACE_LAPS", r.laps);
            f.replace(
                "SESSION_0",
                &[
                    ("NAME", s("Quick Race")),
                    ("DURATION_MINUTES", r.minutes.to_string()),
                    ("SPAWN_SET", s("START")),
                    ("TYPE", s("3")),
                    ("LAPS", r.laps.to_string()),
                    ("STARTING_POSITION", r.start.to_string()),
                ],
            );
        }
        Mode::Qualify => {
            f.set("RACE", "AI_LEVEL", 90);
            f.set("RACE", "RACE_LAPS", r.laps);
            f.replace("SESSION_0", &[("NAME", s("Qualifying")), ("DURATION_MINUTES", r.qualify_minutes.to_string()), ("SPAWN_SET", s("PIT")), ("TYPE", s("2"))]);
        }
        Mode::Weekend => {
            f.set("RACE", "AI_LEVEL", 90);
            f.set("RACE", "RACE_LAPS", r.laps);
            let mut sessions: Vec<Vec<(&str, String)>> = Vec::new();
            if r.practice_minutes > 0 {
                sessions.push(vec![("NAME", s("Practice")), ("DURATION_MINUTES", r.practice_minutes.to_string()), ("SPAWN_SET", s("PIT")), ("TYPE", s("1"))]);
            }
            if r.qualify_minutes > 0 {
                sessions.push(vec![("NAME", s("Qualifying")), ("DURATION_MINUTES", r.qualify_minutes.to_string()), ("SPAWN_SET", s("PIT")), ("TYPE", s("2"))]);
            }
            sessions.push(vec![("NAME", s("Race")), ("DURATION_MINUTES", r.minutes.to_string()), ("SPAWN_SET", s("START")), ("TYPE", s("3")), ("LAPS", r.laps.to_string())]);
            for (i, keys) in sessions.iter().enumerate() {
                f.replace(&format!("SESSION_{i}"), keys);
            }
        }
    }
}

/// The session type race.ini holds, and its lengths.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AcState {
    pub mode: Option<Mode>,
    pub minutes: Option<u32>,
    pub practice_minutes: Option<u32>,
    pub qualify_minutes: Option<u32>,
    /// The race session's section ("SESSION_0" when there is none).
    pub race_section: String,
}

pub fn ac_current(f: &Ini) -> AcState {
    let num = |s: &str, k: &str| f.get(s, k).and_then(|v| v.trim().parse::<f64>().ok()).map(|v| v.max(0.0).round() as u32);
    let sessions: Vec<(String, Option<u32>)> = (0..)
        .map(|i| format!("SESSION_{i}"))
        .take_while(|n| f.section(n).is_some())
        .map(|n| {
            let t = num(&n, "TYPE");
            (n, t)
        })
        .collect();
    let find = |t: u32| sessions.iter().find(|(_, x)| *x == Some(t)).map(|(n, _)| n.clone());
    let race = find(3);
    let mode = match sessions.as_slice() {
        [] => None,
        [(_, t)] => match t {
            Some(1) => Some(Mode::Practice),
            Some(2) => Some(Mode::Qualify),
            Some(3) => Some(Mode::Race),
            Some(4) => Some(Mode::Hotlap),
            _ => None,
        },
        // several sessions ending in a race: CM's (and AC's own) race weekend
        [.., (_, Some(3))] => Some(Mode::Weekend),
        _ => None,
    };
    let weekend = mode == Some(Mode::Weekend);
    let minutes_of = |t: u32| match find(t) {
        Some(n) => num(&n, "DURATION_MINUTES").or(Some(0)),
        None if weekend => Some(0), // left out of the weekend
        None => None,
    };
    AcState {
        mode,
        minutes: race.as_ref().map(|n| if num(n, "LAPS").unwrap_or(0) == 0 { num(n, "DURATION_MINUTES").unwrap_or(0) } else { 0 }),
        practice_minutes: if weekend { minutes_of(1) } else { None },
        qualify_minutes: if weekend || mode == Some(Mode::Qualify) { minutes_of(2) } else { None },
        race_section: race.unwrap_or_else(|| "SESSION_0".into()),
    }
}

// ------------------------------------------------------------------ EVO

/// `GameModeType` (ClientCommandsUtil.proto), as embedded in AssettoCorsaEVO.exe
/// build 25170311. evoguard checks a new build still has every one of them.
pub const GAME_MODE_TYPES: [(&str, u64); 14] = [
    ("GameModeType_NONE", 0),
    ("GameModeType_RACE_WEEKEND", 1),
    ("GameModeType_SRO_RACE", 2),
    ("GameModeType_INSTANT_RACE", 3),
    ("GameModeType_SUPERPOLE", 4),
    ("GameModeType_FREEROAM", 5),
    ("GameModeType_DRIFT", 6),
    ("GameModeType_RALLY", 7),
    ("GameModeType_HOTSTINT", 8),
    ("GameModeType_HOTLAP", 9),
    ("GameModeType_PRACTICE", 10),
    ("GameModeType_TEST_DRIVE", 11),
    ("GameModeType_A_TO_B", 12),
    ("GameModeType_FREEROAM_HOTLAP", 13), // build 27201243
];

/// The session types offered even before EVO has a save for them, in menu order.
pub const EVO_OFFERED: [(&str, &str); 7] = [
    ("PRACTICE", "Practice"),
    ("HOTLAP", "Hotlap"),
    ("HOTSTINT", "Hotstint"),
    ("SUPERPOLE", "Superpole"),
    ("INSTANT_RACE", "Race"),
    ("RACE_WEEKEND", "Race weekend"),
    ("FREEROAM", "Free roam"),
];

/// Free roam has its own options file, not a `.gamemodesave` (evofreeroam.rs).
pub const FREEROAM: &str = "FREEROAM";
pub const FREEROAM_HINT: &str = "Open Free roam once in EVO, then it appears here.";

pub const MISSING_HINT: &str = "Start this mode once in EVO, then it appears here.";

/// `GameModeSave.type` (2), `.sessions` (3); in a session, `time_of_day` (4) and `track_item` (5);
/// `LastGameMode.type` (1), `.weather_type` (2).
const SAVE_TYPE: u32 = 2;
const SESSIONS: u32 = 3;
const TIME_OF_DAY: u32 = 4;
const TRACK_ITEM: u32 = 5;
const LAST_TYPE: u32 = 1;
const LAST_WEATHER: u32 = 2;

pub fn type_num(name: &str) -> Option<u64> {
    GAME_MODE_TYPES.iter().find(|(n, _)| n.strip_prefix("GameModeType_") == Some(name)).map(|(_, v)| *v)
}

pub fn type_name(num: u64) -> Option<&'static str> {
    GAME_MODE_TYPES.iter().find(|(_, v)| *v == num).and_then(|(n, _)| n.strip_prefix("GameModeType_"))
}

/// Practice and Race have their own writer (evolaunch.rs).
pub fn base(name: &str) -> Option<evolaunch::Mode> {
    match name {
        "PRACTICE" => Some(evolaunch::Mode::Practice),
        "INSTANT_RACE" => Some(evolaunch::Mode::Race),
        _ => None,
    }
}

pub fn file_of(name: &str) -> String {
    format!("GameModes/GameModeType_{name}.gamemodesave")
}

fn label_of(name: &str) -> String {
    if let Some((_, l)) = EVO_OFFERED.iter().find(|(n, _)| *n == name) {
        return l.to_string();
    }
    let words = name.to_lowercase().replace('_', " ");
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// The modes EVO has a save for: `GameModeType_<X>.gamemodesave` in `GameModes`.
pub fn found_modes(saved: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(saved.join("GameModes"))
        .map(|r| {
            r.flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    let x = n.strip_prefix("GameModeType_")?.strip_suffix(".gamemodesave")?;
                    (!x.is_empty() && x.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')).then(|| x.to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The sessions of a save, if the file is one laptrace can rewrite exactly.
fn sessions(save: &[u8]) -> Option<Vec<Vec<pb::Field>>> {
    let top = pb::exact(save)?;
    let s: Option<Vec<_>> = top.iter().filter(|f| f.num == SESSIONS).map(|f| if let Val::Len(b) = &f.val { pb::exact(b) } else { None }).collect();
    s.filter(|s| !s.is_empty())
}

/// Why a template cannot be written, if it cannot.
pub fn template_problem(save: &[u8], name: &str) -> Option<String> {
    let Some(num) = type_num(name) else { return Some(format!("laptrace does not know the mode {name}.")) };
    let Some(top) = pb::exact(save) else { return Some("This save is not in a form laptrace can rewrite exactly.".into()) };
    if pb::uint(&top, SAVE_TYPE).unwrap_or(0) != num {
        return Some("This save holds another mode.".into());
    }
    if sessions(save).is_none() {
        return Some("This save has no session laptrace can read.".into());
    }
    None
}

#[derive(Clone, Debug, Serialize)]
pub struct EvoType {
    /// `GameModeType_<name>`.
    pub name: String,
    pub label: String,
    pub num: Option<u64>,
    /// Practice or Race: picked through the launcher's own writer.
    pub base: Option<evolaunch::Mode>,
    /// EVO has a save for it.
    pub found: bool,
    /// laptrace can write it.
    pub ready: bool,
    pub note: Option<String>,
    /// Sessions in the template (a race weekend has several).
    pub sessions: usize,
    /// Other modes only (Practice and Race list theirs in /api/evo/launch).
    pub tracks: Vec<Track>,
    pub current: Option<evolaunch::Current>,
    /// Free roam only: its options now and the spawn points offered.
    pub free_roam: Option<FreeRoam>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FreeRoam {
    pub options: crate::evofreeroam::Options,
    pub spawns: Vec<crate::evofreeroam::Spawn>,
    /// Landmarks, garages, fuel stations: the map's context.
    pub places: Vec<crate::evofreeroam::Place>,
}

fn free_roam_type(d: &Dirs, spawns: &[u8]) -> EvoType {
    let save = std::fs::read(d.saved.join(crate::evofreeroam::FILE)).ok();
    let options = save.as_deref().and_then(crate::evofreeroam::current);
    let ready = options.is_some();
    EvoType {
        name: FREEROAM.into(),
        label: label_of(FREEROAM),
        num: type_num(FREEROAM),
        base: None,
        found: save.is_some(),
        ready,
        note: match (&save, ready) {
            (None, _) => Some(FREEROAM_HINT.into()),
            (Some(_), false) => Some("This save is not in a form laptrace can rewrite exactly.".into()),
            _ => None,
        },
        sessions: 1,
        tracks: vec![],
        current: options.as_ref().map(|o| evolaunch::Current { track: None, laps: None, opponents: None, time: o.time }),
        free_roam: options.map(|options| FreeRoam { options, spawns: crate::evofreeroam::spawns(spawns), places: crate::evofreeroam::places(spawns) }),
    }
}

/// Every save of the mode, the one on disk first, then our backups (newest first).
fn saves_of(d: &Dirs, name: &str) -> Vec<Vec<u8>> {
    let rel = file_of(name);
    let mut roots = vec![d.saved.clone()];
    roots.extend(evolaunch::backups(&d.backups).into_iter().filter(|b| *b >= d.since_ms).map(|b| d.backups.join(b.to_string())));
    roots.iter().filter_map(|r| std::fs::read(r.join(&rel)).ok()).collect()
}

/// The tracks a non-base mode can be given: the items EVO wrote into its saves,
/// and, when one is byte for byte a content item of Practice or Race, every
/// content item of that kind.
pub fn mode_tracks(saves: &[Vec<u8>], content: &[(evolaunch::Mode, Vec<u8>)]) -> Vec<Track> {
    let mut out: BTreeMap<String, Track> = BTreeMap::new();
    for b in saves {
        if let Some(t) = evolaunch::saved_item(b) {
            out.entry(t.key.clone()).or_insert(t);
        }
    }
    let kin = content.iter().find(|(_, raw)| out.values().any(|t| &t.raw == raw)).map(|(m, _)| *m);
    if let Some(kin) = kin {
        for (_, raw) in content.iter().filter(|(m, _)| *m == kin) {
            if let Some(mut t) = evolaunch::track_item(raw) {
                t.seen = false;
                t.source = Source::Content;
                out.entry(t.key.clone()).or_insert(t);
            }
        }
    }
    out.into_values().collect()
}

pub fn evo_types(d: &Dirs, content: &[(evolaunch::Mode, Vec<u8>)], spawns: &[u8]) -> Vec<EvoType> {
    let found = found_modes(&d.saved);
    let mut names: Vec<String> = EVO_OFFERED.iter().map(|(n, _)| n.to_string()).collect();
    names.extend(found.iter().filter(|n| !names.contains(n)).cloned().collect::<Vec<_>>());
    names
        .into_iter()
        .map(|name| {
            if name == FREEROAM {
                return free_roam_type(d, spawns);
            }
            let save = std::fs::read(d.saved.join(file_of(&name))).ok();
            let problem = save.as_deref().and_then(|b| template_problem(b, &name));
            let b = base(&name);
            let ready = save.is_some() && problem.is_none();
            EvoType {
                label: label_of(&name),
                num: type_num(&name),
                base: b,
                found: save.is_some(),
                ready,
                note: if save.is_none() { Some(MISSING_HINT.into()) } else { problem },
                sessions: save.as_deref().and_then(sessions).map_or(0, |s| s.len()),
                tracks: if b.is_none() && ready { mode_tracks(&saves_of(d, &name), content) } else { vec![] },
                current: save.as_deref().and_then(evolaunch::current),
                free_roam: None,
                name,
            }
        })
        .collect()
}

/// The mode `LastGameMode` opens EVO's menu on.
pub fn last_type(last: &[u8]) -> Option<String> {
    pb::parse(last).map(|f| pb::uint(&f, LAST_TYPE).unwrap_or(0)).and_then(type_name).map(String::from)
}

/// A template with `track` in every session that has a track, and the start
/// time in a one-session template.
pub fn edit_template(save: &[u8], track: Option<&[u8]>, time: Option<(u64, u64)>) -> Result<Vec<u8>, String> {
    let mut top = pb::exact(save).ok_or("save does not re-encode byte for byte")?;
    let count = top.iter().filter(|f| f.num == SESSIONS).count();
    if time.is_some() && count != 1 {
        return Err("the start time can only be set for a one-session mode".into());
    }
    for f in top.iter_mut().filter(|f| f.num == SESSIONS) {
        let Val::Len(b) = &f.val else { return Err("a session is not a message".into()) };
        if let Some(t) = track {
            let mut s = pb::exact(b).ok_or("session does not re-encode byte for byte")?;
            if pb::bytes(&s, TRACK_ITEM).is_some() {
                pb::set(&mut s, TRACK_ITEM, Val::Len(t.to_vec()));
            }
            f.val = Val::Len(pb::encode(&s));
        }
    }
    let mut out = pb::encode(&top);
    if let Some(tm) = time {
        if pb::bytes(&sessions(&out).ok_or("no session")?[0], TIME_OF_DAY).is_none() {
            return Err("this session has no time of day".into());
        }
        out = evolaunch::edit_session(&out, None, None, None, Some(tm))?;
    }
    Ok(out)
}

/// `LastGameMode` with the mode number and the weather.
pub fn edit_last(last: &[u8], num: u64, weather: Option<u64>) -> Result<Vec<u8>, String> {
    let mut f = pb::exact(last).ok_or("last game mode does not re-encode byte for byte")?;
    let int = |f: &mut Vec<pb::Field>, n: u32, v: u64| if v == 0 { f.retain(|x| x.num != n) } else { pb::set(f, n, Val::Varint(v)) };
    int(&mut f, LAST_TYPE, num);
    if let Some(w) = weather {
        if w as usize >= evolaunch::WEATHER.len() {
            return Err(format!("unknown weather {w}"));
        }
        int(&mut f, LAST_WEATHER, w);
    }
    Ok(pb::encode(&f))
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct EvoPick {
    /// `GameModeType_<game_mode>`, not Practice or Race.
    pub game_mode: String,
    pub track: Option<String>,
    /// A car GUID from the car list.
    pub car: Option<String>,
    pub weather: Option<u64>,
    /// "HH:MM", one-session modes only.
    pub time: Option<String>,
    /// Assists only (#163): session length and AI belong to Practice and Race.
    #[serde(flatten)]
    pub opts: crate::evoopts::Opts,
    /// Free roam's own options (evofreeroam.rs).
    #[serde(default)]
    pub free_roam: crate::evofreeroam::Pick,
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("laptrace-tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Write a pick for a mode other than Practice and Race into EVO's saves,
/// with a backup next to evolaunch's (its Restore puts it back).
pub fn evo_prepare(d: &Dirs, p: &EvoPick, running: bool, content: &[(evolaunch::Mode, Vec<u8>)]) -> Result<Written, String> {
    if running {
        return Err("EVO is running. Close it first.".into());
    }
    let name = p.game_mode.as_str();
    if base(name).is_some() {
        return Err(format!("{} is set through /api/evo/prepare.", label_of(name)));
    }
    if name == FREEROAM {
        return free_roam_prepare(d, p);
    }
    let num = type_num(name).ok_or(format!("unknown session type {name}"))?;
    let rel = file_of(name);
    let read = |rel: &str| std::fs::read(d.saved.join(rel)).map_err(|e| format!("{rel}: {e}"));
    let save = std::fs::read(d.saved.join(&rel)).map_err(|_| format!("{}: {MISSING_HINT}", label_of(name)))?;
    if let Some(why) = template_problem(&save, name) {
        return Err(why);
    }
    if p.opts.minutes.is_some() || p.opts.ai_min.is_some() || p.opts.ai_max.is_some() || p.opts.ai_aggression.is_some() {
        return Err(format!("Session length and AI are not set for {} yet.", label_of(name)));
    }
    let track = match &p.track {
        Some(k) => Some(mode_tracks(&saves_of(d, name), content).into_iter().find(|t| &t.key == k).ok_or(format!("{k} is not a track laptrace can write for {}", label_of(name)))?),
        None => None,
    };
    let time = match &p.time {
        Some(t) => Some(evolaunch::parse_time(t).ok_or(format!("bad time {t}"))?),
        None => None,
    };
    let garage = evolaunch::garage_rel(&d.saved);
    let car = car_of(d, p)?;

    // every new file first; nothing is written unless all of them succeed
    let mut plan: Vec<(String, Vec<u8>, Vec<u8>)> = vec![(rel.clone(), save.clone(), edit_template(&save, track.as_ref().map(|t| &t.raw[..]), time)?)];
    let last = read(evolaunch::LAST_FILE)?;
    plan.push((evolaunch::LAST_FILE.into(), last.clone(), edit_last(&last, num, p.weather)?));
    if let (Some(g), Some(r)) = (car, &garage) {
        let b = read(r)?;
        plan.push((r.clone(), b.clone(), evolaunch::edit_garage(&b, g)?));
    }
    plan.extend(crate::evoopts::assist_plan(&d.saved, &p.opts)?);
    plan.retain(|(_, old, new)| old != new);
    if plan.is_empty() {
        return Ok(Written { backup: None, changed: vec![] });
    }

    let ts = write_plan(d, &plan)?;
    let now = std::fs::read(d.saved.join(&rel)).unwrap_or_default();
    let ok = last_type(&std::fs::read(d.saved.join(evolaunch::LAST_FILE)).unwrap_or_default()).as_deref() == Some(name)
        && track.as_ref().is_none_or(|t| sessions(&now).is_some_and(|ss| ss.iter().filter_map(|s| pb::bytes(s, TRACK_ITEM)).all(|b| b == &t.raw[..])))
        && time.is_none_or(|t| evolaunch::current(&now).and_then(|c| c.time) == Some(t))
        && car.is_none_or(|g| garage.as_ref().and_then(|r| std::fs::read(d.saved.join(r)).ok()).as_deref().and_then(evolaunch::selected_car) == Some(g));
    if !ok {
        return Err("written files do not decode to the pick; restore the backup".into());
    }
    Ok(Written { backup: Some(ts), changed: plan.into_iter().map(|(r, _, _)| r).collect() })
}

/// The car pick, checked as for the other modes.
fn car_of(d: &Dirs, p: &EvoPick) -> Result<Option<(u64, u64)>, String> {
    let Some(g) = &p.car else { return Ok(None) };
    let g = evolaunch::parse_guid(g).ok_or("bad car id")?;
    if evolaunch::garage_rel(&d.saved).is_none() {
        return Err("no single EVO profile found for the car pick".into());
    }
    if let Ok(map) = std::fs::read(d.saved.join(evolaunch::GUID_MAP)) {
        let known = evolaunch::known_guids(&map);
        if !known.is_empty() && !known.contains(&g) {
            return Err("EVO does not know that car".into());
        }
    }
    Ok(Some(g))
}

/// Back up, write (temp and rename) and read back every changed file of a plan.
fn write_plan(d: &Dirs, plan: &[(String, Vec<u8>, Vec<u8>)]) -> Result<u64, String> {
    let mut ts = evolaunch::now_ms();
    while d.backups.join(ts.to_string()).exists() {
        ts += 1;
    }
    for (r, old, _) in plan {
        let to = d.backups.join(ts.to_string()).join(r);
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| format!("backup: {e}"))?;
        std::fs::write(&to, old).map_err(|e| format!("backup {r}: {e}"))?;
    }
    for (r, _, new) in plan {
        write_atomic(&d.saved.join(r), new).map_err(|e| format!("write {r}: {e}"))?;
    }
    for (r, _, new) in plan {
        let back = std::fs::read(d.saved.join(r)).map_err(|e| format!("read back {r}: {e}"))?;
        if &back != new || pb::exact(&back).is_none() {
            return Err(format!("{r} did not read back as written; restore the backup"));
        }
    }
    Ok(ts)
}

/// Free roam: its options file, the car and the assists. No track (always
/// Eifel) and no `LastGameMode` (EVO does not write it for free roam).
fn free_roam_prepare(d: &Dirs, p: &EvoPick) -> Result<Written, String> {
    use crate::evofreeroam as fr;
    let rel = fr::FILE.to_string();
    let save = std::fs::read(d.saved.join(&rel)).map_err(|_| FREEROAM_HINT.to_string())?;
    if p.track.is_some() {
        return Err("Free roam is always on Eifel; no track is set.".into());
    }
    if p.opts.minutes.is_some() || p.opts.ai_min.is_some() || p.opts.ai_max.is_some() || p.opts.ai_aggression.is_some() {
        return Err("Session length and AI are not set for Free roam.".into());
    }
    let time = match &p.time {
        Some(t) => Some(evolaunch::parse_time(t).ok_or(format!("bad time {t}"))?),
        None => None,
    };
    let car = car_of(d, p)?;
    let garage = evolaunch::garage_rel(&d.saved);
    let mut plan: Vec<(String, Vec<u8>, Vec<u8>)> = vec![(rel.clone(), save.clone(), fr::edit(&save, &p.free_roam, time, p.weather)?)];
    if let (Some(g), Some(r)) = (car, &garage) {
        let b = std::fs::read(d.saved.join(r)).map_err(|e| format!("{r}: {e}"))?;
        plan.push((r.clone(), b.clone(), evolaunch::edit_garage(&b, g)?));
    }
    plan.extend(crate::evoopts::assist_plan(&d.saved, &p.opts)?);
    plan.retain(|(_, old, new)| old != new);
    if plan.is_empty() {
        return Ok(Written { backup: None, changed: vec![] });
    }
    let ts = write_plan(d, &plan)?;
    let now = std::fs::read(d.saved.join(&rel)).unwrap_or_default();
    let ok = fr::matches(&now, &p.free_roam, time, p.weather)
        && car.is_none_or(|g| garage.as_ref().and_then(|r| std::fs::read(d.saved.join(r)).ok()).as_deref().and_then(evolaunch::selected_car) == Some(g));
    if !ok {
        return Err("written files do not decode to the pick; restore the backup".into());
    }
    Ok(Written { backup: Some(ts), changed: plan.into_iter().map(|(r, _, _)| r).collect() })
}

// ------------------------------------------------------------------ remembered type

const KEY: &str = "launcher_session_types";
pub const GAMES: [&str; 2] = ["ac", "evo"];

pub fn remembered(conn: &rusqlite::Connection) -> BTreeMap<String, String> {
    store::setting(conn, KEY).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

/// A session type id as the launchers send it ("weekend", "HOTLAP").
pub fn valid_type(t: &str) -> bool {
    !t.is_empty() && t.len() <= 32 && t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

pub fn remember(conn: &rusqlite::Connection, game: &str, ty: &str) -> Result<BTreeMap<String, String>, String> {
    if !GAMES.contains(&game) || !valid_type(ty) {
        return Err(format!("bad game or session type: {game} {ty}"));
    }
    let mut m = remembered(conn);
    m.insert(game.into(), ty.into());
    store::set_setting(conn, KEY, &serde_json::to_string(&m).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(m)
}

// ------------------------------------------------------------------ http

#[derive(Clone, Debug, Serialize)]
pub struct EvoTypes {
    pub types: Vec<EvoType>,
    /// The mode EVO's menu opens on.
    pub last: Option<String>,
    /// The type last picked in laptrace.
    pub remembered: Option<String>,
}

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/evo/session-types", get(evo_types_http))
        .route("/api/evo/session-prepare", post(evo_prepare_http))
        .route("/api/launcher/session-types", get(remembered_http).post(remember_http))
}

type Err = (StatusCode, String);

fn err(e: String) -> Err {
    (StatusCode::CONFLICT, e)
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<Json<T>, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| err(e.to_string()))?.map(Json).map_err(err)
}

async fn evo_types_http(State(app): State<crate::Shared>) -> Result<Json<EvoTypes>, Err> {
    let db = app.db_path.clone();
    blocking(move || {
        let d = Dirs::new(&db);
        let items = evolaunch::content_items(&crate::evocontent::load(&db));
        let remembered = store::open(&db).ok().and_then(|c| remembered(&c).remove("evo"));
        Ok(EvoTypes {
            types: evo_types(&d, &items, &std::fs::read(crate::evocontent::cache_dir(&db).join(crate::evofreeroam::SPAWNS_CACHE)).unwrap_or_default()),
            last: std::fs::read(d.saved.join(evolaunch::LAST_FILE)).ok().as_deref().and_then(last_type),
            remembered,
        })
    })
    .await
}

async fn evo_prepare_http(State(app): State<crate::Shared>, Json(p): Json<EvoPick>) -> Result<Json<Written>, Err> {
    let db = app.db_path.clone();
    blocking(move || {
        if p.game_mode == FREEROAM { crate::evoguard::may_write_free_roam(&db)? } else { crate::evoguard::may_write(&db)? }
        evo_prepare(&Dirs::new(&db), &p, evolaunch::evo_running(), &evolaunch::content_items(&crate::evocontent::load(&db)))
    })
    .await
}

async fn remembered_http(State(app): State<crate::Shared>) -> Result<Json<BTreeMap<String, String>>, Err> {
    let db = app.db_path.clone();
    blocking(move || Ok(store::open(&db).map(|c| remembered(&c)).unwrap_or_default())).await
}

#[derive(Deserialize)]
struct RememberBody {
    game: String,
    #[serde(rename = "type")]
    ty: String,
}

async fn remember_http(State(app): State<crate::Shared>, Json(b): Json<RememberBody>) -> Result<Json<BTreeMap<String, String>>, Err> {
    let db = app.db_path.clone();
    blocking(move || remember(&store::open(&db).map_err(|e| e.to_string())?, &b.game, &b.ty)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aclaunch::{edit, resolve, Car, Content, Skin, Track as AcTrack};
    use crate::evostats::CarStats;

    // ---------------------------------------------------------------- AC

    const CM: &str = include_str!("../testdata/ac/race-cm.ini");

    fn content() -> Content {
        let car = Car { id: "ks_mazda_mx5_cup".into(), name: "MX5".into(), brand: String::new(), class: "race".into(), year: None, power: String::new(), weight: String::new(), skin: "00_official".into(), skins: 3, stats: CarStats::default() };
        let track = AcTrack { key: "lilski_road_america|".into(), id: "lilski_road_america".into(), layout: String::new(), name: "Road America".into(), country: String::new(), length_m: None, pits: Some(24), ai: true, preview: true, outline: true, geo: None };
        Content { cars: vec![car], tracks: vec![track], weather: vec![] }
    }

    fn skins(_: &str) -> Vec<Skin> {
        ["00_official", "04_cup_29", "01_cup_07"].map(|id| Skin { id: id.into(), name: id.into(), driver: String::new(), country: String::new(), number: String::new() }).into()
    }

    fn run(p: Pick) -> Ini {
        let old = Ini::parse(CM);
        edit(&old, &resolve(&p, &old, &content(), &skins).unwrap())
    }

    /// The sessions and the keys a session type owns, as text: what the tests compare.
    fn sessions_text(f: &Ini) -> String {
        let mut out = String::new();
        for (n, keys) in &f.sections {
            if n.starts_with("SESSION_") || n == "GROOVE" || n == "GHOST_CAR" {
                out.push_str(&format!("[{n}]\n"));
                for (k, v) in keys {
                    out.push_str(&format!("{k}={v}\n"));
                }
            }
        }
        for k in ["CARS", "AI_LEVEL", "RACE_LAPS"] {
            out.push_str(&format!("RACE.{k}={}\n", f.get("RACE", k).unwrap_or("-")));
        }
        out.push_str(&format!("CAR_1.AI_LEVEL={}\n", f.get("CAR_1", "AI_LEVEL").unwrap_or("-")));
        out
    }

    fn pick(mode: Mode) -> Pick {
        Pick { mode: Some(mode), ai: Some(3), ai_level: Some(85), aggression: Some(40), ..Pick::default() }
    }

    const GHOST_OFF: &str = "[GHOST_CAR]\nENABLED=0\nFILE=\nLOAD=0\nPLAYING=0\nRECORDING=0\nSECONDS_ADVANTAGE=0.05\n";
    const GROOVE_30: &str = "[GROOVE]\nVIRTUAL_LAPS=10\nMAX_LAPS=30\nSTARTING_LAPS=0\n";

    #[test]
    fn practice() {
        let f = run(pick(Mode::Practice));
        assert_eq!(sessions_text(&f), format!("{GHOST_OFF}{GROOVE_30}[SESSION_0]\nNAME=Practice\nTYPE=1\nDURATION_MINUTES=0\nSPAWN_SET=PIT\nRACE.CARS=1\nRACE.AI_LEVEL=90\nRACE.RACE_LAPS=5\nCAR_1.AI_LEVEL=-\n"));
        assert_eq!(ac_current(&f).mode, Some(Mode::Practice));
    }

    #[test]
    fn hotlap() {
        let f = run(pick(Mode::Hotlap));
        assert_eq!(
            sessions_text(&f),
            "[GHOST_CAR]\nENABLED=0\nFILE=\nLOAD=1\nPLAYING=1\nRECORDING=1\nSECONDS_ADVANTAGE=0\n[GROOVE]\nVIRTUAL_LAPS=10\nMAX_LAPS=1\nSTARTING_LAPS=1\n[SESSION_0]\nNAME=Hotlap\nTYPE=4\nDURATION_MINUTES=0\nSPAWN_SET=HOTLAP_START\nRACE.CARS=1\nRACE.AI_LEVEL=90\nRACE.RACE_LAPS=5\nCAR_1.AI_LEVEL=-\n"
        );
        assert_eq!(ac_current(&f).mode, Some(Mode::Hotlap));
    }

    #[test]
    fn qualify() {
        let f = run(Pick { qualify_minutes: Some(20), ..pick(Mode::Qualify) });
        assert_eq!(sessions_text(&f), format!("{GHOST_OFF}{GROOVE_30}[SESSION_0]\nNAME=Qualifying\nDURATION_MINUTES=20\nSPAWN_SET=PIT\nTYPE=2\nRACE.CARS=4\nRACE.AI_LEVEL=90\nRACE.RACE_LAPS=5\nCAR_1.AI_LEVEL=85\n"));
        assert_eq!(f.get("CAR_3", "AI_AGGRESSION"), Some("40"));
        let c = crate::aclaunch::current(&f);
        assert_eq!((c.mode, c.qualify_minutes, c.ai), (Some(Mode::Qualify), Some(20), Some(3)));
        // the default length
        assert_eq!(run(pick(Mode::Qualify)).get("SESSION_0", "DURATION_MINUTES"), Some("15"));
    }

    #[test]
    fn race_by_laps() {
        let f = run(Pick { laps: Some(8), start: Some(2), minutes: Some(0), ..pick(Mode::Race) });
        assert_eq!(
            sessions_text(&f),
            format!("{GHOST_OFF}{GROOVE_30}[SESSION_0]\nNAME=Quick Race\nDURATION_MINUTES=0\nSPAWN_SET=START\nTYPE=3\nLAPS=8\nSTARTING_POSITION=2\nRACE.CARS=4\nRACE.AI_LEVEL=90\nRACE.RACE_LAPS=8\nCAR_1.AI_LEVEL=85\n")
        );
        let c = crate::aclaunch::current(&f);
        assert_eq!((c.mode, c.laps, c.minutes, c.start), (Some(Mode::Race), Some(8), Some(0), Some(2)));
    }

    #[test]
    fn race_by_time() {
        let f = run(Pick { minutes: Some(25), start: Some(4), ..pick(Mode::Race) });
        assert_eq!(
            sessions_text(&f),
            format!("{GHOST_OFF}{GROOVE_30}[SESSION_0]\nNAME=Quick Race\nDURATION_MINUTES=25\nSPAWN_SET=START\nTYPE=3\nLAPS=0\nSTARTING_POSITION=4\nRACE.CARS=4\nRACE.AI_LEVEL=90\nRACE.RACE_LAPS=0\nCAR_1.AI_LEVEL=85\n")
        );
        let c = crate::aclaunch::current(&f);
        assert_eq!((c.mode, c.laps, c.minutes), (Some(Mode::Race), None, Some(25)));
        // read back and written again: still by time, nothing picked
        let again = edit(&f, &resolve(&Pick::default(), &f, &content(), &skins).unwrap());
        assert_eq!(sessions_text(&again), sessions_text(&f));
        // back to laps
        let laps = edit(&f, &resolve(&Pick { minutes: Some(0), laps: Some(6), ..Pick::default() }, &f, &content(), &skins).unwrap());
        assert_eq!((laps.get("SESSION_0", "LAPS"), laps.get("SESSION_0", "DURATION_MINUTES")), (Some("6"), Some("0")));
    }

    #[test]
    fn race_weekend() {
        let f = run(Pick { laps: Some(12), practice_minutes: Some(20), qualify_minutes: Some(10), ..pick(Mode::Weekend) });
        assert_eq!(
            sessions_text(&f),
            format!(
                "{GHOST_OFF}{GROOVE_30}[SESSION_0]\nNAME=Practice\nDURATION_MINUTES=20\nSPAWN_SET=PIT\nTYPE=1\n[SESSION_1]\nNAME=Qualifying\nDURATION_MINUTES=10\nSPAWN_SET=PIT\nTYPE=2\n[SESSION_2]\nNAME=Race\nDURATION_MINUTES=0\nSPAWN_SET=START\nTYPE=3\nLAPS=12\nRACE.CARS=4\nRACE.AI_LEVEL=90\nRACE.RACE_LAPS=12\nCAR_1.AI_LEVEL=85\n"
            )
        );
        let c = crate::aclaunch::current(&f);
        assert_eq!((c.mode, c.laps, c.practice_minutes, c.qualify_minutes, c.minutes), (Some(Mode::Weekend), Some(12), Some(20), Some(10), Some(0)));
        // CM's defaults, and a weekend without practice, raced by time
        let d = run(pick(Mode::Weekend));
        assert_eq!((d.get("SESSION_0", "DURATION_MINUTES"), d.get("SESSION_1", "DURATION_MINUTES")), (Some("10"), Some("15")));
        let q = run(Pick { practice_minutes: Some(0), minutes: Some(30), ..pick(Mode::Weekend) });
        assert_eq!((q.get("SESSION_0", "NAME"), q.get("SESSION_1", "NAME"), q.get("SESSION_1", "DURATION_MINUTES"), q.get("SESSION_1", "LAPS")), (Some("Qualifying"), Some("Race"), Some("30"), Some("0")));
        assert!(q.section("SESSION_2").is_none());
        let c = crate::aclaunch::current(&q);
        assert_eq!((c.mode, c.practice_minutes, c.minutes), (Some(Mode::Weekend), Some(0), Some(30)));
        // a weekend over a weekend leaves no stale session behind
        let back = edit(&f, &resolve(&Pick { mode: Some(Mode::Race), ..Pick::default() }, &f, &content(), &skins).unwrap());
        assert!(back.section("SESSION_1").is_none() && back.section("SESSION_2").is_none());
    }

    #[test]
    fn refuses_bad_lengths() {
        let old = Ini::parse(CM);
        let bad = |p: Pick| resolve(&p, &old, &content(), &skins).unwrap_err();
        assert!(bad(Pick { minutes: Some(601), ..pick(Mode::Race) }).contains("up to 600"));
        assert!(bad(Pick { qualify_minutes: Some(0), ..pick(Mode::Qualify) }).contains("needs a length"));
    }

    #[test]
    fn reads_what_content_manager_wrote() {
        // CM's own weekend (WeekendProperties) and a file from AC's own launcher (ui.js order)
        let cm = "[SESSION_0]\r\nNAME=Practice\r\nDURATION_MINUTES=15\r\nSPAWN_SET=PIT\r\nTYPE=1\r\n\r\n[SESSION_1]\r\nNAME=Qualifying\r\nDURATION_MINUTES=30\r\nSPAWN_SET=PIT\r\nTYPE=2\r\n\r\n[SESSION_2]\r\nNAME=Race\r\nDURATION_MINUTES=0\r\nSPAWN_SET=START\r\nTYPE=3\r\nLAPS=7\r\n\r\n";
        assert_eq!(
            ac_current(&Ini::parse(cm)),
            AcState { mode: Some(Mode::Weekend), minutes: Some(0), practice_minutes: Some(15), qualify_minutes: Some(30), race_section: "SESSION_2".into() }
        );
        let ks = "[SESSION_0]\r\nNAME=Hotlap\r\nTYPE=4\r\nDURATION_MINUTES=0\r\nSPAWN_SET=HOTLAP_START\r\n\r\n";
        assert_eq!(ac_current(&Ini::parse(ks)).mode, Some(Mode::Hotlap));
        assert_eq!(ac_current(&Ini::default()).mode, None);
    }

    // ---------------------------------------------------------------- EVO

    const PRACTICE: &[u8] = include_bytes!("../testdata/evo/GameModeType_PRACTICE.gamemodesave");
    const RACE: &[u8] = include_bytes!("../testdata/evo/GameModeType_INSTANT_RACE.gamemodesave");
    const LAST: &[u8] = include_bytes!("../testdata/evo/gamemode.lastgamemode");

    /// A test-only template: a real save with its type changed (EVO never wrote it).
    fn as_mode(save: &[u8], num: u64, sessions: usize) -> Vec<u8> {
        let mut top = pb::exact(save).unwrap();
        pb::set(&mut top, SAVE_TYPE, Val::Varint(num));
        let s = top.iter().find(|f| f.num == SESSIONS).unwrap().clone();
        let at = top.iter().position(|f| f.num == SESSIONS).unwrap();
        for _ in 1..sessions {
            top.insert(at, s.clone());
        }
        let out = pb::encode(&top);
        assert!(pb::exact(&out).is_some());
        out
    }

    fn scratch(name: &str) -> Dirs {
        let root = std::env::temp_dir().join(format!("laptrace-sessiontypes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let saved = root.join("saved");
        std::fs::create_dir_all(saved.join("GameModes")).unwrap();
        std::fs::write(saved.join(evolaunch::PRACTICE_FILE), PRACTICE).unwrap();
        std::fs::write(saved.join(evolaunch::RACE_FILE), RACE).unwrap();
        std::fs::write(saved.join(evolaunch::LAST_FILE), LAST).unwrap();
        Dirs { saved, backups: root.join("backups"), since_ms: 0 }
    }

    #[test]
    fn enum_is_the_exes() {
        assert_eq!((type_num("HOTLAP"), type_num("RACE_WEEKEND"), type_num("PRACTICE"), type_num("INSTANT_RACE")), (Some(9), Some(1), Some(10), Some(3)));
        for m in evolaunch::Mode::ALL {
            let name = EVO_OFFERED.iter().map(|(n, _)| *n).find(|n| base(n) == Some(m)).unwrap();
            assert_eq!(type_num(name), Some(m.type_num()), "evolaunch and the enum agree on {name}");
        }
        assert_eq!(last_type(LAST).as_deref().and_then(base), evolaunch::last_mode(LAST));
    }

    #[test]
    fn detects_templates_and_greys_the_rest() {
        let d = scratch("detect");
        std::fs::write(d.saved.join(file_of("HOTLAP")), as_mode(PRACTICE, 9, 1)).unwrap();
        std::fs::write(d.saved.join(file_of("DRIFT")), as_mode(PRACTICE, 6, 1)).unwrap();
        std::fs::write(d.saved.join(file_of("SUPERPOLE")), b"\xffnot a save").unwrap();
        std::fs::write(d.saved.join("GameModes/notes.txt"), b"x").unwrap();
        assert_eq!(found_modes(&d.saved), ["DRIFT", "HOTLAP", "INSTANT_RACE", "PRACTICE", "SUPERPOLE"]);
        let t = evo_types(&d, &[], &[]);
        let names: Vec<&str> = t.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["PRACTICE", "HOTLAP", "HOTSTINT", "SUPERPOLE", "INSTANT_RACE", "RACE_WEEKEND", "FREEROAM", "DRIFT"], "offered first, then any other save found");
        let by = |n: &str| t.iter().find(|x| x.name == n).unwrap();
        assert!(by("PRACTICE").ready && by("PRACTICE").base.is_some() && by("PRACTICE").tracks.is_empty());
        assert!(by("HOTLAP").ready && by("HOTLAP").base.is_none());
        assert_eq!(by("HOTLAP").tracks.iter().map(|t| t.key.as_str()).collect::<Vec<_>>(), ["Kyalami|GP"]);
        assert_eq!((by("DRIFT").label.as_str(), by("DRIFT").ready), ("Drift", true));
        for n in ["HOTSTINT", "RACE_WEEKEND"] {
            assert!(!by(n).found && !by(n).ready);
            assert_eq!(by(n).note.as_deref(), Some(MISSING_HINT));
        }
        assert!(by("SUPERPOLE").found && !by("SUPERPOLE").ready && by("SUPERPOLE").note.as_deref().unwrap().contains("exactly"));
        // a save of another mode under this name is not written
        assert!(template_problem(PRACTICE, "HOTLAP").unwrap().contains("another mode"));
        assert!(template_problem(PRACTICE, "PRACTICE").is_none() && template_problem(RACE, "INSTANT_RACE").is_none());
    }

    #[test]
    fn kin_content_offers_every_layout_of_that_kind() {
        let hot = as_mode(PRACTICE, 9, 1);
        let own = evolaunch::saved_item(&hot).unwrap();
        let other = {
            let mut f = pb::parse(&own.raw).unwrap();
            pb::set(&mut f, 2, Val::Len(b"Monza".to_vec()));
            pb::encode(&f)
        };
        let content = vec![(evolaunch::Mode::Practice, own.raw.clone()), (evolaunch::Mode::Practice, other.clone()), (evolaunch::Mode::Race, b"\x12\x03Spa".to_vec())];
        let keys = |ts: Vec<Track>| ts.into_iter().map(|t| (t.key, t.source)).collect::<Vec<_>>();
        assert_eq!(keys(mode_tracks(&[hot.clone()], &content)), [("Kyalami|GP".into(), Source::Save), ("Monza|GP".into(), Source::Content)]);
        // the saved item is not one the tables build: only what EVO wrote
        assert_eq!(keys(mode_tracks(&[hot], &content[1..])), [("Kyalami|GP".into(), Source::Save)]);
    }

    #[test]
    fn edits_every_session_and_nothing_else() {
        let wk = as_mode(RACE, 1, 3);
        let monza = {
            let mut f = pb::parse(&evolaunch::saved_item(&wk).unwrap().raw).unwrap();
            pb::set(&mut f, 2, Val::Len(b"Monza".to_vec()));
            pb::encode(&f)
        };
        let b = edit_template(&wk, Some(&monza), None).unwrap();
        let ss = sessions(&b).unwrap();
        assert_eq!(ss.len(), 3);
        assert!(ss.iter().all(|s| pb::bytes(s, TRACK_ITEM) == Some(&monza[..])));
        let orig = evolaunch::saved_item(&wk).unwrap().raw;
        assert_eq!(edit_template(&b, Some(&orig), None).unwrap(), wk, "and back, byte for byte");
        assert!(edit_template(&wk, None, Some((14, 0))).unwrap_err().contains("one-session"));
        let hot = as_mode(PRACTICE, 9, 1);
        let t = edit_template(&hot, None, Some((14, 30))).unwrap();
        assert_eq!(evolaunch::current(&t).unwrap().time, Some((14, 30)));
        // LastGameMode: the type and the weather, back to the same bytes
        let l = edit_last(LAST, 9, Some(5)).unwrap();
        assert_eq!(last_type(&l).as_deref(), Some("HOTLAP"));
        assert_eq!(evolaunch::last_weather(&l), Some(5));
        let was = evolaunch::last_weather(LAST);
        assert_eq!(edit_last(&l, type_num(&last_type(LAST).unwrap()).unwrap(), was).unwrap(), LAST);
        assert!(edit_last(LAST, 9, Some(99)).is_err());
    }

    #[test]
    fn free_roam_is_offered_and_written() {
        const FR: &[u8] = include_bytes!("../testdata/evo/free_roam.freeroamoptions");
        let d = scratch("freeroam");
        let fr = |d: &Dirs| evo_types(d, &[], include_bytes!("../testdata/evo/freeroam_spawns.table")).into_iter().find(|t| t.name == FREEROAM).unwrap();
        let t = fr(&d);
        assert!(!t.found && !t.ready && t.note.as_deref() == Some(FREEROAM_HINT), "greyed until EVO wrote its options");
        let pick = EvoPick {
            game_mode: FREEROAM.into(),
            weather: Some(5),
            time: Some("07:30".into()),
            free_roam: crate::evofreeroam::Pick { spawn: Some("5723758932773942744".into()), traffic: Some(3), ..Default::default() },
            ..EvoPick::default()
        };
        assert!(evo_prepare(&d, &pick, false, &[]).is_err(), "no options file yet");
        std::fs::write(d.saved.join(crate::evofreeroam::FILE), FR).unwrap();
        let t = fr(&d);
        assert!(t.ready && t.found && t.base.is_none());
        let f = t.free_roam.unwrap();
        assert_eq!((f.spawns.len(), f.options.traffic, t.current.unwrap().time), (13, 2, Some((14, 29))));
        assert!(evo_prepare(&d, &pick, true, &[]).is_err(), "not while EVO runs");
        assert!(evo_prepare(&d, &EvoPick { track: Some("Kyalami|GP".into()), ..pick.clone() }, false, &[]).is_err(), "no track for free roam");
        let w = evo_prepare(&d, &pick, false, &[]).unwrap();
        assert_eq!(w.changed, [crate::evofreeroam::FILE]);
        assert_eq!(std::fs::read(d.saved.join(evolaunch::LAST_FILE)).unwrap(), LAST, "LastGameMode is left alone");
        let o = crate::evofreeroam::current(&std::fs::read(d.saved.join(crate::evofreeroam::FILE)).unwrap()).unwrap();
        assert_eq!((o.spawn.as_deref(), o.traffic, o.weather, o.time), (Some("5723758932773942744"), 3, 5, Some((7, 30))));
        let backup = d.backups.join(w.backup.unwrap().to_string()).join(crate::evofreeroam::FILE);
        assert_eq!(std::fs::read(backup).unwrap(), FR);
        assert_eq!(evo_prepare(&d, &pick, false, &[]).unwrap().changed, Vec::<String>::new(), "already so: nothing written");
    }

    #[test]
    fn prepare_writes_backs_up_and_refuses() {
        let d = scratch("prepare");
        let hot = as_mode(PRACTICE, 9, 1);
        std::fs::write(d.saved.join(file_of("HOTLAP")), &hot).unwrap();
        let pick = |p: EvoPick| evo_prepare(&d, &p, false, &[]);
        assert!(pick(EvoPick { game_mode: "RACE_WEEKEND".into(), ..EvoPick::default() }).unwrap_err().contains("Start this mode once"));
        assert!(pick(EvoPick { game_mode: "PRACTICE".into(), ..EvoPick::default() }).unwrap_err().contains("/api/evo/prepare"));
        assert!(pick(EvoPick { game_mode: "HOTLAP".into(), track: Some("Monza|GP".into()), ..EvoPick::default() }).unwrap_err().contains("not a track"));
        let mut o = crate::evoopts::Opts::default();
        o.ai_min = Some(80);
        assert!(pick(EvoPick { game_mode: "HOTLAP".into(), opts: o, ..EvoPick::default() }).unwrap_err().contains("AI"));
        assert!(evo_prepare(&d, &EvoPick { game_mode: "HOTLAP".into(), ..EvoPick::default() }, true, &[]).unwrap_err().contains("running"));
        assert!(!d.backups.exists(), "nothing written by a refusal");

        let w = pick(EvoPick { game_mode: "HOTLAP".into(), track: Some("Kyalami|GP".into()), weather: Some(3), time: Some("16:15".into()), ..EvoPick::default() }).unwrap();
        assert_eq!(w.changed, [file_of("HOTLAP"), evolaunch::LAST_FILE.to_string()]);
        let last = std::fs::read(d.saved.join(evolaunch::LAST_FILE)).unwrap();
        assert_eq!((last_type(&last).as_deref(), evolaunch::last_weather(&last)), (Some("HOTLAP"), Some(3)));
        assert_eq!(evolaunch::current(&std::fs::read(d.saved.join(file_of("HOTLAP"))).unwrap()).unwrap().time, Some((16, 15)));
        let bk = d.backups.join(w.backup.unwrap().to_string());
        assert_eq!(std::fs::read(bk.join(file_of("HOTLAP"))).unwrap(), hot);
        assert_eq!(std::fs::read(bk.join(evolaunch::LAST_FILE)).unwrap(), LAST);
        // evolaunch's Restore puts it all back
        evolaunch::restore(&d, false).unwrap();
        assert_eq!(std::fs::read(d.saved.join(file_of("HOTLAP"))).unwrap(), hot);
        assert_eq!(std::fs::read(d.saved.join(evolaunch::LAST_FILE)).unwrap(), LAST);
        // the same pick twice writes nothing the second time
        let p = EvoPick { game_mode: "HOTLAP".into(), weather: Some(1), ..EvoPick::default() };
        assert!(pick(p.clone()).unwrap().backup.is_some());
        assert_eq!(pick(p).unwrap(), Written { backup: None, changed: vec![] });
    }

    #[test]
    fn remembers_per_game() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)").unwrap();
        assert!(remembered(&c).is_empty());
        remember(&c, "ac", "weekend").unwrap();
        remember(&c, "evo", "HOTLAP").unwrap();
        let m = remember(&c, "ac", "hotlap").unwrap();
        assert_eq!(m, remembered(&c));
        assert_eq!((m["ac"].as_str(), m["evo"].as_str()), ("hotlap", "HOTLAP"));
        assert!(remember(&c, "acc", "race").is_err());
        assert!(remember(&c, "ac", "x'; drop").is_err());
    }
}
