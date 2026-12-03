//! EVO launcher session options (#163): session length, AI strength and
//! aggressiveness, and the on/off driving assists, written into EVO's own saves
//! next to the track, car and weather that `evolaunch.rs` writes.
//!
//! Found by decoding the player's saves (build 25170311) with the schemas embedded
//! in `AssettoCorsaEVO.exe`, and diffing them against laptrace's backups of
//! older ones (docs/evo-launcher.md, "Session options"):
//!
//! | File | Field | What it is |
//! | --- | --- | --- |
//! | `GameModes/*.gamemodesave` | `sessions[0].duration` (2) when `duration_type` (3) = 1 | length in seconds (practice: 180 in the backups, 600 after the player set 10 min) |
//! | `GameModes/GameModeType_INSTANT_RACE.gamemodesave` | `sessions[0].min_strength` (30), `max_strength` (31) | AI strength range, 88 and 93 in the save |
//! | same | `sessions[0].aggressivness` (32) | `AiDriverData.AggressivnessCategory`: Safe 1, Normal 5, Competitive 10 |
//! | `AssistSettings/AssistPresetListType_CUSTOM.racingsettingsassistpreset` | `RacingSettingsAssistPreset` | each assist a `RacingSetting`: off 0, on 1, free 2 |
//! | `AssistSettings/current.assistpresetsave` | `AssistPresetSave.preset` (1) | the preset in use: the same bytes as the custom file |
//!
//! Not offered, because no save on disk holds them or their scale is unknown:
//! fuel, tyres and the setup (in `CarSetupData`, and EVO has saved no setup),
//! damage (`damage_rate`, a float never set in the save) and stability control
//! (a float with min/max, never set). See [`MISSING`].
//!
//! Every edit goes through `pb::exact`, like evolaunch.rs: a file is only
//! changed when parsing and re-encoding it unchanged gives back its bytes.

use crate::evolaunch::pb::{self, Field, Val};
use crate::evolaunch::{Dirs, Mode};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const ASSIST_FILE: &str = "AssistSettings/AssistPresetListType_CUSTOM.racingsettingsassistpreset";
pub const ASSIST_CURRENT: &str = "AssistSettings/current.assistpresetsave";
/// Files this module may change, for evolaunch's backup.
pub const FILES: [&str; 2] = [ASSIST_FILE, ASSIST_CURRENT];

/// `GameModeSave.sessions` (3); in `GameModeSelectionSession`: duration (2), duration_type (3).
const SESSIONS: u32 = 3;
const DURATION: u32 = 2;
const DURATION_TYPE: u32 = 3;
/// `GameModeSelectionDuration_TIME`.
const TIME: u64 = 1;
const MIN_STRENGTH: u32 = 30;
const MAX_STRENGTH: u32 = 31;
const AGGRESSION: u32 = 32;
/// `RacingSettingsAssistPreset.type` (10) and `AssistPresetListType_CUSTOM`; `AssistPresetSave.preset` (1).
const PRESET_TYPE: u32 = 10;
const CUSTOM: u64 = 4;
const PRESET: u32 = 1;

/// `AiDriverData.AggressivnessCategory` values offered (Undefined 0 and Preview 99 are not).
pub const AGGRESSION_LEVELS: [(u64, &str); 3] = [(1, "Safe"), (5, "Normal"), (10, "Competitive")];
/// AI strength laptrace writes. EVO's own slider limits are not in any file; 88-93 is what it saved.
pub const STRENGTH: (u64, u64) = (50, 100);
pub const MINUTES_MAX: u64 = 240;

/// (key, `RacingSettingsAssistPreset` field, label). All `RacingSetting` enums.
pub const ASSISTS: [(&str, u32, &str); 10] = [
    ("gearbox", 1, "Automatic gearbox"),
    ("clutch", 2, "Automatic clutch"),
    ("clutch_start", 7, "Automatic clutch at the start"),
    ("blip", 8, "Automatic blip on downshift"),
    ("pit_limiter", 12, "Automatic pit limiter"),
    ("ignition", 11, "Manual ignition"),
    ("start_assist", 13, "Standing start assist"),
    ("line", 6, "Racing line"),
    ("lights", 3, "Automatic lights"),
    ("wipers", 4, "Automatic wipers"),
];

