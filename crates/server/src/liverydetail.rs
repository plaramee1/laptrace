//! The paint's detail texture, and why a livery must not keep its base's
//! (laptrace#322, found on ks_bmw_m4 2026-12-04).
//!
//! The paint material of most Kunos cars (`ksPerPixelMultiMap*` with
//! `useDetail = 1`) multiplies the paint by a detail texture, tiled
//! `detailUVMultiplier` times, where the paint's alpha lets it through
//! (liveryfinish.rs): `colour = paint * lerp(detail, 1, paint.a)`. Many cars
//! colour their skins THERE, not in the paint: every M4 skin ships its own
//! `metal_detail.dds` tinted like the paint (austin yellow is about RGB
//! 168,155,49) over a white `Skin_00`. A livery that copies that file comes
//! out tinted: white turns yellow, pink orange.
//!
//! So when the base skin wears a per-skin detail (one some skin of the car
//! overrides) that is coloured or dark, the livery gets a NEUTRAL one
//! instead: same size and alpha (the flake pattern), the brightness
//! variation kept but scaled to near white, no colour. A detail only the kn5
//! has (a carbon roof, plastic grain) is the car's design and is left alone,
//! and a base whose detail is already near white (the MX-5 Cup's white
//! skins) is copied as before. The survey test below lists the cars.

use crate::livery::{self, Err};
use crate::liverydds::{self, Rgba};
use crate::liverykn5::Model;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::header;
use axum::Json;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// What a neutral detail's mean brightness is scaled to (Kunos' white skins
/// ship 222-255).
pub const WHITE: f32 = 240.0;
/// A detail darker than this in any channel (mean) is a colour, not a flake.
pub const MIN_NEUTRAL: f32 = 200.0;
/// Or one whose channel means differ by more than this.
pub const MAX_TINT: f32 = 24.0;

/// A detail texture the paint's material multiplies in.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Detail {
    pub texture: String,
    /// `detailUVMultiplier`: how many times it tiles over the paint.
    pub mult: f32,
}

/// The detail textures of the materials painted with `paint` that use one,
/// each once, in material order.
pub fn paint_details(model: &Model, paint: &str) -> Vec<Detail> {
    let mut out: Vec<Detail> = vec![];
    for m in model.materials.iter().filter(|m| m.diffuse().is_some_and(|d| d.eq_ignore_ascii_case(paint))) {
        let prop = |n: &str| m.props.iter().find(|p| p.0 == n).map(|p| p.1);
        if prop("useDetail").unwrap_or(0.0) < 0.5 {
            continue;
        }
        let Some((_, t)) = m.maps.iter().find(|(s, _)| s == "txDetail") else { continue };
        if !out.iter().any(|d| d.texture.eq_ignore_ascii_case(t)) {
            out.push(Detail { texture: t.clone(), mult: prop("detailUVMultiplier").filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0) });
        }
    }
    out
}

pub fn mean_rgb(img: &Rgba) -> [f32; 3] {
    let mut s = [0f64; 3];
    for p in img.px.chunks_exact(4) {
        for c in 0..3 {
            s[c] += f64::from(p[c]);
        }
    }
    let n = (img.w * img.h).max(1) as f64;
    s.map(|v| (v / n) as f32)
}

/// Whether a detail would colour or darken the paint it multiplies.
pub fn tinted(img: &Rgba) -> bool {
    let m = mean_rgb(img);
    let lo = m.iter().copied().fold(f32::MAX, f32::min);
    let hi = m.iter().copied().fold(f32::MIN, f32::max);
    lo < MIN_NEUTRAL || hi - lo > MAX_TINT
}

