//! Shaker settings: the hardware (audio outputs, and the shakers wired to
//! their channels) and the effect tuning. Stored as JSON under the `shaker`
//! key of the settings table.
//!
//! The hardware layout is one setting for every car; the tuning (volume and
//! effects) may have a profile per car (`profiles`).
//!
//! Effect defaults come from SimHub's ShakeIt "Default profile": global gain
//! 35 %, and per effect its on/off, gain and tone. Nothing in the defaults
//! names a sound card: a fresh install has one output with no device chosen.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Where a shaker sits: which corners of the car it plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    /// Under the pedals: the front axle.
    #[serde(alias = "front")]
    Pedals,
    /// Under the seat: the rear axle.
    #[serde(alias = "rear")]
    Seat,
    /// Behind the seat back: the rear axle.
    SeatBack,
    Fl,
    Fr,
    Rl,
    Rr,
    /// Every corner (one shaker for everything, or an amp that sums its inputs).
    #[serde(alias = "mono")]
    All,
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
            Position::Pedals => &[FL, FR],
            Position::Seat | Position::SeatBack => &[RL, RR],
            Position::Fl => &[FL],
            Position::Fr => &[FR],
            Position::Rl => &[RL],
            Position::Rr => &[RR],
            Position::All => &[FL, FR, RL, RR],
        }
    }

    /// Front of the car (true), rear (false) or both (None).
    fn axle(self) -> Option<bool> {
        match self {
            Position::Pedals | Position::Fl | Position::Fr => Some(true),
            Position::Seat | Position::SeatBack | Position::Rl | Position::Rr => Some(false),
            Position::All => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Position::Pedals => "Pedals",
            Position::Seat => "Seat",
            Position::SeatBack => "Seat back",
            Position::Fl => "Front left",
            Position::Fr => "Front right",
            Position::Rl => "Rear left",
            Position::Rr => "Rear right",
            Position::All => "Everything",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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

/// One effect's tuning (per car profile).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub id: EffectId,
    pub on: bool,
    /// 0–100 %.
    pub gain: f32,
    /// Tone in Hz (engine: the tone at idle; it rises with rpm).
    pub freq: f32,
}

/// An audio device the shakers play through.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Output {
    #[serde(default)]
    pub name: String,
    /// The device's id from the device list (a PipeWire sink name, a WASAPI
    /// endpoint id). Empty: not chosen yet, nothing plays there.
    #[serde(default)]
    pub device: String,
    /// Channels opened on it (2 for a stereo amp).
    #[serde(default = "two")]
    pub channels: usize,
}

fn two() -> usize {
    2
}

/// A shaker's own say over one effect.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectOverride {
    pub on: bool,
    /// 0–100 % of the effect's strength on this shaker.
    pub gain: f32,
}

/// One shaker: where it is wired and where it sits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shaker {
    #[serde(default)]
    pub name: String,
    /// Index into `Config::outputs`.
    #[serde(default)]
    pub output: usize,
    /// Channel on that output, from 0.
    #[serde(default)]
    pub channel: usize,
    pub position: Position,
    /// 0–100 %.
    #[serde(default = "full")]
    pub gain: f32,
    /// High-pass (cuts below), Hz; 0 = off.
    #[serde(default)]
    pub low_cut: f32,
    /// Low-pass (cuts above), Hz; 0 = off.
    #[serde(default)]
    pub high_cut: f32,
    /// Polarity flipped.
    #[serde(default)]
    pub invert: bool,
    /// Effects this shaker plays differently (off, or weaker); the rest play as tuned.
    #[serde(default)]
    pub effects: BTreeMap<EffectId, EffectOverride>,
}

fn full() -> f32 {
    100.0
}

impl Shaker {
    pub fn new(name: &str, output: usize, channel: usize, position: Position) -> Shaker {
        Shaker { name: name.into(), output, channel, position, gain: 100.0, low_cut: 0.0, high_cut: 0.0, invert: false, effects: BTreeMap::new() }
    }

    /// How much of effect `id` this shaker plays, 0–1.
    pub fn effect_weight(&self, id: EffectId) -> f32 {
        match self.effects.get(&id) {
            Some(o) if !o.on => 0.0,
            Some(o) => o.gain.clamp(0.0, 100.0) / 100.0,
            None => 1.0,
        }
    }
}

