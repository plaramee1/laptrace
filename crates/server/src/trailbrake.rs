//! Trail braking from the live inputs (#77): how each corner's brake comes off
//! against the steering, so the practice coach can make its entry advice about
//! the brake release when the data supports it. The same measurements as the
//! compare page's corner cards (web/src/trail.ts), from the live stream.
//!
//! Corners are found the way the engineer's corner tracker finds them (a speed
//! drop of 12 km/h from the peak before; out once 8 km/h over the slowest
//! point), kept apart from it so engineer.rs only feeds and collects.

use crate::engineer::words;

/// How one corner's braking went.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Braking {
    /// Lap position (0..1) of the slowest point: matches the corner across laps.
    pub pos: f32,
    /// Peak brake, 0..1.
    pub peak: f32,
    /// Brake still on at turn-in (steering at 30% of the corner's peak), 0..1.
    pub at_turn_in: f32,
    /// Metres the brake was off (≤ 10%) before turn-in; negative = still on after it.
    pub off_before_turn_in_m: f32,
    /// Seconds from the end of full braking (80% of the peak) to off.
    pub release_s: f32,
    /// Metres braking (> 10%) while steering (> 30% of the peak).
    pub overlap_m: f32,
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    t_ms: u64,
    speed: f32,
    brake: f32,
    steer: f32,
}

/// At most this many samples per corner (a slow fade on a long straight).
const MAX_SAMPLES: usize = 4_000;

#[derive(Default, Debug)]
pub struct Tracker {
    peak_speed: f32,
    in_corner: bool,
    min_speed: f32,
    apex_pos: f32,
    last_pos: Option<f32>,
    buf: Vec<Sample>,
    /// Braked corners of the lap in progress.
    lap: Vec<Braking>,
}

impl Tracker {
    pub fn feed(&mut self, now_ms: u64, speed: f32, brake: f32, steer: f32, pos: f32) {
        if self.last_pos.is_some_and(|p| {
            let d = (pos - p).abs();
            d > 0.05 && d < 0.95
        }) {
            *self = Tracker::default(); // a jump (back to the pits, a reset)
        }
        self.last_pos = Some(pos);
        let s = Sample { t_ms: now_ms, speed, brake, steer };
        if !self.in_corner {
            if speed >= self.peak_speed {
                self.peak_speed = speed;
                self.buf.clear();
            }
            self.push(s);
            if speed < self.peak_speed - 12.0 {
                self.in_corner = true;
                self.min_speed = speed;
                self.apex_pos = pos;
            }
        } else {
            self.push(s);
            if speed < self.min_speed {
                self.min_speed = speed;
                self.apex_pos = pos;
            }
            if speed > self.min_speed + 8.0 {
                if let Some(b) = summarize(&self.buf, self.apex_pos) {
                    self.lap.push(b);
                }
                self.in_corner = false;
                self.peak_speed = speed;
                self.buf.clear();
            }
        }
    }

    fn push(&mut self, s: Sample) {
        if self.buf.len() >= MAX_SAMPLES {
            self.buf.drain(..MAX_SAMPLES / 2);
        }
        self.buf.push(s);
    }

    /// At the line: the lap's braked corners.
    pub fn finish_lap(&mut self) -> Vec<Braking> {
        std::mem::take(&mut self.lap)
    }
}

/// One corner, from the speed peak before it to its exit. None without real
/// braking or steering (a lift, a kink).
fn summarize(s: &[Sample], pos: f32) -> Option<Braking> {
    if s.len() < 3 {
        return None;
    }
    let dist: Vec<f32> = (0..s.len())
        .map(|i| if i == 0 { 0.0 } else { s[i].speed / 3.6 * (s[i].t_ms.saturating_sub(s[i - 1].t_ms)) as f32 / 1000.0 })
        .collect();
    let b0 = s.iter().position(|x| x.brake > 0.1)?;
    let mut bp = b0;
    for i in b0..s.len() {
        if s[i].brake > s[bp].brake {
            bp = i;
        }
    }
    let peak = s[bp].brake;
    if peak < 0.2 {
        return None;
    }
    let off = (bp..s.len()).find(|&i| s[i].brake <= 0.1).unwrap_or(s.len() - 1);
    let hard = (bp..off).filter(|&i| s[i].brake >= 0.8 * peak).last().unwrap_or(bp);
    let sum: f32 = s.iter().map(|x| x.steer).sum();
    let sgn = if sum >= 0.0 { 1.0 } else { -1.0 };
    let steer_peak = s.iter().map(|x| x.steer * sgn).fold(0.0, f32::max);
    if steer_peak < 0.02 {
        return None;
    }
    let steering = |i: usize| s[i].steer * sgn >= 0.3 * steer_peak;
    let ti = (0..s.len()).find(|&i| steering(i))?;
    let between = |a: usize, b: usize| dist[a.min(b) + 1..=a.max(b)].iter().sum::<f32>();
    let off_before = if off < ti { between(off, ti) } else { -between(ti, off) };
    let overlap_m = (b0..s.len()).filter(|&i| s[i].brake > 0.1 && steering(i)).map(|i| dist[i]).sum();
    Some(Braking {
        pos,
        peak,
        at_turn_in: s[ti].brake,
        off_before_turn_in_m: off_before,
        release_s: (s[off].t_ms - s[hard].t_ms) as f32 / 1000.0,
        overlap_m,
    })
}

