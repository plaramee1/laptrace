//! Assetto Corsa Competizione and AC EVO shared-memory layouts. Both decode into
//! the AC-shaped structs in ac.rs, so the live snapshot, the website and the lap
//! recorder treat all three games alike.
//!
//! **ACC** (`Local\acpmf_physics|graphics|static`): Kunos's ACC SharedFileOut.h,
//! v1.8/1.9 (`#pragma pack(4)`, wchar_t = 2 bytes). The physics page and the
//! static page share AC's offsets for every field used here. The graphics page
//! matches AC up to `normalizedCarPosition` @248, then diverges: @252 is
//! `activeCars`, not the player's coordinates. Offsets were computed from the
//! documented struct (ACCSharedMemoryDocumentationV1.8.12 and an independent
//! ctypes port, which agree). **From documentation, unverified live** (no ACC
//! on the game PC yet).
//!
//! **AC EVO** (`Local\acevo_pmf_physics|graphics|static`, *not* `acpmf_*`): the
//! physics page is the same 800-byte `SPageFilePhysics` as ACC. Graphics
//! (`SPageFileGraphicEvo`, 4900 B) and static (`SPageFileStaticEvo`, 208 B) are
//! new structs with 1-byte bools and `char[33]` ASCII strings, pack(4). Sources:
//! the Steam guide "Shared Memory Documentation" (id 3707421508, changelog
//! 2026-03-31), github.com/dSyncro/acevo-shared-memory (C header with
//! static_asserts) and github.com/albertowd/live-telemetry-evo (ctypes). Offsets
//! were computed from both and agree. **From documentation, unverified live**:
//! check each against /api/raw in a real EVO session (issue #3).

use crate::ac::{self, f32_at, i32_at, wstr_at};
use crate::cars::{Car, Cars};

/// ACC and EVO publish coordinates for up to 60 cars.
pub const MAX_CARS: usize = 60;

fn u8_at(b: &[u8], off: usize) -> Option<u8> {
    b.get(off).copied()
}

fn u64_at(b: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(off..off + 8)?.try_into().ok()?))
}

/// A fixed-size 8-bit string field (EVO), cut at the first NUL.
fn cstr_at(b: &[u8], off: usize, len: usize) -> Option<String> {
    let raw = b.get(off..off + len)?;
    let end = raw.iter().position(|&c| c == 0).unwrap_or(len);
    Some(String::from_utf8_lossy(&raw[..end]).trim().to_string())
}

fn xyz(b: &[u8], off: usize) -> Option<[f32; 3]> {
    Some([f32_at(b, off)?, f32_at(b, off + 4)?, f32_at(b, off + 8)?])
}

/// One car on the live map.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CarSpot {
    /// ACC `carID`; EVO the low half of the 128-bit driver id.
    pub id: u64,
    pub coords: [f32; 3],
    pub is_player: bool,
}

// ---------------------------------------------------------------- ACC

/// ACC graphics: the AC-shaped part plus every car's position.
#[derive(Clone, Debug, Default)]
pub struct AccGraphics {
    pub g: ac::Graphics,
    pub cars: Vec<CarSpot>,
}

pub mod acc_off {
    //! ACC SPageFileGraphic offsets past the AC-compatible head (from documentation, unverified).
    pub const ACTIVE_CARS: usize = 252;
    pub const CAR_COORDINATES: usize = 256; // float[60][3]
    pub const CAR_ID: usize = 976; // int[60]
    pub const PLAYER_CAR_ID: usize = 1216;
    /// ACC_FLAG_TYPE (2 = yellow), after `penaltyTime` @1220.
    pub const FLAG: usize = 1224;
    pub const IS_IN_PIT_LANE: usize = 1236;
    pub const IS_VALID_LAP: usize = 1408;
    pub const SIZE: usize = 1588;
}

/// ACC physics: the same struct and offsets as AC (plus `currentMaxRpm` @588).
pub fn acc_physics(b: &[u8]) -> Option<ac::Physics> {
    ac::physics(b)
}

