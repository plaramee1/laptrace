//! Effect amplitudes → samples: one sine per effect, routed to each shaker by
//! where it sits and what it plays, through that shaker's gain, filters and
//! polarity, then mixed onto its output's channel (`mix`).

use super::config::{Config, EffectId, Shaker};
use super::effects::Targets;
use std::f64::consts::TAU;

pub const RATE: u32 = 48_000;
/// The engine tone rises this many Hz from idle to the limiter.
pub const ENGINE_SPAN_HZ: f32 = 40.0;
/// The identify test: a sweep over this range, at this level.
pub const SWEEP_HZ: (f32, f32) = (25.0, 80.0);
pub const SWEEP_S: f64 = 2.0;
pub const SWEEP_LEVEL: f32 = 0.6;
pub const SLOTS: usize = 10; // 9 effects + the identify sweep
pub const SWEEP_SLOT: usize = SLOTS - 1;
const ATTACK_S: f32 = 0.003;
const RELEASE_S: f32 = 0.015;

/// Per shaker, per effect slot: target amplitude (effect and override gain applied).
pub type ShakerTargets = Vec<[f32; SLOTS]>;

/// Route corner amplitudes to the shakers: each plays the strongest corner of
/// where it sits, at the effect's gain and its own override. `sweep` puts the
/// identify tone on that shaker alone.
pub fn route(t: &Targets, cfg: &Config, sweep: Option<usize>) -> ShakerTargets {
    let mut out = vec![[0.0; SLOTS]; cfg.shakers.len()];
    for (k, s) in cfg.shakers.iter().enumerate() {
        for e in cfg.effects.iter().filter(|e| e.on && e.gain > 0.0) {
            let w = s.effect_weight(e.id);
            if w <= 0.0 {
                continue;
            }
            let c = t.get(e.id);
            let a = s.position.corners().iter().map(|&i| c[i]).fold(0.0, f32::max);
            out[k][e.id.index()] = a * e.gain / 100.0 * w;
        }
        if sweep == Some(k) {
            out[k][SWEEP_SLOT] = SWEEP_LEVEL;
        }
    }
    out
}

/// The identify sweep's tone `el` seconds in.
pub fn sweep_hz(el: f64) -> f32 {
    let x = (el / SWEEP_S).clamp(0.0, 1.0) as f32;
    SWEEP_HZ.0 + (SWEEP_HZ.1 - SWEEP_HZ.0) * x
}

/// Gentle limiter: linear up to 0.5, then bends towards 1 without clipping.
pub fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.5 {
        x
    } else {
        x.signum() * (0.5 + 0.5 * ((a - 0.5) / 0.5).tanh())
    }
}

/// A 2nd-order Butterworth section (RBJ cookbook), direct form I.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
    /// The cutoff it was built for (0 = pass-through) and whether high-pass.
    hz: f32,
    high: bool,
}

impl Biquad {
    pub fn new(hz: f32, high: bool) -> Biquad {
        if hz <= 0.0 {
            return Biquad::default();
        }
        let w = TAU as f32 * hz.min(RATE as f32 * 0.45) / RATE as f32;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        let b = if high { [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0] } else { [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0] };
        Biquad { b: b.map(|v| v / a0), a: [-2.0 * cos / a0, (1.0 - alpha) / a0], x: [0.0; 2], y: [0.0; 2], hz, high }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        if self.hz <= 0.0 {
            return x;
        }
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1] - self.a[0] * self.y[0] - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [if y.abs() < 1e-12 { 0.0 } else { y }, self.y[0]];
        y
    }
}

/// One shaker's running state.
#[derive(Clone, Debug, Default)]
struct Voice {
    amp: [f32; SLOTS],
    low_cut: Biquad,
    high_cut: Biquad,
}

#[derive(Default)]
pub struct Synth {
    phase: [f64; SLOTS],
    voices: Vec<Voice>,
    attack: f32,
    release: f32,
}

impl Synth {
    pub fn new() -> Synth {
        let k = |tau: f32| 1.0 - (-1.0 / (tau * RATE as f32)).exp();
        Synth { phase: [0.0; SLOTS], voices: Vec::new(), attack: k(ATTACK_S), release: k(RELEASE_S) }
    }

