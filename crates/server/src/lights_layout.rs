//! The lights config (#347): WLED controllers, and the LED layout — what is
//! wired where on which controller, and what each part shows and how.
//!
//! **Devices** are WLED controllers (address, DDP or DRGB/DNRGB). **Segments**
//! sit on one device each: a strip (a run of LEDs) or a matrix (width × height
//! as you see it, with its wiring: zig-zag rows, turned 0/90/180/270°
//! clockwise, mirrored), with what it shows — an ordered priority list of
//! roles — and each role's options. Each frame the first role in the
//! list that has something to show now wins; the last entry is the fallback.
//! `pit` is active with the pit limiter on or in the pit lane, `flags` while a
//! flag it shows is waving, `chequered` once the chequered flag is out; the
//! others are always active. A short hold (`hold_ms`) keeps a role that just
//! stopped being active, so a flickering source does not flicker the LEDs. A
//! config saved with one `role` per segment loads as a one-entry list.
//!
//! - `shift`: a bar filling by rpm towards the limiter (start/flash % of the
//!   limiter, colour stops, fill from the start, from the centre out or from
//!   the edges in, limiter flash colour). It also shows the flag when no
//!   segment has the `flags` role, and the pit limiter when none has `pit`.
//! - `flags`: the flag shown to the driver (which flags, their colours, blink).
//! - `pit`: the pit limiter (colour, blink rate).
//! - `chequered`: the chequered flag, drawn with the flag options' colour.
//! - `gear`: the gear (5×7 or 3×5 digit on a matrix, one LED per gear on a
//!   strip; colour).
//! - `ambient`: auto (slow drift with no game, flag tint while driving), a
//!   fixed colour, a colour moving round the lap, by speed, or by the pedals;
//!   with a level. A personal best flashes it purple.
//! - `off`: kept dark.
//!
//! Every segment has its own brightness on top of the global cap.
//!
//! Nothing is assumed about anyone's hardware: the default is one controller
//! with no address and one 16-LED strip as shift lights. Larger set-ups are
//! built on the Lights page; docs/lights.md has examples.

use crate::lights_ddp::{Protocol, Rgb};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// LEDs one device may address.
pub const MAX_LEDS: usize = 4096;
pub const MAX_SEGMENTS: usize = 32;
pub const MAX_DEVICES: usize = 8;
/// A matrix side, in LEDs.
pub const MAX_SIDE: usize = 64;
pub const MAX_STOPS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    #[default]
    None,
    Green,
    Yellow,
    Blue,
    White,
    Chequered,
    Black,
    /// Black and white (penalty / unsportsmanlike warning).
    BlackWhite,
    Red,
    /// Black with an orange disc (mechanical problem).
    Orange,
}

