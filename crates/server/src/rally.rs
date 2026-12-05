//! Assetto Corsa Rally (#76). The game creates `Local\acpmf_physics|graphics|static`
//! itself (no plugin), in ACC's layouts but filling only part of them. Everything
//! here was read from the game's code (acr.exe, Steam build 26756580), not from a
//! live session yet: see docs/ac-rally.md for the evidence and what to check.
//!
//! - **physics** (800 B): ACC's `SPageFilePhysics`, decoded by `ac::physics`,
//!   but tyre and brake temperatures are in kelvin (see [`crate::rallytemps`]).
//! - **static** (820 B): ACC's struct, but only carModel @68, track @134
//!   (location and stage joined by a space), playerName @200 and
//!   trackSPlineLength @520 (the stage length, m) are written.
//! - **graphics** (1552 B): only packetId @0, currentTime @12 (text,
//!   `%02i:%02i.%03i`, the stage clock), distanceTraveled @156 (m) and the
//!   player's carCoordinates @256 are written. The coordinates are already in
//!   AC's frame and units (x, y up, z; metres): proven from the first real run,
//!   see [`crate::rallymap`]. `status` stays 0, there is no
//!   lap counter, no int timer and no normalized position.
//!
//! So the server fills the rest: a graphics packet means the stage is live (the
//! game stops writing the page when you are not driving, and the bridge only
//! forwards a page whose packetId moved), the position along the stage is
//! distance / stage length, and [`Stages`] turns "reached the end" into a lap
//! counter tick, so the shared recorder stores one stage run as one lap.

use crate::ac::{self, f32_at, i32_at, wstr_at};

pub const PHYSICS_SIZE: usize = 0x320;
pub const GRAPHICS_SIZE: usize = 0x610;
pub const STATIC_SIZE: usize = 0x334;

/// Graphics offsets the game writes (ACC's struct).
pub const CURRENT_TIME: usize = 12; // wchar[15]
pub const DISTANCE_TRAVELED: usize = 156; // f32, m (cm × 0.01 in the game's code)
pub const CAR_COORDINATES: usize = 256; // f32[3], the player only

/// carCoordinates arrive in AC's frame, in metres (x, y up, z), like AC's own.
/// #182 assumed Unreal (cm, Z up) and scaled and rotated them: the first real
/// stage (lap 108, Loutraki) then came out 100× too small with the elevation on
/// the map's x axis. Read as they are, its plan view is 10.6 km long for a
/// 10.8 km stage and the steering agrees with the bends (rallymap.rs tests).
pub const COORD_SCALE: f32 = 1.0;

/// The stage ends where the stage length runs out, give or take a few metres.
pub const FINISH_LEFT_M: f32 = 5.0;
/// Or when the clock stops near the end (~1 s of graphics updates). The
/// stage's spline runs on past the finish line: lap 108's clock stopped at
/// 10 432 m of 10 773.6 m (pos 0.968), so the 5 m rule never fires and 0.97
/// only did because the car rolled on to 0.972. The last 10% leaves room.
const FROZEN_FRAMES: u32 = 60;
const FROZEN_FROM_POS: f32 = 0.90;

pub fn physics(b: &[u8]) -> Option<ac::Physics> {
    if b.len() < PHYSICS_SIZE {
        return None;
    }
    let mut p = ac::physics(b)?;
    crate::rallytemps::to_celsius(&mut p); // the game writes kelvin
    Some(p)
}

pub fn statics(b: &[u8]) -> Option<ac::Static> {
    if b.len() < STATIC_SIZE {
        return None;
    }
    ac::statics(b)
}

/// "mm:ss.mmm" (the game's `%02i:%02i.%03i`) → ms.
pub fn parse_clock(s: &str) -> Option<i32> {
    let (m, rest) = s.trim().split_once(':')?;
    let (sec, ms) = rest.split_once('.')?;
    let (m, sec, ms): (i32, i32, i32) = (m.parse().ok()?, sec.parse().ok()?, ms.parse().ok()?);
    Some(m * 60_000 + sec * 1000 + ms)
}

/// The game's carCoordinates → laptrace's (x, y up, z) in metres: as they are.
pub fn game_to_ac([x, y, z]: [f32; 3]) -> [f32; 3] {
    [x * COORD_SCALE, y * COORD_SCALE, z * COORD_SCALE]
}

/// The graphics page as the AC-shaped struct. `stage_length_m` comes from the
/// static page (0 until it arrives: the position along the stage stays 0).
pub fn graphics(b: &[u8], stage_length_m: f32) -> Option<ac::Graphics> {
    if b.len() < GRAPHICS_SIZE {
        return None;
    }
    let current_time = wstr_at(b, CURRENT_TIME, 15)?;
    let distance = f32_at(b, DISTANCE_TRAVELED)?;
    let norm_pos = if stage_length_m > 0.0 { (distance / stage_length_m).clamp(0.0, 1.0) } else { 0.0 };
    let raw = [f32_at(b, CAR_COORDINATES)?, f32_at(b, CAR_COORDINATES + 4)?, f32_at(b, CAR_COORDINATES + 8)?];
    Some(ac::Graphics {
        packet_id: i32_at(b, 0)?,
        status: 2,
        current_ms: parse_clock(&current_time).unwrap_or(0),
        current_time,
        distance_traveled: distance,
        norm_pos,
        coords: game_to_ac(raw),
        no_sectors: true,
        ..Default::default()
    })
}

