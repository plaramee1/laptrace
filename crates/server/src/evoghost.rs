//! AC EVO's own ghost-car file (`.ghost`, #207): read, write, and build one
//! from a laptrace lap.
//!
//! The layout was taken from AssettoCorsaEVO.exe (build of 2026-11-28) by
//! disassembly — see docs/evo-ghost.md for the addresses and how each field was
//! found. No real `.ghost` file has been seen yet, so the writer is off unless
//! `LAPTRACE_EVO_GHOST=1` and nothing here ever writes into the game folder or
//! its prefix: the endpoint only returns the bytes as a download.
//!
//! ```text
//! u16  version            1
//! u32  n, n bytes         string A   (empty in every code path found)
//! u32  n, n bytes         string B   (empty in every code path found)
//! u32  lap_ms             the lap time, ms (the game keeps only a faster lap)
//! f64  duration_s         recorded time, s (playback clock at the lap end)
//! u32  0x7b               section marker ("corrupted header" if wrong)
//! u32  count
//! count × 32-byte frame
//! u32  0x7b               section marker ("corrupted frames" if wrong)
//! ```
//!
//! Frame (32 bytes, little-endian), recorded at 15 Hz:
//!
//! ```text
//! 0x00 f32×3  position, world x y z (the car matrix's translation row)
//! 0x0c f16×3  rotation, radians: [-yaw, pitch, roll] from the car matrix
//! 0x12 u8     steer   (-1..1 → 0..255)
//! 0x13 u8     gas     (0..1 → 0..255)
//! 0x14 u8     brake   (0..1 → 0..255)
//! 0x15 u8     unset in the game (stack garbage); we write 0
//! 0x16 u16    0
//! 0x18 f64    time since the lap started, s
//! ```
//!
//! No compression, checksum or signature: the reader checks only the two
//! markers and caps each string at 1000 bytes.
//!
//! The reader side (`decode`, half → f32, dequantise) is used by the tests and
//! kept for the first real file; the server binary only writes.
#![cfg_attr(not(test), allow(dead_code))]

use crate::recorder;
use crate::store;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use serde::Deserialize;

pub const VERSION: u16 = 1;
pub const MARKER: u32 = 0x7b;
pub const FRAME_BYTES: usize = 32;
/// The game records a ghost frame every 1/15 s.
pub const HZ: f64 = 15.0;
/// The reader refuses longer strings.
pub const MAX_STRING: usize = 1000;
/// The env var that turns the endpoint on.
pub const FLAG: &str = "LAPTRACE_EVO_GHOST";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub pos: [f32; 3],
    /// IEEE half-float bits of [-yaw, pitch, roll] in radians.
    pub rot: [u16; 3],
    pub steer: u8,
    pub gas: u8,
    pub brake: u8,
    pub pad: u8,
    pub flags: u16,
    pub t: f64,
}

