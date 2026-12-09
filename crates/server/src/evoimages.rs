//! AC EVO's own pictures (#128 follow-up): the menu's track photos, a
//! thumbnail per car livery and the weather pictures, decoded from the
//! engine's `.texture` + `.texturemips` files inside `content.kspkg` and kept
//! as JPEGs in the content cache. Display only; nothing here is written back
//! to the game, and no extracted picture is ever committed to the repo.
//!
//! The format (build 25170311, see docs/evo-launcher.md "Game images"):
//! `<name>.texture` is a small protobuf header, `<name>.texturemips` the
//! pixels: BC7 blocks in 64 KiB tiles of 256 x 256 pixels (64 x 64 blocks,
//! row-major inside a tile, tiles row-major across the mip), every mip
//! starting on a new tile, largest mip first.

use crate::evocontent::{map_slug, Package};
use crate::evolaunch::pb;
use std::collections::BTreeMap;

const TILE_BYTES: usize = 0x10000;
#[cfg(test)]
const BLOCK: usize = 16;
/// `.texture` field 4 for BC7: 34 for nearly every picture, 33 for one (Fuji
/// GP; probably the sRGB variant, it decodes the same).
pub const FORMAT_BC7: u64 = 34;
pub const FORMAT_BC7_B: u64 = 33;
/// Field 4 for plain 8-bit RGBA, untiled (12 car thumbnails, 512 x 512, no field 12).
pub const FORMAT_RGBA8: u64 = 3;
/// The free roam world map's tiles (build 27201243): 13 = BC1 (terrain,
/// `background_*`, 8 bytes a block), 17 = BC3 (roads, `roads_*`, with alpha).
pub const FORMAT_BC1: u64 = 13;
pub const FORMAT_BC3: u64 = 17;

pub const TRACK_W: usize = 960;
pub const CAR_W: usize = 640;
pub const LIVERY_W: usize = 320;
pub const WEATHER_W: usize = 400;

/// Weather picture file per `GameModeSelectionWeatherType` (evolaunch::WEATHER); Damp has none.
pub const WEATHER_FILES: [Option<&str>; 9] =
    [Some("clear"), Some("scattered_clouds"), Some("broken_clouds"), Some("overcast"), Some("drizzle"), Some("rain"), Some("heavy_rain"), Some("custom"), None];

/// The `.texture` header. Fields as seen in build 25170311:
/// 1 width, 2 height, 3 mip count, 4 format (34 = BC7), 6 (always 1),
/// 10 the source { 1 path of the artist's PNG, 2 width, 3 height, 4, 5, 6, 11 },
/// 12 the tiling { 1 tile width px, 2 tile height px, 3 (1), 4 first tile of
/// each mip (packed), 5 tiles in each mip (packed), 7 one value per tile (1024) },
/// 13 (always 1). An RGBA8 texture has only 1-4 and 6: no tiling, mips one
/// after the other.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub width: usize,
    pub height: usize,
    pub mips: usize,
    pub format: u64,
    pub source: String,
    pub tile_w: usize,
    pub tile_h: usize,
    pub first_tile: Vec<usize>,
    pub tiles: Vec<usize>,
}

fn packed(f: &[pb::Field], n: u32) -> Vec<usize> {
    let mut out = Vec::new();
    for x in f.iter().filter(|x| x.num == n) {
        match &x.val {
            pb::Val::Varint(v) => out.push(*v as usize),
            pb::Val::Len(b) => {
                let mut i = 0;
                while i < b.len() {
                    let (mut v, mut sh) = (0u64, 0);
                    while i < b.len() && sh < 64 {
                        let c = b[i];
                        i += 1;
                        v |= u64::from(c & 0x7f) << sh;
                        sh += 7;
                        if c < 0x80 {
                            break;
                        }
                    }
                    out.push(v as usize);
                }
            }
            _ => {}
        }
    }
    out
}

pub fn header(b: &[u8]) -> Option<Header> {
    let f = pb::parse(b)?;
    let u = |n| pb::uint(&f, n).map(|v| v as usize);
    let src = pb::bytes(&f, 10).and_then(pb::parse).unwrap_or_default();
    let t = match pb::bytes(&f, 12) {
        Some(b) => pb::parse(b)?,
        None => vec![],
    };
    Some(Header {
        width: u(1)?,
        height: u(2)?,
        mips: u(3).unwrap_or(1),
        format: pb::uint(&f, 4)?,
        source: pb::string(&src, 1).unwrap_or_default(),
        tile_w: pb::uint(&t, 1).unwrap_or(0) as usize,
        tile_h: pb::uint(&t, 2).unwrap_or(0) as usize,
        first_tile: packed(&t, 4),
        tiles: packed(&t, 5),
    })
}

