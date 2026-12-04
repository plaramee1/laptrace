//! The telemetry strip burned into clips (#305, step 3), and the reel's
//! title cards (step 4).
//!
//! Everything here is drawn by hand into RGBA frames — a 5×7 dot font,
//! rectangles, bars — so it needs no font file and looks the same on Linux
//! and Windows. clipreel.rs pipes the frames into ffmpeg as a second input
//! and overlays them on the recording.
//!
//! The strip shows, at each instant of the clip: speed, gear, throttle and
//! brake bars, a steering bar, the lap number and sector, and the delta to
//! the PB the lap was chasing (the fastest counting lap of the combo driven
//! before it; else the fastest other one). Times are unix ms: the clip's
//! video time is mapped back through the recording's start and sync nudge.

use crate::recorder;
use crate::store::PlayerLap;

// ------------------------------------------------------------------ canvas

pub type Rgba = [u8; 4];

pub const CLEAR: Rgba = [0, 0, 0, 0];
pub const PANEL: Rgba = [12, 14, 18, 190];
pub const WHITE: Rgba = [240, 242, 245, 255];
pub const DIM: Rgba = [150, 156, 166, 255];
pub const TRACK: Rgba = [60, 64, 72, 220];
pub const GREEN: Rgba = [64, 200, 110, 255];
pub const RED: Rgba = [235, 72, 72, 255];
pub const AMBER: Rgba = [245, 180, 60, 255];
pub const BLUE: Rgba = [90, 160, 255, 255];
pub const PURPLE: Rgba = [190, 110, 255, 255];

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Canvas { w, h, px: vec![0; w * h * 4] }
    }

    pub fn clear(&mut self, c: Rgba) {
        for p in self.px.chunks_exact_mut(4) {
            p.copy_from_slice(&c);
        }
    }

    #[cfg(test)]
    pub fn get(&self, x: usize, y: usize) -> Rgba {
        let i = (y * self.w + x) * 4;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    /// Fill a rectangle (clipped to the canvas); pixels are replaced, not blended.
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgba) {
        let (x0, y0) = (x.max(0) as usize, y.max(0) as usize);
        let x1 = ((x + w).max(0) as usize).min(self.w);
        let y1 = ((y + h).max(0) as usize).min(self.h);
        for yy in y0..y1 {
            for xx in x0..x1 {
                let i = (yy * self.w + xx) * 4;
                self.px[i..i + 4].copy_from_slice(&c);
            }
        }
    }

    /// Text in the dot font, `scale` pixels per dot; returns the width drawn.
    pub fn text(&mut self, x: i32, y: i32, s: &str, scale: i32, c: Rgba) -> i32 {
        let mut cx = x;
        for ch in s.chars() {
            if let Some(g) = glyph(ch) {
                for (row, bits) in g.iter().enumerate() {
                    for col in 0..5 {
                        if bits & (0b10000 >> col) != 0 {
                            self.rect(cx + col * scale, y + row as i32 * scale, scale, scale, c);
                        }
                    }
                }
            }
            cx += ADVANCE * scale;
        }
        cx - x
    }

    /// Text centred on `cx`.
    pub fn text_c(&mut self, cx: i32, y: i32, s: &str, scale: i32, c: Rgba) {
        self.text(cx - text_w(s, scale) / 2, y, s, scale, c);
    }

    /// Text ending at `rx`.
    pub fn text_r(&mut self, rx: i32, y: i32, s: &str, scale: i32, c: Rgba) {
        self.text(rx - text_w(s, scale), y, s, scale, c);
    }
}

/// Dots a character takes, with the gap after it.
const ADVANCE: i32 = 6;

/// Width of `s` at `scale`, without the trailing gap.
pub fn text_w(s: &str, scale: i32) -> i32 {
    let n = s.chars().count() as i32;
    if n == 0 { 0 } else { (n * ADVANCE - 1) * scale }
}