/// The detail without its colour: grey from its brightness, scaled so the
/// mean is `WHITE` (a flat one becomes flat near white), alpha kept.
pub fn neutral(img: &Rgba) -> Rgba {
    let lum = |p: &[u8]| 0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2]);
    let n = (img.w * img.h).max(1) as f32;
    let mean = img.px.chunks_exact(4).map(lum).sum::<f32>() / n;
    let mut out = img.clone();
    for p in out.px.chunks_exact_mut(4) {
        let v = if mean < 1.0 { WHITE } else { lum(p) * WHITE / mean };
        let v = v.round().clamp(0.0, 255.0) as u8;
        p[0] = v;
        p[1] = v;
        p[2] = v;
    }
    out
}

/// Details that are a material's look, not a skin's colour: a skin may bring
/// its own carbon weave (the NSX GT3 Evo's `carbon_darkgrey.dds`) and the
/// livery keeps it.
const MATERIAL_LOOKS: [&str; 12] = ["carbon", "plastic", "rubber", "kevlar", "scratch", "chrome", "forged", "engine", "wiper", "bronze", "mirror", "rim"];

/// The paint's details that colour a skin: ones some skin of the car (not
/// one of ours) brings its own copy of, and that are not a material's look.
pub fn per_skin(car: &Path, model: &Model, paint: &str) -> Vec<Detail> {
    let skins = car.join("skins");
    let ids = livery::skin_ids(car);
    paint_details(model, paint)
        .into_iter()
        .filter(|d| {
            let l = d.texture.to_lowercase();
            !MATERIAL_LOOKS.iter().any(|w| l.contains(w)) && ids.iter().any(|s| !skins.join(s).join(livery::MARKER).is_file() && livery::find_ci(&skins.join(s), &d.texture).is_some())
        })
        .collect()
}

/// Whether a DDS is block-compressed (then its neutral copy is too).
pub fn is_bc(dds: &[u8]) -> bool {
    dds.len() >= 128 && &dds[84..87] == b"DXT"
}

/// A detail a livery on this base gets in place of the base's.
#[derive(Clone, Debug, PartialEq)]
pub struct Neutral {
    /// The kn5's name for it (the file name the skin needs).
    pub texture: String,
    pub img: Rgba,
    pub compressed: bool,
}

/// The base skin's detail textures that would tint a livery, made neutral.
/// `model`/`kn5` is the car's full model and its bytes.
pub fn for_base(car: &Path, base: &str, model: &Model, kn5: &[u8], paint: &str) -> Vec<Neutral> {
    let skins = car.join("skins");
    let mut out = vec![];
    for d in per_skin(car, model, paint) {
        let bytes = match livery::find_ci(&skins.join(base), &d.texture) {
            Some(p) => std::fs::read(p).ok(),
            None => model.textures.iter().find(|t| t.name.eq_ignore_ascii_case(&d.texture)).map(|t| kn5[t.range.clone()].to_vec()),
        };
        let Some(bytes) = bytes else { continue };
        let Ok(img) = liverydds::decode(&bytes) else { continue };
        if tinted(&img) {
            out.push(Neutral { texture: d.texture, img: neutral(&img), compressed: is_bc(&bytes) });
        }
    }
    out
}

/// The car's full model and its bytes.
fn full_model(car: &Path) -> Result<(Vec<u8>, Model), String> {
    let full = livery::models(car).into_iter().next().ok_or("This car has no kn5 model.")?;
    livery::read_model(car, &full, false)
}

// ------------------------------------------------------------------ http

/// For the editor's 3D view: what the paint's main detail is on this base.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PreviewInfo {
    /// The paint's detail that skins colour (per_skin), if any: the one the
    /// view multiplies in. A detail only the kn5 has (carbon, plastic grain)
    /// belongs to parts the view cannot tell apart, so it is left out.
    pub detail: Option<Detail>,
    /// The livery gets a neutral copy of it (it is tinted on this base).
    pub neutral: bool,
    /// The alpha the paint gets where a layer's finish is "as the base skin".
    pub alpha: u8,
}

#[derive(Deserialize)]
pub struct PaintQ {
    paint: String,
}

