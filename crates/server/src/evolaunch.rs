//! AC EVO launcher (#109 phase 2): pick a car, a track and a session type,
//! write them into EVO's own "last choice" saves, then start EVO through Steam.
//!
//! EVO has no command line to start a session, but its menus remember the last
//! choice in bare protobuf files under `Saved Games/ACE`. Their schemas come
//! from the descriptors embedded in `AssettoCorsaEVO.exe` (docs/evo-launcher.md):
//!
//! | File | Message | What we change |
//! | --- | --- | --- |
//! | `GameModes/GameModeType_PRACTICE.gamemodesave` | `GameModeSave` | `sessions[0].track_item` |
//! | `GameModes/GameModeType_INSTANT_RACE.gamemodesave` | `GameModeSave` | `sessions[0].track_item`, `duration` (laps), `num_opponents` |
//! | `GameModes/gamemode.lastgamemode` | `LastGameMode` | `type` (which mode the menu opens on) |
//! | `ProfileData/<guid>/OpenData/garage.drivergarage` | `DriverGarageData` | `selected_car_pguid` |
//!
//! The files are edited at the wire level: every field we do not touch is kept
//! as its original bytes, and a file is only written when parsing and
//! re-encoding it unchanged gives back exactly the bytes on disk. Writes happen
//! only while EVO is not running, after a timestamped backup of every file, via
//! a temp file and rename, and are read back and checked.
//!
//! A car can only be picked if EVO has already given it a GUID in the player's
//! garage: that GUID is in the log line `onSetPlayerCurrentCarCommand: Set new
//! car <guid> content\cars\<id>\…` and in `guid_map.carhashguid`. The GUID is
//! made per profile (it is in neither the exe nor content.kspkg), so cars never
//! picked in EVO are listed but marked "pick once in EVO".
//!
//! v0.2 (#128): every track and layout comes from EVO's own content tables
//! (`evocontent.rs`); their `TrackItem`s are only written when the ones built
//! from the tables reproduce every track item in the saves byte for byte.
//! Weather (`LastGameMode.weather_type`) and the time of day
//! (`GameModeSelectionSession.time_of_day`) can be set too.

use crate::evocontent::{self, CarRow, Content};
use crate::evomods::{car_name, Paths, APP_ID};
use crate::evostats::{self, CarStats};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

// ------------------------------------------------------------------ protobuf wire format

pub mod pb {
    //! Just enough protobuf to edit a message without its schema: a list of
    //! fields in file order, each value kept as it was on the wire.

    #[derive(Clone, Debug, PartialEq)]
    pub enum Val {
        Varint(u64),
        I64([u8; 8]),
        Len(Vec<u8>),
        I32([u8; 4]),
    }

    #[derive(Clone, Debug, PartialEq)]
    pub struct Field {
        pub num: u32,
        pub val: Val,
    }

    fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let c = *b.get(*i)?;
            *i += 1;
            v |= u64::from(c & 0x7f) << shift;
            if c < 0x80 {
                return Some(v);
            }
        }
        None
    }

    pub fn put_varint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let c = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(c);
                return;
            }
            out.push(c | 0x80);
        }
    }

    /// Parse one message level. None for anything that is not a well-formed
    /// message (groups, field 0, truncated values).
    pub fn parse(b: &[u8]) -> Option<Vec<Field>> {
        let mut i = 0;
        let mut out = Vec::new();
        while i < b.len() {
            let tag = varint(b, &mut i)?;
            let num = u32::try_from(tag >> 3).ok().filter(|n| *n > 0)?;
            let val = match tag & 7 {
                0 => Val::Varint(varint(b, &mut i)?),
                1 => {
                    let v = b.get(i..i + 8)?.try_into().ok()?;
                    i += 8;
                    Val::I64(v)
                }
                2 => {
                    let n = usize::try_from(varint(b, &mut i)?).ok()?;
                    let v = b.get(i..i.checked_add(n)?)?.to_vec();
                    i += n;
                    Val::Len(v)
                }
                5 => {
                    let v = b.get(i..i + 4)?.try_into().ok()?;
                    i += 4;
                    Val::I32(v)
                }
                _ => return None,
            };
            out.push(Field { num, val });
        }
        Some(out)
    }

    pub fn encode(fields: &[Field]) -> Vec<u8> {
        let mut out = Vec::new();
        for f in fields {
            let wt = match f.val {
                Val::Varint(_) => 0,
                Val::I64(_) => 1,
                Val::Len(_) => 2,
                Val::I32(_) => 5,
            };
            put_varint(&mut out, (u64::from(f.num) << 3) | wt);
            match &f.val {
                Val::Varint(v) => put_varint(&mut out, *v),
                Val::I64(v) => out.extend_from_slice(v),
                Val::Len(v) => {
                    put_varint(&mut out, v.len() as u64);
                    out.extend_from_slice(v);
                }
                Val::I32(v) => out.extend_from_slice(v),
            }
        }
        out
    }

    /// Parse, but only if re-encoding gives back exactly `b`. This is the
    /// guard every write goes through.
    pub fn exact(b: &[u8]) -> Option<Vec<Field>> {
        let f = parse(b)?;
        (encode(&f) == b).then_some(f)
    }

    pub fn get(fs: &[Field], num: u32) -> Option<&Val> {
        fs.iter().find(|f| f.num == num).map(|f| &f.val)
    }

    pub fn bytes(fs: &[Field], num: u32) -> Option<&[u8]> {
        match get(fs, num)? {
            Val::Len(v) => Some(v),
            _ => None,
        }
    }

    pub fn string(fs: &[Field], num: u32) -> Option<String> {
        bytes(fs, num).and_then(|b| String::from_utf8(b.to_vec()).ok())
    }

    pub fn uint(fs: &[Field], num: u32) -> Option<u64> {
        match get(fs, num)? {
            Val::Varint(v) => Some(*v),
            _ => None,
        }
    }

    /// Replace the first field `num`, or insert it before the first field with
    /// a higher number (where protobuf would have written it).
    pub fn set(fs: &mut Vec<Field>, num: u32, val: Val) {
        if let Some(f) = fs.iter_mut().find(|f| f.num == num) {
            f.val = val;
        } else {
            let at = fs.iter().position(|f| f.num > num).unwrap_or(fs.len());
            fs.insert(at, Field { num, val });
        }
    }
}

use pb::Val;

// ------------------------------------------------------------------ the files

pub const PRACTICE_FILE: &str = "GameModes/GameModeType_PRACTICE.gamemodesave";
pub const RACE_FILE: &str = "GameModes/GameModeType_INSTANT_RACE.gamemodesave";
pub const LAST_FILE: &str = "GameModes/gamemode.lastgamemode";
pub const GUID_MAP: &str = "guid_map.carhashguid";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Practice,
    Race,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Practice, Mode::Race];
    pub fn file(self) -> &'static str {
        match self {
            Mode::Practice => PRACTICE_FILE,
            Mode::Race => RACE_FILE,
        }
    }
    /// `GameModeType` in EVO's ClientCommandsUtil.proto.
    pub fn type_num(self) -> u64 {
        match self {
            Mode::Practice => 10,
            Mode::Race => 3,
        }
    }
    /// The event name EVO gives a layout in this mode ("GP Time Attack", "GP Race").
    pub fn event(self, layout: &str) -> String {
        match self {
            Mode::Practice => format!("{layout} Time Attack"),
            Mode::Race => format!("{layout} Race"),
        }
    }
    fn other(self) -> Mode {
        match self {
            Mode::Practice => Mode::Race,
            Mode::Race => Mode::Practice,
        }
    }
}

/// `GameModeSave.sessions` (3), and inside a session: name (1), duration (2),
/// duration_type (3, 1 = time, 2 = laps), time_of_day (4), track_item (5), num_opponents (7).
const SESSIONS: u32 = 3;
const DURATION: u32 = 2;
const DURATION_TYPE: u32 = 3;
const TIME_OF_DAY: u32 = 4;
/// `GameModeSelectionTimeOfDay`: year (1), month (2), day (3), hour (4), minute (5).
const HOUR: u32 = 4;
const MINUTE: u32 = 5;
const TRACK_ITEM: u32 = 5;
const NUM_OPPONENTS: u32 = 7;
const LAPS: u64 = 2;
/// `TrackItem`: nation (1), name (2), layout (3), max_drivers (5), event_name (6), track_length (9).
const T_NATION: u32 = 1;
const T_CONTINENT: u32 = 8;
const T_NAME: u32 = 2;
const T_LAYOUT: u32 = 3;
const T_MAX: u32 = 5;
const T_EVENT: u32 = 6;
const T_LENGTH: u32 = 9;
/// `is_rolling_start_allowed`, new in EVO 0.10 (build 27201243).
const T_ROLLING: u32 = 11;
/// `LastGameMode.type` (1), `weather_type` (2); `DriverGarageData.selected_car_pguid` (4); `PGUID` a (1), b (2).
const LAST_TYPE: u32 = 1;
const LAST_WEATHER: u32 = 2;
/// `GameModeSelectionWeatherType` (GameModeSelectionClientCommands.proto), in enum order.
pub const WEATHER: [&str; 9] = ["Clear", "Scattered clouds", "Broken clouds", "Overcast", "Drizzle", "Rain", "Heavy rain", "Custom", "Damp"];
const SELECTED_CAR: u32 = 4;

