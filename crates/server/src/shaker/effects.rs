//! Telemetry → effect amplitudes. Pure: every physics frame goes through
//! `Analyzer::step`, which returns how strongly each effect should play at each
//! corner (0–1, before the user's gain). The synthesizer turns that into sound.

use super::config::{EffectId, FL, FR, RL, RR};
use crate::ac::{f32_at, i32_at};
use crate::acc::{self, Vibrations};
use laptrace_proto::Game;

/// The physics fields the shaker uses. Offsets are AC's SharedFileOut.h
/// (pack 4), which ACC and EVO share up to @588.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    /// Arrival time, seconds.
    pub t: f64,
    /// Graphics status is 2 (driving, not paused or in a replay).
    pub live: bool,
    pub rpm: f32,
    pub max_rpm: f32,
    pub gas: f32,
    pub brake: f32,
    /// AC encoding: 0 = R, 1 = N, 2 = first.
    pub gear_raw: i32,
    pub speed_kmh: f32,
    /// accG @44: x lateral, y vertical, z longitudinal (G).
    pub acc_g: [f32; 3],
    /// wheelSlip[4] @56 (FL, FR, RL, RR).
    pub wheel_slip: [f32; 4],
    /// suspensionTravel[4] @184, metres.
    pub susp: [f32; 4],
    /// AC: `abs` @252 / `tc` @204 are the ABS / TC slip-ratio limits (0 = off).
    pub abs_limit: f32,
    pub tc_limit: f32,
    /// ACC/EVO: absInAction @676 / tcInAction @672 (ints). AC has none, so activity is inferred.
    pub abs_in_action: Option<f32>,
    pub tc_in_action: Option<f32>,
    /// ACC/EVO: the game's own vibration channels @784–796. AC has none.
    pub vib: Option<Vibrations>,
}

impl Frame {
    pub fn decode(game: Game, b: &[u8], t: f64, live: bool, max_rpm: Option<i32>) -> Option<Frame> {
        let v3 = |off| Some([f32_at(b, off)?, f32_at(b, off + 4)?, f32_at(b, off + 8)?]);
        let v4 = |off| Some([f32_at(b, off)?, f32_at(b, off + 4)?, f32_at(b, off + 8)?, f32_at(b, off + 12)?]);
        let acc_like = matches!(game, Game::Acc | Game::Evo | Game::Rally);
        Some(Frame {
            t,
            live,
            gas: f32_at(b, 4)?,
            brake: f32_at(b, 8)?,
            gear_raw: i32_at(b, 16)?,
            rpm: i32_at(b, 20)? as f32,
            speed_kmh: f32_at(b, 28)?,
            acc_g: v3(44)?,
            wheel_slip: v4(56)?,
            susp: v4(184)?,
            tc_limit: f32_at(b, 204)?,
            abs_limit: f32_at(b, 252)?,
            max_rpm: max_rpm.unwrap_or(0) as f32,
            tc_in_action: if acc_like { i32_at(b, acc::phys_off::TC_IN_ACTION).map(|v| v as f32) } else { None },
            abs_in_action: if acc_like { i32_at(b, acc::phys_off::ABS_IN_ACTION).map(|v| v as f32) } else { None },
            vib: if acc_like { acc::vibrations(b) } else { None },
        })
    }
}

/// Per effect (in `EffectId::ALL` order), per corner FL, FR, RL, RR: 0–1.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Targets {
    pub amp: [[f32; 4]; 9],
    /// rpm / max rpm, for the engine tone's pitch.
    pub rpm_frac: f32,
}

impl Targets {
    pub fn get(&self, id: EffectId) -> [f32; 4] {
        self.amp[id.index()]
    }
    fn set_all(&mut self, id: EffectId, v: f32) {
        self.amp[id.index()] = [v; 4];
    }
    #[cfg(test)]
    pub fn is_silent(&self) -> bool {
        self.amp.iter().flatten().all(|&a| a <= 0.0)
    }
}

