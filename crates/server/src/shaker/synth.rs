//! Effect amplitudes → interleaved samples, one sine per effect, routed to
//! output channels by position.

use super::config::{Config, EffectId, Position};
use super::effects::Targets;
use std::f64::consts::TAU;

pub const RATE: u32 = 48_000;
pub const MAX_CHANNELS: usize = 8;
/// The engine tone rises this many Hz from idle to the limiter.
pub const ENGINE_SPAN_HZ: f32 = 40.0;
/// Test tone for a position (checks which shaker is where).
pub const POSITION_TEST_HZ: f32 = 40.0;
pub const POSITION_TEST_LEVEL: f32 = 0.6;
const SLOTS: usize = 10; // 9 effects + the position test tone
const ATTACK_S: f32 = 0.003;
const RELEASE_S: f32 = 0.015;

/// Per effect slot and channel: target amplitude (gain applied, before master).
pub type ChannelTargets = [[f32; MAX_CHANNELS]; SLOTS];

/// Route corner amplitudes to output channels: each effect's front/rear mix,
/// then each channel plays the strongest corner of its position. `mono` puts
/// every corner on every channel. `test_position` adds the position test tone.
pub fn route(t: &Targets, cfg: &Config, test_position: Option<Position>) -> ChannelTargets {
    let mut out = [[0.0; MAX_CHANNELS]; SLOTS];
    for e in cfg.effects.iter().filter(|e| e.on && e.gain > 0.0) {
        let [wf, wr] = e.axle_weights();
        let c = t.get(e.id);
        let corner = [c[0] * wf, c[1] * wf, c[2] * wr, c[3] * wr];
        for (ch, pos) in cfg.channels.iter().enumerate().take(MAX_CHANNELS) {
            let a = if cfg.mono { corner.iter().cloned().fold(0.0, f32::max) } else { pos.corners().iter().map(|&i| corner[i]).fold(0.0, f32::max) };
            out[e.id.index()][ch] = a * e.gain / 100.0;
        }
    }
    if let Some(p) = test_position {
        for (ch, pos) in cfg.channels.iter().enumerate().take(MAX_CHANNELS) {
            if cfg.mono || *pos == p {
                out[SLOTS - 1][ch] = POSITION_TEST_LEVEL;
            }
        }
    }
    out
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

pub struct Synth {
    phase: [f64; SLOTS],
    amp: ChannelTargets,
    attack: f32,
    release: f32,
}

impl Default for Synth {
    fn default() -> Self {
        let k = |tau: f32| 1.0 - (-1.0 / (tau * RATE as f32)).exp();
        Synth { phase: [0.0; SLOTS], amp: [[0.0; MAX_CHANNELS]; SLOTS], attack: k(ATTACK_S), release: k(RELEASE_S) }
    }
}

impl Synth {
    /// Fill `out` (interleaved, `channels` wide). Returns the peak per channel.
    pub fn render(&mut self, target: &ChannelTargets, freqs: &[f32; SLOTS], volume: f32, channels: usize, out: &mut [f32]) -> [f32; MAX_CHANNELS] {
        let channels = channels.min(MAX_CHANNELS);
        let mut peak = [0.0f32; MAX_CHANNELS];
        for frame in out.chunks_exact_mut(channels) {
            let mut s = [0.0f32; MAX_CHANNELS];
            for slot in 0..SLOTS {
                let wave = self.phase[slot].sin() as f32;
                self.phase[slot] = (self.phase[slot] + TAU * freqs[slot] as f64 / RATE as f64) % TAU;
                for ch in 0..channels {
                    let goal = target[slot][ch];
                    let a = &mut self.amp[slot][ch];
                    *a += (goal - *a) * if goal > *a { self.attack } else { self.release };
                    if goal == 0.0 && *a < 1e-6 {
                        *a = 0.0; // no denormals while fading out
                    }
                    s[ch] += *a * wave;
                }
            }
            for ch in 0..channels {
                let v = soft_clip(s[ch]) * volume;
                frame[ch] = v;
                peak[ch] = peak[ch].max(v.abs());
            }
        }
        peak
    }

    /// Current amplitude per effect (max over channels), for the page's meters.
    pub fn effect_levels(&self) -> [f32; 9] {
        let mut l = [0.0; 9];
        for (i, v) in l.iter_mut().enumerate() {
            *v = self.amp[i].iter().cloned().fold(0.0, f32::max);
        }
        l
    }
}

/// Tone per slot: each effect's configured Hz, the engine's rising with rpm.
pub fn freqs(cfg: &Config, rpm_frac: f32) -> [f32; SLOTS] {
    let mut f = [POSITION_TEST_HZ; SLOTS];
    for e in &cfg.effects {
        f[e.id.index()] = if e.id == EffectId::Engine { e.freq + rpm_frac * ENGINE_SPAN_HZ } else { e.freq };
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(id: EffectId, corners: [f32; 4]) -> Targets {
        let mut t = Targets::default();
        t.amp[id.index()] = corners;
        t
    }

    #[test]
    fn routes_by_position_and_mix() {
        let cfg = Config::default(); // left = front, right = rear
        // Slip at the front-left only: the pedal shaker, not the seat.
        let r = route(&targets(EffectId::Slip, [1.0, 0.0, 0.0, 0.0]), &cfg, None);
        assert_eq!(r[EffectId::Slip.index()][0], 0.5); // gain 50
        assert_eq!(r[EffectId::Slip.index()][1], 0.0);
        // Engine is rear only in the defaults, but off: nothing.
        let r = route(&targets(EffectId::Engine, [1.0; 4]), &cfg, None);
        assert_eq!(r[EffectId::Engine.index()][..2], [0.0, 0.0]);
        let mut on = cfg.clone();
        on.effects[EffectId::Engine.index()].on = true;
        let r = route(&targets(EffectId::Engine, [1.0; 4]), &on, None);
        assert_eq!(r[EffectId::Engine.index()][..2], [0.0, 0.2]);
        // Lock-up leans front (70 %): front full, rear at 60 %.
        let r = route(&targets(EffectId::Lockup, [1.0; 4]), &cfg, None);
        let l = r[EffectId::Lockup.index()];
        assert!((l[0] - 0.5).abs() < 1e-6 && (l[1] - 0.3).abs() < 1e-6, "{l:?}");
    }

    #[test]
    fn mono_and_swapped_and_corner_channels() {
        let mut cfg = Config::default();
        cfg.mono = true;
        let r = route(&targets(EffectId::Slip, [0.0, 0.0, 1.0, 0.0]), &cfg, None);
        assert_eq!(r[EffectId::Slip.index()][..2], [0.5, 0.5]);
        // Wired the other way round: rear on the left.
        cfg.mono = false;
        cfg.channels = vec![Position::Rear, Position::Front];
        let r = route(&targets(EffectId::Slip, [0.0, 0.0, 1.0, 0.0]), &cfg, None);
        assert_eq!(r[EffectId::Slip.index()][..2], [0.5, 0.0]);
        // Four corner shakers.
        cfg.channels = vec![Position::Fl, Position::Fr, Position::Rl, Position::Rr];
        let r = route(&targets(EffectId::Slip, [0.0, 0.0, 1.0, 0.0]), &cfg, None);
        assert_eq!(r[EffectId::Slip.index()][..4], [0.0, 0.0, 0.5, 0.0]);
    }

    #[test]
    fn position_test_plays_only_there() {
        let cfg = Config::default();
        let r = route(&Targets::default(), &cfg, Some(Position::Rear));
        assert_eq!(r[SLOTS - 1][..2], [0.0, POSITION_TEST_LEVEL]);
    }

    #[test]
    fn render_silence_and_tone() {
        let cfg = Config::default();
        let mut s = Synth::default();
        let mut buf = vec![1.0f32; 2 * 480];
        let peak = s.render(&route(&Targets::default(), &cfg, None), &freqs(&cfg, 0.0), 1.0, 2, &mut buf);
        assert!(buf.iter().all(|&v| v == 0.0));
        assert_eq!(peak[..2], [0.0, 0.0]);
        // 100 ms of a front-only effect: left moves, right stays silent.
        let t = route(&targets(EffectId::Slip, [1.0, 1.0, 0.0, 0.0]), &cfg, None);
        let mut buf = vec![0.0f32; 2 * 4800];
        let peak = s.render(&t, &freqs(&cfg, 0.0), 0.35, 2, &mut buf);
        assert!(peak[0] > 0.15 && peak[0] <= 0.35, "{peak:?}");
        assert_eq!(peak[1], 0.0);
        assert!(s.effect_levels()[EffectId::Slip.index()] > 0.45);
        // Muted (volume 0): silence whatever plays.
        let peak = s.render(&t, &freqs(&cfg, 0.0), 0.0, 2, &mut buf);
        assert_eq!(peak[0], 0.0);
    }

    #[test]
    fn limiter_and_engine_pitch() {
        assert_eq!(soft_clip(0.3), 0.3);
        assert!(soft_clip(5.0) <= 1.0 && soft_clip(5.0) > 0.99);
        assert_eq!(soft_clip(-0.7), -soft_clip(0.7));
        let cfg = Config::default();
        assert_eq!(freqs(&cfg, 0.0)[EffectId::Engine.index()], 34.0);
        assert_eq!(freqs(&cfg, 1.0)[EffectId::Engine.index()], 34.0 + ENGINE_SPAN_HZ);
        assert_eq!(freqs(&cfg, 1.0)[EffectId::Gear.index()], 44.0);
    }
}
