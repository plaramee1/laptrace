//! AC EVO free roam (EVO 0.10, build 27201243): pre-select its options.
//!
//! Free roam has no `GameModeType_FREEROAM.gamemodesave`. EVO keeps the free
//! roam menu's options in `GameModes/free_roam.freeroamoptions`, a
//! `FreeRoamOptions` (GameModeSelectionClientCommands.proto):
//!
//! | Field | What | Values |
//! | --- | --- | --- |
//! | time_of_day (1) | `GameModeSelectionTimeOfDay` | hour (4), minute (5) |
//! | weather_preset (2) | `GameModeWeatherData` | type (1): `GameModeSelectionWeatherType` |
//! | experience (7) | `FreeRoamExperience` | Easy 0, Realistic 1 |
//! | show_navigation_line (11) | bool | |
//! | starting_spawn_group_guid (13) | fixed64 | a `FreeRoamSpawnsData.guid` |
//! | show_navigation_turns (14) | bool | |
//! | traffic_quantity (16) | `FreeRoamTrafficQuantity` | Off 0, Low 1, Medium 2, High 3 |
//! | enable_traffic_collisions (17) | bool | |
//! | traffic_mode (18) | `FreeRoamTrafficMode` | Standard 0, Realistic 1 |
//! | version (100) | int | 2 |
//!
//! The first file seen (2026-12-09): 14:29, scattered clouds, Easy, traffic
//! Medium with collisions, no spawn group (EVO's default). proto3: a zero or
//! false value is left out, so setting one removes the field.
//!
//! Spawn groups are the rows of `system\freeroam_spawns.table` in the content
//! package (`FreeRoamSpawnsData`, row field 29: guid 1, name 2, poi_type 3,
//! is_enabled 4, is_default 5, spawns_wp 6, poi_transform 7). Offered: the
//! enabled `ParkingLot` rows (the 13 towns; Adenau and Touristenfahrten are marked default).
//! That `starting_spawn_group_guid` takes these guids is the obvious reading,
//! not yet seen in a save EVO wrote: see docs/evo-launcher.md, "Free roam".
//!
//! Written like the other modes (sessiontypes.rs): only when the file
//! re-encodes byte for byte, with a backup, temp-and-rename and read-back.
//! `LastGameMode` is not touched: EVO did not write it when free roam was
//! started from its menu.

use crate::evolaunch::pb::{self, Field, Val};
use serde::{Deserialize, Serialize};

pub const FILE: &str = "GameModes/free_roam.freeroamoptions";
/// In the content cache (evocontent.rs copies it out of the package).
pub const SPAWNS_CACHE: &str = "freeroam_spawns.table";
pub const SPAWNS_TABLE: &str = "system\\freeroam_spawns.table";

const TIME: u32 = 1;
const WEATHER: u32 = 2;
const EXPERIENCE: u32 = 7;
const NAV_LINE: u32 = 11;
const SPAWN: u32 = 13;
const NAV_TURNS: u32 = 14;
const TRAFFIC: u32 = 16;
const COLLISIONS: u32 = 17;
const TRAFFIC_MODE: u32 = 18;
/// In `GameModeSelectionTimeOfDay`.
const HOUR: u32 = 4;
const MINUTE: u32 = 5;
/// In `GameModeWeatherData`.
const WEATHER_TYPE: u32 = 1;

pub const TRAFFIC_NAMES: [&str; 4] = ["Off", "Low", "Medium", "High"];
pub const TRAFFIC_MODES: [&str; 2] = ["Standard", "Realistic"];
pub const EXPERIENCES: [&str; 2] = ["Easy", "Realistic"];

/// What the file says now. A guid is a string: it does not fit a JS number.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Options {
    pub spawn: Option<String>,
    pub traffic: u64,
    pub traffic_mode: u64,
    pub collisions: bool,
    pub experience: u64,
    pub nav_line: bool,
    pub nav_turns: bool,
    pub time: Option<(u64, u64)>,
    pub weather: u64,
}

