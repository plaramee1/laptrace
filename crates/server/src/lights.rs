//! WLED lights (#347): LED strips and matrices on one or more WLED
//! controllers, driven over UDP from the live telemetry, on any layout —
//! segments with a priority list of roles and each role's options
//! (lights_layout.rs). Each frame, each segment shows the first role in its
//! list that has something to show (pit, flag, chequered), else its last;
//! the preview reports which one won.
//!
//! The engine renders one frame per controller 30–60 times a second, keeps the
//! latest for the preview (`/api/lights/frame`), and sends each frame to its
//! controller (DDP by default, or WLED's DRGB/DNRGB; lights_ddp.rs) when the
//! master switch is on. Nothing is sent while it is off, except one black frame
//! per controller at the moment it is switched off so the lights go dark at
//! once (WLED also goes back to its own state about 2 s after packets stop,
//! which covers laptrace stopping). A saved config applies at the next frame.
//!
//! Test modes, from the Lights page, play to the real LEDs and the preview even
//! with the switch off: the orientation pattern, and a simulated lap (rpm
//! sweeps to the limiter through the gears, a yellow then a blue flag, into the
//! pit lane with the limiter and out, a chequered flag on a personal best) — no
//! game needed.
//!
//! The limiter is the game's current max rpm, else the static max rpm, raised
//! to the highest rpm seen in the car. Flags: AC/ACC `flag`, EVO
//! `flag`/`global_flag`, read from the raw graphics page; AC Rally publishes none.
//!
//! Only the real server (port 8420) sends unless LAPTRACE_LIGHTS=on: a test
//! server on a copy of the database must not drive the real lights.

pub use crate::lights_layout::{AmbientMode, Config, Device, Fill, Flag, GearFont, Kind, Role, Segment};
use crate::lights_ddp::{self, Protocol, Rgb};
use axum::extract::Query;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const SETTING: &str = "lights";
/// The test pattern runs this long.
const PATTERN_MS: u64 = 6_000;
/// The simulated lap runs this long (twice).
pub const SIM_LAP_MS: u64 = 20_000;
/// A personal best flashes the ambient segments this long.
const PB_FLASH_MS: u64 = 1_500;

/// `host`, `host:port` or `ip`; the port falls back to the protocol's.
pub fn resolve(d: &Device) -> Result<SocketAddr, String> {
    if let Ok(a) = d.host.parse::<SocketAddr>() {
        return Ok(a);
    }
    let port = if d.port == 0 { d.protocol.default_port() } else { d.port };
    let (host, port) = match d.host.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h, p.parse().map_err(|_| format!("Bad port in {}", d.host))?),
        _ => (d.host.as_str(), port),
    };
    (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("Cannot find {host}: {e}"))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| format!("No IPv4 address for {host}"))
}

// ---------------------------------------------------------------- scene

/// The flag shown to the player, from the raw graphics page.
/// AC (SharedFileOut.h) `flag` @268: 0 none, 1 blue, 2 yellow, 3 black, 4 white,
/// 5 chequered, 6 penalty. ACC @1224: the same plus 7 green, 8 orange.
/// EVO `flag` @2404 (else `global_flag` @2408), community docs, unverified live:
/// 1 white, 2 green, 3 red, 4 blue, 5 yellow, 6 black, 7 black/white, 8 chequered, 9 orange.
pub fn decode_flag(game: laptrace_proto::Game, g: &[u8]) -> Flag {
    use laptrace_proto::Game;
    let at = |o: usize| g.get(o..o + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
    let kunos = |v| match v {
        1 => Flag::Blue,
        2 => Flag::Yellow,
        3 => Flag::Black,
        4 => Flag::White,
        5 => Flag::Chequered,
        6 => Flag::BlackWhite,
        7 => Flag::Green,
        8 => Flag::Orange,
        _ => Flag::None,
    };
    let evo = |v| match v {
        1 => Flag::White,
        2 => Flag::Green,
        3 => Flag::Red,
        4 => Flag::Blue,
        5 => Flag::Yellow,
        6 => Flag::Black,
        7 => Flag::BlackWhite,
        8 => Flag::Chequered,
        9 => Flag::Orange,
        _ => Flag::None,
    };
    match game {
        Game::Ac => match at(crate::ac::FLAG) {
            v @ 1..=6 => kunos(v),
            _ => Flag::None,
        },
        Game::Acc => kunos(at(crate::acc::acc_off::FLAG)),
        Game::Evo => match evo(at(crate::acc::evo_off::FLAG)) {
            Flag::None => evo(at(crate::acc::evo_off::GLOBAL_FLAG)),
            f => f,
        },
        Game::Rally => Flag::None,
    }
}

/// What the lights need from the live telemetry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// A game is sending.
    pub connected: bool,
    /// Live session, not a menu, pause or replay.
    pub driving: bool,
    pub rpm: f32,
    pub limiter: f32,
    /// Raw gear: 0 R, 1 N, 2 = first.
    pub gear: i32,
    pub pit_limiter: bool,
    /// In the pit lane (or the pit box).
    pub in_pit_lane: bool,
    pub flag: Flag,
    pub speed_kmh: f32,
    /// Pedals, 0–1.
    pub gas: f32,
    pub brake: f32,
    /// Position round the lap, 0–1.
    pub norm_pos: f32,
    pub completed_laps: i32,
    pub last_ms: i32,
    /// The personal best for the combo, when there is one.
    pub ref_ms: Option<i32>,
}

/// The simulated lap of the Test mode, at `t` ms (repeats every SIM_LAP_MS):
/// 0–9 s rpm sweeps to the limiter in gears 1–6; 9–11.5 s yellow flag, braking;
/// 11.5–13 s blue flag; 13–16.5 s in the pit lane with the limiter; 16.5–18 s
/// back out on track; 18–20 s chequered flag on a lap faster than the
/// reference (a personal best).
pub fn sim_lap(t: u64) -> Scene {
    const LIMITER: f32 = 8000.0;
    let lap = (t / SIM_LAP_MS) as i32;
    let t = t % SIM_LAP_MS;
    let s = t as f32 / 1000.0;
    let mut sc = Scene {
        connected: true,
        driving: true,
        limiter: LIMITER,
        norm_pos: t as f32 / SIM_LAP_MS as f32,
        completed_laps: lap * 2 + i32::from(t >= 18_000),
        last_ms: 79_500,
        ref_ms: Some(80_000),
        ..Scene::default()
    };
    if s < 9.0 {
        let g = (s / 1.5) as i32; // 0..5
        let in_gear = (s % 1.5) / 1.5;
        sc.gear = g + 2;
        sc.rpm = 4500.0 + (LIMITER * 0.99 - 4500.0) * (in_gear * 1.15).min(1.0);
        sc.speed_kmh = 60.0 + s * 22.0;
        sc.gas = 1.0;
    } else if s < 13.0 {
        sc.flag = if s < 11.5 { Flag::Yellow } else { Flag::Blue };
        sc.gear = 5;
        sc.rpm = 6200.0;
        sc.speed_kmh = 180.0;
        sc.brake = if s < 10.0 { 0.8 } else { 0.0 };
        sc.gas = 1.0 - sc.brake;
    } else if s < 16.5 {
        sc.in_pit_lane = true;
        sc.pit_limiter = true;
        sc.gear = 3;
        sc.rpm = 3500.0;
        sc.speed_kmh = 60.0;
        sc.gas = 0.3;
    } else if s < 18.0 {
        // Out of the pits: through the gears again.
        sc.gear = if s < 17.2 { 3 } else { 4 };
        sc.rpm = 5500.0 + (s - 16.5) * 1200.0;
        sc.speed_kmh = 90.0 + (s - 16.5) * 40.0;
        sc.gas = 1.0;
    } else {
        sc.flag = Flag::Chequered;
        sc.gear = 6;
        sc.rpm = 7000.0;
        sc.speed_kmh = 230.0;
        sc.gas = 1.0;
    }
    sc
}

// ---------------------------------------------------------------- render

const OFF: Rgb = [0, 0, 0];
const RED: Rgb = [255, 0, 0];
const GREEN: Rgb = [0, 200, 0];
const BLUE: Rgb = [0, 70, 255];
const PURPLE: Rgb = [170, 60, 255];
const GREY: Rgb = [60, 60, 60];

fn blink(t_ms: u64, period_ms: u64) -> bool {
    period_ms < 2 || (t_ms / (period_ms / 2)) % 2 == 0
}

fn scale(c: Rgb, k: f32) -> Rgb {
    c.map(|v| (v as f32 * k).round().clamp(0.0, 255.0) as u8)
}

fn mix(a: Rgb, b: Rgb, k: f32) -> Rgb {
    [0, 1, 2].map(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * k).round().clamp(0.0, 255.0) as u8)
}

/// Columns lit out of `n`, and whether the bar is at the limiter.
pub fn shift_fill(rpm: f32, limiter: f32, start: f32, full: f32, n: usize) -> (usize, bool) {
    if limiter <= 0.0 || rpm <= 0.0 {
        return (0, false);
    }
    let r = rpm / limiter;
    if r >= full {
        return (n, true);
    }
    let f = ((r - start) / (full - start)).clamp(0.0, 1.0);
    ((f * n as f32).ceil() as usize, false)
}