impl Flag {
    /// The flag's main colour (white for the black/white ones, which draw a pattern).
    pub fn default_colour(self) -> Rgb {
        match self {
            Flag::None => [0, 0, 0],
            Flag::Green => [0, 200, 0],
            Flag::Yellow => [255, 190, 0],
            Flag::Blue => [0, 70, 255],
            Flag::Red => [255, 0, 0],
            Flag::Orange => [255, 90, 0],
            Flag::White | Flag::Chequered | Flag::Black | Flag::BlackWhite => [210, 210, 210],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Strip,
    Matrix,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[default]
    Shift,
    Flags,
    Pit,
    Gear,
    Ambient,
    Off,
    Chequered,
}

impl Role {
    /// Has something to show only some of the time (the rest are always active).
    pub fn conditional(self) -> bool {
        matches!(self, Role::Pit | Role::Flags | Role::Chequered)
    }
}

/// Roles in one segment's list.
pub const MAX_ROLES: usize = 7;
/// The longest hold.
pub const MAX_HOLD_MS: u32 = 10_000;

/// How a shift bar fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Fill {
    /// From the first LED (or the last, for a strip mounted "from the far end").
    #[default]
    Start,
    /// From the centre out to both ends.
    Centre,
    /// From both ends in to the centre.
    Edges,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GearFont {
    /// 5×7 digits.
    #[default]
    Large,
    /// 3×5 digits.
    Small,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AmbientMode {
    /// Drift with no game, flag tint while driving.
    #[default]
    Auto,
    /// One colour.
    Fixed,
    /// The colour moves round the colour wheel once a lap.
    Lap,
    /// Blue when slow, through green, to red at 300 km/h.
    Speed,
    /// Green with the throttle, red with the brake.
    Pedals,
}

/// A colour from this point of the bar on (0 = first LED, 1 = last).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub at: f32,
    pub colour: Rgb,
}

pub fn default_stops() -> Vec<Stop> {
    vec![Stop { at: 0.0, colour: [0, 200, 0] }, Stop { at: 0.5, colour: [255, 140, 0] }, Stop { at: 0.8, colour: [255, 0, 0] }]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    pub name: String,
    /// Host name or IP, optionally with :port. Empty = not set up (nothing sent).
    pub host: String,
    pub protocol: Protocol,
    /// 0 = the protocol's port (DDP 4048, DRGB 21324).
    pub port: u16,
}

impl Default for Device {
    fn default() -> Self {
        Device { name: "WLED".into(), host: String::new(), protocol: Protocol::Ddp, port: 0 }
    }
}

impl Device {
    pub fn addr_key(&self) -> String {
        format!("{}|{}|{:?}", self.host, self.port, self.protocol)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Segment {
    /// A label for the page ("Shift bar", "Left panel"…).
    pub name: String,
    /// Index into `Config::devices`.
    pub device: usize,
    pub kind: Kind,
    /// First LED in the device's chain.
    pub start: usize,
    /// Strip: LEDs in the run.
    pub length: usize,
    /// Strip: mounted the other way round (LED start+length-1 is the "first").
    pub reverse: bool,
    /// Matrix: size as you see it.
    pub width: usize,
    pub height: usize,
    /// Matrix: rows alternate direction (zig-zag wiring).
    pub serpentine: bool,
    /// Matrix: the panel is mounted turned clockwise by this many degrees.
    pub rotate: u16,
    /// Matrix: mirrored left-right.
    pub flip: bool,
    /// What it shows, in order of priority: the first active one wins, the last is the fallback.
    pub roles: Vec<Role>,
    /// Keep a pit/flag/chequered role at least this long (ms) once it wins; 0 = no hold.
    pub hold_ms: u32,
    /// This segment's brightness, 0–255, on top of the global cap.
    pub brightness: u8,

    // shift
    /// Start filling / flash at these fractions of the limiter (None = the global ones).
    pub shift_start: Option<f32>,
    pub shift_full: Option<f32>,
    pub stops: Vec<Stop>,
    pub fill: Fill,
    pub limit_colour: Rgb,

    // flags
    /// Flags this segment does not show.
    pub flags_hidden: Vec<Flag>,
    /// Colours replacing a flag's default.
    pub flag_colours: BTreeMap<Flag, Rgb>,
    pub flag_blink: bool,

    // pit
    pub pit_colour: Rgb,
    /// Blink period (ms); 0 = steady.
    pub pit_blink_ms: u32,

    // gear
    pub gear_colour: Rgb,
    pub gear_font: GearFont,

    // ambient
    pub ambient_mode: AmbientMode,
    pub ambient_colour: Rgb,
    /// 0–1.
    pub ambient_level: f32,
}

impl Default for Segment {
    fn default() -> Self {
        Segment {
            name: String::new(),
            device: 0,
            kind: Kind::Strip,
            start: 0,
            length: 16,
            reverse: false,
            width: 8,
            height: 8,
            serpentine: true,
            rotate: 0,
            flip: false,
            roles: vec![Role::Shift],
            hold_ms: 0,
            brightness: 255,
            shift_start: None,
            shift_full: None,
            stops: default_stops(),
            fill: Fill::Start,
            limit_colour: [0, 70, 255],
            flags_hidden: Vec::new(),
            flag_colours: BTreeMap::new(),
            flag_blink: false,
            pit_colour: [255, 90, 0],
            pit_blink_ms: 500,
            gear_colour: [210, 210, 210],
            gear_font: GearFont::Large,
            ambient_mode: AmbientMode::Auto,
            ambient_colour: [170, 140, 255],
            ambient_level: 0.35,
        }
    }
}

impl Segment {
    pub fn strip(start: usize, length: usize, role: Role) -> Self {
        Segment { kind: Kind::Strip, start, length, roles: vec![role], ..Segment::default() }
    }

    pub fn matrix(start: usize, width: usize, height: usize, role: Role) -> Self {
        Segment { kind: Kind::Matrix, start, width, height, roles: vec![role], ..Segment::default() }
    }

    /// The same segment with this priority list.
    pub fn showing(self, roles: &[Role]) -> Self {
        Segment { roles: roles.to_vec(), ..self }
    }

    pub fn has(&self, r: Role) -> bool {
        self.roles.contains(&r)
    }

    /// The fallback: the last role in the list.
    pub fn fallback(&self) -> Role {
        self.roles.last().copied().unwrap_or(Role::Off)
    }

    /// LEDs the segment covers.
    pub fn count(&self) -> usize {
        match self.kind {
            Kind::Strip => self.length,
            Kind::Matrix => self.width * self.height,
        }
    }

    pub fn end(&self) -> usize {
        self.start + self.count()
    }

    fn label(&self, i: usize) -> String {
        if self.name.trim().is_empty() {
            format!("Segment {}", i + 1)
        } else {
            self.name.trim().to_string()
        }
    }

    /// LED index within the segment for the pixel seen at (x right, y down).
    /// Strips are one row: (x, 0).
    pub fn index(&self, x: usize, y: usize) -> usize {
        match self.kind {
            Kind::Strip => {
                if self.reverse {
                    self.length - 1 - x
                } else {
                    x
                }
            }
            Kind::Matrix => matrix_index(self.width, self.height, self.serpentine, self.rotate, self.flip, x, y),
        }
    }

    /// Size as seen: (columns, rows).
    pub fn size(&self) -> (usize, usize) {
        match self.kind {
            Kind::Strip => (self.length, 1),
            Kind::Matrix => (self.width, self.height),
        }
    }

    /// The flag's colour on this segment.
    pub fn flag_colour(&self, f: Flag) -> Rgb {
        self.flag_colours.get(&f).copied().unwrap_or(f.default_colour())
    }

    /// The colour at `p` (0..1) along the shift bar.
    pub fn stop_colour(&self, p: f32) -> Rgb {
        let mut c = self.stops.first().map_or([0, 200, 0], |s| s.colour);
        for s in &self.stops {
            if s.at <= p {
                c = s.colour;
            }
        }
        c
    }
}

/// LED index within a `w`×`h` matrix (size as seen) for the pixel seen at (x, y).
/// A panel turned 90° or 270° is `h` LEDs wide on its own grid.
pub fn matrix_index(w: usize, h: usize, serpentine: bool, rotate: u16, flip: bool, x: usize, y: usize) -> usize {
    let x = if flip { w - 1 - x } else { x };
    let (px, py, pw) = match rotate {
        90 => (y, w - 1 - x, h),
        180 => (w - 1 - x, h - 1 - y, w),
        270 => (h - 1 - y, x, h),
        _ => (x, y, w),
    };
    py * pw + if serpentine && py % 2 == 1 { pw - 1 - px } else { px }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// The master switch: nothing is sent to any device while off.
    pub enabled: bool,
    pub devices: Vec<Device>,
    /// Frames per second, 30–60.
    pub fps: u32,
    /// Brightness cap, 0–255 (every channel is scaled by cap/255).
    pub brightness: u8,
    pub segments: Vec<Segment>,
    /// Shift bars start filling at this fraction of the limiter (unless a segment says otherwise)...
    pub shift_start: f32,
    /// ...are full and flash from this fraction.
    pub shift_full: f32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: false,
            devices: vec![Device::default()],
            fps: 40,
            brightness: 96,
            segments: vec![Segment { name: "Shift bar".into(), ..Segment::strip(0, 16, Role::Shift) }],
            shift_start: 0.80,
            shift_full: 0.97,
        }
    }
}

fn clamp_start_full(start: f32, full: f32) -> (f32, f32) {
    let s = start.clamp(0.3, 0.98);
    (s, full.clamp(s + 0.01, 1.0))
}

impl Config {
    pub fn normalized(mut self) -> Result<Self, String> {
        self.fps = self.fps.clamp(30, 60);
        (self.shift_start, self.shift_full) = clamp_start_full(self.shift_start, self.shift_full);
        if self.devices.is_empty() {
            self.devices.push(Device::default());
        }
        if self.devices.len() > MAX_DEVICES {
            return Err(format!("At most {MAX_DEVICES} controllers."));
        }
        for d in &mut self.devices {
            d.host = d.host.trim().to_string();
            d.name = d.name.trim().to_string();
        }
        if self.enabled && self.devices.iter().all(|d| d.host.is_empty()) {
            return Err("Enter a controller's address first.".into());
        }
        if self.segments.len() > MAX_SEGMENTS {
            return Err(format!("At most {MAX_SEGMENTS} segments."));
        }
        let devices = self.devices.len();
        for (i, s) in self.segments.iter_mut().enumerate() {
            s.rotate = (s.rotate / 90 % 4) * 90;
            let name = s.label(i);
            if s.device >= devices {
                return Err(format!("{name}: no controller {}.", s.device + 1));
            }
            match s.kind {
                Kind::Strip if s.length == 0 => return Err(format!("{name}: a strip needs at least one LED.")),
                Kind::Matrix if !(1..=MAX_SIDE).contains(&s.width) || !(1..=MAX_SIDE).contains(&s.height) => {
                    return Err(format!("{name}: a matrix is 1 to {MAX_SIDE} LEDs on each side."));
                }
                _ => {}
            }
            if s.start >= MAX_LEDS || s.end() > MAX_LEDS {
                return Err(format!("{name}: LEDs {}..{} are past the {MAX_LEDS}-LED limit.", s.start, s.end() - 1));
            }
            if let (Some(a), Some(b)) = (s.shift_start, s.shift_full) {
                let (a, b) = clamp_start_full(a, b);
                (s.shift_start, s.shift_full) = (Some(a), Some(b));
            } else {
                s.shift_start = s.shift_start.map(|v| v.clamp(0.3, 0.98));
                s.shift_full = s.shift_full.map(|v| v.clamp(0.31, 1.0));
            }
            if s.stops.is_empty() {
                s.stops = default_stops();
            }
            s.stops.truncate(MAX_STOPS);
            for st in &mut s.stops {
                st.at = st.at.clamp(0.0, 1.0);
            }
            s.stops.sort_by(|a, b| a.at.total_cmp(&b.at));
            s.ambient_level = s.ambient_level.clamp(0.0, 1.0);
            if s.pit_blink_ms != 0 {
                s.pit_blink_ms = s.pit_blink_ms.clamp(100, 5000);
            }
            s.flags_hidden.retain(|f| *f != Flag::None);
            s.flags_hidden.sort();
            s.flags_hidden.dedup();
            let mut seen = Vec::new();
            s.roles.retain(|r| if seen.contains(r) { false } else { seen.push(*r); true });
            s.roles.truncate(MAX_ROLES);
            if s.roles.is_empty() {
                s.roles.push(Role::Off);
            }
            s.hold_ms = s.hold_ms.min(MAX_HOLD_MS);
        }
        // Overlaps, per controller.
        let mut r: Vec<(usize, &Segment)> = self.segments.iter().enumerate().collect();
        r.sort_by_key(|(_, s)| (s.device, s.start));
        for w in r.windows(2) {
            let ((ia, a), (ib, b)) = (w[0], w[1]);
            if a.device == b.device && a.end() > b.start {
                return Err(format!("{} and {} overlap (LEDs {}..{} and {}..{}).", a.label(ia), b.label(ib), a.start, a.end() - 1, b.start, b.end() - 1));
            }
        }
        Ok(self)
    }

    /// LEDs in one device's frame: up to the end of its last segment.
    pub fn device_leds(&self, device: usize) -> usize {
        self.segments.iter().filter(|s| s.device == device).map(Segment::end).max().unwrap_or(0)
    }

    /// LEDs over every device.
    pub fn total_leds(&self) -> usize {
        (0..self.devices.len()).map(|d| self.device_leds(d)).sum()
    }

    pub fn has_role(&self, r: Role) -> bool {
        self.segments.iter().any(|s| s.has(r))
    }

    /// A saved config: today's shape, or an earlier draft's, migrated:
    /// draft 1 (fixed strip + matrix A/B, one address), draft 2 (segments, one address)
    /// and draft 3 (one `role` per segment, before the priority list).
    pub fn from_saved(json: &str) -> Option<Config> {
        let mut v: serde_json::Value = serde_json::from_str(json).ok()?;
        let o = v.as_object_mut()?;
        if !o.contains_key("devices") {
            let mut d = serde_json::json!({ "name": "WLED" });
            for k in ["host", "protocol", "port"] {
                if let Some(x) = o.get(k) {
                    d[k] = x.clone();
                }
            }
            o.insert("devices".into(), serde_json::json!([d]));
        }
        if !o.contains_key("segments") && (o.contains_key("matrix_a") || o.contains_key("strip_count")) {
            let segs = migrate_v1(&serde_json::Value::Object(o.clone()));
            o.insert("segments".into(), serde_json::to_value(segs).ok()?);
        }
        if let Some(serde_json::Value::Array(segs)) = o.get_mut("segments") {
            for seg in segs.iter_mut().filter_map(|x| x.as_object_mut()) {
                if let Some(role) = seg.remove("role") {
                    seg.entry("roles").or_insert(serde_json::json!([role]));
                }
            }
        }
        serde_json::from_value(v).ok()
    }
}

/// Draft 1 stored `strip_start/strip_count`, `matrix_a`, `matrix_b` (8×8
/// each), `ambient` and `gear_digit`: A showed flags, B the shift bar (or the
/// gear when `gear_digit`).
fn migrate_v1(v: &serde_json::Value) -> Vec<Segment> {
    let u = |k: &str, d: usize| v.get(k).and_then(|x| x.as_u64()).map_or(d, |x| x as usize);
    let b = |k: &str, d: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(d);
    let mut segs = Vec::new();
    let count = u("strip_count", 0);
    if count > 0 {
        let role = if b("ambient", true) { Role::Ambient } else { Role::Off };
        segs.push(Segment { name: "Strip".into(), ..Segment::strip(u("strip_start", 0), count, role) });
    }
    let gear = b("gear_digit", false);
    for (key, name, role) in [("matrix_a", "Matrix A", Role::Flags), ("matrix_b", "Matrix B", if gear { Role::Gear } else { Role::Shift })] {
        let Some(m) = v.get(key) else { continue };
        let mu = |k: &str| m.get(k).and_then(|x| x.as_u64());
        let mut s = Segment::matrix(mu("start").unwrap_or(0) as usize, 8, 8, role);
        s.name = name.into();
        s.serpentine = m.get("serpentine").and_then(|x| x.as_bool()).unwrap_or(true);
        s.rotate = mu("rotate").unwrap_or(0) as u16;
        s.flip = m.get("flip").and_then(|x| x.as_bool()).unwrap_or(false);
        segs.push(s);
    }
    segs
}

/// One 8×8 panel serving three purposes: the pit limiter in the pit lane, the
/// flag when there is one, the gear otherwise. A preset on the Lights page.
pub fn example_multi_purpose_matrix() -> Vec<Segment> {
    vec![Segment { name: "Multi-purpose panel".into(), hold_ms: 500, ..Segment::matrix(0, 8, 8, Role::Gear).showing(&[Role::Pit, Role::Flags, Role::Gear]) }]
}

/// Example: a 300-LED ambient strip, then two chained 8×8 panels on one
/// controller — a multi-purpose panel (pit → flag → gear) and a shift panel
/// that shows the chequered flag at the finish. A preset on the Lights page
/// and in docs/lights.md, never the default.
pub fn example_strip_and_two_matrices() -> Vec<Segment> {
    let multi = example_multi_purpose_matrix().remove(0);
    vec![
        Segment { name: "Ambient strip".into(), ..Segment::strip(0, 300, Role::Ambient) },
        Segment { start: 300, ..multi },
        Segment { name: "Shift panel".into(), ..Segment::matrix(364, 8, 8, Role::Shift).showing(&[Role::Chequered, Role::Shift]) },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_small_and_generic() {
        let c = Config::default();
        assert_eq!(c.devices.len(), 1);
        assert!(c.devices[0].host.is_empty(), "no address until set up");
        assert_eq!(c.segments.len(), 1);
        assert_eq!((c.segments[0].kind, c.segments[0].count(), c.segments[0].roles.as_slice()), (Kind::Strip, 16, &[Role::Shift][..]));
        assert_eq!(c.total_leds(), 16);
        assert!(c.normalized().is_ok());
    }

    #[test]
    fn mapping_square_matches_the_8x8_rules() {
        let m = |s, r, f, x, y| matrix_index(8, 8, s, r, f, x, y);
        assert_eq!([m(false, 0, false, 0, 0), m(false, 0, false, 7, 0), m(false, 0, false, 0, 1)], [0, 7, 8]);
        assert_eq!([m(true, 0, false, 7, 1), m(true, 0, false, 0, 1), m(true, 0, false, 0, 7)], [8, 15, 63]);
        assert_eq!(m(false, 90, false, 0, 0), 56);
        assert_eq!(m(false, 180, false, 0, 0), 63);
        assert_eq!(m(false, 270, false, 0, 0), 7);
        assert_eq!(m(false, 0, true, 0, 0), 7);
    }

    #[test]
    fn mapping_is_a_bijection_for_any_size() {
        for (w, h) in [(8, 8), (16, 8), (8, 32), (5, 3), (1, 7)] {
            for r in [0, 90, 180, 270] {
                for f in [false, true] {
                    for sp in [false, true] {
                        let mut seen: Vec<usize> = (0..w * h).map(|i| matrix_index(w, h, sp, r, f, i % w, i / w)).collect();
                        seen.sort();
                        assert_eq!(seen, (0..w * h).collect::<Vec<_>>(), "{w}x{h} r{r} f{f} s{sp}");
                    }
                }
            }
        }
        assert_eq!(matrix_index(16, 8, false, 90, false, 0, 0), 15 * 8);
        assert_eq!(matrix_index(16, 8, false, 90, false, 0, 7), 15 * 8 + 7);
    }

    #[test]
    fn custom_segment_list() {
        let c = Config {
            segments: vec![
                Segment::strip(0, 24, Role::Shift),
                Segment::strip(24, 4, Role::Pit),
                Segment::matrix(28, 5, 7, Role::Gear),
                Segment::strip(100, 60, Role::Ambient),
            ],
            ..Config::default()
        }
        .normalized()
        .unwrap();
        assert_eq!(c.total_leds(), 160, "a gap is fine: LEDs 63..99 stay dark");
        assert!(c.has_role(Role::Pit) && !c.has_role(Role::Flags));
    }

    #[test]
    fn two_matrices_of_different_sizes() {
        let c = Config { segments: vec![Segment::matrix(0, 8, 8, Role::Flags), Segment::matrix(64, 32, 8, Role::Shift)], ..Config::default() }.normalized().unwrap();
        assert_eq!(c.total_leds(), 64 + 256);
    }

    #[test]
    fn zero_segments_is_valid() {
        let c = Config { segments: vec![], ..Config::default() }.normalized().unwrap();
        assert_eq!(c.total_leds(), 0);
    }

    #[test]
    fn overlap_and_range_rejected() {
        let e = Config { segments: vec![Segment::strip(0, 300, Role::Ambient), Segment::matrix(290, 8, 8, Role::Flags)], ..Config::default() }.normalized().unwrap_err();
        assert!(e.contains("overlap") && e.contains("290..353"), "{e}");
        let e = Config { segments: vec![Segment::strip(4095, 2, Role::Shift)], ..Config::default() }.normalized().unwrap_err();
        assert!(e.contains("limit"), "{e}");
        assert!(Config { segments: vec![Segment::strip(0, 0, Role::Shift)], ..Config::default() }.normalized().is_err());
        assert!(Config { segments: vec![Segment::matrix(0, 0, 8, Role::Flags)], ..Config::default() }.normalized().is_err());
        assert!(Config { enabled: true, ..Config::default() }.normalized().is_err(), "needs an address");
        assert!(Config { segments: example_strip_and_two_matrices(), ..Config::default() }.normalized().is_ok());
    }

    #[test]
    fn devices_have_their_own_chains() {
        let two = vec![Device { name: "Strip".into(), host: "10.0.0.2".into(), ..Device::default() }, Device { name: "Panels".into(), host: "10.0.0.3".into(), ..Device::default() }];
        let c = Config {
            devices: two.clone(),
            segments: vec![Segment::strip(0, 300, Role::Ambient), Segment { device: 1, ..Segment::matrix(0, 8, 8, Role::Flags) }, Segment { device: 1, ..Segment::matrix(64, 8, 8, Role::Shift) }],
            ..Config::default()
        }
        .normalized()
        .unwrap();
        assert_eq!((c.device_leds(0), c.device_leds(1), c.total_leds()), (300, 128, 428), "LED 0 on each controller: no overlap");
        let e = Config { devices: two, segments: vec![Segment { device: 2, ..Segment::strip(0, 8, Role::Shift) }], ..Config::default() }.normalized().unwrap_err();
        assert!(e.contains("no controller 3"), "{e}");
        let e = Config { devices: vec![], segments: vec![Segment { device: 1, ..Segment::strip(0, 8, Role::Shift) }], ..Config::default() }.normalized().unwrap_err();
        assert!(e.contains("no controller 2"), "an empty device list gets the default one: {e}");
    }

    #[test]
    fn options_are_tidied() {
        let mut s = Segment::strip(0, 16, Role::Shift);
        s.shift_start = Some(0.9);
        s.shift_full = Some(0.5);
        s.stops = vec![Stop { at: 0.9, colour: [1, 1, 1] }, Stop { at: -1.0, colour: [2, 2, 2] }];
        s.ambient_level = 3.0;
        s.pit_blink_ms = 20;
        s.flags_hidden = vec![Flag::Blue, Flag::None, Flag::Blue];
        let c = Config { segments: vec![s], ..Config::default() }.normalized().unwrap();
        let s = &c.segments[0];
        assert_eq!((s.shift_start, s.shift_full.map(|v| (v * 100.0).round())), (Some(0.9), Some(91.0)));
        assert_eq!(s.stops.iter().map(|x| x.at).collect::<Vec<_>>(), [0.0, 0.9], "clamped and sorted");
        assert_eq!((s.ambient_level, s.pit_blink_ms), (1.0, 100));
        assert_eq!(s.flags_hidden, [Flag::Blue]);
        assert_eq!(s.stop_colour(0.5), [2, 2, 2]);
        assert_eq!(s.stop_colour(0.95), [1, 1, 1]);
    }

    #[test]
    fn migrates_draft_1() {
        let old = r#"{"enabled":true,"host":"10.0.0.9","protocol":"drgb","port":0,"fps":50,"brightness":120,
            "strip_start":0,"strip_count":300,"matrix_a":{"start":300,"serpentine":true,"rotate":90,"flip":false},
            "matrix_b":{"start":364,"serpentine":false,"rotate":0,"flip":true},"gear_digit":true,"ambient":true,
            "shift_start":0.75,"shift_full":0.96}"#;
        let c = Config::from_saved(old).unwrap().normalized().unwrap();
        assert_eq!((c.enabled, c.fps, c.brightness), (true, 50, 120));
        assert_eq!(c.devices.len(), 1);
        assert_eq!((c.devices[0].host.as_str(), c.devices[0].protocol), ("10.0.0.9", Protocol::Drgb));
        assert_eq!(c.segments.len(), 3);
        assert_eq!((c.segments[0].kind, c.segments[0].start, c.segments[0].length, c.segments[0].roles.clone()), (Kind::Strip, 0, 300, vec![Role::Ambient]));
        let a = &c.segments[1];
        assert_eq!((a.kind, a.start, a.width, a.height, a.rotate, a.roles.clone()), (Kind::Matrix, 300, 8, 8, 90, vec![Role::Flags]));
        let b = &c.segments[2];
        assert_eq!((b.start, b.serpentine, b.flip, b.roles.clone()), (364, false, true, vec![Role::Gear]));
        assert!((c.shift_start - 0.75).abs() < 1e-6);
        let c = Config::from_saved(r#"{"strip_count":0,"matrix_a":{"start":0},"matrix_b":{"start":64},"ambient":false}"#).unwrap();
        assert_eq!(c.segments.iter().map(|s| s.fallback()).collect::<Vec<_>>(), [Role::Flags, Role::Shift]);
        assert!(Config::from_saved("not json").is_none());
    }

    #[test]
    fn migrates_draft_2_and_round_trips() {
        let d2 = r#"{"enabled":false,"host":"wled.local:4049","protocol":"ddp","port":0,"fps":40,"brightness":96,
            "segments":[{"name":"Bar","kind":"strip","start":0,"length":24,"reverse":true,"role":"shift"}],"shift_start":0.8,"shift_full":0.97}"#;
        let c = Config::from_saved(d2).unwrap().normalized().unwrap();
        assert_eq!(c.devices[0].host, "wled.local:4049");
        assert_eq!((c.segments[0].length, c.segments[0].reverse, c.segments[0].device, c.segments[0].brightness), (24, true, 0, 255), "new options take their defaults");
        assert_eq!((c.segments[0].roles.as_slice(), c.segments[0].hold_ms), (&[Role::Shift][..], 0), "one role becomes a one-entry list");
        let mut now = Config { segments: example_strip_and_two_matrices(), ..Config::default() };
        now.segments[2].flag_colours.insert(Flag::Blue, [0, 255, 255]);
        now.segments[2].fill = Fill::Centre;
        now.segments[0].ambient_mode = AmbientMode::Speed;
        now.segments[1].hold_ms = 750;
        assert_eq!(Config::from_saved(&serde_json::to_string(&now).unwrap()).unwrap(), now);
    }

    #[test]
    fn migrates_single_role_segments() {
        // As saved by #352: one `role` per segment, every role kind.
        let d3 = r#"{"devices":[{"name":"WLED","host":"","protocol":"ddp","port":0}],"segments":[
            {"kind":"strip","start":0,"length":16,"role":"shift"},{"kind":"strip","start":16,"length":4,"role":"pit"},
            {"kind":"matrix","start":20,"width":8,"height":8,"role":"flags","flag_blink":true},{"kind":"strip","start":84,"length":8,"role":"gear"},
            {"kind":"strip","start":92,"length":30,"role":"ambient"},{"kind":"strip","start":122,"length":2,"role":"off"}]}"#;
        let c = Config::from_saved(d3).unwrap().normalized().unwrap();
        let roles: Vec<Vec<Role>> = c.segments.iter().map(|s| s.roles.clone()).collect();
        assert_eq!(roles, [[Role::Shift], [Role::Pit], [Role::Flags], [Role::Gear], [Role::Ambient], [Role::Off]].map(|r| r.to_vec()));
        assert!(c.segments[2].flag_blink, "options carry over");
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("\"role\""), "saved in the new shape only");
        assert_eq!(Config::from_saved(&json).unwrap(), c);
    }

    #[test]
    fn role_lists_are_tidied() {
        let mut s = Segment::matrix(0, 8, 8, Role::Gear).showing(&[Role::Pit, Role::Flags, Role::Pit, Role::Gear]);
        s.hold_ms = 60_000;
        let c = Config { segments: vec![s, Segment::strip(64, 4, Role::Off).showing(&[])], ..Config::default() }.normalized().unwrap();
        assert_eq!(c.segments[0].roles, [Role::Pit, Role::Flags, Role::Gear], "no repeats, order kept");
        assert_eq!(c.segments[0].hold_ms, MAX_HOLD_MS);
        assert_eq!(c.segments[1].roles, [Role::Off], "an empty list is dark");
        assert!(c.has_role(Role::Flags) && c.has_role(Role::Pit) && !c.has_role(Role::Shift));
        let ex = Config { segments: example_strip_and_two_matrices(), ..Config::default() }.normalized().unwrap();
        assert_eq!(ex.segments[1].roles, [Role::Pit, Role::Flags, Role::Gear]);
        assert_eq!(ex.segments[2].roles, [Role::Chequered, Role::Shift]);
    }
}