// Thresholds: (dead zone, full scale). First guesses, to be tuned by feel.
/// Suspension velocity, m/s.
pub const BUMP: (f32, f32) = (0.02, 0.4);
/// AC: one-sided high-frequency suspension movement (RMS difference, m).
/// Was (0.0005, 0.004): on Kyalami it peaked at 0.71 on kerbs (issue #41), too
/// close to road texture to feel.
pub const KERB: (f32, f32) = (0.0002, 0.0025);
// The game's vibration channels are signed waveforms, not levels (live EVO,
// Kyalami, 2026-11-29): kerbVibration swings about ±0.3 on red-and-white kerbs
// and ±0.1 on flat ones and is exactly 0 elsewhere; slipVibrations up to ±0.7
// in a slide; absVibrations jumps to ±1 in bursts while absInAction stays 0.
// The shaker follows their envelope.
/// Envelope of `kerbVibration` → kerb strength.
pub const KERB_VIB: (f32, f32) = (0.02, 0.25);
/// Envelope of `slipVibrations` → slip strength.
pub const SLIP_VIB: (f32, f32) = (0.05, 0.5);
/// |absVibrations| above this counts as ABS working, for ABS_VIB_HOLD_S.
pub const ABS_VIB_ON: f32 = 0.5;
pub const ABS_VIB_HOLD_S: f64 = 0.2;
/// Envelope follower decay, seconds.
pub const VIB_ENV_S: f32 = 0.05;
/// A kerb hit fades over this long rather than stopping with the last frame,
/// so a short strike is still felt.
pub const KERB_HOLD_S: f32 = 0.15;
/// Kerb rumble: the tone is chopped at a rate that follows speed (as the car
/// crosses the stripes), dropping to this level between pulses.
pub const KERB_PULSE_LOW: f32 = 0.2;
/// Pulse rate the test button plays (as at 120 km/h).
pub const KERB_TEST_KMH: f32 = 120.0;
/// wheelSlip while not braking.
pub const SLIP: (f32, f32) = (0.3, 1.5);
/// wheelSlip under braking.
pub const LOCK: (f32, f32) = (0.3, 1.5);
/// Horizontal acceleration change between two physics frames, G.
pub const IMPACT: (f32, f32) = (0.5, 3.0);
/// AC only: slip above which a braking/accelerating car counts as ABS/TC working.
pub const ABS_SLIP: f32 = 0.4;
pub const TC_SLIP: f32 = 0.4;
pub const GEAR_PULSE_S: f64 = 0.08;
pub const IMPACT_PULSE_S: f64 = 0.15;
/// ABS/TC pulse train: period and on-time, seconds.
pub const PULSE_PERIOD_S: f64 = 0.12;
pub const PULSE_ON_S: f64 = 0.06;

pub fn ramp(x: f32, (dead, full): (f32, f32)) -> f32 {
    ((x - dead) / (full - dead)).clamp(0.0, 1.0)
}

/// 0 when crawling, 1 from 20 km/h: no texture or slip in the pits.
pub fn speed_gate(kmh: f32) -> f32 {
    ((kmh - 5.0) / 15.0).clamp(0.0, 1.0)
}

/// One-pole low-pass step with time constant `tau` seconds.
fn lowpass(prev: f32, x: f32, dt: f32, tau: f32) -> f32 {
    prev + (x - prev) * (dt / (tau + dt))
}

/// Engine tone level from rpm fraction and throttle; 0 when the engine is off.
pub fn engine_level(rpm: f32, rpm_frac: f32, gas: f32) -> f32 {
    if rpm < 100.0 {
        return 0.0;
    }
    (0.25 + 0.75 * rpm_frac) * (0.5 + 0.5 * gas.clamp(0.0, 1.0))
}

/// Kerb pulses per second at a speed: 8 Hz slow, up to 18 Hz from ~145 km/h.
pub fn kerb_pulse_hz(kmh: f32) -> f32 {
    (kmh / 8.0).clamp(8.0, 18.0)
}

/// Kerb rumble gate at a pulse phase (cycles): full for the first half of each pulse.
pub fn kerb_gate(phase: f64) -> f32 {
    if phase.rem_euclid(1.0) < 0.5 { 1.0 } else { KERB_PULSE_LOW }
}

/// Spread one whole-car level over the corners by how much each corner shows
/// it (`weights`, any scale): the strongest corner gets it all, the others at
/// least 30 %; all of it everywhere when no corner shows anything.
fn spread(level: f32, weights: [f32; 4], floor: f32) -> [f32; 4] {
    let m = weights.iter().cloned().fold(0.0, f32::max);
    weights.map(|w| if m > floor { level * (w / m).max(0.3) } else { level })
}