/// What the launcher cannot offer yet, and what the player can do in EVO so it can.
pub const MISSING: [(&str, &str); 5] = [
    ("Fuel", "EVO keeps fuel in a car setup, and has saved none on disk. Save a setup with a fuel load in EVO's garage once."),
    ("Tyres", "The compound is in a car setup too, and there is none on disk. Save a setup in EVO's garage once."),
    ("Setup", "No saved setup on disk yet. Save one in EVO's garage once."),
    ("Damage", "In the assist file as a number EVO has never written (it is at its default). Set damage to something other than its default in EVO's custom assists once."),
    ("Stability control", "Also a number never written. Set it in EVO's custom assists once."),
];

/// The options picked, sent with the rest of the pick to `/api/evo/prepare`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Opts {
    /// Session length, for a session set in time.
    pub minutes: Option<u64>,
    /// Race only: AI strength range and aggressiveness (`AGGRESSION_LEVELS`).
    pub ai_min: Option<u64>,
    pub ai_max: Option<u64>,
    pub ai_aggression: Option<u64>,
    /// Assist key -> `RacingSetting` (0 off, 1 on, 2 free).
    pub assists: Option<BTreeMap<String, u64>>,
}

impl Opts {
    fn ai(&self) -> bool {
        self.ai_min.is_some() || self.ai_max.is_some() || self.ai_aggression.is_some()
    }
}

/// Set a proto3 integer: 0 is written by leaving the field out, as EVO does.
fn set_int(f: &mut Vec<Field>, num: u32, v: u64) {
    if v == 0 {
        f.retain(|x| x.num != num);
    } else {
        pb::set(f, num, Val::Varint(v));
    }
}

