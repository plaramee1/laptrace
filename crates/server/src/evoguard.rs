//! AC EVO update guard (#150): laptrace changes EVO's saves only on a build its
//! save writers were checked on.
//!
//! The build is Steam's `buildid` (appmanifest_3058630.acf, read-only). Build
//! 25170311 is the one the writers were made and tested on. On any other build
//! nothing is written (`/api/evo/prepare` and `/api/evo/restore` refuse) until
//! every check here passes on that build's own files; the build is then kept in
//! the settings table as verified. A half-finished or waiting Steam update
//! blocks writing too, whatever the build: Steam would finish it on launch.
//!
//! The checks, all read-only:
//! - each save re-encodes byte for byte, and changing every value the launcher
//!   changes and changing it back gives the same bytes (the unit tests' checks,
//!   run on the real files);
//! - the content package opens, its tables re-encode byte for byte, and the
//!   `TrackItem`s built from them are the saved ones byte for byte;
//! - the message layouts the new exe embeds (`FileDescriptorProto`s) still have
//!   our fields under the same names, numbers and types. The saves on disk may
//!   still be the old build's, so on their own they would pass after any update;
//!   this is what looks at the new build's idea of them.

use crate::evocontent::{self, Content};
use crate::evolaunch::{self, pb, Dirs, Mode};
use crate::evomods::{Paths, APP_ID};
use crate::store;
use axum::extract::State as AppState;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The build the save writers were made and tested on.
pub const VERIFIED_BUILD: &str = "25170311";
const KEY: &str = "evo_verified_builds";

// ------------------------------------------------------------------ Steam's manifest

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub build: Option<String>,
    pub state_flags: u64,
    /// When Steam last updated the game (unix seconds).
    pub updated: u64,
}

fn acf_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let quoted = format!("\"{key}\"");
    let at = text.find(&quoted)? + quoted.len();
    text[at..].split('"').nth(1)
}

pub fn parse_acf(text: &str) -> Manifest {
    let num = |k| acf_value(text, k).and_then(|v| v.parse().ok()).unwrap_or(0);
    Manifest {
        build: acf_value(text, "buildid").filter(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit())).map(String::from),
        state_flags: num("StateFlags"),
        updated: num("LastUpdated"),
    }
}

pub fn manifest_path(install: &Path) -> Option<PathBuf> {
    Some(install.parent()?.parent()?.join(format!("appmanifest_{APP_ID}.acf")))
}

pub fn manifest(install: &Path) -> Manifest {
    manifest_path(install).and_then(|p| std::fs::read_to_string(p).ok()).map(|t| parse_acf(&t)).unwrap_or_default()
}

/// Steam's app state: anything but "installed" (4), perhaps "running" (64),
/// "optional update" (8) or "shared" (16), is an update or a repair.
pub fn updating(m: &Manifest) -> bool {
    m.state_flags & 4 == 0 || m.state_flags & !(4 | 8 | 16 | 64) != 0
}

/// When this build was installed (unix ms): older backups hold another build's saves.
pub fn since_ms(install: &Path) -> u64 {
    manifest(install).updated * 1000
}

// ------------------------------------------------------------------ the exe's own layouts

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDesc {
    pub name: String,
    pub ty: u64,
    pub repeated: bool,
    pub type_name: String,
}

/// Top-level messages and enums of every `FileDescriptorProto` in the exe.
#[derive(Debug, Default)]
pub struct Schema {
    pub messages: HashMap<String, BTreeMap<u32, FieldDesc>>,
    pub enums: HashMap<String, BTreeMap<String, u64>>,
}

fn subs(f: &[pb::Field], num: u32) -> impl Iterator<Item = Vec<pb::Field>> + '_ {
    f.iter().filter(move |x| x.num == num).filter_map(|x| match &x.val {
        pb::Val::Len(b) => pb::parse(b),
        _ => None,
    })
}

/// The descriptor starting at `b[0]`, whose length nobody wrote down: fields up
/// to `syntax` (12), the next file's name, or anything no descriptor has.
fn descriptor(b: &[u8]) -> Vec<pb::Field> {
    let mut out: Vec<pb::Field> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        // every field of a FileDescriptorProto we may meet is length-delimited, 1..=12
        let tag = b[i];
        let num = u32::from(tag >> 3);
        if !matches!((tag, num), (t, 1..=12) if t & 7 == 2) || (num == 1 && !out.is_empty()) {
            break;
        }
        let (mut len, mut shift, mut j) = (0usize, 0, i + 1);
        loop {
            let Some(&c) = b.get(j) else { return out };
            j += 1;
            len |= usize::from(c & 0x7f) << shift;
            shift += 7;
            if c < 0x80 {
                break;
            }
            if shift > 28 {
                return out;
            }
        }
        let Some(v) = j.checked_add(len).and_then(|e| b.get(j..e)) else { break };
        out.push(pb::Field { num, val: pb::Val::Len(v.to_vec()) });
        i = j + len;
        if num == 12 {
            break;
        }
    }
    out
}