/// Where column `i` of `n` sits along the bar (0 = lights first, 1 = last), by fill mode.
pub fn fill_pos(fill: Fill, i: usize, n: usize) -> f32 {
    let p = (i as f32 + 0.5) / n as f32;
    let d = ((i as f32 + 0.5) - n as f32 / 2.0).abs() / (n as f32 / 2.0);
    match fill {
        Fill::Start => p,
        Fill::Centre => d,
        Fill::Edges => 1.0 - d,
    }
}

/// The shift bar over `n` columns, with this segment's options.
fn shift_columns(seg: &Segment, s: &Scene, c: &Config, n: usize, t: u64) -> Vec<Rgb> {
    let start = seg.shift_start.unwrap_or(c.shift_start);
    let full = seg.shift_full.unwrap_or(c.shift_full).max(start + 0.01);
    let (lit, limit) = shift_fill(s.rpm, s.limiter, start, full, n);
    if limit {
        return vec![if blink(t, 125) { seg.limit_colour } else { OFF }; n];
    }
    let upto = lit as f32 / n.max(1) as f32;
    (0..n)
        .map(|i| {
            let p = fill_pos(seg.fill, i, n);
            if p < upto { seg.stop_colour(p) } else { OFF }
        })
        .collect()
}

/// The pit limiter over `n` columns: halves blink in turn (steady when the period is 0).
fn pit_columns(colour: Rgb, period: u32, n: usize, t: u64) -> Vec<Rgb> {
    if period == 0 {
        return vec![colour; n];
    }
    let left = blink(t, period as u64);
    (0..n).map(|i| if (i < n.div_ceil(2)) == left { colour } else { OFF }).collect()
}

/// A picture as seen: width × height, row-major.
pub type Pic = Vec<Rgb>;

fn columns_pic(cols: &[Rgb], h: usize) -> Pic {
    (0..h).flat_map(|_| cols.iter().copied()).collect()
}

/// A flag drawn on any `w`×`h` (a strip is `n`×1), in `colour`.
pub fn flag_pic(f: Flag, colour: Rgb, w: usize, h: usize) -> Pic {
    let cell = if h == 1 { 2 } else { (w.min(h) / 4).max(1) };
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let edge = x == 0 || x == w - 1 || (h > 1 && (y == 0 || y == h - 1));
            let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
            out.push(match f {
                Flag::None => OFF,
                Flag::Green | Flag::Yellow | Flag::Blue | Flag::White | Flag::Red => colour,
                Flag::Chequered => {
                    if (x / cell + y / cell) % 2 == 0 {
                        colour
                    } else {
                        OFF
                    }
                }
                // Black does not light: a frame round a dark flag.
                Flag::Black => {
                    if edge {
                        colour
                    } else {
                        OFF
                    }
                }
                Flag::BlackWhite => {
                    if u + v > 1.0 {
                        colour
                    } else if edge {
                        GREY
                    } else {
                        OFF
                    }
                }
                Flag::Orange => {
                    let (dx, dy) = ((u - 0.5) * 2.0, if h == 1 { 0.0 } else { (v - 0.5) * 2.0 });
                    if dx * dx + dy * dy <= 0.41 {
                        colour
                    } else if edge {
                        GREY
                    } else {
                        OFF
                    }
                }
            });
        }
    }
    out
}

/// 5×7 digits, one byte per row, bit 4 = leftmost column.
fn glyph_large(ch: char) -> [u8; 7] {
    match ch {
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        _ => [0; 7],
    }
}

/// 3×5 digits, one byte per row, bit 2 = leftmost column.
fn glyph_small(ch: char) -> [u8; 5] {
    match ch {
        'R' => [6, 5, 6, 5, 5],
        'N' => [5, 7, 7, 5, 5],
        '1' => [2, 6, 2, 2, 7],
        '2' => [6, 1, 2, 4, 7],
        '3' => [6, 1, 2, 1, 6],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 6, 1, 6],
        '6' => [3, 4, 7, 5, 7],
        '7' => [7, 1, 2, 2, 2],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 6],
        _ => [0; 5],
    }
}

/// The gear: a digit centred on a matrix (clipped if it does not fit); on a
/// strip, one LED per forward gear, the first LED red for reverse. Red near
/// the limiter and flashing at it (in the limiter colour), else the gear colour.
fn gear_pic(seg: &Segment, s: &Scene, c: &Config, w: usize, h: usize, t: u64) -> Pic {
    let start = seg.shift_start.unwrap_or(c.shift_start);
    let full = seg.shift_full.unwrap_or(c.shift_full).max(start + 0.01);
    let (lit, limit) = shift_fill(s.rpm, s.limiter, start, full, 8);
    let colour = if limit {
        if blink(t, 125) { seg.limit_colour } else { OFF }
    } else if lit >= 7 {
        RED
    } else {
        seg.gear_colour
    };
    let mut p = vec![OFF; w * h];
    if h == 1 {
        match s.gear {
            0 => p[0] = RED,
            1 => {}
            g => p.iter_mut().take((g - 1) as usize).for_each(|x| *x = colour),
        }
        return p;
    }
    let label = crate::ac::gear_label(s.gear);
    let ch = label.chars().next().filter(|_| label.len() == 1).unwrap_or(' ');
    let rows: Vec<u8> = match seg.gear_font {
        GearFont::Large => glyph_large(ch).to_vec(),
        GearFont::Small => glyph_small(ch).to_vec(),
    };
    let gw = if seg.gear_font == GearFont::Large { 5 } else { 3 };
    let (ox, oy) = (w.saturating_sub(gw) / 2, h.saturating_sub(rows.len()) / 2);
    for (gy, bits) in rows.iter().enumerate() {
        for gx in 0..gw {
            let (x, y) = (ox + gx, oy + gy);
            if bits & (1 << (gw - 1 - gx)) != 0 && x < w && y < h {
                p[y * w + x] = colour;
            }
        }
    }
    p
}

fn hue(h: f32) -> Rgb {
    let x = h * 6.0;
    let f = |o: f32| ((((x + o) % 6.0) - 3.0).abs() - 1.0).clamp(0.0, 1.0);
    [(f(0.0) * 255.0) as u8, (f(4.0) * 255.0) as u8, (f(2.0) * 255.0) as u8]
}

fn shown_flag(seg: &Segment, f: Flag) -> bool {
    f != Flag::None && !seg.flags_hidden.contains(&f)
}

/// Whether a role has something to show now: the pit limiter on or in the pit
/// lane, a flag this segment shows, the chequered flag; the others always.
pub fn active(seg: &Segment, r: Role, s: &Scene) -> bool {
    match r {
        Role::Pit => s.driving && (s.pit_limiter || s.in_pit_lane),
        Role::Flags => s.driving && shown_flag(seg, s.flag),
        Role::Chequered => s.driving && s.flag == Flag::Chequered,
        _ => true,
    }
}

/// The role a segment shows now (no hold): the first active one in its list, else the last.
pub fn winner(seg: &Segment, s: &Scene) -> Role {
    seg.roles.iter().copied().find(|&r| active(seg, r, s)).unwrap_or(seg.fallback())
}

/// A pit/flag/chequered role kept on screen after it stopped being active.
#[derive(Clone, Copy, Debug)]
struct Held {
    role: Role,
    flag: Flag,
    until: u64,
}

/// Remembers what spans frames: the PB flash, each segment's hold, and the role each segment showed last.
#[derive(Default)]
pub struct Renderer {
    laps: Option<i32>,
    prev_ref: Option<i32>,
    pb_from: Option<u64>,
    held: Vec<Option<Held>>,
    /// The role each segment showed in the last frame.
    pub showing: Vec<Role>,
}

impl Renderer {
    /// The role segment `i` shows now, with its hold, and the scene to draw it from
    /// (a held flag or pit limiter is drawn as it was).
    fn pick(&mut self, i: usize, seg: &Segment, s: &Scene, t: u64) -> (Role, Scene) {
        if self.held.len() <= i {
            self.held.resize(i + 1, None);
        }
        let now = winner(seg, s);
        if seg.hold_ms == 0 || !s.driving {
            self.held[i] = None;
            return (now, s.clone());
        }
        let rank = |r: Role| seg.roles.iter().position(|&x| x == r).unwrap_or(usize::MAX);
        if let Some(h) = self.held[i].filter(|h| t < h.until && rank(h.role) < rank(now)) {
            let sc = Scene { flag: h.flag, pit_limiter: s.pit_limiter || h.role == Role::Pit, ..s.clone() };
            return (h.role, sc);
        }
        self.held[i] = now.conditional().then_some(Held { role: now, flag: s.flag, until: t + seg.hold_ms as u64 });
        (now, s.clone())
    }

