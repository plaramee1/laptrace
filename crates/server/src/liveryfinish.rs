//! Livery finish (docs/livery-editor.md, "Finish"): gloss, matte or metallic
//! per layer, written the way AC's car shader reads them.
//!
//! What the paint's material is, read from the kn5 of the MX-5 Cup, the 911
//! GT3 R 2016 and the SLS GT3 (the `paint_materials` test below): the body is
//! `ksPerPixelMultiMap_damage_dirt` with `useDetail = 1`, a `txDetail` of
//! `metal_detail.dds` (metal flake, tiled 35-55x) and a `txMaps` texture
//! named after the paint (`Skin_00_MAP.dds`). So, per pixel:
//!
//! - the paint's alpha is the detail mask: 0 shows the flake fully, 255 none.
//!   Kunos skins agree: the MX-5 Cup's body is 0 and its old decals 255
//!   (stickers have no flake), every SLS GT3 skin is 255 (solid race paint).
//! - `txMaps` R/G/B scale specular, gloss (the specular exponent) and
//!   reflection. A skin can bring its own copy (the MX-5's `00_official`
//!   does); otherwise the kn5's is used.
//!
//! The editor sends a finish mask: R = gloss, G = matte, B = metallic weights,
//! the rest "as the base skin" (its most common alpha, the plain body's).
//! Gloss: alpha 255, map as it is. Metallic: alpha 0 (the flake). Matte:
//! alpha 255 and, only where matte, the map's three channels turned down; a
//! `_MAP` copy is then written into the skin. None of this has been seen in
//! the game yet: see "Needs a live check".

use crate::liverydds::{self, Rgba};
use crate::liverykn5::Model;

pub const GLOSS_ALPHA: u8 = 255;
pub const MATTE_ALPHA: u8 = 255;
pub const METAL_ALPHA: u8 = 0;
/// How much of the map's specular, gloss and reflection a matte area keeps.
pub const MATTE_MAP: [f32; 3] = [0.25, 0.3, 0.1];

/// The finish weights (gloss, matte, metallic) 0..1 at a mask pixel.
fn weights(p: &[u8]) -> [f32; 3] {
    let w = [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0);
    let s = w[0] + w[1] + w[2];
    if s > 1.0 { w.map(|v| v / s) } else { w }
}

/// Write the paint's alpha from the finish mask (any size; resampled),
/// `common` where the mask says "as the base skin" (or there is no mask).
pub fn apply_alpha(paint: &mut Rgba, mask: Option<&Rgba>, common: u8) {
    let Some(mask) = mask else {
        paint.px.chunks_exact_mut(4).for_each(|p| p[3] = common);
        return;
    };
    let m = liverydds::resize(mask, paint.w, paint.h);
    for (p, q) in paint.px.chunks_exact_mut(4).zip(m.px.chunks_exact(4)) {
        let [g, ma, me] = weights(q);
        let inherit = (1.0 - g - ma - me).max(0.0);
        let a = inherit * f32::from(common) + g * f32::from(GLOSS_ALPHA) + ma * f32::from(MATTE_ALPHA) + me * f32::from(METAL_ALPHA);
        p[3] = a.round().clamp(0.0, 255.0) as u8;
    }
}

/// Whether any of the mask is matte (worth writing a map for).
pub fn has_matte(mask: &Rgba) -> bool {
    mask.px.chunks_exact(4).any(|p| p[1] > 8)
}

/// The paint's `txMaps` texture turned down where the mask is matte.
pub fn matte_map(map: &Rgba, mask: &Rgba) -> Rgba {
    let m = liverydds::resize(mask, map.w, map.h);
    let mut out = map.clone();
    for (p, q) in out.px.chunks_exact_mut(4).zip(m.px.chunks_exact(4)) {
        let k = weights(q)[1];
        for c in 0..3 {
            p[c] = (f32::from(p[c]) * (1.0 - k * (1.0 - MATTE_MAP[c]))).round() as u8;
        }
    }
    out
}

