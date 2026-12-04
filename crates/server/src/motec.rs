//! MoTeC i2 logs (#164): write any laptrace lap or session as a `.ld` (+ `.ldx`
//! with the lap beacons) that i2 Pro/Standard opens, and read the logs AC EVO
//! writes itself to `Saved Games/ACE/MoTec/<car>/<track>/*.ld` (read-only) so
//! their extra channels (suspension, tyre temps, wheel speeds...) show next to a
//! laptrace lap.
//!
//! The `.ld` layout is the one EVO writes (build of 2026-11-30): a 1762-byte
//! header, the vehicle block at 1762, the venue at 5078, the event at 8180, the
//! channel headers (124 bytes each, a linked list) from 11336, then each
//! channel's samples as f32 one after the other. The writer keeps those
//! offsets, so a written file has EVO's header byte for byte (tested against
//! `testdata/evo/evo_mx5_head.ld`, the first 19 KB of a real EVO log).
//!
//! The `.ldx` is XML; EVO puts one beacon marker per lap end in it, `Time` in
//! microseconds from the start of the log. The final lap ends at the end of the
//! file, so it has no beacon.

use crate::share::{self, LapFile};
use crate::store;
use axum::extract::{Path as UrlPath, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use rusqlite::Connection;
use serde::Serialize;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const HEADER_LEN: usize = 1762;
const VEHICLE_PTR: usize = 1762;
const VENUE_PTR: usize = 5078;
const EVENT_PTR: usize = 8180;
const META_PTR: usize = 11336;
const META_LEN: usize = 124;
const LD_MARKER: u32 = 0x40;
const PRO_MAGIC: u32 = 0xc81a4;
/// Channel header counters start here in EVO's files (and i2's own).
const COUNTER0: u16 = 12001;
/// Sample rate of an exported laptrace lap (laptrace records at about 60 Hz).
pub const EXPORT_HZ: u16 = 60;

/// What the header says about the log.
#[derive(Clone, Debug, PartialEq, Default, Serialize)]
pub struct Meta {
    /// dd/mm/yyyy and hh:mm:ss, local time, as i2 shows them.
    pub date: String,
    pub time: String,
    pub driver: String,
    pub vehicle: String,
    pub vehicle_weight: u32,
    pub vehicle_type: String,
    pub vehicle_comment: String,
    pub venue: String,
    pub event: String,
    pub session: String,
    pub comment: String,
    pub short_comment: String,
    pub device_serial: u32,
    pub device_type: String,
    pub device_version: u16,
}

/// One channel's header as stored, before its samples are read.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Head {
    pub name: String,
    pub short: String,
    pub unit: String,
    pub freq: u16,
    pub n: u32,
    #[serde(skip)]
    pub data_ptr: u32,
    #[serde(skip)]
    dtype_a: u16,
    #[serde(skip)]
    dtype: u16,
    #[serde(skip)]
    shift: i16,
    #[serde(skip)]
    mul: i16,
    #[serde(skip)]
    scale: i16,
    #[serde(skip)]
    dec: i16,
}

impl Head {
    fn width(&self) -> usize {
        if self.dtype == 2 { 2 } else { 4 }
    }
    /// Seconds of data in the channel.
    pub fn seconds(&self) -> f64 {
        if self.freq == 0 { 0.0 } else { self.n as f64 / self.freq as f64 }
    }
    /// Raw bytes (little-endian) to values, with the channel's scaling.
    fn decode(&self, raw: &[u8]) -> Vec<f32> {
        let w = self.width();
        let float = self.dtype_a == 7;
        let scale = if self.scale == 0 { 1.0 } else { self.scale as f64 };
        let k = 10f64.powi(-(self.dec as i32));
        raw.chunks_exact(w)
            .map(|c| {
                let v = match (float, w) {
                    (true, 4) => f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64,
                    (true, _) => f16(u16::from_le_bytes([c[0], c[1]])) as f64,
                    (false, 4) => i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64,
                    (false, _) => i16::from_le_bytes([c[0], c[1]]) as f64,
                };
                ((v / scale * k + self.shift as f64) * self.mul as f64) as f32
            })
            .collect()
    }
}

/// A channel with its samples, for writing (and from a full read).
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub name: String,
    pub short: String,
    pub unit: String,
    pub freq: u16,
    pub data: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Log {
    pub meta: Meta,
    pub channels: Vec<Channel>,
}

fn f16(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1f) as i32;
    let m = (h & 0x3ff) as f32;
    s * match e {
        0 => m * 2f32.powi(-24),
        31 => if m == 0.0 { f32::INFINITY } else { f32::NAN },
        _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

// ------------------------------------------------------------------ reading

fn u16_at(b: &[u8], o: usize) -> Result<u16, String> {
    b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(|| format!("file ends before byte {o}"))
}
fn i16_at(b: &[u8], o: usize) -> Result<i16, String> {
    u16_at(b, o).map(|v| v as i16)
}
fn u32_at(b: &[u8], o: usize) -> Result<u32, String> {
    b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| format!("file ends before byte {o}"))
}
fn str_at(b: &[u8], o: usize, len: usize) -> String {
    let s = b.get(o..(o + len).min(b.len())).unwrap_or(&[]);
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..end]).trim().to_string()
}

/// The header and every channel's header. `b` needs only reach the end of the
/// channel headers (the samples are read separately).
pub fn parse_head(b: &[u8]) -> Result<(Meta, Vec<Head>), String> {
    if b.len() < HEADER_LEN || u32_at(b, 0)? != LD_MARKER {
        return Err("not a MoTeC .ld file".into());
    }
    let meta_ptr = u32_at(b, 8)? as usize;
    let event_ptr = u32_at(b, 36)? as usize;
    let mut m = Meta {
        device_serial: u32_at(b, 70)?,
        device_type: str_at(b, 74, 8),
        device_version: u16_at(b, 82)?,
        date: str_at(b, 94, 16),
        time: str_at(b, 126, 16),
        driver: str_at(b, 158, 64),
        vehicle: str_at(b, 222, 64),
        venue: str_at(b, 350, 64),
        short_comment: str_at(b, 1572, 64),
        ..Meta::default()
    };
    if event_ptr > 0 && event_ptr + 1154 <= b.len() {
        m.event = str_at(b, event_ptr, 64);
        m.session = str_at(b, event_ptr + 64, 64);
        m.comment = str_at(b, event_ptr + 128, 1024);
        let venue_ptr = u16_at(b, event_ptr + 1152)? as usize;
        if venue_ptr > 0 && venue_ptr + 1100 <= b.len() {
            let v = str_at(b, venue_ptr, 64);
            if !v.is_empty() {
                m.venue = v;
            }
            let veh = u16_at(b, venue_ptr + 1098)? as usize;
            if veh > 0 && veh + 260 <= b.len() {
                let id = str_at(b, veh, 64);
                if !id.is_empty() {
                    m.vehicle = id;
                }
                m.vehicle_weight = u32_at(b, veh + 192)?;
                m.vehicle_type = str_at(b, veh + 196, 32);
                m.vehicle_comment = str_at(b, veh + 228, 32);
            }
        }
    }
    let mut heads = Vec::new();
    let mut p = meta_ptr;
    while p != 0 {
        if heads.len() > 4096 {
            return Err("channel list does not end".into());
        }
        let h = Head {
            data_ptr: u32_at(b, p + 8)?,
            n: u32_at(b, p + 12)?,
            dtype_a: u16_at(b, p + 18)?,
            dtype: u16_at(b, p + 20)?,
            freq: u16_at(b, p + 22)?,
            shift: i16_at(b, p + 24)?,
            mul: i16_at(b, p + 26)?,
            scale: i16_at(b, p + 28)?,
            dec: i16_at(b, p + 30)?,
            name: str_at(b, p + 32, 32),
            short: str_at(b, p + 64, 8),
            unit: str_at(b, p + 72, 12),
        };
        heads.push(h);
        p = u32_at(b, p + 4)? as usize;
    }
    Ok((m, heads))
}

