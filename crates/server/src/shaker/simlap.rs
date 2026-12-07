//! The Test area's simulated lap: fake physics frames, fed through the real
//! effect analyzer and out to the real shakers, so every effect can be felt
//! (and every meter seen moving) without the game.
//!
//! The script, in seconds: 0–9 full throttle through the gears (engine sweep,
//! four up-shifts) over a bumpy road, 9–11 a kerb on the left, 11–13.5 hard
//! braking with ABS working, 13.5–15 a lock-up, 15–16.5 wheelspin on the way
//! out, 17 an impact, then a last pull to the end.

use super::effects::Frame;
use crate::acc::Vibrations;

pub const SIM_LAP_S: f64 = 20.0;
const MAX_RPM: f32 = 8000.0;

/// What happens at `t` seconds into the simulated lap (for the page's caption).
pub fn phase(t: f64) -> &'static str {
    match t {
        t if t < 9.0 => "engine and gear shifts",
        t if t < 11.0 => "kerb",
        t if t < 13.5 => "braking with ABS",
        t if t < 15.0 => "lock-up",
        t if t < 16.5 => "wheelspin",
        t if (16.8..17.4).contains(&t) => "impact",
        _ => "engine",
    }
}

/// The frame at `t` seconds; `clock` is the shaker's own time (the analyzer
/// needs it rising).
pub fn frame(t: f64, clock: f64) -> Frame {
    let tf = t as f32;
    let mut f = Frame {
        t: clock,
        live: true,
        max_rpm: MAX_RPM,
        abs_limit: 1.0,
        tc_limit: 1.0,
        abs_in_action: Some(0.0),
        tc_in_action: Some(0.0),
        vib: Some(Vibrations::default()),
        ..Frame::default()
    };
    // Road texture: a little suspension movement, the same left and right (so
    // it never reads as a kerb), and a bump every 1.3 s.
    let bump = if (t % 1.3) < 0.05 { 0.004 } else { 0.0 };
    f.susp = std::array::from_fn(|i| 0.05 + 0.0015 * ((tf * 23.0 + (i / 2) as f32 * 1.7).sin()) + bump);
    let pull = |t0: f64, gear0: i32, kmh0: f32| {
        // Through the gears: each gear 1.8 s, rpm 4500 → 7800.
        let k = ((t - t0) / 1.8).max(0.0);
        let gear = gear0 + k.floor() as i32;
        let x = k.fract() as f32;
        (gear.min(7), 4500.0 + 3300.0 * x, kmh0 + (t - t0) as f32 * 16.0)
    };
    match t {
        t if t < 9.0 => {
            let (g, rpm, kmh) = pull(0.0, 2, 60.0);
            (f.gear_raw, f.rpm, f.speed_kmh, f.gas) = (g, rpm, kmh, 1.0);
        }
        t if t < 11.0 => {
            (f.gear_raw, f.rpm, f.speed_kmh, f.gas) = (6, 7000.0, 200.0, 0.8);
            // Red-and-white kerb under the left wheels: ACC/EVO's kerb channel,
            // and the left suspension buzzing.
            f.vib.as_mut().unwrap().kerb = 0.3 * (tf * 2.0 * std::f32::consts::PI * 30.0).sin();
            for i in [0, 2] {
                f.susp[i] += 0.003 * (tf * 2.0 * std::f32::consts::PI * 30.0).sin();
            }
        }
        t if t < 15.0 => {
            // Braking from 200 km/h, down-shifting every 0.8 s.
            let k = ((t - 11.0) / 0.8) as i32;
            let kmh = 200.0 - (t - 11.0) as f32 * 35.0;
            (f.gear_raw, f.rpm, f.speed_kmh, f.brake) = ((6 - k).max(3), 5500.0 + ((t - 11.0) % 0.8) as f32 * 2000.0, kmh, 1.0);
            f.acc_g[2] = -1.2;
            if t < 13.5 {
                f.abs_in_action = Some(1.0);
                f.wheel_slip = [0.35, 0.35, 0.2, 0.2];
            } else {
                // ABS off: the fronts lock.
                f.wheel_slip = [1.6, 1.6, 0.3, 0.3];
            }
        }
        t if t < 16.5 => {
            (f.gear_raw, f.rpm, f.speed_kmh, f.gas) = (3, 6000.0, 70.0, 1.0);
            f.wheel_slip = [0.1, 0.1, 1.4, 1.4];
            f.vib.as_mut().unwrap().slip = 0.6 * (tf * 2.0 * std::f32::consts::PI * 20.0).sin();
        }
        _ => {
            let (g, rpm, kmh) = pull(16.5, 3, 75.0);
            (f.gear_raw, f.rpm, f.speed_kmh, f.gas) = (g, rpm, kmh, 1.0);
            if (17.0..17.02).contains(&t) {
                f.acc_g[0] = 4.0; // a hit from the side
            }
        }
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaker::config::EffectId;
    use crate::shaker::effects::Analyzer;

    /// Run the lap through the analyzer at 5 ms steps; the strongest level each effect reached.
    fn peaks(from: f64, to: f64) -> [f32; 9] {
        let mut a = Analyzer::default();
        let mut best = [0.0f32; 9];
        let mut t = 0.0;
        while t < to {
            let out = a.step(&frame(t, 100.0 + t));
            if t >= from {
                for (b, c) in best.iter_mut().zip(out.amp) {
                    *b = b.max(c.iter().cloned().fold(0.0, f32::max));
                }
            }
            t += 0.005;
        }
        best
    }

    #[test]
    fn every_effect_shows_up_in_its_part_of_the_lap() {
        let p = |from, to, id: EffectId| peaks(from, to)[id.index()];
        assert!(p(0.5, 9.0, EffectId::Engine) > 0.8);
        assert!(p(0.5, 9.0, EffectId::Gear) == 1.0);
        assert!(p(0.0, 9.0, EffectId::Road) > 0.2);
        assert!(p(9.0, 11.0, EffectId::Kerbs) > 0.5);
        assert!(p(0.0, 9.0, EffectId::Kerbs) == 0.0, "no kerb before the kerb");
        assert!(p(11.0, 13.5, EffectId::Abs) == 1.0);
        assert!(p(13.6, 15.0, EffectId::Lockup) > 0.8);
        assert!(p(11.0, 13.4, EffectId::Lockup) < 0.1);
        assert!(p(15.1, 16.5, EffectId::Slip) > 0.5);
        assert!(p(16.9, 17.3, EffectId::Impact) > 0.5);
        assert!(p(0.0, 16.9, EffectId::Impact) < 0.5);
        assert_eq!(phase(12.0), "braking with ABS");
    }
}