/// The 5×7 font: seven rows of five bits, top row first. Letters are upper
/// case only (lower case is drawn upper case); accents are dropped.
fn glyph(c: char) -> Option<[u8; 7]> {
    let c = fold(c);
    Some(match c {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '.' => [0, 0, 0, 0, 0, 0x0C, 0x0C],
        ',' => [0, 0, 0, 0, 0x0C, 0x04, 0x08],
        ':' => [0, 0x0C, 0x0C, 0, 0x0C, 0x0C, 0],
        '-' => [0, 0, 0, 0x1F, 0, 0, 0],
        '+' => [0, 0x04, 0x04, 0x1F, 0x04, 0x04, 0],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '\'' => [0x04, 0x04, 0x08, 0, 0, 0, 0],
        '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
        '>' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0, 0x04],
        '·' => [0, 0, 0, 0x0C, 0x0C, 0, 0],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        _ => return None,
    })
}

/// Upper case, accents dropped, dashes and arrows to their plain forms.
fn fold(c: char) -> char {
    let c = match c {
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' | 'À' | 'Á' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'A',
        'ç' | 'Ç' => 'C',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'E',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'I',
        'ñ' | 'Ñ' => 'N',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Ö' | 'Õ' | 'Ø' => 'O',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'U',
        'ý' | 'ÿ' | 'Ý' => 'Y',
        '—' | '–' | '−' => '-',
        '→' => '>',
        '_' => ' ',
        c => c,
    };
    c.to_ascii_uppercase()
}

// ------------------------------------------------------------------ telemetry at an instant