/// The whole file: header and every channel's samples.
/// (The server reads channels one at a time; this is for the tests and tools.)
#[allow(dead_code)]
pub fn parse(b: &[u8]) -> Result<Log, String> {
    let (meta, heads) = parse_head(b)?;
    let channels = heads
        .into_iter()
        .map(|h| {
            let start = h.data_ptr as usize;
            let raw = b.get(start..start + h.n as usize * h.width()).ok_or_else(|| format!("channel {} runs past the end of the file", h.name))?;
            Ok(Channel { data: h.decode(raw), name: h.name, short: h.short, unit: h.unit, freq: h.freq })
        })
        .collect::<Result<_, String>>()?;
    Ok(Log { meta, channels })
}

/// Header and channel headers of a file on disk, reading only that part.
pub fn read_head(path: &Path) -> Result<(Meta, Vec<Head>), String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut b = vec![0u8; META_PTR];
    let got = read_up_to(&mut f, &mut b)?;
    b.truncate(got);
    let meta_ptr = u32_at(&b, 8)? as usize;
    let data_ptr = u32_at(&b, 12)? as usize;
    // The channel headers sit between meta_ptr and data_ptr in every file seen.
    let want = data_ptr.max(meta_ptr + META_LEN).min(64 << 20);
    if want > b.len() {
        let mut rest = vec![0u8; want - b.len()];
        let n = read_up_to(&mut f, &mut rest)?;
        b.extend_from_slice(&rest[..n]);
    }
    parse_head(&b)
}

fn read_up_to(f: &mut std::fs::File, buf: &mut [u8]) -> Result<usize, String> {
    let mut got = 0;
    while got < buf.len() {
        match f.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(got)
}

/// One channel's samples from a file on disk.
pub fn read_channel(path: &Path, h: &Head) -> Result<Vec<f32>, String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(h.data_ptr as u64)).map_err(|e| e.to_string())?;
    let mut raw = vec![0u8; h.n as usize * h.width()];
    let n = read_up_to(&mut f, &mut raw)?;
    raw.truncate(n);
    Ok(h.decode(&raw))
}

/// Beacon (lap end) times in seconds from an `.ldx`, in order.
pub fn parse_beacons(ldx: &str) -> Vec<f64> {
    let mut out: Vec<f64> = ldx
        .split("<Marker ")
        .skip(1)
        .filter(|m| m.contains("ClassName=\"BCN\""))
        .filter_map(|m| {
            let t = m.split("Time=\"").nth(1)?.split('"').next()?;
            t.trim().parse::<f64>().ok().map(|us| us / 1e6)
        })
        .collect();
    out.sort_by(f64::total_cmp);
    out
}

// ------------------------------------------------------------------ writing

fn put(b: &mut [u8], o: usize, v: &[u8]) {
    b[o..o + v.len()].copy_from_slice(v);
}
fn put_str(b: &mut [u8], o: usize, len: usize, s: &str) {
    let bytes = s.as_bytes();
    // Leave room for the terminating NUL; never cut a UTF-8 character in half.
    let mut n = bytes.len().min(len - 1);
    while n > 0 && !s.is_char_boundary(n) {
        n -= 1;
    }
    b[o..o + n].copy_from_slice(&bytes[..n]);
}

/// A `.ld` file in EVO's layout.
pub fn write(log: &Log) -> Vec<u8> {
    let n = log.channels.len();
    let data_ptr = META_PTR + n * META_LEN;
    let total = data_ptr + log.channels.iter().map(|c| c.data.len() * 4).sum::<usize>();
    let mut b = vec![0u8; total];
    let m = &log.meta;
    put(&mut b, 0, &LD_MARKER.to_le_bytes());
    put(&mut b, 8, &(if n > 0 { META_PTR } else { 0 } as u32).to_le_bytes());
    put(&mut b, 12, &(data_ptr as u32).to_le_bytes());
    put(&mut b, 36, &(EVENT_PTR as u32).to_le_bytes());
    put(&mut b, 64, &1u16.to_le_bytes());
    put(&mut b, 66, &0x4240u16.to_le_bytes());
    put(&mut b, 68, &0xfu16.to_le_bytes());
    put(&mut b, 70, &m.device_serial.to_le_bytes());
    put_str(&mut b, 74, 8, &m.device_type);
    put(&mut b, 82, &m.device_version.to_le_bytes());
    put(&mut b, 84, &0xadb0u16.to_le_bytes());
    put(&mut b, 86, &(n as u32).to_le_bytes());
    put_str(&mut b, 94, 16, &m.date);
    put_str(&mut b, 126, 16, &m.time);
    put_str(&mut b, 158, 64, &m.driver);
    // EVO leaves the header's vehicle empty and names it in the vehicle block.
    put_str(&mut b, 350, 64, &m.venue);
    put(&mut b, 1502, &PRO_MAGIC.to_le_bytes());
    put_str(&mut b, 1572, 64, &m.short_comment);
    put(&mut b, 1644, &99u32.to_le_bytes());
    // Vehicle, venue, event.
    put_str(&mut b, VEHICLE_PTR, 64, &m.vehicle);
    put(&mut b, VEHICLE_PTR + 192, &m.vehicle_weight.to_le_bytes());
    put_str(&mut b, VEHICLE_PTR + 196, 32, &m.vehicle_type);
    put_str(&mut b, VEHICLE_PTR + 228, 32, &m.vehicle_comment);
    put_str(&mut b, VENUE_PTR, 64, &m.venue);
    put(&mut b, VENUE_PTR + 1098, &(VEHICLE_PTR as u16).to_le_bytes());
    put_str(&mut b, EVENT_PTR, 64, &m.event);
    put_str(&mut b, EVENT_PTR + 64, 64, &m.session);
    put_str(&mut b, EVENT_PTR + 128, 1024, &m.comment);
    put(&mut b, EVENT_PTR + 1152, &(VENUE_PTR as u16).to_le_bytes());
    // Channel headers, then samples.
    let mut dp = data_ptr;
    for (i, c) in log.channels.iter().enumerate() {
        let p = META_PTR + i * META_LEN;
        let prev = if i == 0 { 0 } else { p - META_LEN };
        let next = if i + 1 == n { 0 } else { p + META_LEN };
        put(&mut b, p, &(prev as u32).to_le_bytes());
        put(&mut b, p + 4, &(next as u32).to_le_bytes());
        put(&mut b, p + 8, &(dp as u32).to_le_bytes());
        put(&mut b, p + 12, &(c.data.len() as u32).to_le_bytes());
        put(&mut b, p + 16, &(COUNTER0.wrapping_add(i as u16)).to_le_bytes());
        put(&mut b, p + 18, &7u16.to_le_bytes()); // float
        put(&mut b, p + 20, &4u16.to_le_bytes()); // 4 bytes
        put(&mut b, p + 22, &c.freq.to_le_bytes());
        put(&mut b, p + 24, &0i16.to_le_bytes()); // shift
        put(&mut b, p + 26, &1i16.to_le_bytes()); // mul
        put(&mut b, p + 28, &1i16.to_le_bytes()); // scale
        put(&mut b, p + 30, &0i16.to_le_bytes()); // dec
        put_str(&mut b, p + 32, 32, &c.name);
        put_str(&mut b, p + 64, 8, &c.short);
        put_str(&mut b, p + 72, 12, &c.unit);
        for v in &c.data {
            put(&mut b, dp, &v.to_le_bytes());
            dp += 4;
        }
    }
    b
}