/// Pulsed on/off gate for ABS and TC.
pub fn pulse_gate(t: f64, since: f64) -> f32 {
    if (t - since).rem_euclid(PULSE_PERIOD_S) < PULSE_ON_S { 1.0 } else { 0.0 }
}

#[derive(Default)]
pub struct Analyzer {
    prev: Option<Frame>,
    susp_vel: [f32; 4],
    susp_lp: [f32; 4],
    hf_energy: [f32; 4],
    last_gear: Option<i32>,
    gear_until: f64,
    impact_until: f64,
    impact_level: f32,
    abs_since: Option<f64>,
    tc_since: Option<f64>,
    kerb_hold: [f32; 4],
    kerb_phase: f64,
    /// The game has sent a non-zero kerb / slip vibration: trust its channel
    /// from then on (a game that leaves it at 0 keeps the suspension estimate).
    game_kerb: bool,
    game_slip: bool,
    kerb_env: f32,
    slip_env: f32,
    abs_vib_until: f64,
}

impl Analyzer {
    pub fn step(&mut self, f: &Frame) -> Targets {
        let mut out = Targets::default();
        let prev = self.prev.replace(f.clone());
        if !f.live {
            *self = Analyzer { prev: Some(f.clone()), game_kerb: self.game_kerb, game_slip: self.game_slip, ..Analyzer::default() };
            return out;
        }
        // A gap (pause, reconnect) restarts the filters rather than reading a jump as a bump.
        let prev = prev.filter(|p| p.live && f.t > p.t && f.t - p.t < 0.1);
        let Some(p) = prev else {
            self.susp_lp = f.susp;
            self.susp_vel = [0.0; 4];
            self.hf_energy = [0.0; 4];
            self.kerb_hold = [0.0; 4];
            self.last_gear = Some(f.gear_raw);
            return out;
        };
        let dt = (f.t - p.t) as f32;
        let gate = speed_gate(f.speed_kmh);

        // Engine.
        let max_rpm = if f.max_rpm > 0.0 { f.max_rpm } else { 8000.0 };
        out.rpm_frac = (f.rpm / max_rpm).clamp(0.0, 1.0);
        out.set_all(EffectId::Engine, engine_level(f.rpm, out.rpm_frac, f.gas));

        // Gear kick: a new forward gear or reverse; shifts into neutral are ignored.
        if f.gear_raw != 1 {
            if self.last_gear.is_some_and(|g| g != f.gear_raw) {
                self.gear_until = f.t + GEAR_PULSE_S;
            }
            self.last_gear = Some(f.gear_raw);
        }
        if f.t < self.gear_until {
            out.set_all(EffectId::Gear, 1.0);
        }

        // Road: suspension velocity per corner. Kerbs: the game's kerbVibration
        // (ACC/EVO) spread over the corners that buzz most, else high-frequency
        // movement on one side of an axle more than the other (AC).
        let mut rms = [0.0f32; 4];
        for i in 0..4 {
            let v = (f.susp[i] - p.susp[i]) / dt;
            self.susp_vel[i] = lowpass(self.susp_vel[i], v, dt, 0.01);
            self.susp_lp[i] = lowpass(self.susp_lp[i], f.susp[i], dt, 0.04);
            let hf = f.susp[i] - self.susp_lp[i];
            self.hf_energy[i] = lowpass(self.hf_energy[i], hf * hf, dt, 0.05);
            rms[i] = self.hf_energy[i].sqrt();
        }
        let mirror = [FR, FL, RR, RL];
        for i in 0..4 {
            out.amp[EffectId::Road.index()][i] = ramp(self.susp_vel[i].abs(), BUMP) * gate;
        }
        let vib = f.vib.unwrap_or_default();
        self.game_kerb |= vib.kerb != 0.0;
        self.game_slip |= vib.slip != 0.0;
        let decay = (-dt / VIB_ENV_S).exp();
        self.kerb_env = vib.kerb.abs().max(self.kerb_env * decay);
        self.slip_env = vib.slip.abs().max(self.slip_env * decay);
        if vib.abs.abs() > ABS_VIB_ON {
            self.abs_vib_until = f.t + ABS_VIB_HOLD_S;
        }
        let kerb: [f32; 4] = if self.game_kerb {
            spread(ramp(self.kerb_env, KERB_VIB) * gate, rms, KERB.0)
        } else {
            std::array::from_fn(|i| ramp(rms[i] - rms[mirror[i]], KERB) * gate)
        };
        // Held so a short strike is felt, then chopped into a rumble.
        self.kerb_phase = (self.kerb_phase + dt as f64 * kerb_pulse_hz(f.speed_kmh) as f64).rem_euclid(1.0);
        let chop = kerb_gate(self.kerb_phase);
        for i in 0..4 {
            self.kerb_hold[i] = kerb[i].max(self.kerb_hold[i] - dt / KERB_HOLD_S);
            out.amp[EffectId::Kerbs.index()][i] = self.kerb_hold[i] * chop;
        }

        // Slip (not braking) and lock-up (braking), per corner. ACC/EVO: the
        // game's slipVibrations, spread over the wheels that slip most.
        let braking = f.brake > 0.1;
        let slips = f.wheel_slip.map(f32::abs);
        let game_slip = spread(ramp(self.slip_env, SLIP_VIB), slips, 0.05);
        for i in 0..4 {
            let s = slips[i];
            if braking {
                out.amp[EffectId::Lockup.index()][i] = ramp(s, LOCK) * gate;
            } else if self.game_slip {
                out.amp[EffectId::Slip.index()][i] = game_slip[i] * gate;
            } else {
                out.amp[EffectId::Slip.index()][i] = ramp(s, SLIP) * gate;
            }
        }

        // ABS / TC: the game's flag or ABS vibration when it has them, else
        // inferred from slip.
        let front_slip = f.wheel_slip[FL].abs().max(f.wheel_slip[FR].abs());
        let rear_slip = f.wheel_slip[RL].abs().max(f.wheel_slip[RR].abs());
        let abs_on = match f.abs_in_action {
            Some(v) => v > 0.0 || f.t < self.abs_vib_until,
            None => f.abs_limit > 0.0 && braking && f.wheel_slip.iter().any(|s| s.abs() > ABS_SLIP),
        } && f.speed_kmh > 5.0;
        let tc_on = match f.tc_in_action {
            Some(v) => v > 0.0,
            None => f.tc_limit > 0.0 && f.gas > 0.2 && rear_slip > TC_SLIP.max(front_slip),
        } && f.speed_kmh > 2.0;
        for (on, since, id) in [(abs_on, &mut self.abs_since, EffectId::Abs), (tc_on, &mut self.tc_since, EffectId::Tc)] {
            if on {
                let s = *since.get_or_insert(f.t);
                out.set_all(id, pulse_gate(f.t, s));
            } else {
                *since = None;
            }
        }

        // Impact: a sudden change in horizontal acceleration (vertical is left to kerbs/road).
        let jolt = ((f.acc_g[0] - p.acc_g[0]).powi(2) + (f.acc_g[2] - p.acc_g[2]).powi(2)).sqrt();
        let hit = ramp(jolt, IMPACT);
        if hit > 0.0 {
            self.impact_level = if f.t < self.impact_until { self.impact_level.max(hit) } else { hit };
            self.impact_until = f.t + IMPACT_PULSE_S;
        }
        if f.t < self.impact_until {
            let left = ((self.impact_until - f.t) / IMPACT_PULSE_S) as f32;
            out.set_all(EffectId::Impact, self.impact_level * left);
        }
        out
    }
}