/// One lap's samples, ready to be read at any time.
pub struct LapTrack {
    pub lap_number: i32,
    /// Unix ms of lap time 0 and of the line.
    pub start_ms: i64,
    pub end_ms: i64,
    pub sector_ms: Vec<i32>,
    /// A full timed lap: the delta means something.
    pub timed: bool,
    pub cols: Vec<Vec<f32>>,
    /// The lap it is measured against: its t_ms and pos columns.
    pub reference: Option<(Vec<f32>, Vec<f32>)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Instant {
    pub lap_number: i32,
    /// 1-based; 0 when the lap has no sectors.
    pub sector: usize,
    pub speed_kmh: f32,
    pub gas: f32,
    pub brake: f32,
    /// -1 full left … 1 full right.
    pub steer: f32,
    pub gear: i32,
    /// Seconds against the reference: negative = ahead.
    pub delta_s: Option<f32>,
    /// Lap time so far, ms.
    pub lap_ms: i64,
}

const T: usize = 0;
const POS: usize = 1;
const SPEED: usize = 2;
const GAS: usize = 3;
const BRAKE: usize = 4;
const STEER: usize = 5;
const GEAR: usize = 6;

/// Index `i` with `xs[i] <= x < xs[i+1]` in an ascending column, and how far between.
fn bracket(xs: &[f32], x: f32) -> Option<(usize, f32)> {
    if xs.is_empty() || x < xs[0] {
        return None;
    }
    let i = xs.partition_point(|&v| v <= x).saturating_sub(1);
    if i + 1 >= xs.len() {
        return Some((xs.len() - 1, 0.0));
    }
    let span = xs[i + 1] - xs[i];
    Some((i, if span > 0.0 { ((x - xs[i]) / span).clamp(0.0, 1.0) } else { 0.0 }))
}

fn lerp(col: &[f32], i: usize, f: f32) -> f32 {
    let a = col[i];
    col.get(i + 1).map_or(a, |&b| a + (b - a) * f)
}

/// Time into the reference lap (ms) when it was at lap fraction `pos`.
pub fn ref_time_at(t: &[f32], pos: &[f32], p: f32) -> Option<f32> {
    let (i, f) = bracket(pos, p)?;
    Some(lerp(t, i, f))
}

/// 1-based sector at `lap_ms` from the sector times (the last for anything after).
pub fn sector_at(sector_ms: &[i32], lap_ms: i64) -> usize {
    if sector_ms.is_empty() {
        return 0;
    }
    let mut acc = 0i64;
    for (i, &s) in sector_ms.iter().enumerate() {
        acc += s.max(0) as i64;
        if lap_ms < acc {
            return i + 1;
        }
    }
    sector_ms.len()
}

impl LapTrack {
    pub fn at(&self, unix_ms: i64) -> Option<Instant> {
        if unix_ms < self.start_ms || unix_ms > self.end_ms || self.cols.len() <= GEAR {
            return None;
        }
        let lap_ms = unix_ms - self.start_ms;
        let (i, f) = bracket(&self.cols[T], lap_ms as f32)?;
        let pos = lerp(&self.cols[POS], i, f);
        let delta_s = match (&self.reference, self.timed) {
            // Not right at the line: there both laps' pos wrap and the delta jumps.
            (Some((rt, rp)), true) if (0.01..0.995).contains(&pos) => ref_time_at(rt, rp, pos).map(|r| (lap_ms as f32 - r) / 1000.0),
            _ => None,
        };
        Some(Instant {
            lap_number: self.lap_number,
            sector: sector_at(&self.sector_ms, lap_ms),
            speed_kmh: lerp(&self.cols[SPEED], i, f).max(0.0),
            gas: lerp(&self.cols[GAS], i, f).clamp(0.0, 1.0),
            brake: lerp(&self.cols[BRAKE], i, f).clamp(0.0, 1.0),
            steer: lerp(&self.cols[STEER], i, f).clamp(-1.0, 1.0),
            gear: self.cols[GEAR][i].round() as i32,
            delta_s,
            lap_ms,
        })
    }
}

/// The lap each lap is chasing: the fastest counting lap of its combo driven
/// before it, else the fastest other counting lap of the combo.
pub fn reference_for<'a>(lap: &PlayerLap, all: &'a [PlayerLap]) -> Option<&'a PlayerLap> {
    let same = |o: &&PlayerLap| o.id != lap.id && o.counts() && o.combo() == lap.combo();
    let before = all.iter().filter(same).filter(|o| (o.recorded_at, o.id) < (lap.recorded_at, lap.id)).min_by_key(|o| o.lap_ms);
    before.or_else(|| all.iter().filter(same).min_by_key(|o| o.lap_ms))
}

/// The player's laps that overlap `[from_ms, to_ms]`, with their samples and
/// references loaded.
pub fn tracks_between(conn: &rusqlite::Connection, all: &[PlayerLap], from_ms: i64, to_ms: i64) -> rusqlite::Result<Vec<LapTrack>> {
    let cols_of = |id: i64| -> rusqlite::Result<Vec<Vec<f32>>> {
        let blob: Vec<u8> = conn.query_row("SELECT samples FROM laps WHERE id = ?1", [id], |r| r.get(0))?;
        Ok(recorder::decode_columns(&blob))
    };
    let mut out = Vec::new();
    for l in all {
        let start = l.recorded_at - l.lap_ms as i64;
        if l.recorded_at < from_ms || start > to_ms {
            continue;
        }
        let reference = match reference_for(l, all) {
            Some(r) => {
                let c = cols_of(r.id)?;
                (c.len() > POS).then(|| (c[T].clone(), c[POS].clone()))
            }
            None => None,
        };
        out.push(LapTrack { lap_number: l.lap_number, start_ms: start, end_ms: l.recorded_at, sector_ms: l.sector_ms.clone(), timed: l.kind == "timed", cols: cols_of(l.id)?, reference });
    }
    out.sort_by_key(|t| t.start_ms);
    Ok(out)
}

/// Telemetry at `unix_ms` from whichever lap holds it.
pub fn instant_at(tracks: &[LapTrack], unix_ms: i64) -> Option<Instant> {
    tracks.iter().rev().find_map(|t| t.at(unix_ms))
}