/// An `.ldx` with a beacon at each lap end (seconds from the log start), in
/// EVO's form.
pub fn write_ldx(beacons: &[f64]) -> String {
    let mut s = String::from(r#"<?xml version="1.0"?><LDXFile Locale="English_Australia.1252" DefaultLocale="C" Version="1.6"><Layers><Layer LayerName=""><MarkerBlock><MarkerGroup Name="Beacons">"#);
    for (i, t) in beacons.iter().enumerate() {
        s.push_str(&format!(r#"<Marker Version="100" ClassName="BCN" Name="{i}, id=99" Flags="13" Time="{}" />"#, (t * 1e6).round() as i64));
    }
    s.push_str("</MarkerGroup></MarkerBlock></Layer></Layers></LDXFile>");
    s
}

// ------------------------------------------------------------ laptrace → .ld

/// Local date and time (dd/mm/yyyy, hh:mm:ss) of a unix-ms instant.
fn local_date_time(ms: i64) -> (String, String) {
    let Some(tm) = crate::platform::local_time(ms.div_euclid(1000)) else {
        return (String::new(), String::new());
    };
    (format!("{:02}/{:02}/{:04}", tm.day, tm.month, tm.year), format!("{:02}:{:02}:{:02}", tm.hour, tm.min, tm.sec))
}

/// Value of `v` at time `t` (same unit as `ts`), with `j` a cursor that only
/// moves forward. `step` holds the previous sample (gear and the like).
fn at(ts: &[f32], v: &[f32], t: f32, j: &mut usize, step: bool) -> f32 {
    let last = ts.len() - 1;
    while *j < last && ts[*j + 1] <= t {
        *j += 1;
    }
    let i = *j;
    if i >= last || t <= ts[i] {
        return v[i];
    }
    if step {
        return v[i];
    }
    let f = (t - ts[i]) / (ts[i + 1] - ts[i]).max(1e-6);
    v[i] + (v[i + 1] - v[i]) * f.clamp(0.0, 1.0)
}

/// Lap distance in metres, unwrapped across the line (like the web's distanceAxis).
fn lap_distance(pos: &[f32], len: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(pos.len());
    let mut offset = if pos.first().is_some_and(|&p| p > 0.5) { -1.0 } else { 0.0 };
    let mut prev = pos.first().copied().unwrap_or(0.0);
    for (i, &p) in pos.iter().enumerate() {
        if i > 0 && prev > 0.9 && p < 0.1 {
            offset += 1.0;
        }
        if i > 0 && prev < 0.1 && p > 0.9 {
            offset -= 1.0;
        }
        out.push(((p + offset) * len).max(0.0));
        prev = p;
    }
    out
}

/// Centred moving average over `half` samples each side.
fn smooth(v: &[f32], half: usize) -> Vec<f32> {
    let n = v.len();
    let mut pre = vec![0f64; n + 1];
    for i in 0..n {
        pre[i + 1] = pre[i] + v[i] as f64;
    }
    (0..n)
        .map(|i| {
            let a = i.saturating_sub(half);
            let b = (i + half + 1).min(n);
            ((pre[b] - pre[a]) / (b - a) as f64) as f32
        })
        .collect()
}

/// Longitudinal and lateral acceleration in G from speed and position at a
/// fixed rate. laptrace stores no accelerometer, so these are derived: speed's
/// rate of change, and speed × the heading's rate of change. Positive lateral
/// = accelerating towards the driver's left (a left-hander), as in EVO's G_LAT
/// (checked against EVO's own log of the same lap: correlation 0.96).
fn derived_g(speed_kmh: &[f32], x: &[f32], z: &[f32], hz: f32) -> (Vec<f32>, Vec<f32>) {
    let n = speed_kmh.len();
    if n < 3 {
        return (vec![0.0; n], vec![0.0; n]);
    }
    let half = (hz * 0.15) as usize; // ±0.15 s
    let v: Vec<f32> = smooth(&speed_kmh.iter().map(|s| s / 3.6).collect::<Vec<_>>(), half);
    let (xs, zs) = (smooth(x, half), smooth(z, half));
    let dt = 1.0 / hz;
    let mut lon = vec![0f32; n];
    let mut yaw = vec![0f32; n];
    let mut heading = vec![0f32; n];
    for i in 0..n {
        let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
        let (dx, dz) = (xs[b] - xs[a], zs[b] - zs[a]);
        heading[i] = if dx.abs() + dz.abs() > 1e-4 { dz.atan2(dx) } else if i > 0 { heading[i - 1] } else { 0.0 };
        lon[i] = (v[b] - v[a]) / (dt * (b - a).max(1) as f32) / 9.81;
    }
    for i in 0..n {
        let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
        let mut dh = heading[b] - heading[a];
        while dh > std::f32::consts::PI {
            dh -= 2.0 * std::f32::consts::PI;
        }
        while dh < -std::f32::consts::PI {
            dh += 2.0 * std::f32::consts::PI;
        }
        yaw[i] = dh / (dt * (b - a).max(1) as f32);
    }
    // AC's world is left-handed (+z down the screen): a clockwise turn on the
    // map (to the driver's right) makes atan2(dz, dx) grow.
    let lat: Vec<f32> = (0..n).map(|i| -v[i] * yaw[i] / 9.81).collect();
    (smooth(&lon, half), smooth(&lat, half))
}

/// Channels in laptrace's samples, as (name in the file, unit, sample field, scale, stepped).
const EXPORT: [(&str, &str, &str, f32, bool); 10] = [
    ("Ground Speed", "km/h", "speed_kmh", 1.0, false),
    ("Throttle Pos", "%", "gas", 100.0, false),
    ("Brake Pos", "%", "brake", 100.0, false),
    ("Steering Pos", "", "steer", 1.0, false),
    ("Gear", "", "gear", 1.0, true),
    ("Engine RPM", "rpm", "rpm", 1.0, false),
    ("Car Coord X", "m", "x", 1.0, false),
    ("Car Coord Y", "m", "y", 1.0, false),
    ("Car Coord Z", "m", "z", 1.0, false),
    ("Tyres Out", "", "tyres_out", 1.0, true),
];

/// Laps (oldest first) as one log at `hz`, laid out on the real clock: each
/// lap starts `lap_ms` before it was recorded; time between laps (pits, menus)
/// is zeros. Returns the log and the beacon times for its `.ldx`.
pub fn from_laps(laps: &[LapFile], hz: u16) -> (Log, Vec<f64>) {
    let mut laps: Vec<&LapFile> = laps.iter().filter(|l| l.samples.get("t_ms").is_some_and(|t| !t.is_empty())).collect();
    laps.sort_by_key(|l| l.recorded_at);
    let Some(first) = laps.first() else { return (Log::default(), Vec::new()) };
    let t0 = first.recorded_at - first.lap_ms as i64;
    let hzf = hz as f32;
    // Each lap's start and end (s from the log start); a lap never starts before the previous one ends.
    let mut spans = Vec::new();
    let mut prev_end = 0f64;
    for l in &laps {
        let start = (((l.recorded_at - l.lap_ms as i64) - t0) as f64 / 1000.0).max(prev_end);
        let end = start + l.lap_ms as f64 / 1000.0;
        spans.push((start, end));
        prev_end = end;
    }
    let total = (prev_end * hz as f64).ceil() as usize;
    let names: Vec<(&str, &str)> = EXPORT.iter().map(|e| (e.0, e.1)).chain([("Lap Distance", "m"), ("Lap Time", "s"), ("G Force Long", "G"), ("G Force Lat", "G")]).collect();
    let mut data: Vec<Vec<f32>> = vec![vec![0.0; total]; names.len()];
    for (l, &(start, end)) in laps.iter().zip(&spans) {
        let ts: Vec<f32> = l.samples["t_ms"].iter().map(|t| t / 1000.0).collect();
        let col = |k: &str| l.samples.get(k).cloned().unwrap_or_else(|| vec![0.0; ts.len()]);
        let dist = lap_distance(&col("pos"), l.track_length_m);
        let (i0, i1) = (((start * hz as f64).ceil() as usize).min(total), ((end * hz as f64).ceil() as usize).min(total));
        let lap_t = |i: usize| (i as f64 / hz as f64 - start) as f32;
        for (c, e) in EXPORT.iter().enumerate() {
            let v = col(e.2);
            let mut j = 0;
            for i in i0..i1 {
                data[c][i] = at(&ts, &v, lap_t(i), &mut j, e.4) * e.3;
            }
        }
        let base = EXPORT.len();
        let mut j = 0;
        for i in i0..i1 {
            data[base][i] = at(&ts, &dist, lap_t(i), &mut j, false);
            data[base + 1][i] = lap_t(i);
        }
        let (lon, lat) = derived_g(&data[0][i0..i1], &data[6][i0..i1], &data[8][i0..i1], hzf);
        data[base + 2][i0..i1].copy_from_slice(&lon);
        data[base + 3][i0..i1].copy_from_slice(&lat);
    }
    let (date, time) = local_date_time(t0);
    let last = laps[laps.len() - 1];
    let meta = Meta {
        date,
        time,
        driver: first.driver.clone(),
        vehicle: first.car.clone(),
        venue: if first.layout.is_empty() { first.track.clone() } else { format!("{} {}", first.track, first.layout) },
        event: "laptrace".into(),
        session: first.game.to_uppercase(),
        comment: if laps.len() == 1 { format!("laptrace lap {}", first.lap_number) } else { format!("laptrace laps {}-{}", first.lap_number, last.lap_number) },
        short_comment: format!("{} lap{}", laps.len(), if laps.len() == 1 { "" } else { "s" }),
        device_serial: 8004,
        device_type: "ADL".into(),
        device_version: 420,
        ..Meta::default()
    };
    let channels = names.iter().zip(data).map(|(&(name, unit), data)| Channel { name: name.into(), short: String::new(), unit: unit.into(), freq: hz, data }).collect();
    // A beacon at every lap end but the last (the end of the file), as EVO does.
    let beacons = spans.iter().take(spans.len().saturating_sub(1)).map(|s| s.1).collect();
    (Log { meta, channels }, beacons)
}

// --------------------------------------------------------------- EVO's logs

/// One of EVO's logs, from its header and `.ldx` only.
#[derive(Clone, Debug, Serialize)]
pub struct LogInfo {
    #[serde(skip)]
    pub path: PathBuf,
    /// Path under the MoTec folder.
    pub file: String,
    pub car: String,
    /// The track folder's name (EVO's venue field says "empty").
    pub track: String,
    /// When the file was last written (unix ms): the end of the session.
    pub end_ms: i64,
    pub duration_s: f64,
    pub beacons: Vec<f64>,
    pub channels: Vec<Head>,
}

/// EVO's MoTeC folder: LAPTRACE_EVO_MOTEC, else `<Saved Games/ACE>/MoTec`.
pub fn evo_dir() -> PathBuf {
    std::env::var_os("LAPTRACE_EVO_MOTEC").map(PathBuf::from).unwrap_or_else(|| crate::evomods::Paths::from_env().saved.join("MoTec"))
}

/// Every `.ld` under `dir` (car/track/file), newest first. Unreadable files are skipped.
pub fn list_logs(dir: &Path) -> Vec<LogInfo> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && depth < 3 {
                stack.push((p, depth + 1));
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ld")) {
                if let Some(i) = log_info(dir, &p) {
                    out.push(i);
                }
            }
        }
    }
    out.sort_by_key(|l| std::cmp::Reverse(l.end_ms));
    out
}

