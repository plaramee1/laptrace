//! Laps of every other car, from the CSP cars page (~30 Hz). Same idea as the
//! player's recorder, simpler: the game's lap counter and its own lap-valid flag.

use crate::cars::{Car, Cars};
use crate::recorder::{LapKind, Sample};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct OtherLap {
    pub index: usize,
    pub driver: String,
    pub car_id: String,
    pub remote: bool,
    pub lap_number: i32,
    pub lap_ms: i32,
    pub sector_ms: Vec<i32>,
    pub valid: bool,
    pub kind: LapKind,
    pub samples: Vec<Sample>,
}

#[derive(Default)]
struct Buf {
    laps: i32,
    samples: Vec<Sample>,
    pit: bool,
}

#[derive(Default)]
pub struct OtherRecorder {
    bufs: HashMap<usize, Buf>,
}

fn sample(c: &Car) -> Sample {
    Sample {
        t_ms: c.lap_time_ms as f32,
        pos: c.spline,
        speed_kmh: c.speed_kmh,
        gas: c.gas,
        brake: c.brake,
        steer: c.steer,
        gear: c.gear as f32,
        rpm: c.rpm,
        x: c.x,
        y: c.y,
        z: c.z,
        tyres_out: 0.0,
    }
}

impl OtherRecorder {
    pub fn reset(&mut self) {
        self.bufs.clear();
    }

    /// Feed one cars page; returns the laps that just finished.
    pub fn on_cars(&mut self, cars: &Cars) -> Vec<OtherLap> {
        let mut out = Vec::new();
        for c in &cars.cars {
            if c.index as i32 == cars.player {
                continue; // the player has the high-rate recorder
            }
            let b = self.bufs.entry(c.index).or_insert_with(|| Buf { laps: c.lap_count, ..Default::default() });
            if c.lap_count == b.laps + 1 {
                let mut all = std::mem::take(&mut b.samples);
                // The lap timer may have reset a frame before the counter moved:
                // samples after the last backwards jump already belong to the next lap.
                let split = all.windows(2).rposition(|w| w[1].t_ms + 500.0 < w[0].t_ms).map(|i| i + 1).unwrap_or(all.len());
                let next = all.split_off(split);
                if let Some(first) = all.first().copied() {
                    let timed = (first.pos < 0.03 || first.pos > 0.97) && first.t_ms < 1500.0;
                    if all.len() >= 10 && c.last_lap_ms > 0 {
                        out.push(OtherLap {
                            index: c.index,
                            driver: c.name.clone(),
                            car_id: c.car_id.clone(),
                            remote: c.remote,
                            lap_number: c.lap_count,
                            lap_ms: c.last_lap_ms,
                            sector_ms: c.last_splits.iter().copied().filter(|&v| v > 0).collect(),
                            valid: timed && c.last_lap_valid && !b.pit,
                            kind: if timed { LapKind::Timed } else { LapKind::OutLap },
                            samples: all,
                        });
                    }
                }
                b.samples = next;
                b.pit = false;
            } else if c.lap_count != b.laps {
                b.samples.clear(); // session change or a jump: start clean
                b.pit = false;
            } else if b.samples.last().is_some_and(|l| c.lap_time_ms as f32 + 500.0 < l.t_ms && !(c.spline < 0.03 || c.spline > 0.97)) {
                b.samples.clear(); // timer went back away from the line: reset to pits
                b.pit = false;
            }
            b.laps = c.lap_count;
            b.pit |= c.in_pitlane;
            b.samples.push(sample(c));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(index: usize, laps: i32, t: i32, spline: f32, last: i32, valid: bool) -> Car {
        Car {
            index,
            name: format!("Driver {index}"),
            car_id: "mx5".into(),
            lap_count: laps,
            lap_time_ms: t,
            spline,
            last_lap_ms: last,
            last_lap_valid: valid,
            speed_kmh: 100.0,
            gear: 3,
            ..Default::default()
        }
    }

    fn cars(list: Vec<Car>) -> Cars {
        Cars { player: 0, cars: list, ..Default::default() }
    }

    #[test]
    fn records_a_lap_per_car_and_skips_the_player() {
        let mut r = OtherRecorder::default();
        let mut done = Vec::new();
        for i in 0..=60 {
            let t = i * 1000;
            let s = i as f32 / 60.0 * 0.999;
            done.extend(r.on_cars(&cars(vec![car(0, 1, t, s, 0, true), car(5, 1, t, s, 0, true)])));
        }
        // AC resets the timer one frame before bumping the counter.
        done.extend(r.on_cars(&cars(vec![car(5, 1, 10, 0.999, 0, true)])));
        done.extend(r.on_cars(&cars(vec![car(5, 2, 40, 0.001, 60_050, true)])));
        assert_eq!(done.len(), 1, "only car 5, never the player");
        let l = &done[0];
        assert_eq!((l.index, l.lap_ms, l.lap_number), (5, 60_050, 2));
        assert!(l.valid);
        assert_eq!(l.kind, LapKind::Timed);
        assert_eq!(l.samples.len(), 61, "the post-reset frame went to the next lap");
    }

    #[test]
    fn game_invalid_or_pit_lap_is_invalid() {
        let mut r = OtherRecorder::default();
        for i in 0..=30 {
            let mut c = car(3, 1, i * 1000, i as f32 / 30.0 * 0.99, 0, false);
            c.in_pitlane = i == 10;
            r.on_cars(&cars(vec![c]));
        }
        let done = r.on_cars(&cars(vec![car(3, 2, 20, 0.001, 31_000, true)]));
        assert!(!done[0].valid, "pit lane during the lap");
    }
}