/// 2: outputs + shakers replace the one device, channel list, mono switch and
/// per-effect front/rear mix. 1: kerbs 44 → 36 Hz (issue #41).
pub const CONFIG_VERSION: u32 = 2;
/// The kerb tone before version 1 (SimHub's WheelsRumble).
const OLD_KERB_HZ: f32 = 44.0;
pub const MAX_OUTPUTS: usize = 8;
pub const MAX_SHAKERS: usize = 16;
pub const MAX_CHANNELS: usize = 8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Settings version; configs saved before it existed read as 0.
    #[serde(default)]
    pub version: u32,
    /// Shakers on at all (off = no device is ever opened).
    pub enabled: bool,
    pub muted: bool,
    /// Master volume, 0–100 %.
    pub master: f32,
    #[serde(default)]
    pub outputs: Vec<Output>,
    #[serde(default)]
    pub shakers: Vec<Shaker>,
    pub effects: Vec<Effect>,
}

/// The example layout, and a fresh install's: two shakers on one stereo
/// output — the pedals on the left, the seat on the right — with the engine
/// on the seat only and lock-up leaning to the pedals (SimHub's routing).
pub fn example_two_shakers() -> (Vec<Output>, Vec<Shaker>) {
    let mut pedals = Shaker::new("Pedals", 0, 0, Position::Pedals);
    pedals.effects.insert(EffectId::Engine, EffectOverride { on: false, gain: 100.0 });
    let mut seat = Shaker::new("Seat", 0, 1, Position::Seat);
    seat.effects.insert(EffectId::Lockup, EffectOverride { on: true, gain: 60.0 });
    (vec![Output { name: "Shaker amp".into(), device: String::new(), channels: 2 }], vec![pedals, seat])
}

impl Default for Config {
    fn default() -> Self {
        let e = |id, on, gain, freq| Effect { id, on, gain, freq };
        let (outputs, shakers) = example_two_shakers();
        Config {
            version: CONFIG_VERSION,
            // Off until the player turns it on: another program (SimHub) may
            // drive the same output, and both at once would double every effect.
            enabled: false,
            muted: false,
            master: 35.0, // SimHub GlobalGain
            outputs,
            shakers,
            effects: vec![
                // RPMContainer: off, gain 20, 34 Hz.
                e(EffectId::Engine, false, 20.0, 34.0),
                // GearEffectContainer: on, 100, 44 Hz, 80 ms pulse.
                e(EffectId::Gear, true, 100.0, 44.0),
                // WheelsVibrationContainer (90, 50 Hz) per corner.
                e(EffectId::Road, true, 90.0, 50.0),
                // WheelsRumbleContainer: on, 90, per corner. 36 Hz rather than
                // SimHub's 44, pulsed, so kerbs stand apart from the 50 Hz road.
                e(EffectId::Kerbs, true, 90.0, 36.0),
                // WheelsSlipContainer: on, 50, 50 Hz, per corner.
                e(EffectId::Slip, true, 50.0, 50.0),
                // WheelsSpinAndLockContainer: on, 50, 50 Hz.
                e(EffectId::Lockup, true, 50.0, 50.0),
                // ABSActiveEffectContainer: on, 100, 44 Hz pulses.
                e(EffectId::Abs, true, 100.0, 44.0),
                // TCActiveEffectContainer: off, 100, 44 Hz pulses.
                e(EffectId::Tc, false, 100.0, 44.0),
                // ImpactEffectContainer: on, 100, 50 Hz.
                e(EffectId::Impact, true, 100.0, 50.0),
            ],
        }
    }
}

impl Config {
    #[cfg(test)]
    pub fn effect(&self, id: EffectId) -> Option<&Effect> {
        self.effects.iter().find(|e| e.id == id)
    }