    /// Ambient light over `n` LEDs, with this segment's mode, colour and level.
    pub fn ambient(&self, seg: &Segment, s: &Scene, t: u64, n: usize) -> Vec<Rgb> {
        let level = seg.ambient_level;
        if let Some(from) = self.pb_from.filter(|&f| t < f + PB_FLASH_MS) {
            let left = (from + PB_FLASH_MS - t) as f32;
            let k = (left / 500.0).min(1.0);
            let on = (t - from) / 150 % 2 == 0 || t - from > 600;
            return vec![if on { scale(PURPLE, k) } else { OFF }; n];
        }
        if seg.ambient_mode == AmbientMode::Fixed {
            return vec![scale(seg.ambient_colour, level); n];
        }
        if !s.connected {
            // Slow drift of colour along the segment, dim.
            return (0..n)
                .map(|i| {
                    let h = (i as f32 / n.max(1) as f32 + t as f32 / 60_000.0).fract();
                    let breathe = 0.5 + 0.2 * ((t as f32 / 4000.0) * std::f32::consts::TAU).sin();
                    scale(hue(h), breathe * level)
                })
                .collect();
        }
        let c = match seg.ambient_mode {
            AmbientMode::Lap => hue(s.norm_pos.rem_euclid(1.0)),
            AmbientMode::Speed => {
                let k = (s.speed_kmh / 300.0).clamp(0.0, 1.0);
                if k < 0.5 { mix(BLUE, GREEN, k * 2.0) } else { mix(GREEN, RED, (k - 0.5) * 2.0) }
            }
            AmbientMode::Pedals => mix(scale(GREEN, s.gas.clamp(0.0, 1.0)), RED, s.brake.clamp(0.0, 1.0)),
            _ => match s.flag {
                Flag::None => scale(seg.ambient_colour, 0.3),
                Flag::Black | Flag::BlackWhite => [70, 70, 70],
                f => seg.flag_colour(f),
            },
        };
        vec![scale(c, level); n]
    }

    /// What a segment shows now, as seen (row-major, its own width × height), before brightness; no hold.
    #[cfg(test)]
    pub fn segment(&self, seg: &Segment, s: &Scene, c: &Config, t: u64) -> Pic {
        self.draw(seg, winner(seg, s), s, c, t)
    }

    /// One role on a segment.
    pub fn draw(&self, seg: &Segment, role: Role, s: &Scene, c: &Config, t: u64) -> Pic {
        let (w, h) = seg.size();
        let dark = vec![OFF; w * h];
        if role == Role::Ambient {
            return self.ambient(seg, s, t, w * h);
        }
        if !s.driving {
            return dark;
        }
        let shown = |f: Flag| shown_flag(seg, f);
        match role {
            Role::Shift => {
                if shown(s.flag) && !c.has_role(Role::Flags) {
                    flag_pic(s.flag, seg.flag_colour(s.flag), w, h)
                } else if s.pit_limiter && !c.has_role(Role::Pit) {
                    columns_pic(&pit_columns(seg.pit_colour, seg.pit_blink_ms, w, t), h)
                } else {
                    columns_pic(&shift_columns(seg, s, c, w, t), h)
                }
            }
            Role::Flags if shown(s.flag) && (!seg.flag_blink || blink(t, 600)) => flag_pic(s.flag, seg.flag_colour(s.flag), w, h),
            Role::Pit if s.pit_limiter || s.in_pit_lane => columns_pic(&pit_columns(seg.pit_colour, seg.pit_blink_ms, w, t), h),
            Role::Chequered if s.flag == Flag::Chequered => flag_pic(Flag::Chequered, seg.flag_colour(Flag::Chequered), w, h),
            Role::Gear => gear_pic(seg, s, c, w, h, t),
            _ => dark,
        }
    }

    /// Track lap ends; call once per frame before drawing.
    pub fn update(&mut self, s: &Scene, t: u64) {
        if self.laps.is_some_and(|l| s.completed_laps > l) && s.last_ms > 0 && self.prev_ref.is_some_and(|r| s.last_ms < r) {
            self.pb_from = Some(t);
        }
        self.laps = Some(s.completed_laps);
        self.prev_ref = s.ref_ms;
    }

    /// One frame per device.
    pub fn render(&mut self, s: &Scene, c: &Config, t: u64) -> Vec<Vec<Rgb>> {
        self.update(s, t);
        let mut frames: Vec<Vec<Rgb>> = (0..c.devices.len()).map(|d| vec![OFF; c.device_leds(d)]).collect();
        self.showing.clear();
        for (i, seg) in c.segments.iter().enumerate() {
            let (role, sc) = self.pick(i, seg, s, t);
            let pic = self.draw(seg, role, &sc, c, t);
            self.showing.push(role);
            if let Some(f) = frames.get_mut(seg.device) {
                put(f, seg, &pic, seg.brightness);
            }
        }
        self.held.truncate(c.segments.len());
        for f in &mut frames {
            cap(f, c.brightness);
        }
        frames
    }
}

/// Write a segment's picture into its device's frame through its wiring.
fn put(leds: &mut [Rgb], seg: &Segment, pic: &[Rgb], brightness: u8) {
    let (w, _) = seg.size();
    let k = brightness as f32 / 255.0;
    for (i, c) in pic.iter().enumerate() {
        if let Some(l) = leds.get_mut(seg.start + seg.index(i % w, i / w)) {
            *l = scale(*c, k);
        }
    }
}

fn cap(leds: &mut [Rgb], brightness: u8) {
    let k = brightness as f32 / 255.0;
    for l in leds.iter_mut() {
        *l = scale(*l, k);
    }
}

/// Orientation check: on every matrix, (0,0) red, the rest of the top row
/// green, the rest of the left column blue, and the n-th matrix n−1 more red
/// dots down the diagonal; a colour wheel chasing along every strip.
pub fn test_pattern(c: &Config, t: u64) -> Vec<Vec<Rgb>> {
    let mut frames: Vec<Vec<Rgb>> = (0..c.devices.len()).map(|d| vec![OFF; c.device_leds(d)]).collect();
    let mut nth = 0;
    for seg in &c.segments {
        let (w, h) = seg.size();
        let pic: Pic = match seg.kind {
            Kind::Strip => (0..w).map(|i| hue((i as f32 / 60.0 - t as f32 / 2000.0).rem_euclid(1.0))).collect(),
            Kind::Matrix => {
                let mut p = vec![OFF; w * h];
                (1..w).for_each(|x| p[x] = GREEN);
                (1..h).for_each(|y| p[y * w] = BLUE);
                for d in 0..=nth.min(w.min(h) - 1) {
                    p[d * w + d] = RED;
                }
                nth += 1;
                p
            }
        };
        if let Some(f) = frames.get_mut(seg.device) {
            put(f, seg, &pic, 255);
        }
    }
    for f in &mut frames {
        cap(f, c.brightness);
    }
    frames
}