impl Header {
    pub fn mip_size(&self, level: usize) -> (usize, usize) {
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    /// Tiles a mip covers when it is laid out as described above.
    fn grid(&self, level: usize) -> (usize, usize) {
        let (w, h) = self.mip_size(level);
        if self.tile_w < 4 || self.tile_h < 4 {
            return (0, 0);
        }
        (w.div_ceil(4).div_ceil(self.tile_w / 4), h.div_ceil(4).div_ceil(self.tile_h / 4))
    }

    /// Bytes per 4x4 block, for the block formats we decode.
    fn block(&self) -> Option<usize> {
        match self.format {
            FORMAT_BC7 | FORMAT_BC7_B | FORMAT_BC3 => Some(16),
            FORMAT_BC1 => Some(8),
            _ => None,
        }
    }
    fn rgba8(&self) -> bool {
        self.format == FORMAT_RGBA8 && self.tile_w == 0
    }

    /// Whether we can decode this mip: BC7, 64 KiB tiles, and the header's
    /// tile count for it is the one the layout gives.
    pub fn decodable(&self, level: usize) -> bool {
        if self.rgba8() {
            return level < self.mips.max(1);
        }
        let (gx, gy) = self.grid(level);
        self.block().is_some_and(|block| (self.tile_w / 4) * (self.tile_h / 4) * block == TILE_BYTES)
            && self.tile_w >= 4
            && self.tile_h >= 4
            && level < self.first_tile.len()
            && self.tiles.get(level) == Some(&(gx * gy))
    }

    /// The smallest decodable mip at least `want` wide (the largest one if none is).
    pub fn pick(&self, want: usize) -> Option<usize> {
        let ok: Vec<usize> = (0..self.mips.max(1)).filter(|l| self.decodable(*l)).collect();
        ok.iter().rev().find(|l| self.mip_size(**l).0 >= want).or(ok.first()).copied()
    }

    /// Byte range of a mip in the `.texturemips` file.
    pub fn range(&self, level: usize) -> (u64, usize) {
        if self.rgba8() {
            let px = |l| self.mip_size(l).0 * self.mip_size(l).1 * 4;
            return ((0..level).map(px).sum::<usize>() as u64, px(level));
        }
        ((self.first_tile[level] * TILE_BYTES) as u64, self.tiles[level] * TILE_BYTES)
    }
}

/// What a transparent pixel becomes: the grey of the BC7 car thumbnails' own
/// studio background, so the RGBA8 ones (transparent around the car) match.
pub const BACKDROP: [u8; 3] = [44, 44, 42];

fn over(p: [u8; 4]) -> [u8; 3] {
    let a = u16::from(p[3]);
    let mix = |c: u8, b: u8| ((u16::from(c) * a + u16::from(b) * (255 - a) + 127) / 255) as u8;
    [mix(p[0], BACKDROP[0]), mix(p[1], BACKDROP[1]), mix(p[2], BACKDROP[2])]
}

/// A decoded picture, RGB.
pub struct Rgb {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

/// A decoded picture with its alpha, RGBA.
pub struct Rgba {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

/// Decode one mip from its tiles (`tiles` = the bytes of `Header::range(level)`).
pub fn decode(h: &Header, level: usize, tiles: &[u8]) -> Option<Rgb> {
    let r = decode_rgba(h, level, tiles)?;
    let px = r.px.chunks_exact(4).flat_map(|p| over([p[0], p[1], p[2], p[3]])).collect();
    Some(Rgb { w: r.w, h: r.h, px })
}

/// [`decode`], keeping the alpha (the free roam map's roads layer is mostly transparent).
pub fn decode_rgba(h: &Header, level: usize, tiles: &[u8]) -> Option<Rgba> {
    if !h.decodable(level) || tiles.len() < h.range(level).1 {
        return None;
    }
    let (w, ht) = h.mip_size(level);
    if h.rgba8() {
        return Some(Rgba { w, h: ht, px: tiles[..w * ht * 4].to_vec() });
    }
    let block = h.block()?;
    let (bw, bh) = (w.div_ceil(4), ht.div_ceil(4));
    let (tbw, tbh) = (h.tile_w / 4, h.tile_h / 4);
    let (gx, _) = h.grid(level);
    // Untile into one row-major block array.
    let mut blocks = vec![0u8; bw * bh * block];
    for by in 0..bh {
        for tx in 0..gx {
            let x0 = tx * tbw;
            let n = tbw.min(bw - x0);
            let tile = (by / tbh) * gx + tx;
            let src = tile * TILE_BYTES + (by % tbh) * tbw * block;
            let dst = (by * bw + x0) * block;
            blocks[dst..dst + n * block].copy_from_slice(&tiles[src..src + n * block]);
        }
    }
    let (pw, ph) = (bw * 4, bh * 4);
    let mut out = vec![0u32; pw * ph];
    match h.format {
        FORMAT_BC1 => texture2ddecoder::decode_bc1(&blocks, pw, ph, &mut out).ok()?,
        FORMAT_BC3 => texture2ddecoder::decode_bc3(&blocks, pw, ph, &mut out).ok()?,
        _ => texture2ddecoder::decode_bc7(&blocks, pw, ph, &mut out).ok()?,
    }
    // texture2ddecoder packs a pixel as 0xAARRGGBB.
    let mut px = Vec::with_capacity(w * ht * 4);
    for y in 0..ht {
        for p in &out[y * pw..y * pw + w] {
            px.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]);
        }
    }
    Some(Rgba { w, h: ht, px })
}

/// Like [`load`], keeping the alpha; `level` is the mip (0 = full size).
pub fn load_rgba(pkg: &Package, base: &str, level: usize) -> Option<Rgba> {
    let h = header(&pkg.read(&format!("{base}.texture"))?)?;
    let (off, len) = h.range(level);
    decode_rgba(&h, level, &pkg.read_at(&format!("{base}.texturemips"), off, len)?)
}

/// Area-average resize to `dw` wide (height keeps the aspect). Never enlarges.
pub fn resize(src: &Rgb, dw: usize) -> Rgb {
    if dw >= src.w {
        return Rgb { w: src.w, h: src.h, px: src.px.clone() };
    }
    let dh = (src.h * dw).div_ceil(src.w).max(1);
    // weights of source index i for destination j: overlap of [j*s, (j+1)*s) with [i, i+1)
    let spans = |sn: usize, dn: usize| -> Vec<Vec<(usize, f32)>> {
        let s = sn as f32 / dn as f32;
        (0..dn)
            .map(|j| {
                let (a, b) = (j as f32 * s, ((j + 1) as f32 * s).min(sn as f32));
                (a.floor() as usize..(b.ceil() as usize).min(sn)).map(|i| (i, ((i + 1) as f32).min(b) - (i as f32).max(a))).filter(|(_, w)| *w > 0.0).collect()
            })
            .collect()
    };
    let (hx, hy) = (spans(src.w, dw), spans(src.h, dh));
    let mut tmp = vec![0f32; dw * src.h * 3];
    for y in 0..src.h {
        for (x, sp) in hx.iter().enumerate() {
            let tot: f32 = sp.iter().map(|(_, w)| w).sum();
            for c in 0..3 {
                let v: f32 = sp.iter().map(|(i, w)| f32::from(src.px[(y * src.w + i) * 3 + c]) * w).sum();
                tmp[(y * dw + x) * 3 + c] = v / tot;
            }
        }
    }
    let mut px = vec![0u8; dw * dh * 3];
    for (y, sp) in hy.iter().enumerate() {
        let tot: f32 = sp.iter().map(|(_, w)| w).sum();
        for x in 0..dw {
            for c in 0..3 {
                let v: f32 = sp.iter().map(|(i, w)| tmp[(i * dw + x) * 3 + c] * w).sum();
                px[(y * dw + x) * 3 + c] = (v / tot).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Rgb { w: dw, h: dh, px }
}

pub fn jpeg(img: &Rgb, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, quality).encode(&img.px, u16::try_from(img.w).ok()?, u16::try_from(img.h).ok()?, jpeg_encoder::ColorType::Rgb).ok()?;
    Some(out)
}

/// Read and decode `<base>.texture(mips)` from the package at a mip near `want` px wide.
/// Only the chosen mip's tiles are read.
pub fn load(pkg: &Package, base: &str, want: usize) -> Option<Rgb> {
    let h = header(&pkg.read(&format!("{base}.texture"))?)?;
    let level = h.pick(want)?;
    let (off, len) = h.range(level);
    decode(&h, level, &pkg.read_at(&format!("{base}.texturemips"), off, len)?)
}

/// `ks_bmw_m4_gt3-preset_m4gt3_mech_1-preset_m4gt3_visual_99` -> (1, 99); a
/// non-numeric preset sorts last.
pub fn preset_numbers(stem: &str) -> (u64, u64) {
    let num = |key: &str| {
        stem.find(key).map_or(u64::MAX, |i| {
            let d: String = stem[i + key.len()..].chars().take_while(char::is_ascii_digit).collect();
            d.parse().unwrap_or(u64::MAX)
        })
    };
    (num("_mech_"), num("_visual_"))
}

/// Every car's livery thumbnails in the package, as car id -> stems, default first:
/// the lowest mechanical preset, then the lowest visual preset (cars.table names no default).
pub fn car_thumbnails<'a>(paths: impl Iterator<Item = &'a str>) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in paths {
        let l = p.to_lowercase();
        let Some(rest) = l.strip_prefix("content\\cars\\") else { continue };
        let mut parts = rest.split('\\');
        let (Some(car), Some("generated"), Some("thumbnails"), Some(file), None) = (parts.next(), parts.next(), parts.next(), parts.next(), parts.next()) else { continue };
        let Some(stem) = file.strip_suffix(".texture") else { continue };
        if safe_stem(car) && safe_stem(stem) {
            out.entry(car.to_string()).or_default().push(stem.to_string());
        }
    }
    for v in out.values_mut() {
        v.sort_by_key(|s| (preset_numbers(s), s.clone()));
    }
    out
}

/// Letters, digits, `_`, `-` only.
pub fn safe_stem(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// A livery's file name in the cache: `<car>~<visual>.jpg`, or `<car>~<mech>~<visual>.jpg` past the
/// first mechanical preset (visual "x" when not numeric).
pub fn livery_file(car: &str, stem: &str) -> String {
    let (m, v) = preset_numbers(stem);
    let car = if m > 1 && m < u64::MAX { &format!("{car}~{m}") } else { car };
    if v == u64::MAX { format!("{car}~{}.jpg", stem.rsplit('-').next().unwrap_or("x")) } else { format!("{car}~{v}.jpg") }
}

pub const TRACKS_DIR: &str = "images/tracks";
pub const CARS_DIR: &str = "images/cars";
pub const LIVERIES_DIR: &str = "images/liveries";
pub const WEATHER_DIR: &str = "images/weather";

/// What `extract` did, for the log line.
#[derive(Default, Debug)]
pub struct Report {
    pub tracks: usize,
    pub cars: usize,
    pub liveries: usize,
    pub weather: usize,
    pub failed: Vec<String>,
}

/// Decode what the launcher shows and hand each JPEG to `put(rel, bytes)`:
/// one photo per layout in `layouts` (track, layout), every car livery (the
/// default also large), the weather pictures.
pub fn extract(pkg: &Package, layouts: &[(String, String)], put: &(dyn Fn(&str, &[u8]) -> Result<(), String> + Sync)) -> Result<Report, String> {
    let mut r = Report::default();
    let mut slugs: Vec<String> = layouts.iter().map(|(t, l)| map_slug(t, l)).collect();
    slugs.sort();
    slugs.dedup();
    for slug in slugs.iter().filter(|s| safe_stem(s)) {
        let base = format!("uiresources\\images\\tracks\\{slug}");
        if pkg.read(&format!("{base}.texture")).is_none() {
            continue;
        }
        match load(pkg, &base, TRACK_W).and_then(|i| jpeg(&resize(&i, TRACK_W), 82)) {
            Some(j) => {
                put(&format!("{TRACKS_DIR}/{slug}.jpg"), &j)?;
                r.tracks += 1;
            }
            None => r.failed.push(base),
        }
    }
    // Cars are most of the work (one 1 MB thumbnail per livery): spread them over the cores.
    let thumbs: Vec<(String, Vec<String>)> = car_thumbnails(pkg.entries().map(|e| e.path.as_str())).into_iter().collect();
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let th = &thumbs;
    let parts: Vec<Result<Report, String>> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..n).map(|k| sc.spawn(move || cars_part(pkg, th.iter().skip(k).step_by(n), put))).collect();
        hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("picture thread panicked".into()))).collect()
    });
    for p in parts {
        let p = p?;
        r.cars += p.cars;
        r.liveries += p.liveries;
        r.failed.extend(p.failed);
    }
    for name in WEATHER_FILES.iter().flatten() {
        let base = format!("uiresources\\images\\weather\\{name}");
        if pkg.read(&format!("{base}.texture")).is_none() {
            continue;
        }
        match load(pkg, &base, WEATHER_W).and_then(|i| jpeg(&resize(&i, WEATHER_W), 82)) {
            Some(j) => {
                put(&format!("{WEATHER_DIR}/{name}.jpg"), &j)?;
                r.weather += 1;
            }
            None => r.failed.push(base),
        }
    }
    Ok(r)
}

