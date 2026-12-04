//! DDS for the livery editor: read a car's texture (the top mip, BC1/BC2/BC3/
//! BC7 or uncompressed) to RGBA, and write a new one, uncompressed or DXT5.
//!
//! The writer's format is the one Kunos ship in their own skins (32-bit
//! A8R8G8B8 with masks, e.g. `ks_mclaren_570s/skins/*/leather_seat1.dds` and
//! the uncompressed `Mercedes_SLS_GT3_Skin_00.dds`), with a full mip chain so
//! the car does not shimmer at a distance. AC only takes a skin texture whose
//! file name matches the kn5's texture name, so a PNG is never an option.

/// Pixels, row by row from the top, 4 bytes each (R, G, B, A).
#[derive(Clone, Debug, PartialEq)]
pub struct Rgba {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

fn u32at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// Width and height from a DDS header.
pub fn size(b: &[u8]) -> Option<(usize, usize)> {
    (b.len() >= 128 && &b[..4] == b"DDS ").then(|| (u32at(b, 16) as usize, u32at(b, 12) as usize))
}

enum Kind {
    Bc(u8),
    Masks { bytes: usize, m: [u32; 4], alpha: bool, lum: bool },
}

pub fn decode(b: &[u8]) -> Result<Rgba, String> {
    let (w, h) = size(b).ok_or("not a DDS file")?;
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return Err(format!("DDS size {w}x{h}"));
    }
    let flags = u32at(b, 80);
    let four = &b[84..88];
    let mut data = 128;
    let kind = if flags & 0x4 != 0 {
        match four {
            b"DXT1" => Kind::Bc(1),
            b"DXT2" | b"DXT3" => Kind::Bc(2),
            b"DXT4" | b"DXT5" => Kind::Bc(3),
            b"DX10" => {
                data = 148;
                match b.get(128..132).map(|x| u32::from_le_bytes(x.try_into().unwrap())) {
                    Some(71 | 72) => Kind::Bc(1),
                    Some(74 | 75) => Kind::Bc(2),
                    Some(77 | 78) => Kind::Bc(3),
                    Some(98 | 99) => Kind::Bc(7),
                    Some(28 | 29) => Kind::Masks { bytes: 4, m: [0xff, 0xff00, 0xff_0000, 0xff00_0000], alpha: true, lum: false },
                    Some(87 | 91) => Kind::Masks { bytes: 4, m: [0xff_0000, 0xff00, 0xff, 0xff00_0000], alpha: true, lum: false },
                    f => return Err(format!("DDS DXGI format {f:?} is not supported")),
                }
            }
            f => return Err(format!("DDS format {} is not supported", String::from_utf8_lossy(f))),
        }
    } else {
        let bits = u32at(b, 88) as usize;
        if ![8, 16, 24, 32].contains(&bits) {
            return Err(format!("DDS with {bits} bits a pixel"));
        }
        let m = [u32at(b, 92), u32at(b, 96), u32at(b, 100), u32at(b, 104)];
        Kind::Masks { bytes: bits / 8, m, alpha: flags & 0x3 != 0 && m[3] != 0, lum: flags & 0x20000 != 0 }
    };
    let body = &b[data.min(b.len())..];
    let mut px = vec![0u8; w * h * 4];
    match kind {
        Kind::Bc(n) => {
            let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
            let need = bw * bh * if n == 1 { 8 } else { 16 };
            if body.len() < need {
                return Err("DDS ends early".into());
            }
            let (pw, ph) = (bw * 4, bh * 4);
            let mut out = vec![0u32; pw * ph];
            let r = match n {
                1 => texture2ddecoder::decode_bc1(&body[..need], pw, ph, &mut out),
                2 => texture2ddecoder::decode_bc2(&body[..need], pw, ph, &mut out),
                3 => texture2ddecoder::decode_bc3(&body[..need], pw, ph, &mut out),
                _ => texture2ddecoder::decode_bc7(&body[..need], pw, ph, &mut out),
            };
            r.map_err(|e| e.to_string())?;
            // texture2ddecoder packs a pixel as 0xAARRGGBB
            for y in 0..h {
                for x in 0..w {
                    let v = out[y * pw + x];
                    px[(y * w + x) * 4..][..4].copy_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8, (v >> 24) as u8]);
                }
            }
        }
        Kind::Masks { bytes, m, alpha, lum } => {
            if body.len() < w * h * bytes {
                return Err("DDS ends early".into());
            }
            let ch = |v: u32, mask: u32| -> u8 {
                if mask == 0 {
                    return 0;
                }
                let s = mask.trailing_zeros();
                let max = mask >> s;
                (((v & mask) >> s) * 255 / max) as u8
            };
            for (i, p) in body[..w * h * bytes].chunks_exact(bytes).enumerate() {
                let mut v = 0u32;
                for (k, byte) in p.iter().enumerate() {
                    v |= u32::from(*byte) << (8 * k);
                }
                let r = ch(v, m[0]);
                let (g, bl) = if lum { (r, r) } else { (ch(v, m[1]), ch(v, m[2])) };
                let a = if alpha { ch(v, m[3]) } else { 255 };
                px[i * 4..][..4].copy_from_slice(&[r, g, bl, a]);
            }
        }
    }
    Ok(Rgba { w, h, px })
}