/// Counts finished stages, since the game publishes no lap counter: a run is
/// finished when the car reaches the end of the stage, or when the clock stops
/// near the end. The clock going back starts a new run.
#[derive(Default)]
pub struct Stages {
    count: i32,
    last_ms: i32,
    /// This run already counted (driving on after the finish is not another stage).
    finished: bool,
    prev_t: Option<i32>,
    frozen: u32,
    /// The last real position: the game writes (0, 0, 0) on the line before the
    /// car is placed (lap 108's first sample), which drew a spike to the origin.
    last_xyz: Option<[f32; 3]>,
}

impl Stages {
    /// Fill `completed_laps` and `last_ms` in place.
    pub fn apply(&mut self, g: &mut ac::Graphics, stage_length_m: f32) {
        if g.coords == [0.0; 3] {
            if let Some(p) = self.last_xyz {
                g.coords = p;
            }
        } else {
            self.last_xyz = Some(g.coords);
        }
        let t = g.current_ms;
        if self.prev_t.is_some_and(|p| t + 500 < p) {
            self.finished = false; // restart or next stage
        }
        if !self.finished && t > 0 {
            let at_end = stage_length_m > 0.0 && g.distance_traveled >= stage_length_m - FINISH_LEFT_M;
            self.frozen = if self.prev_t == Some(t) && g.norm_pos >= FROZEN_FROM_POS { self.frozen + 1 } else { 0 };
            if at_end || self.frozen >= FROZEN_FRAMES {
                self.count += 1;
                self.last_ms = t;
                self.finished = true;
                self.frozen = 0;
            }
        }
        self.prev_t = Some(t);
        g.completed_laps = self.count;
        g.last_ms = self.last_ms;
    }
}

