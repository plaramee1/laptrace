//! Gain/lose trend on the track relative: is the car ahead (or behind) getting
//! closer or further away, and by how many seconds a lap? Fed from the cars page.
//!
//! The gap is the track-position difference at my pace, as the pit wall relative
//! shows it. The trend compares it with the gap one window ago: about three laps
//! of time once a lap has been completed, else a rolling 30 s.

use crate::cars::{Car, Cars};
use serde::Serialize;
use std::collections::VecDeque;

/// Window before any lap has been completed.
const ROLLING_MS: u64 = 30_000;
/// Laps of history used once a lap is done.
const LAPS_WINDOW: u64 = 3;
/// No trend from less history than this.
const MIN_SPAN_MS: u64 = 10_000;
/// Samples are kept at most this often.
const SAMPLE_MS: u64 = 500;
/// History cap, so a slow track does not grow it for ever.
const MAX_WINDOW_MS: u64 = 360_000;
/// A jump this big in track position is a lap boundary or a respawn: start over.
const JUMP: f32 = 0.4;

/// One neighbour on the relative.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Neighbour {
    pub index: usize,
    /// Seconds between us at my pace (always positive).
    pub gap_s: f32,
    /// Seconds gained per lap on this car (negative = losing). None until there is enough history.
    pub gain_per_lap_s: Option<f32>,
    /// How much history the trend rests on, in seconds.
    pub span_s: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Trend {
    pub ahead: Option<Neighbour>,
    pub behind: Option<Neighbour>,
    /// Sum of my best sector times this session (None until all three are set).
    pub session_ideal_ms: Option<i32>,
}

/// Signed position of `other` relative to `me` as a track fraction: positive is ahead.
fn rel(me: f32, other: f32) -> f32 {
    let mut d = other - me;
    if d > 0.5 {
        d -= 1.0;
    }
    if d < -0.5 {
        d += 1.0;
    }
    d
}

fn pace_ms(me: &Car) -> i32 {
    [me.best_lap_ms, me.estimated_lap_ms, me.last_lap_ms].into_iter().find(|&v| v > 0).unwrap_or(90_000)
}

/// Sum of the best sectors, when every one is set.
pub fn session_ideal(me: &Car) -> Option<i32> {
    me.best_splits.iter().all(|&s| s > 0).then(|| me.best_splits.iter().sum())
}

#[derive(Default)]
pub struct Tracker {
    /// (ms, signed track fraction to the tracked car), oldest first.
    ahead: Side,
    behind: Side,
    /// My completed laps when this tracker began watching, and last sample time.
    last_sample: Option<u64>,
    last_trend: Trend,
    start: Option<std::time::Instant>,
}

#[derive(Default)]
struct Side {
    car: Option<usize>,
    /// (ms, my completed laps, signed fraction)
    hist: VecDeque<(u64, i32, f32)>,
}

impl Side {
    fn reset(&mut self, car: Option<usize>) {
        self.car = car;
        self.hist.clear();
    }

    /// `d` is the signed fraction of the watched car (None = nobody there).
    fn feed(&mut self, now: u64, laps: i32, car: Option<(usize, f32)>, keep_ms: u64) {
        let Some((idx, d)) = car else { return self.reset(None) };
        if self.car != Some(idx) || self.hist.back().is_some_and(|&(_, _, p)| (p - d).abs() > JUMP) {
            self.reset(Some(idx));
        }
        self.hist.push_back((now, laps, d));
        while self.hist.front().is_some_and(|&(t, _, _)| now.saturating_sub(t) > keep_ms) {
            self.hist.pop_front();
        }
    }

    /// Fraction change per lap-time: (change in |gap| fraction, span ms), over the window.
    fn change(&self, now: u64, laps: i32, pace: i32) -> Option<(f32, u64)> {
        let (_, _, newest) = *self.hist.back()?;
        let first_laps = self.hist.front()?.1;
        let window = if laps > first_laps { (LAPS_WINDOW * pace.max(1) as u64).min(MAX_WINDOW_MS) } else { ROLLING_MS };
        let &(t0, _, p0) = self.hist.iter().find(|&&(t, _, _)| now.saturating_sub(t) <= window)?;
        let span = now.saturating_sub(t0);
        (span >= MIN_SPAN_MS).then(|| (newest.abs() - p0.abs(), span))
    }
}