fn log_info(dir: &Path, p: &Path) -> Option<LogInfo> {
    let (meta, channels) = read_head(p).ok()?;
    let end_ms = std::fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
    let beacons = std::fs::read_to_string(p.with_extension("ldx")).map(|s| parse_beacons(&s)).unwrap_or_default();
    let rel = p.strip_prefix(dir).unwrap_or(p);
    let parts: Vec<String> = rel.iter().map(|s| s.to_string_lossy().to_string()).collect();
    let track = if parts.len() >= 3 { parts[parts.len() - 2].clone() } else { meta.venue.clone() };
    let car = if !meta.vehicle.is_empty() { meta.vehicle.clone() } else if parts.len() >= 3 { parts[parts.len() - 3].clone() } else { String::new() };
    let duration_s = channels.iter().map(Head::seconds).fold(0.0, f64::max);
    // A session opened and closed without a sample (EVO still writes the file,
    // every channel empty): nothing to match or read, so it is not listed.
    if duration_s <= 0.0 {
        return None;
    }
    Some(LogInfo { path: p.to_path_buf(), file: rel.to_string_lossy().to_string(), car, track, end_ms, duration_s, beacons, channels })
}

/// A laptrace lap, as much as matching needs.
#[derive(Clone, Debug)]
pub struct LapRef {
    pub id: i64,
    pub car: String,
    pub track: String,
    pub layout: String,
    pub lap_ms: i32,
    pub recorded_at: i64,
}