pub mod phys_off {
    //! ACC/EVO SPageFilePhysics fields past AC's struct (ACC SharedFileOut.h v1.8+,
    //! the last four floats of the 800-byte page).
    //!
    //! Checked on a live EVO page (2026-11-29, issue #41): the neighbours sit
    //! where the header puts them (currentMaxRpm @588 = 8000, slipRatio @640 and
    //! slipAngle @656 small, tyreTemp @696 ≈ 65 °C, waterTemp @712 ≈ 82 °C,
    //! ignitionOn @772 = 1, isEngineRunning @780 = 1), and kerbVibration @784
    //! is non-zero only while on a kerb (9 kerb strikes in 164 s, peaks
    //! 0.10–0.30), so the page is ACC's layout to the end. ACC itself: from
    //! documentation, unverified live.
    pub const TC_IN_ACTION: usize = 672; // int
    pub const ABS_IN_ACTION: usize = 676; // int
    pub const KERB_VIBRATION: usize = 784;
    pub const SLIP_VIBRATIONS: usize = 788;
    pub const G_VIBRATIONS: usize = 792;
    pub const ABS_VIBRATIONS: usize = 796;
    pub const SIZE: usize = 800;
}

/// The game's own vibration channels (ACC/EVO physics). Not in AC's physics
/// page. Each is a signed waveform, not a level: on live EVO (Kyalami,
/// 2026-11-29) `kerb` swung ±0.30 on kerbs and was exactly 0 elsewhere, `slip`
/// reached ±0.72, `abs` jumped to ±1 in bursts (while absInAction stayed 0).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vibrations {
    pub kerb: f32,
    pub slip: f32,
    /// Read but not used by the shaker yet (±0.9 live, non-zero nearly always).
    pub g: f32,
    pub abs: f32,
}

/// The vibration channels of an ACC/EVO physics page (None if the page is shorter).
pub fn vibrations(b: &[u8]) -> Option<Vibrations> {
    use phys_off::*;
    if b.len() < SIZE {
        return None;
    }
    Some(Vibrations {
        kerb: f32_at(b, KERB_VIBRATION)?,
        slip: f32_at(b, SLIP_VIBRATIONS)?,
        g: f32_at(b, G_VIBRATIONS)?,
        abs: f32_at(b, ABS_VIBRATIONS)?,
    })
}

/// ACC static: same offsets as AC for car, track, player, sectors, max rpm/fuel,
/// trackSPlineLength @520 and trackConfiguration @524.
pub fn acc_statics(b: &[u8]) -> Option<ac::Static> {
    ac::statics(b)
}

pub fn acc_graphics(b: &[u8]) -> Option<AccGraphics> {
    use acc_off::*;
    if b.len() < SIZE {
        return None;
    }
    let active = (i32_at(b, ACTIVE_CARS)?.max(0) as usize).min(MAX_CARS);
    let player_id = i32_at(b, PLAYER_CAR_ID)?;
    let mut cars = Vec::with_capacity(active);
    for i in 0..active {
        let id = i32_at(b, CAR_ID + i * 4)?;
        cars.push(CarSpot { id: id as u64, coords: xyz(b, CAR_COORDINATES + i * 12)?, is_player: id == player_id });
    }
    let player = cars.iter().find(|c| c.is_player).map(|c| c.coords).unwrap_or_default();
    let g = ac::Graphics {
        packet_id: i32_at(b, 0)?,
        status: i32_at(b, 4)?,
        session: i32_at(b, 8)?,
        current_time: wstr_at(b, 12, 15)?,
        last_time: wstr_at(b, 42, 15)?,
        best_time: wstr_at(b, 72, 15)?,
        completed_laps: i32_at(b, 132)?,
        position: i32_at(b, 136)?,
        current_ms: i32_at(b, 140)?,
        last_ms: i32_at(b, 144)?,
        best_ms: i32_at(b, 148)?,
        session_time_left_ms: f32_at(b, 152)?,
        distance_traveled: f32_at(b, 156)?,
        is_in_pit: (i32_at(b, 160)? != 0 || i32_at(b, IS_IN_PIT_LANE)? != 0) as i32,
        sector_index: i32_at(b, 164)?,
        last_sector_ms: i32_at(b, 168)?,
        number_of_laps: i32_at(b, 172)?,
        tyre_compound: wstr_at(b, 176, 33)?,
        norm_pos: f32_at(b, 248)?,
        coords: player,
        lap_valid: Some(i32_at(b, IS_VALID_LAP)? != 0),
        yellow: i32_at(b, FLAG)? == 2,
        no_sectors: false,
    };
    Some(AccGraphics { g, cars })
}

/// ACC_SESSION_TYPE (0 practice, 1 qualify, 2 race, 3 hotlap...) → the CSP codes
/// the cars page and the website use (1 practice, 2 qualify, 3 race, 4 hotlap).
pub fn acc_session_to_csp(s: i32) -> i32 {
    match s {
        0 => 1,
        1 => 2,
        2 => 3,
        3 | 8 => 4,
        _ => 0,
    }
}