/// The `txMaps` texture the paint's materials use (the most common), if any.
pub fn maps_texture(model: &Model, paint: &str) -> Option<String> {
    let mut n: std::collections::BTreeMap<&str, usize> = Default::default();
    for m in model.materials.iter().filter(|m| m.diffuse().is_some_and(|d| d.eq_ignore_ascii_case(paint))) {
        if let Some((_, t)) = m.maps.iter().find(|(s, t)| s == "txMaps" && !t.eq_ignore_ascii_case(paint)) {
            *n.entry(t.as_str()).or_insert(0) += 1;
        }
    }
    n.into_iter().max_by_key(|x| x.1).map(|x| x.0.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liverykn5;

    #[test]
    fn alpha_from_the_mask() {
        let mut paint = Rgba { w: 4, h: 1, px: [10, 20, 30, 9].repeat(4) };
        // inherit, gloss, matte, metallic
        let mask = Rgba { w: 4, h: 1, px: vec![0, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255] };
        apply_alpha(&mut paint, Some(&mask), 77);
        assert_eq!(paint.px.chunks_exact(4).map(|p| p[3]).collect::<Vec<_>>(), vec![77, GLOSS_ALPHA, MATTE_ALPHA, METAL_ALPHA]);
        // colour untouched
        assert!(paint.px.chunks_exact(4).all(|p| p[..3] == [10, 20, 30]));
        // half metallic over inherit: halfway
        let mut p2 = Rgba { w: 1, h: 1, px: vec![0, 0, 0, 0] };
        apply_alpha(&mut p2, Some(&Rgba { w: 1, h: 1, px: vec![0, 0, 128, 255] }), 200);
        assert_eq!(p2.px[3], 100);
        // no mask: the base's alpha everywhere
        apply_alpha(&mut paint, None, 5);
        assert!(paint.px.chunks_exact(4).all(|p| p[3] == 5));
        assert!(has_matte(&mask));
    }

    #[test]
    fn matte_turns_the_map_down_only_where_matte() {
        let map = Rgba { w: 2, h: 1, px: vec![200, 200, 200, 255, 200, 200, 200, 255] };
        // a smaller mask is resampled: left gloss, right matte
        let mask = Rgba { w: 2, h: 1, px: vec![255, 0, 0, 255, 0, 255, 0, 255] };
        let m = matte_map(&map, &mask);
        assert_eq!(&m.px[..4], &[200, 200, 200, 255]);
        assert_eq!(&m.px[4..], &[50, 60, 20, 255]);
    }

    #[test]
    fn finds_the_map_texture() {
        let mut m = liverykn5::parse(&liverykn5::sample(&[("a", "Skin_00.dds"), ("b", "Rim.dds")], &[]), false).unwrap();
        assert_eq!(maps_texture(&m, "Skin_00.dds"), None);
        m.materials[0].maps.push(("txMaps".into(), "Skin_00_MAP.dds".into()));
        assert_eq!(maps_texture(&m, "skin_00.dds").as_deref(), Some("Skin_00_MAP.dds"));
    }

    /// What the paint's material is, on real cars: LAPTRACE_LIVERY_CARS=dir,dir
    #[test]
    #[ignore]
    fn paint_materials() {
        for d in std::env::var("LAPTRACE_LIVERY_CARS").expect("LAPTRACE_LIVERY_CARS").split(',') {
            let dir = std::path::PathBuf::from(d);
            let car = dir.file_name().unwrap().to_string_lossy().into_owned();
            let root = dir.parent().unwrap().parent().unwrap().parent().unwrap();
            let i = crate::livery::car_info(root, &car).unwrap();
            let paint = i.livery.clone().unwrap();
            let b = std::fs::read(dir.join(&i.model)).unwrap();
            let m = liverykn5::parse(&b, false).unwrap();
            eprintln!("== {car}: paint {paint}");
            for mat in m.materials.iter().filter(|x| x.diffuse().is_some_and(|t| t.eq_ignore_ascii_case(&paint))) {
                eprintln!("  {} [{}] maps {:?}", mat.name, mat.shader, mat.maps);
                eprintln!("    props {:?}", mat.props);
            }
            for s in i.skins.iter().take(4) {
                let Ok(t) = crate::livery::texture(root, &car, &s.id, &paint) else { continue };
                let mut n = [0usize; 256];
                t.px.chunks_exact(4).for_each(|p| n[p[3] as usize] += 1);
                let mut top: Vec<(usize, usize)> = n.iter().copied().enumerate().filter(|x| x.1 > 0).collect();
                top.sort_by_key(|x| std::cmp::Reverse(x.1));
                let tot = (t.w * t.h) as f64;
                eprintln!("  skin {} alpha {:?}", s.id, top.iter().take(6).map(|(a, c)| format!("{a}:{:.1}%", *c as f64 * 100.0 / tot)).collect::<Vec<_>>());
            }
        }
    }
}