/// Where a laptrace lap sits in a log (seconds from the log start).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Match {
    pub lap_id: i64,
    pub start_s: f64,
    pub end_s: f64,
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Same car and track: EVO names the folders "<car>/<track><layout>", laptrace
/// stores the track and layout apart.
fn same_combo(log: &LogInfo, l: &LapRef) -> bool {
    norm(&log.car) == norm(&l.car) && {
        let t = norm(&log.track);
        t == norm(&format!("{}{}", l.track, l.layout)) || t == norm(&l.track)
    }
}

/// Lap ends must agree this closely with a beacon, and lap times with the
/// beacon-to-beacon time, to count.
const LAP_TOL_MS: f64 = 40.0;
const END_TOL_MS: f64 = 400.0;

/// The laptrace laps this log holds. The log's clock is anchored on a lap whose
/// time equals one beacon-to-beacon stretch; the anchor that puts the most lap
/// ends on beacons wins. Without such a lap nothing matches (the file's own
/// times are not precise enough to place laps on their own).
pub fn match_laps(log: &LogInfo, laps: &[LapRef]) -> Vec<Match> {
    let dur = log.duration_s;
    let window = (log.end_ms - (dur * 1000.0) as i64 - 120_000, log.end_ms + 60_000);
    let cands: Vec<&LapRef> = laps.iter().filter(|l| same_combo(log, l) && l.recorded_at >= window.0 && l.recorded_at <= window.1).collect();
    let mut bounds = vec![0.0];
    bounds.extend(log.beacons.iter().copied().filter(|&b| b > 0.0 && b < dur));
    bounds.push(dur);
    let ends: Vec<f64> = bounds[1..].to_vec();
    let mut best: Option<(usize, f64)> = None;
    for w in bounds.windows(2) {
        let seg_ms = (w[1] - w[0]) * 1000.0;
        for l in cands.iter().filter(|l| (l.lap_ms as f64 - seg_ms).abs() <= LAP_TOL_MS) {
            let offset = l.recorded_at as f64 - w[1] * 1000.0; // unix ms of the log's start
            let hits = cands.iter().filter(|o| ends.iter().any(|&e| (o.recorded_at as f64 - offset - e * 1000.0).abs() <= END_TOL_MS)).count();
            if best.is_none_or(|(h, _)| hits > h) {
                best = Some((hits, offset));
            }
        }
    }
    let Some((_, offset)) = best else { return Vec::new() };
    let mut out: Vec<Match> = cands
        .iter()
        .filter_map(|l| {
            let end_s = (l.recorded_at as f64 - offset) / 1000.0;
            let start_s = end_s - l.lap_ms as f64 / 1000.0;
            (start_s >= -1.0 && end_s <= dur + 1.0).then(|| Match { lap_id: l.id, start_s: start_s.max(0.0), end_s: end_s.min(dur) })
        })
        .collect();
    out.sort_by(|a, b| a.start_s.total_cmp(&b.start_s));
    out
}

fn evo_laps(conn: &Connection) -> rusqlite::Result<Vec<LapRef>> {
    let mut st = conn.prepare("SELECT id, car, track, layout, lap_ms, recorded_at FROM laps WHERE game = 'evo' AND source = 'player'")?;
    let rows = st.query_map([], |r| Ok(LapRef { id: r.get(0)?, car: r.get(1)?, track: r.get(2)?, layout: r.get(3)?, lap_ms: r.get(4)?, recorded_at: r.get(5)? }))?;
    rows.collect()
}

/// The EVO log holding lap `id`, and where.
fn log_for_lap(conn: &Connection, dir: &Path, id: i64) -> Result<Option<(LogInfo, Match)>, StatusCode> {
    let laps = evo_laps(conn).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let Some(lap) = laps.iter().find(|l| l.id == id) else { return Ok(None) };
    for log in list_logs(dir) {
        if !same_combo(&log, lap) {
            continue;
        }
        if let Some(m) = match_laps(&log, &laps).into_iter().find(|m| m.lap_id == id) {
            return Ok(Some((log, m)));
        }
    }
    Ok(None)
}

/// Seconds to add to a match so the log's SPEED (m/s) lines up with the lap's
/// own speed, searched within ±1 s. EVO's channels run about 0.33 s behind its
/// lap beacon (measured on the MX-5 log of 30 Nov 2026), so the beacon alone
/// leaves the traces visibly apart.
pub fn speed_lag(log_speed: &[f32], hz: u16, m: &Match, t_ms: &[f32], speed_kmh: &[f32]) -> f64 {
    if hz == 0 || log_speed.is_empty() || t_ms.is_empty() {
        return 0.0;
    }
    let hz = hz as f64;
    let steps = hz as i64; // ±1 s
    let mut best = (f64::MAX, 0.0);
    for k in -steps..=steps {
        let lag = k as f64 / hz;
        let (mut sum, mut n) = (0.0, 0usize);
        for (&t, &v) in t_ms.iter().zip(speed_kmh).step_by(4) {
            let idx = ((m.start_s + lag + t as f64 / 1000.0) * hz).round();
            if idx < 0.0 || idx as usize >= log_speed.len() {
                continue;
            }
            sum += (log_speed[idx as usize] as f64 * 3.6 - v as f64).abs();
            n += 1;
        }
        if n > 50 && sum / (n as f64) < best.0 {
            best = (sum / n as f64, lag);
        }
    }
    best.1
}

/// EVO labels G_LAT and G_LON "m/s2" but stores G.
fn unit_of(name: &str, unit: &str) -> String {
    if matches!(name, "G_LAT" | "G_LON") { "G".into() } else { unit.into() }
}

// ---------------------------------------------------------------- HTTP

fn safe_name(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    s.trim_matches('_').to_string()
}

fn download(name: String, ty: &'static str, body: Vec<u8>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, ty.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], body)
}