impl Frame {
    pub fn rot_rad(&self) -> [f32; 3] {
        self.rot.map(f16_to_f32)
    }
    pub fn steer_f(&self) -> f32 {
        dequant(self.steer, -1.0, 1.0)
    }
    pub fn gas_f(&self) -> f32 {
        dequant(self.gas, 0.0, 1.0)
    }
    pub fn brake_f(&self) -> f32 {
        dequant(self.brake, 0.0, 1.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GhostFile {
    pub version: u16,
    pub a: String,
    pub b: String,
    pub lap_ms: u32,
    pub duration_s: f64,
    pub frames: Vec<Frame>,
}

/// The file name EVO saves and looks for, under `Saved Games/ACE/GhostCar/`:
/// `ACEVO_` `_` car `_` track `.ghost` (yes, two underscores: the game streams
/// "ACEVO_" then "_"). `car` is the content id (`ks_mazda_mx5_nd_cup`); which
/// track string the game uses is not settled yet (docs/evo-ghost.md).
pub fn file_name(car_id: &str, track: &str) -> String {
    format!("ACEVO__{car_id}_{track}.ghost")
}

pub fn encode(g: &GhostFile) -> Vec<u8> {
    let mut o = Vec::with_capacity(64 + g.frames.len() * FRAME_BYTES);
    o.extend_from_slice(&g.version.to_le_bytes());
    for s in [&g.a, &g.b] {
        o.extend_from_slice(&(s.len() as u32).to_le_bytes());
        o.extend_from_slice(s.as_bytes());
    }
    o.extend_from_slice(&g.lap_ms.to_le_bytes());
    o.extend_from_slice(&g.duration_s.to_le_bytes());
    o.extend_from_slice(&MARKER.to_le_bytes());
    o.extend_from_slice(&(g.frames.len() as u32).to_le_bytes());
    for f in &g.frames {
        for v in f.pos {
            o.extend_from_slice(&v.to_le_bytes());
        }
        for r in f.rot {
            o.extend_from_slice(&r.to_le_bytes());
        }
        o.extend_from_slice(&[f.steer, f.gas, f.brake, f.pad]);
        o.extend_from_slice(&f.flags.to_le_bytes());
        o.extend_from_slice(&f.t.to_le_bytes());
    }
    o.extend_from_slice(&MARKER.to_le_bytes());
    o
}

struct Rd<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.b.get(self.i..self.i + n).ok_or_else(|| format!("truncated at byte {}", self.i))?;
        self.i += n;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Result<f64, String> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn string(&mut self) -> Result<String, String> {
        let n = self.u32()? as usize;
        if n > MAX_STRING {
            return Err(format!("string of {n} bytes (the game reads at most {MAX_STRING})"));
        }
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

pub fn decode(b: &[u8]) -> Result<GhostFile, String> {
    let mut r = Rd { b, i: 0 };
    let version = r.u16()?;
    let a = r.string()?;
    let bs = r.string()?;
    let lap_ms = r.u32()?;
    let duration_s = r.f64()?;
    if r.u32()? != MARKER {
        return Err("corrupted header".into());
    }
    let n = r.u32()? as usize;
    if n.saturating_mul(FRAME_BYTES) > b.len() {
        return Err(format!("{n} frames do not fit in {} bytes", b.len()));
    }
    let mut frames = Vec::with_capacity(n);
    for _ in 0..n {
        let pos = [r.f32()?, r.f32()?, r.f32()?];
        let rot = [r.u16()?, r.u16()?, r.u16()?];
        let c = r.take(4)?;
        let flags = r.u16()?;
        let t = r.f64()?;
        frames.push(Frame { pos, rot, steer: c[0], gas: c[1], brake: c[2], pad: c[3], flags, t });
    }
    if r.u32()? != MARKER {
        return Err("corrupted frames".into());
    }
    Ok(GhostFile { version, a, b: bs, lap_ms, duration_s, frames })
}

/// The game's quantiser: clamp to [lo, hi], scale to 0..255, truncate.
pub fn quant(v: f32, lo: f32, hi: f32) -> u8 {
    let v = if v.is_nan() { lo } else { v.clamp(lo, hi) };
    (((v - lo) as f64 / (hi - lo) as f64) * 255.0) as u8
}

pub fn dequant(b: u8, lo: f32, hi: f32) -> f32 {
    lo + (b as f32 / 255.0) * (hi - lo)
}

/// f32 → IEEE half, truncating like the game's table conversion.
pub fn f32_to_f16(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = ((x >> 23) & 0xff) as i32;
    let man = x & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if man != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = man | 0x80_0000;
        return sign | (m >> (14 - e)) as u16;
    }
    sign | ((e as u16) << 10) | (man >> 13) as u16
}

pub fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h & 0x8000) as u32) << 16;
    let exp = ((h >> 10) & 0x1f) as u32;
    let man = (h & 0x3ff) as u32;
    let bits = if exp == 0 {
        if man == 0 {
            sign
        } else {
            // subnormal: renormalise
            let mut e = 127 - 15 + 1;
            let mut m = man;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((m & 0x3ff) << 13)
        }
    } else if exp == 0x1f {
        sign | 0x7f80_0000 | (man << 13)
    } else {
        sign | ((exp + 127 - 15) << 23) | (man << 13)
    };
    f32::from_bits(bits)
}