pub fn schema(exe: &[u8]) -> Schema {
    const EXT: &[u8] = b".proto";
    let mut out = Schema::default();
    let mut at = 0;
    while let Some(p) = exe[at..].iter().position(|c| *c == b'.').map(|p| p + at) {
        at = p + 1;
        if !exe[p..].starts_with(EXT) {
            continue;
        }
        let end = p + EXT.len();
        // the name is field 1: 0x0a, its length, then the bytes up to here
        let Some(start) = (1..=120usize)
            .filter(|n| end >= n + 2)
            .find(|n| exe[end - n - 1] as usize == *n && exe[end - n - 2] == 0x0a && exe[end - n..end].iter().all(|c| c.is_ascii_graphic()))
            .map(|n| end - n - 2)
        else {
            continue;
        };
        let f = descriptor(&exe[start..]);
        for m in subs(&f, 4) {
            let Some(name) = pb::string(&m, 1) else { continue };
            let fields = subs(&m, 2)
                .filter_map(|d| {
                    Some((
                        u32::try_from(pb::uint(&d, 3)?).ok()?,
                        FieldDesc {
                            name: pb::string(&d, 1)?,
                            ty: pb::uint(&d, 5).unwrap_or(0),
                            repeated: pb::uint(&d, 4) == Some(3),
                            type_name: pb::string(&d, 6).unwrap_or_default().trim_start_matches('.').to_string(),
                        },
                    ))
                })
                .collect();
            for e in subs(&m, 4) {
                let Some(en) = pb::string(&e, 1) else { continue };
                let vals = subs(&e, 2).filter_map(|v| Some((pb::string(&v, 1)?, pb::uint(&v, 2).unwrap_or(0)))).collect();
                out.enums.entry(format!("{name}.{en}")).or_insert(vals);
            }
            out.messages.entry(name).or_insert(fields);
        }
        for e in subs(&f, 5) {
            let Some(name) = pb::string(&e, 1) else { continue };
            let vals = subs(&e, 2).filter_map(|v| Some((pb::string(&v, 1)?, pb::uint(&v, 2).unwrap_or(0)))).collect();
            out.enums.entry(name).or_insert(vals);
        }
    }
    out
}

const INT: u64 = 5;
const U64: u64 = 4;
const BOOL: u64 = 8;
const STR: u64 = 9;
const MSG: u64 = 11;
const ENUM: u64 = 14;

/// (number, name, type, repeated, message or enum name) of every field the
/// writers use, as in build 25170311.
type Want = (u32, &'static str, u64, bool, &'static str);
const MESSAGES: [(&str, &[Want]); 10] = [
    ("GameModeSave", &[(2, "type", ENUM, false, "GameModeType"), (3, "sessions", MSG, true, "GameModeSelectionSession")]),
    (
        "GameModeSelectionSession",
        &[
            (2, "duration", INT, false, ""),
            (3, "duration_type", ENUM, false, "GameModeSelectionDuration"),
            (4, "time_of_day", MSG, false, "GameModeSelectionTimeOfDay"),
            (5, "track_item", MSG, false, "TrackItem"),
            (7, "num_opponents", INT, false, ""),
        ],
    ),
    ("GameModeSelectionTimeOfDay", &[(4, "hour", INT, false, ""), (5, "minute", INT, false, "")]),
    (
        "TrackItem",
        &[
            (1, "nation", STR, false, ""),
            (2, "name", STR, false, ""),
            (3, "layout", STR, false, ""),
            (4, "image_path", STR, false, ""),
            (5, "max_drivers", INT, false, ""),
            (6, "event_name", STR, false, ""),
            (7, "is_enabled", BOOL, false, ""),
            (8, "continent", STR, false, ""),
            (9, "track_length", INT, false, ""),
            (10, "is_for_development", BOOL, false, ""),
            (11, "is_rolling_start_allowed", BOOL, false, ""),
        ],
    ),
    ("LastGameMode", &[(1, "type", ENUM, false, "GameModeType"), (2, "weather_type", ENUM, false, "GameModeSelectionWeatherType")]),
    ("DriverGarageData", &[(4, "selected_car_pguid", MSG, false, "PGUID")]),
    ("PGUID", &[(1, "a", U64, false, ""), (2, "b", U64, false, "")]),
    (
        "TrackContentData",
        &[(1, "name", STR, false, ""), (5, "nation", STR, false, ""), (13, "continent", STR, false, ""), (10, "is_release", BOOL, false, ""), (12, "is_testing_disabled", BOOL, false, "")],
    ),
    (
        "TrackContainersContentData",
        &[
            (1, "event_name", STR, false, ""),
            (5, "is_instant_race", BOOL, false, ""),
            (6, "is_time_attack", BOOL, false, ""),
            (8, "track_length", INT, false, ""),
            (9, "max_drivers", INT, false, ""),
            (10, "track_name", STR, false, ""),
            (14, "layout_name", STR, false, ""),
            (17, "test_stage", ENUM, false, "Content_TestStage"),
            (19, "is_for_development", BOOL, false, ""),
        ],
    ),
    ("CarContentData", &[(1, "name", STR, false, ""), (4, "display_name", STR, false, ""), (6, "car_data", STR, false, "")]),
];

/// Enum values the writers write.
const ENUMS: [(&str, &[(&str, u64)]); 2] = [
    ("GameModeType", &crate::sessiontypes::GAME_MODE_TYPES), // every session type the launcher may write (#143)
    (
        "GameModeSelectionWeatherType",
        &[
            ("GameModeSelectionWeatherType_CLEAR", 0),
            ("GameModeSelectionWeatherType_SCATTERED_CLOUDS", 1),
            ("GameModeSelectionWeatherType_BROKEN_CLOUDS", 2),
            ("GameModeSelectionWeatherType_OVERCAST", 3),
            ("GameModeSelectionWeatherType_DRIZZLE", 4),
            ("GameModeSelectionWeatherType_RAIN", 5),
            ("GameModeSelectionWeatherType_HEAVY_RAIN", 6),
            ("GameModeSelectionWeatherType_CUSTOM", 7),
            ("GameModeSelectionWeatherType_DAMP", 8),
        ],
    ),
];