// ---------------------------------------------------------------- EVO

pub mod evo_off {
    //! SPageFileGraphicEvo / SPageFileStaticEvo offsets, pack(4) (from documentation, unverified).
    pub const STATUS: usize = 4;
    pub const PLAYER_CAR_ID: usize = 24; // u64 a, u64 b
    pub const CURRENT_LAP_TIME_MS: usize = 188;
    pub const TYRE_LF: usize = 220; // SMEvoTyreState[4], 256 B each
    pub const TYRE_COMPOUND_FRONT: usize = 36; // within SMEvoTyreState, char[33]
    pub const NPOS: usize = 1244;
    pub const TOTAL_LAP_COUNT: usize = 2384;
    pub const CURRENT_POS: usize = 2388;
    pub const LAST_LAPTIME_MS: usize = 2396;
    pub const BEST_LAPTIME_MS: usize = 2400;
    /// ACEVO_FLAG_TYPE shown to this driver, then to everyone (5 = yellow).
    pub const FLAG: usize = 2404;
    pub const GLOBAL_FLAG: usize = 2408;
    pub const YELLOW_FLAG: i32 = 5;
    pub const SESSION_STATE: usize = 2476; // SMEvoSessionState, 256 B
    pub const SS_TIME_LEFT_MS: usize = 48;
    pub const SS_TOTAL_LAP: usize = 68;
    pub const SS_CURRENT_LAP: usize = 72;
    pub const TIMING_STATE: usize = 2732; // SMEvoTimingState, 256 B
    pub const TS_CURRENT_LAPTIME: usize = 0; // char[15]
    pub const TS_LAST_LAPTIME: usize = 36;
    pub const TS_BEST_LAPTIME: usize = 72;
    pub const DRIVER_NAME: usize = 3020; // char[33]
    pub const DRIVER_SURNAME: usize = 3053;
    pub const CAR_MODEL: usize = 3086;
    pub const IS_IN_PIT_BOX: usize = 3119;
    pub const IS_IN_PIT_LANE: usize = 3120;
    pub const IS_VALID_LAP: usize = 3121;
    pub const CAR_COORDINATES: usize = 3124; // float[60][3]
    pub const ACTIVE_CARS: usize = 3852; // u8
    pub const MAX_FUEL: usize = 3928;
    pub const CAR_IDS: usize = 3940; // u64[60][2]
    pub const SIZE: usize = 4900;

    pub const ST_SM_VERSION: usize = 0; // char[15]
    pub const ST_GAME_VERSION: usize = 15; // char[15]
    pub const ST_SESSION: usize = 32;
    pub const ST_TRACK: usize = 136; // char[33]
    pub const ST_TRACK_CONFIG: usize = 169; // char[33]
    pub const ST_TRACK_LENGTH_M: usize = 204;
    pub const ST_SIZE: usize = 208;
}