/// A change: every field optional. `spawn: ""` goes back to EVO's default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pick {
    pub spawn: Option<String>,
    pub traffic: Option<u64>,
    pub traffic_mode: Option<u64>,
    pub collisions: Option<bool>,
    pub experience: Option<u64>,
    pub nav_line: Option<bool>,
    pub nav_turns: Option<bool>,
}

fn flag(f: &[Field], n: u32) -> bool {
    pb::uint(f, n).unwrap_or(0) != 0
}

fn fixed64(f: &[Field], n: u32) -> Option<u64> {
    match pb::get(f, n)? {
        Val::I64(b) => Some(u64::from_le_bytes(*b)),
        _ => None,
    }
}

pub fn current(b: &[u8]) -> Option<Options> {
    let f = pb::exact(b)?;
    let sub = |n: u32| pb::bytes(&f, n).and_then(pb::parse).unwrap_or_default();
    let tod = sub(TIME);
    Some(Options {
        spawn: fixed64(&f, SPAWN).map(|g| g.to_string()),
        traffic: pb::uint(&f, TRAFFIC).unwrap_or(0),
        traffic_mode: pb::uint(&f, TRAFFIC_MODE).unwrap_or(0),
        collisions: flag(&f, COLLISIONS),
        experience: pb::uint(&f, EXPERIENCE).unwrap_or(0),
        nav_line: flag(&f, NAV_LINE),
        nav_turns: flag(&f, NAV_TURNS),
        time: pb::bytes(&f, TIME).map(|_| (pb::uint(&tod, HOUR).unwrap_or(0), pb::uint(&tod, MINUTE).unwrap_or(0))),
        weather: pb::uint(&sub(WEATHER), WEATHER_TYPE).unwrap_or(0),
    })
}

/// Set or, for the proto3 default, remove.
fn put(f: &mut Vec<Field>, n: u32, v: u64) {
    if v == 0 {
        f.retain(|x| x.num != n);
    } else {
        pb::set(f, n, Val::Varint(v));
    }
}

/// Set a field of the sub-message `n`; the sub-message is created when missing.
fn put_sub(f: &mut Vec<Field>, n: u32, inner: &[(u32, u64)]) -> Result<(), String> {
    let mut s = match pb::bytes(f, n) {
        Some(b) => pb::exact(b).ok_or("a free roam option does not re-encode byte for byte")?,
        None => vec![],
    };
    for (k, v) in inner {
        put(&mut s, *k, *v);
    }
    pb::set(f, n, Val::Len(pb::encode(&s)));
    Ok(())
}

fn check(v: Option<u64>, names: &[&str], what: &str) -> Result<(), String> {
    match v {
        Some(x) if x as usize >= names.len() => Err(format!("unknown {what} {x}")),
        _ => Ok(()),
    }
}

/// The options with a pick, the start time and the weather applied.
pub fn edit(b: &[u8], p: &Pick, time: Option<(u64, u64)>, weather: Option<u64>) -> Result<Vec<u8>, String> {
    let mut f = pb::exact(b).ok_or("free_roam.freeroamoptions does not re-encode byte for byte")?;
    check(p.traffic, &TRAFFIC_NAMES, "traffic")?;
    check(p.traffic_mode, &TRAFFIC_MODES, "traffic mode")?;
    check(p.experience, &EXPERIENCES, "experience")?;
    if let Some(w) = weather {
        if w as usize >= crate::evolaunch::WEATHER.len() {
            return Err(format!("unknown weather {w}"));
        }
        put_sub(&mut f, WEATHER, &[(WEATHER_TYPE, w)])?;
    }
    if let Some((h, m)) = time {
        if h > 23 || m > 59 {
            return Err("bad time".into());
        }
        put_sub(&mut f, TIME, &[(HOUR, h), (MINUTE, m)])?;
    }
    if let Some(s) = &p.spawn {
        if s.is_empty() {
            f.retain(|x| x.num != SPAWN);
        } else {
            let g: u64 = s.parse().map_err(|_| format!("bad spawn point {s}"))?;
            pb::set(&mut f, SPAWN, Val::I64(g.to_le_bytes()));
        }
    }
    for (n, v) in [
        (TRAFFIC, p.traffic),
        (TRAFFIC_MODE, p.traffic_mode),
        (EXPERIENCE, p.experience),
        (COLLISIONS, p.collisions.map(u64::from)),
        (NAV_LINE, p.nav_line.map(u64::from)),
        (NAV_TURNS, p.nav_turns.map(u64::from)),
    ] {
        if let Some(v) = v {
            put(&mut f, n, v);
        }
    }
    Ok(pb::encode(&f))
}