// ------------------------------------------------------------------ the strip

/// Landscape (16:9, 1920 wide) or portrait (9:16, 1080 wide).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Wide,
    Tall,
}

impl Shape {
    /// The whole output frame.
    pub fn frame(self) -> (usize, usize) {
        match self {
            Shape::Wide => (1920, 1080),
            Shape::Tall => (1080, 1920),
        }
    }
    /// The overlay layer: as wide as the frame, drawn at the bottom of it.
    pub fn layer(self) -> (usize, usize) {
        match self {
            Shape::Wide => (1920, 240),
            // Tall: the strip sits above the bottom bar of phone apps.
            Shape::Tall => (1080, 620),
        }
    }
}

pub fn fmt_delta(d: f32) -> String {
    let d = (d * 100.0).round() / 100.0;
    if d.abs() < 0.005 { "0.00".into() } else { format!("{d:+.2}") }
}

/// Green ahead, red behind, white level.
pub fn delta_colour(d: f32) -> Rgba {
    if d.abs() < 0.005 { WHITE } else if d < 0.0 { GREEN } else { RED }
}

pub fn fmt_gear(g: i32) -> String {
    match g {
        g if g < 0 => "R".into(),
        0 => "N".into(),
        g => g.to_string(),
    }
}

/// A caption shown top-left of the layer (the moment's title in a reel).
fn caption(c: &mut Canvas, text: &str, scale: i32) {
    if text.is_empty() {
        return;
    }
    let w = text_w(text, scale) + 6 * scale;
    c.rect(24, 0, w, 11 * scale, PANEL);
    c.rect(24, 0, scale.max(3), 11 * scale, AMBER);
    c.text(24 + 4 * scale, 2 * scale, text, scale, WHITE);
}

/// Horizontal bar: `frac` of it filled.
fn hbar(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, frac: f32, col: Rgba) {
    c.rect(x, y, w, h, TRACK);
    c.rect(x, y, (w as f32 * frac.clamp(0.0, 1.0)).round() as i32, h, col);
}

/// Steering: a track with a marker, centre ticked.
fn steer_bar(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, steer: f32) {
    c.rect(x, y, w, h, TRACK);
    let mid = x + w / 2;
    c.rect(mid - 1, y - 4, 3, h + 8, DIM);
    let px = mid + (steer.clamp(-1.0, 1.0) * (w / 2) as f32).round() as i32;
    let (a, b) = (mid.min(px), mid.max(px));
    c.rect(a, y, (b - a).max(1), h, BLUE);
    c.rect(px - 4, y - 6, 8, h + 12, WHITE);
}