pub fn preview_info(root: &Path, car: &str, base: &str, paint: &str) -> Result<PreviewInfo, String> {
    let dir = livery::car_dir(root, car)?;
    if !livery::safe(base) || !livery::safe(paint) {
        return Err("bad name".into());
    }
    let (kn5, model) = full_model(&dir)?;
    let detail = per_skin(&dir, &model, paint).into_iter().next();
    let neutral = detail.as_ref().is_some_and(|d| for_base(&dir, base, &model, &kn5, paint).iter().any(|n| n.texture == d.texture));
    let alpha = livery::texture(root, car, base, paint).map(|t| livery::common_alpha(&t)).unwrap_or(255);
    Ok(PreviewInfo { detail, neutral, alpha })
}

/// The detail as a livery on this base will wear it (neutral when it is
/// tinted), as a PNG; its alpha (the flake mask) is kept.
pub fn preview_png(root: &Path, car: &str, base: &str, paint: &str) -> Result<Vec<u8>, String> {
    let dir = livery::car_dir(root, car)?;
    if !livery::safe(base) || !livery::safe(paint) {
        return Err("bad name".into());
    }
    let (kn5, model) = full_model(&dir)?;
    let d = per_skin(&dir, &model, paint).into_iter().next().ok_or("this paint has no per-skin detail texture")?;
    let img = match for_base(&dir, base, &model, &kn5, paint).into_iter().find(|n| n.texture == d.texture) {
        Some(n) => n.img,
        None => livery::texture(root, car, base, &d.texture)?,
    };
    livery::png(&img)
}

pub async fn info_http(State(app): State<crate::Shared>, UrlPath((car, skin)): UrlPath<(String, String)>, Query(q): Query<PaintQ>) -> Result<Json<PreviewInfo>, Err> {
    livery::blocking(move || preview_info(&app.ac_root, &car, &skin, &q.paint)).await.map(Json)
}