/// Does the file now say what was picked?
pub fn matches(b: &[u8], p: &Pick, time: Option<(u64, u64)>, weather: Option<u64>) -> bool {
    let Some(o) = current(b) else { return false };
    p.spawn.as_ref().is_none_or(|s| o.spawn.as_deref().unwrap_or("") == s)
        && p.traffic.is_none_or(|v| o.traffic == v)
        && p.traffic_mode.is_none_or(|v| o.traffic_mode == v)
        && p.experience.is_none_or(|v| o.experience == v)
        && p.collisions.is_none_or(|v| o.collisions == v)
        && p.nav_line.is_none_or(|v| o.nav_line == v)
        && p.nav_turns.is_none_or(|v| o.nav_turns == v)
        && time.is_none_or(|t| o.time == Some(t))
        && weather.is_none_or(|w| o.weather == w)
}

/// For the update guard: change every option and change it back; same bytes.
pub fn guard_check(b: Option<&[u8]>) -> Result<String, String> {
    let Some(b) = b else { return Ok("not there (free roam not started yet), so it is left alone".into()) };
    let o = current(b).ok_or(crate::evoguard::DIFFERS)?;
    let flip = Pick {
        spawn: Some(if o.spawn.is_some() { String::new() } else { "1".into() }),
        traffic: Some(if o.traffic == 3 { 1 } else { 3 }),
        traffic_mode: Some(1 - o.traffic_mode.min(1)),
        collisions: Some(!o.collisions),
        experience: Some(1 - o.experience.min(1)),
        nav_line: Some(!o.nav_line),
        nav_turns: Some(!o.nav_turns),
    };
    let t2 = Some(o.time.map_or((12, 0), |(h, m)| ((h + 1) % 24, m)));
    let w2 = Some(if o.weather == 5 { 0 } else { 5 });
    let changed = edit(b, &flip, t2, w2)?;
    if !matches(&changed, &flip, t2, w2) {
        return Err("changed free roam options do not decode to the change".into());
    }
    let back = Pick {
        spawn: Some(o.spawn.clone().unwrap_or_default()),
        traffic: Some(o.traffic),
        traffic_mode: Some(o.traffic_mode),
        collisions: Some(o.collisions),
        experience: Some(o.experience),
        nav_line: Some(o.nav_line),
        nav_turns: Some(o.nav_turns),
    };
    // a missing time or weather message cannot be "removed" by a value; only
    // compare when the file had them
    let back_bytes = edit(&changed, &back, o.time.or(t2), Some(o.weather))?;
    if o.time.is_some() && pb::bytes(&pb::exact(b).unwrap_or_default(), WEATHER).is_some() && back_bytes != b {
        return Err("changing the free roam options and back does not give the same bytes".into());
    }
    Ok(format!("{} bytes, the same after a change and back", b.len()))
}

// ------------------------------------------------------------------ spawn points

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Spawn {
    /// u64 as a string.
    pub guid: String,
    pub name: String,
    pub kind: String,
    pub default: bool,
    /// World position of the place (`poi_transform.position` x and z, metres), for the map.
    pub x: f32,
    pub z: f32,
}

/// A named place on the map that is not offered as a start (landmarks, garages,
/// fuel stations...): context for the map only.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Place {
    pub name: String,
    pub kind: String,
    pub x: f32,
    pub z: f32,
}

fn f32_of(f: &[Field], n: u32) -> Option<f32> {
    match pb::get(f, n)? {
        Val::I32(b) => Some(f32::from_le_bytes(*b)),
        _ => None,
    }
}