    /// Render `frames` samples per shaker into `out` (one buffer per shaker).
    /// Returns each shaker's peak.
    pub fn render(&mut self, target: &ShakerTargets, freqs: &[f32; SLOTS], volume: f32, shakers: &[Shaker], frames: usize, out: &mut Vec<Vec<f32>>) -> Vec<f32> {
        let n = shakers.len();
        self.voices.resize_with(n, Voice::default);
        for (v, s) in self.voices.iter_mut().zip(shakers) {
            if v.low_cut.hz != s.low_cut || !v.low_cut.high {
                v.low_cut = Biquad::new(s.low_cut, true);
                v.low_cut.high = true;
            }
            if v.high_cut.hz != s.high_cut {
                v.high_cut = Biquad::new(s.high_cut, false);
            }
        }
        out.resize_with(n, Vec::new);
        for b in out.iter_mut() {
            b.clear();
            b.resize(frames, 0.0);
        }
        let mut peak = vec![0.0f32; n];
        for f in 0..frames {
            let mut wave = [0.0f32; SLOTS];
            for (slot, w) in wave.iter_mut().enumerate() {
                *w = self.phase[slot].sin() as f32;
                self.phase[slot] = (self.phase[slot] + TAU * freqs[slot] as f64 / RATE as f64) % TAU;
            }
            for (k, v) in self.voices.iter_mut().enumerate() {
                let mut s = 0.0;
                for slot in 0..SLOTS {
                    let goal = target.get(k).map_or(0.0, |t| t[slot]);
                    let a = &mut v.amp[slot];
                    *a += (goal - *a) * if goal > *a { self.attack } else { self.release };
                    if goal == 0.0 && *a < 1e-6 {
                        *a = 0.0; // no denormals while fading out
                    }
                    s += *a * wave[slot];
                }
                let s = v.high_cut.process(v.low_cut.process(s));
                let sh = &shakers[k];
                let x = soft_clip(s) * volume * sh.gain / 100.0 * if sh.invert { -1.0 } else { 1.0 };
                out[k][f] = x;
                peak[k] = peak[k].max(x.abs());
            }
        }
        peak
    }

    /// Current amplitude per effect (max over shakers), for the page's meters.
    pub fn effect_levels(&self) -> [f32; 9] {
        let mut l = [0.0; 9];
        for (i, v) in l.iter_mut().enumerate() {
            *v = self.voices.iter().map(|x| x.amp[i]).fold(0.0, f32::max);
        }
        l
    }
}

/// Mix the shakers wired to output `o` into its interleaved buffer
/// (`channels` wide). Shakers sharing a channel add up, limited to ±1.
pub fn mix(shakers: &[Shaker], o: usize, channels: usize, rendered: &[Vec<f32>], frames: usize, out: &mut Vec<f32>) {
    out.clear();
    out.resize(frames * channels, 0.0);
    for (s, buf) in shakers.iter().zip(rendered) {
        if s.output != o || s.channel >= channels {
            continue;
        }
        for (f, x) in buf.iter().enumerate().take(frames) {
            out[f * channels + s.channel] += x;
        }
    }
    for v in out.iter_mut() {
        *v = v.clamp(-1.0, 1.0);
    }
}