// ---------------------------------------------------------------- engine

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestKind {
    Pattern,
    Lap,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct DeviceStatus {
    pub sending: bool,
    pub address: Option<String>,
    pub error: Option<String>,
    pub leds: usize,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Status {
    /// Frames are going to at least one controller now.
    pub sending: bool,
    /// False on a test server (LAPTRACE_LIGHTS unset): renders, never sends.
    pub can_send: bool,
    /// The test running now, if any.
    pub testing: Option<TestKind>,
    /// First error of any controller.
    pub error: Option<String>,
    pub devices: Vec<DeviceStatus>,
    pub packets: u64,
    pub frames_sent: u64,
    /// Frames rendered in the last second.
    pub fps: u32,
    pub total_leds: usize,
}

pub struct Engine {
    cfg: Mutex<Config>,
    can_send: bool,
    frames: Mutex<Vec<Vec<Rgb>>>,
    /// The role each segment showed in the latest frame (empty during the test pattern).
    showing: Mutex<Vec<Role>>,
    status: Mutex<Status>,
    test: Mutex<Option<(TestKind, Instant)>>,
    stop: AtomicBool,
    packets: AtomicU64,
    frames_sent: AtomicU64,
}

/// Per-device sending state inside the engine thread.
#[derive(Default)]
struct Link {
    key: String,
    addr: Option<Result<SocketAddr, String>>,
    resolved: Option<Instant>,
    /// Where the last frame went, for the black frame when sending stops.
    last: Option<(SocketAddr, Protocol, usize)>,
}

impl Engine {
    pub fn start(cfg: Config, can_send: bool, mut scene: impl FnMut() -> Scene + Send + 'static) -> Arc<Engine> {
        let e = Arc::new(Engine {
            cfg: Mutex::new(cfg),
            can_send,
            frames: Mutex::default(),
            showing: Mutex::default(),
            status: Mutex::default(),
            test: Mutex::default(),
            stop: AtomicBool::new(false),
            packets: AtomicU64::new(0),
            frames_sent: AtomicU64::new(0),
        });
        let me = e.clone();
        std::thread::Builder::new().name("lights".into()).spawn(move || me.run(&mut scene)).expect("lights thread");
        e
    }

    pub fn config(&self) -> Config {
        self.cfg.lock().unwrap().clone()
    }

    pub fn set_config(&self, c: Config) {
        *self.cfg.lock().unwrap() = c;
    }

    pub fn status(&self) -> Status {
        let mut s = self.status.lock().unwrap().clone();
        s.packets = self.packets.load(Ordering::Relaxed);
        s.frames_sent = self.frames_sent.load(Ordering::Relaxed);
        s
    }

    /// The latest frame of each device.
    pub fn frames(&self) -> Vec<Vec<Rgb>> {
        self.frames.lock().unwrap().clone()
    }

    /// The role each segment showed in the latest frame.
    pub fn showing(&self) -> Vec<Role> {
        self.showing.lock().unwrap().clone()
    }

    pub fn test(&self, kind: TestKind) {
        *self.test.lock().unwrap() = Some((kind, Instant::now()));
    }

    pub fn stop_test(&self) {
        *self.test.lock().unwrap() = None;
    }

    #[cfg(test)]
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn run(&self, scene: &mut dyn FnMut() -> Scene) {
        let t0 = Instant::now();
        let mut live = Renderer::default();
        let mut sim = Renderer::default();
        let mut sock: Option<UdpSocket> = None;
        let mut links: Vec<Link> = Vec::new();
        let mut seq: u8 = 0;
        let mut rendered = 0u32;
        let mut mark = Instant::now();
        let mut next = Instant::now();
        while !self.stop.load(Ordering::Relaxed) {
            let c = self.config();
            let t = t0.elapsed().as_millis() as u64;
            let testing = {
                let mut g = self.test.lock().unwrap();
                let long = |k| if k == TestKind::Pattern { PATTERN_MS } else { 2 * SIM_LAP_MS };
                if g.is_some_and(|(k, at)| at.elapsed() >= Duration::from_millis(long(k))) {
                    *g = None;
                }
                *g
            };
            let s = scene();
            live.update(&s, t);
            let (frames, showing) = match testing {
                Some((TestKind::Pattern, _)) => (test_pattern(&c, t), Vec::new()),
                Some((TestKind::Lap, at)) => (sim.render(&sim_lap(at.elapsed().as_millis() as u64), &c, t), sim.showing.clone()),
                None => {
                    sim = Renderer::default();
                    (live.render(&s, &c, t), live.showing.clone())
                }
            };
            *self.showing.lock().unwrap() = showing;
            let on = self.can_send && (c.enabled || testing.is_some());
            if sock.is_none() && on {
                sock = UdpSocket::bind(("0.0.0.0", 0)).ok();
            }
            links.resize_with(c.devices.len().max(links.len()), Link::default);
            let mut dev_status = Vec::with_capacity(c.devices.len());
            seq = seq.wrapping_add(1);
            for (i, link) in links.iter_mut().enumerate() {
                let dev = c.devices.get(i);
                let leds = frames.get(i).map_or(&[][..], |f| &f[..]);
                let want = on && dev.is_some_and(|d| !d.host.is_empty()) && !leds.is_empty();
                let mut st = DeviceStatus { leds: leds.len(), ..DeviceStatus::default() };
                let mut sent = None;
                if let (true, Some(d), Some(sk)) = (want, dev, &sock) {
                    let key = d.addr_key();
                    let stale = link.key != key || link.addr.is_none() || (link.addr.as_ref().is_some_and(|a| a.is_err()) && link.resolved.is_none_or(|r| r.elapsed() > Duration::from_secs(5)));
                    if stale {
                        link.key = key;
                        link.addr = Some(resolve(d));
                        link.resolved = Some(Instant::now());
                    }
                    match link.addr.clone() {
                        Some(Ok(to)) => {
                            for p in lights_ddp::packets(d.protocol, leds, seq) {
                                match sk.send_to(&p, to) {
                                    Ok(_) => {
                                        self.packets.fetch_add(1, Ordering::Relaxed);
                                    }
                                    Err(e) => st.error = Some(format!("Send to {to}: {e}")),
                                }
                            }
                            self.frames_sent.fetch_add(1, Ordering::Relaxed);
                            sent = Some((to, d.protocol, leds.len()));
                            st.address = Some(to.to_string());
                        }
                        Some(Err(e)) => st.error = Some(e),
                        None => {}
                    }
                }
                match (sent, link.last.take(), &sock) {
                    (Some(now), _, _) => link.last = Some(now),
                    // Just stopped: one black frame, then silence.
                    (None, Some((to, proto, n)), Some(sk)) => {
                        for p in lights_ddp::packets(proto, &vec![OFF; n], seq) {
                            if sk.send_to(&p, to).is_ok() {
                                self.packets.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    _ => {}
                }
                st.sending = link.last.is_some();
                if i < c.devices.len() {
                    dev_status.push(st);
                }
            }
            links.truncate(c.devices.len().max(links.iter().rposition(|l| l.last.is_some()).map_or(0, |p| p + 1)));
            *self.frames.lock().unwrap() = frames;
            rendered += 1;
            {
                let mut st = self.status.lock().unwrap();
                st.sending = dev_status.iter().any(|d| d.sending);
                st.can_send = self.can_send;
                st.testing = testing.map(|(k, _)| k);
                st.error = dev_status.iter().find_map(|d| d.error.clone());
                st.devices = dev_status;
                st.total_leds = c.total_leds();
                if mark.elapsed() >= Duration::from_secs(1) {
                    st.fps = rendered;
                    rendered = 0;
                    mark = Instant::now();
                }
            }
            next += Duration::from_micros(1_000_000 / c.fps.clamp(1, 60) as u64);
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now;
            }
        }
    }
}

// ---------------------------------------------------------------- live hook

static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();

fn load(db: &PathBuf) -> Config {
    crate::store::open(db)
        .ok()
        .and_then(|c| crate::store::setting(&c, SETTING))
        .and_then(|v| Config::from_saved(&v))
        .and_then(|c| c.normalized().ok())
        .unwrap_or_default()
}

/// The scene from the live telemetry.
fn live_scene(app: &crate::Shared, peak: &mut (String, f32)) -> Scene {
    let (mut s, car) = {
        let l = app.live.lock().unwrap();
        let connected = l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
        let g = l.graphics.as_ref();
        let p = l.physics.as_ref();
        let limiter = p.map(|p| p.current_max_rpm).filter(|&r| r > 0).or(l.statics.as_ref().map(|s| s.max_rpm)).unwrap_or(0);
        let flag = match l.game {
            Some(game) if connected => decode_flag(game, &l.raw[laptrace_proto::Page::Graphics as usize - 1]),
            _ => Flag::None,
        };
        (
            Scene {
                connected,
                driving: connected && g.is_some_and(|g| g.status == 2),
                rpm: p.map_or(0.0, |p| p.rpm as f32),
                limiter: limiter as f32,
                gear: p.map_or(1, |p| p.gear_raw),
                pit_limiter: p.is_some_and(|p| p.pit_limiter != 0),
                in_pit_lane: g.is_some_and(|g| g.is_in_pit != 0) || l.cars.as_ref().and_then(|c| c.cars.iter().find(|x| !x.ai && !x.remote)).is_some_and(|c| c.in_pitlane),
                flag,
                speed_kmh: p.map_or(0.0, |p| p.speed_kmh),
                gas: p.map_or(0.0, |p| p.gas),
                brake: p.map_or(0.0, |p| p.brake),
                norm_pos: g.map_or(0.0, |g| g.norm_pos),
                completed_laps: g.map_or(0, |g| g.completed_laps),
                last_ms: g.map_or(0, |g| g.last_ms),
                ref_ms: None,
            },
            l.statics.as_ref().map(|s| s.car.clone()).unwrap_or_default(),
        )
    };
    s.ref_ms = app.reference.lock().unwrap().as_ref().map(|(_, r)| r.lap_ms);
    // The limiter is at least the highest rpm seen in this car.
    if peak.0 != car {
        *peak = (car, 0.0);
    }
    peak.1 = peak.1.max(s.rpm);
    s.limiter = s.limiter.max(peak.1);
    s
}

pub fn spawn(app: crate::Shared, can_send: bool) {
    let cfg = load(&app.db_path);
    let mut peak = (String::new(), 0.0);
    let e = Engine::start(cfg, can_send, move || live_scene(&app, &mut peak));
    let _ = ENGINE.set(e);
}

fn engine() -> Result<&'static Arc<Engine>, (StatusCode, String)> {
    ENGINE.get().ok_or((StatusCode::SERVICE_UNAVAILABLE, "Lights not started".into()))
}

// ---------------------------------------------------------------- HTTP

pub async fn get_http() -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let e = engine()?;
    Ok(Json(serde_json::json!({
        "config": e.config(),
        "status": e.status(),
        "defaults": Config::default(),
        "segment_defaults": Segment::default(),
        "example": crate::lights_layout::example_strip_and_two_matrices(),
        "multi": crate::lights_layout::example_multi_purpose_matrix(),
    })))
}

pub async fn put_config_http(axum::extract::State(app): axum::extract::State<crate::Shared>, Json(c): Json<Config>) -> Result<Json<Config>, (StatusCode, String)> {
    let e = engine()?;
    let c = c.normalized().map_err(|m| (StatusCode::BAD_REQUEST, m))?;
    let json = serde_json::to_string(&c).unwrap();
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || crate::store::open(&db).and_then(|conn| crate::store::set_setting(&conn, SETTING, &json)))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    e.set_config(c.clone());
    Ok(Json(c))
}

/// `?kind=pattern` (default), `lap` (simulated telemetry) or `stop`.
pub async fn test_http(Query(q): Query<HashMap<String, String>>) -> Result<Json<Status>, (StatusCode, String)> {
    let e = engine()?;
    match q.get("kind").map(String::as_str).unwrap_or("pattern") {
        "stop" => e.stop_test(),
        k => {
            let kind = if k == "lap" { TestKind::Lap } else { TestKind::Pattern };
            if e.config().devices.iter().all(|d| d.host.is_empty()) {
                // Still plays in the preview.
                e.test(kind);
                return Err((StatusCode::CONFLICT, "Playing in the preview only: enter a controller's address and save to see it on the LEDs.".into()));
            }
            e.test(kind);
        }
    }
    Ok(Json(e.status()))
}

/// Can the controller's address be found? (DNS only: UDP has no handshake, so
/// "reachable" is not known until LEDs light.)
pub async fn check_http(Json(d): Json<Device>) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let r = tokio::task::spawn_blocking(move || resolve(&d)).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match r {
        Ok(a) => Ok(Json(serde_json::json!({ "address": a.to_string() }))),
        Err(m) => Err((StatusCode::BAD_REQUEST, m)),
    }
}