fn cars_part<'a>(pkg: &Package, cars: impl Iterator<Item = &'a (String, Vec<String>)>, put: &(dyn Fn(&str, &[u8]) -> Result<(), String> + Sync)) -> Result<Report, String> {
    let mut r = Report::default();
    for (car, stems) in cars {
        for (i, stem) in stems.iter().enumerate() {
            let base = format!("content\\cars\\{car}\\generated\\thumbnails\\{stem}");
            let Some(img) = load(pkg, &base, CAR_W) else {
                r.failed.push(base);
                continue;
            };
            let big = resize(&img, CAR_W);
            if i == 0 {
                if let Some(j) = jpeg(&big, 85) {
                    put(&format!("{CARS_DIR}/{car}.jpg"), &j)?;
                    r.cars += 1;
                }
            }
            if stems.len() > 1 {
                if let Some(j) = jpeg(&resize(&big, LIVERY_W), 80) {
                    put(&format!("{LIVERIES_DIR}/{}", livery_file(car, stem)), &j)?;
                    r.liveries += 1;
                }
            }
        }
    }
    Ok(r)
}

/// `kyalami-gp.jpg`, `ks_bmw_m4_gt3~2.jpg`: a file name the image route serves.
pub fn safe_jpg(n: &str) -> bool {
    n.strip_suffix(".jpg").is_some_and(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || c == b'~'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real header of `uiresources\images\tracks\kyalami-gp.texture` (build 25170311).
    const KYALAMI: &[u8] = include_bytes!("../testdata/evo/kyalami-gp.texture");

    #[test]
    fn reads_the_real_header() {
        let h = header(KYALAMI).unwrap();
        assert_eq!((h.width, h.height, h.mips, h.format), (3840, 2160, 12, FORMAT_BC7));
        assert_eq!(h.source, "X:\\uiresources\\images\\tracks\\kyalami-gp.png");
        assert_eq!((h.tile_w, h.tile_h), (256, 256));
        assert_eq!(h.first_tile[..5], [0, 135, 175, 187, 191]);
        assert_eq!(h.tiles[..5], [135, 40, 12, 4, 1]);
        assert_eq!(h.tiles.iter().sum::<usize>() * TILE_BYTES, 13_041_664, "the .texturemips size");
        assert!(h.decodable(0) && h.decodable(2));
        assert_eq!(h.pick(TRACK_W), Some(2), "960 x 540, read 12 of 199 tiles");
        assert_eq!(h.mip_size(2), (960, 540));
        assert_eq!(h.range(2), (175 * 65536, 12 * 65536));
    }

    /// A BC7 mode 6 block of one colour: 7-bit endpoints, p-bits 0, indices 0.
    fn bc7_solid(r: u8, g: u8, b: u8, a: u8) -> [u8; 16] {
        let mut bits: u128 = 1 << 6; // mode 6
        let mut at = 7;
        for v in [r, r, g, g, b, b, a, a] {
            bits |= u128::from(v >> 1) << at;
            at += 7;
        }
        bits.to_le_bytes()
    }

    #[test]
    fn decodes_a_synthetic_texture_with_the_real_header() {
        let h = header(KYALAMI).unwrap();
        let (off, len) = h.range(2);
        // fill mip 2's tiles: left half red-ish, right half blue-ish (block column < 120)
        let mut tiles = vec![0u8; len];
        let (gx, tbw) = (h.grid(2).0, 64);
        for t in 0..len / TILE_BYTES {
            for i in 0..TILE_BYTES / BLOCK {
                let bx = (t % gx) * tbw + i % tbw;
                let blk = if bx < 120 { bc7_solid(200, 50, 10, 254) } else { bc7_solid(10, 60, 220, 254) };
                tiles[i * BLOCK + t * TILE_BYTES..(i + 1) * BLOCK + t * TILE_BYTES].copy_from_slice(&blk);
            }
        }
        assert_eq!(off, 175 * 65536);
        let img = decode(&h, 2, &tiles).unwrap();
        assert_eq!((img.w, img.h, img.px.len()), (960, 540, 960 * 540 * 3));
        // mode 6 alpha tops out at 254 with p-bits 0, so a hair of the backdrop shows
        let (red, blue) = (over([200, 50, 10, 254]), over([10, 60, 220, 254]));
        assert_eq!(red, [199, 50, 10], "R, G, B in order");
        assert_eq!(img.px[..3], red);
        let right = (539 * 960 + 959) * 3;
        assert_eq!(img.px[right..right + 3], blue);
        let small = resize(&img, 480);
        assert_eq!((small.w, small.h), (480, 270));
        assert_eq!(small.px[..3], red);
        let j = jpeg(&small, 85).unwrap();
        assert_eq!(j[..2], [0xff, 0xd8], "a JPEG");
        assert!(decode(&h, 2, &tiles[..len - 1]).is_none(), "short data");
    }

    #[test]
    fn refuses_other_formats() {
        let mut f = pb::parse(KYALAMI).unwrap();
        pb::set(&mut f, 4, pb::Val::Varint(10));
        let h = header(&pb::encode(&f)).unwrap();
        assert!(!h.decodable(0) && h.pick(TRACK_W).is_none());
    }

    #[test]
    fn plain_rgba8_thumbnails() {
        // the whole header of a 512 x 512 RGBA8 car thumbnail (ks_porsche_992_gt3_cup)
        let h = header(&[0x08, 0x80, 0x04, 0x10, 0x80, 0x04, 0x18, 0x01, 0x20, 0x03, 0x30, 0x01]).unwrap();
        assert_eq!((h.width, h.height, h.mips, h.format, h.tile_w), (512, 512, 1, FORMAT_RGBA8, 0));
        assert_eq!(h.pick(CAR_W), Some(0));
        assert_eq!(h.range(0), (0, 1 << 20), "the .texturemips size");
        let mut px = vec![0u8; 1 << 20];
        px[..4].copy_from_slice(&[1, 2, 3, 255]);
        let img = decode(&h, 0, &px).unwrap();
        assert_eq!((img.w, img.h, &img.px[..3]), (512, 512, &[1u8, 2, 3][..]));
        assert_eq!(img.px[3..6], BACKDROP, "transparent -> the thumbnails' grey");
    }

    #[test]
    fn livery_order_and_names() {
        let p = [
            "content\\cars\\ks_bmw_m4_gt3\\generated\\thumbnails\\ks_bmw_m4_gt3-preset_m4gt3_mech_1-preset_m4gt3_visual_99.texture",
            "content\\cars\\ks_bmw_m4_gt3\\generated\\thumbnails\\ks_bmw_m4_gt3-preset_m4gt3_mech_1-preset_m4gt3_visual_99.texturemips",
            "content\\cars\\ks_bmw_m4_gt3\\generated\\thumbnails\\ks_bmw_m4_gt3-preset_m4gt3_mech_1-preset_m4gt3_visual_10.texture",
            "content\\cars\\ks_bmw_m4_gt3\\generated\\thumbnails\\ks_bmw_m4_gt3-preset_m4gt3_mech_1-preset_m4gt3_visual_2.texture",
            "content\\cars\\ks_x\\generated\\thumbnails\\ks_x-preset_x_mech_2-preset_x_visual_1.texture",
            "content\\cars\\ks_x\\generated\\thumbnails\\ks_x-preset_x_mech_1-preset_x_visual_art_1.texture",
            "content\\cars\\ks_x\\generated\\thumbnails\\ks_x-preset_x_mech_1-preset_x_visual_3.texture",
            "content\\cars\\ks_x\\generated\\other\\a.texture",
        ];
        let t = car_thumbnails(p.into_iter());
        let bmw: Vec<String> = t["ks_bmw_m4_gt3"].iter().map(|s| livery_file("ks_bmw_m4_gt3", s)).collect();
        assert_eq!(bmw, ["ks_bmw_m4_gt3~2.jpg", "ks_bmw_m4_gt3~10.jpg", "ks_bmw_m4_gt3~99.jpg"]);
        assert_eq!(t["ks_x"][0], "ks_x-preset_x_mech_1-preset_x_visual_3", "lowest mech first");
        assert_eq!(livery_file("ks_x", &t["ks_x"][1]), "ks_x~preset_x_visual_art_1.jpg");
        assert_eq!(livery_file("ks_x", "ks_x-preset_x_mech_2-preset_x_visual_1"), "ks_x~2~1.jpg", "a version of its own");
        assert!(safe_jpg("ks_x~2.jpg") && safe_jpg("kyalami-gp.jpg") && !safe_jpg("../a.jpg") && !safe_jpg("a.svg"));
    }
}