pub async fn png_http(State(app): State<crate::Shared>, UrlPath((car, skin)): UrlPath<(String, String)>, Query(q): Query<PaintQ>) -> Result<([(header::HeaderName, &'static str); 2], Vec<u8>), Err> {
    let b = livery::blocking(move || preview_png(&app.ac_root, &car, &skin, &q.paint)).await?;
    Ok(([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "no-cache")], b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::liverykn5;

    /// ks_bmw_m4's paint materials, as its kn5 has them (the survey below).
    pub fn m4_model() -> Model {
        let mut m = liverykn5::parse(&liverykn5::sample(&[("Carpaint", "Skin_00.dds+Skin_00_map.dds+metal_detail.dds"), ("Carpaint_roof", "Skin_00.dds+Skin_00_map.dds+metal_detail_roof.dds"), ("Rim", "Rim.dds")], &[]), false).unwrap();
        m.materials[0].shader = "ksPerPixelMultiMap_damage_dirt".into();
        m.materials[1].shader = "ksPerPixelMultiMap".into();
        m
    }

    /// A small flake: `rgb` scaled by a checker of 0.8 / 1.2, alpha 90 / 20.
    pub fn flake(rgb: [u8; 3]) -> Rgba {
        let mut px = vec![];
        for i in 0..64 {
            let k = if (i + i / 8) % 2 == 0 { 0.8 } else { 1.2 };
            px.extend(rgb.map(|c| (f32::from(c) * k).min(255.0) as u8));
            px.push(if k < 1.0 { 90 } else { 20 });
        }
        Rgba { w: 8, h: 8, px }
    }

    #[test]
    fn finds_the_m4_details() {
        let m = m4_model();
        let d = paint_details(&m, "skin_00.dds");
        assert_eq!(d, vec![Detail { texture: "metal_detail.dds".into(), mult: 20.0 }, Detail { texture: "metal_detail_roof.dds".into(), mult: 20.0 }]);
        // useDetail off: none
        let mut off = m.clone();
        off.materials.iter_mut().for_each(|x| x.props.retain(|p| p.0 != "useDetail"));
        assert!(paint_details(&off, "Skin_00.dds").is_empty());
        assert!(paint_details(&m, "Rim.dds").is_empty());
    }

    #[test]
    fn tint_and_neutral() {
        let yellow = flake([168, 155, 49]);
        let blue = flake([7, 30, 65]);
        let black = flake([0, 0, 0]);
        let white = flake([222, 222, 222]);
        assert!(tinted(&yellow) && tinted(&blue) && tinted(&black));
        assert!(!tinted(&Rgba { w: 1, h: 1, px: vec![241, 241, 241, 73] }));
        assert!(!tinted(&Rgba { w: 1, h: 1, px: vec![255, 255, 255, 23] }));
        // a white flake (its 0.8/1.2 pattern averages 222) stays as it is
        assert!(!tinted(&white));
        for t in [&yellow, &blue] {
            let n = neutral(t);
            assert_eq!((n.w, n.h), (t.w, t.h));
            assert!(!tinted(&n), "{:?}", mean_rgb(&n));
            // grey, the alpha (flake mask) untouched, the pattern kept
            assert!(n.px.chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2]));
            assert_eq!(n.px.chunks_exact(4).map(|p| p[3]).collect::<Vec<_>>(), t.px.chunks_exact(4).map(|p| p[3]).collect::<Vec<_>>());
            let (lo, hi) = (n.px[0].min(n.px[4]), n.px[0].max(n.px[4]));
            assert!(f32::from(hi) / f32::from(lo) > 1.3, "{lo} {hi}");
            // near white: the brightest flakes clip at 255, so a little under WHITE
            let m = mean_rgb(&n)[0];
            assert!(m > WHITE - 24.0 && m <= WHITE + 1.0, "{m}");
        }
        // black has no pattern to keep: flat near white
        assert!(neutral(&black).px.chunks_exact(4).all(|p| p[0] == WHITE as u8));
    }

    #[test]
    fn dds_kind() {
        let img = flake([1, 2, 3]);
        assert!(is_bc(&liverydds::encode_bc3(&img)));
        assert!(!is_bc(&liverydds::encode(&img)));
    }

    /// An M4-like car in a temp dir (laptrace#322): the paint and roof
    /// materials as ks_bmw_m4 has them, a tinted kn5 default detail, a
    /// black roof detail, a yellow base (its own DXT5 yellow detail over a
    /// white Skin_00 whose alpha lets it through) and a white one.
    fn m4_car(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("laptrace-livdetail-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("content/cars/ks_bmw_m4");
        let kn5_detail = liverydds::encode(&flake([162, 131, 60]));
        let roof = liverydds::encode(&flake([0, 0, 0]));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("bmw_m4.kn5"),
            liverykn5::sample(&[("Carpaint", "Skin_00.dds+Skin_00_map.dds+metal_detail.dds"), ("Carpaint_roof", "Skin_00.dds+Skin_00_map.dds+metal_detail_roof.dds")], &[("metal_detail.dds", &kn5_detail), ("metal_detail_roof.dds", &roof)]),
        )
        .unwrap();
        let white_paint = liverydds::encode(&Rgba { w: 4, h: 4, px: [250, 250, 250, 54].repeat(16) });
        for (id, detail) in [("0_austin_yellow_metallic", liverydds::encode_bc3(&flake([168, 155, 49]))), ("alpinweiss_iii_pastel", liverydds::encode(&flake([222, 222, 222])))] {
            let d = dir.join("skins").join(id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("Skin_00.dds"), &white_paint).unwrap();
            std::fs::write(d.join("metal_detail.dds"), detail).unwrap();
            std::fs::write(d.join("ui_skin.json"), b"{}").unwrap();
        }
        root
    }

    fn upload(base: &str, replace: Option<&str>) -> livery::Upload {
        // white and pink halves
        let mut px = [255u8, 255, 255, 255].repeat(8);
        px.extend([228u8, 100, 200, 255].repeat(8));
        let paint = livery::png(&Rgba { w: 4, h: 4, px }).unwrap();
        let meta = livery::Meta { base: base.into(), texture: "Skin_00.dds".into(), name: "pink m4".into(), compress: true, replace: replace.map(String::from), ..Default::default() };
        livery::Upload { meta, paint, preview: vec![], badge: vec![], finish: vec![] }
    }

    #[test]
    fn m4_livery_gets_a_neutral_detail() {
        let root = m4_car("m4");
        let dir = root.join("content/cars/ks_bmw_m4");
        let skins = dir.join("skins");
        let bk = root.join("backups");
        let yellow_before = std::fs::read(skins.join("0_austin_yellow_metallic/metal_detail.dds")).unwrap();
        let done = livery::install(&root, "ks_bmw_m4", &upload("0_austin_yellow_metallic", None), &bk).unwrap();
        assert!(done.files.iter().any(|f| f == "metal_detail.dds"));
        let b = std::fs::read(skins.join(&done.id).join("metal_detail.dds")).unwrap();
        assert!(is_bc(&b), "DXT5 like the base's");
        let d = liverydds::decode(&b).unwrap();
        assert_eq!((d.w, d.h), (8, 8));
        assert!(!tinted(&d), "{:?}", mean_rgb(&d));
        // the roof's black detail is the kn5's (carbon), not the skin's: not written
        assert!(livery::find_ci(&skins.join(&done.id), "metal_detail_roof.dds").is_none());
        // the base is untouched
        assert_eq!(std::fs::read(skins.join("0_austin_yellow_metallic/metal_detail.dds")).unwrap(), yellow_before);
        let mark: serde_json::Value = serde_json::from_slice(&std::fs::read(skins.join(&done.id).join(livery::MARKER)).unwrap()).unwrap();
        assert_eq!(mark["neutral_detail"], serde_json::json!(["metal_detail.dds"]));

        // from the white base: its own detail is copied as it is
        let w = livery::install(&root, "ks_bmw_m4", &upload("alpinweiss_iii_pastel", None), &bk).unwrap();
        assert_eq!(std::fs::read(skins.join(&w.id).join("metal_detail.dds")).unwrap(), std::fs::read(skins.join("alpinweiss_iii_pastel/metal_detail.dds")).unwrap());

        // the preview agrees
        let i = preview_info(&root, "ks_bmw_m4", "0_austin_yellow_metallic", "Skin_00.dds").unwrap();
        assert_eq!(i, PreviewInfo { detail: Some(Detail { texture: "metal_detail.dds".into(), mult: 20.0 }), neutral: true, alpha: 54 });
        assert!(!preview_info(&root, "ks_bmw_m4", "alpinweiss_iii_pastel", "Skin_00.dds").unwrap().neutral);
        assert!(preview_png(&root, "ks_bmw_m4", "0_austin_yellow_metallic", "Skin_00.dds").unwrap().starts_with(b"\x89PNG"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// lt_pink_m4 as installed before the fix (the base's yellow detail
    /// copied): "Update" puts a neutral one in, the old skin backed up.
    #[test]
    fn update_fixes_an_old_tinted_install() {
        let root = m4_car("update");
        let skins = root.join("content/cars/ks_bmw_m4/skins");
        let old = skins.join("lt_pink_m4");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::copy(skins.join("0_austin_yellow_metallic/metal_detail.dds"), old.join("metal_detail.dds")).unwrap();
        std::fs::copy(skins.join("0_austin_yellow_metallic/Skin_00.dds"), old.join("Skin_00.dds")).unwrap();
        std::fs::write(old.join(livery::MARKER), br#"{"made_by":"laptrace livery editor","base":"0_austin_yellow_metallic"}"#).unwrap();
        let done = livery::install(&root, "ks_bmw_m4", &upload("0_austin_yellow_metallic", Some("lt_pink_m4")), &root.join("backups")).unwrap();
        assert_eq!(done.id, "lt_pink_m4");
        assert!(done.backup.is_some());
        let d = liverydds::decode(&std::fs::read(old.join("metal_detail.dds")).unwrap()).unwrap();
        assert!(!tinted(&d));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The MX-5 Cup: a white cup skin's detail (a flake in the alpha over
    /// white) is copied unchanged; its red 00_official gets a neutral one,
    /// and a carbon weave a skin brings (a material's look) is kept.
    #[test]
    fn mx5_white_base_unchanged() {
        let root = std::env::temp_dir().join(format!("laptrace-livdetail-mx5-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("content/cars/ks_mazda_mx5_cup");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mx5.kn5"), liverykn5::sample(&[("EXT_Carpaint", "Skin_00.dds+Skin_00_MAP.dds+metal_detail.dds"), ("EXT_Carbon", "Skin_00.dds+Skin_00_MAP.dds+carbon_fiber.dds")], &[])).unwrap();
        let mut white = flake([255, 255, 255]);
        white.px.chunks_exact_mut(4).enumerate().for_each(|(i, p)| p[3] = (i * 4) as u8);
        for (id, det) in [("01_cup_07", liverydds::encode(&white)), ("00_official", liverydds::encode(&flake([107, 2, 5])))] {
            let d = dir.join("skins").join(id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("Skin_00.dds"), liverydds::encode(&Rgba { w: 4, h: 4, px: [200, 200, 200, 0].repeat(16) })).unwrap();
            std::fs::write(d.join("metal_detail.dds"), det).unwrap();
        }
        let mut u = upload("01_cup_07", None);
        u.meta.texture = "Skin_00.dds".into();
        let done = livery::install(&root, "ks_mazda_mx5_cup", &u, &root.join("backups")).unwrap();
        let skins = dir.join("skins");
        assert_eq!(std::fs::read(skins.join(&done.id).join("metal_detail.dds")).unwrap(), std::fs::read(skins.join("01_cup_07/metal_detail.dds")).unwrap());
        let carbon = liverydds::encode(&flake([24, 24, 24]));
        std::fs::write(skins.join("00_official/carbon_fiber.dds"), &carbon).unwrap();
        let off = livery::install(&root, "ks_mazda_mx5_cup", &upload("00_official", None), &root.join("backups")).unwrap();
        assert_eq!(std::fs::read(skins.join(&off.id).join("carbon_fiber.dds")).unwrap(), carbon);
        assert!(!tinted(&liverydds::decode(&std::fs::read(skins.join(&off.id).join("metal_detail.dds")).unwrap()).unwrap()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every car: which bases would get a neutral detail.
    /// LAPTRACE_AC_ROOT=/path/to/assettocorsa (read only)
    #[test]
    #[ignore]
    fn survey() {
        let root = std::path::PathBuf::from(std::env::var("LAPTRACE_AC_ROOT").expect("LAPTRACE_AC_ROOT"));
        let mut cars: Vec<String> = std::fs::read_dir(root.join("content/cars")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        cars.sort();
        let (mut affected, mut readable) = (0, 0);
        for car in cars {
            let Ok(i) = livery::car_info(&root, &car) else { continue };
            let Some(paint) = i.livery.clone() else { continue };
            let dir = root.join("content/cars").join(&car);
            let Ok((kn5, m)) = full_model(&dir) else { continue };
            readable += 1;
            let details = paint_details(&m, &paint);
            let mut bases = vec![];
            for s in i.skins.iter().filter(|s| !s.ours) {
                let n = for_base(&dir, &s.id, &m, &kn5, &paint);
                if !n.is_empty() {
                    bases.push(format!("{}({})", s.id, n.iter().map(|x| x.texture.as_str()).collect::<Vec<_>>().join("+")));
                }
            }
            if !bases.is_empty() {
                affected += 1;
                let names: Vec<String> = details.iter().map(|d| format!("{} x{}", d.texture, d.mult)).collect();
                eprintln!("AFFECTED {car} paint {paint} detail [{}] {}/{} bases: {}", names.join(", "), bases.len(), i.skins.iter().filter(|s| !s.ours).count(), bases.join(" "));
            }
        }
        eprintln!("{affected} of {readable} readable cars");
    }
}