fn lap_files(conn: &Connection, ids: &[i64]) -> Result<Vec<LapFile>, StatusCode> {
    let mut out = Vec::new();
    for &id in ids {
        if let Some(f) = share::export(conn, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
            out.push(f);
        }
    }
    if out.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(out)
}

fn base_name(laps: &[LapFile], what: &str) -> String {
    let f = &laps[0];
    safe_name(&format!("{}_{}{}_{}", f.car, f.track, if f.layout.is_empty() { String::new() } else { format!("_{}", f.layout) }, what))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, StatusCode> + Send + 'static) -> Result<T, StatusCode> {
    tokio::task::spawn_blocking(f).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// The laps of a session, oldest first.
fn session_lap_ids(conn: &Connection, key: i64) -> Result<Vec<i64>, StatusCode> {
    let (laps, ex) = store::player_laps_with_excluded(conn).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let d = crate::sessions::detail_of(&laps, &ex, key).ok_or(StatusCode::NOT_FOUND)?;
    let mut ls = d.laps;
    ls.sort_by_key(|l| (l.recorded_at, l.id));
    Ok(ls.into_iter().map(|l| l.id).collect())
}

fn export_ids(path: PathBuf, ids: impl FnOnce(&Connection) -> Result<Vec<i64>, StatusCode> + Send + 'static, what: impl Fn(&[LapFile]) -> String + Send + 'static, ldx: bool) -> impl std::future::Future<Output = Result<(String, Vec<u8>), StatusCode>> {
    blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps = lap_files(&conn, &ids(&conn)?)?;
        let (log, beacons) = from_laps(&laps, EXPORT_HZ);
        let name = base_name(&laps, &what(&laps));
        Ok(if ldx { (format!("{name}.ldx"), write_ldx(&beacons).into_bytes()) } else { (format!("{name}.ld"), write(&log)) })
    })
}

/// GET /api/laps/{id}/motec.ld
pub async fn lap_ld(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>) -> Result<impl IntoResponse, StatusCode> {
    let (name, body) = export_ids(app.db_path.clone(), move |_| Ok(vec![id]), |l| format!("lap{}", l[0].lap_number), false).await?;
    Ok(download(name, "application/octet-stream", body))
}

/// GET /api/laps/{id}/motec.ldx
pub async fn lap_ldx(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>) -> Result<impl IntoResponse, StatusCode> {
    let (name, body) = export_ids(app.db_path.clone(), move |_| Ok(vec![id]), |l| format!("lap{}", l[0].lap_number), true).await?;
    Ok(download(name, "application/xml", body))
}

fn session_what(l: &[LapFile]) -> String {
    let (d, t) = local_date_time(l[0].recorded_at - l[0].lap_ms as i64);
    format!("{}_{}", d.split('/').rev().collect::<Vec<_>>().join("-"), t.replace(':', ""))
}

/// GET /api/sessions/{key}/motec.ld — every lap of the session, one beacon per lap.
pub async fn session_ld(State(app): State<crate::Shared>, UrlPath(key): UrlPath<i64>) -> Result<impl IntoResponse, StatusCode> {
    let (name, body) = export_ids(app.db_path.clone(), move |c| session_lap_ids(c, key), session_what, false).await?;
    Ok(download(name, "application/octet-stream", body))
}

/// GET /api/sessions/{key}/motec.ldx
pub async fn session_ldx(State(app): State<crate::Shared>, UrlPath(key): UrlPath<i64>) -> Result<impl IntoResponse, StatusCode> {
    let (name, body) = export_ids(app.db_path.clone(), move |c| session_lap_ids(c, key), session_what, true).await?;
    Ok(download(name, "application/xml", body))
}

#[derive(Serialize)]
pub struct LogEntry {
    #[serde(flatten)]
    pub log: LogInfo,
    pub laps: Vec<Match>,
}

/// GET /api/motec/logs — EVO's own logs and the laptrace laps each one holds.
pub async fn logs_json(State(app): State<crate::Shared>) -> Result<Json<Vec<LogEntry>>, StatusCode> {
    let path = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps = evo_laps(&conn).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(list_logs(&evo_dir()).into_iter().map(|log| LogEntry { laps: match_laps(&log, &laps), log }).collect()))
    })
    .await
}

#[derive(Serialize)]
pub struct LapLog {
    pub file: String,
    pub start_s: f64,
    pub end_s: f64,
    pub channels: Vec<Head>,
}

/// GET /api/laps/{id}/motec — the EVO log holding this lap and its channels (404: none).
pub async fn lap_log_json(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<LapLog>, StatusCode> {
    let path = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let (log, m) = log_for_lap(&conn, &evo_dir(), id)?.ok_or(StatusCode::NOT_FOUND)?;
        let channels = log.channels.into_iter().map(|h| Head { unit: unit_of(&h.name, &h.unit), ..h }).collect();
        Ok(Json(LapLog { file: log.file, start_s: m.start_s, end_s: m.end_s, channels }))
    })
    .await
}

/// A log channel at each of a lap's own samples: `t_ms` is the lap timer, so
/// sample i sits at `start_s + t_ms[i]/1000` in the log.
pub fn at_samples(head: &Head, data: &[f32], m: &Match, t_ms: &[f32]) -> Vec<Option<f32>> {
    if data.is_empty() || head.freq == 0 {
        return vec![None; t_ms.len()];
    }
    let hz = head.freq as f64;
    let ts: Vec<f32> = (0..data.len()).map(|i| (i as f64 / hz) as f32).collect();
    let mut j = 0;
    let mut out = Vec::with_capacity(t_ms.len());
    for &t in t_ms {
        let lt = m.start_s + t as f64 / 1000.0;
        if lt < 0.0 || lt > data.len() as f64 / hz {
            out.push(None);
            continue;
        }
        let step = matches!(head.name.as_str(), "GEAR" | "TC" | "ABS" | "LAP_BEACON");
        // `at` only moves forward; t_ms is increasing, so that holds.
        out.push(Some(at(&ts, data, lt as f32, &mut j, step)));
    }
    out
}

#[derive(Serialize)]
pub struct ChannelValues {
    pub name: String,
    pub unit: String,
    /// One value per sample of the laptrace lap (null outside the log).
    pub values: Vec<Option<f32>>,
}