/// `poi_transform` (7) -> position (1) -> (x, z).
fn position(f: &[Field]) -> Option<(f32, f32)> {
    let t = pb::parse(pb::bytes(f, 7)?)?;
    let p = pb::parse(pb::bytes(&t, 1)?)?;
    Some((f32_of(&p, 1).unwrap_or(0.0), f32_of(&p, 3).unwrap_or(0.0)))
}

/// Kinds shown on the map besides the starts.
const PLACE_KINDS: [&str; 6] = ["Landmark", "CarGarage", "GasStation", "Restaurant", "Hotel", "Statue"];

pub fn places(table: &[u8]) -> Vec<Place> {
    crate::evocontent::table_rows_of(table, 29)
        .iter()
        .filter(|f| pb::string(f, 3).is_some_and(|k| PLACE_KINDS.contains(&k.as_str())))
        .filter_map(|f| {
            let (x, z) = position(f)?;
            Some(Place { name: pb::string(f, 2).filter(|n| !n.is_empty() && !n.starts_with("Dev "))?, kind: pb::string(f, 3)?, x, z })
        })
        .collect()
}

/// The spawn groups the launcher offers: enabled parking lots, the default first.
pub fn spawns(table: &[u8]) -> Vec<Spawn> {
    let mut out: Vec<Spawn> = crate::evocontent::table_rows_of(table, 29)
        .iter()
        .filter(|f| flag(f, 4) && pb::string(f, 3).as_deref() == Some("ParkingLot"))
        .filter_map(|f| {
            let (x, z) = position(f).unwrap_or((0.0, 0.0));
            Some(Spawn {
                guid: pb::uint(f, 1)?.to_string(),
                name: pb::string(f, 2).filter(|n| !n.is_empty())?,
                kind: pb::string(f, 3).unwrap_or_default(),
                default: flag(f, 5),
                x,
                z,
            })
        })
        .collect();
    out.sort_by(|a, b| b.default.cmp(&a.default).then_with(|| a.name.cmp(&b.name)));
    out
}

// ------------------------------------------------------------------ guard

/// (number, name, type, repeated, message or enum name), as in evoguard's MESSAGES.
pub type Want = (u32, &'static str, u64, bool, &'static str);
const BOOL: u64 = 8;
const MSG: u64 = 11;
const ENUM: u64 = 14;
const FIXED64: u64 = 6;

pub const MESSAGES: [(&str, &[Want]); 3] = [
    (
        "FreeRoamOptions",
        &[
            (1, "time_of_day", MSG, false, "GameModeSelectionTimeOfDay"),
            (2, "weather_preset", MSG, false, "GameModeWeatherData"),
            (7, "experience", ENUM, false, "FreeRoamExperience"),
            (11, "show_navigation_line", BOOL, false, ""),
            (13, "starting_spawn_group_guid", FIXED64, false, ""),
            (14, "show_navigation_turns", BOOL, false, ""),
            (16, "traffic_quantity", ENUM, false, "FreeRoamTrafficQuantity"),
            (17, "enable_traffic_collisions", BOOL, false, ""),
            (18, "traffic_mode", ENUM, false, "FreeRoamTrafficMode"),
        ],
    ),
    ("GameModeWeatherData", &[(1, "type", ENUM, false, "GameModeSelectionWeatherType")]),
    ("FreeRoamSpawnsData", &[(1, "guid", 4, false, ""), (2, "name", 9, false, ""), (3, "poi_type", 9, false, ""), (4, "is_enabled", BOOL, false, ""), (5, "is_default", BOOL, false, "")]),
];

