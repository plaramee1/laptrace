//! Lock-ups under braking and wheelspin under throttle, per wheel (#52).
//!
//! Detection compares each wheel's rim speed with the car's speed. The games
//! publish `wheelAngularSpeed[4]` (rad/s, physics @104) but no tyre radius, so
//! each wheel's rolling radius is learnt from frames where the car is rolling
//! freely (off the brake, at speed). `wheelSlip[4]` (@56) is decoded too, but
//! its scale is not documented, so detection does not depend on it.
//!
//! Events are stored per lap as JSON in the laps table's `events` column; the
//! sample blob is unchanged. The engineer reads the latest lap's events through
//! `Recorder::wheels` and calls repeated lock-ups and brake-bias trends
//! (`Calls`).

use crate::engineer::Chattiness;
use crate::practice::Say;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A wheel nearly stopped under braking.
    Lock,
    /// A wheel spinning above the car's speed under throttle.
    Spin,
    /// Beyond track limits (#69, limits.rs): `wheel` holds how many wheels
    /// were out (0 when only the game's lap-invalid flag said so).
    Off,
}

/// One lock-up or wheelspin of one wheel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WheelEvent {
    /// Lap position (0..1) where it started.
    pub pos: f32,
    /// 0 FL, 1 FR, 2 RL, 3 RR.
    pub wheel: u8,
    pub kind: Kind,
    /// Car speed when it started.
    pub speed_kmh: f32,
    pub duration_ms: u32,
    /// World position where it started (for the track map).
    pub x: f32,
    pub z: f32,
}

/// What the detector reads from one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reading {
    pub t_ms: i32,
    pub pos: f32,
    pub speed_kmh: f32,
    pub gas: f32,
    pub brake: f32,
    /// rad/s, FL FR RL RR.
    pub omega: [f32; 4],
    pub x: f32,
    pub z: f32,
}

/// Brake above this counts as braking.
pub const LOCK_BRAKE: f32 = 0.2;
/// Throttle above this counts as on the power.
pub const SPIN_GAS: f32 = 0.5;
/// Rim speed below this share of car speed: locking.
pub const LOCK_RATIO: f32 = 0.75;
/// Rim speed above this share of car speed: spinning.
pub const SPIN_RATIO: f32 = 1.15;
const LOCK_MIN_KMH: f32 = 30.0;
const SPIN_MIN_KMH: f32 = 15.0;
/// Wheelspin must also be this much faster than the car (km/h), so crawling
/// speeds do not count.
const SPIN_MIN_EXCESS_KMH: f32 = 6.0;
/// Shortest event kept, and the gap that ends one.
const LOCK_MIN_MS: i32 = 100;
const SPIN_MIN_MS: i32 = 150;
const GAP_MS: i32 = 80;
/// Free-rolling frames before a wheel's radius is trusted.
const LEARN_FRAMES: u32 = 30;

#[derive(Clone, Copy, Debug)]
struct Open {
    kind: Kind,
    start_t: i32,
    last_t: i32,
    pos: f32,
    speed_kmh: f32,
    x: f32,
    z: f32,
}