/// What in the exe's layouts is not what the writers expect.
pub fn schema_problems(s: &Schema) -> Vec<String> {
    let mut out = Vec::new();
    for (msg, wants) in MESSAGES.iter().chain(crate::evoopts::MESSAGES.iter()).chain(crate::evofreeroam::MESSAGES.iter()).copied() {
        let Some(have) = s.messages.get(msg) else {
            out.push(format!("{msg} is gone"));
            continue;
        };
        for (num, name, ty, rep, tn) in wants {
            match have.get(num) {
                Some(f) if f.name == *name && f.ty == *ty && f.repeated == *rep && f.type_name == *tn => {}
                Some(f) if f.name == *name => out.push(format!("{msg}.{name} has another type")),
                Some(f) => out.push(format!("{msg} field {num} is {}, was {name}", f.name)),
                None => out.push(format!("{msg}.{name} is gone")),
            }
        }
        // laptrace builds whole TrackItems, so a new field there would be left out
        if msg == "TrackItem" {
            out.extend(have.iter().filter(|(n, _)| wants.iter().all(|w| w.0 != **n)).map(|(_, f)| format!("TrackItem has a new field, {}", f.name)));
        }
    }
    for (name, vals) in ENUMS.iter().chain(crate::evoopts::ENUMS.iter()).chain(crate::evofreeroam::ENUMS.iter()).copied() {
        match s.enums.get(name) {
            None => out.push(format!("{name} is gone")),
            Some(have) => out.extend(vals.iter().filter(|(n, v)| have.get(*n) != Some(v)).map(|(n, _)| format!("{n} changed"))),
        }
    }
    out
}

// ------------------------------------------------------------------ the checks

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub what: String,
    pub ok: bool,
    /// What was seen, or what is wrong.
    pub detail: String,
}

fn check(what: &str, r: Result<String, String>) -> Check {
    let ok = r.is_ok();
    Check { what: what.into(), ok, detail: r.unwrap_or_else(|e| e) }
}

/// What the checks look at, read before any of them runs.
#[derive(Clone, Default)]
pub struct Files {
    pub build: String,
    pub saves: Vec<(Mode, Option<Vec<u8>>)>,
    pub last: Option<Vec<u8>>,
    pub garage: Option<Vec<u8>>,
    pub guid_map: Option<Vec<u8>>,
    /// The custom assist preset and the one in use (#163).
    pub assist: Option<Vec<u8>>,
    pub assist_current: Option<Vec<u8>>,
    /// `GameModes/free_roam.freeroamoptions` (build 27201243 on).
    pub free_roam: Option<Vec<u8>>,
    pub tracks: Vec<u8>,
    pub containers: Vec<u8>,
    /// `track_layouts.table`; empty before build 27201243.
    pub layouts: Vec<u8>,
    pub cars: Vec<u8>,
    pub liveries: Vec<u8>,
    /// Why the content package could not be read, when it could not.
    pub content_note: Option<String>,
    /// The build the tables above were read from.
    pub content_build: Option<String>,
    pub exe: Option<Vec<u8>>,
}

const MISSING: &str = "not found (moved or renamed by the update?)";
pub const DIFFERS: &str = "writing it back does not give the same bytes";

/// Change everything the launcher changes in a session save, read it back, then
/// put it back: the bytes must be the original ones. `other`: a track item to swap in.
fn session_check(save: &[u8], mode: Mode, other: Option<&evolaunch::Track>) -> Result<String, String> {
    let top = pb::exact(save).ok_or(DIFFERS)?;
    if pb::uint(&top, 2) != Some(mode.type_num()) {
        return Err(format!("session type is {:?}, expected {}", pb::uint(&top, 2).unwrap_or(0), mode.type_num()));
    }
    let cur = evolaunch::current(save).ok_or("its session does not decode")?;
    let own = evolaunch::saved_item(save).ok_or("its track does not decode")?;
    if own.name.is_empty() || own.event.is_empty() || own.max_drivers == 0 || own.length_m == 0 {
        return Err("its track does not decode".into());
    }
    if evolaunch::edit_session(save, Some(&own), None, None, cur.time)? != save {
        return Err(DIFFERS.into());
    }
    // a value outside what the launcher allows was set in EVO: leave it be
    let laps = cur.laps.filter(|l| (1..=200).contains(l));
    let ai = cur.opponents.filter(|o| *o < own.max_drivers);
    let (laps2, ai2) = (laps.map(|l| l % 200 + 1), ai.map(|o| if o == 1 { 2 } else { 1 }).filter(|o| *o < own.max_drivers));
    let time2 = cur.time.map(|(h, m)| ((h + 1) % 24, (m + 1) % 60));
    let b = evolaunch::edit_session(save, None, laps2, ai2, time2)?;
    let seen = evolaunch::current(&b).ok_or("a changed session does not decode")?;
    if laps2.is_some_and(|l| seen.laps != Some(l)) || ai2.is_some_and(|o| seen.opponents != Some(o)) || seen.time != time2 {
        return Err("a changed session does not decode to the change".into());
    }
    let back = evolaunch::edit_session(&b, None, laps, ai2.and(ai), cur.time)?;
    if back != save {
        return Err(DIFFERS.into());
    }
    crate::evoopts::session_check(save, mode)?; // length, AI strength and aggressiveness (#163)
    if let Some(t) = other {
        let b = evolaunch::edit_session(save, Some(t), None, None, None)?;
        if evolaunch::current(&b).and_then(|c| c.track).as_deref() != Some(&t.key) || evolaunch::edit_session(&b, Some(&own), None, None, None)? != save {
            return Err("swapping the track and back does not give the same bytes".into());
        }
    }
    Ok(format!("{} {}, {} bytes, the same after a change and back", own.name, own.layout, save.len()))
}