/// One AC Rally page into the live state. Returns true for a graphics update,
/// which the caller hands to the recorder.
pub fn on_page(
    page: laptrace_proto::Page,
    body: &[u8],
    physics_out: &mut Option<ac::Physics>,
    graphics_out: &mut Option<ac::Graphics>,
    statics_out: &mut Option<ac::Static>,
    stages: &mut Stages,
) -> bool {
    use laptrace_proto::Page;
    match page {
        Page::Physics => *physics_out = physics(body),
        Page::Static => *statics_out = statics(body),
        Page::Graphics => {
            let len = statics_out.as_ref().map_or(0.0, |s| s.track_length_m);
            *graphics_out = graphics(body, len).map(|mut g| {
                stages.apply(&mut g, len);
                g
            });
            return graphics_out.is_some();
        }
        Page::Cars | Page::Setup => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{Frame, LapKind, Recorder};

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

    /// A graphics page as acr.exe writes it: everything else stays zero.
    fn gfx(packet: i32, t_ms: i32, distance_m: f32, ue: [f32; 3]) -> Vec<u8> {
        let mut b = vec![0u8; GRAPHICS_SIZE];
        put_i32(&mut b, 0, packet);
        let clock = format!("{:02}:{:02}.{:03}", t_ms / 60_000, t_ms / 1000 % 60, t_ms % 1000);
        put_wstr(&mut b, CURRENT_TIME, &clock);
        put_f32(&mut b, DISTANCE_TRAVELED, distance_m);
        for (i, v) in ue.iter().enumerate() {
            put_f32(&mut b, CAR_COORDINATES + i * 4, *v);
        }
        b
    }

    fn stat(car: &str, track: &str, length_m: f32) -> Vec<u8> {
        let mut b = vec![0u8; STATIC_SIZE];
        put_wstr(&mut b, 68, car);
        put_wstr(&mut b, 134, track);
        put_wstr(&mut b, 200, "Charlie");
        put_f32(&mut b, 520, length_m);
        b
    }

    #[test]
    fn decodes_the_fields_the_game_writes() {
        let g = graphics(&gfx(7, 83_456, 1200.0, [10_000.0, -2_000.0, 350.0]), 4800.0).unwrap();
        assert_eq!((g.packet_id, g.status, g.current_ms), (7, 2, 83_456));
        assert_eq!(g.current_time, "01:23.456");
        assert_eq!(g.norm_pos, 0.25);
        assert_eq!(g.coords, [10_000.0, -2_000.0, 350.0], "AC's frame, metres: as the game writes them");
        assert!(g.no_sectors && g.lap_valid.is_none());
        assert!(graphics(&[0u8; 1000], 4800.0).is_none(), "short page");

        let s = statics(&stat("Lancia Delta HF Integrale", "Sardegna Monte Lerno", 4800.0)).unwrap();
        assert_eq!((s.car.as_str(), s.track.as_str(), s.player.as_str()), ("Lancia Delta HF Integrale", "Sardegna Monte Lerno", "Charlie"));
        assert_eq!((s.track_length_m, s.track_config.as_str(), s.max_rpm), (4800.0, "", 0));
    }

    #[test]
    fn physics_is_accs_struct() {
        let mut p = vec![0u8; PHYSICS_SIZE];
        put_i32(&mut p, 16, 3);
        put_i32(&mut p, 20, 6500);
        put_f32(&mut p, 28, 112.0);
        put_i32(&mut p, 588, 7800); // currentMaxRpm
        let ph = physics(&p).unwrap();
        assert_eq!((ph.gear_raw, ph.rpm, ph.speed_kmh, ph.current_max_rpm), (3, 6500, 112.0, 7800));
        assert!(physics(&p[..700]).is_none());
    }

    #[test]
    fn a_zero_position_keeps_the_last_real_one() {
        let mut st = Stages::default();
        let mut g = graphics(&gfx(1, 0, 0.0, [0.0; 3]), 1000.0).unwrap();
        st.apply(&mut g, 1000.0);
        assert_eq!(g.coords, [0.0; 3], "nothing known yet");
        let mut g = graphics(&gfx(2, 100, 1.0, [284.0, 291.0, -2580.0]), 1000.0).unwrap();
        st.apply(&mut g, 1000.0);
        let mut g = graphics(&gfx(3, 150, 1.0, [0.0; 3]), 1000.0).unwrap();
        st.apply(&mut g, 1000.0);
        assert_eq!(g.coords, [284.0, 291.0, -2580.0]);
    }

    #[test]
    fn parses_the_stage_clock() {
        assert_eq!(parse_clock("00:00.000"), Some(0));
        assert_eq!(parse_clock("12:34.567"), Some(754_567));
        assert_eq!(parse_clock(""), None);
        assert_eq!(parse_clock("1:2"), None);
    }

    #[test]
    fn a_stage_counts_once_at_the_end_and_again_after_a_restart() {
        let mut st = Stages::default();
        let mut run = |t: i32, d: f32| {
            let mut g = graphics(&gfx(t, t, d, [0.0; 3]), 1000.0).unwrap();
            st.apply(&mut g, 1000.0);
            (g.completed_laps, g.last_ms)
        };
        assert_eq!(run(0, 0.0), (0, 0));
        assert_eq!(run(30_000, 500.0), (0, 0));
        assert_eq!(run(61_250, 996.0), (1, 61_250), "within 5 m of the end");
        assert_eq!(run(62_000, 1000.0), (1, 61_250), "driving on to the control");
        assert_eq!(run(0, 0.0), (1, 61_250), "restart");
        assert_eq!(run(58_000, 999.0), (2, 58_000));
    }

    #[test]
    fn a_stopped_clock_near_the_end_finishes_the_stage() {
        let mut st = Stages::default();
        let mut g = graphics(&gfx(1, 70_000, 980.0, [0.0; 3]), 1000.0).unwrap();
        for _ in 0..=FROZEN_FRAMES {
            st.apply(&mut g, 1000.0);
        }
        assert_eq!((g.completed_laps, g.last_ms), (1, 70_000));
        let mut mid = graphics(&gfx(2, 30_000, 500.0, [0.0; 3]), 1000.0).unwrap();
        let mut st = Stages::default();
        for _ in 0..200 {
            st.apply(&mut mid, 1000.0);
        }
        assert_eq!(mid.completed_laps, 0, "a stopped clock mid-stage (a pause) is not a finish");
    }

    /// Through `on_page` and the shared recorder: one stage run → one timed lap.
    #[test]
    fn records_a_stage_run_as_one_lap() {
        let (mut p, mut g, mut s, mut st) = (None, None, None, Stages::default());
        on_page(laptrace_proto::Page::Static, &stat("Fiat 131", "Test Stage", 2000.0), &mut p, &mut g, &mut s, &mut st);
        let mut ph = vec![0u8; PHYSICS_SIZE];
        put_f32(&mut ph, 28, 90.0);
        put_i32(&mut ph, 16, 4);
        on_page(laptrace_proto::Page::Physics, &ph, &mut p, &mut g, &mut s, &mut st);
        let mut rec = Recorder::default();
        let mut laps = Vec::new();
        for i in 0..=400 {
            let t = i * 250; // 100 s
            let d = 2000.0 * i as f32 / 400.0;
            assert!(on_page(laptrace_proto::Page::Graphics, &gfx(i, t, d, [0.0, 0.0, d]), &mut p, &mut g, &mut s, &mut st));
            if let Some(lap) = rec.on_frame(&Frame::new(p.as_ref().unwrap(), g.as_ref().unwrap())) {
                laps.push(lap);
            }
        }
        assert_eq!(laps.len(), 1);
        let lap = &laps[0];
        assert_eq!((&lap.kind, lap.valid, lap.lap_number), (&LapKind::Timed, true, 1));
        assert_eq!(lap.lap_ms, 99_750, "the clock when the car came within 5 m of the end");
        assert!(lap.sector_ms.is_empty(), "no splits yet");
        let last = lap.samples.last().unwrap();
        assert!((last.pos - 0.995).abs() < 0.01 && (last.z - 1990.0).abs() < 1.0, "pos {} z {}", last.pos, last.z);
    }
}