impl Open {
    fn close(&self, wheel: usize) -> Option<WheelEvent> {
        let ms = self.last_t - self.start_t;
        let min = if self.kind == Kind::Lock { LOCK_MIN_MS } else { SPIN_MIN_MS };
        (ms >= min).then_some(WheelEvent {
            pos: self.pos,
            wheel: wheel as u8,
            kind: self.kind,
            speed_kmh: self.speed_kmh,
            duration_ms: ms as u32,
            x: self.x,
            z: self.z,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Detector {
    /// Learnt rolling radius per wheel (m) and how many frames it rests on.
    radius: [f32; 4],
    learned: [u32; 4],
    open: [Option<Open>; 4],
    last_t: Option<i32>,
}

impl Detector {
    /// True once any wheel's radius is known: the game publishes wheel speeds.
    pub fn measuring(&self) -> bool {
        self.learned.iter().any(|&n| n >= LEARN_FRAMES)
    }

    /// End every event in progress (lap timer jumped, menu, replay).
    pub fn flush(&mut self) -> Vec<WheelEvent> {
        self.last_t = None;
        let mut out = Vec::new();
        for (w, o) in self.open.iter_mut().enumerate() {
            if let Some(ev) = o.take().and_then(|o| o.close(w)) {
                out.push(ev);
            }
        }
        out
    }

    /// Feed one frame; returns the events that ended on it.
    pub fn feed(&mut self, r: &Reading) -> Vec<WheelEvent> {
        let mut out = Vec::new();
        if self.last_t.is_some_and(|t| r.t_ms < t) {
            out = self.flush();
        }
        self.last_t = Some(r.t_ms);
        let v = r.speed_kmh / 3.6;
        for w in 0..4 {
            let omega = r.omega[w].abs();
            if !omega.is_finite() {
                continue;
            }
            self.learn(w, v, omega, r);
            let state = if self.learned[w] >= LEARN_FRAMES && v > 0.0 {
                let rim_kmh = omega * self.radius[w] * 3.6;
                let ratio = rim_kmh / r.speed_kmh;
                if r.brake > LOCK_BRAKE && r.speed_kmh > LOCK_MIN_KMH && ratio < LOCK_RATIO {
                    Some(Kind::Lock)
                } else if r.gas > SPIN_GAS && r.speed_kmh > SPIN_MIN_KMH && ratio > SPIN_RATIO && rim_kmh - r.speed_kmh > SPIN_MIN_EXCESS_KMH {
                    Some(Kind::Spin)
                } else {
                    None
                }
            } else {
                None
            };
            match (&mut self.open[w], state) {
                (Some(o), Some(k)) if o.kind == k => o.last_t = r.t_ms,
                (slot, Some(k)) => {
                    if let Some(ev) = slot.take().and_then(|o| o.close(w)) {
                        out.push(ev);
                    }
                    *slot = Some(Open { kind: k, start_t: r.t_ms, last_t: r.t_ms, pos: r.pos, speed_kmh: r.speed_kmh, x: r.x, z: r.z });
                }
                (slot, None) => {
                    if slot.is_some_and(|o| r.t_ms - o.last_t > GAP_MS) {
                        if let Some(ev) = slot.take().and_then(|o| o.close(w)) {
                            out.push(ev);
                        }
                    }
                }
            }
        }
        out
    }

    /// Rolling freely (off the brake, at speed, not hard on the power): rim
    /// speed equals car speed, so v / ω is the wheel's radius.
    fn learn(&mut self, w: usize, v: f32, omega: f32, r: &Reading) {
        if r.brake > 0.02 || r.speed_kmh < 40.0 || omega < 1.0 {
            return;
        }
        let est = v / omega;
        if !(0.15..=0.6).contains(&est) {
            return;
        }
        let n = self.learned[w];
        if n == 0 {
            self.radius[w] = est;
        } else if n < LEARN_FRAMES {
            self.radius[w] += (est - self.radius[w]) / (n + 1) as f32;
        } else {
            // Once known, ignore readings far off it (that is slip, not the radius).
            if (est / self.radius[w] - 1.0).abs() > 0.08 {
                return;
            }
            self.radius[w] += (est - self.radius[w]) * 0.01;
        }
        self.learned[w] = n.saturating_add(1);
    }
}

// ---------------------------------------------------------------- corners

/// Apex positions (lap position 0..1) of a lap's corners, found from its speed
/// trace the same way the engineer counts corners live: an apex is a speed
/// minimum at least 12 km/h under the peak before it, and the corner ends once
/// speed is 8 km/h above that minimum. Corner n is `apexes[n - 1]`.
pub fn apexes(speed: &[f32], pos: &[f32]) -> Vec<f32> {
    let mut out = Vec::new();
    let (mut peak, mut min, mut min_pos, mut in_corner) = (0.0f32, 0.0f32, 0.0f32, false);
    for (&s, &p) in speed.iter().zip(pos) {
        if !in_corner {
            if s >= peak {
                peak = s;
            } else if s < peak - 12.0 {
                in_corner = true;
                min = s;
                min_pos = p;
            }
        } else {
            if s < min {
                min = s;
                min_pos = p;
            }
            if s > min + 8.0 {
                in_corner = false;
                peak = s;
                out.push(min_pos);
            }
        }
    }
    if in_corner {
        out.push(min_pos);
    }
    out
}

/// The corner (1-based) an event belongs to: a lock-up to the next apex
/// (braking into it), wheelspin to the last apex (powering out of it).
pub fn corner_of(apexes: &[f32], ev: &WheelEvent) -> Option<u32> {
    const SLACK: f32 = 0.004;
    match ev.kind {
        Kind::Lock => apexes.iter().position(|&a| a + SLACK >= ev.pos).map(|i| i as u32 + 1),
        Kind::Spin => apexes.iter().rposition(|&a| a <= ev.pos + SLACK).map(|i| i as u32 + 1),
        Kind::Off => crate::limits::nearest_corner(apexes, ev.pos),
    }
}

// ---------------------------------------------------------------- engineer

/// A finished lap's wheel events, for the engineer.
#[derive(Clone, Debug, Default)]
pub struct LapWheels {
    /// Counts up with every lap the recorder finishes.
    pub seq: u64,
    pub events: Vec<WheelEvent>,
    pub apexes: Vec<f32>,
}

/// Laps the brake-bias trend looks back over.
const BIAS_LAPS: usize = 3;
/// Lock-ups needed over those laps before a bias call.
const BIAS_MIN_LOCKS: usize = 4;
/// Share of them on one axle for a bias call.
const BIAS_SHARE: f32 = 0.85;

/// The engineer's lock-up and wheelspin calls.
#[derive(Debug, Default)]
pub struct Calls {
    seen: Option<u64>,
    /// (corner, kind) with an event on the previous lap.
    prev: Vec<(u32, Kind)>,
    /// Lock-ups per lap: (front, rear), newest last.
    axles: VecDeque<(usize, usize)>,
    /// Corners already called: (corner, kind, quiet until this lap seq).
    quiet: Vec<(u32, Kind, u64)>,
}

/// Laps a corner stays quiet after it was called.
const REPEAT_LAPS: u64 = 3;

/// "the front left", "the fronts", "the rears", ...
pub fn wheels_phrase(wheels: &[u8]) -> &'static str {
    const ONE: [&str; 4] = ["the front left", "the front right", "the rear left", "the rear right"];
    let mut w = wheels.to_vec();
    w.sort_unstable();
    w.dedup();
    match w.as_slice() {
        [one] => ONE[*one as usize % 4],
        all if all.iter().all(|&x| x < 2) => "the fronts",
        all if all.iter().all(|&x| x >= 2) => "the rears",
        _ => "the brakes",
    }
}

const SHORT: [&str; 4] = ["FL", "FR", "RL", "RR"];

impl Calls {
    /// Call once per engineer reading with the recorder's latest lap; speaks
    /// only when a new lap has finished since the last call.
    pub fn tick(&mut self, lap: Option<&LapWheels>) -> Vec<Say> {
        let seq = lap.map_or(0, |l| l.seq);
        let first = self.seen.is_none();
        if self.seen == Some(seq) {
            return Vec::new();
        }
        self.seen = Some(seq);
        match lap {
            Some(l) if !first => self.lap(l),
            _ => Vec::new(), // the lap before the engineer started listening: not this run's
        }
    }

    fn lap(&mut self, lap: &LapWheels) -> Vec<Say> {
        let mut out = Vec::new();
        // Per corner and kind: how many events, and which wheels.
        let mut at: Vec<(u32, Kind, usize, Vec<u8>)> = Vec::new();
        for ev in &lap.events {
            let Some(c) = corner_of(&lap.apexes, ev) else { continue };
            match at.iter_mut().find(|(n, k, ..)| *n == c && *k == ev.kind) {
                Some(e) => {
                    e.2 += 1;
                    e.3.push(ev.wheel);
                }
                None => at.push((c, ev.kind, 1, vec![ev.wheel])),
            }
        }
        self.quiet.retain(|q| q.2 > lap.seq);
        for kind in [Kind::Lock, Kind::Spin] {
            // Repeated: twice in one corner this lap, or the same corner as last lap.
            let pick = at
                .iter()
                .filter(|(n, k, count, _)| *k == kind && (*count >= 2 || self.prev.contains(&(*n, kind))))
                .filter(|(n, ..)| !self.quiet.iter().any(|q| q.0 == *n && q.1 == kind))
                .max_by_key(|(n, _, count, _)| (*count, std::cmp::Reverse(*n)));
            if let Some((n, _, _, wheels)) = pick {
                let who = wheels_phrase(wheels);
                let short: Vec<&str> = {
                    let mut w = wheels.clone();
                    w.sort_unstable();
                    w.dedup();
                    w.iter().map(|&x| SHORT[x as usize % 4]).collect()
                };
                self.quiet.push((*n, kind, lap.seq + REPEAT_LAPS));
                let n_words = crate::engineer::words(*n);
                out.push(match kind {
                    Kind::Lock => Say {
                        kind: "lockup",
                        high: false,
                        level: Chattiness::Normal,
                        text: format!("Locking {} into turn {n}", short.join("+")),
                        speech: format!("Locking {who} into turn {n_words}."),
                    },
                    // Off (track limits) is called by limits.rs; the loop never picks it.
                    Kind::Spin | Kind::Off => Say {
                        kind: "wheelspin",
                        high: false,
                        level: Chattiness::Chatty,
                        text: format!("Wheelspin out of turn {n}"),
                        speech: format!("Wheelspin out of turn {n_words}. Easier on the throttle."),
                    },
                });
            }
        }
        self.prev = at.iter().map(|(n, k, ..)| (*n, *k)).collect();

        // Brake bias: over the last laps, are the lock-ups nearly all on one axle?
        let locks = lap.events.iter().filter(|e| e.kind == Kind::Lock);
        let front = locks.clone().filter(|e| e.wheel < 2).count();
        let rear = locks.count() - front;
        self.axles.push_back((front, rear));
        while self.axles.len() > BIAS_LAPS {
            self.axles.pop_front();
        }
        if self.axles.len() == BIAS_LAPS {
            let (f, r) = self.axles.iter().fold((0, 0), |(a, b), (x, y)| (a + x, b + y));
            let total = f + r;
            if total >= BIAS_MIN_LOCKS {
                let call = if f as f32 >= BIAS_SHARE * total as f32 {
                    Some(("Fronts locking: bias rearward", "The fronts keep locking. Try the brake bias a click or two rearward."))
                } else if r as f32 >= BIAS_SHARE * total as f32 {
                    Some(("Rears locking: bias forward", "The rears keep locking. Try the brake bias a click or two forward."))
                } else {
                    None
                };
                if let Some((text, speech)) = call {
                    out.push(Say { kind: "bias", high: false, level: Chattiness::Normal, text: text.into(), speech: speech.into() });
                    self.axles.clear(); // another three laps before saying it again
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: f32 = 0.33;

    /// A frame at `kmh` with every wheel rolling, then `f` adjusts it.
    fn frame(t: i32, kmh: f32, f: impl Fn(&mut Reading)) -> Reading {
        let w = kmh / 3.6 / R;
        let mut r = Reading { t_ms: t, pos: t as f32 / 100_000.0, speed_kmh: kmh, gas: 0.3, brake: 0.0, omega: [w; 4], x: t as f32, z: 0.0 };
        f(&mut r);
        r
    }

    /// One second of free rolling at 150 km/h, so the radii are learnt.
    fn warmed() -> (Detector, i32) {
        let mut d = Detector::default();
        let mut t = 0;
        while t < 1_000 {
            assert!(d.feed(&frame(t, 150.0, |_| {})).is_empty());
            t += 10;
        }
        assert!(d.measuring());
        (d, t)
    }

    fn run(d: &mut Detector, from: i32, to: i32, f: impl Fn(i32, &mut Reading)) -> Vec<WheelEvent> {
        let mut out = Vec::new();
        let mut t = from;
        while t < to {
            out.extend(d.feed(&frame(t, 120.0, |r| f(t, r))));
            t += 10;
        }
        out
    }

    #[test]
    fn front_left_lock_under_braking() {
        let (mut d, t0) = warmed();
        let ev = run(&mut d, t0, t0 + 1_000, |t, r| {
            r.gas = 0.0;
            r.brake = 0.9;
            if (t0 + 200..t0 + 500).contains(&t) {
                r.omega[0] *= 0.1; // FL nearly stopped
            }
        });
        assert_eq!(ev.len(), 1, "{ev:?}");
        let e = &ev[0];
        assert_eq!((e.wheel, e.kind), (0, Kind::Lock));
        assert!((280..=300).contains(&e.duration_ms), "{}", e.duration_ms);
        assert_eq!(e.x, (t0 + 200) as f32, "starts where the wheel locked");
    }

    #[test]
    fn rear_wheelspin_under_throttle_but_not_off_it() {
        let (mut d, t0) = warmed();
        let ev = run(&mut d, t0, t0 + 1_000, |t, r| {
            r.gas = if t < t0 + 500 { 1.0 } else { 0.2 };
            r.omega[2] *= 1.4;
            r.omega[3] *= 1.4;
        });
        let mut wheels: Vec<u8> = ev.iter().map(|e| e.wheel).collect();
        wheels.sort();
        assert_eq!(wheels, vec![2, 3], "{ev:?}");
        assert!(ev.iter().all(|e| e.kind == Kind::Spin && (480..=500).contains(&e.duration_ms)), "{ev:?}");
    }

    #[test]
    fn nothing_without_brake_or_too_short_or_with_abs_slip() {
        let (mut d, t0) = warmed();
        // A slow wheel with no brake applied (e.g. a kerb hop): not a lock-up.
        assert!(run(&mut d, t0, t0 + 300, |_, r| { r.gas = 0.0; r.omega[1] *= 0.1; }).is_empty());
        // A 50 ms flick: too short.
        assert!(run(&mut d, t0 + 300, t0 + 800, |t, r| { r.brake = 1.0; if t < t0 + 350 { r.omega[1] *= 0.1; } }).is_empty());
        // ABS working at ~12 % slip: not a lock-up.
        assert!(run(&mut d, t0 + 800, t0 + 1_800, |_, r| { r.brake = 1.0; r.omega = r.omega.map(|w| w * 0.88); }).is_empty());
    }

    #[test]
    fn no_events_before_the_radius_is_known_or_without_wheel_data() {
        let mut d = Detector::default();
        // Braking from the start: never rolled freely, so nothing is known.
        let ev = run(&mut d, 0, 2_000, |_, r| { r.brake = 1.0; r.omega[0] = 0.0; });
        assert!(ev.is_empty() && !d.measuring());
        // A game that publishes zeros.
        let mut z = Detector::default();
        assert!(run(&mut z, 0, 2_000, |_, r| r.omega = [0.0; 4]).is_empty());
        assert!(!z.measuring());
    }

    #[test]
    fn a_lock_running_into_the_line_is_flushed() {
        let (mut d, t0) = warmed();
        assert!(run(&mut d, t0, t0 + 300, |_, r| { r.brake = 1.0; r.omega[3] = 0.0; }).is_empty());
        let ev = d.feed(&frame(5, 120.0, |_| {})); // the lap timer went back
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].wheel, 3);
    }

    #[test]
    fn apexes_and_corners() {
        // 200 → 80 → 200 → 100 → 200 km/h over the lap.
        let speed: Vec<f32> = (0..400).map(|i| {
            let p = i as f32 / 400.0;
            150.0 + 60.0 * (p * std::f32::consts::TAU * 2.0).cos() - if p > 0.5 { 10.0 } else { 0.0 }
        }).collect();
        let pos: Vec<f32> = (0..400).map(|i| i as f32 / 400.0).collect();
        let a = apexes(&speed, &pos);
        assert_eq!(a.len(), 2, "{a:?}");
        assert!((a[0] - 0.25).abs() < 0.01 && (a[1] - 0.75).abs() < 0.01, "{a:?}");
        let ev = |pos: f32, kind: Kind| WheelEvent { pos, wheel: 0, kind, speed_kmh: 100.0, duration_ms: 200, x: 0.0, z: 0.0 };
        assert_eq!(corner_of(&a, &ev(0.20, Kind::Lock)), Some(1), "braking into turn 1");
        assert_eq!(corner_of(&a, &ev(0.60, Kind::Lock)), Some(2));
        assert_eq!(corner_of(&a, &ev(0.30, Kind::Spin)), Some(1), "out of turn 1");
        assert_eq!(corner_of(&a, &ev(0.10, Kind::Spin)), None);
        assert_eq!(corner_of(&a, &ev(0.90, Kind::Lock)), None);
    }

    fn lap(seq: u64, events: Vec<(f32, u8, Kind)>) -> LapWheels {
        LapWheels {
            seq,
            events: events.into_iter().map(|(pos, wheel, kind)| WheelEvent { pos, wheel, kind, speed_kmh: 150.0, duration_ms: 300, x: 0.0, z: 0.0 }).collect(),
            apexes: vec![0.1, 0.2, 0.3, 0.4, 0.5],
        }
    }

    #[test]
    fn repeated_lock_up_in_one_corner_is_called() {
        let mut c = Calls::default();
        assert!(c.tick(None).is_empty());
        // Lap 1: one FL lock into turn 5 — once is not a pattern.
        let s = c.tick(Some(&lap(1, vec![(0.48, 0, Kind::Lock)])));
        assert!(s.is_empty(), "{s:?}");
        assert!(c.tick(Some(&lap(1, vec![(0.48, 0, Kind::Lock)]))).is_empty(), "the same lap is not said twice");
        // Lap 2: again into turn 5.
        let s = c.tick(Some(&lap(2, vec![(0.47, 0, Kind::Lock)])));
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].speech, "Locking the front left into turn five.");
        assert_eq!(s[0].text, "Locking FL into turn 5");
        // Twice in one lap, both fronts.
        let s = c.tick(Some(&lap(3, vec![(0.15, 0, Kind::Lock), (0.16, 1, Kind::Lock)])));
        assert_eq!(s[0].speech, "Locking the fronts into turn two.");
        // Turn five again: said on lap 2, so quiet until lap 5.
        assert!(c.tick(Some(&lap(4, vec![(0.48, 0, Kind::Lock), (0.48, 0, Kind::Lock)]))).is_empty());
        let s = c.tick(Some(&lap(5, vec![(0.48, 0, Kind::Lock), (0.48, 0, Kind::Lock)])));
        assert_eq!(s.len(), 1, "{s:?}");
    }

    #[test]
    fn the_lap_already_finished_when_the_engineer_starts_is_not_said() {
        let mut c = Calls::default();
        assert!(c.tick(Some(&lap(7, vec![(0.48, 0, Kind::Lock), (0.48, 1, Kind::Lock)]))).is_empty());
    }

    #[test]
    fn brake_bias_from_three_laps_of_front_locks() {
        let mut c = Calls::default();
        c.tick(None);
        let mut said = Vec::new();
        // Front locks at different corners, a rear one now and then is fine.
        said.extend(c.tick(Some(&lap(1, vec![(0.05, 0, Kind::Lock), (0.25, 1, Kind::Lock)]))));
        said.extend(c.tick(Some(&lap(2, vec![(0.35, 0, Kind::Lock)]))));
        assert!(!said.iter().any(|s| s.kind == "bias"), "not before three laps");
        said.extend(c.tick(Some(&lap(3, vec![(0.45, 1, Kind::Lock), (0.15, 0, Kind::Lock)]))));
        let bias: Vec<&Say> = said.iter().filter(|s| s.kind == "bias").collect();
        assert_eq!(bias.len(), 1, "{said:?}");
        assert!(bias[0].speech.contains("rearward"));
        // Mixed axles: no call.
        let mut m = Calls::default();
        m.tick(None);
        let mut said = Vec::new();
        for i in 1..=3 {
            said.extend(m.tick(Some(&lap(i, vec![(0.05, 0, Kind::Lock), (0.25, 2, Kind::Lock)]))));
        }
        assert!(!said.iter().any(|s| s.kind == "bias"), "{said:?}");
        // Rears only: forward.
        let mut r = Calls::default();
        r.tick(None);
        let mut said = Vec::new();
        for i in 1..=3 {
            said.extend(r.tick(Some(&lap(i, vec![(0.05, 2, Kind::Lock), (0.25, 3, Kind::Lock)]))));
        }
        assert!(said.iter().any(|s| s.kind == "bias" && s.speech.contains("forward")), "{said:?}");
    }

    #[test]
    fn repeated_wheelspin_is_a_chatty_call() {
        let mut c = Calls::default();
        c.tick(None);
        let s = c.tick(Some(&lap(1, vec![(0.32, 2, Kind::Spin), (0.33, 3, Kind::Spin)])));
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].kind, s[0].level), ("wheelspin", Chattiness::Chatty));
        assert_eq!(s[0].speech, "Wheelspin out of turn three. Easier on the throttle.");
    }

    #[test]
    fn wheel_phrases() {
        assert_eq!(wheels_phrase(&[1]), "the front right");
        assert_eq!(wheels_phrase(&[1, 0, 1]), "the fronts");
        assert_eq!(wheels_phrase(&[3, 2]), "the rears");
        assert_eq!(wheels_phrase(&[0, 3]), "the brakes");
    }
}