/// One stored lap's columns (recorder::FIELDS order) → an EVO ghost: resampled
/// to 15 Hz on the lap clock, heading and pitch from the driven path (laptrace
/// has no orientation), roll 0. `None` when the lap has fewer than two samples.
pub fn from_columns(cols: &[Vec<f32>], lap_ms: u32) -> Option<GhostFile> {
    let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i));
    let (t, x, y, z) = (col("t_ms")?, col("x")?, col("y")?, col("z")?);
    let (gas, brake, steer) = (col("gas")?, col("brake")?, col("steer")?);
    let n = t.len().min(x.len()).min(y.len()).min(z.len());
    if n < 2 {
        return None;
    }
    let end_s = (lap_ms as f64 / 1000.0).max(t[n - 1] as f64 / 1000.0);
    let count = (end_s * HZ).floor() as usize + 1;
    // Linear interpolation of a column at time `s` (seconds on the lap clock).
    let mut k = 0usize;
    let mut pts: Vec<([f32; 3], f32, f32, f32, f64)> = Vec::with_capacity(count);
    for i in 0..count {
        let s = i as f64 / HZ;
        let ms = (s * 1000.0) as f32;
        while k + 2 < n && t[k + 1] <= ms {
            k += 1;
        }
        let (t0, t1) = (t[k], t[(k + 1).min(n - 1)]);
        let a = if t1 > t0 { ((ms - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 0.0 };
        let lerp = |c: &Vec<f32>| {
            let v0 = c.get(k).copied().unwrap_or(0.0);
            let v1 = c.get((k + 1).min(n - 1)).copied().unwrap_or(v0);
            v0 + (v1 - v0) * a
        };
        pts.push(([lerp(x), lerp(y), lerp(z)], lerp(steer), lerp(gas), lerp(brake), s));
    }
    let mut frames = Vec::with_capacity(pts.len());
    let mut last = (0.0f32, 0.0f32);
    for i in 0..pts.len() {
        let p = pts[i.saturating_sub(1)].0;
        let q = pts[(i + 1).min(pts.len() - 1)].0;
        let (dx, dy, dz) = (q[0] - p[0], q[1] - p[1], q[2] - p[2]);
        let horiz = (dx * dx + dz * dz).sqrt();
        // Below ~0.5 m/s the heading of a 2-frame chord is noise: keep the last one.
        if horiz > 0.07 {
            last = (dx.atan2(dz), dy.atan2(horiz));
        }
        let (yaw, pitch) = last;
        let (pos, st, g, b, s) = pts[i];
        frames.push(Frame {
            pos,
            rot: [f32_to_f16(-yaw), f32_to_f16(pitch), f32_to_f16(0.0)],
            steer: quant(st, -1.0, 1.0),
            gas: quant(g, 0.0, 1.0),
            brake: quant(b, 0.0, 1.0),
            pad: 0,
            flags: 0,
            t: s,
        });
    }
    Some(GhostFile { version: VERSION, a: String::new(), b: String::new(), lap_ms, duration_s: end_s, frames })
}

fn enabled() -> bool {
    std::env::var(FLAG).map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(false)
}

#[derive(Deserialize, Default)]
pub struct NameQuery {
    /// EVO content id of the car (`ks_mazda_mx5_nd_cup`); defaults to the lap's car name.
    pub car: Option<String>,
    /// The track string for the file name; defaults to the lap's track.
    pub track: Option<String>,
}

/// GET /api/laps/{id}/evo.ghost — the lap as an EVO ghost file, as a download.
/// 404 unless LAPTRACE_EVO_GHOST=1. Never writes anywhere.
pub async fn lap_ghost(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>, Query(q): Query<NameQuery>) -> Result<impl IntoResponse, StatusCode> {
    if !enabled() {
        return Err(StatusCode::NOT_FOUND);
    }
    let path = app.db_path.clone();
    let (ctx, lap_ms, blob) = tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        store::lap_with_context(&conn, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    let g = from_columns(&recorder::decode_columns(&blob), lap_ms.max(0) as u32).ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    let name = file_name(q.car.as_deref().unwrap_or(&ctx.car), q.track.as_deref().unwrap_or(&ctx.track)).replace(['"', '/', '\\'], "_");
    Ok(([(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], encode(&g)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> GhostFile {
        GhostFile {
            version: 1,
            a: String::new(),
            b: "x".into(),
            lap_ms: 104_721,
            duration_s: 104.75,
            frames: vec![
                Frame { pos: [-316.3, 264.7, -212.1], rot: [f32_to_f16(-1.5), f32_to_f16(0.02), 0], steer: 127, gas: 255, brake: 0, pad: 0, flags: 0, t: 0.0 },
                Frame { pos: [-317.0, 264.75, -210.9], rot: [f32_to_f16(-1.49), 0, 0], steer: 120, gas: 200, brake: 30, pad: 0, flags: 0, t: 1.0 / 15.0 },
            ],
        }
    }

    #[test]
    fn layout_matches_the_game_writer() {
        let b = encode(&sample());
        // u16 version, two strings (0 and 1 byte), u32 lap, f64 duration, marker, count
        assert_eq!(&b[0..2], &[1, 0]);
        assert_eq!(&b[2..6], &[0, 0, 0, 0]);
        assert_eq!(&b[6..11], &[1, 0, 0, 0, b'x']);
        assert_eq!(u32::from_le_bytes(b[11..15].try_into().unwrap()), 104_721);
        assert_eq!(f64::from_le_bytes(b[15..23].try_into().unwrap()), 104.75);
        assert_eq!(&b[23..27], &[0x7b, 0, 0, 0]);
        assert_eq!(u32::from_le_bytes(b[27..31].try_into().unwrap()), 2);
        assert_eq!(b.len(), 31 + 2 * 32 + 4);
        let f1 = &b[31 + 32..31 + 64];
        assert_eq!(f32::from_le_bytes(f1[0..4].try_into().unwrap()), -317.0);
        assert_eq!(&f1[0x12..0x15], &[120, 200, 30]);
        assert_eq!(f64::from_le_bytes(f1[0x18..0x20].try_into().unwrap()), 1.0 / 15.0);
        assert_eq!(&b[b.len() - 4..], &[0x7b, 0, 0, 0]);
    }

    #[test]
    fn round_trip() {
        let g = sample();
        assert_eq!(decode(&encode(&g)).unwrap(), g);
    }

    #[test]
    fn rejects_what_the_game_rejects() {
        let mut b = encode(&sample());
        b[23] = 0x7c;
        assert_eq!(decode(&b).unwrap_err(), "corrupted header");
        let mut b = encode(&sample());
        let n = b.len();
        b[n - 4] = 0;
        assert_eq!(decode(&b).unwrap_err(), "corrupted frames");
        let mut b = encode(&sample());
        b[2..6].copy_from_slice(&1001u32.to_le_bytes());
        assert!(decode(&b).unwrap_err().contains("1000"));
        assert!(decode(&encode(&sample())[..40]).is_err());
    }

    #[test]
    fn half_floats() {
        for v in [0.0f32, 1.0, -1.0, 0.5, std::f32::consts::PI, -std::f32::consts::PI, 0.0001, 65504.0] {
            let back = f16_to_f32(f32_to_f16(v));
            assert!((back - v).abs() <= v.abs() * 1e-3 + 1e-7, "{v} -> {back}");
        }
        assert_eq!(f32_to_f16(1.0), 0x3c00);
        assert_eq!(f32_to_f16(-2.0), 0xc000);
        assert_eq!(f32_to_f16(1e6), 0x7c00);
        // truncates toward zero, like the game's table
        assert!(f16_to_f32(f32_to_f16(std::f32::consts::PI)) <= std::f32::consts::PI);
    }

    #[test]
    fn quantiser() {
        assert_eq!(quant(-1.0, -1.0, 1.0), 0);
        assert_eq!(quant(1.0, -1.0, 1.0), 255);
        assert_eq!(quant(0.0, -1.0, 1.0), 127);
        assert_eq!(quant(2.0, 0.0, 1.0), 255);
        assert_eq!(quant(f32::NAN, 0.0, 1.0), 0);
        assert!((dequant(quant(0.3, 0.0, 1.0), 0.0, 1.0) - 0.3).abs() < 1.0 / 255.0 + 1e-6);
    }

    fn cols(n: usize, dt_ms: f32, f: impl Fn(f32) -> [f32; 3]) -> Vec<Vec<f32>> {
        let mut c = vec![Vec::new(); recorder::FIELDS.len()];
        for i in 0..n {
            let t = i as f32 * dt_ms;
            let p = f(t / 1000.0);
            let v = [t, 0.0, 100.0, 0.8, 0.1, -0.25, 3.0, 6000.0, p[0], p[1], p[2], 0.0];
            for (k, x) in v.iter().enumerate() {
                c[k].push(*x);
            }
        }
        c
    }

    #[test]
    fn lap_resamples_to_15_hz_and_heads_along_the_path() {
        // 10 s at 60 Hz, driving straight along +x at 30 m/s, climbing 1 m per 10 m.
        let c = cols(601, 1000.0 / 60.0, |s| [30.0 * s, 3.0 * s, 0.0]);
        let g = from_columns(&c, 10_000).unwrap();
        assert_eq!(g.lap_ms, 10_000);
        assert_eq!(g.frames.len(), 151);
        assert_eq!(g.frames[15].t, 1.0);
        assert!((g.frames[15].pos[0] - 30.0).abs() < 0.01);
        // heading +x: yaw = atan2(dx, dz) = +90°, stored negated
        let r = g.frames[50].rot_rad();
        assert!((r[0] + std::f32::consts::FRAC_PI_2).abs() < 0.01, "{r:?}");
        assert!((r[1] - (0.1f32).atan()).abs() < 0.005, "{r:?}");
        assert_eq!(r[2], 0.0);
        assert_eq!(g.frames[50].gas, quant(0.8, 0.0, 1.0));
        assert_eq!(g.frames[50].steer, quant(-0.25, -1.0, 1.0));
        let f = g.frames[50];
        assert!((f.steer_f() + 0.25).abs() < 0.01 && (f.gas_f() - 0.8).abs() < 0.01 && (f.brake_f() - 0.1).abs() < 0.01);
        // and it survives the file
        assert_eq!(decode(&encode(&g)).unwrap(), g);
    }

    #[test]
    fn heading_follows_a_circle_and_holds_when_stopped() {
        // 1 lap of a 100 m radius circle in 20 s, counter-clockwise seen from +y.
        let w = std::f32::consts::TAU / 20.0;
        let c = cols(1201, 1000.0 / 60.0, |s| if s < 18.0 { [100.0 * (w * s).cos(), 0.0, 100.0 * (w * s).sin()] } else { [100.0 * (w * 18.0).cos(), 0.0, 100.0 * (w * 18.0).sin()] });
        let g = from_columns(&c, 20_000).unwrap();
        // At s = 5 the car is at (0, 100) moving toward -x: yaw = atan2(-1, 0) = -90°, stored +90°.
        let f = g.frames.iter().find(|f| (f.t - 5.0).abs() < 1e-9).unwrap();
        assert!((f.rot_rad()[0] - std::f32::consts::FRAC_PI_2).abs() < 0.02, "{:?}", f.rot_rad());
        // stopped after 18 s: heading is held, not reset to 0
        let held = g.frames.last().unwrap().rot_rad()[0];
        let moving = g.frames.iter().find(|f| (f.t - 17.9333).abs() < 0.01).unwrap().rot_rad()[0];
        assert!((held - moving).abs() < 0.05, "{held} vs {moving}");
    }

    #[test]
    fn too_short_is_none_and_name_is_the_games() {
        assert!(from_columns(&cols(1, 10.0, |_| [0.0; 3]), 1000).is_none());
        assert_eq!(file_name("ks_mazda_mx5_nd_cup", "Laguna Seca"), "ACEVO__ks_mazda_mx5_nd_cup_Laguna Seca.ghost");
    }
}