/// Draw the overlay layer for one frame: `inst` None = no telemetry there
/// (between laps, in the pits); the caption is drawn either way.
pub fn draw_strip(c: &mut Canvas, shape: Shape, inst: Option<&Instant>, caption_text: &str, telemetry: bool) {
    c.clear(CLEAR);
    let (w, h) = (c.w as i32, c.h as i32);
    match shape {
        Shape::Wide => {
            caption(c, caption_text, 4);
            if !telemetry {
                return;
            }
            let (y0, sh) = (h - 150, 126);
            let x0 = 24;
            let sw = w - 48;
            c.rect(x0, y0, sw, sh, PANEL);
            let Some(i) = inst else {
                c.text(x0 + 32, y0 + 48, "--", 6, DIM);
                return;
            };
            // Lap / sector.
            c.text(x0 + 28, y0 + 22, "LAP", 3, DIM);
            c.text(x0 + 28, y0 + 52, &i.lap_number.to_string(), 7, WHITE);
            if i.sector > 0 {
                c.text(x0 + 170, y0 + 22, "SECTOR", 3, DIM);
                c.text(x0 + 170, y0 + 52, &i.sector.to_string(), 7, WHITE);
            }
            // Speed and gear.
            let sx = x0 + 420;
            c.text_r(sx + 210, y0 + 30, &format!("{:.0}", i.speed_kmh), 10, WHITE);
            c.text(sx + 222, y0 + 72, "KM/H", 3, DIM);
            c.rect(sx + 330, y0 + 18, 96, 90, TRACK);
            c.text_c(sx + 378, y0 + 28, &fmt_gear(i.gear), 10, AMBER);
            // Throttle and brake.
            let bx = sx + 470;
            let bw = 420;
            c.text(bx, y0 + 22, "THROTTLE", 2, DIM);
            hbar(c, bx, y0 + 40, bw, 22, i.gas, GREEN);
            c.text(bx, y0 + 72, "BRAKE", 2, DIM);
            hbar(c, bx, y0 + 90, bw, 22, i.brake, RED);
            // Steering.
            let stx = bx + bw + 40;
            c.text(stx, y0 + 22, "STEER", 2, DIM);
            steer_bar(c, stx, y0 + 64, 240, 18, i.steer);
            // Delta.
            let dx = x0 + sw - 28;
            c.text_r(dx, y0 + 22, "DELTA TO PB", 2, DIM);
            match i.delta_s {
                Some(d) => c.text_r(dx, y0 + 52, &fmt_delta(d), 7, delta_colour(d)),
                None => c.text_r(dx, y0 + 52, "--", 7, DIM),
            }
        }
        Shape::Tall => {
            caption(c, caption_text, 5);
            if !telemetry {
                return;
            }
            let (x0, sw) = (24, w - 48);
            let (y0, sh) = (h - 320, 296);
            c.rect(x0, y0, sw, sh, PANEL);
            let Some(i) = inst else {
                c.text(x0 + 32, y0 + 110, "--", 8, DIM);
                return;
            };
            // Row 1: lap/sector, speed, gear, delta.
            c.text(x0 + 28, y0 + 24, &format!("LAP {}", i.lap_number), 4, DIM);
            if i.sector > 0 {
                c.text(x0 + 28, y0 + 62, &format!("S{}", i.sector), 4, DIM);
            }
            c.text_r(x0 + 520, y0 + 24, &format!("{:.0}", i.speed_kmh), 11, WHITE);
            c.text(x0 + 532, y0 + 70, "KM/H", 3, DIM);
            c.rect(x0 + 640, y0 + 18, 100, 92, TRACK);
            c.text_c(x0 + 690, y0 + 28, &fmt_gear(i.gear), 10, AMBER);
            let dx = x0 + sw - 28;
            c.text_r(dx, y0 + 24, "DELTA", 3, DIM);
            match i.delta_s {
                Some(d) => c.text_r(dx, y0 + 56, &fmt_delta(d), 7, delta_colour(d)),
                None => c.text_r(dx, y0 + 56, "--", 7, DIM),
            }
            // Row 2: bars.
            let bx = x0 + 28;
            let bw = sw - 56;
            hbar(c, bx, y0 + 140, bw, 26, i.gas, GREEN);
            hbar(c, bx, y0 + 184, bw, 26, i.brake, RED);
            steer_bar(c, bx + bw / 4, y0 + 240, bw / 2, 20, i.steer);
        }
    }
}

// ------------------------------------------------------------------ title card

pub struct Card<'a> {
    pub kicker: &'a str,
    pub title: &'a str,
    pub lines: &'a [String],
}

