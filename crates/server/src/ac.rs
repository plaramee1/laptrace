//! Assetto Corsa (original) shared-memory layouts. ACC and AC EVO share the
//! physics page (see acc.rs), so `physics` decodes all three games. Layouts from Kunos's SharedFileOut.h
//! (`#pragma pack(4)`, wchar_t = 2 bytes under Windows). Offsets are checked
//! against a live session before a field is trusted (issue #1).

use serde::Serialize;

pub(crate) fn f32_at(b: &[u8], off: usize) -> Option<f32> {
    Some(f32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

pub(crate) fn i32_at(b: &[u8], off: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

/// A fixed-size UTF-16 string field, cut at the first NUL.
pub(crate) fn wstr_at(b: &[u8], off: usize, chars: usize) -> Option<String> {
    let raw = b.get(off..off + chars * 2)?;
    let units: Vec<u16> = raw
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Physics {
    pub packet_id: i32,
    pub gas: f32,
    pub brake: f32,
    pub fuel: f32,
    /// AC encodes 0 = reverse, 1 = neutral, 2 = first gear.
    pub gear_raw: i32,
    pub rpm: i32,
    pub steer: f32,
    pub speed_kmh: f32,
    pub velocity: [f32; 3],
    pub acc_g: [f32; 3],
    pub tyres_out: i32,
    pub pit_limiter: i32,
    /// FL, FR, RL, RR: hot pressure (psi) and core temperature (°C).
    pub tyre_psi: [f32; 4],
    pub tyre_core_c: [f32; 4],
    /// FL, FR, RL, RR tyre wear (AC: ~100 = new) and brake disc temperature (°C).
    pub tyre_wear: [f32; 4],
    pub brake_temp_c: [f32; 4],
    /// Tyre surface temperatures inner / middle / outer (°C), FL, FR, RL, RR.
    pub tyre_temp_i: [f32; 4],
    pub tyre_temp_m: [f32; 4],
    pub tyre_temp_o: [f32; 4],
    /// Collision damage per zone: front, rear, left, right, centre.
    pub car_damage: [f32; 5],
    /// AC's clutch: 1 = engaged (pedal up), 0 = pedal fully pressed. Checked live:
    /// it follows brakeTemp[4] @348 and precedes tyreTempI[4] @368.
    pub clutch: f32,
    /// ACC/EVO only (`currentMaxRpm` @588, after AC's struct ends, so 0 in AC).
    /// From documentation, unverified live.
    pub current_max_rpm: i32,
    /// FL, FR, RL, RR: `wheelSlip` @56 (scale undocumented) and
    /// `wheelAngularSpeed` @104 (rad/s). Same offsets in ACC/EVO. Lock-ups (#52).
    pub wheel_slip: [f32; 4],
    pub wheel_omega: [f32; 4],
    /// `localAngularVel[3]` @296 (rad/s, car frame; [1] is yaw). After
    /// roadTemp @292 in AC's struct, same offset in ACC/EVO (#68). The sign
    /// convention is not verified live; handling.rs learns it.
    pub angular_vel: [f32; 3],
    /// `finalFF` @308: the force sent to the wheel, ±1 = full (#309, ffbhealth.rs).
    pub final_ff: f32,
}

pub fn physics(b: &[u8]) -> Option<Physics> {
    let v3 = |off: usize| -> Option<[f32; 3]> { Some([f32_at(b, off)?, f32_at(b, off + 4)?, f32_at(b, off + 8)?]) };
    let v4 = |off: usize| -> Option<[f32; 4]> { Some([f32_at(b, off)?, f32_at(b, off + 4)?, f32_at(b, off + 8)?, f32_at(b, off + 12)?]) };
    Some(Physics {
        packet_id: i32_at(b, 0)?,
        gas: f32_at(b, 4)?,
        brake: f32_at(b, 8)?,
        fuel: f32_at(b, 12)?,
        gear_raw: i32_at(b, 16)?,
        rpm: i32_at(b, 20)?,
        steer: f32_at(b, 24)?,
        speed_kmh: f32_at(b, 28)?,
        velocity: v3(32)?,
        acc_g: v3(44)?,
        tyres_out: i32_at(b, 244)?,
        pit_limiter: i32_at(b, 248)?,
        tyre_psi: v4(88)?,
        tyre_core_c: v4(152)?,
        clutch: f32_at(b, 364)?,
        tyre_wear: v4(120)?,
        brake_temp_c: v4(348)?,
        tyre_temp_i: v4(368)?,
        tyre_temp_m: v4(384)?,
        tyre_temp_o: v4(400)?,
        car_damage: [f32_at(b, 224)?, f32_at(b, 228)?, f32_at(b, 232)?, f32_at(b, 236)?, f32_at(b, 240)?],
        current_max_rpm: i32_at(b, 588).unwrap_or(0),
        wheel_slip: v4(56)?,
        wheel_omega: v4(104)?,
        angular_vel: v3(296)?,
        final_ff: f32_at(b, crate::ffbhealth::FINAL_FF).unwrap_or(0.0),
    })
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Graphics {
    pub packet_id: i32,
    /// 0 off, 1 replay, 2 live, 3 pause.
    pub status: i32,
    pub session: i32,
    pub current_time: String,
    pub last_time: String,
    pub best_time: String,
    pub completed_laps: i32,
    pub position: i32,
    pub current_ms: i32,
    pub last_ms: i32,
    pub best_ms: i32,
    pub distance_traveled: f32,
    pub is_in_pit: i32,
    pub sector_index: i32,
    pub last_sector_ms: i32,
    pub tyre_compound: String,
    pub norm_pos: f32,
    pub coords: [f32; 3],
    /// Session time left (ms) and laps in the session (0 = timed).
    pub session_time_left_ms: f32,
    pub number_of_laps: i32,
    /// The game's own verdict on the lap in progress (ACC `isValidLap`, EVO
    /// `is_valid_lap`); AC publishes none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lap_valid: Option<bool>,
    /// True when the game has no sector index (EVO): laps get no sector splits.
    #[serde(skip)]
    pub no_sectors: bool,
    /// A yellow flag is shown to the player (AC/ACC `flag`, EVO `flag` or
    /// `global_flag`). From documentation, unverified live (issue #56).
    pub yellow: bool,
}

/// AC SPageFileGraphic `flag` (AC_FLAG_TYPE: 0 none, 1 blue, 2 yellow, 3 black,
/// 4 white, 5 chequered, 6 penalty): after `penaltyTime` @264.
pub const FLAG: usize = 268;
pub const YELLOW_FLAG: i32 = 2;

pub fn graphics(b: &[u8]) -> Option<Graphics> {
    Some(Graphics {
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
        distance_traveled: f32_at(b, 156)?,
        is_in_pit: i32_at(b, 160)?,
        sector_index: i32_at(b, 164)?,
        last_sector_ms: i32_at(b, 168)?,
        tyre_compound: wstr_at(b, 176, 33)?,
        norm_pos: f32_at(b, 248)?,
        coords: [f32_at(b, 252)?, f32_at(b, 256)?, f32_at(b, 260)?],
        session_time_left_ms: f32_at(b, 152)?,
        number_of_laps: i32_at(b, 172)?,
        lap_valid: None,
        no_sectors: false,
        yellow: i32_at(b, FLAG) == Some(YELLOW_FLAG),
    })
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Static {
    pub sm_version: String,
    pub ac_version: String,
    pub car: String,
    pub track: String,
    pub player: String,
    pub sector_count: i32,
    pub max_rpm: i32,
    pub max_fuel: f32,
    /// Track spline length in metres (0 when the game does not say).
    pub track_length_m: f32,
    pub track_config: String,
}

pub fn statics(b: &[u8]) -> Option<Static> {
    Some(Static {
        sm_version: wstr_at(b, 0, 15)?,
        ac_version: wstr_at(b, 30, 15)?,
        car: wstr_at(b, 68, 33)?,
        track: wstr_at(b, 134, 33)?,
        player: wstr_at(b, 200, 33)?,
        sector_count: i32_at(b, 400)?,
        max_rpm: i32_at(b, 412)?,
        max_fuel: f32_at(b, 416)?,
        track_length_m: f32_at(b, 520)?,
        track_config: wstr_at(b, 524, 33)?,
    })
}

/// "R", "N", "1".."n" from AC's gear encoding.
pub fn gear_label(raw: i32) -> String {
    match raw {
        0 => "R".into(),
        1 => "N".into(),
        g => (g - 1).to_string(),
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
    fn put_wstr(b: &mut [u8], off: usize, s: &str) {
        for (i, u) in s.encode_utf16().enumerate() {
            b[off + i * 2..off + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
    }

    #[test]
    fn decodes_known_offsets() {
        let mut p = vec![0u8; 1024];
        put_i32(&mut p, 16, 4);
        put_i32(&mut p, 20, 7200);
        put_f32(&mut p, 28, 187.5);
        let ph = physics(&p).unwrap();
        assert_eq!((ph.rpm, ph.speed_kmh, gear_label(ph.gear_raw)), (7200, 187.5, "3".to_string()));

        let mut g = vec![0u8; 1024];
        put_i32(&mut g, 4, 2);
        put_wstr(&mut g, 72, "1:42.317");
        put_i32(&mut g, 148, 102_317);
        put_f32(&mut g, 248, 0.5);
        let gr = graphics(&g).unwrap();
        assert_eq!((gr.status, gr.best_time.as_str(), gr.best_ms, gr.norm_pos), (2, "1:42.317", 102_317, 0.5));
        assert!(!gr.yellow);
        put_i32(&mut g, FLAG, 2);
        assert!(graphics(&g).unwrap().yellow, "AC_YELLOW_FLAG @268");
        put_i32(&mut g, FLAG, 1);
        assert!(!graphics(&g).unwrap().yellow, "blue is not yellow");

        let mut s = vec![0u8; 1024];
        put_wstr(&mut s, 68, "ks_porsche_911_gt3_r_2016");
        put_wstr(&mut s, 134, "spa");
        put_i32(&mut s, 412, 9250);
        let st = statics(&s).unwrap();
        assert_eq!((st.car.as_str(), st.track.as_str(), st.max_rpm), ("ks_porsche_911_gt3_r_2016", "spa", 9250));
    }

    /// Wheel slip and angular speed (lock-ups, #52): AC's documented offsets.
    #[test]
    fn decodes_wheel_slip_and_angular_speed() {
        let mut p = vec![0u8; 1024];
        for w in 0..4 {
            put_f32(&mut p, 56 + w * 4, 0.5 * w as f32);
            put_f32(&mut p, 104 + w * 4, 100.0 + w as f32);
        }
        put_f32(&mut p, 88, 27.5);
        let ph = physics(&p).unwrap();
        assert_eq!(ph.wheel_slip, [0.0, 0.5, 1.0, 1.5]);
        assert_eq!(ph.wheel_omega, [100.0, 101.0, 102.0, 103.0]);
        assert_eq!(ph.tyre_psi[0], 27.5, "the neighbours stay where they were");
    }
}