/// Tone per slot: each effect's configured Hz, the engine's rising with rpm;
/// the last slot is the identify sweep.
pub fn freqs(cfg: &Config, rpm_frac: f32, sweep: f32) -> [f32; SLOTS] {
    let mut f = [sweep; SLOTS];
    for e in &cfg.effects {
        f[e.id.index()] = if e.id == EffectId::Engine { e.freq + rpm_frac * ENGINE_SPAN_HZ } else { e.freq };
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaker::config::{EffectOverride, Output, Position};

    fn targets(id: EffectId, corners: [f32; 4]) -> Targets {
        let mut t = Targets::default();
        t.amp[id.index()] = corners;
        t
    }

    #[test]
    fn routes_by_position_and_override() {
        let cfg = Config::default(); // pedals (engine off) + seat (lock-up 60 %)
        // Slip at the front-left only: the pedal shaker, not the seat.
        let r = route(&targets(EffectId::Slip, [1.0, 0.0, 0.0, 0.0]), &cfg, None);
        assert_eq!((r[0][EffectId::Slip.index()], r[1][EffectId::Slip.index()]), (0.5, 0.0)); // gain 50
        // Engine is off in the defaults: nothing anywhere.
        let r = route(&targets(EffectId::Engine, [1.0; 4]), &cfg, None);
        assert_eq!((r[0][0], r[1][0]), (0.0, 0.0));
        // Turned on, it plays on the seat only (the pedals override it off).
        let mut on = cfg.clone();
        on.effects[EffectId::Engine.index()].on = true;
        let r = route(&targets(EffectId::Engine, [1.0; 4]), &on, None);
        assert_eq!((r[0][0], r[1][0]), (0.0, 0.2));
        // Lock-up: pedals full, seat at 60 %.
        let r = route(&targets(EffectId::Lockup, [1.0; 4]), &cfg, None);
        let l = EffectId::Lockup.index();
        assert!((r[0][l] - 0.5).abs() < 1e-6 && (r[1][l] - 0.3).abs() < 1e-6, "{r:?}");
    }

    #[test]
    fn per_shaker_override_turns_an_effect_off() {
        // The seat gets road and impact but not ABS.
        let mut cfg = Config::default();
        cfg.shakers[1].effects.insert(EffectId::Abs, EffectOverride { on: false, gain: 100.0 });
        let mut t = targets(EffectId::Abs, [1.0; 4]);
        t.amp[EffectId::Road.index()] = [0.0, 0.0, 1.0, 1.0];
        t.amp[EffectId::Impact.index()] = [1.0; 4];
        let r = route(&t, &cfg, None);
        assert_eq!(r[1][EffectId::Abs.index()], 0.0);
        assert_eq!(r[0][EffectId::Abs.index()], 1.0);
        assert_eq!(r[1][EffectId::Road.index()], 0.9);
        assert_eq!(r[1][EffectId::Impact.index()], 1.0);
    }

    #[test]
    fn corner_routing_per_position() {
        let mut cfg = Config::default();
        cfg.shakers = [Position::Fl, Position::Fr, Position::Rl, Position::Rr, Position::Pedals, Position::Seat, Position::SeatBack, Position::All]
            .iter()
            .enumerate()
            .map(|(i, p)| crate::shaker::config::Shaker::new("s", 0, i % 2, *p))
            .collect();
        let r = route(&targets(EffectId::Slip, [0.0, 0.0, 1.0, 0.0]), &cfg, None);
        let got: Vec<f32> = r.iter().map(|x| x[EffectId::Slip.index()]).collect();
        assert_eq!(got, vec![0.0, 0.0, 0.5, 0.0, 0.0, 0.5, 0.5, 0.5]);
    }

    #[test]
    fn sweep_plays_only_on_its_shaker() {
        let cfg = Config::default();
        let r = route(&Targets::default(), &cfg, Some(1));
        assert_eq!((r[0][SWEEP_SLOT], r[1][SWEEP_SLOT]), (0.0, SWEEP_LEVEL));
        assert_eq!((sweep_hz(0.0), sweep_hz(SWEEP_S), sweep_hz(99.0)), (SWEEP_HZ.0, SWEEP_HZ.1, SWEEP_HZ.1));
    }

    /// Two outputs: the seat on a USB amp's first channel, the pedals on the
    /// second channel of the motherboard output.
    #[test]
    fn several_outputs_mix_to_the_right_device_and_channel() {
        let mut cfg = Config::default();
        cfg.outputs = vec![Output { name: "Board".into(), device: "a".into(), channels: 2 }, Output { name: "USB".into(), device: "b".into(), channels: 2 }];
        cfg.shakers = vec![crate::shaker::config::Shaker::new("Pedals", 0, 1, Position::Pedals), crate::shaker::config::Shaker::new("Seat", 1, 0, Position::Seat)];
        let mut s = Synth::new();
        let mut bufs = Vec::new();
        // Slip at the rear only: the seat moves, the pedals stay still.
        let t = route(&targets(EffectId::Slip, [0.0, 0.0, 1.0, 1.0]), &cfg, None);
        let peak = s.render(&t, &freqs(&cfg, 0.0, 40.0), 1.0, &cfg.shakers, 4800, &mut bufs);
        assert_eq!(peak[0], 0.0);
        assert!(peak[1] > 0.3, "{peak:?}");
        let (mut board, mut usb) = (Vec::new(), Vec::new());
        mix(&cfg.shakers, 0, 2, &bufs, 4800, &mut board);
        mix(&cfg.shakers, 1, 2, &bufs, 4800, &mut usb);
        assert!(board.iter().all(|&v| v == 0.0));
        let left = usb.iter().step_by(2).fold(0.0f32, |m, v| m.max(v.abs()));
        let right = usb.iter().skip(1).step_by(2).fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(left > 0.3 && right == 0.0, "{left} {right}");
        // Front slip: only the board's right channel.
        let t = route(&targets(EffectId::Slip, [1.0, 1.0, 0.0, 0.0]), &cfg, None);
        s.render(&t, &freqs(&cfg, 0.0, 40.0), 1.0, &cfg.shakers, 4800, &mut bufs);
        mix(&cfg.shakers, 0, 2, &bufs, 4800, &mut board);
        assert!(board.iter().step_by(2).all(|&v| v == 0.0));
        assert!(board.iter().skip(1).step_by(2).any(|&v| v.abs() > 0.3));
    }

    #[test]
    fn two_shakers_on_one_channel_add_up_within_limits() {
        let mut cfg = Config::default();
        cfg.shakers[1].channel = 0;
        let r: Vec<Vec<f32>> = vec![vec![0.8; 4], vec![0.7; 4]];
        let mut out = Vec::new();
        mix(&cfg.shakers, 0, 2, &r, 4, &mut out);
        assert_eq!(out, vec![1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
    }

    /// Peak of a steady tone at `hz` through one shaker's chain.
    fn tone_peak(s: &crate::shaker::config::Shaker, hz: f32) -> f32 {
        let mut cfg = Config::default();
        cfg.shakers = vec![s.clone()];
        let mut syn = Synth::new();
        let mut bufs = Vec::new();
        let mut f = freqs(&cfg, 0.0, hz);
        f[EffectId::Road.index()] = hz;
        let t = route(&targets(EffectId::Road, [0.5; 4]), &cfg, None);
        syn.render(&t, &f, 1.0, &cfg.shakers, 48_000, &mut bufs);
        // Skip the first half second (attack, filter settling).
        bufs[0][24_000..].iter().fold(0.0f32, |m, v| m.max(v.abs()))
    }

    #[test]
    fn per_shaker_filters_gain_and_polarity() {
        let plain = crate::shaker::config::Shaker::new("s", 0, 0, Position::All);
        let flat = tone_peak(&plain, 30.0);
        assert!((flat - 0.45).abs() < 0.02, "{flat}"); // road gain 90 % × 0.5
        // High-pass at 60 Hz: a 30 Hz tone drops by well over half; 120 Hz hardly.
        let hp = crate::shaker::config::Shaker { low_cut: 60.0, ..plain.clone() };
        assert!(tone_peak(&hp, 30.0) < flat * 0.35, "{}", tone_peak(&hp, 30.0));
        assert!(tone_peak(&hp, 120.0) > flat * 0.9);
        // Low-pass at 40 Hz: 80 Hz drops, 20 Hz passes.
        let lp = crate::shaker::config::Shaker { high_cut: 40.0, ..plain.clone() };
        assert!(tone_peak(&lp, 80.0) < flat * 0.35);
        assert!(tone_peak(&lp, 20.0) > flat * 0.9);
        // Shaker gain halves it.
        let half = crate::shaker::config::Shaker { gain: 50.0, ..plain.clone() };
        assert!((tone_peak(&half, 30.0) - flat / 2.0).abs() < 0.02);
        // Polarity: the same samples, negated.
        let mut cfg = Config::default();
        let inv = crate::shaker::config::Shaker { invert: true, ..plain.clone() };
        cfg.shakers = vec![plain, inv];
        let mut syn = Synth::new();
        let mut bufs = Vec::new();
        let t = route(&targets(EffectId::Road, [0.5; 4]), &cfg, None);
        syn.render(&t, &freqs(&cfg, 0.0, 40.0), 1.0, &cfg.shakers, 2000, &mut bufs);
        assert!(bufs[0].iter().zip(&bufs[1]).all(|(a, b)| *a == -*b) && bufs[0].iter().any(|&v| v != 0.0));
    }

    #[test]
    fn render_silence_and_mute() {
        let cfg = Config::default();
        let mut s = Synth::new();
        let mut bufs = Vec::new();
        let peak = s.render(&route(&Targets::default(), &cfg, None), &freqs(&cfg, 0.0, 40.0), 1.0, &cfg.shakers, 480, &mut bufs);
        assert!(bufs.iter().flatten().all(|&v| v == 0.0));
        assert_eq!(peak, vec![0.0, 0.0]);
        let t = route(&targets(EffectId::Slip, [1.0; 4]), &cfg, None);
        let peak = s.render(&t, &freqs(&cfg, 0.0, 40.0), 0.35, &cfg.shakers, 4800, &mut bufs);
        assert!(peak[0] > 0.15 && peak[0] <= 0.35, "{peak:?}");
        assert!(s.effect_levels()[EffectId::Slip.index()] > 0.45);
        let peak = s.render(&t, &freqs(&cfg, 0.0, 40.0), 0.0, &cfg.shakers, 4800, &mut bufs);
        assert_eq!(peak, vec![0.0, 0.0]);
    }

    #[test]
    fn limiter_and_engine_pitch() {
        assert_eq!(soft_clip(0.3), 0.3);
        assert!(soft_clip(5.0) <= 1.0 && soft_clip(5.0) > 0.99);
        assert_eq!(soft_clip(-0.7), -soft_clip(0.7));
        let cfg = Config::default();
        assert_eq!(freqs(&cfg, 0.0, 40.0)[EffectId::Engine.index()], 34.0);
        assert_eq!(freqs(&cfg, 1.0, 40.0)[EffectId::Engine.index()], 34.0 + ENGINE_SPAN_HZ);
        assert_eq!(freqs(&cfg, 1.0, 55.0)[EffectId::Gear.index()], 44.0);
        assert_eq!(freqs(&cfg, 1.0, 55.0)[SWEEP_SLOT], 55.0);
    }
}