/// A full frame: dark, the title large, a few lines under it.
pub fn draw_card(c: &mut Canvas, card: &Card) {
    c.clear([10, 12, 16, 255]);
    let (w, h) = (c.w as i32, c.h as i32);
    let big = if w > h { 12 } else { 10 };
    // Shrink the title until it fits.
    let mut s = big;
    while s > 4 && text_w(card.title, s) > w - 120 {
        s -= 1;
    }
    let cy = h / 2 - 7 * s;
    c.rect(w / 2 - 80, cy - 96, 160, 6, AMBER);
    c.text_c(w / 2, cy - 64, card.kicker, 4, DIM);
    c.text_c(w / 2, cy, card.title, s, WHITE);
    let mut y = cy + 7 * s + 50;
    for l in card.lines {
        let mut ls = 5;
        while ls > 2 && text_w(l, ls) > w - 120 {
            ls -= 1;
        }
        c.text_c(w / 2, y, l, ls, DIM);
        y += 7 * ls + 26;
    }
    c.text_c(w / 2, h - 80, "LAPTRACE", 3, PURPLE);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap(id: i64, lap_ms: i32, at: i64, kind: &str, valid: bool) -> PlayerLap {
        PlayerLap {
            id,
            game: "ac".into(),
            track: "monza".into(),
            layout: String::new(),
            car: "gt3".into(),
            lap_number: id as i32,
            lap_ms,
            sector_ms: vec![],
            valid,
            kind: kind.into(),
            invalid_reason: None,
            track_length_m: 5000.0,
            recorded_at: at,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    /// A lap of `ms` at constant speed: pos linear in time.
    fn cols(ms: f32) -> Vec<Vec<f32>> {
        let n = 101;
        let mut c = vec![Vec::new(); 12];
        for k in 0..n {
            let f = k as f32 / (n - 1) as f32;
            c[T].push(f * ms);
            c[POS].push(f);
            c[SPEED].push(100.0 + 100.0 * f);
            c[GAS].push(f);
            c[BRAKE].push(1.0 - f);
            c[STEER].push(-1.0 + 2.0 * f);
            c[GEAR].push(if f < 0.5 { 3.0 } else { 4.0 });
            for x in &mut c[7..] {
                x.push(0.0);
            }
        }
        c
    }

    #[test]
    fn reads_the_lap_between_samples_with_a_delta() {
        let t = LapTrack {
            lap_number: 7,
            start_ms: 1_000_000,
            end_ms: 1_100_000,
            sector_ms: vec![30_000, 40_000, 30_000],
            timed: true,
            cols: cols(100_000.0),
            reference: Some((cols(98_000.0)[T].clone(), cols(98_000.0)[POS].clone())),
        };
        let i = t.at(1_050_000).unwrap();
        assert_eq!(i.lap_number, 7);
        assert_eq!(i.sector, 2);
        assert!((i.speed_kmh - 150.0).abs() < 0.01, "{}", i.speed_kmh);
        assert!((i.gas - 0.5).abs() < 0.01 && (i.brake - 0.5).abs() < 0.01);
        assert!(i.steer.abs() < 0.01);
        // Half way round, 2 % slower than the reference: +1.0 s.
        assert!((i.delta_s.unwrap() - 1.0).abs() < 0.01, "{:?}", i.delta_s);
        assert_eq!(t.at(999_999), None, "before the lap");
        assert_eq!(t.at(1_100_001), None, "after the line");
        assert_eq!(t.at(1_000_000).unwrap().delta_s, None, "no delta at the line");
        let untimed = LapTrack { timed: false, ..t };
        assert_eq!(untimed.at(1_050_000).unwrap().delta_s, None, "an out-lap has no delta");
    }

    #[test]
    fn sectors_from_times() {
        assert_eq!(sector_at(&[30_000, 40_000, 30_000], 0), 1);
        assert_eq!(sector_at(&[30_000, 40_000, 30_000], 30_000), 2);
        assert_eq!(sector_at(&[30_000, 40_000, 30_000], 99_999), 3);
        assert_eq!(sector_at(&[30_000, 40_000, 30_000], 200_000), 3);
        assert_eq!(sector_at(&[], 5), 0);
    }

    #[test]
    fn chases_the_pb_of_the_time() {
        let all = vec![
            lap(1, 90_000, 100, "timed", true),
            lap(2, 88_000, 200, "timed", true),
            lap(3, 87_000, 300, "timed", false), // invalid: never a reference
            lap(4, 87_500, 400, "timed", true),
            lap(5, 86_000, 500, "timed", true),
        ];
        assert_eq!(reference_for(&all[3], &all).map(|l| l.id), Some(2), "best before it");
        assert_eq!(reference_for(&all[4], &all).map(|l| l.id), Some(4));
        assert_eq!(reference_for(&all[0], &all).map(|l| l.id), Some(5), "first lap: the best other one");
        let mut other = lap(9, 80_000, 50, "timed", true);
        other.car = "f1".into();
        assert_eq!(reference_for(&other, &all).map(|l| l.id), None, "only the same combo");
    }

    #[test]
    fn deltas_and_gears_print_plainly() {
        assert_eq!(fmt_delta(-0.234), "-0.23");
        assert_eq!(fmt_delta(1.0), "+1.00");
        assert_eq!(fmt_delta(0.001), "0.00");
        assert_eq!(delta_colour(-0.2), GREEN);
        assert_eq!(delta_colour(0.2), RED);
        assert_eq!(delta_colour(0.001), WHITE);
        assert_eq!(fmt_gear(-1), "R");
        assert_eq!(fmt_gear(0), "N");
        assert_eq!(fmt_gear(5), "5");
    }

    #[test]
    fn text_draws_dots_and_folds_case_and_accents() {
        assert_eq!(text_w("AB", 2), 22);
        assert_eq!(text_w("", 3), 0);
        assert_eq!(glyph('a'), glyph('A'));
        assert_eq!(glyph('é'), glyph('E'));
        assert_eq!(glyph('—'), glyph('-'));
        assert!(glyph('~').is_none());
        let mut c = Canvas::new(20, 10);
        c.text(0, 0, "1", 1, WHITE);
        // '1' top row 0x04: only the middle dot.
        assert_eq!(c.get(2, 0), WHITE);
        assert_eq!(c.get(0, 0), CLEAR);
        c.rect(-5, -5, 100, 100, RED);
        assert_eq!(c.get(19, 9), RED, "clipped, not panicking");
    }

    #[test]
    fn strip_is_transparent_above_the_panel_and_drawn_in_it() {
        for shape in [Shape::Wide, Shape::Tall] {
            let (w, h) = shape.layer();
            let mut c = Canvas::new(w, h);
            let i = Instant { lap_number: 3, sector: 2, speed_kmh: 212.0, gas: 1.0, brake: 0.0, steer: 0.2, gear: 5, delta_s: Some(-0.31), lap_ms: 40_000 };
            draw_strip(&mut c, shape, Some(&i), "", true);
            assert_eq!(c.get(w / 2, 2), CLEAR, "{shape:?}: top is see-through");
            assert_ne!(c.get(30, h - 30), CLEAR, "{shape:?}: the panel is drawn");
            assert!(c.px.chunks_exact(4).any(|p| p == GREEN), "{shape:?}: throttle bar / delta in green");
            draw_strip(&mut c, shape, Some(&i), "", false);
            assert!(c.px.chunks_exact(4).all(|p| p == CLEAR), "{shape:?}: telemetry off, no caption: nothing");
            draw_strip(&mut c, shape, None, "OVERTAKE FOR P3", false);
            assert_eq!(c.get(26, 2), AMBER, "{shape:?}: the caption alone");
        }
    }

    #[test]
    fn card_fits_a_long_title() {
        let mut c = Canvas::new(1080, 1920);
        let lines = vec!["FERRARI 296 GT3".to_string(), "BEST 1:47.234".to_string()];
        draw_card(&mut c, &Card { kicker: "SESSION REEL", title: "NURBURGRING NORDSCHLEIFE ENDURANCE", lines: &lines });
        assert_eq!(c.get(0, 0), [10, 12, 16, 255]);
        assert!(c.px.chunks_exact(4).any(|p| p == WHITE));
    }
}