fn hex(f: &[Rgb]) -> String {
    let mut s = String::with_capacity(f.len() * 6);
    for c in f {
        for v in c {
            s.push_str(&format!("{v:02x}"));
        }
    }
    s
}

/// The latest frame of every device (hex RGB per LED, in WLED's order), with the layout, for the preview.
pub async fn frame_http() -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let e = engine()?;
    let c = e.config();
    Ok(Json(serde_json::json!({
        "devices": e.frames().iter().map(|f| hex(f)).collect::<Vec<_>>(),
        "segments": c.segments,
        "showing": e.showing(),
        "brightness": c.brightness,
        "status": e.status(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lights_layout::{example_strip_and_two_matrices, Stop};

    const AMBER: Rgb = [255, 140, 0];
    const ORANGE: Rgb = [255, 90, 0];
    const YELLOW: Rgb = [255, 190, 0];
    const WHITE: Rgb = [210, 210, 210];

    fn cfg(segments: Vec<Segment>) -> Config {
        Config { brightness: 255, segments, ..Config::default() }
    }

    fn example() -> Config {
        cfg(example_strip_and_two_matrices())
    }

    /// The example as it was before priority lists: a flags-only panel and a shift-only panel.
    fn single_role_example() -> Config {
        cfg(vec![Segment::strip(0, 300, Role::Ambient), Segment::matrix(300, 8, 8, Role::Flags), Segment::matrix(364, 8, 8, Role::Shift)])
    }

    fn driving(rpm: f32) -> Scene {
        Scene { connected: true, driving: true, rpm, limiter: 8000.0, gear: 4, ..Scene::default() }
    }

    /// The picture a segment shows, as seen.
    fn pic(c: &Config, i: usize, s: &Scene, t: u64) -> Pic {
        Renderer::default().segment(&c.segments[i], s, c, t)
    }

    fn frame(c: &Config, s: &Scene, t: u64) -> Vec<Rgb> {
        Renderer::default().render(s, c, t).remove(0)
    }

    #[test]
    fn example_frame_layout() {
        let c = example();
        let leds = test_pattern(&c, 0).remove(0);
        assert_eq!(leds.len(), 428);
        assert_eq!(leds[300], RED, "first panel (0,0) is LED 300");
        assert_eq!(leds[364], RED, "second panel (0,0) is LED 364");
        assert_eq!(leds[364 + 14], RED, "second panel (1,1) on a zig-zag panel is 14");
        assert_eq!(leds[300 + 14], OFF, "first panel has no second red dot");
        assert_eq!(leds[300 + 7], GREEN);
        assert_eq!(leds[300 + 15], BLUE, "(0,1) on a zig-zag panel is 15");
    }

    #[test]
    fn default_strip_is_shift_bar_with_flags() {
        let c = Config { brightness: 255, ..Config::default() };
        let f = frame(&c, &driving(7000.0), 0);
        assert_eq!(f.len(), 16);
        assert_eq!(&f[..8], &[GREEN; 8], "half the band lit");
        assert_eq!(f[8], OFF);
        let y = frame(&c, &Scene { flag: Flag::Yellow, ..driving(7000.0) }, 0);
        assert!(y.iter().all(|&p| p == YELLOW), "no flags segment: the shift bar shows the flag");
        let p = frame(&c, &Scene { pit_limiter: true, ..driving(4000.0) }, 0);
        assert_eq!((p[0], p[15]), (ORANGE, OFF), "no pit segment: the shift bar blinks");
        let rev = cfg(vec![Segment { reverse: true, ..Segment::strip(0, 16, Role::Shift) }]);
        let f = frame(&rev, &driving(6500.0), 0);
        assert_eq!((f[15], f[14], f[13], f[0]), (GREEN, GREEN, OFF, OFF), "reversed strip fills from the far end");
    }

    #[test]
    fn zero_segments_render_nothing() {
        let c = cfg(vec![]);
        assert!(frame(&c, &driving(7000.0), 0).is_empty());
        assert!(test_pattern(&c, 0)[0].is_empty());
    }

    #[test]
    fn shift_fill_steps() {
        assert_eq!(shift_fill(5000.0, 8000.0, 0.8, 0.97, 16), (0, false));
        assert_eq!(shift_fill(6400.0, 8000.0, 0.8, 0.97, 16), (0, false), "exactly the start");
        assert_eq!(shift_fill(6500.0, 8000.0, 0.8, 0.97, 16), (2, false));
        assert_eq!(shift_fill(7000.0, 8000.0, 0.8, 0.97, 16), (8, false));
        assert_eq!(shift_fill(7700.0, 8000.0, 0.8, 0.97, 16), (16, false));
        assert_eq!(shift_fill(7760.0, 8000.0, 0.8, 0.97, 16), (16, true));
        assert_eq!(shift_fill(9000.0, 0.0, 0.8, 0.97, 16), (0, false), "no limiter known");
    }

    #[test]
    fn shift_options() {
        let base = Segment::strip(0, 16, Role::Shift);
        // Own rpm window: starts at 50 %, so 4400/8000 already lights.
        let own = cfg(vec![Segment { shift_start: Some(0.5), shift_full: Some(0.9), ..base.clone() }]);
        assert_ne!(frame(&own, &driving(4400.0), 0)[0], OFF);
        assert_eq!(frame(&cfg(vec![base.clone()]), &driving(4400.0), 0)[0], OFF, "global window: dark");
        // Colour stops.
        let stops = cfg(vec![Segment { stops: vec![Stop { at: 0.0, colour: [1, 2, 3] }, Stop { at: 0.25, colour: [9, 9, 9] }], ..base.clone() }]);
        let f = frame(&stops, &driving(7700.0), 0);
        assert_eq!((f[0], f[3], f[4], f[15]), ([1, 2, 3], [1, 2, 3], [9, 9, 9], [9, 9, 9]));
        // Centre out: the middle two light first.
        let centre = cfg(vec![Segment { fill: Fill::Centre, ..base.clone() }]);
        let f = frame(&centre, &driving(6500.0), 0);
        assert_eq!((f[7], f[8], f[6], f[9], f[0]), (GREEN, GREEN, OFF, OFF, OFF));
        // Edges in: both ends light first.
        let edges = cfg(vec![Segment { fill: Fill::Edges, ..base.clone() }]);
        let f = frame(&edges, &driving(6500.0), 0);
        assert_eq!((f[0], f[15], f[1], f[14], f[7]), (GREEN, GREEN, OFF, OFF, OFF));
        // Limiter flash colour.
        let lim = cfg(vec![Segment { limit_colour: [255, 255, 255], ..base }]);
        assert!(frame(&lim, &driving(7800.0), 0).iter().all(|&p| p == [255, 255, 255]));
        assert!(frame(&lim, &driving(7800.0), 70).iter().all(|&p| p == OFF));
    }

    #[test]
    fn shift_matrix_columns_and_limiter_flash() {
        let c = example();
        let p = pic(&c, 2, &driving(7000.0), 0);
        assert_eq!(&p[..8], &[GREEN, GREEN, GREEN, GREEN, OFF, OFF, OFF, OFF], "8 columns, half lit");
        assert_eq!(&p[56..64], &p[..8], "full height");
        assert!(pic(&c, 2, &driving(7800.0), 0).iter().all(|&x| x == BLUE), "limiter flash on");
        assert!(pic(&c, 2, &driving(7800.0), 70).iter().all(|&x| x == OFF), "limiter flash off");
    }

    #[test]
    fn two_matrices_of_different_sizes() {
        let c = cfg(vec![Segment::matrix(0, 8, 8, Role::Flags), Segment::matrix(64, 32, 8, Role::Shift)]);
        let s = Scene { flag: Flag::Blue, ..driving(7000.0) };
        let f = frame(&c, &s, 0);
        assert_eq!(f.len(), 64 + 256);
        assert!(f[..64].iter().all(|&p| p == BLUE));
        let wide = pic(&c, 1, &s, 0);
        assert_eq!(wide.len(), 256);
        assert_eq!((wide[14], wide[15]), (GREEN, OFF), "32 columns: 15 lit at 44% of the band");
        assert_eq!(pic(&c, 1, &driving(7400.0), 0)[20], AMBER, "colour steps by position");
    }

    #[test]
    fn flags_segment_options() {
        let c = single_role_example();
        let s = Scene { flag: Flag::Yellow, ..driving(7000.0) };
        assert!(pic(&c, 1, &s, 0).iter().all(|&p| p == YELLOW));
        assert_eq!(pic(&c, 2, &s, 0)[3], GREEN, "the shift panel keeps the bar: flags have their own segment");
        assert!(pic(&c, 1, &driving(7000.0), 0).iter().all(|&p| p == OFF), "no flag: dark");
        let parked = Scene { driving: false, ..s.clone() };
        assert!(pic(&c, 1, &parked, 0).iter().chain(pic(&c, 2, &parked, 0).iter()).all(|&p| p == OFF));
        // Hidden flags, own colours, blink.
        let mut o = single_role_example();
        o.segments[1].flags_hidden = vec![Flag::Blue];
        o.segments[1].flag_colours.insert(Flag::Yellow, [200, 200, 0]);
        o.segments[1].flag_blink = true;
        assert!(pic(&o, 1, &Scene { flag: Flag::Blue, ..driving(7000.0) }, 0).iter().all(|&p| p == OFF), "blue hidden");
        assert!(pic(&o, 1, &s, 0).iter().all(|&p| p == [200, 200, 0]), "own yellow");
        assert!(pic(&o, 1, &s, 300).iter().all(|&p| p == OFF), "blink off phase");
        // A hidden flag on a lone shift bar leaves the bar.
        let mut lone = Config { brightness: 255, ..Config::default() };
        lone.segments[0].flags_hidden = vec![Flag::Yellow];
        assert_eq!(frame(&lone, &s, 0)[0], GREEN);
    }

    #[test]
    fn flag_pictures() {
        let at = |p: &Pic, x: usize, y: usize| p[y * 8 + x];
        let chk = flag_pic(Flag::Chequered, WHITE, 8, 8);
        assert_eq!((at(&chk, 0, 0), at(&chk, 1, 0), at(&chk, 2, 0), at(&chk, 0, 2), at(&chk, 2, 2)), (WHITE, WHITE, OFF, OFF, WHITE));
        let blk = flag_pic(Flag::Black, WHITE, 8, 8);
        assert_eq!((at(&blk, 3, 0), at(&blk, 3, 3)), (WHITE, OFF));
        let bw = flag_pic(Flag::BlackWhite, WHITE, 8, 8);
        assert_eq!((at(&bw, 7, 7), at(&bw, 2, 2), at(&bw, 4, 4)), (WHITE, OFF, WHITE));
        let o = flag_pic(Flag::Orange, ORANGE, 8, 8);
        assert_eq!((at(&o, 3, 3), at(&o, 0, 0)), (ORANGE, GREY));
        assert_eq!(flag_pic(Flag::Chequered, WHITE, 8, 1), [WHITE, WHITE, OFF, OFF, WHITE, WHITE, OFF, OFF]);
        let s = flag_pic(Flag::BlackWhite, WHITE, 8, 1);
        assert_eq!((s[1], s[3], s[4], s[7]), (OFF, OFF, WHITE, WHITE));
        assert_eq!(flag_pic(Flag::Orange, ORANGE, 16, 1)[8], ORANGE);
    }

    #[test]
    fn decode_flags_per_game() {
        use laptrace_proto::Game;
        let mut ac = vec![0u8; 4096];
        ac[268..272].copy_from_slice(&5i32.to_le_bytes());
        assert_eq!(decode_flag(Game::Ac, &ac), Flag::Chequered);
        let mut acc = vec![0u8; 4096];
        acc[1224..1228].copy_from_slice(&7i32.to_le_bytes());
        assert_eq!(decode_flag(Game::Acc, &acc), Flag::Green);
        let mut evo = vec![0u8; 4096];
        evo[2408..2412].copy_from_slice(&5i32.to_le_bytes());
        assert_eq!(decode_flag(Game::Evo, &evo), Flag::Yellow, "global flag");
        evo[2404..2408].copy_from_slice(&4i32.to_le_bytes());
        assert_eq!(decode_flag(Game::Evo, &evo), Flag::Blue, "own flag first");
        assert_eq!(decode_flag(Game::Rally, &ac), Flag::None, "AC Rally: shift lights only");
        assert_eq!(decode_flag(Game::Ac, &[]), Flag::None);
    }

    #[test]
    fn gear_options() {
        let c = cfg(vec![
            Segment::matrix(0, 8, 8, Role::Gear),
            Segment::strip(64, 8, Role::Gear),
            Segment::matrix(72, 4, 4, Role::Gear),
            Segment { gear_font: GearFont::Small, gear_colour: [0, 0, 255], ..Segment::matrix(88, 8, 8, Role::Gear) },
        ]);
        let m = pic(&c, 0, &driving(5000.0), 0); // gear 4 → "3"
        assert_eq!(&m[1..6], &[WHITE; 5], "top bar of a large 3, centred");
        assert_eq!(&m[56..64], &[OFF; 8]);
        let s = pic(&c, 1, &driving(5000.0), 0);
        assert_eq!(&s[..4], &[WHITE, WHITE, WHITE, OFF], "third gear: three LEDs");
        assert_eq!(pic(&c, 1, &Scene { gear: 0, ..driving(2000.0) }, 0)[0], RED, "reverse");
        assert_eq!(pic(&c, 2, &driving(5000.0), 0).len(), 16, "a small matrix clips the digit");
        let small = pic(&c, 3, &driving(5000.0), 0); // small "3" = rows 6,1,2,1,6 at x 2..5, y 1..6
        assert_eq!((small[8 + 2], small[8 + 3], small[8 + 4]), ([0, 0, 255], [0, 0, 255], OFF), "small font, own colour");
        assert_eq!(small.iter().filter(|&&p| p != OFF).count(), 2 + 1 + 1 + 1 + 2);
    }

    #[test]
    fn pit_options() {
        let c = cfg(vec![Segment::strip(0, 8, Role::Shift), Segment::strip(8, 4, Role::Pit), Segment { pit_colour: [0, 0, 255], pit_blink_ms: 0, ..Segment::strip(12, 2, Role::Pit) }]);
        let s = Scene { pit_limiter: true, ..driving(7000.0) };
        assert_eq!(pic(&c, 1, &s, 0), [ORANGE, ORANGE, OFF, OFF]);
        assert_eq!(pic(&c, 1, &s, 300), [OFF, OFF, ORANGE, ORANGE]);
        assert_eq!(pic(&c, 2, &s, 300), [[0, 0, 255]; 2], "steady, own colour");
        assert_eq!(pic(&c, 0, &s, 0)[0], GREEN, "a pit segment exists: the shift bar stays a bar");
        assert!(pic(&c, 1, &driving(7000.0), 0).iter().all(|&p| p == OFF));
    }

    #[test]
    fn ambient_modes() {
        let seg = |mode, colour, level| Segment { ambient_mode: mode, ambient_colour: colour, ambient_level: level, ..Segment::strip(0, 4, Role::Ambient) };
        let r = Renderer::default();
        let s = driving(5000.0);
        assert_eq!(r.ambient(&seg(AmbientMode::Fixed, [100, 200, 50], 0.5), &Scene::default(), 0, 4)[0], [50, 100, 25], "fixed, even with no game");
        assert_eq!(r.ambient(&seg(AmbientMode::Lap, [0; 3], 1.0), &Scene { norm_pos: 0.0, ..s.clone() }, 0, 4)[0], [255, 0, 0], "start of the lap: red");
        assert_eq!(r.ambient(&seg(AmbientMode::Lap, [0; 3], 1.0), &Scene { norm_pos: 1.0 / 3.0, ..s.clone() }, 0, 4)[0][1], 255, "a third round: green");
        assert_eq!(r.ambient(&seg(AmbientMode::Speed, [0; 3], 1.0), &Scene { speed_kmh: 0.0, ..s.clone() }, 0, 4)[0], BLUE);
        assert_eq!(r.ambient(&seg(AmbientMode::Speed, [0; 3], 1.0), &Scene { speed_kmh: 300.0, ..s.clone() }, 0, 4)[0], RED);
        assert_eq!(r.ambient(&seg(AmbientMode::Pedals, [0; 3], 1.0), &Scene { gas: 1.0, ..s.clone() }, 0, 4)[0], GREEN);
        assert_eq!(r.ambient(&seg(AmbientMode::Pedals, [0; 3], 1.0), &Scene { brake: 1.0, ..s.clone() }, 0, 4)[0], RED);
        let auto = seg(AmbientMode::Auto, [100, 100, 100], 1.0);
        assert_eq!(r.ambient(&auto, &Scene { flag: Flag::Yellow, ..s.clone() }, 0, 4)[0], YELLOW, "flag tint");
        assert_eq!(r.ambient(&auto, &s, 0, 4)[0], [30, 30, 30], "driving, no flag: the colour at 30%");
        assert!(r.ambient(&auto, &Scene::default(), 0, 4).iter().any(|&p| p != OFF), "idle drift");
    }

    #[test]
    fn segment_brightness_and_cap() {
        let mut c = example();
        c.segments[1].brightness = 128;
        let f = test_pattern(&c, 0).remove(0);
        assert_eq!(f[300], RED, "the test pattern ignores per-segment brightness");
        let y = frame(&c, &Scene { flag: Flag::Red, ..driving(7000.0) }, 0);
        assert_eq!(y[300], [128, 0, 0]);
        let capped = Config { brightness: 128, ..example() };
        assert_eq!(test_pattern(&capped, 0)[0][300], [128, 0, 0]);
    }

    #[test]
    fn pb_flash() {
        let c = example();
        let mut r = Renderer::default();
        let mut s = Scene { completed_laps: 3, last_ms: 90_000, ref_ms: Some(89_000), ..driving(5000.0) };
        r.render(&s, &c, 0);
        s.completed_laps = 4;
        s.last_ms = 88_500;
        assert_eq!(r.render(&s, &c, 100)[0][0], PURPLE, "PB flash");
        assert_ne!(r.render(&s, &c, 2000)[0][0], PURPLE, "over");
        s.completed_laps = 5;
        s.last_ms = 95_000;
        s.ref_ms = Some(88_500);
        assert_ne!(r.render(&s, &c, 2100)[0][0], PURPLE, "slower lap: no flash");
    }

    #[test]
    fn simulated_lap() {
        let c = example();
        let s = sim_lap(1_400);
        assert!(s.driving && s.rpm > 7700.0, "end of first gear at the limiter: {}", s.rpm);
        assert_eq!(sim_lap(10_000).flag, Flag::Yellow);
        assert_eq!(sim_lap(12_000).flag, Flag::Blue);
        assert!(sim_lap(16_000).pit_limiter && sim_lap(16_000).in_pit_lane);
        assert!(!sim_lap(17_000).in_pit_lane && !sim_lap(17_000).pit_limiter && sim_lap(17_000).flag == Flag::None, "back out");
        assert_eq!(sim_lap(19_000).flag, Flag::Chequered);
        let gears: std::collections::BTreeSet<i32> = (0..9000).step_by(100).map(|t| sim_lap(t).gear).collect();
        assert_eq!(gears.len(), 6, "six gears");
        // The PB flash comes at the line.
        let mut r = Renderer::default();
        r.render(&sim_lap(17_900), &c, 17_900);
        assert_eq!(r.render(&sim_lap(18_000), &c, 18_000)[0][0], PURPLE);
        assert_eq!(sim_lap(SIM_LAP_MS + 1_400).gear, s.gear, "repeats");
    }

    fn multi() -> Segment {
        Segment::matrix(0, 8, 8, Role::Gear).showing(&[Role::Pit, Role::Flags, Role::Gear])
    }

    #[test]
    fn priority_pit_beats_flag_beats_gear() {
        let seg = multi();
        let s = driving(5000.0);
        assert_eq!(winner(&seg, &s), Role::Gear, "nothing else to show: the fallback");
        assert_eq!(winner(&seg, &Scene { flag: Flag::Yellow, ..s.clone() }), Role::Flags);
        assert_eq!(winner(&seg, &Scene { flag: Flag::Yellow, pit_limiter: true, ..s.clone() }), Role::Pit);
        assert_eq!(winner(&seg, &Scene { in_pit_lane: true, ..s.clone() }), Role::Pit, "in the pit lane, limiter off");
        let hidden = Segment { flags_hidden: vec![Flag::Blue], ..seg.clone() };
        assert_eq!(winner(&hidden, &Scene { flag: Flag::Blue, ..s.clone() }), Role::Gear, "a flag it does not show is not active");
        // Pictures: the gear digit, the yellow flag, the pit limiter halves.
        let c = cfg(vec![seg.clone()]);
        let r = Renderer::default();
        assert_eq!(&r.segment(&seg, &s, &c, 0)[1..6], &[WHITE; 5], "large 3");
        assert!(r.segment(&seg, &Scene { flag: Flag::Yellow, ..s.clone() }, &c, 0).iter().all(|&p| p == YELLOW));
        let pit = r.segment(&seg, &Scene { flag: Flag::Yellow, in_pit_lane: true, ..s.clone() }, &c, 0);
        assert_eq!((pit[0], pit[7]), (ORANGE, OFF));
        // The order is the user's: flag before pit.
        let flag_first = seg.clone().showing(&[Role::Flags, Role::Pit, Role::Gear]);
        assert_eq!(winner(&flag_first, &Scene { flag: Flag::Yellow, pit_limiter: true, ..s.clone() }), Role::Flags);
    }

    #[test]
    fn fallback_when_nothing_is_active() {
        let only_conditional = multi().showing(&[Role::Pit, Role::Flags]);
        assert_eq!(winner(&only_conditional, &driving(5000.0)), Role::Flags, "the last entry");
        let c = cfg(vec![only_conditional.clone()]);
        assert!(Renderer::default().segment(&only_conditional, &driving(5000.0), &c, 0).iter().all(|&p| p == OFF), "and it has nothing: dark");
        let amb = Segment::strip(0, 4, Role::Ambient).showing(&[Role::Flags, Role::Ambient]);
        let c = cfg(vec![amb.clone()]);
        assert_eq!(winner(&amb, &Scene::default()), Role::Ambient, "no game: flags inactive");
        assert!(Renderer::default().segment(&amb, &Scene::default(), &c, 0).iter().any(|&p| p != OFF), "ambient drift as the fallback");
        let parked = Scene { driving: false, pit_limiter: true, flag: Flag::Yellow, ..driving(5000.0) };
        assert_eq!(winner(&multi(), &parked), Role::Gear, "not driving: pit and flags are not active");
    }

    #[test]
    fn chequered_on_every_segment_listing_it() {
        let c = cfg(vec![
            Segment::strip(0, 16, Role::Shift).showing(&[Role::Chequered, Role::Shift]),
            Segment::matrix(16, 8, 8, Role::Gear).showing(&[Role::Pit, Role::Chequered, Role::Gear]),
            Segment::matrix(80, 8, 8, Role::Gear),
            Segment::strip(144, 8, Role::Ambient),
        ]);
        let fin = Scene { flag: Flag::Chequered, ..driving(7000.0) };
        let mut r = Renderer::default();
        let f = r.render(&fin, &c, 0).remove(0);
        assert_eq!(r.showing, [Role::Chequered, Role::Chequered, Role::Gear, Role::Ambient]);
        assert_eq!(&f[..4], &[WHITE, WHITE, OFF, OFF], "chequers on the strip");
        let m = flag_pic(Flag::Chequered, WHITE, 8, 8);
        assert_eq!(r.draw(&c.segments[1], Role::Chequered, &fin, &c, 0), m);
        assert_eq!(f[16 + 2], OFF, "(2,0) is a dark square");
        r.render(&driving(7000.0), &c, 100);
        assert_eq!(r.showing, [Role::Shift, Role::Gear, Role::Gear, Role::Ambient], "before the finish");
        // Pit still beats the chequered flag where it comes first.
        r.render(&Scene { in_pit_lane: true, ..fin }, &c, 200);
        assert_eq!(r.showing[..2], [Role::Chequered, Role::Pit]);
    }

    #[test]
    fn hold_keeps_a_role_through_flicker() {
        let seg = Segment { hold_ms: 500, ..multi() };
        let c = cfg(vec![seg]);
        let mut r = Renderer::default();
        let y = Scene { flag: Flag::Yellow, ..driving(5000.0) };
        let clear = driving(5000.0);
        r.render(&y, &c, 1000);
        assert_eq!(r.showing, [Role::Flags]);
        let f = r.render(&clear, &c, 1100);
        assert_eq!(r.showing, [Role::Flags], "flag gone 100 ms: still held");
        assert!(f[0].iter().all(|&p| p == YELLOW), "drawn as the flag it was");
        r.render(&clear, &c, 1499);
        assert_eq!(r.showing, [Role::Flags]);
        r.render(&clear, &c, 1500);
        assert_eq!(r.showing, [Role::Gear], "hold over");
        // While held, a higher role still wins at once; a lower one waits.
        r.render(&y, &c, 2000);
        r.render(&Scene { pit_limiter: true, ..clear.clone() }, &c, 2050);
        assert_eq!(r.showing, [Role::Pit]);
        r.render(&y, &c, 2100);
        assert_eq!(r.showing, [Role::Pit], "pit held over the flag");
        // No hold: switches straight away.
        let c0 = cfg(vec![multi()]);
        let mut r0 = Renderer::default();
        r0.render(&y, &c0, 0);
        r0.render(&clear, &c0, 10);
        assert_eq!(r0.showing, [Role::Gear]);
        // Stopping (not driving) ends a hold.
        r.render(&Scene { driving: false, ..clear }, &c, 2150);
        assert_eq!(r.showing, [Role::Gear]);
    }

    #[test]
    fn simulated_lap_runs_the_multi_purpose_panel() {
        let c = example();
        let mut r = Renderer::default();
        let mut seen = Vec::new();
        for t in (0..SIM_LAP_MS).step_by(50) {
            r.render(&sim_lap(t), &c, t);
            if seen.last() != Some(&r.showing[1]) {
                seen.push(r.showing[1]);
            }
        }
        assert_eq!(seen, [Role::Gear, Role::Flags, Role::Pit, Role::Gear, Role::Flags], "gear, flag, pit, out, the chequered flag");
        r.render(&sim_lap(19_000), &c, 19_000);
        assert_eq!(r.showing, [Role::Ambient, Role::Flags, Role::Chequered], "both panels chequered at the finish");
    }

    #[test]
    fn engine_reports_what_each_segment_shows() {
        let e = Engine::start(example(), false, || Scene { flag: Flag::Yellow, ..driving(5000.0) });
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(e.showing(), [Role::Ambient, Role::Flags, Role::Shift]);
        e.test(TestKind::Pattern);
        std::thread::sleep(Duration::from_millis(150));
        assert!(e.showing().is_empty(), "the test pattern is no role");
        e.shutdown();
    }

    #[test]
    fn resolve_hosts() {
        let d = |h: &str, p| Device { host: h.into(), protocol: p, ..Device::default() };
        assert_eq!(resolve(&d("127.0.0.1", Protocol::Ddp)).unwrap(), "127.0.0.1:4048".parse().unwrap());
        assert_eq!(resolve(&d("127.0.0.1", Protocol::Drgb)).unwrap(), "127.0.0.1:21324".parse().unwrap());
        assert_eq!(resolve(&d("127.0.0.1:9999", Protocol::Ddp)).unwrap(), "127.0.0.1:9999".parse().unwrap());
        assert_eq!(resolve(&d("localhost:7000", Protocol::Ddp)).unwrap(), "127.0.0.1:7000".parse().unwrap());
    }

    fn receiver() -> (UdpSocket, u16) {
        let rx = UdpSocket::bind("127.0.0.1:0").unwrap();
        rx.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        let port = rx.local_addr().unwrap().port();
        (rx, port)
    }

    /// Packets in `dur`, and the last one.
    fn count(rx: &UdpSocket, dur: Duration) -> (usize, Vec<u8>) {
        let mut buf = [0u8; 2048];
        let (mut n, mut last) = (0, Vec::new());
        let end = Instant::now() + dur;
        while Instant::now() < end {
            if let Ok(k) = rx.recv(&mut buf) {
                n += 1;
                last = buf[..k].to_vec();
            }
        }
        (n, last)
    }

    fn device(port: u16, protocol: Protocol) -> Device {
        Device { name: "test".into(), host: "127.0.0.1".into(), port, protocol }
    }

    /// A fake WLED on 127.0.0.1: frames arrive at the configured rate and stop
    /// when the lights are switched off (after one black frame).
    fn fake_receiver(proto: Protocol) {
        let (rx, port) = receiver();
        let c = Config { enabled: true, devices: vec![device(port, proto)], fps: 40, ..example() };
        let e = Engine::start(c.clone(), true, || driving(7000.0));
        count(&rx, Duration::from_millis(200)); // warm up
        let (n, last) = count(&rx, Duration::from_secs(1));
        assert!((30..=46).contains(&n), "{proto:?}: {n} packets in 1 s at 40 fps");
        let (hdr, len) = match proto {
            Protocol::Ddp => (10, 10 + 428 * 3),
            Protocol::Drgb => (2, 2 + 428 * 3),
        };
        assert_eq!(last.len(), len);
        assert_eq!(&last[hdr + 364 * 3..hdr + 365 * 3], &GREEN, "shift panel lit");
        e.set_config(Config { enabled: false, ..c });
        let (n, tail) = count(&rx, Duration::from_millis(300));
        assert!(n >= 1, "black frame on switch-off");
        assert!(tail[hdr..].iter().all(|&b| b == 0), "last frame is black");
        assert_eq!(count(&rx, Duration::from_millis(500)).0, 0, "nothing sent while off");
        assert_eq!(e.frames()[0].len(), 428, "still renders for the preview");
        e.shutdown();
    }

    #[test]
    fn fake_wled_ddp() {
        fake_receiver(Protocol::Ddp);
    }

    #[test]
    fn fake_wled_drgb() {
        fake_receiver(Protocol::Drgb);
    }

    /// Two controllers: each gets only its own segments, in its own protocol.
    #[test]
    fn two_controllers() {
        let ((rx_a, pa), (rx_b, pb)) = (receiver(), receiver());
        let c = Config {
            enabled: true,
            brightness: 255,
            devices: vec![device(pa, Protocol::Drgb), device(pb, Protocol::Ddp)],
            segments: vec![Segment::strip(0, 300, Role::Ambient), Segment { device: 1, ..Segment::matrix(0, 8, 8, Role::Flags) }, Segment { device: 1, ..Segment::matrix(64, 8, 8, Role::Shift) }],
            ..Config::default()
        }
        .normalized()
        .unwrap();
        let e = Engine::start(c.clone(), true, || Scene { flag: Flag::Yellow, ..driving(7000.0) });
        count(&rx_a, Duration::from_millis(150));
        count(&rx_b, Duration::from_millis(150));
        let (na, a) = count(&rx_a, Duration::from_millis(500));
        let (nb, b) = count(&rx_b, Duration::from_millis(500));
        assert!(na >= 10 && nb >= 10, "{na} / {nb}");
        assert_eq!((a[0], a.len()), (2, 2 + 300 * 3), "strip controller: DRGB, 300 LEDs");
        assert_eq!((b[0] & 0x40, b.len()), (0x40, 10 + 128 * 3), "panel controller: DDP, 128 LEDs");
        assert_eq!(&b[10..13], &YELLOW, "flag panel at LED 0 of the second controller");
        assert_eq!(&a[2..5], &scale(YELLOW, 0.35), "ambient tint on the first");
        let st = e.status();
        assert_eq!(st.devices.len(), 2);
        assert!(st.devices.iter().all(|d| d.sending));
        // Clear the second controller's address: it gets a black frame and then nothing; the first carries on.
        let mut c2 = c.clone();
        c2.devices[1].host.clear();
        e.set_config(c2);
        std::thread::sleep(Duration::from_millis(150));
        count(&rx_b, Duration::from_millis(100));
        assert_eq!(count(&rx_b, Duration::from_millis(400)).0, 0);
        assert!(count(&rx_a, Duration::from_millis(400)).0 >= 8);
        e.shutdown();
    }

    #[test]
    fn simulated_lap_test_reaches_the_leds_while_off() {
        let (rx, port) = receiver();
        let c = Config { enabled: false, devices: vec![device(port, Protocol::Ddp)], ..example() };
        let e = Engine::start(c, true, Scene::default);
        assert_eq!(count(&rx, Duration::from_millis(300)).0, 0, "off: nothing");
        e.test(TestKind::Lap);
        let (n, last) = count(&rx, Duration::from_millis(1000));
        assert!(n >= 20, "{n}");
        assert!(last[10 + 364 * 3..10 + 428 * 3].iter().any(|&b| b != 0), "the shift panel moves with the simulated rpm");
        assert_eq!(e.status().testing, Some(TestKind::Lap));
        e.stop_test();
        let (_, black) = count(&rx, Duration::from_millis(200));
        assert!(black[10..].iter().all(|&b| b == 0), "a black frame when the test ends");
        assert_eq!(count(&rx, Duration::from_millis(400)).0, 0, "stopped: silence again");
        e.shutdown();
    }

    #[test]
    fn empty_layout_sends_nothing() {
        let (rx, port) = receiver();
        let e = Engine::start(Config { enabled: true, devices: vec![device(port, Protocol::Ddp)], ..cfg(vec![]) }, true, || driving(7000.0));
        assert_eq!(count(&rx, Duration::from_millis(300)).0, 0);
        e.shutdown();
    }

    #[test]
    fn test_server_never_sends() {
        let (rx, port) = receiver();
        let c = Config { enabled: true, devices: vec![device(port, Protocol::Ddp)], ..example() };
        let e = Engine::start(c, false, Scene::default);
        e.test(TestKind::Pattern);
        assert_eq!(count(&rx, Duration::from_millis(400)).0, 0);
        assert!(!e.status().sending);
        e.shutdown();
    }
}
