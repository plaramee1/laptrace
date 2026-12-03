//! Shaker settings: effects, where each output channel sits, master volume.
//! Stored as JSON under the `shaker` key of the settings table.
//!
//! Defaults come from a tuned SimHub ShakeIt profile
//! (`SimHub/PluginsData/Common/ShakeITBassShakersSettingsV2.json`, "Default
//! profile"): global gain 35 %, and per effect its on/off, gain and tone.

use serde::{Deserialize, Serialize};

/// Where a shaker sits. `Front`/`Rear` today (pedals, seat); corners later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    Front,
    Rear,
    Fl,
    Fr,
    Rl,
    Rr,
    /// Channel not used.
    None,
}

/// Corners in telemetry order: FL, FR, RL, RR.
pub const FL: usize = 0;
pub const FR: usize = 1;
pub const RL: usize = 2;
pub const RR: usize = 3;

impl Position {
    /// The corners whose signal this position plays.
    pub fn corners(self) -> &'static [usize] {
        match self {
            Position::Front => &[FL, FR],
            Position::Rear => &[RL, RR],
            Position::Fl => &[FL],
            Position::Fr => &[FR],
            Position::Rl => &[RL],
            Position::Rr => &[RR],
            Position::None => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EffectId {
    Engine,
    Gear,
    Road,
    Kerbs,
    Slip,
    Lockup,
    Abs,
    Tc,
    Impact,
}

impl EffectId {
    pub const ALL: [EffectId; 9] =
        [EffectId::Engine, EffectId::Gear, EffectId::Road, EffectId::Kerbs, EffectId::Slip, EffectId::Lockup, EffectId::Abs, EffectId::Tc, EffectId::Impact];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|e| *e == self).unwrap()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub id: EffectId,
    pub on: bool,
    /// 0–100 %.
    pub gain: f32,
    /// Tone in Hz (engine: the tone at idle; it rises with rpm).
    pub freq: f32,
    /// Share sent to the front: 100 = front only, 0 = rear only, 50 = both at full.
    pub front: f32,
}

impl Effect {
    /// Multipliers for the front and rear corners from the front/rear mix.
    pub fn axle_weights(&self) -> [f32; 2] {
        let f = self.front.clamp(0.0, 100.0);
        [(f / 50.0).min(1.0), ((100.0 - f) / 50.0).min(1.0)]
    }
}

/// Bumped when a default changes in a way saved configs should pick up
/// (see `from_json`). 1: kerbs 44 → 36 Hz (issue #41).
pub const CONFIG_VERSION: u32 = 1;
/// The kerb tone before version 1 (SimHub's WheelsRumble).
const OLD_KERB_HZ: f32 = 44.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Settings version; configs saved before it existed read as 0.
    #[serde(default)]
    pub version: u32,
    /// Shakers on at all (off = the device is never opened).
    pub enabled: bool,
    pub muted: bool,
    /// Master volume, 0–100 %.
    pub master: f32,
    /// PipeWire sink name.
    pub device: String,
    /// One entry per output channel: where that shaker sits.
    pub channels: Vec<Position>,
    /// Same signal on every channel (for an amp that sums its inputs).
    pub mono: bool,
    pub effects: Vec<Effect>,
}

pub const DEFAULT_DEVICE: &str = "alsa_output.pci-0000_0d_00.4.analog-stereo";

impl Default for Config {
    fn default() -> Self {
        // (id, on, gain, Hz, front share) — SimHub's values where an effect maps.
        let e = |id, on, gain, freq, front| Effect { id, on, gain, freq, front };
        Config {
            version: CONFIG_VERSION,
            // Off until the player turns it on: SimHub still drives the same output
            // while AC runs, and both at once would double every effect.
            enabled: false,
            muted: false,
            master: 35.0, // SimHub GlobalGain
            device: DEFAULT_DEVICE.into(),
            channels: vec![Position::Front, Position::Rear], // left = pedals, right = seat
            mono: false,
            effects: vec![
                // RPMContainer: off, gain 20, 34 Hz, routed to the rear channels only.
                e(EffectId::Engine, false, 20.0, 34.0, 0.0),
                // GearEffectContainer: on, 100, 44 Hz, 80 ms pulse, all channels.
                e(EffectId::Gear, true, 100.0, 44.0, 50.0),
                // WheelsVibrationContainer (90, 50 Hz) per corner; RoadTexture (20) rear only.
                e(EffectId::Road, true, 90.0, 50.0, 50.0),
                // WheelsRumbleContainer: on, 90, per corner. 36 Hz rather than
                // SimHub's 44, pulsed, so kerbs stand apart from the 50 Hz road.
                e(EffectId::Kerbs, true, 90.0, 36.0, 50.0),
                // WheelsSlipContainer: on, 50, 50 Hz, per corner.
                e(EffectId::Slip, true, 50.0, 50.0, 50.0),
                // WheelsSpinAndLockContainer: on, 50, 50 Hz; lock-up leans to the pedals.
                e(EffectId::Lockup, true, 50.0, 50.0, 70.0),
                // ABSActiveEffectContainer: on, 100, 44 Hz pulses, all channels.
                e(EffectId::Abs, true, 100.0, 44.0, 50.0),
                // TCActiveEffectContainer: off, 100, 44 Hz pulses.
                e(EffectId::Tc, false, 100.0, 44.0, 50.0),
                // ImpactEffectContainer: on, 100, 50 Hz, all channels.
                e(EffectId::Impact, true, 100.0, 50.0, 50.0),
            ],
        }
    }
}