fn last_check(last: &[u8]) -> Result<String, String> {
    let f = pb::exact(last).ok_or(DIFFERS)?;
    let ty = pb::uint(&f, 1).unwrap_or(0);
    if ty > 12 {
        return Err(format!("unknown session type {ty}"));
    }
    let w = evolaunch::last_weather(last).filter(|w| (*w as usize) < evolaunch::WEATHER.len()).ok_or("unknown weather")?;
    for m in Mode::ALL {
        for w2 in 0..evolaunch::WEATHER.len() as u64 {
            let b = evolaunch::edit_last(last, m, Some(w2))?;
            if evolaunch::last_mode(&b) != Some(m) || evolaunch::last_weather(&b) != Some(w2) {
                return Err("a change does not decode to the change".into());
            }
            let mut back = pb::exact(&evolaunch::edit_last(&b, m, Some(w))?).ok_or(DIFFERS)?;
            if ty == 0 {
                back.retain(|x| x.num != 1);
            } else {
                pb::set(&mut back, 1, pb::Val::Varint(ty));
            }
            if pb::encode(&back) != last {
                return Err(DIFFERS.into());
            }
        }
    }
    Ok(format!("{} bytes, the same after a change and back", last.len()))
}

fn garage_check(garage: &[u8], map: Option<&[u8]>) -> Result<String, String> {
    pb::exact(garage).ok_or(DIFFERS)?;
    let car = evolaunch::selected_car(garage).ok_or("the selected car does not decode")?;
    let known = map.map(evolaunch::known_guids).unwrap_or_default();
    if !known.is_empty() && !known.contains(&car) {
        return Err("the selected car is not in EVO's car list".into());
    }
    let other = known.iter().find(|g| **g != car).copied().unwrap_or((car.1, car.0));
    let b = evolaunch::edit_garage(garage, other)?;
    if evolaunch::selected_car(&b) != Some(other) {
        return Err("a changed car does not decode to the change".into());
    }
    if evolaunch::edit_garage(&b, car)? != garage {
        return Err(DIFFERS.into());
    }
    Ok(format!("{} bytes, the same after a change and back", garage.len()))
}

/// A `.table` re-encodes byte for byte at every level down to its rows; how many rows.
pub fn table_rows(table: &[u8], inner: u32) -> Option<usize> {
    let mut n = 0;
    for t in pb::exact(table)?.iter().filter(|f| f.num == 2) {
        let pb::Val::Len(body) = &t.val else { return None };
        for r in pb::exact(body)?.iter().filter(|f| f.num == 3) {
            let pb::Val::Len(row) = &r.val else { return None };
            if let Some(x) = pb::bytes(&pb::exact(row)?, inner) {
                pb::exact(x)?;
                n += 1;
            }
        }
    }
    Some(n)
}

pub fn run_checks(f: &Files) -> Vec<Check> {
    let content = Content { tracks: evocontent::tracks(&f.tracks), containers: evocontent::with_layouts(evocontent::containers(&f.containers), &f.layouts), ..Content::default() };
    let items = evolaunch::content_items(&content);
    let saves: Vec<(Mode, Vec<u8>)> = f.saves.iter().filter_map(|(m, b)| Some((*m, b.clone()?))).collect();
    let mut out = Vec::new();
    for (mode, b) in &f.saves {
        let what = match mode {
            Mode::Practice => "Practice save",
            Mode::Race => "Race save",
        };
        out.push(check(what, match b {
            None => Err(MISSING.into()),
            Some(b) => {
                let own = evolaunch::saved_item(b).map(|t| t.key);
                let other = items.iter().filter(|(m, _)| m == mode).filter_map(|(_, raw)| evolaunch::track_item(raw)).find(|t| Some(&t.key) != own.as_ref());
                session_check(b, *mode, other.as_ref())
            }
        }));
    }
    out.push(check("Last session save", f.last.as_deref().ok_or(MISSING.into()).and_then(last_check)));
    out.push(check("Garage save", f.garage.as_deref().ok_or("no single EVO profile with a garage found".into()).and_then(|g| garage_check(g, f.guid_map.as_deref()))));
    out.push(check("Car liveries", crate::evolivery::guard_check(&crate::evolivery::load(&f.liveries), f.guid_map.as_deref(), f.garage.as_deref())));
    out.push(check("Assist settings save", crate::evoopts::assist_check(f.assist.as_deref(), f.assist_current.as_deref())));
    out.push(check("Free roam save", crate::evofreeroam::guard_check(f.free_roam.as_deref())));
    out.push(check("Content package", match (&f.content_note, &f.content_build) {
        (Some(n), _) => Err(n.clone()),
        (None, Some(b)) if *b == f.build => Ok(format!("read on build {b}")),
        (None, b) => Err(format!("its tables are from build {}, not {}", b.as_deref().unwrap_or("?"), f.build)),
    }));
    out.push(check("Content tables", {
        let n = [table_rows(&f.tracks, 2), table_rows(&f.containers, 8), table_rows(&f.cars, 1)];
        let both = Mode::ALL.iter().all(|m| items.iter().any(|(x, _)| x == m));
        match n {
            [Some(t), Some(c), Some(a)] if t > 0 && c > 0 && a > 0 && both => Ok(format!("{t} tracks, {c} events, {a} cars, the same bytes when written back")),
            [Some(_), Some(_), Some(_)] => Err("tracks, events or cars are missing from them".into()),
            _ => Err(DIFFERS.into()),
        }
    }));
    out.push(check("Track data", {
        if evolaunch::catalog(&saves, &items).1 {
            Ok("built from EVO's tables, the same bytes as EVO's own saves".into())
        } else {
            Err("built from EVO's tables, not the same bytes as in the saves. EVO may not have saved since the update: start a session in EVO, then check again".into())
        }
    }));
    out.push(check("Save layout in the game", match &f.exe {
        None => Err("AssettoCorsaEVO.exe could not be read".into()),
        Some(exe) => {
            let p = schema_problems(&schema(exe));
            if p.is_empty() {
                Ok(format!("{} kinds of data, unchanged", MESSAGES.len() + crate::evoopts::MESSAGES.len() + crate::evofreeroam::MESSAGES.len()))
            } else if p.len() > 4 {
                Err(format!("{}; and {} more", p[..4].join("; "), p.len() - 4))
            } else {
                Err(p.join("; "))
            }
        }
    }));
    out
}

