//! The cars page written by the laptrace CSP Lua app (csp-app/laptrace):
//! every car's position and timing. Layout must match laptrace.lua.

use crate::ac::{f32_at, i32_at};
use serde::Serialize;

const HEADER: usize = 32;
/// Must equal the Lua struct (v3): 5 floats, 7 ints, name[28], 3×3 split ints,
/// sector, driven, gas, brake, steer, gear, rpm, carId[32].
const CAR: usize = 172;
pub const FLAG_REMOTE: i32 = 8;
pub const FLAG_VALID: i32 = 64;
const NAME_AT: usize = 48;
const NAME_LEN: usize = 28;
pub const MAX_CARS: usize = 64;

pub const FLAG_PITLANE: i32 = 1;
pub const FLAG_PIT: i32 = 2;
pub const FLAG_AI: i32 = 4;
pub const FLAG_HIDDEN: i32 = 16;
pub const FLAG_CONNECTED: i32 = 32;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Car {
    pub index: usize,
    pub name: String,
    pub x: f32,
    pub z: f32,
    pub spline: f32,
    pub speed_kmh: f32,
    pub lap_time_ms: i32,
    pub last_lap_ms: i32,
    pub best_lap_ms: i32,
    pub lap_count: i32,
    pub race_position: i32,
    pub estimated_lap_ms: i32,
    pub in_pitlane: bool,
    pub ai: bool,
    /// Seconds to the car ahead in the order shown (≈, from track progress).
    pub gap_ahead_s: Option<f32>,
    /// Seconds to the leader (sum of intervals).
    pub gap_leader_s: Option<f32>,
    pub last_splits: [i32; 3],
    pub best_splits: [i32; 3],
    pub current_splits: [i32; 3],
    pub current_sector: i32,
    pub driven_m: f32,
    /// Filled in by the server's session tracker.
    pub start_position: i32,
    pub pit_stops: i32,
    pub gas: f32,
    pub brake: f32,
    pub steer: f32,
    /// Real gear: -1 reverse, 0 neutral.
    pub gear: i32,
    pub rpm: f32,
    pub y: f32,
    pub remote: bool,
    /// The game's verdict on the car's last completed lap.
    pub last_lap_valid: bool,
    /// Car model folder name (e.g. "ks_mazda_mx5_cup").
    pub car_id: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Cars {
    pub focused: i32,
    pub player: i32,
    pub track_length_m: f32,
    pub session_type: i32,
    pub session_time_left_ms: f32,
    pub cars: Vec<Car>,
    /// Fastest lap and fastest split per sector across all cars (0 = none yet).
    pub overall_best_ms: i32,
    pub overall_best_splits: [i32; 3],
}

pub fn decode(b: &[u8]) -> Option<Cars> {
    let count = (i32_at(b, 8)?.max(0) as usize).min(MAX_CARS);
    let mut cars = Vec::with_capacity(count);
    for i in 0..count {
        let o = HEADER + i * CAR;
        let flags = i32_at(b, o + 40)?;
        if flags & FLAG_HIDDEN != 0 || flags & FLAG_CONNECTED == 0 {
            continue;
        }
        let raw = b.get(o + NAME_AT..o + NAME_AT + NAME_LEN)?;
        let end = raw.iter().position(|&c| c == 0).unwrap_or(NAME_LEN);
        cars.push(Car {
            index: i,
            name: String::from_utf8_lossy(&raw[..end]).into_owned(),
            x: f32_at(b, o)?,
            z: f32_at(b, o + 8)?,
            spline: f32_at(b, o + 12)?,
            speed_kmh: f32_at(b, o + 16)?,
            lap_time_ms: i32_at(b, o + 20)?,
            last_lap_ms: i32_at(b, o + 24)?,
            best_lap_ms: i32_at(b, o + 28)?,
            lap_count: i32_at(b, o + 32)?,
            race_position: i32_at(b, o + 36)?,
            estimated_lap_ms: i32_at(b, o + 44)?,
            in_pitlane: flags & (FLAG_PITLANE | FLAG_PIT) != 0,
            ai: flags & FLAG_AI != 0,
            gap_ahead_s: None,
            gap_leader_s: None,
            last_splits: [i32_at(b, o + 76)?, i32_at(b, o + 80)?, i32_at(b, o + 84)?],
            best_splits: [i32_at(b, o + 88)?, i32_at(b, o + 92)?, i32_at(b, o + 96)?],
            current_splits: [i32_at(b, o + 100)?, i32_at(b, o + 104)?, i32_at(b, o + 108)?],
            current_sector: i32_at(b, o + 112)?,
            driven_m: f32_at(b, o + 116)?,
            start_position: 0,
            pit_stops: 0,
            gas: f32_at(b, o + 120)?,
            brake: f32_at(b, o + 124)?,
            steer: f32_at(b, o + 128)?,
            gear: i32_at(b, o + 132)?,
            rpm: f32_at(b, o + 136)?,
            y: f32_at(b, o + 4)?,
            remote: flags & FLAG_REMOTE != 0,
            last_lap_valid: flags & FLAG_VALID != 0,
            car_id: {
                let raw = b.get(o + 140..o + 172)?;
                let end = raw.iter().position(|&c| c == 0).unwrap_or(32);
                String::from_utf8_lossy(&raw[..end]).into_owned()
            },
        });
    }
    let mut out = Cars {
        focused: i32_at(b, 12)?,
        player: i32_at(b, 16)?,
        track_length_m: f32_at(b, 20)?,
        session_type: i32_at(b, 24)?,
        session_time_left_ms: f32_at(b, 28)?,
        cars,
        overall_best_ms: 0,
        overall_best_splits: [0; 3],
    };
    order_and_gaps(&mut out);
    Some(out)
}

/// Race sessions (AC session type 3) are ordered by race position; practice and
/// qualifying by best lap (cars without one last). Gaps are estimated from track
/// progress at the following car's pace: progress difference × its lap time.
pub fn order_and_gaps(c: &mut Cars) {
    let race = c.session_type == 3 && c.cars.iter().all(|x| x.race_position > 0);
    if race {
        c.cars.sort_by_key(|x| x.race_position);
    } else {
        c.cars.sort_by_key(|x| if x.best_lap_ms > 0 { x.best_lap_ms } else { i32::MAX });
    }
    c.overall_best_ms = c.cars.iter().map(|x| x.best_lap_ms).filter(|&v| v > 0).min().unwrap_or(0);
    for k in 0..3 {
        c.overall_best_splits[k] = c.cars.iter().map(|x| x.best_splits[k]).filter(|&v| v > 0).min().unwrap_or(0);
    }
    let progress = |x: &Car| x.lap_count as f32 + x.spline;
    for i in 1..c.cars.len() {
        let (ahead, me) = (&c.cars[i - 1], &c.cars[i]);
        let pace_ms = [me.best_lap_ms, me.estimated_lap_ms, me.last_lap_ms].into_iter().find(|&v| v > 0);
        c.cars[i].gap_ahead_s = if race {
            pace_ms.map(|p| (progress(ahead) - progress(me)).max(0.0) * p as f32 / 1000.0)
        } else {
            (ahead.best_lap_ms > 0 && me.best_lap_ms > 0).then(|| (me.best_lap_ms - ahead.best_lap_ms) as f32 / 1000.0)
        };
    }
    let mut sum = Some(0.0f32);
    for (i, car) in c.cars.iter_mut().enumerate() {
        if i > 0 {
            sum = sum.zip(car.gap_ahead_s).map(|(a, b)| a + b);
        }
        car.gap_leader_s = if i == 0 { None } else { sum };
    }
}

/// Per-session memory for things the game does not report: each car's
/// starting position and its pit stops. Resets when the session changes.
#[derive(Default)]
pub struct SessionTracker {
    session_key: Option<(i32, usize)>,
    last_time_left: f32,
    start: std::collections::HashMap<usize, i32>,
    pits: std::collections::HashMap<usize, (i32, bool)>,
}

impl SessionTracker {
    /// Returns true when this page starts a new session.
    pub fn apply(&mut self, c: &mut Cars) -> bool {
        let key = (c.session_type, c.cars.len());
        // A new session: different type or car count, or the clock jumped up.
        let reset = self.session_key != Some(key) || c.session_time_left_ms > self.last_time_left + 5_000.0;
        if reset {
            self.session_key = Some(key);
            self.start.clear();
            self.pits.clear();
        }
        self.last_time_left = c.session_time_left_ms;
        let race = c.session_type == 3;
        for car in &mut c.cars {
            let pos = if race && car.race_position > 0 { car.race_position } else { 0 };
            let start = *self.start.entry(car.index).or_insert(pos);
            car.start_position = start;
            let (count, was_in) = self.pits.entry(car.index).or_insert((0, car.in_pitlane));
            // Count entries into the pit lane after the start (lap > 0).
            if car.in_pitlane && !*was_in && car.lap_count > 0 {
                *count += 1;
            }
            *was_in = car.in_pitlane;
            car.pit_stops = *count;
        }
        reset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn page(cars: &[(&str, f32, i32, i32, i32)]) -> Vec<u8> {
        // (name, spline, lap_count, best_ms, race_position)
        let mut b = vec![0u8; HEADER + MAX_CARS * CAR];
        b[8..12].copy_from_slice(&(cars.len() as i32).to_le_bytes());
        b[20..24].copy_from_slice(&2360f32.to_le_bytes());
        b[24..28].copy_from_slice(&3i32.to_le_bytes());
        for (i, (name, spline, laps, best, pos)) in cars.iter().enumerate() {
            let o = HEADER + i * CAR;
            b[o + 12..o + 16].copy_from_slice(&spline.to_le_bytes());
            b[o + 28..o + 32].copy_from_slice(&best.to_le_bytes());
            b[o + 32..o + 36].copy_from_slice(&laps.to_le_bytes());
            b[o + 36..o + 40].copy_from_slice(&pos.to_le_bytes());
            b[o + 40..o + 44].copy_from_slice(&FLAG_CONNECTED.to_le_bytes());
            b[o + NAME_AT..o + NAME_AT + name.len()].copy_from_slice(name.as_bytes());
            b[o + 88..o + 92].copy_from_slice(&((*best / 3).max(0)).to_le_bytes());
        }
        b
    }

    #[test]
    fn leader_gaps_and_overall_best() {
        let b = page(&[("C", 0.30, 3, 61_000, 3), ("B", 0.40, 3, 60_000, 2), ("A", 0.50, 3, 59_000, 1)]);
        let c = decode(&b).unwrap();
        assert_eq!(c.overall_best_ms, 59_000);
        assert_eq!(c.overall_best_splits[0], 59_000 / 3);
        assert!(c.cars[0].gap_leader_s.is_none());
        let g2 = c.cars[2].gap_leader_s.unwrap();
        assert!((g2 - (c.cars[1].gap_ahead_s.unwrap() + c.cars[2].gap_ahead_s.unwrap())).abs() < 1e-4);
    }

    #[test]
    fn tracker_counts_pit_entries_and_keeps_start_position() {
        let mut t = SessionTracker::default();
        let mut c = decode(&page(&[("A", 0.5, 2, 60_000, 4)])).unwrap();
        t.apply(&mut c);
        assert_eq!(c.cars[0].start_position, 4);
        c.cars[0].race_position = 2;
        c.cars[0].in_pitlane = true;
        t.apply(&mut c);
        assert_eq!(c.cars[0].start_position, 4);
        assert_eq!(c.cars[0].pit_stops, 1);
        t.apply(&mut c); // still in the pit lane: not a new stop
        assert_eq!(c.cars[0].pit_stops, 1);
    }

    #[test]
    fn race_order_and_gaps() {
        let b = page(&[("Charlie", 0.40, 3, 60_000, 2), ("Leader", 0.50, 3, 59_000, 1)]);
        let c = decode(&b).unwrap();
        assert_eq!(c.cars[0].name, "Leader");
        assert_eq!(c.cars[1].name, "Charlie");
        // 0.10 of a lap behind at a 60 s pace ≈ 6 s.
        assert!((c.cars[1].gap_ahead_s.unwrap() - 6.0).abs() < 0.01);
        assert_eq!(c.track_length_m, 2360.0);
    }

    #[test]
    fn hidden_and_disconnected_cars_are_dropped() {
        let mut b = page(&[("A", 0.1, 1, 0, 1), ("B", 0.2, 1, 0, 2)]);
        let o = HEADER + CAR;
        b[o + 40..o + 44].copy_from_slice(&(FLAG_CONNECTED | FLAG_HIDDEN).to_le_bytes());
        assert_eq!(decode(&b).unwrap().cars.len(), 1);
    }
}