/// GET /api/laps/{id}/motec/{channel} — one channel of the EVO log, at the lap's samples.
pub async fn lap_channel_json(State(app): State<crate::Shared>, UrlPath((id, channel)): UrlPath<(i64, String)>) -> Result<Json<ChannelValues>, StatusCode> {
    let path = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let (log, m) = log_for_lap(&conn, &evo_dir(), id)?.ok_or(StatusCode::NOT_FOUND)?;
        let head = log.channels.iter().find(|h| h.name == channel).ok_or(StatusCode::NOT_FOUND)?;
        let data = read_channel(&log.path, head).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let f = share::export(&conn, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)?;
        let t_ms = f.samples.get("t_ms").cloned().unwrap_or_default();
        let m = match log.channels.iter().find(|h| h.name == "SPEED") {
            Some(sh) => {
                let sp = read_channel(&log.path, sh).unwrap_or_default();
                let lag = speed_lag(&sp, sh.freq, &m, &t_ms, f.samples.get("speed_kmh").map_or(&[][..], |v| &v[..]));
                Match { start_s: m.start_s + lag, end_s: m.end_s + lag, ..m }
            }
            None => m,
        };
        Ok(Json(ChannelValues { name: head.name.clone(), unit: unit_of(&head.name, &head.unit), values: at_samples(head, &data, &m, &t_ms) }))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const EVO_HEAD: &[u8] = include_bytes!("../testdata/evo/evo_mx5_head.ld");
    const EVO_LDX: &str = include_str!("../testdata/evo/evo_mx5.ldx");

    #[test]
    fn reads_evo_header_and_channel_list() {
        let (m, heads) = parse_head(EVO_HEAD).unwrap();
        assert_eq!(m.vehicle, "Mazda MX-5 ND Cup");
        assert_eq!(m.vehicle_weight, 1095);
        assert_eq!(m.venue, "empty");
        assert_eq!(m.event, "empty");
        assert_eq!((m.date.as_str(), m.time.as_str()), ("30/11/2026", "20:20:40"));
        assert_eq!((m.device_type.as_str(), m.device_serial, m.device_version), ("ADL", 8004, 420));
        assert_eq!(heads.len(), 62);
        let names: Vec<&str> = heads.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(&names[..6], ["LAP_BEACON", "G_LAT", "ROTY", "STEERANGLE", "SPEED", "THROTTLE"]);
        assert!(names.contains(&"SUS_TRAVEL_LF") && names.contains(&"TYRE_PRESS_RR") && names.contains(&"ROAD_TEMP"));
        let sus = heads.iter().find(|h| h.name == "SUS_TRAVEL_LF").unwrap();
        assert_eq!((sus.freq, sus.n, sus.unit.as_str()), (200, 107415, "mm"));
        assert!((heads[0].seconds() - 537.08).abs() < 0.01);
    }

    #[test]
    fn written_header_matches_evo_byte_for_byte() {
        // Rewrite EVO's own header and channel list (zeros for samples): the
        // first 19 KB must come out identical.
        let (meta, heads) = parse_head(EVO_HEAD).unwrap();
        let log = Log {
            meta,
            channels: heads.iter().map(|h| Channel { name: h.name.clone(), short: h.short.clone(), unit: h.unit.clone(), freq: h.freq, data: vec![0.0; h.n as usize] }).collect(),
        };
        let mut out = write(&log);
        out.truncate(EVO_HEAD.len());
        let diff: Vec<usize> = (0..EVO_HEAD.len()).filter(|&i| out[i] != EVO_HEAD[i]).collect();
        assert!(diff.is_empty(), "differs at {} bytes, first at {:?}", diff.len(), &diff[..diff.len().min(8)]);
    }

    #[test]
    fn beacons_from_evo_ldx_and_round_trip() {
        let b = parse_beacons(EVO_LDX);
        assert_eq!(b.len(), 4);
        assert!((b[0] - 107.706).abs() < 1e-6 && (b[3] - 432.357).abs() < 1e-6);
        assert_eq!(parse_beacons(&write_ldx(&b)), b);
        assert!(parse_beacons(&write_ldx(&[])).is_empty());
    }

    #[test]
    fn write_read_round_trip() {
        let log = Log {
            meta: Meta { driver: "charlie".into(), vehicle: "Ferrari 296 GT3".into(), venue: "Kyalami GP".into(), event: "laptrace".into(), session: "EVO".into(), date: "01/12/2026".into(), time: "08:00:00".into(), device_type: "ADL".into(), device_serial: 8004, device_version: 420, short_comment: "1 lap".into(), comment: "c".into(), ..Meta::default() },
            channels: vec![
                Channel { name: "Ground Speed".into(), short: String::new(), unit: "km/h".into(), freq: 60, data: vec![0.0, 100.5, 250.25] },
                Channel { name: "Gear".into(), short: "g".into(), unit: String::new(), freq: 20, data: vec![1.0, 2.0] },
            ],
        };
        let back = parse(&write(&log)).unwrap();
        assert_eq!(back, log);
    }

    #[test]
    fn decodes_scaled_int_and_half_channels() {
        let mut h = Head { name: "x".into(), short: String::new(), unit: String::new(), freq: 10, n: 2, data_ptr: 0, dtype_a: 3, dtype: 2, shift: 1, mul: 2, scale: 10, dec: 1 };
        // (raw/10 * 0.1 + 1) * 2
        let raw: Vec<u8> = [100i16, -50].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(h.decode(&raw), vec![4.0, 1.0]);
        h = Head { dtype_a: 7, dtype: 2, shift: 0, mul: 1, scale: 1, dec: 0, ..h };
        let raw: Vec<u8> = [0x3c00u16, 0xc000].iter().flat_map(|v| v.to_le_bytes()).collect(); // 1.0, -2.0
        assert_eq!(h.decode(&raw), vec![1.0, -2.0]);
    }

    fn lap(n: i32, lap_ms: i32, recorded_at: i64) -> LapFile {
        let k = (lap_ms / 17) as usize;
        let t: Vec<f32> = (0..k).map(|i| 17.0 * i as f32 + 10.0).collect();
        let mut s = BTreeMap::new();
        s.insert("t_ms".to_string(), t.clone());
        s.insert("pos".to_string(), t.iter().map(|t| t / lap_ms as f32).collect());
        s.insert("speed_kmh".to_string(), vec![180.0; k]);
        s.insert("gas".to_string(), vec![0.5; k]);
        s.insert("gear".to_string(), t.iter().map(|t| if *t < lap_ms as f32 / 2.0 { 3.0 } else { 4.0 }).collect());
        // A circle of radius 100 m, clockwise on the screen (a right-hander).
        let w = 50.0 / 100.0; // 50 m/s on r=100 → 0.5 rad/s
        s.insert("x".to_string(), t.iter().map(|t| 100.0 * (w * t / 1000.0).cos()).collect());
        s.insert("z".to_string(), t.iter().map(|t| 100.0 * (w * t / 1000.0).sin()).collect());
        LapFile {
            format: share::FORMAT.into(), version: 1, game: "evo".into(), track: "Kyalami".into(), layout: "GP".into(), car: "Ferrari 296 GT3".into(), driver: "charlie".into(),
            lap_number: n, lap_ms, sector_ms: vec![], valid: true, kind: "timed".into(), invalid_reason: None, track_length_m: 4500.0, recorded_at, setup: None, incar: None, samples: s,
        }
    }

    #[test]
    fn laps_become_one_log_with_a_beacon_per_lap() {
        let laps = [lap(2, 100_000, 1_000_100_000), lap(3, 101_000, 1_000_201_000)];
        let (log, beacons) = from_laps(&laps, 60);
        assert_eq!(beacons, vec![100.0]);
        let ch = |n: &str| log.channels.iter().find(|c| c.name == n).unwrap();
        assert_eq!(ch("Ground Speed").data.len(), 201 * 60);
        assert_eq!(ch("Throttle Pos").data[600], 50.0);
        assert_eq!(ch("Gear").data[60 * 10], 3.0);
        assert_eq!(ch("Gear").data[60 * 90], 4.0);
        assert!((ch("Lap Time").data[60 * 150] - 50.0).abs() < 0.02);
        assert_eq!(log.meta.vehicle, "Ferrari 296 GT3");
        assert_eq!(log.meta.venue, "Kyalami GP");
        // 50 m/s on a 100 m circle = 25 m/s² ≈ 2.55 G, steady speed = no long G.
        let lat = ch("G Force Lat").data[60 * 50];
        assert!((lat + 2.55).abs() < 0.1, "a right-hander is negative lateral G: {lat}");
        assert!(ch("G Force Long").data[60 * 50].abs() < 0.05);
        // And it reads back.
        let back = parse(&write(&log)).unwrap();
        assert_eq!(back.channels.len(), log.channels.len());
        assert_eq!(back.channels[0].data, log.channels[0].data);
    }

    fn info(beacons: Vec<f64>, duration_s: f64, end_ms: i64) -> LogInfo {
        LogInfo { path: PathBuf::new(), file: String::new(), car: "Mazda MX-5 ND Cup".into(), track: "Laguna SecaGP".into(), end_ms, duration_s, beacons, channels: vec![] }
    }
    fn lref(id: i64, lap_ms: i32, recorded_at: i64) -> LapRef {
        LapRef { id, car: "Mazda MX-5 ND Cup".into(), track: "Laguna Seca".into(), layout: "GP".into(), lap_ms, recorded_at }
    }

    #[test]
    fn matches_the_real_mx5_session() {
        // Laps 64–70 of the live DB and the EVO log of 30 Nov 2026 (file written 20:20:40.043 EST).
        let laps = vec![
            lref(64, 22522, 1796087376608),
            lref(65, 119685, 1796087495276),
            lref(66, 107706, 1796087602985),
            lref(67, 107025, 1796087710008),
            lref(68, 105237, 1796087815248),
            lref(69, 112395, 1796087927644),
            lref(70, 104721, 1796088032365),
            LapRef { car: "BMW M4 GT3 Evo".into(), ..lref(71, 107706, 1796087602985) },
        ];
        let log = info(vec![107.706, 214.734, 319.959, 432.357], 537.08, 1796088040043);
        let m = match_laps(&log, &laps);
        let ids: Vec<i64> = m.iter().map(|m| m.lap_id).collect();
        assert_eq!(ids, vec![66, 67, 68, 69, 70]);
        assert!(m[0].start_s.abs() < 0.05 && (m[0].end_s - 107.706).abs() < 0.05);
        assert!((m[4].end_s - 537.08).abs() < 0.05);
    }

    #[test]
    fn no_match_without_an_anchor_lap() {
        let log = info(vec![], 300.0, 2_000_000);
        assert!(match_laps(&log, &[lref(1, 100_000, 1_900_000)]).is_empty());
        let log = info(vec![], 100.0, 2_000_000);
        assert_eq!(match_laps(&log, &[lref(1, 100_000, 1_995_000)]).len(), 1);
    }

    /// Every log EVO has written on this PC, read in full, written
    /// back and read again. Skipped where there are none.
    #[test]
    fn reads_and_rewrites_every_real_evo_log() {
        let logs = list_logs(&evo_dir());
        for l in &logs {
            let bytes = std::fs::read(&l.path).unwrap();
            let log = parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", l.file));
            assert!(log.channels.len() >= 40, "{}: {} channels", l.file, log.channels.len());
            for c in &log.channels {
                assert!(!c.data.is_empty() && c.data.iter().all(|v| v.is_finite()), "{}: {}", l.file, c.name);
            }
            assert_eq!(parse(&write(&log)).unwrap(), log, "{}", l.file);
            let names: Vec<String> = log.channels.iter().map(|c| format!("{} [{}] {} Hz", c.name, c.unit, c.freq)).collect();
            eprintln!("{} — {} — {:.0} s, {} beacons, {} channels: {}", l.file, log.meta.vehicle, l.duration_s, l.beacons.len(), names.len(), names.join(", "));
        }
        eprintln!("{} EVO logs read", logs.len());
    }

    /// EVO writes a file with every channel empty when a session ends before a
    /// sample: it reads, but `list_logs` leaves it out.
    #[test]
    fn empty_session_log_reads_but_is_not_listed() {
        let ch = |name: &str| Channel { name: name.into(), short: String::new(), unit: String::new(), freq: 100, data: vec![] };
        let log = Log { meta: Meta { vehicle: "Abarth 695 Biposto".into(), ..Meta::default() }, channels: vec![ch("LAP_BEACON"), ch("G_LAT"), ch("ROTY")] };
        let bytes = write(&log);
        assert_eq!(parse(&bytes).unwrap(), log);
        let dir = std::env::temp_dir().join(format!("laptrace-motec-empty-{}", std::process::id()));
        let sub = dir.join("Abarth 695 Biposto").join("SuzukaEast");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("empty.ld"), &bytes).unwrap();
        let listed = list_logs(&dir).len();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(listed, 0);
    }

    #[test]
    fn speed_lag_finds_the_shift() {
        // Log speed is a ramp delayed by 0.3 s against the lap's.
        let hz = 60u16;
        let log: Vec<f32> = (0..6000).map(|i| ((i as f32 / 60.0 - 0.3).max(0.0) * 2.0) / 3.6).collect();
        let t: Vec<f32> = (0..3000).map(|i| i as f32 * 17.0).collect();
        let v: Vec<f32> = t.iter().map(|t| t / 1000.0 * 2.0).collect();
        let lag = speed_lag(&log, hz, &Match { lap_id: 1, start_s: 0.0, end_s: 51.0 }, &t, &v);
        assert!((lag - 0.3).abs() < 0.02, "lag {lag}");
    }

    #[test]
    fn channel_at_lap_samples() {
        let head = Head { name: "SUS".into(), short: String::new(), unit: "mm".into(), freq: 10, n: 50, data_ptr: 0, dtype_a: 7, dtype: 4, shift: 0, mul: 1, scale: 1, dec: 0 };
        let data: Vec<f32> = (0..50).map(|i| i as f32).collect(); // value = 10 × seconds
        let m = Match { lap_id: 1, start_s: 1.0, end_s: 4.0 };
        let v = at_samples(&head, &data, &m, &[0.0, 1500.0, 3000.0]);
        assert_eq!(v, vec![Some(10.0), Some(25.0), Some(40.0)]);
    }
}