/// Read everything the checks need. Extracts the content tables first if the package changed.
fn read_files(db: &Path, paths: &Paths, d: &Dirs, build: &str) -> Files {
    let content = evocontent::load(db);
    let cache = evocontent::cache_dir(db);
    let rd = |p: PathBuf| std::fs::read(p).ok();
    Files {
        build: build.into(),
        saves: Mode::ALL.iter().map(|m| (*m, rd(d.saved.join(m.file())))).collect(),
        last: rd(d.saved.join(evolaunch::LAST_FILE)),
        garage: evolaunch::garage_rel(&d.saved).and_then(|r| rd(d.saved.join(r))),
        guid_map: rd(d.saved.join(evolaunch::GUID_MAP)),
        assist: rd(d.saved.join(crate::evoopts::ASSIST_FILE)),
        assist_current: rd(d.saved.join(crate::evoopts::ASSIST_CURRENT)),
        free_roam: rd(d.saved.join(crate::evofreeroam::FILE)),
        tracks: rd(cache.join("tracks.table")).unwrap_or_default(),
        containers: rd(cache.join("track_containers.table")).unwrap_or_default(),
        layouts: rd(cache.join("track_layouts.table")).unwrap_or_default(),
        cars: rd(cache.join("cars.table")).unwrap_or_default(),
        liveries: rd(cache.join(crate::evolivery::FILE)).unwrap_or_default(),
        content_note: content.note,
        content_build: content.meta.and_then(|m| m.build_id),
        exe: rd(paths.install.join("AssettoCorsaEVO.exe")),
    }
}

// ------------------------------------------------------------------ the guard

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Verified {
    pub build: String,
    /// When the checks passed on it (unix ms); 0: the build the writers were made on.
    pub at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Verified,
    /// A new build on which a check failed.
    Failed,
    /// A new build; EVO is running, so its files may be changing.
    Running,
    /// Steam has an update waiting or under way.
    Updating,
    /// Steam's build number could not be read.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub build: Option<String>,
    pub state: State,
    /// laptrace may change EVO's saves.
    pub writes: bool,
    /// Why not, when it may not.
    pub why: Option<String>,
    /// When this build passed (unix ms); 0: the build the writers were made on.
    pub verified_at: Option<u64>,
    /// The builds verified so far, newest first.
    pub verified: Vec<Verified>,
    /// This run's checks; empty when the build was already verified.
    pub checks: Vec<Check>,
}

pub fn verified(conn: &Connection) -> Vec<Verified> {
    let mut v: Vec<Verified> = store::setting(conn, KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if !v.iter().any(|x| x.build == VERIFIED_BUILD) {
        v.push(Verified { build: VERIFIED_BUILD.into(), at_ms: 0 });
    }
    v
}

fn record(conn: &Connection, build: &str, now_ms: u64) -> rusqlite::Result<()> {
    let mut v = verified(conn);
    v.retain(|x| x.build != build);
    v.insert(0, Verified { build: build.into(), at_ms: now_ms });
    store::set_setting(conn, KEY, &serde_json::to_string(&v).unwrap())
}

/// Where the guard stands. `checks` runs on a build not verified yet, or when
/// `force`d (a forced failure on a verified build is shown but does not undo it).
pub fn evaluate(conn: &Connection, m: &Manifest, running: bool, force: bool, now_ms: u64, checks: impl FnOnce(&str) -> Vec<Check>) -> View {
    let mut known = verified(conn);
    let view = |state, why: Option<String>, known: &[Verified], checks| View {
        build: m.build.clone(),
        state,
        writes: state == State::Verified,
        why,
        verified_at: known.iter().find(|v| Some(&v.build) == m.build.as_ref()).map(|v| v.at_ms),
        verified: known.to_vec(),
        checks,
    };
    let Some(build) = m.build.as_deref() else {
        return view(State::Unknown, Some("Could not read EVO's build number from Steam, so laptrace leaves EVO's saves alone.".into()), &known, vec![]);
    };
    if updating(m) {
        return view(State::Updating, Some("Steam has an EVO update waiting or under way. laptrace leaves EVO's saves alone until it is done.".into()), &known, vec![]);
    }
    let is_known = known.iter().any(|v| v.build == build);
    if is_known && !force {
        return view(State::Verified, None, &known, vec![]);
    }
    if running {
        return match is_known {
            true => view(State::Verified, None, &known, vec![]),
            false => view(State::Running, Some(format!("EVO was updated (build {build}) and is running. laptrace checks the new build once EVO is closed.")), &known, vec![]),
        };
    }
    let c = checks(build);
    let bad: Vec<&str> = c.iter().filter(|c| !c.ok).map(|c| c.what.as_str()).collect();
    if is_known {
        return view(State::Verified, None, &known, c);
    }
    if !bad.is_empty() || c.is_empty() {
        let why = format!("EVO was updated (build {build}) and laptrace's checks failed, so it leaves EVO's saves alone. Failed: {}.", bad.join(", "));
        return view(State::Failed, Some(why), &known, c);
    }
    if let Err(e) = record(conn, build, now_ms) {
        return view(State::Failed, Some(format!("The checks passed but the result could not be saved: {e}")), &known, c);
    }
    eprintln!("laptrace-server: EVO build {build} verified ({} checks)", c.len());
    known = verified(conn);
    view(State::Verified, None, &known, c)
}

/// One run at a time: a new build's content tables are extracted on the way.
static ONE: Mutex<()> = Mutex::new(());

fn look(db: &Path, force: bool) -> Result<View, String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let conn = store::open(db).map_err(|e| e.to_string())?;
    let (paths, d) = (Paths::from_env(), Dirs::new(db));
    let m = manifest(&paths.install);
    Ok(evaluate(&conn, &m, evolaunch::evo_running(), force, evolaunch::now_ms(), |b| {
        let mut c = run_checks(&read_files(db, &paths, &d, b));
        // Steam moved on while we were reading: what we checked may be neither build
        if manifest(&paths.install) != m {
            c.push(check("Same build throughout", Err("EVO changed while it was being checked; check again".into())));
        }
        c
    }))
}

