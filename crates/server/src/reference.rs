//! The reference lap (personal best for the current car and track) and the
//! live time delta against it.

/// AC's normalized position unwrapped across the line (a lap may start at
/// 0.999) and forced non-decreasing.
pub fn unwrap_positions(pos: &[f32]) -> Vec<f32> {
    let mut offset = if pos.first().is_some_and(|&p| p > 0.5) { -1.0 } else { 0.0 };
    let mut prev = pos.first().copied().unwrap_or(0.0);
    let mut out: Vec<f32> = Vec::with_capacity(pos.len());
    for &p in pos {
        if prev > 0.9 && p < 0.1 {
            offset += 1.0;
        } else if prev < 0.1 && p > 0.9 {
            offset -= 1.0;
        }
        let v = p + offset;
        out.push(out.last().map_or(v, |&l| l.max(v)));
        prev = p;
    }
    out
}

/// A lap reduced to "lap time at each track position".
#[derive(Clone, Debug)]
pub struct RefLap {
    pub lap_id: i64,
    pub lap_ms: i32,
    /// Theoretical best for the car/track, when the reference is the live one.
    pub ideal_ms: Option<i32>,
    pos: Vec<f32>,
    t: Vec<f32>,
}

impl RefLap {
    /// `pos` is AC's normalized position, unwrapped across the line the same
    /// way the website does it, then forced non-decreasing.
    pub fn new(lap_id: i64, lap_ms: i32, pos: &[f32], t: &[f32]) -> Option<Self> {
        if pos.len() < 10 || pos.len() != t.len() {
            return None;
        }
        Some(RefLap { lap_id, lap_ms, ideal_ms: None, pos: unwrap_positions(pos), t: t.to_vec() })
    }

    /// Reference lap time (ms) at unwrapped position `p`.
    pub fn time_at(&self, p: f32) -> f32 {
        let n = self.pos.len();
        if p <= self.pos[0] {
            return self.t[0];
        }
        if p >= self.pos[n - 1] {
            return self.t[n - 1];
        }
        let hi = self.pos.partition_point(|&x| x <= p).min(n - 1);
        let lo = hi - 1;
        let span = self.pos[hi] - self.pos[lo];
        let f = if span > 0.0 { (p - self.pos[lo]) / span } else { 0.0 };
        self.t[lo] + (self.t[hi] - self.t[lo]) * f
    }

    /// Live delta in ms (positive = slower than the reference) for the current
    /// lap timer and position. Just after the line AC can still report ~0.99:
    /// a position past 90% with a timer still in the first 10% of the
    /// reference lap is read as just across the line, not at the end of it.
    pub fn delta(&self, current_ms: i32, pos: f32) -> Option<i32> {
        if current_ms <= 0 {
            return None;
        }
        let just_started = (current_ms as i64) * 10 < self.lap_ms as i64;
        // The other way round at the end of a lap: the position wraps to ~0.0
        // a moment before the timer resets. Read that as the end of this lap,
        // not the start of the next (a +lap-time spike that also reset the
        // engineer's corner tracker just before the lap was scored).
        let finishing = (current_ms as i64) * 10 > self.lap_ms as i64 * 9;
        let p = if pos > 0.9 && just_started {
            pos - 1.0
        } else if pos < 0.1 && finishing {
            pos + 1.0
        } else {
            pos
        };
        Some(current_ms - self.time_at(p).round() as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap() -> RefLap {
        // 100 s lap at constant pace, starting a hair before the line.
        let pos: Vec<f32> = (0..=100).map(|i| if i == 0 { 0.999 } else { i as f32 / 100.0 }).collect();
        let t: Vec<f32> = (0..=100).map(|i| i as f32 * 1000.0).collect();
        RefLap::new(7, 100_000, &pos, &t).unwrap()
    }

    #[test]
    fn delta_at_the_line_before_the_timer_resets() {
        let r = lap();
        // Position already wrapped to 0.002, timer still at 100.5 s: half a second slower, not +100 s.
        let d = r.delta(100_500, 0.002).unwrap();
        assert!((d - 500).abs() < 50, "{d}");
    }

    #[test]
    fn delta_against_constant_pace() {
        let r = lap();
        assert_eq!(r.delta(50_500, 0.5), Some(500));
        assert_eq!(r.delta(49_000, 0.5), Some(-1000));
    }

    #[test]
    fn just_after_the_line_is_not_a_full_lap_behind() {
        let r = lap();
        let d = r.delta(300, 0.998).unwrap();
        assert!(d.abs() < 1500, "got {d}");
    }

    /// A lap of `ms` at constant pace from the line.
    fn lap_of(ms: f32) -> RefLap {
        let pos: Vec<f32> = (0..=100).map(|i| i as f32 / 100.0).collect();
        let t: Vec<f32> = (0..=100).map(|i| i as f32 * ms / 100.0).collect();
        RefLap::new(1, ms as i32, &pos, &t).unwrap()
    }

    #[test]
    fn end_of_a_short_lap_is_not_read_as_just_after_the_line() {
        // 10 s lap: at 95% the timer is 9.5 s, well past the first 10% of the lap.
        let r = lap_of(10_000.0);
        assert_eq!(r.delta(9_500, 0.95), Some(0));
        assert_eq!(r.delta(9_600, 0.95), Some(100));
        // Just across the line the position can still read 0.99.
        assert_eq!(r.delta(200, 0.99), Some(200));
    }

    #[test]
    fn end_of_a_long_lap_and_just_after_its_line() {
        let r = lap_of(100_000.0);
        assert_eq!(r.delta(95_500, 0.95), Some(500));
        // 1 s after the line, position still 0.995: about 1 s behind, not 94 s ahead.
        assert_eq!(r.delta(1_000, 0.995), Some(1_000));
    }

    #[test]
    fn no_delta_before_the_timer_runs() {
        assert_eq!(lap().delta(0, 0.0), None);
    }
}