/// Half the size, each pixel the mean of up to four.
fn half(s: &Rgba) -> Rgba {
    let (w, h) = ((s.w / 2).max(1), (s.h / 2).max(1));
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let mut sum = 0u32;
                let mut n = 0u32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((x * 2 + dx).min(s.w - 1), (y * 2 + dy).min(s.h - 1));
                    sum += u32::from(s.px[(sy * s.w + sx) * 4 + c]);
                    n += 1;
                }
                px[(y * w + x) * 4 + c] = ((sum + n / 2) / n) as u8;
            }
        }
    }
    Rgba { w, h, px }
}

fn mip_chain(img: &Rgba) -> Vec<Rgba> {
    let mut mips = vec![img.clone()];
    while mips.last().is_some_and(|m| m.w > 1 || m.h > 1) {
        let next = half(mips.last().unwrap());
        mips.push(next);
    }
    mips
}

/// An uncompressed A8R8G8B8 DDS with every mip down to 1x1.
pub fn encode(img: &Rgba) -> Vec<u8> {
    let mips = mip_chain(img);
    let mut o = Vec::with_capacity(128 + img.px.len() * 4 / 3 + 64);
    let u = |o: &mut Vec<u8>, v: u32| o.extend(v.to_le_bytes());
    o.extend(b"DDS ");
    u(&mut o, 124);
    u(&mut o, 0x1 | 0x2 | 0x4 | 0x8 | 0x1000 | 0x20000); // caps, height, width, pitch, pixel format, mip count
    u(&mut o, img.h as u32);
    u(&mut o, img.w as u32);
    u(&mut o, img.w as u32 * 4);
    u(&mut o, 0);
    u(&mut o, mips.len() as u32);
    o.extend([0u8; 44]);
    u(&mut o, 32);
    u(&mut o, 0x41); // RGB with alpha
    u(&mut o, 0);
    u(&mut o, 32);
    for m in [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000] {
        u(&mut o, m);
    }
    u(&mut o, 0x1000 | 0x8 | 0x40_0000); // texture, complex, mipmap
    o.extend([0u8; 16]);
    for m in &mips {
        for p in m.px.chunks_exact(4) {
            o.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    o
}

/// A DXT5 (BC3) DDS with every mip down to 1x1: a quarter of the size of
/// [`encode`]. Kunos ship DXT5 paints themselves (320 `Skin_00.dds` across
/// the ks_ cars of one install, e.g. `ks_alfa_romeo_155_v6`), so AC loads it.
/// Colour is 5:6:5 with four shades per 4x4 block, alpha eight levels per
/// block: fine for paint, slightly soft on very small text.
pub fn encode_bc3(img: &Rgba) -> Vec<u8> {
    let mips = mip_chain(img);
    let blocks = |w: usize, h: usize| w.div_ceil(4) * h.div_ceil(4);
    let mut o = Vec::with_capacity(128 + blocks(img.w, img.h) * 16 * 4 / 3 + 64);
    let u = |o: &mut Vec<u8>, v: u32| o.extend(v.to_le_bytes());
    o.extend(b"DDS ");
    u(&mut o, 124);
    u(&mut o, 0x1 | 0x2 | 0x4 | 0x1000 | 0x20000 | 0x80000); // caps, height, width, pixel format, mip count, linear size
    u(&mut o, img.h as u32);
    u(&mut o, img.w as u32);
    u(&mut o, (blocks(img.w, img.h) * 16) as u32);
    u(&mut o, 0);
    u(&mut o, mips.len() as u32);
    o.extend([0u8; 44]);
    u(&mut o, 32);
    u(&mut o, 0x4); // four-cc
    o.extend(b"DXT5");
    o.extend([0u8; 20]);
    u(&mut o, 0x1000 | 0x8 | 0x40_0000); // texture, complex, mipmap
    o.extend([0u8; 16]);
    for m in &mips {
        for by in (0..m.h).step_by(4) {
            for bx in (0..m.w).step_by(4) {
                let mut px = [[0u8; 4]; 16];
                for (i, p) in px.iter_mut().enumerate() {
                    let (x, y) = ((bx + i % 4).min(m.w - 1), (by + i / 4).min(m.h - 1));
                    p.copy_from_slice(&m.px[(y * m.w + x) * 4..][..4]);
                }
                o.extend(bc3_block(&px));
            }
        }
    }
    o
}

fn to565(c: [f32; 3]) -> u16 {
    let q = |v: f32, max: f32| (v.clamp(0.0, 255.0) * max / 255.0).round() as u16;
    (q(c[0], 31.0) << 11) | (q(c[1], 63.0) << 5) | q(c[2], 31.0)
}

fn from565(c: u16) -> [f32; 3] {
    let (r, g, b) = ((c >> 11) & 31, (c >> 5) & 63, c & 31);
    [f32::from((r << 3) | (r >> 2)), f32::from((g << 2) | (g >> 4)), f32::from((b << 3) | (b >> 2))]
}

/// One 4x4 block (pixels row by row) as 16 bytes of BC3.
fn bc3_block(px: &[[u8; 4]; 16]) -> [u8; 16] {
    let mut out = [0u8; 16];
    // alpha: the two extremes and six levels between them
    let (a0, a1) = (px.iter().map(|p| p[3]).max().unwrap(), px.iter().map(|p| p[3]).min().unwrap());
    out[0] = a0;
    out[1] = a1;
    if a0 > a1 {
        let lv: Vec<i32> = (0..8).map(|i| match i { 0 => i32::from(a0), 1 => i32::from(a1), _ => ((8 - i) * i32::from(a0) + (i - 1) * i32::from(a1)) / 7 }).collect();
        let mut bits = 0u64;
        for (i, p) in px.iter().enumerate() {
            let k = (0..8).min_by_key(|&k| (lv[k] - i32::from(p[3])).abs()).unwrap() as u64;
            bits |= k << (3 * i);
        }
        out[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
    }
    // colour: the ends of the block's main axis, four shades along it
    let c: Vec<[f32; 3]> = px.iter().map(|p| [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]).collect();
    let mean = [0, 1, 2].map(|k| c.iter().map(|v| v[k]).sum::<f32>() / 16.0);
    let mut cov = [[0f32; 3]; 3];
    for v in &c {
        let d = [v[0] - mean[0], v[1] - mean[1], v[2] - mean[2]];
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += d[i] * d[j];
            }
        }
    }
    let mut axis = [1f32, 1.0, 1.0];
    for _ in 0..8 {
        let n = [0, 1, 2].map(|i| cov[i][0] * axis[0] + cov[i][1] * axis[1] + cov[i][2] * axis[2]);
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if l < 1e-6 {
            break;
        }
        axis = n.map(|x| x / l);
    }
    let proj = |v: &[f32; 3]| (v[0] - mean[0]) * axis[0] + (v[1] - mean[1]) * axis[1] + (v[2] - mean[2]) * axis[2];
    let (lo, hi) = c.iter().map(proj).fold((f32::MAX, f32::MIN), |(a, b), t| (a.min(t), b.max(t)));
    let end = |t: f32| [0, 1, 2].map(|k| mean[k] + axis[k] * t);
    let (mut c0, mut c1) = (to565(end(hi)), to565(end(lo)));
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    out[8..10].copy_from_slice(&c0.to_le_bytes());
    out[10..12].copy_from_slice(&c1.to_le_bytes());
    if c0 != c1 {
        let (e0, e1) = (from565(c0), from565(c1));
        let pal = [e0, e1, [0, 1, 2].map(|k| (2.0 * e0[k] + e1[k]) / 3.0), [0, 1, 2].map(|k| (e0[k] + 2.0 * e1[k]) / 3.0)];
        let mut bits = 0u32;
        for (i, v) in c.iter().enumerate() {
            let d = |p: &[f32; 3]| (p[0] - v[0]).powi(2) + (p[1] - v[1]).powi(2) + (p[2] - v[2]).powi(2);
            let k = (0..4).min_by(|&a, &b| d(&pal[a]).total_cmp(&d(&pal[b]))).unwrap() as u32;
            bits |= k << (2 * i);
        }
        out[12..16].copy_from_slice(&bits.to_le_bytes());
    }
    out
}

/// `img` resampled to w x h (nearest pixel): to carry an alpha channel over
/// between a base texture and a painted one of another size.
pub fn resize(img: &Rgba, w: usize, h: usize) -> Rgba {
    if img.w == w && img.h == h {
        return img.clone();
    }
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        let sy = (y * img.h / h).min(img.h - 1);
        for x in 0..w {
            let sx = (x * img.w / w).min(img.w - 1);
            px[(y * w + x) * 4..][..4].copy_from_slice(&img.px[(sy * img.w + sx) * 4..][..4]);
        }
    }
    Rgba { w, h, px }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker(w: usize, h: usize) -> Rgba {
        let mut px = vec![];
        for y in 0..h {
            for x in 0..w {
                px.extend([(x * 40) as u8, (y * 40) as u8, 200, if (x + y) % 2 == 0 { 255 } else { 100 }]);
            }
        }
        Rgba { w, h, px }
    }

    #[test]
    fn writes_what_it_reads_back() {
        let img = checker(6, 4);
        let dds = encode(&img);
        assert_eq!(size(&dds), Some((6, 4)));
        assert_eq!(u32at(&dds, 28), 3); // 6x4, 3x2, 1x1
        assert_eq!(dds.len(), 128 + (6 * 4 + 3 * 2 + 1) * 4);
        assert_eq!(decode(&dds).unwrap(), img);
    }

    #[test]
    fn mips_average() {
        let img = Rgba { w: 2, h: 2, px: vec![0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255] };
        let dds = encode(&img);
        let last = &dds[dds.len() - 4..];
        assert_eq!(last, [128, 128, 128, 255]);
    }

    #[test]
    fn reads_dxt1_and_24_bit() {
        // one BC1 block: colour0 white, colour1 black, every index 0 -> white
        let mut d = encode(&checker(4, 4))[..128].to_vec();
        d[80..84].copy_from_slice(&4u32.to_le_bytes());
        d[84..88].copy_from_slice(b"DXT1");
        d.extend([0xff, 0xff, 0, 0, 0, 0, 0, 0]);
        let img = decode(&d).unwrap();
        assert_eq!(&img.px[..4], &[255, 255, 255, 255]);
        // 24-bit BGR, no alpha
        let mut d = encode(&checker(1, 1))[..128].to_vec();
        d[80..84].copy_from_slice(&0x40u32.to_le_bytes());
        d[88..92].copy_from_slice(&24u32.to_le_bytes());
        d.extend([10, 20, 30]);
        assert_eq!(decode(&d).unwrap().px, vec![30, 20, 10, 255]);
        assert!(decode(b"PNG").is_err());
    }

    #[test]
    fn dxt5_reads_back_close() {
        // a smooth ramp with a two-level alpha, 10x6 (not a multiple of 4)
        let mut px = vec![];
        for y in 0..6 {
            for x in 0..10 {
                // a ramp (a block's four shades lie on a line: a ramp is what fits)
                let v = (x * 12 + y * 12) as u8;
                px.extend([v, v / 2, 128, if x < 5 { 0 } else { 255 }]);
            }
        }
        let img = Rgba { w: 10, h: 6, px };
        let dds = encode_bc3(&img);
        assert_eq!(size(&dds), Some((10, 6)));
        assert_eq!(&dds[84..88], b"DXT5");
        assert_eq!(u32at(&dds, 28), 4); // 10x6, 5x3, 2x1, 1x1
        // 3x2 + 2x1 + 1x1 + 1x1 blocks
        assert_eq!(dds.len(), 128 + (6 + 2 + 1 + 1) * 16);
        let back = decode(&dds).unwrap();
        assert_eq!((back.w, back.h), (10, 6));
        let err = back.px.chunks_exact(4).zip(img.px.chunks_exact(4)).map(|(a, b)| (0..3).map(|k| (i32::from(a[k]) - i32::from(b[k])).abs()).max().unwrap()).max().unwrap();
        assert!(err <= 16, "colour error {err}");
        // alpha levels survive exactly
        assert!(back.px.chunks_exact(4).zip(img.px.chunks_exact(4)).all(|(a, b)| a[3] == b[3]));
        // a flat colour is exact (to 5:6:5)
        let flat = Rgba { w: 4, h: 4, px: [255, 0, 8, 77].repeat(16) };
        assert_eq!(decode(&encode_bc3(&flat)).unwrap(), flat);
    }

    #[test]
    fn resizes_nearest() {
        let img = checker(4, 4);
        let r = resize(&img, 2, 2);
        assert_eq!(&r.px[4..8], &img.px[8..12]);
    }
}