impl Config {
    #[cfg(test)]
    pub fn effect(&self, id: EffectId) -> Option<&Effect> {
        self.effects.iter().find(|e| e.id == id)
    }

    /// Clamp values and fill in effects missing from an older saved config.
    pub fn normalized(mut self) -> Self {
        self.master = self.master.clamp(0.0, 100.0);
        if self.channels.is_empty() {
            self.channels = Config::default().channels;
        }
        self.channels.truncate(8);
        let defaults = Config::default().effects;
        let mut out = Vec::with_capacity(defaults.len());
        for d in defaults {
            let mut e = self.effects.iter().find(|e| e.id == d.id).cloned().unwrap_or(d);
            e.gain = e.gain.clamp(0.0, 100.0);
            e.freq = e.freq.clamp(10.0, 120.0);
            e.front = e.front.clamp(0.0, 100.0);
            out.push(e);
        }
        self.effects = out;
        self
    }

    /// A saved config, with defaults that changed since it was saved applied
    /// where it still held the old default.
    pub fn from_json(s: Option<&str>) -> Config {
        let mut c = s.and_then(|s| serde_json::from_str::<Config>(s).ok()).unwrap_or_default().normalized();
        if c.version < 1 {
            let new_hz = Config::default().effects[EffectId::Kerbs.index()].freq;
            if let Some(k) = c.effects.iter_mut().find(|e| e.id == EffectId::Kerbs && e.freq == OLD_KERB_HZ) {
                k.freq = new_hz;
            }
        }
        c.version = CONFIG_VERSION;
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_weights() {
        let mut e = Config::default().effects[0].clone();
        e.front = 50.0;
        assert_eq!(e.axle_weights(), [1.0, 1.0]);
        e.front = 100.0;
        assert_eq!(e.axle_weights(), [1.0, 0.0]);
        e.front = 0.0;
        assert_eq!(e.axle_weights(), [0.0, 1.0]);
        e.front = 75.0;
        assert_eq!(e.axle_weights(), [1.0, 0.5]);
    }

    #[test]
    fn json_round_trip_and_fill_missing() {
        let c = Config::default();
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(Config::from_json(Some(&s)), c);
        // An older config with one effect gets the rest from the defaults.
        let partial = r#"{"enabled":true,"muted":false,"master":150,"device":"x","channels":["rear","front"],"mono":true,
            "effects":[{"id":"gear","on":false,"gain":10,"freq":30,"front":0}]}"#;
        let p = Config::from_json(Some(partial));
        assert_eq!(p.master, 100.0);
        assert_eq!(p.channels, vec![Position::Rear, Position::Front]);
        assert_eq!(p.effects.len(), EffectId::ALL.len());
        assert!(!p.effect(EffectId::Gear).unwrap().on);
        assert!(p.effect(EffectId::Abs).unwrap().on);
        assert_eq!(Config::from_json(Some("garbage")), Config::default());
    }

    #[test]
    fn old_kerb_tone_moves_to_the_new_default_once() {
        let mut old = serde_json::to_value(Config::default()).unwrap();
        old.as_object_mut().unwrap().remove("version");
        let k = EffectId::Kerbs.index();
        old["effects"][k]["freq"] = 44.0.into();
        let c = Config::from_json(Some(&old.to_string()));
        assert_eq!((c.version, c.effect(EffectId::Kerbs).unwrap().freq), (CONFIG_VERSION, 36.0));
        // A tone the player chose themselves stays.
        old["effects"][k]["freq"] = 52.0.into();
        assert_eq!(Config::from_json(Some(&old.to_string())).effect(EffectId::Kerbs).unwrap().freq, 52.0);
        // Saved after the change: 44 Hz is a choice, not the old default.
        let mut new = Config::default();
        new.effects[k].freq = 44.0;
        assert_eq!(Config::from_json(Some(&serde_json::to_string(&new).unwrap())).effect(EffectId::Kerbs).unwrap().freq, 44.0);
    }
}