/// Where a track item came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// EVO's own save for this session type (or one of our backups of it).
    Save,
    /// The other session type's save, event name changed by EVO's pattern.
    Pattern,
    /// Built from EVO's content tables.
    Content,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Track {
    /// "<name>|<layout>"
    pub key: String,
    pub name: String,
    pub layout: String,
    pub event: String,
    pub nation: String,
    pub continent: String,
    pub max_drivers: u64,
    pub length_m: u64,
    /// Picked for this session type in EVO itself (from its save or one of our backups).
    pub seen: bool,
    pub source: Source,
    /// laptrace may write this item into EVO's save.
    pub writable: bool,
    /// The layout map (`/api/evo/trackmap/<file>`), when the package has one.
    pub map: Option<String>,
    /// The game's own photo of the layout (`/api/evo/image/tracks/<slug>.jpg`), when extracted.
    pub image: Option<String>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

pub fn track_item(raw: &[u8]) -> Option<Track> {
    let f = pb::parse(raw)?;
    let name = pb::string(&f, T_NAME)?;
    let layout = pb::string(&f, T_LAYOUT).unwrap_or_default();
    Some(Track {
        key: format!("{name}|{layout}"),
        event: pb::string(&f, T_EVENT).unwrap_or_default(),
        nation: pb::string(&f, T_NATION).unwrap_or_default(),
        continent: pb::string(&f, T_CONTINENT).unwrap_or_default(),
        max_drivers: pb::uint(&f, T_MAX).unwrap_or(0),
        length_m: pb::uint(&f, T_LENGTH).unwrap_or(0),
        seen: true,
        source: Source::Save,
        writable: true,
        map: None,
        image: None,
        raw: raw.to_vec(),
        name,
        layout,
    })
}

/// The first session of a GameModeSave.
fn session(save: &[u8]) -> Option<Vec<pb::Field>> {
    pb::parse(pb::bytes(&pb::parse(save)?, SESSIONS)?)
}

/// The track item in a save's first session.
pub fn saved_item(save: &[u8]) -> Option<Track> {
    session(save).and_then(|s| pb::bytes(&s, TRACK_ITEM).and_then(track_item))
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Current {
    pub track: Option<String>,
    /// Race only, when the race is set in laps.
    pub laps: Option<u64>,
    pub opponents: Option<u64>,
    /// Session start time (hour, minute), when the save has one.
    pub time: Option<(u64, u64)>,
}

pub fn current(save: &[u8]) -> Option<Current> {
    let s = session(save)?;
    let laps = (pb::uint(&s, DURATION_TYPE) == Some(LAPS)).then(|| pb::uint(&s, DURATION).unwrap_or(0));
    Some(Current {
        track: pb::bytes(&s, TRACK_ITEM).and_then(track_item).map(|t| t.key),
        laps,
        opponents: pb::uint(&s, NUM_OPPONENTS),
        time: pb::bytes(&s, TIME_OF_DAY).and_then(pb::parse).map(|t| (pb::uint(&t, HOUR).unwrap_or(0), pb::uint(&t, MINUTE).unwrap_or(0))),
    })
}

/// Set a proto3 integer: 0 is written by leaving the field out, as EVO does.
fn set_int(f: &mut Vec<pb::Field>, num: u32, v: u64) {
    if v == 0 {
        f.retain(|x| x.num != num);
    } else {
        pb::set(f, num, Val::Varint(v));
    }
}

/// Tracks offered per mode, and whether the content tables are trusted.
///
/// From every save we have of each mode (current and backups), then every
/// layout event in EVO's content tables (`content`: mode and the TrackItem
/// built from the tables). Content items are writable only when every track
/// item in the saves that the tables also list is byte for byte the one built
/// from the tables (and there is at least one); otherwise they are listed but
/// not writable ("pick once in EVO"). Without trusted tables, a track seen
/// only in the other mode is offered with its event name rewritten by EVO's
/// pattern, as in v0.1.
pub fn catalog(saves: &[(Mode, Vec<u8>)], content: &[(Mode, Vec<u8>)]) -> (BTreeMap<Mode, Vec<Track>>, bool) {
    let mut out: BTreeMap<Mode, BTreeMap<String, Track>> = BTreeMap::new();
    for (mode, b) in saves {
        if let Some(t) = session(b).and_then(|s| pb::bytes(&s, TRACK_ITEM).and_then(track_item)) {
            // newest first: the save on disk wins over older backups
            out.entry(*mode).or_default().entry(t.key.clone()).or_insert(t);
        }
    }
    let mut from_tables: BTreeMap<Mode, BTreeMap<String, Track>> = BTreeMap::new();
    for (mode, raw) in content {
        if let Some(mut t) = track_item(raw) {
            t.seen = false;
            t.source = Source::Content;
            from_tables.entry(*mode).or_default().entry(t.key.clone()).or_insert(t);
        }
    }
    let mut overlap = 0;
    let mut same = true;
    for (mode, ts) in &out {
        for (k, t) in ts {
            if let Some(c) = from_tables.get(mode).and_then(|m| m.get(k)) {
                overlap += 1;
                same &= c.raw == t.raw || before_rolling(&c.raw) == t.raw;
            }
        }
    }
    let trusted = overlap > 0 && same;

    for mode in Mode::ALL {
        if !trusted {
            // v0.1: cross the other mode's saved items by EVO's event pattern
            let other = mode.other();
            let crossed: Vec<Track> = out.get(&other).map(|m| m.values().cloned().collect()).unwrap_or_default();
            for t in crossed.into_iter().filter(|t| t.source == Source::Save && t.event == other.event(&t.layout)) {
                let mut f = pb::parse(&t.raw).unwrap_or_default();
                pb::set(&mut f, T_EVENT, Val::Len(mode.event(&t.layout).into_bytes()));
                if let Some(mut o) = track_item(&pb::encode(&f)) {
                    o.seen = false;
                    o.source = Source::Pattern;
                    out.entry(mode).or_default().entry(o.key.clone()).or_insert(o);
                }
            }
        }
        for (k, mut t) in from_tables.remove(&mode).unwrap_or_default() {
            t.writable = trusted;
            out.entry(mode).or_default().entry(k).or_insert(t);
        }
    }
    (out.into_iter().map(|(m, ts)| (m, ts.into_values().collect())).collect(), trusted)
}

/// A built item as a save from before EVO 0.10 has it: without the rolling-start
/// flag. Right after the update EVO's saves are still the old ones, and they
/// match the tables byte for byte except for that field.
fn before_rolling(raw: &[u8]) -> Vec<u8> {
    let mut f = pb::parse(raw).unwrap_or_default();
    f.retain(|x| x.num != T_ROLLING);
    pb::encode(&f)
}

/// (mode, TrackItem bytes) for every released layout event in the tables.
pub fn content_items(c: &Content) -> Vec<(Mode, Vec<u8>)> {
    evocontent::layout_events(&c.tracks, &c.containers).iter().map(|(m, t, k)| (*m, evocontent::track_item(t, k))).collect()
}

/// One session's new bytes. Err when the file is not byte-exact or a value is
/// out of range.
pub fn edit_session(save: &[u8], track: Option<&Track>, laps: Option<u64>, opponents: Option<u64>, time: Option<(u64, u64)>) -> Result<Vec<u8>, String> {
    let mut top = pb::exact(save).ok_or("save does not re-encode byte for byte")?;
    let at = top.iter().position(|f| f.num == SESSIONS && matches!(f.val, Val::Len(_))).ok_or("save has no session")?;
    let Val::Len(sb) = &top[at].val else { unreachable!() };
    let mut s = pb::exact(sb).ok_or("session does not re-encode byte for byte")?;
    if let Some(t) = track {
        pb::set(&mut s, TRACK_ITEM, Val::Len(t.raw.clone()));
    }
    if let Some(l) = laps {
        if pb::uint(&s, DURATION_TYPE) != Some(LAPS) {
            return Err("this session is not set in laps".into());
        }
        if !(1..=200).contains(&l) {
            return Err(format!("laps {l} out of range 1-200"));
        }
        pb::set(&mut s, DURATION, Val::Varint(l));
    }
    if let Some(o) = opponents {
        let max = pb::bytes(&s, TRACK_ITEM).and_then(track_item).map_or(0, |t| t.max_drivers);
        if max == 0 || o >= max {
            return Err(format!("{o} opponents: the track takes {max} cars"));
        }
        pb::set(&mut s, NUM_OPPONENTS, Val::Varint(o));
    }
    if let Some((h, m)) = time {
        if h > 23 || m > 59 {
            return Err(format!("time {h}:{m:02} out of range"));
        }
        let tb = pb::bytes(&s, TIME_OF_DAY).ok_or("this session has no time of day")?;
        let mut t = pb::exact(tb).ok_or("time of day does not re-encode byte for byte")?;
        set_int(&mut t, HOUR, h);
        set_int(&mut t, MINUTE, m);
        pb::set(&mut s, TIME_OF_DAY, Val::Len(pb::encode(&t)));
    }
    top[at].val = Val::Len(pb::encode(&s));
    Ok(pb::encode(&top))
}

pub fn edit_last(last: &[u8], mode: Mode, weather: Option<u64>) -> Result<Vec<u8>, String> {
    let mut f = pb::exact(last).ok_or("last game mode does not re-encode byte for byte")?;
    pb::set(&mut f, LAST_TYPE, Val::Varint(mode.type_num()));
    if let Some(w) = weather {
        if w as usize >= WEATHER.len() {
            return Err(format!("unknown weather {w}"));
        }
        set_int(&mut f, LAST_WEATHER, w);
    }
    Ok(pb::encode(&f))
}

/// `LastGameMode.weather_type` (absent = 0 = clear).
pub fn last_weather(last: &[u8]) -> Option<u64> {
    Some(pb::uint(&pb::parse(last)?, LAST_WEATHER).unwrap_or(0))
}

pub fn last_mode(last: &[u8]) -> Option<Mode> {
    let t = pb::uint(&pb::parse(last)?, LAST_TYPE).unwrap_or(0);
    Mode::ALL.into_iter().find(|m| m.type_num() == t)
}

// ------------------------------------------------------------------ cars

/// "446c1040-13bd-a9cf-c0d9-02935ef9b082" or "446c104013bda9cf-c0d902935ef9b082" -> (a, b).
pub fn parse_guid(s: &str) -> Option<(u64, u64)> {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    Some((u64::from_str_radix(&hex[..16], 16).ok()?, u64::from_str_radix(&hex[16..], 16).ok()?))
}

pub fn fmt_guid((a, b): (u64, u64)) -> String {
    format!("{a:016x}-{b:016x}")
}

pub fn pguid(b: &[u8]) -> Option<(u64, u64)> {
    let f = pb::parse(b)?;
    Some((pb::uint(&f, 1)?, pb::uint(&f, 2)?))
}

pub fn selected_car(garage: &[u8]) -> Option<(u64, u64)> {
    pguid(pb::bytes(&pb::parse(garage)?, SELECTED_CAR)?)
}

pub fn edit_garage(garage: &[u8], car: (u64, u64)) -> Result<Vec<u8>, String> {
    let mut f = pb::exact(garage).ok_or("garage does not re-encode byte for byte")?;
    let g = pb::encode(&[pb::Field { num: 1, val: Val::Varint(car.0) }, pb::Field { num: 2, val: Val::Varint(car.1) }]);
    pb::set(&mut f, SELECTED_CAR, Val::Len(g));
    Ok(pb::encode(&f))
}

/// Every car GUID EVO knows (the values of guid_map.carhashguid).
pub fn known_guids(map: &[u8]) -> BTreeSet<(u64, u64)> {
    let Some(f) = pb::parse(map) else { return BTreeSet::new() };
    f.iter()
        .filter(|e| e.num == 1)
        .filter_map(|e| match &e.val {
            Val::Len(b) => pb::parse(b).and_then(|x| pb::bytes(&x, 2).and_then(pguid)),
            _ => None,
        })
        .collect()
}

/// Car id -> its garage GUID, from `Set new car <guid> content\cars\<id>\…`
/// lines. Logs in time order; the last line for a car wins.
pub fn log_cars(logs: &[String]) -> BTreeMap<String, (u64, u64)> {
    let mut out = BTreeMap::new();
    for text in logs {
        for line in text.lines() {
            let Some(at) = line.find("Set new car ") else { continue };
            let mut w = line[at + "Set new car ".len()..].split_whitespace();
            let (Some(g), Some(path)) = (w.next(), w.next()) else { continue };
            let Some(id) = path.strip_prefix("content\\cars\\").and_then(|p| p.split('\\').next()) else { continue };
            if let Some(g) = parse_guid(g) {
                out.insert(id.to_string(), g);
            }
        }
    }
    out
}

/// "Audi R8 LMS GT3 Evo II" -> "audi r8 lms gt3 evo 2".
fn norm(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| match w {
            "ii" => "2",
            "iii" => "3",
            "iv" => "4",
            w => w,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Does laptrace's car name (from EVO's shared memory) name this car?
pub fn same_car(id_name: &str, lap_car: &str) -> bool {
    let (a, b) = (norm(id_name), norm(lap_car));
    !a.is_empty() && (a == b || b.starts_with(&format!("{a} ")) || a.starts_with(&format!("{b} ")))
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Car {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub year: u64,
    /// "GT3", "Road", … (evocontent::class_of); empty without the content tables.
    pub class: String,
    pub mass_kg: Option<f32>,
    /// The car's garage GUID; None: never picked in EVO, so it cannot be pre-selected.
    pub guid: Option<String>,
    pub selected: bool,
    pub stats: CarStats,
    /// The game's thumbnail of the default livery, when extracted.
    pub image: Option<String>,
    /// Every livery (evolivery.rs, #145); without GUIDs: the thumbnails only, when the car has more than one.
    pub liveries: Vec<Livery>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Livery {
    /// The visual preset's number ("1", "99"), as EVO names it; "2~1" in mechanical preset 2.
    pub name: String,
    pub image: String,
    /// EVO's own name for it ("296 GT3 Plain").
    pub label: String,
    /// The version of the car ("ABS TC"), when it has several.
    pub version: Option<String>,
    /// Race number on it; 0: none.
    pub number: u64,
    /// The GUID that selects it; None: display only.
    pub guid: Option<String>,
}

/// The car's pictures from the content cache: default thumbnail, then each livery by number.
pub fn car_images(c: &Content, id: &str) -> (Option<String>, Vec<Livery>) {
    let pre = format!("liveries/{id}~");
    let mut l: Vec<Livery> = c
        .images
        .range(pre.clone()..)
        .take_while(|k| k.starts_with(&pre))
        .filter_map(|k| {
            let name = k[pre.len()..].strip_suffix(".jpg")?.to_string();
            Some(Livery { image: format!("/api/evo/image/{k}"), label: format!("Livery {name}"), name, ..Livery::default() })
        })
        .collect();
    l.sort_by_key(|x| (x.name.parse::<u64>().unwrap_or(u64::MAX), x.name.clone()));
    (c.image("cars", &format!("{id}.jpg")), l)
}

/// What the car list is built from.
pub struct CarInputs<'a> {
    /// EVO's car table (empty when the package could not be read).
    pub rows: &'a [CarRow],
    pub mass: &'a std::collections::HashMap<String, f32>,
    pub log_cars: &'a BTreeMap<String, (u64, u64)>,
    pub known: &'a BTreeSet<(u64, u64)>,
    pub selected: Option<(u64, u64)>,
    pub laps: &'a [evostats::Lap],
    pub results: &'a [evostats::RaceResult],
    pub logged: &'a [evostats::LoggedRace],
}

fn class_rank(c: &str) -> usize {
    evocontent::CLASS_ORDER.iter().position(|x| *x == c).unwrap_or(evocontent::CLASS_ORDER.len())
}

/// Every car (EVO's table, plus any car in the logs it does not list), with its
/// GUID when EVO gave it one that guid_map also lists. Driven cars first, then
/// by class (race cars first), then by name.
pub fn cars(i: &CarInputs) -> Vec<Car> {
    let mut rows: Vec<CarRow> = i.rows.to_vec();
    for id in i.log_cars.keys() {
        if !rows.iter().any(|r| &r.id == id) {
            rows.push(CarRow { id: id.clone(), name: car_name(id), brand: String::new(), year: 0, class: String::new(), car_data: String::new(), release: true });
        }
    }
    let mut out: Vec<Car> = rows
        .into_iter()
        .map(|r| {
            let g = i.log_cars.get(&r.id).filter(|g| i.known.is_empty() || i.known.contains(g)).copied();
            Car {
                stats: evostats::stats(&r.name, i.laps, i.results, i.logged),
                mass_kg: i.mass.get(&r.id).copied(),
                guid: g.map(fmt_guid),
                selected: g.is_some() && i.selected == g,
                id: r.id,
                name: r.name,
                brand: r.brand,
                year: r.year,
                class: r.class,
                image: None,
                liveries: Vec::new(),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.stats.driven().cmp(&a.stats.driven()).then_with(|| class_rank(&a.class).cmp(&class_rank(&b.class))).then_with(|| a.name.cmp(&b.name))
    });
    out
}

// ------------------------------------------------------------------ disk

/// Where EVO's files are, and where our backups go.
#[derive(Clone, Debug)]
pub struct Dirs {
    pub saved: PathBuf,
    pub backups: PathBuf,
    /// Backups older than this (unix ms) are another EVO build's saves: not a source of track items (#150).
    pub since_ms: u64,
}

impl Dirs {
    pub fn new(db_path: &Path) -> Dirs {
        let data = db_path.parent().map(Path::to_path_buf).unwrap_or_default();
        let p = Paths::from_env();
        Dirs { since_ms: crate::evoguard::since_ms(&p.install), saved: p.saved, backups: data.join("evo-backups") }
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// `ProfileData/<guid>/OpenData/garage.drivergarage`, relative to Saved Games/ACE,
/// when there is exactly one profile.
pub fn garage_rel(saved: &Path) -> Option<String> {
    let found: Vec<String> = std::fs::read_dir(saved.join("ProfileData"))
        .ok()?
        .flatten()
        .filter(|e| e.path().join("OpenData/garage.drivergarage").is_file())
        .map(|e| format!("ProfileData/{}/OpenData/garage.drivergarage", e.file_name().to_string_lossy()))
        .collect();
    (found.len() == 1).then(|| found[0].clone())
}

/// Backup folders (unix ms), newest first.
pub fn backups(dir: &Path) -> Vec<u64> {
    let mut v: Vec<u64> = std::fs::read_dir(dir)
        .map(|r| r.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect())
        .unwrap_or_default();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v
}

/// Write via a temp file in the same folder, then rename over the target.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("laptrace-tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Copy every file we may change into backups/<now ms>/<same relative path>.
fn backup(d: &Dirs, rels: &[String]) -> Result<u64, String> {
    let mut ts = now_ms();
    while d.backups.join(ts.to_string()).exists() {
        ts += 1;
    }
    let root = d.backups.join(ts.to_string());
    for rel in rels {
        let from = d.saved.join(rel);
        if !from.is_file() {
            continue;
        }
        let to = root.join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| format!("backup: {e}"))?;
        std::fs::copy(&from, &to).map_err(|e| format!("backup {rel}: {e}"))?;
    }
    Ok(ts)
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Pick {
    pub mode: Option<Mode>,
    pub track: Option<String>,
    /// A car GUID from the car list.
    pub car: Option<String>,
    pub laps: Option<u64>,
    pub opponents: Option<u64>,
    /// `GameModeSelectionWeatherType` (index into WEATHER).
    pub weather: Option<u64>,
    /// Session start, "HH:MM".
    pub time: Option<String>,
    /// Session length, AI strength and aggressiveness, assists (#163).
    #[serde(flatten)]
    pub opts: crate::evoopts::Opts,
}

/// "14:30" -> (14, 30).
pub fn parse_time(t: &str) -> Option<(u64, u64)> {
    let (h, m) = t.split_once(':')?;
    let (h, m) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Written {
    pub backup: Option<u64>,
    pub changed: Vec<String>,
}

fn read_saves(d: &Dirs) -> Vec<(Mode, Vec<u8>)> {
    let mut roots = vec![d.saved.clone()];
    roots.extend(backups(&d.backups).into_iter().filter(|b| *b >= d.since_ms).map(|b| d.backups.join(b.to_string())));
    let mut out = Vec::new();
    for root in roots {
        for m in Mode::ALL {
            if let Ok(b) = std::fs::read(root.join(m.file())) {
                out.push((m, b));
            }
        }
    }
    out
}

/// Write a pick into EVO's saves. `running` says whether EVO is up;
/// `content` is the TrackItems built from EVO's content tables.
pub fn prepare(d: &Dirs, pick: &Pick, running: bool, content: &[(Mode, Vec<u8>)]) -> Result<Written, String> {
    if running {
        return Err("EVO is running. Close it first.".into());
    }
    let mode = pick.mode.ok_or("no session type")?;
    let (cat, _) = catalog(&read_saves(d), content);
    let track = match &pick.track {
        Some(k) => Some(cat.get(&mode).and_then(|ts| ts.iter().find(|t| &t.key == k)).ok_or(format!("unknown track {k}"))?.clone()),
        None => None,
    };
    if track.as_ref().is_some_and(|t| !t.writable) {
        return Err("laptrace cannot write that track yet: pick it once in EVO".into());
    }
    let time = match &pick.time {
        Some(t) => Some(parse_time(t).ok_or(format!("bad time {t}"))?),
        None => None,
    };
    let (laps, opponents) = if mode == Mode::Race { (pick.laps, pick.opponents) } else { (None, None) };
    let garage = garage_rel(&d.saved);
    let car = match &pick.car {
        Some(g) => {
            let g = parse_guid(g).ok_or("bad car id")?;
            if garage.is_none() {
                return Err("no single EVO profile found for the car pick".into());
            }
            if let Ok(map) = std::fs::read(d.saved.join(GUID_MAP)) {
                let known = known_guids(&map);
                if !known.is_empty() && !known.contains(&g) {
                    return Err("EVO does not know that car".into());
                }
            }
            Some(g)
        }
        None => None,
    };

    // Build every new file first; write nothing unless all of them succeed.
    let read = |rel: &str| std::fs::read(d.saved.join(rel)).map_err(|e| format!("{rel}: {e}"));
    let mut plan: Vec<(String, Vec<u8>, Vec<u8>)> = Vec::new();
    let save = read(mode.file())?;
    let session = edit_session(&save, track.as_ref(), laps, opponents, time)?;
    plan.push((mode.file().into(), save.clone(), crate::evoopts::edit_session(&session, mode, &pick.opts)?));
    let last = read(LAST_FILE)?;
    plan.push((LAST_FILE.into(), last.clone(), edit_last(&last, mode, pick.weather)?));
    if let (Some(g), Some(rel)) = (car, &garage) {
        let b = read(rel)?;
        plan.push((rel.clone(), b.clone(), edit_garage(&b, g)?));
    }
    plan.extend(crate::evoopts::assist_plan(&d.saved, &pick.opts)?);
    plan.retain(|(_, old, new)| old != new);
    if plan.is_empty() {
        return Ok(Written { backup: None, changed: vec![] });
    }

    let rels: Vec<String> = [PRACTICE_FILE, RACE_FILE, LAST_FILE].iter().map(|s| s.to_string()).chain(garage.clone()).chain(crate::evoopts::FILES.map(String::from)).collect();
    let ts = backup(d, &rels)?;
    for (rel, _, new) in &plan {
        write_atomic(&d.saved.join(rel), new).map_err(|e| format!("write {rel}: {e}"))?;
    }
    // Read back and check what EVO will see.
    for (rel, _, new) in &plan {
        let back = std::fs::read(d.saved.join(rel)).map_err(|e| format!("read back {rel}: {e}"))?;
        if &back != new || pb::exact(&back).is_none() {
            return Err(format!("{rel} did not read back as written; restore the backup"));
        }
    }
    let s = current(&std::fs::read(d.saved.join(mode.file())).unwrap_or_default()).ok_or("written save does not decode")?;
    let ok = track.as_ref().is_none_or(|t| s.track.as_deref() == Some(&t.key))
        && laps.is_none_or(|l| s.laps == Some(l))
        && opponents.is_none_or(|o| s.opponents == Some(o))
        && time.is_none_or(|t| s.time == Some(t))
        && last_mode(&std::fs::read(d.saved.join(LAST_FILE)).unwrap_or_default()) == Some(mode)
        && pick.weather.is_none_or(|w| last_weather(&std::fs::read(d.saved.join(LAST_FILE)).unwrap_or_default()) == Some(w))
        && car.is_none_or(|g| garage.as_ref().and_then(|r| std::fs::read(d.saved.join(r)).ok()).as_deref().and_then(selected_car) == Some(g))
        && crate::evoopts::verify(&d.saved, mode, &pick.opts);
    if !ok {
        return Err("written files do not decode to the pick; restore the backup".into());
    }
    Ok(Written { backup: Some(ts), changed: plan.into_iter().map(|(r, _, _)| r).collect() })
}

/// Put the newest backup's files back.
pub fn restore(d: &Dirs, running: bool) -> Result<Written, String> {
    if running {
        return Err("EVO is running. Close it first.".into());
    }
    let ts = *backups(&d.backups).first().ok_or("no backup yet")?;
    let root = d.backups.join(ts.to_string());
    let mut rels = Vec::new();
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if let Ok(r) = p.strip_prefix(root) {
                out.push(r.to_string_lossy().into_owned());
            }
        }
    }
    walk(&root, &root, &mut rels);
    rels.sort();
    let mut changed = Vec::new();
    for rel in rels {
        let b = std::fs::read(root.join(&rel)).map_err(|e| format!("{rel}: {e}"))?;
        let to = d.saved.join(&rel);
        if std::fs::read(&to).ok().as_deref() == Some(&b[..]) {
            continue;
        }
        write_atomic(&to, &b).map_err(|e| format!("restore {rel}: {e}"))?;
        changed.push(rel);
    }
    Ok(Written { backup: Some(ts), changed })
}

// ------------------------------------------------------------------ status

#[derive(Clone, Debug, Serialize)]
pub struct ModeState {
    pub mode: Mode,
    pub found: bool,
    pub byte_exact: bool,
    pub tracks: Vec<Track>,
    pub current: Option<Current>,
    pub max_drivers: Option<u64>,
}

/// Where the full track and car lists came from.
#[derive(Clone, Debug, Serialize)]
pub struct ContentState {
    /// EVO's content tables were read (from the package, or our cache of it).
    pub found: bool,
    /// The TrackItems built from them match the saves byte for byte, so any listed track can be written.
    pub trusted: bool,
    pub build_id: Option<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub running: bool,
    pub launched_at: Option<u64>,
    pub saved_dir: String,
    pub content: ContentState,
    pub cars: Vec<Car>,
    /// Why the car cannot be picked, when it cannot.
    pub car_note: Option<String>,
    pub modes: Vec<ModeState>,
    pub last_mode: Option<Mode>,
    /// `LastGameMode.weather_type` now.
    pub weather: Option<u64>,
    pub weather_names: [&'static str; 9],
    /// The game's picture per weather type, when extracted.
    pub weather_images: Vec<Option<String>>,
    pub backups: Vec<u64>,
}

/// Everything besides EVO's own files that the status needs.
#[derive(Default)]
pub struct Extra {
    pub content: Content,
    pub laps: Vec<evostats::Lap>,
    pub logged: Vec<evostats::LoggedRace>,
    /// Cars the register run saved (#144): they outlive EVO's log files.
    pub registered: BTreeMap<String, (u64, u64)>,
}

pub fn status(d: &Dirs, running: bool, x: &Extra) -> Status {
    let saves = read_saves(d);
    let items = content_items(&x.content);
    let (mut cat, trusted) = catalog(&saves, &items);
    for t in cat.values_mut().flatten() {
        t.map = x.content.map_for(&t.name, &t.layout);
        t.image = x.content.image("tracks", &format!("{}.jpg", evocontent::map_slug(&t.name, &t.layout)));
    }
    let modes = Mode::ALL
        .iter()
        .map(|m| {
            let b = std::fs::read(d.saved.join(m.file())).ok();
            let cur = b.as_deref().and_then(current);
            let max = b.as_deref().and_then(session).and_then(|s| pb::bytes(&s, TRACK_ITEM).and_then(track_item)).map(|t| t.max_drivers);
            ModeState {
                mode: *m,
                found: b.is_some(),
                byte_exact: b.as_deref().is_some_and(|b| pb::exact(b).is_some() && session(b).is_some()),
                tracks: cat.get(m).cloned().unwrap_or_default(),
                current: cur,
                max_drivers: max,
            }
        })
        .collect();

    let mut logs: Vec<(String, String)> = std::fs::read_dir(d.saved.join("Logs"))
        .map(|r| r.flatten().filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), String::from_utf8_lossy(&std::fs::read(e.path()).ok()?).into_owned()))).collect())
        .unwrap_or_default();
    logs.sort();
    let mut lc = x.registered.clone();
    lc.extend(log_cars(&logs.into_iter().map(|(_, t)| t).collect::<Vec<_>>()));
    let results = evostats::read_results(&d.saved.join("Results"));
    let map = std::fs::read(d.saved.join(GUID_MAP)).unwrap_or_default();
    let known = known_guids(&map);
    let liveries = crate::evolivery::Guids::new(&x.content.liveries, &map, &lc).unwrap_or_default();
    let garage = garage_rel(&d.saved);
    let selected = garage.as_ref().and_then(|r| std::fs::read(d.saved.join(r)).ok()).as_deref().and_then(selected_car);
    let car_note = match &garage {
        None => Some("No single EVO profile found, so the car cannot be picked here.".into()),
        Some(r) if std::fs::read(d.saved.join(r)).ok().and_then(|b| pb::exact(&b)).is_none() => Some("EVO's garage file is not in a form laptrace can rewrite exactly.".into()),
        _ => None,
    };
    Status {
        running,
        launched_at: *LAUNCHED.lock().unwrap(),
        saved_dir: d.saved.display().to_string(),
        content: ContentState {
            found: !x.content.tracks.is_empty(),
            trusted,
            build_id: x.content.meta.as_ref().and_then(|m| m.build_id.clone()),
            note: x.content.note.clone(),
        },
        cars: cars(&CarInputs { rows: &x.content.cars, mass: &x.content.mass, log_cars: &lc, known: &known, selected, laps: &x.laps, results: &results, logged: &x.logged })
            .into_iter()
            .map(|mut c| {
                (c.image, c.liveries) = car_images(&x.content, &c.id);
                crate::evolivery::apply(&mut c, &x.content, &liveries, selected);
                c
            })
            .collect(),
        car_note,
        modes,
        last_mode: std::fs::read(d.saved.join(LAST_FILE)).ok().as_deref().and_then(last_mode),
        weather: std::fs::read(d.saved.join(LAST_FILE)).ok().as_deref().and_then(last_weather),
        weather_names: WEATHER,
        weather_images: crate::evoimages::WEATHER_FILES.iter().map(|f| f.and_then(|f| x.content.image("weather", &format!("{f}.jpg")))).collect(),
        backups: backups(&d.backups),
    }
}

/// Is EVO (or the Proton/Steam wrapper around it) running? Any process whose
/// command line names the exe, which includes the bridge waiting for it.
pub fn evo_running() -> bool {
    crate::platform::any_process(|c| c.contains("assettocorsaevo.exe"))
}

// ------------------------------------------------------------------ launch

static LAUNCHED: Mutex<Option<u64>> = Mutex::new(None);

const DISPLAY_VARS: [&str; 4] = ["WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR"];

/// `systemctl --user show-environment` output -> map.
pub fn parse_env(text: &str) -> BTreeMap<String, String> {
    text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// The command that starts EVO: `systemd-run --user` so Steam (if it has to
/// start) lives in its own unit, not in laptrace.service's, with the session's
/// display variables, ours first, else the user manager's.
pub fn launch_command(own: &dyn Fn(&str) -> Option<String>, manager: &BTreeMap<String, String>) -> Vec<String> {
    let mut cmd: Vec<String> = ["systemd-run", "--user", "--collect", "--quiet"].iter().map(|s| s.to_string()).collect();
    for k in DISPLAY_VARS {
        if let Some(v) = own(k).or_else(|| manager.get(k).cloned()) {
            cmd.push(format!("--setenv={k}={v}"));
        }
    }
    cmd.extend(["steam".to_string(), "-applaunch".to_string(), APP_ID.to_string()]);
    cmd
}

pub(crate) fn launch(game_connected: bool) -> Result<u64, String> { // also rldemo.rs
    if evo_running() {
        return Err("EVO is already running.".into());
    }
    if game_connected {
        return Err("A game is already connected to laptrace.".into());
    }
    let cmd = crate::platform::steam_applaunch(
        || {
            let manager = std::process::Command::new("systemctl")
                .args(["--user", "show-environment"])
                .output()
                .map(|o| parse_env(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default();
            launch_command(&|k| std::env::var(k).ok(), &manager)
        },
        APP_ID,
        &[],
    );
    let out = std::process::Command::new(&cmd[0])
        .args(&cmd[1..])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", cmd[0]))?;
    if !out.status.success() {
        return Err(format!("{} failed: {}", cmd.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    let t = now_ms();
    *LAUNCHED.lock().unwrap() = Some(t);
    Ok(t)
}

// ------------------------------------------------------------------ http

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/evo/launch", get(status_http).post(launch_http))
        .route("/api/evo/prepare", post(prepare_http))
        .route("/api/evo/restore", post(restore_http))
        .route("/api/evo/trackmap/{file}", get(trackmap_http))
        .route("/api/evo/image/{dir}/{file}", get(image_http))
        .merge(crate::evoguard::routes())
        .merge(crate::evoauto::routes())
        .merge(crate::evoopts::routes())
        .merge(crate::registercars::routes())
        .merge(crate::evoworld::routes_http())
}

/// A game picture from the content cache (JPEG, decoded from EVO's own textures; evoimages.rs).
async fn image_http(State(app): State<crate::Shared>, axum::extract::Path((dir, file)): axum::extract::Path<(String, String)>) -> Result<([(axum::http::header::HeaderName, &'static str); 2], Vec<u8>), StatusCode> {
    if !["tracks", "cars", "liveries", "weather", "freeroam"].contains(&dir.as_str()) || !crate::evoimages::safe_jpg(&file) {
        return Err(StatusCode::NOT_FOUND);
    }
    let p = evocontent::cache_dir(&app.db_path).join("images").join(dir).join(file);
    let b = tokio::task::spawn_blocking(move || std::fs::read(p)).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.map_err(|_| StatusCode::NOT_FOUND)?;
    Ok(([(axum::http::header::CONTENT_TYPE, "image/jpeg"), (axum::http::header::CACHE_CONTROL, "max-age=86400")], b))
}

/// A layout map from the content cache (SVG, from EVO's own UI files).
async fn trackmap_http(State(app): State<crate::Shared>, axum::extract::Path(file): axum::extract::Path<String>) -> Result<([(axum::http::header::HeaderName, &'static str); 2], Vec<u8>), StatusCode> {
    if !evocontent::safe_name(&file) {
        return Err(StatusCode::NOT_FOUND);
    }
    let p = evocontent::cache_dir(&app.db_path).join("trackmaps").join(file);
    let b = tokio::task::spawn_blocking(move || std::fs::read(p)).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.map_err(|_| StatusCode::NOT_FOUND)?;
    Ok(([(axum::http::header::CONTENT_TYPE, "image/svg+xml"), (axum::http::header::CACHE_CONTROL, "max-age=86400")], b))
}

fn err(e: String) -> (StatusCode, String) {
    (StatusCode::CONFLICT, e)
}

async fn status_http(State(app): State<crate::Shared>) -> Result<Json<Status>, StatusCode> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let x = Extra { content: evocontent::load(&db), laps: evostats::evo_laps(&db), logged: evostats::logged_races(&db), registered: crate::registercars::saved(&db) };
        Json(status(&Dirs::new(&db), evo_running(), &x))
    })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn prepare_http(State(app): State<crate::Shared>, Json(p): Json<Pick>) -> Result<Json<Written>, (StatusCode, String)> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        crate::evoguard::may_write(&db).map_err(err)?;
        prepare(&Dirs::new(&db), &p, evo_running(), &content_items(&evocontent::load(&db))).map(Json).map_err(err)
    })
        .await
        .map_err(|e| err(e.to_string()))?
}

async fn restore_http(State(app): State<crate::Shared>) -> Result<Json<Written>, (StatusCode, String)> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        crate::evoguard::may_write(&db).map_err(err)?;
        restore(&Dirs::new(&db), evo_running()).map(Json).map_err(err)
    })
        .await
        .map_err(|e| err(e.to_string()))?
}

/// Body (optional): `{"auto_keys": false}` to launch without auto-start's keys (free roam).
async fn launch_http(State(app): State<crate::Shared>, body: axum::body::Bytes) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let keys = serde_json::from_slice::<serde_json::Value>(&body).ok().and_then(|v| v.get("auto_keys")?.as_bool()).unwrap_or(true);
    let connected = {
        let l = app.live.lock().unwrap();
        l.game.is_some() && l.last_rx.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2))
    };
    tokio::task::spawn_blocking(move || {
        let t = launch(connected).map_err(err)?;
        // watch EVO's log for the menu and the session; auto-start if it is on (#134)
        crate::evoauto::on_launch(&app, t, keys);
        Ok(Json(serde_json::json!({ "launched_at": t })))
    })
        .await
        .map_err(|e| err(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRACTICE: &[u8] = include_bytes!("../testdata/evo/GameModeType_PRACTICE.gamemodesave");
    const RACE: &[u8] = include_bytes!("../testdata/evo/GameModeType_INSTANT_RACE.gamemodesave");
    const LAST: &[u8] = include_bytes!("../testdata/evo/gamemode.lastgamemode");
    const GARAGE: &[u8] = include_bytes!("../testdata/evo/garage.drivergarage");
    const BMW: (u64, u64) = (0x446c104013bda9cf, 0xc0d902935ef9b082);
    const FERRARI: (u64, u64) = (0x4c6e9b3ca6551ddf, 0x574eca4962423f9d);

    #[test]
    fn real_saves_round_trip_byte_for_byte() {
        for b in [PRACTICE, RACE, LAST, GARAGE] {
            let f = pb::exact(b).expect("exact");
            assert_eq!(pb::encode(&f), b);
        }
        // and nested: every session and track item too
        for b in [PRACTICE, RACE] {
            let s = pb::bytes(&pb::parse(b).unwrap(), SESSIONS).unwrap().to_vec();
            assert!(pb::exact(&s).is_some());
            assert!(pb::exact(pb::bytes(&pb::parse(&s).unwrap(), TRACK_ITEM).unwrap()).is_some());
        }
        // a no-op edit leaves the files exactly as they were
        assert_eq!(edit_session(RACE, None, None, None, None).unwrap(), RACE);
        assert_eq!(edit_last(LAST, Mode::Race, None).unwrap(), LAST);
        assert_eq!(edit_garage(GARAGE, BMW).unwrap(), GARAGE);
    }

    #[test]
    fn non_minimal_varint_is_not_exact() {
        // field 1 varint 1, written with a padded varint
        assert!(pb::parse(&[0x08, 0x81, 0x00]).is_some());
        assert!(pb::exact(&[0x08, 0x81, 0x00]).is_none());
        assert!(pb::parse(&[0x0b]).is_none(), "groups refused");
        assert!(pb::parse(&[0x0a, 0x05, 0x01]).is_none(), "truncated");
    }

    #[test]
    fn reads_the_real_saves() {
        assert_eq!(current(PRACTICE).unwrap(), Current { track: Some("Kyalami|GP".into()), laps: None, opponents: None, time: Some((10, 45)) });
        assert_eq!(current(RACE).unwrap(), Current { track: Some("Kyalami|GP".into()), laps: Some(5), opponents: Some(9), time: Some((15, 0)) });
        assert_eq!(last_weather(LAST), Some(0), "absent = clear");
        assert_eq!(last_mode(LAST), Some(Mode::Race));
        assert_eq!(selected_car(GARAGE), Some(BMW));
        let t = track_item(pb::bytes(&session(RACE).unwrap(), TRACK_ITEM).unwrap()).unwrap();
        assert_eq!((t.event.as_str(), t.nation.as_str(), t.max_drivers, t.length_m), ("GP Race", "RSA", 20, 4522));
    }

    #[test]
    fn edits_change_only_what_was_asked() {
        let b = edit_session(RACE, None, Some(12), Some(15), None).unwrap();
        assert_eq!(current(&b).unwrap(), Current { track: Some("Kyalami|GP".into()), laps: Some(12), opponents: Some(15), time: Some((15, 0)) });
        assert_eq!(b.len(), RACE.len(), "same varint widths here");
        // every other session field is untouched
        let (s0, s1) = (session(RACE).unwrap(), session(&b).unwrap());
        assert_eq!(s0.len(), s1.len());
        for (x, y) in s0.iter().zip(&s1) {
            if x.num != DURATION && x.num != NUM_OPPONENTS {
                assert_eq!(x, y);
            }
        }
        // and back again restores the original bytes
        assert_eq!(edit_session(&b, None, Some(5), Some(9), None).unwrap(), RACE);
        assert!(edit_session(RACE, None, None, Some(20), None).is_err(), "20 opponents + you > 20 cars");
        assert!(edit_session(PRACTICE, None, Some(3), None, None).is_err(), "practice is timed, not laps");

        let p = edit_last(LAST, Mode::Practice, None).unwrap();
        assert_eq!(last_mode(&p), Some(Mode::Practice));
        assert_eq!(&p[2..], &LAST[2..], "only the type byte changes");

        let g = edit_garage(GARAGE, FERRARI).unwrap();
        assert_eq!(selected_car(&g), Some(FERRARI));
        assert_eq!(edit_garage(&g, BMW).unwrap(), GARAGE);
    }

    #[test]
    fn catalog_offers_each_mode_and_crosses_by_pattern() {
        let (cat, trusted) = catalog(&[(Mode::Practice, PRACTICE.to_vec()), (Mode::Race, RACE.to_vec())], &[]);
        assert!(!trusted, "no tables");
        assert_eq!(cat[&Mode::Practice].len(), 1);
        assert!(cat[&Mode::Practice][0].seen && cat[&Mode::Race][0].seen);
        // only the race save: practice gets Kyalami GP with the Time Attack event
        let (cat, _) = catalog(&[(Mode::Race, RACE.to_vec())], &[]);
        let p = &cat[&Mode::Practice][0];
        assert_eq!((p.key.as_str(), p.event.as_str(), p.seen, p.source), ("Kyalami|GP", "GP Time Attack", false, Source::Pattern));
        // which is byte for byte the item in the real practice save
        assert_eq!(p.raw, pb::bytes(&session(PRACTICE).unwrap(), TRACK_ITEM).unwrap());
    }

    #[test]
    fn track_swap_writes_the_item() {
        let (cat, _) = catalog(&[(Mode::Practice, PRACTICE.to_vec())], &[]);
        let mut t = cat[&Mode::Race][0].clone();
        let mut f = pb::parse(&t.raw).unwrap();
        pb::set(&mut f, T_NAME, Val::Len(b"Laguna Seca".to_vec()));
        t.raw = pb::encode(&f);
        let b = edit_session(RACE, Some(&t), None, None, None).unwrap();
        assert_eq!(current(&b).unwrap().track.as_deref(), Some("Laguna Seca|GP"));
        assert_eq!(edit_session(&b, cat[&Mode::Race].first(), None, None, None).unwrap(), RACE);
    }

    #[test]
    fn cars_from_logs_and_tables() {
        let log = "[x] onSetPlayerCurrentCarCommand: Set new car 4c6e9b3c-a655-1ddf-574e-ca4962423f9d content\\cars\\ks_ferrari_296_gt3\\presets\\preset_296gt3_mech_1.mechanicalcarpreset\n\
                   [x] ACEVO-2629 onSetPlayerCurrentCarCommand: Set new car 446c1040-13bd-a9cf-c0d9-02935ef9b082 content\\cars\\ks_bmw_m4_gt3\\presets\\preset_m4gt3_mech_1.mechanicalcarpreset\n\
                   [x] Set new car 47bc618c-ff85-06f1-d386-04a6244f5c92 content\\cars\\ks_audi_r8_lms_gt3_evo_2\\presets\\x.mechanicalcarpreset";
        let lc = log_cars(&[log.to_string()]);
        assert_eq!(lc["ks_bmw_m4_gt3"], BMW);
        let lap = |car: &str, ms: i64| evostats::Lap { car: car.into(), track: "Kyalami".into(), layout: "GP".into(), lap_ms: ms, valid_timed: true, recorded_at: ms, m: 4500.0 };
        let laps = vec![lap("BMW M4 GT3 Evo", 111615), lap("Ferrari 296 GT3", 111261), lap("Ferrari 296 GT3", 112000)];
        let known: BTreeSet<_> = [BMW, FERRARI].into_iter().collect();
        let rows = crate::evocontent::cars(include_bytes!("../testdata/evo/cars.table"));
        let mass = std::collections::HashMap::from([("ks_bmw_m4_gt3".to_string(), 1385.0f32)]);
        let base = CarInputs { rows: &rows, mass: &mass, log_cars: &lc, known: &known, selected: Some(BMW), laps: &laps, results: &[], logged: &[] };
        let c = cars(&base);
        assert_eq!(c.len(), 71, "every car in EVO's table");
        assert_eq!(c.iter().take(2).map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ks_bmw_m4_gt3", "ks_ferrari_296_gt3"], "driven first, then class, then name");
        let bmw = &c[0];
        assert_eq!((bmw.guid.as_deref(), bmw.selected, bmw.mass_kg, bmw.class.as_str(), bmw.stats.laps), (Some("446c104013bda9cf-c0d902935ef9b082"), true, Some(1385.0), "GT3", 1));
        assert_eq!(c[1].stats.best[0].best_ms, 111261);
        let audi = c.iter().find(|c| c.id == "ks_audi_r8_lms_gt3_evo_2").unwrap();
        assert!(audi.guid.is_none(), "in the log but not in guid_map");
        assert!(c.iter().find(|c| c.id == "ks_porsche_935").unwrap().guid.is_none(), "never picked");
        assert_eq!((c[2].class.as_str(), c.last().unwrap().class.as_str()), ("Formula", "Road"), "undriven: race classes first");
        // without the tables: the log's cars, named from their ids
        let c = cars(&CarInputs { rows: &[], log_cars: &lc, known: &BTreeSet::new(), ..base });
        assert_eq!(c.len(), 3);
        assert!(c.iter().all(|c| c.guid.is_some()), "no guid map: every logged GUID passes");
        assert!(same_car("Audi R8 LMS GT3 EVO 2", "Audi R8 LMS GT3 Evo II"));
        assert!(same_car("BMW M4 GT3", "BMW M4 GT3 Evo"));
        assert!(!same_car("BMW M4 GT3", "BMW M4 GT34"), "prefix only on a word boundary");
        assert!(!same_car("Ferrari 296 GT3", "Ferrari 296 Challenge"));
    }

    fn content() -> Content {
        Content {
            tracks: crate::evocontent::tracks(include_bytes!("../testdata/evo/tracks.table")),
            containers: crate::evocontent::containers(include_bytes!("../testdata/evo/track_containers.table")),
            ..Content::default()
        }
    }

    #[test]
    fn tables_reproduce_the_saved_kyalami_items_byte_for_byte() {
        let items = content_items(&content());
        for (mode, save) in [(Mode::Practice, PRACTICE), (Mode::Race, RACE)] {
            let saved = pb::bytes(&session(save).unwrap(), TRACK_ITEM).unwrap().to_vec();
            let built: Vec<&Vec<u8>> = items.iter().filter(|(m, raw)| *m == mode && track_item(raw).unwrap().key == "Kyalami|GP").map(|(_, r)| r).collect();
            assert_eq!(built, [&saved], "{mode:?}");
        }
        let (cat, trusted) = catalog(&[(Mode::Practice, PRACTICE.to_vec()), (Mode::Race, RACE.to_vec())], &items);
        assert!(trusted);
        assert_eq!(cat[&Mode::Race].len(), 36);
        assert_eq!(cat[&Mode::Practice].len(), 37);
        assert!(cat.values().flatten().all(|t| t.writable));
        let k = cat[&Mode::Race].iter().find(|t| t.key == "Kyalami|GP").unwrap();
        assert_eq!((k.source, k.seen), (Source::Save, true));
        let cota = cat[&Mode::Race].iter().find(|t| t.key == "Circuit Of The Americas|Club").unwrap();
        assert_eq!((cota.event.as_str(), cota.nation.as_str(), cota.continent.as_str(), cota.max_drivers, cota.length_m, cota.source), ("Club Time Race", "USA", "North America", 9, 3702, Source::Content));
        // a write of a table item round-trips and decodes
        let b = edit_session(RACE, Some(cota), None, Some(8), None).unwrap();
        assert_eq!(current(&b).unwrap().track.as_deref(), Some("Circuit Of The Americas|Club"));
        assert!(edit_session(RACE, Some(cota), None, Some(9), None).is_err(), "COTA Club takes 9 cars");
    }

    #[test]
    fn a_save_from_before_0_10_lacks_only_the_rolling_start_flag() {
        let mut items = content_items(&content());
        for (_, raw) in items.iter_mut() {
            let mut f = pb::parse(raw).unwrap();
            f.push(pb::Field { num: T_ROLLING, val: Val::Varint(1) });
            *raw = pb::encode(&f);
        }
        let (cat, trusted) = catalog(&[(Mode::Practice, PRACTICE.to_vec()), (Mode::Race, RACE.to_vec())], &items);
        assert!(trusted, "the old saves still vouch for the tables");
        assert!(cat.values().flatten().all(|t| t.writable));
        // any other difference still fails
        for (_, raw) in items.iter_mut() {
            if track_item(raw).unwrap().key == "Kyalami|GP" {
                let mut f = pb::parse(raw).unwrap();
                pb::set(&mut f, T_LENGTH, Val::Varint(4523));
                *raw = pb::encode(&f);
            }
        }
        assert!(!catalog(&[(Mode::Race, RACE.to_vec())], &items).1);
    }

    #[test]
    fn tables_not_trusted_when_a_saved_item_differs() {
        let mut items = content_items(&content());
        for (_, raw) in items.iter_mut() {
            if track_item(raw).unwrap().key == "Kyalami|GP" {
                let mut f = pb::parse(raw).unwrap();
                pb::set(&mut f, T_LENGTH, Val::Varint(4523));
                *raw = pb::encode(&f);
            }
        }
        let (cat, trusted) = catalog(&[(Mode::Race, RACE.to_vec())], &items);
        assert!(!trusted);
        let monza = cat[&Mode::Race].iter().find(|t| t.key == "Monza|GP").unwrap();
        assert!(!monza.writable, "listed, not writable");
        assert!(cat[&Mode::Race].iter().find(|t| t.key == "Kyalami|GP").unwrap().writable, "the saved item still is");
        assert_eq!(cat[&Mode::Practice].iter().find(|t| t.key == "Kyalami|GP").unwrap().source, Source::Pattern);
        assert!(!catalog(&[], &items).1, "nothing to compare with: not trusted");
    }

    #[test]
    fn weather_and_time_edits() {
        let w = edit_last(LAST, Mode::Race, Some(5)).unwrap();
        assert_eq!(last_weather(&w), Some(5));
        assert_eq!(last_mode(&w), Some(Mode::Race));
        assert_eq!(edit_last(&w, Mode::Race, Some(0)).unwrap(), LAST, "clear again: field left out, original bytes");
        assert!(edit_last(LAST, Mode::Race, Some(9)).is_err());
        let b = edit_session(PRACTICE, None, None, None, Some((14, 0))).unwrap();
        assert_eq!(current(&b).unwrap().time, Some((14, 0)));
        assert_eq!(edit_session(&b, None, None, None, Some((10, 45))).unwrap(), PRACTICE);
        assert!(edit_session(PRACTICE, None, None, None, Some((24, 0))).is_err());
        assert_eq!(parse_time("07:05"), Some((7, 5)));
        assert_eq!(parse_time("25:00"), None);
    }

    #[test]
    fn guid_map_values() {
        let pg = |(a, b): (u64, u64)| pb::encode(&[pb::Field { num: 1, val: Val::Varint(a) }, pb::Field { num: 2, val: Val::Varint(b) }]);
        let entry = |h: u64, g| pb::encode(&[pb::Field { num: 1, val: Val::Varint(h) }, pb::Field { num: 2, val: Val::Len(pg(g)) }]);
        let map = pb::encode(&[pb::Field { num: 1, val: Val::Len(entry(7, BMW)) }, pb::Field { num: 1, val: Val::Len(entry(9, FERRARI)) }]);
        assert_eq!(known_guids(&map), [BMW, FERRARI].into_iter().collect());
        assert_eq!(parse_guid("446c1040-13bd-a9cf-c0d9-02935ef9b082"), Some(BMW));
        assert_eq!(fmt_guid(BMW), "446c104013bda9cf-c0d902935ef9b082");
    }

    #[test]
    fn launch_command_uses_manager_env_when_missing() {
        let mgr = parse_env("DISPLAY=:0\nWAYLAND_DISPLAY=wayland-1\nXDG_RUNTIME_DIR=/run/user/1000\nDBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus\nHOME=/home/user");
        let own = |k: &str| (k == "DISPLAY").then(|| ":1".to_string());
        let c = launch_command(&own, &mgr);
        assert_eq!(&c[..4], ["systemd-run", "--user", "--collect", "--quiet"]);
        assert!(c.contains(&"--setenv=DISPLAY=:1".to_string()), "own env wins");
        assert!(c.contains(&"--setenv=WAYLAND_DISPLAY=wayland-1".to_string()));
        assert!(c.contains(&"--setenv=DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus".to_string()));
        assert!(!c.iter().any(|a| a.contains("HOME")));
        assert_eq!(&c[c.len() - 3..], ["steam", "-applaunch", "3058630"]);
    }

    fn scratch(name: &str) -> Dirs {
        let root = std::env::temp_dir().join(format!("laptrace-evolaunch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let saved = root.join("ACE");
        std::fs::create_dir_all(saved.join("GameModes")).unwrap();
        std::fs::create_dir_all(saved.join("ProfileData/p1/OpenData")).unwrap();
        std::fs::create_dir_all(saved.join("Logs")).unwrap();
        std::fs::write(saved.join(PRACTICE_FILE), PRACTICE).unwrap();
        std::fs::write(saved.join(RACE_FILE), RACE).unwrap();
        std::fs::write(saved.join(LAST_FILE), LAST).unwrap();
        std::fs::write(saved.join("ProfileData/p1/OpenData/garage.drivergarage"), GARAGE).unwrap();
        std::fs::write(
            saved.join("Logs/log-261130-1.txt"),
            "Set new car 4c6e9b3c-a655-1ddf-574e-ca4962423f9d content\\cars\\ks_ferrari_296_gt3\\presets\\p.mechanicalcarpreset\n",
        )
        .unwrap();
        Dirs { saved, backups: root.join("data/evo-backups"), since_ms: 0 }
    }

    #[test]
    fn prepare_backs_up_writes_verifies_and_restores() {
        let d = scratch("prep");
        let garage = d.saved.join("ProfileData/p1/OpenData/garage.drivergarage");
        let pick = Pick { mode: Some(Mode::Practice), track: Some("Kyalami|GP".into()), car: Some(fmt_guid(FERRARI)), laps: Some(9), opponents: Some(3), ..Pick::default() };
        assert!(prepare(&d, &pick, true, &[]).is_err(), "refused while EVO runs");
        assert!(backups(&d.backups).is_empty());

        let w = prepare(&d, &pick, false, &[]).unwrap();
        assert_eq!(w.changed, [LAST_FILE.to_string(), "ProfileData/p1/OpenData/garage.drivergarage".to_string()], "practice save already on Kyalami; laps ignored for practice");
        let ts = w.backup.unwrap();
        assert_eq!(std::fs::read(d.backups.join(ts.to_string()).join(LAST_FILE)).unwrap(), LAST);
        assert_eq!(std::fs::read(d.backups.join(ts.to_string()).join("ProfileData/p1/OpenData/garage.drivergarage")).unwrap(), GARAGE);
        assert_eq!(selected_car(&std::fs::read(&garage).unwrap()), Some(FERRARI));
        assert_eq!(last_mode(&std::fs::read(d.saved.join(LAST_FILE)).unwrap()), Some(Mode::Practice));
        assert!(!d.saved.join("GameModes/gamemode.laptrace-tmp").exists());

        // nothing to change: no write, no backup
        assert_eq!(prepare(&d, &pick, false, &[]).unwrap(), Written { backup: None, changed: vec![] });

        let race = Pick { mode: Some(Mode::Race), laps: Some(8), opponents: Some(11), weather: Some(5), time: Some("13:30".into()), ..Pick::default() };
        let w2 = prepare(&d, &race, false, &[]).unwrap();
        assert_eq!(w2.changed, [RACE_FILE.to_string(), LAST_FILE.to_string()]);
        let cur = current(&std::fs::read(d.saved.join(RACE_FILE)).unwrap()).unwrap();
        assert_eq!((cur.laps, cur.time), (Some(8), Some((13, 30))));

        let lap = evostats::Lap { car: "Ferrari 296 GT3".into(), track: "Kyalami".into(), layout: "GP".into(), lap_ms: 111261, valid_timed: true, recorded_at: 1, m: 4500.0 };
        let st = status(&d, false, &Extra { laps: vec![lap], ..Extra::default() });
        assert_eq!(st.backups.len(), 2);
        assert_eq!(st.cars.len(), 1);
        assert!(st.cars[0].selected && st.cars[0].stats.best[0].best_ms == 111261);
        assert_eq!((st.last_mode, st.weather), (Some(Mode::Race), Some(5)));
        assert!(!st.content.found && !st.content.trusted);
        assert!(st.modes.iter().all(|m| m.byte_exact && m.found));

        // restore the newest backup: race save and last mode as before w2
        assert!(restore(&d, true).is_err());
        let r = restore(&d, false).unwrap();
        assert_eq!(r.backup, w2.backup);
        assert_eq!(std::fs::read(d.saved.join(RACE_FILE)).unwrap(), RACE);
        assert_eq!(last_mode(&std::fs::read(d.saved.join(LAST_FILE)).unwrap()), Some(Mode::Practice));

        assert!(prepare(&d, &Pick { mode: Some(Mode::Race), track: Some("Nowhere|X".into()), ..Pick::default() }, false, &[]).is_err());
        assert!(prepare(&d, &Pick { mode: Some(Mode::Race), car: Some(fmt_guid((1, 2))), ..Pick::default() }, false, &[]).is_ok(), "no guid map here, so any guid passes the map check");
        // a table track: refused while the tables are not trusted, written once they are
        let items = content_items(&content());
        let monza = Pick { mode: Some(Mode::Race), track: Some("Monza|GP".into()), ..Pick::default() };
        let mut bad = items.clone();
        bad.retain(|(_, r)| track_item(r).unwrap().key != "Kyalami|GP");
        assert!(prepare(&d, &monza, false, &bad).unwrap_err().contains("pick it once in EVO"), "no overlap with the saves: not trusted");
        let w = prepare(&d, &monza, false, &items).unwrap();
        assert!(w.changed.contains(&RACE_FILE.to_string()));
        assert_eq!(current(&std::fs::read(d.saved.join(RACE_FILE)).unwrap()).unwrap().track.as_deref(), Some("Monza|GP"));
        let _ = std::fs::remove_dir_all(d.saved.parent().unwrap());
    }

    #[test]
    fn refuses_a_save_that_does_not_round_trip() {
        let d = scratch("inexact");
        // field 41 = 1, written as a padded (non-minimal) varint
        let mut odd = Vec::new();
        pb::put_varint(&mut odd, (41 << 3) as u64);
        odd.extend_from_slice(&[0x81, 0x00]);
        let mut bad2 = RACE.to_vec();
        bad2.extend_from_slice(&odd);
        std::fs::write(d.saved.join(RACE_FILE), &bad2).unwrap();
        let e = prepare(&d, &Pick { mode: Some(Mode::Race), laps: Some(7), ..Pick::default() }, false, &[]).unwrap_err();
        assert!(e.contains("byte for byte"), "{e}");
        assert_eq!(std::fs::read(d.saved.join(RACE_FILE)).unwrap(), bad2, "untouched");
        assert!(backups(&d.backups).is_empty(), "nothing written, not even a backup");
        let _ = std::fs::remove_dir_all(d.saved.parent().unwrap());
    }

    #[test]
    fn car_and_livery_images_from_the_cache() {
        let mut c = Content::default();
        for k in ["cars/ks_a.jpg", "liveries/ks_a~10.jpg", "liveries/ks_a~2.jpg", "liveries/ks_a~99.jpg", "liveries/ks_ab~1.jpg"] {
            c.images.insert(k.into());
        }
        let (img, l) = car_images(&c, "ks_a");
        assert_eq!(img.as_deref(), Some("/api/evo/image/cars/ks_a.jpg"));
        assert_eq!(l.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["2", "10", "99"]);
        assert_eq!(l[0].image, "/api/evo/image/liveries/ks_a~2.jpg");
        assert_eq!(car_images(&c, "ks_b"), (None, vec![]));
    }
}