    /// Clamp values, drop what points nowhere, fill in missing effects.
    pub fn normalized(mut self) -> Self {
        self.master = self.master.clamp(0.0, 100.0);
        self.outputs.truncate(MAX_OUTPUTS);
        for o in &mut self.outputs {
            o.channels = o.channels.clamp(1, MAX_CHANNELS);
            o.device = o.device.trim().to_string();
        }
        let outputs = &self.outputs;
        self.shakers.retain(|s| outputs.get(s.output).is_some_and(|o| s.channel < o.channels));
        self.shakers.truncate(MAX_SHAKERS);
        for s in &mut self.shakers {
            s.gain = s.gain.clamp(0.0, 100.0);
            s.low_cut = if s.low_cut > 0.0 { s.low_cut.clamp(5.0, 200.0) } else { 0.0 };
            s.high_cut = if s.high_cut > 0.0 { s.high_cut.clamp(10.0, 500.0) } else { 0.0 };
            for o in s.effects.values_mut() {
                o.gain = o.gain.clamp(0.0, 100.0);
            }
            s.effects.retain(|_, o| !(o.on && o.gain >= 100.0));
        }
        let defaults = Config::default().effects;
        let mut out = Vec::with_capacity(defaults.len());
        for d in defaults {
            let mut e = self.effects.iter().find(|e| e.id == d.id).cloned().unwrap_or(d);
            e.gain = e.gain.clamp(0.0, 100.0);
            e.freq = e.freq.clamp(10.0, 120.0);
            out.push(e);
        }
        self.effects = out;
        self
    }

    /// A saved config, brought up to date: the old single-device shape
    /// becomes outputs + shakers, and defaults that changed since it was
    /// saved are applied where it still held the old default.
    pub fn from_json(s: Option<&str>) -> Config {
        let Some(mut v) = s.and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()).filter(|v| v.is_object()) else {
            return Config::default();
        };
        let version = v.get("version").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        if version < 2 {
            migrate_v1(&mut v);
        }
        let mut c = serde_json::from_value::<Config>(v).unwrap_or_default().normalized();
        if version < 1 {
            let new_hz = Config::default().effects[EffectId::Kerbs.index()].freq;
            if let Some(k) = c.effects.iter_mut().find(|e| e.id == EffectId::Kerbs && e.freq == OLD_KERB_HZ) {
                k.freq = new_hz;
            }
        }
        c.version = CONFIG_VERSION;
        c
    }
}