/// Err with the reason when EVO's saves must not be changed. Every write asks first.
/// Track data is the one check free roam does not depend on: it writes no
/// track item. Right after an update it fails until EVO saves a Practice or
/// Race, which should not keep free roam from being set.
pub const FREE_ROAM_MAY_FAIL: &str = "Track data";

/// Free roam may write: verified, or failed on Track data alone.
pub fn free_roam_writes(v: &View) -> bool {
    v.writes || (v.state == State::Failed && !v.checks.is_empty() && v.checks.iter().all(|c| c.ok || c.what == FREE_ROAM_MAY_FAIL))
}

pub fn may_write_free_roam(db: &Path) -> Result<(), String> {
    let v = look(db, false)?;
    if free_roam_writes(&v) {
        Ok(())
    } else {
        Err(v.why.unwrap_or_else(|| "EVO's build is not verified.".into()))
    }
}

pub fn may_write(db: &Path) -> Result<(), String> {
    let v = look(db, false)?;
    if v.writes {
        Ok(())
    } else {
        Err(v.why.unwrap_or_else(|| "EVO's build is not verified.".into()))
    }
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/evo/guard", get(get_http)).route("/api/evo/guard/check", post(check_http))
}

async fn view_http(app: crate::Shared, force: bool) -> Result<Json<View>, (StatusCode, String)> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || look(&db, force))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r)
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

async fn get_http(AppState(app): AppState<crate::Shared>) -> Result<Json<View>, (StatusCode, String)> {
    view_http(app, false).await
}