/// Released at least this far (m) before turn-in, with nothing left on at turn-in: off too early.
pub const EARLY_M: f32 = 5.0;
/// A release while turning in shorter than this (s) is too sudden.
pub const SUDDEN_S: f32 = 0.25;

/// What to say about turn `n`'s braking, from its last laps (one `Braking` a
/// lap where the corner was braked). Only when most of those laps, and at
/// least two, show the same thing.
pub fn entry_tip(laps: &[Braking], n: u32) -> Option<String> {
    let need = (laps.len() / 2 + 1).max(2);
    let real = |b: &&Braking| b.peak >= 0.3;
    let early = laps.iter().filter(real).filter(|b| b.at_turn_in < 0.05 && b.off_before_turn_in_m >= EARLY_M).count();
    if early >= need {
        return Some(format!("Off the brake too early into turn {}, carry some into the turn.", words(n)));
    }
    let sudden = laps.iter().filter(real).filter(|b| b.overlap_m > 0.0 && b.release_s < SUDDEN_S && b.off_before_turn_in_m < EARLY_M).count();
    if sudden >= need {
        return Some(format!("Release is too sudden in turn {}, ease off as you turn.", words(n)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A corner every 50 ms: 200 km/h down to 80 and back up. The brake is
    /// full from 1.0 s, released over `release_ms` starting at `release_at`,
    /// and the wheel turns in at `turn_in_ms`.
    fn corner(t: &mut Tracker, t0: u64, release_at: u64, release_ms: u64, turn_in_ms: u64, pos0: f32) {
        for k in 0..120u64 {
            let ms = k * 50;
            let speed = if ms < 1000 { 200.0 } else if ms < 3500 { 200.0 - (ms - 1000) as f32 * 0.048 } else { 80.0 + (ms - 3500) as f32 * 0.05 };
            let brake = if ms < 1000 {
                0.0
            } else if ms < release_at {
                0.9
            } else if ms < release_at + release_ms {
                0.9 * (1.0 - (ms - release_at) as f32 / release_ms as f32)
            } else {
                0.0
            };
            let steer = if ms >= turn_in_ms && ms < 4500 { 0.4 } else { 0.0 };
            t.feed(t0 + ms, speed, brake, steer, pos0 + k as f32 * 0.0005);
        }
    }

    #[test]
    fn measures_a_trailed_release() {
        let mut t = Tracker::default();
        corner(&mut t, 0, 2000, 1500, 2500, 0.1);
        let b = t.finish_lap();
        assert_eq!(b.len(), 1);
        let b = b[0];
        assert!((b.peak - 0.9).abs() < 1e-3);
        assert!(b.at_turn_in > 0.4, "{b:?}");
        assert!(b.off_before_turn_in_m < -10.0, "{b:?}");
        assert!(b.overlap_m > 20.0, "{b:?}");
        assert!((b.release_s - 1.05).abs() < 0.11, "{b:?}");
        assert!(entry_tip(&[b, b, b], 5).is_none());
    }

    #[test]
    fn off_the_brake_before_turn_in() {
        let mut t = Tracker::default();
        corner(&mut t, 0, 1800, 300, 2800, 0.1);
        let b = t.finish_lap()[0];
        assert_eq!(b.at_turn_in, 0.0);
        assert!(b.off_before_turn_in_m > EARLY_M, "{b:?}");
        assert_eq!(entry_tip(&[b, b, b], 5).as_deref(), Some("Off the brake too early into turn five, carry some into the turn."));
        assert!(entry_tip(&[b], 5).is_none(), "one lap is not enough");
    }

    #[test]
    fn sudden_release_while_turning() {
        let mut t = Tracker::default();
        corner(&mut t, 0, 2600, 150, 2400, 0.1);
        let b = t.finish_lap()[0];
        assert!(b.overlap_m > 0.0 && b.release_s < SUDDEN_S, "{b:?}");
        assert_eq!(entry_tip(&[b, b, Braking::default()], 2).as_deref(), Some("Release is too sudden in turn two, ease off as you turn."));
    }

    #[test]
    fn a_lift_is_not_braking() {
        let mut t = Tracker::default();
        for k in 0..100u64 {
            let speed = if k < 40 { 200.0 } else if k < 60 { 200.0 - (k - 40) as f32 } else { 180.0 + (k - 60) as f32 };
            t.feed(k * 50, speed, 0.0, 0.3, 0.2 + k as f32 * 0.0005);
        }
        assert!(t.finish_lap().is_empty());
    }

    #[test]
    fn a_jump_starts_again() {
        let mut t = Tracker::default();
        corner(&mut t, 0, 2000, 1500, 2500, 0.1);
        t.feed(10_000, 0.0, 0.0, 0.0, 0.6);
        assert!(t.finish_lap().is_empty());
    }
}