/// What a test button plays: the effect at full strength for `elapsed` seconds
/// into the test (pulse effects as three kicks, kerbs as their rumble), or None
/// when the test is over.
pub fn test_targets(id: EffectId, elapsed: f64) -> Option<Targets> {
    let mut t = Targets { rpm_frac: (elapsed / 1.2).min(1.0) as f32, ..Targets::default() };
    let level = match id {
        EffectId::Gear | EffectId::Impact => {
            if elapsed >= 0.9 {
                return None;
            }
            let k = elapsed.rem_euclid(0.3);
            if id == EffectId::Gear { (k < GEAR_PULSE_S) as u8 as f32 } else if k < IMPACT_PULSE_S { (1.0 - k / IMPACT_PULSE_S) as f32 } else { 0.0 }
        }
        EffectId::Abs | EffectId::Tc => {
            if elapsed >= 1.0 {
                return None;
            }
            pulse_gate(elapsed, 0.0)
        }
        EffectId::Kerbs => {
            if elapsed >= 1.2 {
                return None;
            }
            kerb_gate(elapsed * kerb_pulse_hz(KERB_TEST_KMH) as f64)
        }
        _ => {
            if elapsed >= 1.2 {
                return None;
            }
            1.0
        }
    };
    t.set_all(id, level);
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(t: f64) -> Frame {
        Frame { t, live: true, rpm: 4000.0, max_rpm: 8000.0, gas: 0.5, gear_raw: 3, speed_kmh: 100.0, ..Frame::default() }
    }

    /// Feed frames at 333 Hz, returning the last targets.
    fn run(a: &mut Analyzer, frames: impl IntoIterator<Item = Frame>) -> Targets {
        let mut last = Targets::default();
        for f in frames {
            last = a.step(&f);
        }
        last
    }

    #[test]
    fn silent_when_not_live() {
        let mut a = Analyzer::default();
        let mut f = frame(0.0);
        f.live = false;
        f.wheel_slip = [5.0; 4];
        assert!(a.step(&f).is_silent());
        f.t = 0.003;
        assert!(a.step(&f).is_silent());
    }

    #[test]
    fn engine_tracks_rpm_and_throttle() {
        assert_eq!(engine_level(0.0, 0.0, 1.0), 0.0);
        assert!(engine_level(8000.0, 1.0, 1.0) > engine_level(2000.0, 0.25, 1.0));
        assert!(engine_level(4000.0, 0.5, 1.0) > engine_level(4000.0, 0.5, 0.0));
        assert_eq!(engine_level(8000.0, 1.0, 1.0), 1.0);
        let mut a = Analyzer::default();
        let t = run(&mut a, (0..3).map(|i| frame(i as f64 * 0.003)));
        assert_eq!(t.rpm_frac, 0.5);
        assert!(t.get(EffectId::Engine)[RL] > 0.0);
    }

    #[test]
    fn gear_kick_on_shift_not_on_neutral() {
        let mut a = Analyzer::default();
        let dt = 0.003;
        run(&mut a, (0..5).map(|i| frame(i as f64 * dt)));
        // Into neutral: nothing.
        let mut n = frame(5.0 * dt);
        n.gear_raw = 1;
        assert_eq!(a.step(&n).get(EffectId::Gear), [0.0; 4]);
        // Back into the same gear from neutral: nothing either.
        let mut same = frame(6.0 * dt);
        same.gear_raw = 3;
        assert_eq!(a.step(&same).get(EffectId::Gear), [0.0; 4]);
        // Up a gear: a kick for 80 ms, then quiet.
        let mut up = frame(7.0 * dt);
        up.gear_raw = 4;
        assert_eq!(a.step(&up).get(EffectId::Gear), [1.0; 4]);
        let mut later = up.clone();
        later.t += 0.05;
        assert_eq!(a.step(&later).get(EffectId::Gear), [1.0; 4]);
        later.t += 0.05;
        assert_eq!(a.step(&later).get(EffectId::Gear), [0.0; 4]);
    }

    /// Per corner, the strongest value of `id` over the last `n` targets.
    fn peak(ts: &[Targets], id: EffectId, n: usize) -> [f32; 4] {
        ts[ts.len() - n..].iter().fold([0.0; 4], |m, t| std::array::from_fn(|i| m[i].max(t.get(id)[i])))
    }

    fn all(a: &mut Analyzer, frames: impl IntoIterator<Item = Frame>) -> Vec<Targets> {
        frames.into_iter().map(|f| a.step(&f)).collect()
    }

    /// Left wheels buzz ±`mm` at ~170 Hz (alternate 333 Hz frames); right wheels steady.
    fn left_buzz(i: usize, mm: f32) -> Frame {
        let mut f = frame(i as f64 * 0.003);
        let s = if i % 2 == 0 { mm / 1000.0 } else { -mm / 1000.0 };
        f.susp = [0.05 + s, 0.05, 0.05 + s, 0.05];
        f
    }

    #[test]
    fn kerb_is_one_sided_and_road_follows_suspension_velocity() {
        let mut a = Analyzer::default();
        let ts = all(&mut a, (0..200).map(|i| left_buzz(i, 3.0)));
        let t = ts.last().unwrap().clone();
        let k = peak(&ts, EffectId::Kerbs, 40);
        assert!(k[FL] > 0.9 && k[RL] > 0.9, "{k:?}");
        assert_eq!((k[FR], k[RR]), (0.0, 0.0));
        let r = t.get(EffectId::Road);
        assert!(r[FL] > 0.0 && r[FR] == 0.0, "{r:?}");

        // The same buzz on both sides is road, not kerb.
        let mut a = Analyzer::default();
        let t = run(
            &mut a,
            (0..200).map(|i| {
                let mut f = frame(i as f64 * 0.003);
                let s = if i % 2 == 0 { 0.003 } else { -0.003 };
                f.susp = [0.05 + s; 4];
                f
            }),
        );
        assert_eq!(t.get(EffectId::Kerbs), [0.0; 4]);
        assert!(t.get(EffectId::Road).iter().all(|&v| v > 0.0));
    }

    #[test]
    fn ac_kerb_threshold_catches_a_light_kerb() {
        // ±0.6 mm on one side: under the old dead zone (0.5 mm RMS difference
        // after filtering), clearly felt now.
        let mut a = Analyzer::default();
        let ts = all(&mut a, (0..200).map(|i| left_buzz(i, 0.6)));
        let k = peak(&ts, EffectId::Kerbs, 40);
        assert!(k[FL] > 0.1, "{k:?}");
        assert_eq!(k[FR], 0.0);
    }

    #[test]
    fn kerb_rumble_pulses_with_speed_and_holds_after_a_strike() {
        let mut a = Analyzer::default();
        let ts = all(&mut a, (0..333).map(|i| left_buzz(i, 3.0)));
        // One second at 100 km/h: chopped at 12.5 Hz between full and the low level.
        let fl: Vec<f32> = ts[100..].iter().map(|t| t.get(EffectId::Kerbs)[FL]).collect();
        let hi = fl.iter().filter(|&&v| v > 0.9).count();
        let lo = fl.iter().filter(|&&v| v > 0.0 && v < KERB_PULSE_LOW + 0.01).count();
        assert!(hi > 80 && lo > 80, "hi {hi} lo {lo}");
        let rises = fl.windows(2).filter(|w| w[0] < 0.5 && w[1] > 0.5).count();
        assert!((8..=11).contains(&rises), "{rises} pulses in 0.7 s at {} Hz", kerb_pulse_hz(100.0));
        assert!(kerb_pulse_hz(200.0) > kerb_pulse_hz(100.0) && kerb_pulse_hz(20.0) == 8.0);

        // A 9 ms strike (the game's channel, no filter lag): still felt 60–140 ms
        // later, gone after KERB_HOLD_S.
        let mut a = Analyzer::default();
        let ts = all(
            &mut a,
            (0..120).map(|i| {
                let kerb = if (1..4).contains(&i) { 0.3 } else { 0.0 };
                Frame { vib: Some(Vibrations { kerb, ..Default::default() }), ..frame(i as f64 * 0.003) }
            }),
        );
        let hold = |from: usize, to: usize| ts[from..to].iter().map(|t| t.get(EffectId::Kerbs)[FL]).fold(0.0, f32::max);
        assert!(hold(24, 51) > 0.2, "{}", hold(24, 51));
        assert_eq!(hold(58, 120), 0.0);
    }

    #[test]
    fn game_kerb_and_slip_vibrations_drive_the_effects() {
        // EVO on a kerb with flat suspension data: the game's channel, all corners.
        let mut a = Analyzer::default();
        let ts = all(
            &mut a,
            (0..100).map(|i| Frame { vib: Some(Vibrations { kerb: 0.3, ..Default::default() }), ..frame(i as f64 * 0.003) }),
        );
        assert_eq!(peak(&ts, EffectId::Kerbs, 40), [1.0; 4]);
        // Buzz on the left: the left corners get it all, the right at least 30 %.
        let ts = all(
            &mut a,
            (100..300).map(|i| Frame { vib: Some(Vibrations { kerb: 0.3, ..Default::default() }), ..left_buzz(i, 3.0) }),
        );
        let k = peak(&ts, EffectId::Kerbs, 40);
        assert!(k[FL] > 0.99 && k[FR] >= 0.29 && k[FR] < 0.9, "{k:?}");
        // Once the game has spoken, its zero means no kerb, whatever the suspension does.
        let ts = all(&mut a, (300..500).map(|i| Frame { vib: Some(Vibrations::default()), ..left_buzz(i, 3.0) }));
        assert_eq!(peak(&ts, EffectId::Kerbs, 40), [0.0; 4]);

        // A game that never fills the channel keeps the suspension estimate.
        let mut a = Analyzer::default();
        let ts = all(&mut a, (0..200).map(|i| Frame { vib: Some(Vibrations::default()), ..left_buzz(i, 3.0) }));
        let k = peak(&ts, EffectId::Kerbs, 40);
        assert!(k[FL] > 0.9 && k[FR] == 0.0, "{k:?}");

        // Slip from slipVibrations, leaning to the wheel that slips.
        let mut a = Analyzer::default();
        let mut f = frame(0.0);
        f.vib = Some(Vibrations { slip: 0.5, ..Default::default() });
        f.wheel_slip = [0.2, 0.05, 0.0, 0.0]; // below SLIP's dead zone on its own
        a.step(&f);
        f.t = 0.003;
        let s = a.step(&f).get(EffectId::Slip);
        assert_eq!(s[FL], 1.0);
        assert!((s[FR] - 0.3).abs() < 1e-6, "{s:?}");
    }

    #[test]
    fn game_kerb_waveform_is_followed_by_its_envelope() {
        // As recorded on EVO: the channel swings ±0.3 around zero on a kerb.
        let mut a = Analyzer::default();
        let wave = [0.05, -0.25, -0.02, 0.28, -0.10, 0.12, -0.18, 0.05, 0.28, -0.02];
        let ts = all(
            &mut a,
            (0..200).map(|i| Frame { vib: Some(Vibrations { kerb: wave[i % wave.len()], ..Default::default() }), ..frame(i as f64 * 0.003) }),
        );
        let k = peak(&ts, EffectId::Kerbs, 40);
        assert_eq!(k, [1.0; 4]);
        // A flat kerb (±0.1) is lighter but felt.
        let mut a = Analyzer::default();
        let ts = all(
            &mut a,
            (0..200).map(|i| Frame { vib: Some(Vibrations { kerb: wave[i % wave.len()] / 3.0, ..Default::default() }), ..frame(i as f64 * 0.003) }),
        );
        let k = peak(&ts, EffectId::Kerbs, 40)[FL];
        assert!(k > 0.2 && k < 0.6, "{k}");
    }

    #[test]
    fn abs_from_game_vibration() {
        // EVO: absInAction stays 0 while absVibrations bursts to ±1.
        let mut a = Analyzer::default();
        let mut f = frame(0.0);
        f.brake = 0.9;
        f.abs_in_action = Some(0.0);
        f.vib = Some(Vibrations { abs: -1.0, ..Default::default() });
        a.step(&f);
        f.t = 0.003;
        f.vib = Some(Vibrations { abs: 1.0, ..Default::default() });
        assert_eq!(a.step(&f).get(EffectId::Abs), [1.0; 4]);
        // Gaps between bursts keep it on; 0.2 s of silence ends it.
        f.vib = Some(Vibrations::default());
        let mut felt = 0.0;
        for t in [0.06, 0.1, 0.13, 0.15, 0.17] {
            f.t = t;
            felt += a.step(&f).get(EffectId::Abs)[FL];
        }
        assert!(felt > 0.0, "still pulsing 100–170 ms after the last burst");
        f.t = 0.25;
        assert_eq!(a.step(&f).get(EffectId::Abs), [0.0; 4]);
    }

    #[test]
    fn slip_and_lockup_split_by_brake() {
        let mut a = Analyzer::default();
        let mut f = frame(0.0);
        f.wheel_slip = [1.5, 0.0, 0.0, 0.0];
        a.step(&f);
        f.t = 0.003;
        let t = a.step(&f);
        assert_eq!(t.get(EffectId::Slip)[FL], 1.0);
        assert_eq!(t.get(EffectId::Lockup)[FL], 0.0);
        f.t = 0.006;
        f.brake = 0.8;
        let t = a.step(&f);
        assert_eq!(t.get(EffectId::Slip)[FL], 0.0);
        assert_eq!(t.get(EffectId::Lockup)[FL], 1.0);
        // Standing still: nothing.
        f.t = 0.009;
        f.speed_kmh = 0.0;
        assert_eq!(a.step(&f).get(EffectId::Lockup), [0.0; 4]);
    }

    #[test]
    fn abs_pulses_from_flag_or_inferred() {
        // ACC/EVO: the game's flag.
        let mut a = Analyzer::default();
        let mut f = frame(0.0);
        f.abs_in_action = Some(1.0);
        a.step(&f);
        f.t = 0.003;
        assert_eq!(a.step(&f).get(EffectId::Abs), [1.0; 4]);
        f.t = 0.003 + PULSE_ON_S + 0.01;
        assert_eq!(a.step(&f).get(EffectId::Abs), [0.0; 4]);
        // AC: ABS on (limit > 0), braking and a wheel slipping.
        let mut a = Analyzer::default();
        let mut f = frame(0.0);
        f.abs_limit = 0.6;
        f.brake = 0.9;
        f.wheel_slip = [0.8, 0.1, 0.1, 0.1];
        a.step(&f);
        f.t = 0.003;
        assert_eq!(a.step(&f).get(EffectId::Abs), [1.0; 4]);
        // ABS off in the car: never.
        f.abs_limit = 0.0;
        f.t = 0.006;
        assert_eq!(a.step(&f).get(EffectId::Abs), [0.0; 4]);
    }

    #[test]
    fn impact_on_sudden_jolt_then_fades() {
        let mut a = Analyzer::default();
        a.step(&frame(0.0));
        a.step(&frame(0.003));
        let mut hit = frame(0.006);
        hit.acc_g = [3.0, 0.0, -2.0];
        let t = a.step(&hit);
        assert!(t.get(EffectId::Impact)[FL] > 0.9);
        let mut after = hit.clone();
        after.t = 0.006 + IMPACT_PULSE_S / 2.0;
        let mid = a.step(&after).get(EffectId::Impact)[FL];
        assert!(mid > 0.3 && mid < 0.7, "{mid}");
        after.t = 0.006 + IMPACT_PULSE_S + 0.01;
        assert_eq!(a.step(&after).get(EffectId::Impact), [0.0; 4]);
        // Ordinary cornering load changes are not impacts.
        let mut a = Analyzer::default();
        let t = run(&mut a, (0..100).map(|i| {
            let mut f = frame(i as f64 * 0.003);
            f.acc_g = [i as f32 * 0.02, 1.0, 0.0];
            f
        }));
        assert_eq!(t.get(EffectId::Impact), [0.0; 4]);
    }

    #[test]
    fn decode_reads_ac_offsets() {
        let mut b = vec![0u8; 800];
        let put = |b: &mut Vec<u8>, off: usize, v: f32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut b, 56, 0.7); // wheelSlip FL
        put(&mut b, 196, 0.09); // suspensionTravel RR
        put(&mut b, 252, 0.5); // abs limit
        b[676..680].copy_from_slice(&1i32.to_le_bytes()); // ACC absInAction (int)
        put(&mut b, 784, 0.25); // ACC kerbVibration
        b[20..24].copy_from_slice(&6500i32.to_le_bytes());
        let ac = Frame::decode(Game::Ac, &b, 1.0, true, Some(8000)).unwrap();
        assert_eq!((ac.wheel_slip[FL], ac.susp[RR], ac.abs_limit, ac.rpm), (0.7, 0.09, 0.5, 6500.0));
        assert_eq!((ac.abs_in_action, ac.vib), (None, None));
        let acc = Frame::decode(Game::Acc, &b, 1.0, true, None).unwrap();
        assert_eq!(acc.abs_in_action, Some(1.0));
        assert_eq!(acc.vib.map(|v| v.kerb), Some(0.25));
        let evo = Frame::decode(Game::Evo, &b, 1.0, true, None).unwrap();
        assert_eq!(evo.vib, acc.vib);
    }

    #[test]
    fn tests_end() {
        assert!(test_targets(EffectId::Gear, 0.01).unwrap().get(EffectId::Gear)[FL] == 1.0);
        assert!(test_targets(EffectId::Gear, 0.2).unwrap().is_silent());
        assert!(test_targets(EffectId::Gear, 1.0).is_none());
        assert!(test_targets(EffectId::Road, 0.5).unwrap().get(EffectId::Road) == [1.0; 4]);
        assert!(test_targets(EffectId::Road, 1.5).is_none());
        // Kerbs: the rumble, not a flat tone.
        let hz = kerb_pulse_hz(KERB_TEST_KMH) as f64;
        assert_eq!(test_targets(EffectId::Kerbs, 0.1 / hz).unwrap().get(EffectId::Kerbs), [1.0; 4]);
        assert_eq!(test_targets(EffectId::Kerbs, 0.7 / hz).unwrap().get(EffectId::Kerbs), [KERB_PULSE_LOW; 4]);
        assert!(test_targets(EffectId::Kerbs, 1.2).is_none());
    }
}