async fn check_http(AppState(app): AppState<crate::Shared>) -> Result<Json<View>, (StatusCode, String)> {
    view_http(app, true).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use pb::{Field, Val};

    const ACF: &str = "\"AppState\"\n{\n\t\"appid\"\t\t\"3058630\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"LastUpdated\"\t\t\"1795892347\"\n\t\"buildid\"\t\t\"25170311\"\n\t\"TargetBuildID\"\t\t\"0\"\n}\n";
    const NEW: &str = "26000000";

    fn int(num: u32, v: u64) -> Field {
        Field { num, val: Val::Varint(v) }
    }
    fn txt(num: u32, v: &str) -> Field {
        Field { num, val: Val::Len(v.as_bytes().to_vec()) }
    }
    fn msg(num: u32, f: &[Field]) -> Field {
        Field { num, val: Val::Len(pb::encode(f)) }
    }

    /// An exe embedding the layouts the writers expect; `edit` may change a field (message, number, name, type).
    fn exe(edit: impl Fn(&str, &mut Vec<(u32, String, u64)>)) -> Vec<u8> {
        let mut file = vec![txt(1, "GameModeSelectionClientCommands.proto")];
        // the same message may be listed twice (evoopts adds GameModeSelectionSession fields)
        let mut all: Vec<(&str, Vec<Want>)> = Vec::new();
        for (name, wants) in MESSAGES.iter().chain(crate::evoopts::MESSAGES.iter()).chain(crate::evofreeroam::MESSAGES.iter()).copied() {
            match all.iter_mut().find(|m| m.0 == name) {
                Some(m) => m.1.extend_from_slice(wants),
                None => all.push((name, wants.to_vec())),
            }
        }
        for (name, wants) in &all {
            let (name, wants) = (*name, &wants[..]);
            let mut fs: Vec<(u32, String, u64)> = wants.iter().map(|w| (w.0, w.1.to_string(), w.2)).collect();
            edit(name, &mut fs);
            let mut m = vec![txt(1, name)];
            for (n, fname, ty) in fs {
                let w = wants.iter().find(|w| w.1 == fname);
                let mut d = vec![txt(1, &fname), int(3, n.into()), int(4, if w.is_some_and(|w| w.3) { 3 } else { 1 }), int(5, ty)];
                if let Some(t) = w.map(|w| w.4).filter(|t| !t.is_empty()) {
                    d.push(txt(6, &format!(".{t}")));
                }
                m.push(msg(2, &d));
            }
            file.push(msg(4, &m));
        }
        let mut out = b"MZ junk not.proto \x0a\x05x.proto".to_vec();
        out.extend(pb::encode(&file));
        out.extend([0; 9]);
        // the enums sit in another file, straight after
        let mut file = vec![txt(1, "ClientCommandsUtil.proto")];
        for (name, vals) in ENUMS.iter().chain(crate::evoopts::ENUMS.iter()).chain(crate::evofreeroam::ENUMS.iter()).copied() {
            let mut e = vec![txt(1, name)];
            e.extend(vals.iter().map(|(n, v)| msg(2, &[txt(1, n), int(2, *v)])));
            file.push(msg(5, &e));
        }
        file.push(txt(12, "proto3"));
        out.extend(pb::encode(&file));
        out.extend(b"\x0a\xff\xff trailing code");
        out
    }

    fn files() -> Files {
        Files {
            build: NEW.into(),
            saves: vec![
                (Mode::Practice, Some(include_bytes!("../testdata/evo/GameModeType_PRACTICE.gamemodesave").to_vec())),
                (Mode::Race, Some(include_bytes!("../testdata/evo/GameModeType_INSTANT_RACE.gamemodesave").to_vec())),
            ],
            last: Some(include_bytes!("../testdata/evo/gamemode.lastgamemode").to_vec()),
            garage: Some(include_bytes!("../testdata/evo/garage.drivergarage").to_vec()),
            guid_map: Some(include_bytes!("../testdata/evo/guid_map.carhashguid").to_vec()),
            assist: Some(include_bytes!("../testdata/evo/AssistPresetListType_CUSTOM.racingsettingsassistpreset").to_vec()),
            assist_current: Some(include_bytes!("../testdata/evo/current.assistpresetsave").to_vec()),
            free_roam: Some(include_bytes!("../testdata/evo/free_roam.freeroamoptions").to_vec()),
            tracks: include_bytes!("../testdata/evo/tracks.table").to_vec(),
            containers: include_bytes!("../testdata/evo/track_containers.table").to_vec(),
            layouts: vec![],
            cars: include_bytes!("../testdata/evo/cars.table").to_vec(),
            liveries: include_bytes!("../testdata/evo/liveries.json").to_vec(),
            content_note: None,
            content_build: Some(NEW.into()),
            exe: Some(exe(|_, _| {})),
        }
    }

    fn failed(f: &Files) -> Vec<String> {
        run_checks(f).into_iter().filter(|c| !c.ok).map(|c| c.what).collect()
    }

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)").unwrap();
        c
    }

    fn man(build: &str) -> Manifest {
        Manifest { build: Some(build.into()), state_flags: 4, updated: 1 }
    }

    #[test]
    fn reads_the_manifest() {
        let m = parse_acf(ACF);
        assert_eq!(m, Manifest { build: Some(VERIFIED_BUILD.into()), state_flags: 4, updated: 1795892347 });
        assert!(!updating(&m));
        for f in [6u64, 1026, 1028, 4 | 512, 4 | 1048576, 0, 4 | 32] {
            assert!(updating(&Manifest { state_flags: f, ..m.clone() }), "{f}");
        }
        assert!(!updating(&Manifest { state_flags: 4 | 64, ..m }), "running is not updating");
        assert_eq!(parse_acf("").build, None);
        assert_eq!(parse_acf("\"buildid\" \"\"").build, None);

        let root = std::env::temp_dir().join(format!("laptrace-evoguard-{}", std::process::id()));
        let install = root.join("steamapps/common/Assetto Corsa EVO");
        std::fs::create_dir_all(&install).unwrap();
        assert_eq!(manifest(&install), Manifest::default(), "no manifest");
        std::fs::write(root.join("steamapps/appmanifest_3058630.acf"), ACF.replace("25170311", NEW)).unwrap();
        assert_eq!(manifest(&install).build.as_deref(), Some(NEW));
        assert_eq!(since_ms(&install), 1795892347000);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn free_roam_ignores_only_track_data() {
        let mut v = View { build: Some("2".into()), state: State::Failed, writes: false, why: None, verified_at: None, verified: vec![], checks: run_checks(&files()) };
        assert!(free_roam_writes(&v), "all pass");
        v.checks[0] = Check { what: FREE_ROAM_MAY_FAIL.into(), ok: false, detail: String::new() };
        assert!(free_roam_writes(&v), "Track data alone");
        v.checks[1].ok = false;
        assert!(!free_roam_writes(&v), "anything else blocks");
        v.checks.clear();
        assert!(!free_roam_writes(&v), "no checks run");
        assert!(!free_roam_writes(&View { state: State::Updating, ..v.clone() }));
    }

    #[test]
    fn unchanged_files_pass_every_check() {
        let c = run_checks(&files());
        assert!(c.iter().all(|c| c.ok), "{c:#?}");
        assert_eq!(c.len(), 11);
    }

    #[test]
    fn each_changed_file_is_named() {
        let odd = |b: &Option<Vec<u8>>| {
            // field 41 = 1 as a padded varint: parses, does not re-encode the same
            let mut b = b.clone().unwrap();
            pb::put_varint(&mut b, 41 << 3);
            b.extend([0x81, 0x00]);
            Some(b)
        };
        let f = files();
        let mut x = f.clone();
        x.saves[1].1 = odd(&f.saves[1].1);
        assert_eq!(failed(&x), ["Race save"]);
        x.saves[1].1 = None;
        assert_eq!(failed(&x), ["Race save"], "gone");
        let x = Files { last: odd(&f.last), ..f.clone() };
        assert_eq!(failed(&x), ["Last session save"]);
        let x = Files { garage: odd(&f.garage), ..f.clone() };
        assert_eq!(failed(&x), ["Garage save"]);
        let x = Files { garage: None, ..f.clone() };
        assert_eq!(failed(&x), ["Garage save"]);
        let x = Files { assist: odd(&f.assist), ..f.clone() };
        assert_eq!(failed(&x), ["Assist settings save"]);
        let x = Files { assist: None, assist_current: None, ..f.clone() };
        assert!(failed(&x).is_empty(), "no assist files: nothing to write, nothing to block");
        // sessions moved to another field
        let mut x = f.clone();
        let mut top = pb::parse(f.saves[0].1.as_ref().unwrap()).unwrap();
        top.iter_mut().filter(|t| t.num == 3).for_each(|t| t.num = 9);
        x.saves[0].1 = Some(pb::encode(&top));
        assert_eq!(failed(&x)[0], "Practice save");
        // another session type's save under the name
        let mut x = f.clone();
        x.saves[0].1 = f.saves[1].1.clone();
        assert!(failed(&x).contains(&"Practice save".to_string()));

        let x = Files { content_note: Some("Could not read EVO's content package: no file table".into()), ..f.clone() };
        assert_eq!(failed(&x), ["Content package"]);
        let x = Files { content_build: Some(VERIFIED_BUILD.into()), ..f.clone() };
        assert_eq!(failed(&x), ["Content package"], "tables left over from the old build");
        let x = Files { cars: vec![], ..f.clone() };
        assert_eq!(failed(&x), ["Content tables"]);
        let mut x = f.clone();
        x.tracks.truncate(x.tracks.len() - 3);
        assert!(failed(&x).contains(&"Content tables".to_string()));
        // Kyalami is 4522 m in the saves; the new tables say otherwise
        let i = f.containers.windows(2).enumerate().filter(|(_, w)| *w == [0xaa, 0x23]).map(|(i, _)| i).collect::<Vec<_>>();
        assert!(!i.is_empty(), "4522 as a varint");
        let mut x = f.clone();
        for i in i {
            x.containers[i] = 0xab;
        }
        assert_eq!(failed(&x), ["Track data"]);
        assert_eq!(failed(&Files { exe: None, ..f }), ["Save layout in the game"]);
    }

    #[test]
    fn the_exes_layouts_are_compared() {
        assert!(schema_problems(&schema(&exe(|_, _| {}))).is_empty());
        let p = |e: Vec<u8>| schema_problems(&schema(&e));
        assert_eq!(p(exe(|m, f| if m == "GameModeSelectionSession" { f.retain(|x| x.1 != "num_opponents") })), ["GameModeSelectionSession.num_opponents is gone"]);
        assert_eq!(p(exe(|m, f| if m == "LastGameMode" { f[1].1 = "season".into() })), ["LastGameMode field 2 is season, was weather_type"]);
        assert_eq!(p(exe(|m, f| if m == "PGUID" { f[0].2 = 9 })), ["PGUID.a has another type"]);
        assert_eq!(p(exe(|m, f| if m == "TrackItem" { f.push((12, "dlc_id".into(), 5)) })), ["TrackItem has a new field, dlc_id"]);
        assert!(p(exe(|m, f| if m == "GameModeSave" { f.push((4, "extra".into(), 5)) })).is_empty(), "a new field elsewhere is kept as it is");
        assert_eq!(p(b"nothing".to_vec()).len(), MESSAGES.len() + ENUMS.len() + crate::evoopts::MESSAGES.len() + crate::evoopts::ENUMS.len() + crate::evofreeroam::MESSAGES.len() + crate::evofreeroam::ENUMS.len());
        // #163: a nested enum value, and an assist field
        assert_eq!(p(exe(|m, f| if m == "RacingSettingsAssistPreset" { f.retain(|x| x.1 != "ideal_line") })), ["RacingSettingsAssistPreset.ideal_line is gone"]);
        assert_eq!(p(exe(|m, f| if m == "GameModeSelectionSession" { f.retain(|x| x.0 != 32) })), ["GameModeSelectionSession.aggressivness is gone"]);
    }

    #[test]
    fn the_verified_build_needs_no_checks() {
        let v = evaluate(&db(), &man(VERIFIED_BUILD), false, false, 5, |_| panic!("not run"));
        assert_eq!((v.state, v.writes, v.why, v.verified_at), (State::Verified, true, None, Some(0)));
        // asked for: shown, and a failure does not undo it
        let v = evaluate(&db(), &man(VERIFIED_BUILD), false, true, 5, |_| vec![check("x", Err("y".into()))]);
        assert_eq!((v.state, v.writes, v.checks.len()), (State::Verified, true, 1));
    }

    #[test]
    fn a_new_build_is_verified_once_its_checks_pass() {
        let c = db();
        let mut bad = files();
        bad.last = None;
        let v = evaluate(&c, &man(NEW), false, false, 5, |b| run_checks(&Files { build: b.into(), ..bad }));
        assert_eq!((v.state, v.writes, v.verified_at), (State::Failed, false, None));
        assert!(v.why.unwrap().contains("Failed: Last session save."));
        assert_eq!(verified(&c).len(), 1, "a failed build is not recorded");
        assert_eq!(evaluate(&c, &man(NEW), true, true, 6, |_| panic!("EVO is running")).state, State::Running);

        let v = evaluate(&c, &man(NEW), false, false, 7, |b| run_checks(&Files { build: b.into(), ..files() }));
        assert_eq!((v.state, v.writes, v.verified_at), (State::Verified, true, Some(7)));
        assert_eq!(verified(&c).iter().map(|v| v.build.as_str()).collect::<Vec<_>>(), [NEW, VERIFIED_BUILD]);
        // and stays so without running them again, EVO open or not
        assert!(evaluate(&c, &man(NEW), true, false, 8, |_| panic!("not run")).writes);
        // rolling back to the first build, or on to a third
        assert!(evaluate(&c, &man(VERIFIED_BUILD), false, false, 8, |_| panic!("not run")).writes);
        assert!(!evaluate(&c, &man("27000000"), false, false, 8, |_| vec![]).writes, "no checks is not a pass");
    }

    #[test]
    fn nothing_is_written_during_an_update_or_without_a_build() {
        let m = Manifest { state_flags: 6, ..man(VERIFIED_BUILD) };
        let v = evaluate(&db(), &m, false, true, 5, |_| panic!("not run"));
        assert_eq!((v.state, v.writes), (State::Updating, false));
        let v = evaluate(&db(), &Manifest::default(), false, true, 5, |_| panic!("not run"));
        assert_eq!((v.state, v.writes), (State::Unknown, false));
    }

    /// `cargo test -p laptrace-server real_game -- --ignored --nocapture`, on the game PC:
    /// the checks on the installed game, read-only (tables into a temp folder).
    #[test]
    #[ignore]
    fn real_game_files_pass() {
        let root = std::env::temp_dir().join(format!("laptrace-evoguard-real-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let db = root.join("x.db");
        let (paths, d) = (Paths::from_env(), Dirs::new(&db));
        let m = manifest(&paths.install);
        eprintln!("{m:?}");
        let c = run_checks(&read_files(&db, &paths, &d, m.build.as_deref().unwrap()));
        let _ = std::fs::remove_dir_all(&root);
        for x in &c {
            eprintln!("{} {}: {}", if x.ok { "ok  " } else { "FAIL" }, x.what, x.detail);
        }
        assert!(c.iter().all(|c| c.ok));
        // and through the guard, as if this build had never been seen
        let v = evaluate(&self::db(), &Manifest { build: Some("99".into()), ..m }, false, false, 1, |_| c);
        assert_eq!(v.state, State::Verified);
    }
}