/// EVO graphics: the AC-shaped part (laps counted by `EvoLaps`, not the game)
/// plus what AC keeps on its static page.
#[derive(Clone, Debug, Default)]
pub struct EvoGraphics {
    pub g: ac::Graphics,
    pub cars: Vec<CarSpot>,
    pub car_model: String,
    pub driver: String,
    pub max_fuel: f32,
    /// Raw `total_lap_count` and session `current_lap`, kept for checking against
    /// the game: their meaning is not documented well enough to count laps by.
    pub total_lap_count: i32,
    pub session_current_lap: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EvoStatic {
    pub sm_version: String,
    pub game_version: String,
    /// ACEVO_SESSION_TYPE: -1 unknown, 0 time attack, 1 race, 2 hot stint, 3 cruise.
    pub session: i32,
    pub track: String,
    pub track_config: String,
    pub track_length_m: f32,
}

pub fn evo_statics(b: &[u8]) -> Option<EvoStatic> {
    use evo_off::*;
    if b.len() < ST_SIZE {
        return None;
    }
    Some(EvoStatic {
        sm_version: cstr_at(b, ST_SM_VERSION, 15)?,
        game_version: cstr_at(b, ST_GAME_VERSION, 15)?,
        session: i32_at(b, ST_SESSION)?,
        track: cstr_at(b, ST_TRACK, 33)?,
        track_config: cstr_at(b, ST_TRACK_CONFIG, 33)?,
        track_length_m: f32_at(b, ST_TRACK_LENGTH_M)?,
    })
}

/// EVO physics: ACC's struct (AC's offsets for everything used here).
pub fn evo_physics(b: &[u8]) -> Option<ac::Physics> {
    ac::physics(b)
}

pub fn evo_graphics(b: &[u8]) -> Option<EvoGraphics> {
    use evo_off::*;
    if b.len() < SIZE {
        return None;
    }
    let player = [u64_at(b, PLAYER_CAR_ID)?, u64_at(b, PLAYER_CAR_ID + 8)?];
    let active = (u8_at(b, ACTIVE_CARS)? as usize).min(MAX_CARS);
    let mut cars = Vec::with_capacity(active);
    for i in 0..active {
        let id = [u64_at(b, CAR_IDS + i * 16)?, u64_at(b, CAR_IDS + i * 16 + 8)?];
        // car_ids arrived with the 2026-04 layout; an all-zero id is an empty slot.
        cars.push(CarSpot { id: id[0], coords: xyz(b, CAR_COORDINATES + i * 12)?, is_player: id == player && id != [0, 0] });
    }
    // Without ids (older builds), assume slot 0 is the player, as in ACC's single-car case.
    if !cars.iter().any(|c| c.is_player) {
        if let Some(c) = cars.first_mut() {
            c.is_player = true;
        }
    }
    let me = cars.iter().find(|c| c.is_player).map(|c| c.coords).unwrap_or_default();
    let in_pit = u8_at(b, IS_IN_PIT_BOX)? != 0 || u8_at(b, IS_IN_PIT_LANE)? != 0;
    let name = cstr_at(b, DRIVER_NAME, 33)?;
    let surname = cstr_at(b, DRIVER_SURNAME, 33)?;
    let g = ac::Graphics {
        packet_id: i32_at(b, 0)?,
        status: i32_at(b, STATUS)?,
        session: 0, // filled from the static page by `merge`
        current_time: cstr_at(b, TIMING_STATE + TS_CURRENT_LAPTIME, 15)?,
        last_time: cstr_at(b, TIMING_STATE + TS_LAST_LAPTIME, 15)?,
        best_time: cstr_at(b, TIMING_STATE + TS_BEST_LAPTIME, 15)?,
        completed_laps: 0, // counted by EvoLaps
        position: i32_at(b, CURRENT_POS)?,
        current_ms: i32_at(b, CURRENT_LAP_TIME_MS)?,
        last_ms: i32_at(b, LAST_LAPTIME_MS)?.max(0),
        best_ms: i32_at(b, BEST_LAPTIME_MS)?.max(0),
        distance_traveled: 0.0,
        is_in_pit: in_pit as i32,
        sector_index: 0,
        last_sector_ms: 0,
        tyre_compound: cstr_at(b, TYRE_LF + TYRE_COMPOUND_FRONT, 33)?,
        norm_pos: f32_at(b, NPOS)?,
        coords: me,
        session_time_left_ms: i32_at(b, SESSION_STATE + SS_TIME_LEFT_MS)? as f32,
        number_of_laps: i32_at(b, SESSION_STATE + SS_TOTAL_LAP)?,
        lap_valid: Some(u8_at(b, IS_VALID_LAP)? != 0),
        no_sectors: true,
        yellow: i32_at(b, FLAG)? == YELLOW_FLAG || i32_at(b, GLOBAL_FLAG)? == YELLOW_FLAG,
    };
    Some(EvoGraphics {
        g,
        cars,
        car_model: cstr_at(b, CAR_MODEL, 33)?,
        driver: format!("{name} {surname}").trim().to_string(),
        max_fuel: f32_at(b, MAX_FUEL)?,
        total_lap_count: i32_at(b, TOTAL_LAP_COUNT)?,
        session_current_lap: i32_at(b, SESSION_STATE + SS_CURRENT_LAP)?,
    })
}

/// EVO's static page has no car, driver or rpm limit; take them from graphics/physics.
pub fn evo_merge_static(st: &EvoStatic, g: &EvoGraphics, max_rpm: i32) -> ac::Static {
    ac::Static {
        sm_version: st.sm_version.clone(),
        ac_version: st.game_version.clone(),
        car: g.car_model.clone(),
        track: st.track.clone(),
        player: g.driver.clone(),
        sector_count: 0,
        max_rpm,
        max_fuel: g.max_fuel,
        track_length_m: st.track_length_m,
        track_config: st.track_config.clone(),
    }
}

/// ACEVO_SESSION_TYPE → CSP codes (race = 3). Time attack counts as hotlap, hot
/// stint and cruise as practice.
pub fn evo_session_to_csp(s: i32) -> i32 {
    match s {
        0 => 4,
        1 => 3,
        2 | 3 => 1,
        _ => 0,
    }
}

/// Counts EVO's completed laps from what the timing does at the line, since the
/// documented `total_lap_count` may be the session's lap total rather than the
/// player's. A lap is counted when, near the line, the last-lap time changes or
/// the lap timer goes back to zero (then `last_ms` is the time just before the
/// reset if the game has not published a new last lap ~0.5 s later).
#[derive(Default)]
pub struct EvoLaps {
    count: i32,
    prev_t: Option<i32>,
    prev_last: Option<i32>,
    /// Frames since the timer went back near the line, and its value just before.
    armed: Option<(u32, i32)>,
    /// Counted from the timer alone: report this lap time until the game publishes one.
    own_last: Option<i32>,
    /// Counted from a last-lap change before the timer reset: that reset is not another lap.
    counted_before_reset: bool,
    /// The session the count belongs to: a new session starts again from zero.
    session: Option<i32>,
}

/// ~0.5 s of graphics frames at EVO's HUD rate (~120 Hz).
const EVO_ARM_FRAMES: u32 = 60;

fn near_line(pos: f32) -> bool {
    !(0.05..=0.95).contains(&pos)
}

impl EvoLaps {
    /// Fill `completed_laps` (and `last_ms` when the game lags) in place.
    pub fn apply(&mut self, g: &mut ac::Graphics) {
        if self.session.is_some_and(|s| s != g.session) {
            // Practice laps are not race laps: the engineer's laps-to-go reads this.
            *self = EvoLaps::default();
        }
        self.session = Some(g.session);
        if g.status != 2 && g.status != 3 {
            *self = EvoLaps { count: self.count, session: self.session, ..Default::default() };
            g.completed_laps = self.count;
            return;
        }
        let game_last = g.last_ms;
        let last_changed = self.prev_last.is_some_and(|p| p != game_last) && game_last > 0;
        let timer_back = self.prev_t.is_some_and(|p| g.current_ms + 500 < p);
        let at_line = near_line(g.norm_pos);
        if !at_line {
            self.counted_before_reset = false;
        }
        if last_changed && self.own_last.is_some() {
            // The game caught up with a lap already counted from the timer.
            self.own_last = None;
        } else if last_changed && (self.armed.is_some() || at_line) {
            self.count += 1;
            self.counted_before_reset = self.armed.is_none() && !timer_back;
            self.armed = None;
        } else if timer_back && at_line && !std::mem::take(&mut self.counted_before_reset) {
            self.armed = Some((0, self.prev_t.unwrap_or(0)));
        } else if let Some((frames, before)) = self.armed.as_mut() {
            *frames += 1;
            if *frames > EVO_ARM_FRAMES {
                self.count += 1;
                self.own_last = Some(*before);
                self.armed = None;
            }
        }
        self.prev_t = Some(g.current_ms);
        self.prev_last = Some(game_last);
        if let Some(own) = self.own_last {
            g.last_ms = own;
        }
        g.completed_laps = self.count;
    }
}

// ---------------------------------------------------------------- live map

/// Every car ACC/EVO publish, as the cars list the dashboard's map and timing
/// table read. Only positions are known for other cars; the player's row carries
/// its lap times.
pub fn cars_list(spots: &[CarSpot], g: &ac::Graphics, player_name: &str, session_type: i32, track_length_m: f32) -> Cars {
    let mut player = -1;
    let cars = spots
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut c = Car { index: i, name: format!("Car {}", s.id), x: s.coords[0], y: s.coords[1], z: s.coords[2], ..Default::default() };
            if s.is_player {
                player = i as i32;
                c.name = if player_name.is_empty() { "You".to_string() } else { player_name.to_string() };
                c.spline = g.norm_pos;
                c.lap_time_ms = g.current_ms;
                c.last_lap_ms = g.last_ms;
                c.best_lap_ms = g.best_ms;
                c.lap_count = g.completed_laps;
                c.race_position = g.position;
                c.in_pitlane = g.is_in_pit != 0;
            }
            c
        })
        .collect();
    Cars {
        focused: player,
        player,
        track_length_m,
        session_type,
        session_time_left_ms: g.session_time_left_ms,
        cars,
        overall_best_ms: 0,
        overall_best_splits: [0; 3],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_f32(b: &mut [u8], off: usize, v: f32) {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_i32(b: &mut [u8], off: usize, v: i32) {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_u64(b: &mut [u8], off: usize, v: u64) {
        b[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }
    fn put_wstr(b: &mut [u8], off: usize, s: &str) {
        for (i, u) in s.encode_utf16().enumerate() {
            b[off + i * 2..off + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
    }
    fn put_cstr(b: &mut [u8], off: usize, s: &str) {
        b[off..off + s.len()].copy_from_slice(s.as_bytes());
    }

    #[test]
    fn acc_graphics_reads_cars_and_player_coords() {
        let mut g = vec![0u8; 2048];
        put_i32(&mut g, 4, 2);
        put_i32(&mut g, 8, 2); // race
        put_wstr(&mut g, 42, "1:47.802");
        put_i32(&mut g, 132, 5);
        put_i32(&mut g, 136, 3);
        put_i32(&mut g, 140, 12_345);
        put_i32(&mut g, 144, 107_802);
        put_i32(&mut g, 164, 1);
        put_f32(&mut g, 248, 0.25);
        put_i32(&mut g, acc_off::ACTIVE_CARS, 3);
        for i in 0..3 {
            put_f32(&mut g, acc_off::CAR_COORDINATES + i * 12, 100.0 * i as f32);
            put_f32(&mut g, acc_off::CAR_COORDINATES + i * 12 + 8, -50.0 * i as f32);
            put_i32(&mut g, acc_off::CAR_ID + i * 4, 1000 + i as i32);
        }
        put_i32(&mut g, acc_off::PLAYER_CAR_ID, 1001);
        put_i32(&mut g, acc_off::IS_VALID_LAP, 0);
        let a = acc_graphics(&g).unwrap();
        assert_eq!((a.g.status, a.g.completed_laps, a.g.position, a.g.current_ms, a.g.last_ms), (2, 5, 3, 12_345, 107_802));
        assert_eq!(a.g.last_time, "1:47.802");
        assert_eq!((a.g.sector_index, a.g.norm_pos), (1, 0.25));
        assert_eq!(a.g.coords, [100.0, 0.0, -50.0], "player's coords come from its carCoordinates slot");
        assert_eq!(a.g.lap_valid, Some(false));
        assert!(!a.g.yellow);
        put_i32(&mut g, acc_off::FLAG, 2);
        assert!(acc_graphics(&g).unwrap().g.yellow, "ACC_YELLOW_FLAG @1224");
        assert_eq!(a.cars.len(), 3);
        assert!(a.cars[1].is_player && !a.cars[0].is_player);
        assert_eq!(acc_session_to_csp(a.g.session), 3);
        // A page shorter than the documented struct is not ACC's.
        assert!(acc_graphics(&g[..1000]).is_none());
    }

    #[test]
    fn acc_physics_and_static_share_ac_offsets() {
        let mut p = vec![0u8; 800];
        put_i32(&mut p, 16, 5);
        put_i32(&mut p, 20, 7600);
        put_f32(&mut p, 28, 212.0);
        put_i32(&mut p, 588, 8250);
        let ph = acc_physics(&p).unwrap();
        assert_eq!((ac::gear_label(ph.gear_raw), ph.rpm, ph.speed_kmh, ph.current_max_rpm), ("4".to_string(), 7600, 212.0, 8250));

        put_f32(&mut p, phys_off::KERB_VIBRATION, 0.42);
        put_f32(&mut p, phys_off::SLIP_VIBRATIONS, 0.1);
        put_f32(&mut p, phys_off::G_VIBRATIONS, -0.148);
        put_f32(&mut p, phys_off::ABS_VIBRATIONS, 0.3);
        assert_eq!(vibrations(&p), Some(Vibrations { kerb: 0.42, slip: 0.1, g: -0.148, abs: 0.3 }));
        assert_eq!(vibrations(&p[..799]), None, "a page shorter than ACC's has no vibration channels");

        let mut s = vec![0u8; 820];
        put_wstr(&mut s, 68, "porsche_992_gt3_r");
        put_wstr(&mut s, 134, "monza");
        put_i32(&mut s, 412, 9250);
        put_f32(&mut s, 520, 5793.0);
        let st = acc_statics(&s).unwrap();
        assert_eq!((st.car.as_str(), st.track.as_str(), st.max_rpm, st.track_length_m), ("porsche_992_gt3_r", "monza", 9250, 5793.0));
    }

    fn evo_page() -> Vec<u8> {
        use evo_off::*;
        let mut g = vec![0u8; 8192];
        put_i32(&mut g, STATUS, 2);
        put_u64(&mut g, PLAYER_CAR_ID, 77);
        put_u64(&mut g, PLAYER_CAR_ID + 8, 1);
        put_i32(&mut g, CURRENT_LAP_TIME_MS, 42_000);
        put_cstr(&mut g, TYRE_LF + TYRE_COMPOUND_FRONT, "Soft");
        put_f32(&mut g, NPOS, 0.4);
        put_i32(&mut g, TOTAL_LAP_COUNT, 9);
        put_i32(&mut g, CURRENT_POS, 2);
        put_i32(&mut g, LAST_LAPTIME_MS, -1);
        put_i32(&mut g, SESSION_STATE + SS_TIME_LEFT_MS, 600_000);
        put_cstr(&mut g, TIMING_STATE + TS_CURRENT_LAPTIME, "0:42.000");
        put_cstr(&mut g, DRIVER_NAME, "Charlie");
        put_cstr(&mut g, DRIVER_SURNAME, "L");
        put_cstr(&mut g, CAR_MODEL, "porsche_911_gt3_rs");
        g[IS_IN_PIT_LANE] = 0;
        g[IS_VALID_LAP] = 1;
        g[ACTIVE_CARS] = 2;
        for i in 0..2 {
            put_f32(&mut g, CAR_COORDINATES + i * 12, 10.0 + i as f32);
            put_f32(&mut g, CAR_COORDINATES + i * 12 + 8, 20.0 + i as f32);
        }
        put_u64(&mut g, CAR_IDS, 5);
        put_u64(&mut g, CAR_IDS + 16, 77);
        put_u64(&mut g, CAR_IDS + 24, 1);
        put_f32(&mut g, MAX_FUEL, 64.0);
        g
    }

    #[test]
    fn evo_graphics_and_static() {
        let e = evo_graphics(&evo_page()).unwrap();
        assert_eq!((e.g.status, e.g.current_ms, e.g.last_ms, e.g.position), (2, 42_000, 0, 2));
        assert_eq!(e.g.current_time, "0:42.000");
        assert_eq!(e.g.tyre_compound, "Soft");
        assert_eq!(e.g.norm_pos, 0.4);
        assert_eq!(e.g.lap_valid, Some(true));
        assert!(e.g.no_sectors);
        assert!(!e.g.yellow);
        let mut page = evo_page();
        put_i32(&mut page, evo_off::GLOBAL_FLAG, evo_off::YELLOW_FLAG);
        assert!(evo_graphics(&page).unwrap().g.yellow, "full-course yellow");
        put_i32(&mut page, evo_off::GLOBAL_FLAG, 2);
        put_i32(&mut page, evo_off::FLAG, evo_off::YELLOW_FLAG);
        assert!(evo_graphics(&page).unwrap().g.yellow, "local yellow");
        assert_eq!(e.g.session_time_left_ms, 600_000.0);
        assert_eq!((e.car_model.as_str(), e.driver.as_str(), e.max_fuel, e.total_lap_count), ("porsche_911_gt3_rs", "Charlie L", 64.0, 9));
        assert_eq!(e.cars.len(), 2);
        assert!(e.cars[1].is_player, "player found by its 128-bit id");
        assert_eq!(e.g.coords, [11.0, 0.0, 21.0]);

        let mut s = vec![0u8; 2048];
        put_cstr(&mut s, evo_off::ST_SM_VERSION, "1.1");
        put_i32(&mut s, evo_off::ST_SESSION, 1);
        put_cstr(&mut s, evo_off::ST_TRACK, "laguna_seca");
        put_f32(&mut s, evo_off::ST_TRACK_LENGTH_M, 3602.0);
        let st = evo_statics(&s).unwrap();
        assert_eq!((st.sm_version.as_str(), st.track.as_str(), st.track_config.as_str(), st.track_length_m), ("1.1", "laguna_seca", "", 3602.0));
        let merged = evo_merge_static(&st, &e, 8800);
        assert_eq!((merged.car.as_str(), merged.player.as_str(), merged.max_rpm, merged.track.as_str()), ("porsche_911_gt3_rs", "Charlie L", 8800, "laguna_seca"));
        assert_eq!(evo_session_to_csp(st.session), 3);

        let cars = cars_list(&e.cars, &e.g, &merged.player, 3, 3602.0);
        assert_eq!((cars.player, cars.cars[1].name.as_str(), cars.cars[0].name.as_str()), (1, "Charlie L", "Car 5"));
        assert_eq!(cars.cars[1].race_position, 2);
    }

    fn evo_frame(t: i32, pos: f32, last: i32) -> ac::Graphics {
        ac::Graphics { status: 2, current_ms: t, norm_pos: pos, last_ms: last, ..Default::default() }
    }

    #[test]
    fn evo_laps_restart_with_a_new_session() {
        let mut laps = EvoLaps { count: 4, session: Some(0), ..Default::default() };
        let mut g = ac::Graphics { status: 2, session: 0, norm_pos: 0.5, ..Default::default() };
        laps.apply(&mut g);
        assert_eq!(g.completed_laps, 4);
        g.session = 2;
        laps.apply(&mut g);
        assert_eq!(g.completed_laps, 0);
    }

    #[test]
    fn evo_laps_count_on_last_lap_change() {
        let mut laps = EvoLaps::default();
        let mut g = evo_frame(0, 0.6, 0);
        for i in 0..100 {
            g = evo_frame(i * 400, 0.6 + 0.4 * i as f32 / 100.0, 0);
            laps.apply(&mut g);
        }
        assert_eq!(g.completed_laps, 0);
        // Timer resets at the line, the game publishes the lap two frames later.
        let mut g = evo_frame(8, 0.999, 0);
        laps.apply(&mut g);
        assert_eq!(g.completed_laps, 0);
        let mut g = evo_frame(16, 0.001, 0);
        laps.apply(&mut g);
        let mut g = evo_frame(24, 0.002, 39_620);
        laps.apply(&mut g);
        assert_eq!((g.completed_laps, g.last_ms), (1, 39_620));
        // Stays counted on the following frames.
        let mut g = evo_frame(32, 0.003, 39_620);
        laps.apply(&mut g);
        assert_eq!(g.completed_laps, 1);
        // A last-lap change far from the line (session join) is not a lap.
        let mut g = evo_frame(30_000, 0.5, 41_000);
        laps.apply(&mut g);
        assert_eq!(g.completed_laps, 1);
    }

    #[test]
    fn evo_last_lap_before_timer_reset_counts_once() {
        let mut laps = EvoLaps::default();
        for i in 0..100 {
            let mut g = evo_frame(i * 400, 0.5 + 0.49 * i as f32 / 100.0, 0);
            laps.apply(&mut g);
        }
        let mut g = evo_frame(40_010, 0.999, 40_010);
        laps.apply(&mut g);
        assert_eq!(g.completed_laps, 1);
        for k in 0..(EVO_ARM_FRAMES + 10) as i32 {
            let mut g = evo_frame(8 + k * 8, 0.001 + k as f32 * 0.0001, 40_010);
            laps.apply(&mut g);
            assert_eq!(g.completed_laps, 1, "the timer reset after the published lap is the same lap");
        }
    }

    #[test]
    fn evo_laps_count_when_game_never_publishes() {
        let mut laps = EvoLaps::default();
        for i in 0..100 {
            let mut g = evo_frame(i * 900, i as f32 / 100.0, 0);
            laps.apply(&mut g);
        }
        let mut last = ac::Graphics::default();
        for k in 0..(EVO_ARM_FRAMES + 3) as i32 {
            let mut g = evo_frame(8 + k * 8, 0.001, 0);
            laps.apply(&mut g);
            last = g;
        }
        assert_eq!(last.completed_laps, 1);
        assert_eq!(last.last_ms, 89_100, "the timer's value before it reset");
        // The game publishing it late does not count it twice.
        let mut g = evo_frame(2_000, 0.02, 89_104);
        laps.apply(&mut g);
        assert_eq!((g.completed_laps, g.last_ms), (1, 89_104));
    }

    #[test]
    fn evo_reset_to_pits_mid_lap_is_not_a_lap() {
        let mut laps = EvoLaps::default();
        for i in 0..50 {
            let mut g = evo_frame(i * 500, 0.3 + i as f32 / 200.0, 0);
            laps.apply(&mut g);
        }
        for k in 0..100 {
            let mut g = evo_frame(k * 8, 0.5, 0);
            laps.apply(&mut g);
            assert_eq!(g.completed_laps, 0);
        }
    }
}