impl Tracker {
    /// `update` on the wall clock.
    pub fn update_now(&mut self, cars: &Cars) {
        let ms = self.start.get_or_insert_with(std::time::Instant::now).elapsed().as_millis() as u64;
        self.update(ms, cars);
    }

    pub fn latest(&self) -> &Trend {
        &self.last_trend
    }

    /// Feeds the latest cars page; `now_ms` is any steady clock.
    pub fn update(&mut self, now_ms: u64, cars: &Cars) -> &Trend {
        if self.last_sample.is_some_and(|t| now_ms.saturating_sub(t) < SAMPLE_MS && now_ms >= t) {
            return &self.last_trend;
        }
        self.last_sample = Some(now_ms);
        let Some(me) = cars.cars.iter().find(|c| c.index as i32 == cars.player) else {
            self.ahead.reset(None);
            self.behind.reset(None);
            self.last_trend = Trend::default();
            return &self.last_trend;
        };
        let pace = pace_ms(me);
        let keep = (LAPS_WINDOW * pace as u64).clamp(ROLLING_MS, MAX_WINDOW_MS) + 1_000;
        let (mut ahead, mut behind): (Option<(usize, f32)>, Option<(usize, f32)>) = (None, None);
        for c in &cars.cars {
            if c.index == me.index || c.in_pitlane {
                continue;
            }
            let d = rel(me.spline, c.spline);
            if d > 0.0 && ahead.is_none_or(|(_, a)| d < a) {
                ahead = Some((c.index, d));
            }
            if d < 0.0 && behind.is_none_or(|(_, b)| d > b) {
                behind = Some((c.index, d));
            }
        }
        self.ahead.feed(now_ms, me.lap_count, ahead, keep);
        self.behind.feed(now_ms, me.lap_count, behind, keep);
        let mk = |side: &Side, cur: Option<(usize, f32)>, closing_is_shrinking: bool| {
            let (idx, d) = cur?;
            let gap_s = d.abs() * pace as f32 / 1000.0;
            let (gain, span_s) = match side.change(now_ms, me.lap_count, pace) {
                Some((dfrac, span)) => {
                    // Fraction change over `span` -> seconds per lap of pace.
                    let per_lap_frac = dfrac * pace as f32 / span as f32;
                    let secs = per_lap_frac * pace as f32 / 1000.0;
                    (Some(if closing_is_shrinking { -secs } else { secs }), span as f32 / 1000.0)
                }
                None => (None, side.hist.front().map(|&(t, _, _)| now_ms.saturating_sub(t) as f32 / 1000.0).unwrap_or(0.0)),
            };
            Some(Neighbour { index: idx, gap_s, gain_per_lap_s: gain, span_s })
        };
        self.last_trend = Trend {
            ahead: mk(&self.ahead, ahead, true),
            behind: mk(&self.behind, behind, false),
            session_ideal_ms: session_ideal(me),
        };
        &self.last_trend
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(index: usize, spline: f32) -> Car {
        Car { index, name: format!("c{index}"), spline, best_lap_ms: 100_000, ..Default::default() }
    }
    fn cars(list: Vec<Car>) -> Cars {
        Cars { player: 0, cars: list, ..Default::default() }
    }

    #[test]
    fn rel_wraps() {
        assert!((rel(0.95, 0.02) - 0.07).abs() < 1e-5);
        assert!((rel(0.02, 0.95) + 0.07).abs() < 1e-5);
    }

    #[test]
    fn closing_on_the_car_ahead_is_a_gain() {
        // Gap 0.02 lap (2.0 s) shrinking to 0.015 (1.5 s) over 15 s: 0.5 s in 15 s -> 3.33 s/lap at 100 s.
        let mut t = Tracker::default();
        let mut last = Trend::default();
        for k in 0..=30u64 {
            let ahead = 0.02 - 0.005 * (k as f32 / 30.0);
            last = t.update(k * 500, &cars(vec![car(0, 0.5), car(1, 0.5 + ahead)])).clone();
        }
        let a = last.ahead.expect("ahead");
        assert!((a.gap_s - 1.5).abs() < 0.01, "{a:?}");
        let g = a.gain_per_lap_s.expect("trend");
        assert!((g - 3.33).abs() < 0.1, "{g}");
        assert!(last.behind.is_none());
    }

    #[test]
    fn the_car_behind_closing_is_a_loss() {
        let mut t = Tracker::default();
        let mut last = Trend::default();
        for k in 0..=30u64 {
            let gap = 0.03 - 0.006 * (k as f32 / 30.0); // behind us, closing
            last = t.update(k * 500, &cars(vec![car(0, 0.5), car(1, 0.5 - gap)])).clone();
        }
        let g = last.behind.unwrap().gain_per_lap_s.unwrap();
        assert!(g < -3.0, "{g}");
    }

    #[test]
    fn no_trend_before_ten_seconds() {
        let mut t = Tracker::default();
        let mut last = Trend::default();
        for k in 0..=10u64 {
            last = t.update(k * 500, &cars(vec![car(0, 0.5), car(1, 0.52)])).clone();
        }
        let a = last.ahead.unwrap();
        assert_eq!(a.gain_per_lap_s, None);
        assert!(a.span_s > 4.0);
    }

    #[test]
    fn a_different_neighbour_starts_over() {
        let mut t = Tracker::default();
        for k in 0..=30u64 {
            t.update(k * 500, &cars(vec![car(0, 0.5), car(1, 0.52)]));
        }
        let last = t.update(15_500, &cars(vec![car(0, 0.5), car(2, 0.51), car(1, 0.52)])).clone();
        assert_eq!(last.ahead.unwrap().gain_per_lap_s, None);
    }

    #[test]
    fn steady_gap_is_zero_and_pit_cars_are_ignored() {
        let mut t = Tracker::default();
        let mut last = Trend::default();
        for k in 0..=30u64 {
            let mut p = car(2, 0.505);
            p.in_pitlane = true;
            last = t.update(k * 500, &cars(vec![car(0, 0.5), car(1, 0.52), p])).clone();
        }
        let a = last.ahead.unwrap();
        assert_eq!(a.index, 1);
        assert!(a.gain_per_lap_s.unwrap().abs() < 0.01);
    }

    #[test]
    fn a_lap_down_window_uses_three_laps_after_a_lap_completes() {
        // After a lap completes the window is 3 laps (300 s), so the whole history counts.
        let mut t = Tracker::default();
        let mut last = Trend::default();
        for k in 0..=100u64 {
            let mut me = car(0, 0.5);
            me.lap_count = if k < 50 { 3 } else { 4 };
            let gap = 0.02 - 0.0001 * k as f32; // 0.01 lap closer over 50 s
            last = t.update(k * 500, &cars(vec![me, car(1, 0.5 + gap)])).clone();
        }
        let g = last.ahead.unwrap().gain_per_lap_s.unwrap();
        assert!((g - 2.0).abs() < 0.1, "{g}"); // 0.01 lap = 1 s in 50 s -> 2 s/lap
    }

    #[test]
    fn session_ideal_needs_all_sectors() {
        let mut me = car(0, 0.0);
        assert_eq!(session_ideal(&me), None);
        me.best_splits = [30_000, 40_000, 29_500];
        assert_eq!(session_ideal(&me), Some(99_500));
        me.best_splits[1] = 0;
        assert_eq!(session_ideal(&me), None);
    }

    #[test]
    fn throttled_to_half_second_samples() {
        let mut t = Tracker::default();
        let c = cars(vec![car(0, 0.5), car(1, 0.52)]);
        t.update(0, &c);
        t.update(100, &c);
        assert_eq!(t.ahead.hist.len(), 1);
    }
}