// ------------------------------------------------------------------ sessions

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ai {
    pub min: u64,
    pub max: u64,
    pub aggression: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionOpts {
    pub mode: Mode,
    /// Length in seconds, when the session is set in time.
    pub seconds: Option<u64>,
    /// Race only.
    pub ai: Option<Ai>,
}

fn session(save: &[u8]) -> Option<Vec<Field>> {
    pb::parse(pb::bytes(&pb::parse(save)?, SESSIONS)?)
}

pub fn read_session(save: &[u8], mode: Mode) -> Option<SessionOpts> {
    let s = session(save)?;
    let u = |n| pb::uint(&s, n).unwrap_or(0);
    Some(SessionOpts {
        mode,
        seconds: (pb::uint(&s, DURATION_TYPE) == Some(TIME)).then(|| u(DURATION)),
        ai: (mode == Mode::Race).then(|| Ai { min: u(MIN_STRENGTH), max: u(MAX_STRENGTH), aggression: u(AGGRESSION) }),
    })
}

/// A session save with the options in `o` applied. Unchanged bytes when `o`
/// has nothing for this session. AI options are ignored for practice.
pub fn edit_session(save: &[u8], mode: Mode, o: &Opts) -> Result<Vec<u8>, String> {
    let ai = mode == Mode::Race && o.ai();
    if o.minutes.is_none() && !ai {
        return Ok(save.to_vec());
    }
    let mut top = pb::exact(save).ok_or("save does not re-encode byte for byte")?;
    let at = top.iter().position(|f| f.num == SESSIONS && matches!(f.val, Val::Len(_))).ok_or("save has no session")?;
    let Val::Len(sb) = &top[at].val else { unreachable!() };
    let mut s = pb::exact(sb).ok_or("session does not re-encode byte for byte")?;
    if let Some(m) = o.minutes {
        if pb::uint(&s, DURATION_TYPE) != Some(TIME) {
            return Err("this session is not set in time".into());
        }
        if !(1..=MINUTES_MAX).contains(&m) {
            return Err(format!("{m} minutes out of range 1-{MINUTES_MAX}"));
        }
        pb::set(&mut s, DURATION, Val::Varint(m * 60));
    }
    if ai {
        let cur = |n| pb::uint(&s, n).unwrap_or(0);
        let (lo, hi) = (o.ai_min.unwrap_or(cur(MIN_STRENGTH)), o.ai_max.unwrap_or(cur(MAX_STRENGTH)));
        let ok = |v: u64| (STRENGTH.0..=STRENGTH.1).contains(&v);
        if (o.ai_min.is_some() || o.ai_max.is_some()) && (!ok(lo) || !ok(hi) || lo > hi) {
            return Err(format!("AI strength {lo}-{hi}: must be within {}-{}, lowest first", STRENGTH.0, STRENGTH.1));
        }
        if o.ai_min.is_some() || o.ai_max.is_some() {
            set_int(&mut s, MIN_STRENGTH, lo);
            set_int(&mut s, MAX_STRENGTH, hi);
        }
        if let Some(a) = o.ai_aggression {
            if !AGGRESSION_LEVELS.iter().any(|(v, _)| *v == a) {
                return Err(format!("unknown AI aggressiveness {a}"));
            }
            set_int(&mut s, AGGRESSION, a);
        }
    }
    top[at].val = Val::Len(pb::encode(&s));
    Ok(pb::encode(&top))
}

/// The written save decodes to what was asked.
pub fn session_matches(save: &[u8], mode: Mode, o: &Opts) -> bool {
    let Some(r) = read_session(save, mode) else { return false };
    let ai = r.ai.as_ref();
    o.minutes.is_none_or(|m| r.seconds == Some(m * 60))
        && (mode != Mode::Race
            || (o.ai_min.is_none_or(|v| ai.is_some_and(|a| a.min == v))
                && o.ai_max.is_none_or(|v| ai.is_some_and(|a| a.max == v))
                && o.ai_aggression.is_none_or(|v| ai.is_some_and(|a| a.aggression == v))))
}

// ------------------------------------------------------------------ assists

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Assist {
    pub key: &'static str,
    pub label: &'static str,
    /// 0 off, 1 on, 2 free.
    pub value: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AssistState {
    pub found: bool,
    pub writable: bool,
    pub note: Option<String>,
    pub values: Vec<Assist>,
}

/// The custom preset's fields, when both files are byte-exact and the custom
/// preset is the one in use.
fn assists_ok(custom: &[u8], current: &[u8]) -> Result<(Vec<Field>, Vec<Field>), String> {
    let c = pb::exact(custom).ok_or("EVO's custom assist file is not in a form laptrace can rewrite exactly.")?;
    let cur = pb::exact(current).ok_or("EVO's current assist file is not in a form laptrace can rewrite exactly.")?;
    if pb::uint(&c, PRESET_TYPE) != Some(CUSTOM) {
        return Err("EVO's custom assist file is not a custom preset.".into());
    }
    if pb::bytes(&cur, PRESET) != Some(custom) {
        return Err("EVO is not on its Custom assist preset. Pick Custom assists once in EVO.".into());
    }
    Ok((c, cur))
}

pub fn assist_values(custom: &[u8]) -> Vec<Assist> {
    let f = pb::parse(custom).unwrap_or_default();
    ASSISTS.iter().map(|(key, num, label)| Assist { key, label, value: pb::uint(&f, *num).unwrap_or(0) }).collect()
}

pub fn assist_state(custom: Option<&[u8]>, current: Option<&[u8]>) -> AssistState {
    match (custom, current) {
        (Some(c), Some(cur)) => {
            let r = assists_ok(c, cur);
            AssistState { found: true, writable: r.is_ok(), note: r.err(), values: assist_values(c) }
        }
        _ => AssistState { found: false, writable: false, note: Some("EVO has no custom assist file yet. Open its assist settings once.".into()), values: vec![] },
    }
}

/// New (custom file, current file) bytes with the assists in `changes` set.
pub fn edit_assists(custom: &[u8], current: &[u8], changes: &BTreeMap<String, u64>) -> Result<(Vec<u8>, Vec<u8>), String> {
    let (mut c, mut cur) = assists_ok(custom, current)?;
    for (k, v) in changes {
        let (_, num, _) = ASSISTS.iter().find(|a| a.0 == k).ok_or(format!("unknown assist {k}"))?;
        if *v > 2 {
            return Err(format!("{k}: unknown setting {v}"));
        }
        set_int(&mut c, *num, *v);
    }
    let nc = pb::encode(&c);
    pb::set(&mut cur, PRESET, Val::Len(nc.clone()));
    Ok((nc, pb::encode(&cur)))
}

/// (relative path, old bytes, new bytes) for evolaunch's write plan.
pub fn assist_plan(saved: &Path, o: &Opts) -> Result<Vec<(String, Vec<u8>, Vec<u8>)>, String> {
    let Some(ch) = o.assists.as_ref().filter(|c| !c.is_empty()) else { return Ok(vec![]) };
    let read = |rel: &str| std::fs::read(saved.join(rel)).map_err(|e| format!("{rel}: {e}"));
    let (c, cur) = (read(ASSIST_FILE)?, read(ASSIST_CURRENT)?);
    let (nc, ncur) = edit_assists(&c, &cur, ch)?;
    Ok(vec![(ASSIST_FILE.into(), c, nc), (ASSIST_CURRENT.into(), cur, ncur)])
}

/// After the write: the files on disk decode to the pick.
pub fn verify(saved: &Path, mode: Mode, o: &Opts) -> bool {
    let rd = |rel: &str| std::fs::read(saved.join(rel)).unwrap_or_default();
    if !session_matches(&rd(mode.file()), mode, o) {
        return false;
    }
    let Some(ch) = o.assists.as_ref().filter(|c| !c.is_empty()) else { return true };
    let (c, cur) = (rd(ASSIST_FILE), rd(ASSIST_CURRENT));
    let vals = assist_values(&c);
    assists_ok(&c, &cur).is_ok() && ch.iter().all(|(k, v)| vals.iter().any(|a| a.key == k && a.value == *v))
}

// ------------------------------------------------------------------ update guard (#150)

/// Change every option in a session save and change it back: the bytes must be the original ones.
pub fn session_check(save: &[u8], mode: Mode) -> Result<(), String> {
    const DIFFERS: &str = "changing a session option and back does not give the same bytes";
    let r = read_session(save, mode).ok_or("its session does not decode")?;
    if let Some(sec) = r.seconds.filter(|s| *s % 60 == 0 && (1..=MINUTES_MAX).contains(&(s / 60))) {
        let m = sec / 60;
        let b = edit_session(save, mode, &Opts { minutes: Some(m % MINUTES_MAX + 1), ..Opts::default() })?;
        if read_session(&b, mode).and_then(|x| x.seconds) != Some((m % MINUTES_MAX + 1) * 60) {
            return Err("a changed session length does not decode to the change".into());
        }
        if edit_session(&b, mode, &Opts { minutes: Some(m), ..Opts::default() })? != save {
            return Err(DIFFERS.into());
        }
    }
    let ok = |v: u64| (STRENGTH.0..=STRENGTH.1).contains(&v);
    if let Some(a) = r.ai.filter(|a| ok(a.min) && ok(a.max) && a.min <= a.max && AGGRESSION_LEVELS.iter().any(|l| l.0 == a.aggression)) {
        let other = AGGRESSION_LEVELS.iter().map(|l| l.0).find(|v| *v != a.aggression).unwrap_or(1);
        let to = Opts { ai_min: Some(STRENGTH.0), ai_max: Some(STRENGTH.0 + 1), ai_aggression: Some(other), ..Opts::default() };
        let b = edit_session(save, mode, &to)?;
        if !session_matches(&b, mode, &to) {
            return Err("changed AI options do not decode to the change".into());
        }
        if edit_session(&b, mode, &Opts { ai_min: Some(a.min), ai_max: Some(a.max), ai_aggression: Some(a.aggression), ..Opts::default() })? != save {
            return Err(DIFFERS.into());
        }
    }
    Ok(())
}

/// Turn every assist over and back: both files must come back to their bytes.
pub fn assist_check(custom: Option<&[u8]>, current: Option<&[u8]>) -> Result<String, String> {
    let (Some(c), Some(cur)) = (custom, current) else { return Ok("not there, so assists are left alone".into()) };
    assists_ok(c, cur)?;
    for a in assist_values(c) {
        let flip = BTreeMap::from([(a.key.to_string(), if a.value == 1 { 0 } else { 1 })]);
        let (nc, ncur) = edit_assists(c, cur, &flip)?;
        if assist_values(&nc).iter().find(|x| x.key == a.key).map(|x| x.value) != flip.values().next().copied() {
            return Err("a changed assist does not decode to the change".into());
        }
        if edit_assists(&nc, &ncur, &BTreeMap::from([(a.key.to_string(), a.value)]))? != (c.to_vec(), cur.to_vec()) {
            return Err("changing an assist and back does not give the same bytes".into());
        }
    }
    Ok(format!("{} assists, the same after a change and back", ASSISTS.len()))
}

/// (number, name, type, repeated, message or enum name), as in evoguard's MESSAGES.
pub type Want = (u32, &'static str, u64, bool, &'static str);
const INT: u64 = 5;
const MSG: u64 = 11;
const ENUM: u64 = 14;
const RS: &str = "RacingSetting";

/// Fields these writers use, for the guard's "Save layout in the game" check.
pub const MESSAGES: [(&str, &[Want]); 3] = [
    (
        "GameModeSelectionSession",
        &[(30, "min_strength", INT, false, ""), (31, "max_strength", INT, false, ""), (32, "aggressivness", ENUM, false, "AiDriverData.AggressivnessCategory")],
    ),
    (
        "RacingSettingsAssistPreset",
        &[
            (10, "type", ENUM, false, "AssistPresetListType"),
            (1, "automatic_gearbox", ENUM, false, RS),
            (2, "automatic_clutch", ENUM, false, RS),
            (3, "automatic_lights", ENUM, false, RS),
            (4, "automatic_wipers", ENUM, false, RS),
            (6, "ideal_line", ENUM, false, RS),
            (7, "automatic_clutch_on_start", ENUM, false, RS),
            (8, "automatic_blip", ENUM, false, RS),
            (11, "manual_ignition", ENUM, false, RS),
            (12, "automatic_pit_limiter", ENUM, false, RS),
            (13, "standing_start_assist", ENUM, false, RS),
        ],
    ),
    ("AssistPresetSave", &[(1, "preset", MSG, false, "RacingSettingsAssistPreset")]),
];

/// Enum values these writers write (a nested enum as "Message.Enum").
pub const ENUMS: [(&str, &[(&str, u64)]); 3] = [
    ("AiDriverData.AggressivnessCategory", &[("Safe", 1), ("Normal", 5), ("Competitive", 10)]),
    ("RacingSetting", &[("RacingSetting_OFF", 0), ("RacingSetting_ON", 1), ("RacingSetting_FREE", 2)]),
    ("AssistPresetListType", &[("AssistPresetListType_CUSTOM", 4)]),
];

// ------------------------------------------------------------------ http

#[derive(Clone, Debug, Serialize)]
pub struct Missing {
    pub what: &'static str,
    pub why: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct View {
    pub sessions: Vec<SessionOpts>,
    pub assists: AssistState,
    pub strength: (u64, u64),
    pub aggression: Vec<(u64, &'static str)>,
    pub minutes_max: u64,
    pub missing: Vec<Missing>,
}

pub fn view(saved: &Path) -> View {
    let rd = |rel: &str| std::fs::read(saved.join(rel)).ok();
    View {
        sessions: Mode::ALL.iter().filter_map(|m| read_session(&rd(m.file())?, *m)).collect(),
        assists: assist_state(rd(ASSIST_FILE).as_deref(), rd(ASSIST_CURRENT).as_deref()),
        strength: STRENGTH,
        aggression: AGGRESSION_LEVELS.to_vec(),
        minutes_max: MINUTES_MAX,
        missing: MISSING.iter().map(|(what, why)| Missing { what, why }).collect(),
    }
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/evo/options", get(view_http))
}

async fn view_http(State(app): State<crate::Shared>) -> Result<Json<View>, StatusCode> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || Json(view(&Dirs::new(&db).saved))).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRACTICE: &[u8] = include_bytes!("../testdata/evo/GameModeType_PRACTICE.gamemodesave");
    /// EVO's own practice save after the player set 10 minutes (and Laguna Seca).
    const PRACTICE_10: &[u8] = include_bytes!("../testdata/evo/practice-10min-laguna.gamemodesave");
    const RACE: &[u8] = include_bytes!("../testdata/evo/GameModeType_INSTANT_RACE.gamemodesave");
    const CUSTOM_FILE: &[u8] = include_bytes!("../testdata/evo/AssistPresetListType_CUSTOM.racingsettingsassistpreset");
    const CURRENT_FILE: &[u8] = include_bytes!("../testdata/evo/current.assistpresetsave");

    fn opts(f: impl FnOnce(&mut Opts)) -> Opts {
        let mut o = Opts::default();
        f(&mut o);
        o
    }

    #[test]
    fn real_saves_round_trip_byte_for_byte() {
        for b in [PRACTICE, PRACTICE_10, RACE, CUSTOM_FILE, CURRENT_FILE] {
            assert_eq!(pb::encode(&pb::exact(b).unwrap()), b);
        }
    }

    #[test]
    fn reads_the_real_saves() {
        assert_eq!(read_session(PRACTICE, Mode::Practice).unwrap(), SessionOpts { mode: Mode::Practice, seconds: Some(180), ai: None });
        assert_eq!(read_session(PRACTICE_10, Mode::Practice).unwrap().seconds, Some(600));
        let r = read_session(RACE, Mode::Race).unwrap();
        assert_eq!(r.seconds, None, "the race is set in laps");
        assert_eq!(r.ai, Some(Ai { min: 88, max: 93, aggression: 1 }));
        let on: Vec<&str> = assist_values(CUSTOM_FILE).iter().filter(|a| a.value == 1).map(|a| a.key).collect();
        assert_eq!(on, ["clutch", "clutch_start", "blip", "pit_limiter", "lights", "wipers"]);
        let s = assist_state(Some(CUSTOM_FILE), Some(CURRENT_FILE));
        assert!(s.writable, "{s:?}");
    }

    #[test]
    fn nothing_asked_leaves_the_bytes() {
        assert_eq!(edit_session(RACE, Mode::Race, &Opts::default()).unwrap(), RACE);
        // AI options mean nothing for practice
        assert_eq!(edit_session(PRACTICE, Mode::Practice, &opts(|o| o.ai_min = Some(60))).unwrap(), PRACTICE);
    }

    #[test]
    fn session_length_round_trips() {
        let b = edit_session(PRACTICE, Mode::Practice, &opts(|o| o.minutes = Some(10))).unwrap();
        assert_eq!(read_session(&b, Mode::Practice).unwrap().seconds, Some(600));
        assert_eq!(b.len(), PRACTICE.len(), "180 and 600 are both two-byte varints");
        assert_eq!(edit_session(&b, Mode::Practice, &opts(|o| o.minutes = Some(3))).unwrap(), PRACTICE);
        // EVO's own 10-minute save, back to 3 and to 10 again
        let b = edit_session(PRACTICE_10, Mode::Practice, &opts(|o| o.minutes = Some(3))).unwrap();
        assert_eq!(edit_session(&b, Mode::Practice, &opts(|o| o.minutes = Some(10))).unwrap(), PRACTICE_10);
        assert!(edit_session(RACE, Mode::Race, &opts(|o| o.minutes = Some(10))).unwrap_err().contains("not set in time"));
        assert!(edit_session(PRACTICE, Mode::Practice, &opts(|o| o.minutes = Some(0))).is_err());
        assert!(edit_session(PRACTICE, Mode::Practice, &opts(|o| o.minutes = Some(MINUTES_MAX + 1))).is_err());
    }

    #[test]
    fn ai_strength_round_trips() {
        let to = opts(|o| (o.ai_min, o.ai_max) = (Some(70), Some(100)));
        let b = edit_session(RACE, Mode::Race, &to).unwrap();
        assert!(session_matches(&b, Mode::Race, &to));
        assert_eq!(read_session(&b, Mode::Race).unwrap().ai, Some(Ai { min: 70, max: 100, aggression: 1 }));
        assert_eq!(b.len(), RACE.len(), "same-width varints");
        assert_eq!(edit_session(&b, Mode::Race, &opts(|o| (o.ai_min, o.ai_max) = (Some(88), Some(93)))).unwrap(), RACE);
        // one end alone keeps the other
        let b = edit_session(RACE, Mode::Race, &opts(|o| o.ai_max = Some(95))).unwrap();
        assert_eq!(read_session(&b, Mode::Race).unwrap().ai.unwrap().min, 88);
        for bad in [(Some(95), Some(90)), (Some(49), None), (None, Some(101))] {
            assert!(edit_session(RACE, Mode::Race, &opts(|o| (o.ai_min, o.ai_max) = bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ai_aggression_round_trips() {
        for (v, _) in AGGRESSION_LEVELS {
            let to = opts(|o| o.ai_aggression = Some(v));
            let b = edit_session(RACE, Mode::Race, &to).unwrap();
            assert!(session_matches(&b, Mode::Race, &to));
            assert_eq!(edit_session(&b, Mode::Race, &opts(|o| o.ai_aggression = Some(1))).unwrap(), RACE, "{v}");
        }
        assert!(edit_session(RACE, Mode::Race, &opts(|o| o.ai_aggression = Some(0))).is_err());
        assert!(edit_session(RACE, Mode::Race, &opts(|o| o.ai_aggression = Some(99))).is_err());
    }

    #[test]
    fn each_assist_round_trips_in_both_files() {
        for a in assist_values(CUSTOM_FILE) {
            for v in [0, 1, 2] {
                let (c, cur) = edit_assists(CUSTOM_FILE, CURRENT_FILE, &BTreeMap::from([(a.key.to_string(), v)])).unwrap();
                assert_eq!(assist_values(&c).iter().find(|x| x.key == a.key).unwrap().value, v, "{}", a.key);
                assert_eq!(pb::bytes(&pb::parse(&cur).unwrap(), PRESET), Some(&c[..]), "current carries the same preset");
                assert!(assist_state(Some(&c), Some(&cur)).writable);
                let back = edit_assists(&c, &cur, &BTreeMap::from([(a.key.to_string(), a.value)])).unwrap();
                assert_eq!(back, (CUSTOM_FILE.to_vec(), CURRENT_FILE.to_vec()), "{} = {v} and back", a.key);
            }
        }
        // the gearbox (field 1) goes first, where protobuf writes it
        let (c, _) = edit_assists(CUSTOM_FILE, CURRENT_FILE, &BTreeMap::from([("gearbox".to_string(), 1)])).unwrap();
        assert_eq!(&c[..2], [0x08, 0x01]);
        assert!(edit_assists(CUSTOM_FILE, CURRENT_FILE, &BTreeMap::from([("damage".to_string(), 1)])).is_err());
        assert!(edit_assists(CUSTOM_FILE, CURRENT_FILE, &BTreeMap::from([("line".to_string(), 3)])).is_err());
    }

    #[test]
    fn assists_left_alone_when_custom_is_not_in_use() {
        // current on another preset (Pro = 3)
        let mut p = pb::parse(CUSTOM_FILE).unwrap();
        pb::set(&mut p, PRESET_TYPE, Val::Varint(3));
        let mut cur = pb::parse(CURRENT_FILE).unwrap();
        pb::set(&mut cur, PRESET, Val::Len(pb::encode(&p)));
        let cur = pb::encode(&cur);
        let s = assist_state(Some(CUSTOM_FILE), Some(&cur));
        assert!(!s.writable && s.note.unwrap().contains("Custom"));
        assert!(edit_assists(CUSTOM_FILE, &cur, &BTreeMap::new()).is_err());
        assert!(!assist_state(None, Some(CURRENT_FILE)).found);
    }

    #[test]
    fn guard_checks_pass_on_the_real_saves() {
        session_check(PRACTICE, Mode::Practice).unwrap();
        session_check(PRACTICE_10, Mode::Practice).unwrap();
        session_check(RACE, Mode::Race).unwrap();
        assert!(assist_check(Some(CUSTOM_FILE), Some(CURRENT_FILE)).is_ok());
        assert!(assist_check(None, None).is_ok(), "no assist file: nothing to write");
        let mut odd = CUSTOM_FILE.to_vec();
        odd.extend([0xc8, 0x02, 0x81, 0x00]); // field 41 as a padded varint
        assert!(assist_check(Some(&odd), Some(CURRENT_FILE)).is_err());
    }

    #[test]
    fn opts_come_flat_with_the_pick() {
        let p: crate::evolaunch::Pick = serde_json::from_str(r#"{"mode":"race","laps":3,"ai_min":80,"ai_aggression":5,"assists":{"gearbox":1}}"#).unwrap();
        assert_eq!(p.laps, Some(3));
        assert_eq!(p.opts.ai_min, Some(80));
        assert_eq!(p.opts.ai_aggression, Some(5));
        assert_eq!(p.opts.assists.unwrap()["gearbox"], 1);
    }

    #[test]
    fn prepare_writes_backs_up_and_restores_the_options() {
        use crate::evolaunch::{prepare, restore, Pick, LAST_FILE};
        let root = std::env::temp_dir().join(format!("laptrace-evoopts-prep-{}", std::process::id()));
        let d = Dirs { saved: root.join("ACE"), backups: root.join("backups"), since_ms: 0 };
        let last = include_bytes!("../testdata/evo/gamemode.lastgamemode");
        for (rel, b) in [(Mode::Race.file(), RACE), (Mode::Practice.file(), PRACTICE), (LAST_FILE, &last[..]), (ASSIST_FILE, CUSTOM_FILE), (ASSIST_CURRENT, CURRENT_FILE)] {
            std::fs::create_dir_all(d.saved.join(rel).parent().unwrap()).unwrap();
            std::fs::write(d.saved.join(rel), b).unwrap();
        }
        let o = opts(|o| {
            (o.ai_min, o.ai_max, o.ai_aggression) = (Some(75), Some(80), Some(10));
            o.assists = Some(BTreeMap::from([("gearbox".into(), 1), ("lights".into(), 0)]));
        });
        let w = prepare(&d, &Pick { mode: Some(Mode::Race), opts: o.clone(), ..Pick::default() }, false, &[]).unwrap();
        assert!(w.changed.contains(&Mode::Race.file().to_string()) && w.changed.contains(&ASSIST_FILE.to_string()) && w.changed.contains(&ASSIST_CURRENT.to_string()), "{w:?}");
        assert!(verify(&d.saved, Mode::Race, &o));
        let bk = d.backups.join(w.backup.unwrap().to_string());
        assert_eq!(std::fs::read(bk.join(ASSIST_FILE)).unwrap(), CUSTOM_FILE);
        // practice: length only, AI options ignored
        let p = Pick { mode: Some(Mode::Practice), opts: opts(|o| o.minutes = Some(25)), ..Pick::default() };
        prepare(&d, &p, false, &[]).unwrap();
        assert_eq!(read_session(&std::fs::read(d.saved.join(Mode::Practice.file())).unwrap(), Mode::Practice).unwrap().seconds, Some(1500));
        // a bad value writes nothing
        let before = std::fs::read(d.saved.join(ASSIST_FILE)).unwrap();
        let bad = Pick { mode: Some(Mode::Race), opts: opts(|o| { o.ai_min = Some(10); o.assists = Some(BTreeMap::from([("line".into(), 1)])); }), ..Pick::default() };
        assert!(prepare(&d, &bad, false, &[]).is_err());
        assert_eq!(std::fs::read(d.saved.join(ASSIST_FILE)).unwrap(), before);
        // restore twice: the newest backup is the one before the practice write
        restore(&d, false).unwrap();
        std::fs::remove_dir_all(d.backups.join(crate::evolaunch::backups(&d.backups)[0].to_string())).unwrap();
        restore(&d, false).unwrap();
        for (rel, b) in [(Mode::Race.file(), RACE), (Mode::Practice.file(), PRACTICE), (ASSIST_FILE, CUSTOM_FILE), (ASSIST_CURRENT, CURRENT_FILE)] {
            assert_eq!(std::fs::read(d.saved.join(rel)).unwrap(), b, "{rel}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn view_reads_a_folder() {
        let dir = std::env::temp_dir().join(format!("laptrace-evoopts-{}", std::process::id()));
        for (rel, b) in [(Mode::Race.file(), RACE), (Mode::Practice.file(), PRACTICE), (ASSIST_FILE, CUSTOM_FILE), (ASSIST_CURRENT, CURRENT_FILE)] {
            std::fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
            std::fs::write(dir.join(rel), b).unwrap();
        }
        let v = view(&dir);
        assert_eq!(v.sessions.len(), 2);
        assert!(v.assists.writable);
        assert_eq!(v.missing.len(), 5);
        let plan = assist_plan(&dir, &opts(|o| o.assists = Some(BTreeMap::from([("line".to_string(), 1)])))).unwrap();
        assert_eq!(plan.len(), 2);
        assert!(assist_plan(&dir, &Opts::default()).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