pub const ENUMS: [(&str, &[(&str, u64)]); 3] = [
    (
        "FreeRoamTrafficQuantity",
        &[("FreeRoamTrafficQuantity_Off", 0), ("FreeRoamTrafficQuantity_Low", 1), ("FreeRoamTrafficQuantity_Medium", 2), ("FreeRoamTrafficQuantity_High", 3)],
    ),
    ("FreeRoamTrafficMode", &[("FreeRoamTrafficMode_Standard", 0), ("FreeRoamTrafficMode_Realistic", 1)]),
    ("FreeRoamExperience", &[("FreeRoamExperience_Easy", 0), ("FreeRoamExperience_Realistic", 1)]),
];

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &[u8] = include_bytes!("../testdata/evo/free_roam.freeroamoptions");
    const SPAWNS: &[u8] = include_bytes!("../testdata/evo/freeroam_spawns.table");

    #[test]
    fn reads_the_real_file() {
        let o = current(REAL).unwrap();
        assert_eq!(o.time, Some((14, 29)));
        assert_eq!((o.weather, o.traffic, o.collisions, o.experience, o.traffic_mode), (1, 2, true, 0, 0));
        assert_eq!(o.spawn, None);
    }

    #[test]
    fn edits_and_puts_back() {
        let p = Pick { spawn: Some("5723758932773942744".into()), traffic: Some(0), traffic_mode: Some(1), collisions: Some(false), experience: Some(1), nav_line: Some(true), nav_turns: None };
        let b = edit(REAL, &p, Some((7, 5)), Some(5)).unwrap();
        assert!(matches(&b, &p, Some((7, 5)), Some(5)));
        let o = current(&b).unwrap();
        assert_eq!((o.spawn.as_deref(), o.traffic, o.traffic_mode, o.collisions, o.experience, o.nav_line), (Some("5723758932773942744"), 0, 1, false, 1, true));
        assert!(pb::exact(&b).is_some());
        // fields stay in number order, as protobuf writes them
        let nums: Vec<u32> = pb::parse(&b).unwrap().iter().map(|f| f.num).collect();
        assert!(nums.windows(2).all(|w| w[0] < w[1]), "{nums:?}");
        let back = Pick { spawn: Some(String::new()), traffic: Some(2), traffic_mode: Some(0), collisions: Some(true), experience: Some(0), nav_line: Some(false), nav_turns: None };
        assert_eq!(edit(&b, &back, Some((14, 29)), Some(1)).unwrap(), REAL);
        assert_eq!(edit(REAL, &Pick::default(), None, None).unwrap(), REAL, "nothing picked, nothing changed");
    }

    #[test]
    fn refuses_bad_values() {
        assert!(edit(REAL, &Pick { traffic: Some(4), ..Pick::default() }, None, None).is_err());
        assert!(edit(REAL, &Pick { spawn: Some("x".into()), ..Pick::default() }, None, None).is_err());
        assert!(edit(REAL, &Pick::default(), Some((24, 0)), None).is_err());
        assert!(edit(b"\x08\x80\x00", &Pick::default(), None, None).is_err(), "not byte-exact");
    }

    #[test]
    fn guard_round_trip_passes_on_the_real_file() {
        guard_check(Some(REAL)).unwrap();
        assert!(guard_check(None).is_ok());
    }

    #[test]
    fn spawn_groups_are_the_towns() {
        let s = spawns(SPAWNS);
        assert_eq!(s.len(), 13);
        // two are EVO's defaults (Adenau, Touristenfahrten): those first
        assert_eq!(s.iter().take(2).map(|x| (x.name.as_str(), x.default)).collect::<Vec<_>>(), [("Adenau", true), ("Touristenfahrten", true)]);
        assert!(!s[2].default);
        assert!(s.iter().any(|x| x.name == "Adenau" && x.guid == "5723758932773942744"));
        assert!(s.iter().all(|x| x.kind == "ParkingLot"));
        let a = s.iter().find(|x| x.name == "Adenau").unwrap();
        assert!((a.x - 1507.1).abs() < 0.1 && (a.z - 842.0).abs() < 0.1, "{a:?}");
        let p = places(SPAWNS);
        assert!(p.len() > 20 && p.iter().all(|x| x.kind != "ParkingLot" && !x.name.starts_with("Dev ")));
        assert!(p.iter().any(|x| x.name == "Kaiser Willhelm Turm" && x.kind == "Landmark"));
    }
}