/// Version 0/1 → 2, in place: `device` + `channels` (a position per channel,
/// "none" for unused) + `mono` become one output and a shaker per used
/// channel; each effect's front/rear mix (`front`, 100 = front only, 50 =
/// both) becomes per-shaker overrides, so every shaker plays what it did.
fn migrate_v1(v: &mut serde_json::Value) {
    let o = v.as_object_mut().unwrap();
    if o.contains_key("outputs") && o.contains_key("shakers") {
        return;
    }
    let device = o.get("device").and_then(|d| d.as_str()).unwrap_or("").to_string();
    let channels: Vec<Option<Position>> = o
        .get("channels")
        .and_then(|c| c.as_array())
        .map(|a| a.iter().map(|p| serde_json::from_value::<Position>(p.clone()).ok()).collect())
        .unwrap_or_else(|| vec![Some(Position::Pedals), Some(Position::Seat)]);
    let mono = o.get("mono").and_then(|m| m.as_bool()).unwrap_or(false);
    let mixes: Vec<(EffectId, f32)> = o
        .get("effects")
        .and_then(|e| e.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|e| Some((serde_json::from_value::<EffectId>(e.get("id")?.clone()).ok()?, e.get("front")?.as_f64()? as f32)))
                .collect()
        })
        .unwrap_or_default();
    let mut shakers = Vec::new();
    for (ch, pos) in channels.iter().enumerate().take(MAX_CHANNELS) {
        let Some(pos) = *pos else { continue };
        let mut s = Shaker::new(pos.label(), 0, ch, if mono { Position::All } else { pos });
        if !mono {
            for &(id, front) in &mixes {
                let f = front.clamp(0.0, 100.0);
                let w = match pos.axle() {
                    Some(true) => (f / 50.0).min(1.0),
                    Some(false) => ((100.0 - f) / 50.0).min(1.0),
                    None => 1.0,
                };
                if w < 1.0 {
                    s.effects.insert(id, EffectOverride { on: w > 0.0, gain: if w > 0.0 { (w * 100.0).round() } else { 100.0 } });
                }
            }
        }
        shakers.push(s);
    }
    let output = Output { name: "Shaker amp".into(), device, channels: channels.len().clamp(1, MAX_CHANNELS) };
    o.insert("outputs".into(), serde_json::to_value(vec![output]).unwrap());
    o.insert("shakers".into(), serde_json::to_value(shakers).unwrap());
    for k in ["device", "channels", "mono"] {
        o.remove(k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_name_no_device() {
        let c = Config::default();
        assert!(!c.enabled);
        assert!(c.outputs.iter().all(|o| o.device.is_empty()));
        assert_eq!(c.shakers.iter().map(|s| s.position).collect::<Vec<_>>(), vec![Position::Pedals, Position::Seat]);
    }

    /// No sound card of any one machine in the shaker code or the web page:
    /// device names are data the player picks (laptrace is public).
    #[test]
    fn no_hardcoded_sink_name() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let files = [
            "crates/server/src/shaker/config.rs",
            "crates/server/src/shaker/mod.rs",
            "crates/server/src/shaker/output.rs",
            "crates/server/src/shaker/profiles.rs",
            "crates/server/src/shaker/synth.rs",
            "crates/server/src/shaker/simlap.rs",
            "web/src/shaker.ts",
        ];
        // Built so this file does not match itself.
        let needles = [["alsa", "_output."].concat(), ["alsa", "_input."].concat(), ["bluez", "_output."].concat(), ["pci", "-0000"].concat(), ["{0.0.0.", "00000000}"].concat()];
        for f in files {
            let text = std::fs::read_to_string(format!("{root}/{f}")).unwrap_or_else(|e| panic!("{f}: {e}"));
            for n in &needles {
                assert!(!text.contains(n.as_str()), "{f} names a device ({n}): device names belong in the player's settings");
            }
        }
    }

    #[test]
    fn json_round_trip_and_fill_missing() {
        let c = Config::default();
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(Config::from_json(Some(&s)), c);
        assert_eq!(Config::from_json(Some("garbage")), Config::default());
        assert_eq!(Config::from_json(None), Config::default());
        // A shaker pointing past its output's channels is dropped; a missing effect comes back.
        let mut c2 = c.clone();
        c2.shakers.push(Shaker::new("ghost", 0, 5, Position::All));
        c2.shakers.push(Shaker::new("ghost", 3, 0, Position::All));
        c2.effects.remove(0);
        c2.master = 150.0;
        let back = Config::from_json(Some(&serde_json::to_string(&c2).unwrap()));
        assert_eq!((back.shakers.len(), back.effects.len(), back.master), (2, 9, 100.0));
    }

    /// A config saved by laptrace before outputs and shakers.
    const OLD: &str = r#"{"version":1,"enabled":true,"muted":false,"master":40,"device":"my_usb_amp","channels":["front","rear"],"mono":false,
        "effects":[{"id":"engine","on":true,"gain":25,"freq":34,"front":0},{"id":"gear","on":false,"gain":70,"freq":44,"front":50},
                   {"id":"lockup","on":true,"gain":55,"freq":50,"front":70},{"id":"abs","on":true,"gain":90,"freq":44,"front":100}]}"#;

    #[test]
    fn migrates_the_single_device_shape() {
        let c = Config::from_json(Some(OLD));
        assert_eq!(c.version, CONFIG_VERSION);
        assert!(c.enabled);
        assert_eq!(c.master, 40.0);
        assert_eq!(c.outputs, vec![Output { name: "Shaker amp".into(), device: "my_usb_amp".into(), channels: 2 }]);
        let [pedals, seat] = &c.shakers[..] else { panic!("{:?}", c.shakers) };
        assert_eq!((pedals.position, pedals.output, pedals.channel), (Position::Pedals, 0, 0));
        assert_eq!((seat.position, seat.channel), (Position::Seat, 1));
        // Effect tuning kept.
        assert_eq!(c.effect(EffectId::Engine).unwrap().gain, 25.0);
        assert!(!c.effect(EffectId::Gear).unwrap().on);
        assert_eq!(c.effect(EffectId::Abs).unwrap().gain, 90.0);
        // Front/rear mixes became overrides: engine rear only, lock-up 70 % front, ABS front only.
        assert_eq!(pedals.effect_weight(EffectId::Engine), 0.0);
        assert_eq!(seat.effect_weight(EffectId::Engine), 1.0);
        assert!((seat.effect_weight(EffectId::Lockup) - 0.6).abs() < 1e-6);
        assert_eq!(pedals.effect_weight(EffectId::Lockup), 1.0);
        assert_eq!((pedals.effect_weight(EffectId::Abs), seat.effect_weight(EffectId::Abs)), (1.0, 0.0));
        assert_eq!(pedals.effect_weight(EffectId::Gear), 1.0);
        // Saved again, it reads back the same.
        assert_eq!(Config::from_json(Some(&serde_json::to_string(&c).unwrap())), c);
    }

    #[test]
    fn migrates_mono_unused_and_corner_channels() {
        let mono = r#"{"enabled":false,"muted":true,"master":30,"device":"d","channels":["rear","none","front"],"mono":true,"effects":[{"id":"engine","on":true,"gain":20,"freq":34,"front":0}]}"#;
        let c = Config::from_json(Some(mono));
        assert_eq!(c.outputs[0].channels, 3);
        assert_eq!(c.shakers.iter().map(|s| (s.channel, s.position)).collect::<Vec<_>>(), vec![(0, Position::All), (2, Position::All)]);
        assert!(c.shakers.iter().all(|s| s.effects.is_empty()), "mono played every effect everywhere");
        let corners = r#"{"device":"d","enabled":true,"muted":false,"master":30,"mono":false,"channels":["fl","fr","rl","rr"],"effects":[]}"#;
        let c = Config::from_json(Some(corners));
        assert_eq!(c.shakers.iter().map(|s| s.position).collect::<Vec<_>>(), vec![Position::Fl, Position::Fr, Position::Rl, Position::Rr]);
        assert_eq!(c.effects.len(), 9);
    }

    #[test]
    fn old_kerb_tone_moves_to_the_new_default_once() {
        let old = r#"{"enabled":false,"muted":false,"master":35,"device":"","channels":["front","rear"],"mono":false,"effects":[{"id":"kerbs","on":true,"gain":90,"freq":44,"front":50}]}"#;
        let c = Config::from_json(Some(old));
        assert_eq!((c.version, c.effect(EffectId::Kerbs).unwrap().freq), (CONFIG_VERSION, 36.0));
        // A tone the player chose themselves stays.
        assert_eq!(Config::from_json(Some(&old.replace("\"freq\":44", "\"freq\":52"))).effect(EffectId::Kerbs).unwrap().freq, 52.0);
        // Saved after the change: 44 Hz is a choice, not the old default.
        let mut new = Config::default();
        new.effects[EffectId::Kerbs.index()].freq = 44.0;
        assert_eq!(Config::from_json(Some(&serde_json::to_string(&new).unwrap())).effect(EffectId::Kerbs).unwrap().freq, 44.0);
    }

    #[test]
    fn corners_per_position() {
        assert_eq!(Position::Pedals.corners(), &[FL, FR]);
        assert_eq!(Position::Seat.corners(), &[RL, RR]);
        assert_eq!(Position::SeatBack.corners(), &[RL, RR]);
        assert_eq!(Position::Rl.corners(), &[RL]);
        assert_eq!(Position::All.corners(), &[FL, FR, RL, RR]);
        assert_eq!(serde_json::from_str::<Position>("\"seat_back\"").unwrap(), Position::SeatBack);
        assert_eq!(serde_json::from_str::<Position>("\"front\"").unwrap(), Position::Pedals);
    }

    #[test]
    fn overrides_normalize() {
        let mut c = Config::default();
        c.shakers[0].effects.insert(EffectId::Road, EffectOverride { on: true, gain: 100.0 });
        c.shakers[0].effects.insert(EffectId::Abs, EffectOverride { on: true, gain: 300.0 });
        c.shakers[0].low_cut = 1.0;
        let n = c.normalized();
        assert!(!n.shakers[0].effects.contains_key(&EffectId::Road), "an override that changes nothing is dropped");
        assert!(!n.shakers[0].effects.contains_key(&EffectId::Abs));
        assert_eq!(n.shakers[0].low_cut, 5.0);
    }
}
