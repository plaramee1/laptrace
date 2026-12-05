//! Livery editor for Assetto Corsa (docs/livery-editor.md): what a car's
//! model looks like and which texture is its paint, and "Install skin", which
//! writes a NEW skin folder beside the car's others. It never writes into an
//! existing skin and never replaces a folder.
//!
//! An AC skin is `content/cars/<car>/skins/<id>/`: `ui_skin.json` (name,
//! driver, number), `preview.jpg` (the launcher's picture), `livery.png` (a
//! small badge) and any DDS whose file name matches a texture of the car's
//! kn5, which then replaces that texture for this skin. The paint is one of
//! those, e.g. `Skin_00.dds` on the MX-5 Cup.
//!
//! The browser paints; this module serves the mesh (liverykn5.rs), the base
//! textures as PNG (liverydds.rs) and writes what it is sent: the paint as
//! DXT5 or uncompressed, its alpha and `_MAP` from the finish mask
//! (liveryfinish.rs). Our own skins can be reopened, replaced (with a backup),
//! duplicated and deleted (liveryskins.rs); no other skin ever is.

use crate::liverydds::{self, Rgba};
use crate::liveryfinish;
use crate::liveryskins;
use crate::liverykn5::{self, Model};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::routing::{get, post};
use serde_json::Value;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The install request: a 4 MiB paint at 4096x4096 PNG is well under this.
pub const MAX_INSTALL: usize = 128 << 20;
/// What every skin laptrace writes carries, so it can be told apart later.
pub const MARKER: &str = "laptrace-livery.json";

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/livery/car/{car}", get(car_http))
        .route("/api/livery/mesh/{car}", get(mesh_http))
        .route("/api/livery/texture/{car}/{skin}/{name}", get(texture_http))
        .route("/api/livery/install/{car}", post(install_http).layer(DefaultBodyLimit::max(MAX_INSTALL)))
        .route("/api/livery/skin/{car}/{skin}", get(skin_http).delete(delete_http))
        .route("/api/livery/duplicate/{car}/{skin}", post(duplicate_http))
        .route("/api/livery/detail/{car}/{skin}", get(crate::liverydetail::info_http))
        .route("/api/livery/detail/{car}/{skin}/png", get(crate::liverydetail::png_http))
}

/// One folder or file name, nothing that leaves the folder.
pub fn safe(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0'])
}

pub fn car_dir(root: &Path, car: &str) -> Result<PathBuf, String> {
    let d = root.join("content/cars").join(car);
    if !safe(car) || !d.is_dir() {
        return Err(format!("There is no AC car {car}."));
    }
    Ok(d)
}

/// `name` in `dir`, whatever its case (AC on Windows does not care).
pub(crate) fn find_ci(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.is_file() {
        return Some(exact);
    }
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.is_file() && p.file_name().is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(name)))
}

pub(crate) fn skin_ids(car: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(car.join("skins"))
        .map(|r| r.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// The car's kn5 files, the full model first, then its lower LODs
/// (`*_lod_b.kn5`...). Colliders are not models.
pub fn models(car: &Path) -> Vec<String> {
    let mut v: Vec<(bool, u64, String)> = std::fs::read_dir(car)
        .map(|r| {
            r.flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    let l = n.to_lowercase();
                    (l.ends_with(".kn5") && !l.starts_with("collider")).then(|| {
                        let k = l.replace('_', "");
                        let low = ["lodb", "lodc", "lodd", "lode"].iter().any(|s| k.contains(s));
                        (low, e.metadata().map(|m| m.len()).unwrap_or(0), n)
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // full models by size (largest first), then LODs by name
    v.sort_by(|a, b| a.0.cmp(&b.0).then(if a.0 { a.2.cmp(&b.2) } else { b.1.cmp(&a.1) }));
    v.into_iter().map(|x| x.2).collect()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TexInfo {
    pub name: String,
    /// Triangles painted with it in the full model.
    pub tris: usize,
    pub w: usize,
    pub h: usize,
    /// How many of the car's skins bring their own copy.
    pub skins: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SkinInfo {
    pub id: String,
    pub name: String,
    /// Made by laptrace's editor.
    pub ours: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CarInfo {
    pub id: String,
    /// The full model, and the one the 3D view loads by default.
    pub model: String,
    pub preview: String,
    pub models: Vec<String>,
    /// Textures a skin can replace (found in at least one skin), the likely paint first.
    pub textures: Vec<TexInfo>,
    pub livery: Option<String>,
    pub skins: Vec<SkinInfo>,
}

/// How much a texture name looks like a car's paint, not a detail map.
fn paint_score(name: &str, tris: usize) -> f64 {
    let l = name.to_lowercase();
    let not = ["_nm", "normal", "_map", "_ao", "ao.", "plate", "crew", "tyre", "tire", "rim", "glass", "banner", "metal_detail", "disc", "brake", "light", "int_"];
    if not.iter().any(|s| l.contains(s)) {
        return tris as f64 * 0.05;
    }
    let yes = ["skin", "paint", "livery", "body", "chassis"];
    tris as f64 * if yes.iter().any(|s| l.contains(s)) { 4.0 } else { 1.0 }
}

pub(crate) fn read_model(car: &Path, file: &str, geometry: bool) -> Result<(Vec<u8>, Model), String> {
    if !safe(file) || !file.to_lowercase().ends_with(".kn5") {
        return Err("not a model".into());
    }
    let b = std::fs::read(car.join(file)).map_err(|e| format!("{file}: {e}"))?;
    let m = liverykn5::parse(&b, geometry).map_err(|e| format!("{} ({file}: {e})", liverykn5::NOT_READABLE))?;
    Ok((b, m))
}

fn tris_by_texture(m: &Model) -> BTreeMap<String, usize> {
    let mut t = BTreeMap::new();
    for mesh in &m.meshes {
        if let Some(d) = m.diffuse_of(mesh) {
            *t.entry(d.to_string()).or_insert(0) += mesh.idx.len() / 3;
        }
    }
    t
}

pub fn car_info(root: &Path, car: &str) -> Result<CarInfo, String> {
    let dir = car_dir(root, car)?;
    let models = models(&dir);
    let full = models.first().ok_or("This car has no kn5 model.")?.clone();
    let (bytes, m) = read_model(&dir, &full, true)?;
    let tris = tris_by_texture(&m);
    let ids = skin_ids(&dir);
    let mut textures: Vec<TexInfo> = tris
        .iter()
        .filter_map(|(name, &n)| {
            let copies: Vec<PathBuf> = ids.iter().filter_map(|s| find_ci(&dir.join("skins").join(s), name)).collect();
            if copies.is_empty() {
                return None;
            }
            let head = std::fs::read(&copies[0]).ok();
            let embedded = m.textures.iter().find(|t| t.name.eq_ignore_ascii_case(name)).map(|t| &bytes[t.range.clone()]);
            let (w, h) = head.as_deref().and_then(liverydds::size).or_else(|| embedded.and_then(liverydds::size)).unwrap_or((0, 0));
            Some(TexInfo { name: name.clone(), tris: n, w, h, skins: copies.len() })
        })
        .collect();
    textures.sort_by(|a, b| paint_score(&b.name, b.tris).total_cmp(&paint_score(&a.name, a.tris)));
    let livery = textures.first().map(|t| t.name.clone());
    // the 3D view loads the lightest LOD that still wears the paint
    let preview = models
        .iter()
        .skip(1)
        .find(|f| {
            read_model(&dir, f, true).is_ok_and(|(_, lm)| livery.as_ref().is_some_and(|l| lm.meshes.iter().any(|x| lm.diffuse_of(x).is_some_and(|d| d.eq_ignore_ascii_case(l)))))
        })
        .cloned()
        .unwrap_or_else(|| full.clone());
    let skins = ids
        .iter()
        .map(|id| {
            let d = dir.join("skins").join(id);
            let v: serde_json::Value = std::fs::read(d.join("ui_skin.json")).ok().and_then(|b| crate::aclaunch::lenient(&b)).unwrap_or_default();
            let name = v.get("skinname").and_then(|x| x.as_str()).filter(|s| !s.is_empty()).unwrap_or(id).to_string();
            SkinInfo { id: id.clone(), name, ours: d.join(MARKER).is_file() }
        })
        .collect();
    Ok(CarInfo { id: car.into(), model: full, preview, models, textures, livery, skins })
}

// ------------------------------------------------------------------ mesh

/// The meshes for the browser, little-endian:
///
/// ```text
/// "LVM1" u32 n_textures { u32 len, utf-8 name }   (diffuse names; index n = none)
///        u32 n_meshes   { u32 texture, u32 n_vertices, u32 n_indices,
///                         f32 pos[3n] f32 normal[3n] f32 uv[2n] u16 idx[] (padded to 4) }
/// ```
pub fn mesh_bytes(m: &Model) -> Vec<u8> {
    let mut names: Vec<&str> = m.meshes.iter().filter_map(|x| m.diffuse_of(x)).collect();
    names.sort_unstable();
    names.dedup();
    let mut o = b"LVM1".to_vec();
    let u = |o: &mut Vec<u8>, v: u32| o.extend(v.to_le_bytes());
    u(&mut o, names.len() as u32);
    for n in &names {
        u(&mut o, n.len() as u32);
        o.extend(n.as_bytes());
    }
    u(&mut o, m.meshes.len() as u32);
    for x in &m.meshes {
        let t = m.diffuse_of(x).and_then(|d| names.iter().position(|n| *n == d)).unwrap_or(names.len());
        u(&mut o, t as u32);
        u(&mut o, x.pos.len() as u32);
        u(&mut o, x.idx.len() as u32);
        for v in x.pos.iter().chain(&x.nrm) {
            v.iter().for_each(|f| o.extend(f.to_le_bytes()));
        }
        for v in &x.uv {
            v.iter().for_each(|f| o.extend(f.to_le_bytes()));
        }
        x.idx.iter().for_each(|i| o.extend(i.to_le_bytes()));
        if x.idx.len() % 2 == 1 {
            o.extend([0, 0]);
        }
    }
    o
}

// ------------------------------------------------------------------ textures

/// A texture as a skin wears it: the skin's own copy, else the one in the kn5.
pub fn texture(root: &Path, car: &str, skin: &str, name: &str) -> Result<Rgba, String> {
    let dir = car_dir(root, car)?;
    if !safe(skin) || !safe(name) {
        return Err("no such texture".into());
    }
    if let Some(p) = find_ci(&dir.join("skins").join(skin), name) {
        return liverydds::decode(&std::fs::read(p).map_err(|e| e.to_string())?);
    }
    for f in models(&dir) {
        if let Ok((b, m)) = read_model(&dir, &f, false) {
            if let Some(t) = m.textures.iter().find(|t| t.name.eq_ignore_ascii_case(name)) {
                return liverydds::decode(&b[t.range.clone()]);
            }
        }
    }
    Err(format!("{car} has no texture {name}"))
}

pub(crate) fn png(img: &Rgba) -> Result<Vec<u8>, String> {
    let i = image::RgbaImage::from_raw(img.w as u32, img.h as u32, img.px.clone()).ok_or("bad image")?;
    let mut out = std::io::Cursor::new(Vec::new());
    i.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

// ------------------------------------------------------------------ install

/// The alpha most pixels of a texture have.
pub fn common_alpha(img: &Rgba) -> u8 {
    let mut n = [0usize; 256];
    img.px.chunks_exact(4).for_each(|p| n[p[3] as usize] += 1);
    (0..=255u8).max_by_key(|&a| (n[a as usize], a)).unwrap_or(255)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Meta {
    /// The skin this one starts from: its other textures are copied.
    pub base: String,
    /// The texture painted (a name from CarInfo::textures).
    pub texture: String,
    /// Shown in the skin picker.
    pub name: String,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub driver: String,
    #[serde(default)]
    pub team: String,
    #[serde(default)]
    pub country: String,
    /// The editor's layers, kept so the livery can be reopened later.
    #[serde(default)]
    pub project: serde_json::Value,
    /// DXT5 (the default) or uncompressed.
    #[serde(default = "yes")]
    pub compress: bool,
    /// Re-install over this skin (one of ours; it is backed up first).
    #[serde(default)]
    pub replace: Option<String>,
}

fn yes() -> bool {
    true
}

/// What the browser sends: "LVI1", then four length-prefixed (u32) parts:
/// the Meta JSON, the paint as PNG, preview.jpg and livery.png (either of the
/// last two may be empty). "LVI2" adds a fifth, the finish mask as PNG
/// (liveryfinish.rs; may be empty).
pub struct Upload {
    pub meta: Meta,
    pub paint: Vec<u8>,
    pub preview: Vec<u8>,
    pub badge: Vec<u8>,
    pub finish: Vec<u8>,
}

pub fn parse_upload(b: &[u8]) -> Result<Upload, String> {
    let n = match b.get(..4) {
        Some(b"LVI1") => 4,
        Some(b"LVI2") => 5,
        _ => return Err("not a livery upload".into()),
    };
    let mut p = 4;
    let mut parts = vec![];
    for _ in 0..n {
        let n = b.get(p..p + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()) as usize).ok_or("upload ends early")?;
        p += 4;
        parts.push(b.get(p..p + n).ok_or("upload ends early")?.to_vec());
        p += n;
    }
    let meta: Meta = serde_json::from_slice(&parts[0]).map_err(|e| format!("livery: {e}"))?;
    let finish = if n == 5 { parts.pop().unwrap() } else { vec![] };
    let badge = parts.pop().unwrap();
    let preview = parts.pop().unwrap();
    let paint = parts.pop().unwrap();
    Ok(Upload { meta, paint, preview, badge, finish })
}

/// A folder name from the skin's name: "Blue #7" -> "lt_blue_7".
pub fn skin_id(name: &str) -> String {
    let mut s = String::from("lt_");
    let mut gap = false;
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            if gap && s.len() > 3 {
                s.push('_');
            }
            s.push(c);
            gap = false;
        } else {
            gap = true;
        }
        if s.len() >= 40 {
            break;
        }
    }
    if s.len() == 3 {
        s.push_str("livery");
    }
    s
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Installed {
    pub car: String,
    pub id: String,
    pub path: String,
    pub files: Vec<String>,
    /// Where the skin it replaced went (a re-install).
    pub backup: Option<String>,
}

fn png_rgba(b: &[u8], what: &str) -> Result<Rgba, String> {
    let img = image::load_from_memory_with_format(b, image::ImageFormat::Png).map_err(|e| format!("{what}: {e}"))?.to_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w > 8192 || h > 8192 || w == 0 || h == 0 {
        return Err(format!("{what} is {w}x{h}"));
    }
    Ok(Rgba { w, h, px: img.into_raw() })
}

/// Write a skin: a new `lt_` folder, or over one of ours (`meta.replace`),
/// which is first moved to `backups`. Other skins are never written to.
pub fn install(root: &Path, car: &str, u: &Upload, backups: &Path) -> Result<Installed, String> {
    let dir = car_dir(root, car)?;
    let m = &u.meta;
    let skins = dir.join("skins");
    if !safe(&m.base) || !skins.join(&m.base).is_dir() {
        return Err(format!("{car} has no skin {}", m.base));
    }
    let name = m.name.trim();
    if name.is_empty() {
        return Err("Give the skin a name.".into());
    }
    let replace = m.replace.as_deref().filter(|r| !r.is_empty());
    if let Some(r) = replace {
        liveryskins::ours(&skins, r)?;
    }
    // the texture must be one the car's model uses: that also keeps it a plain file name
    let full = models(&dir).into_iter().next().ok_or("This car has no kn5 model.")?;
    let (kn5, model) = read_model(&dir, &full, false)?;
    let tex_name = model.materials.iter().flat_map(|x| x.maps.iter()).map(|(_, t)| t).find(|t| t.eq_ignore_ascii_case(&m.texture)).cloned().ok_or_else(|| format!("{car} has no texture {}", m.texture))?;
    if !safe(&tex_name) {
        return Err("bad texture name".into());
    }
    let mut paint = png_rgba(&u.paint, "paint")?;
    let mask = if u.finish.is_empty() { None } else { Some(png_rgba(&u.finish, "finish")?) };
    // The paint's alpha is not transparency: the car's shader reads it as the
    // detail (metal flake) mask (liveryfinish.rs). Where a layer says "as the
    // base skin", it gets the base's most common alpha (the plain body's):
    // copying the base's own would leave its old decals as a pattern.
    let alpha = texture(root, car, &m.base, &tex_name).map(|b| common_alpha(&b)).unwrap_or(255);
    liveryfinish::apply_alpha(&mut paint, mask.as_ref(), alpha);
    // matte: a copy of the paint's _MAP, turned down where matte
    let map = match (&mask, liveryfinish::maps_texture(&model, &tex_name)) {
        (Some(k), Some(map_name)) if liveryfinish::has_matte(k) && safe(&map_name) => texture(root, car, &m.base, &map_name).ok().map(|t| (map_name, liveryfinish::matte_map(&t, k))),
        _ => None,
    };
    // a base that colours its paint through a per-skin detail texture (the
    // M4's yellow metal_detail.dds) would tint the livery: a neutral one instead
    let details = crate::liverydetail::for_base(&dir, &m.base, &model, &kn5, &tex_name);
    let dds = |img: &Rgba| if m.compress { liverydds::encode_bc3(img) } else { liverydds::encode(img) };
    if !u.preview.is_empty() && !u.preview.starts_with(&[0xff, 0xd8]) {
        return Err("preview is not a JPEG".into());
    }
    if !u.badge.is_empty() && !u.badge.starts_with(b"\x89PNG") {
        return Err("livery.png is not a PNG".into());
    }

    let id = match replace {
        Some(r) => r.to_string(),
        None => {
            let base_id = skin_id(name);
            (1..1000).map(|n| if n == 1 { base_id.clone() } else { format!("{base_id}_{n}") }).find(|id| !skins.join(id).exists()).ok_or("too many skins with that name")?
        }
    };
    let tmp = skins.join(format!(".{id}.laptrace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let mut backup: Option<PathBuf> = None;
    let mut write = || -> Result<Vec<String>, String> {
        std::fs::create_dir(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        let mut files = vec![];
        let map_name = map.as_ref().map(|x| x.0.clone()).unwrap_or_default();
        let skip = |n: &str| ["preview.jpg", "preview.png", "livery.png", "ui_skin.json", MARKER, tex_name.as_str(), map_name.as_str()].iter().copied().chain(details.iter().map(|d| d.texture.as_str())).any(|s| !s.is_empty() && s.eq_ignore_ascii_case(n));
        for e in std::fs::read_dir(skins.join(&m.base)).map_err(|e| e.to_string())?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if e.path().is_file() && !skip(&n) {
                std::fs::copy(e.path(), tmp.join(&n)).map_err(|e| format!("{n}: {e}"))?;
                files.push(n);
            }
        }
        let mut put = |n: &str, b: &[u8]| -> Result<(), String> {
            std::fs::write(tmp.join(n), b).map_err(|e| format!("{n}: {e}"))?;
            files.push(n.to_string());
            Ok(())
        };
        put(&tex_name, &dds(&paint))?;
        if let Some((n, img)) = &map {
            put(n, &dds(img))?;
        }
        for d in &details {
            put(&d.texture, &if d.compressed { liverydds::encode_bc3(&d.img) } else { liverydds::encode(&d.img) })?;
        }
        let ui = serde_json::json!({ "skinname": name, "drivername": m.driver, "country": m.country, "team": m.team, "number": m.number, "priority": 0 });
        put("ui_skin.json", serde_json::to_string_pretty(&ui).unwrap().as_bytes())?;
        if !u.preview.is_empty() {
            put("preview.jpg", &u.preview)?;
        }
        if !u.badge.is_empty() {
            put("livery.png", &u.badge)?;
        }
        let mark = serde_json::json!({ "made_by": "laptrace livery editor", "base": m.base, "texture": tex_name, "compressed": m.compress, "neutral_detail": details.iter().map(|d| d.texture.as_str()).collect::<Vec<_>>(), "created_ms": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64), "project": m.project });
        put(MARKER, serde_json::to_string(&mark).unwrap().as_bytes())?;
        // last check, then one rename: the skin appears whole or not at all
        let to = skins.join(&id);
        if replace.is_some() {
            // ours (checked again now): moved aside, put back if the rename fails
            let old = liveryskins::ours(&skins, &id)?;
            backup = Some(liveryskins::backup(&old, backups, car, &id)?);
        }
        if to.exists() {
            return Err(format!("{} appeared while writing", to.display()));
        }
        if let Err(e) = std::fs::rename(&tmp, &to) {
            if let Some(b) = &backup {
                let _ = liveryskins::restore(b, &to);
            }
            return Err(format!("{}: {e}", to.display()));
        }
        Ok(files)
    };
    match write() {
        Ok(mut files) => {
            files.sort();
            crate::aclaunch::forget_content();
            Ok(Installed { car: car.into(), path: skins.join(&id).display().to_string(), id, files, backup: backup.map(|b| b.display().to_string()) })
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

// ------------------------------------------------------------------ http

pub(crate) type Err = (StatusCode, String);

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map_err(|e| (StatusCode::CONFLICT, e))
}

async fn car_http(State(app): State<crate::Shared>, UrlPath(car): UrlPath<String>) -> Result<Json<CarInfo>, Err> {
    blocking(move || car_info(&app.ac_root, &car)).await.map(Json)
}

#[derive(Deserialize)]
struct MeshQ {
    model: Option<String>,
}

async fn mesh_http(State(app): State<crate::Shared>, UrlPath(car): UrlPath<String>, Query(q): Query<MeshQ>) -> Result<([(header::HeaderName, &'static str); 2], Vec<u8>), Err> {
    let b = blocking(move || {
        let dir = car_dir(&app.ac_root, &car)?;
        let all = models(&dir);
        let f = match q.model {
            Some(f) if all.contains(&f) => f,
            Some(f) => return Err(format!("{car} has no model {f}")),
            None => all.first().cloned().ok_or("This car has no kn5 model.")?,
        };
        Ok(mesh_bytes(&read_model(&dir, &f, true)?.1))
    })
    .await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "max-age=3600")], b))
}

async fn texture_http(State(app): State<crate::Shared>, UrlPath((car, skin, name)): UrlPath<(String, String, String)>) -> Result<([(header::HeaderName, &'static str); 2], Vec<u8>), Err> {
    let b = blocking(move || {
        // for showing: the alpha is a mask for the shader (a reflection amount), not transparency
        let mut t = texture(&app.ac_root, &car, &skin, &name)?;
        t.px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        png(&t)
    })
    .await?;
    Ok(([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "no-cache")], b))
}

async fn install_http(State(app): State<crate::Shared>, UrlPath(car): UrlPath<String>, body: Bytes) -> Result<Json<Installed>, Err> {
    blocking(move || install(&app.ac_root, &car, &parse_upload(&body)?, &liveryskins::backups_dir(&app.db_path))).await.map(Json)
}

async fn skin_http(State(app): State<crate::Shared>, UrlPath((car, skin)): UrlPath<(String, String)>) -> Result<Json<Value>, Err> {
    blocking(move || liveryskins::read(&app.ac_root, &car, &skin)).await.map(Json)
}

async fn delete_http(State(app): State<crate::Shared>, UrlPath((car, skin)): UrlPath<(String, String)>) -> Result<Json<Value>, Err> {
    blocking(move || liveryskins::delete(&app.ac_root, &car, &skin, &liveryskins::backups_dir(&app.db_path)).map(|b| serde_json::json!({ "backup": b }))).await.map(Json)
}

#[derive(Deserialize)]
struct DupQ {
    name: String,
}

async fn duplicate_http(State(app): State<crate::Shared>, UrlPath((car, skin)): UrlPath<(String, String)>, Json(q): Json<DupQ>) -> Result<Json<Installed>, Err> {
    blocking(move || liveryskins::duplicate(&app.ac_root, &car, &skin, &q.name)).await.map(Json)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy of a car folder in a temp dir: a kn5 with a paint and a rim
    /// texture (the rim embedded), and two skins.
    fn car(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("laptrace-livery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("content/cars/test_car");
        let rim = liverydds::encode(&Rgba { w: 2, h: 2, px: vec![9; 16] });
        std::fs::create_dir_all(dir.join("skins/00_red")).unwrap();
        std::fs::create_dir_all(dir.join("skins/01_blue")).unwrap();
        std::fs::write(dir.join("test_lod_a.kn5"), liverykn5::sample(&[("EXT_Carpaint", "Skin_00.dds+Skin_00_MAP.dds"), ("EXT_Rim", "Rim.dds")], &[("Rim.dds", &rim), ("Skin_00.dds", &rim)])).unwrap();
        std::fs::write(dir.join("test_lod_b.kn5"), liverykn5::sample(&[("EXT_Carpaint", "Skin_00.dds")], &[])).unwrap();
        std::fs::write(dir.join("collider.kn5"), b"sc6969").unwrap();
        // the red skin's paint: 4x4, alpha 77 (a mask the shader reads)
        let red = liverydds::encode(&Rgba { w: 4, h: 4, px: [200, 0, 0, 77].repeat(16) });
        std::fs::write(dir.join("skins/00_red/skin_00.dds"), &red).unwrap();
        std::fs::write(dir.join("skins/00_red/Skin_00_MAP.dds"), liverydds::encode(&Rgba { w: 4, h: 4, px: [200, 200, 200, 255].repeat(16) })).unwrap();
        std::fs::write(dir.join("skins/00_red/preview.jpg"), b"old").unwrap();
        std::fs::write(dir.join("skins/00_red/ui_skin.json"), br#"{"skinname": "Red", "number": "7"}"#).unwrap();
        std::fs::write(dir.join("skins/01_blue/Skin_00.dds"), &red).unwrap();
        root
    }

    fn bk(root: &Path) -> PathBuf {
        root.join("laptrace-data/livery-backups")
    }

    /// Every file under the car's skins that is not ours, with its bytes.
    fn not_ours(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut m = BTreeMap::new();
        let skins = root.join("content/cars/test_car/skins");
        for d in std::fs::read_dir(&skins).unwrap().flatten() {
            let id = d.file_name().to_string_lossy().into_owned();
            if liveryskins::ours(&skins, &id).is_ok() {
                continue;
            }
            for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
                m.insert(f.path(), std::fs::read(f.path()).unwrap_or_default());
            }
        }
        m
    }

    fn upload2(meta: serde_json::Value, paint: &Rgba, finish: &Rgba) -> Vec<u8> {
        let mut o = upload(meta, paint);
        o[3] = b'2';
        let f = png(finish).unwrap();
        o.extend((f.len() as u32).to_le_bytes());
        o.extend(f);
        o
    }

    fn upload(meta: serde_json::Value, paint: &Rgba) -> Vec<u8> {
        let png = png(paint).unwrap();
        let jpg = vec![0xff, 0xd8, 0xff, 0xd9];
        let badge = png.clone();
        let mut o = b"LVI1".to_vec();
        for part in [serde_json::to_vec(&meta).unwrap(), png, jpg, badge] {
            o.extend((part.len() as u32).to_le_bytes());
            o.extend(part);
        }
        o
    }

    #[test]
    fn finds_the_paint_and_the_light_model() {
        let root = car("info");
        let i = car_info(&root, "test_car").unwrap();
        assert_eq!(i.models, vec!["test_lod_a.kn5", "test_lod_b.kn5"]);
        assert_eq!(i.model, "test_lod_a.kn5");
        assert_eq!(i.preview, "test_lod_b.kn5");
        assert_eq!(i.livery.as_deref(), Some("Skin_00.dds"));
        // the rim is in no skin, so a skin cannot replace it here
        assert_eq!(i.textures.len(), 1);
        assert_eq!((i.textures[0].w, i.textures[0].h, i.textures[0].skins), (4, 4, 2));
        assert_eq!(i.skins[0], SkinInfo { id: "00_red".into(), name: "Red".into(), ours: false });
        assert_eq!(i.skins[1].name, "01_blue");
        assert!(car_info(&root, "../x").is_err());
        assert!(car_info(&root, "nope").is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn serves_skin_and_embedded_textures() {
        let root = car("tex");
        assert_eq!(texture(&root, "test_car", "00_red", "Skin_00.dds").unwrap().px[..4], [200, 0, 0, 77]);
        assert_eq!(texture(&root, "test_car", "00_red", "Rim.dds").unwrap().px[..4], [9, 9, 9, 9]);
        assert!(texture(&root, "test_car", "00_red", "../x").is_err());
        assert!(texture(&root, "test_car", "00_red", "none.dds").is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn mesh_bytes_layout() {
        let m = liverykn5::parse(&liverykn5::sample(&[("a", "Skin_00.dds"), ("b", "Rim.dds")], &[]), true).unwrap();
        let b = mesh_bytes(&m);
        assert_eq!(&b[..4], b"LVM1");
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 2);
        // names sorted: Rim.dds, Skin_00.dds; 2 meshes of 4 vertices, 6 indices
        let at = 8 + 4 + 7 + 4 + 11;
        assert_eq!(u32::from_le_bytes(b[at..at + 4].try_into().unwrap()), 2);
        assert_eq!(b.len(), at + 4 + 2 * (12 + 4 * 32 + 12));
    }

    #[test]
    fn installs_a_new_skin_that_reads_back() {
        let root = car("install");
        let paint = Rgba { w: 4, h: 4, px: [10, 20, 240, 255].repeat(16) };
        let body = upload(serde_json::json!({ "base": "00_red", "texture": "skin_00.DDS", "name": "Blue #7", "number": "7", "project": {"layers": []}, "compress": false }), &paint);
        let done = install(&root, "test_car", &parse_upload(&body).unwrap(), &bk(&root)).unwrap();
        assert_eq!(done.id, "lt_blue_7");
        // the model's spelling of the texture, the base skin's other files, never its preview
        assert_eq!(done.files, vec!["Skin_00.dds", "Skin_00_MAP.dds", MARKER, "livery.png", "preview.jpg", "ui_skin.json"]);
        let dir = root.join("content/cars/test_car/skins/lt_blue_7");
        let back = liverydds::decode(&std::fs::read(dir.join("Skin_00.dds")).unwrap()).unwrap();
        // the painted colour, the base's alpha
        assert_eq!(&back.px[..4], &[10, 20, 240, 77]);
        assert!(back.px.chunks_exact(4).all(|p| p[3] == 77));
        assert_eq!(std::fs::read(dir.join("preview.jpg")).unwrap(), vec![0xff, 0xd8, 0xff, 0xd9]);
        let ui: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("ui_skin.json")).unwrap()).unwrap();
        assert_eq!(ui["skinname"], "Blue #7");
        // it shows as a skin of the car, marked as ours, and the launcher sees it
        let i = car_info(&root, "test_car").unwrap();
        assert!(i.skins.iter().any(|s| s.id == "lt_blue_7" && s.ours && s.name == "Blue #7"));
        assert!(crate::aclaunch::read_skins(&root, "test_car").iter().any(|s| s.id == "lt_blue_7"));
        // the base skin is untouched
        assert_eq!(std::fs::read(root.join("content/cars/test_car/skins/00_red/preview.jpg")).unwrap(), b"old");

        // the same name again: a second folder, never the first one overwritten
        let again = install(&root, "test_car", &parse_upload(&body).unwrap(), &bk(&root)).unwrap();
        assert_eq!(again.id, "lt_blue_7_2");
        assert_eq!(liverydds::decode(&std::fs::read(dir.join("Skin_00.dds")).unwrap()).unwrap(), back);
        // no temp folders left
        assert!(skin_ids(&root.join("content/cars/test_car")).iter().all(|s| !s.starts_with('.')));
        assert!(std::fs::read_dir(root.join("content/cars/test_car/skins")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with('.')));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn refuses_bad_installs() {
        let root = car("bad");
        let paint = Rgba { w: 4, h: 4, px: vec![0; 64] };
        let try_ = |meta: serde_json::Value| install(&root, "test_car", &parse_upload(&upload(meta, &paint)).unwrap(), &bk(&root));
        assert!(try_(serde_json::json!({ "base": "nope", "texture": "Skin_00.dds", "name": "x" })).is_err());
        assert!(try_(serde_json::json!({ "base": "../..", "texture": "Skin_00.dds", "name": "x" })).is_err());
        assert!(try_(serde_json::json!({ "base": "00_red", "texture": "../../evil.dds", "name": "x" })).is_err());
        assert!(try_(serde_json::json!({ "base": "00_red", "texture": "Skin_00.dds", "name": "  " })).is_err());
        assert!(install(&root, "../x", &parse_upload(&upload(serde_json::json!({ "base": "00_red", "texture": "Skin_00.dds", "name": "x" }), &paint)).unwrap(), &bk(&root)).is_err());
        assert!(parse_upload(b"LVI1\x05\0\0\0{}").is_err());
        assert_eq!(skin_ids(&root.join("content/cars/test_car")), vec!["00_red", "01_blue"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn writes_dxt5_by_default() {
        let root = car("dxt5");
        let paint = Rgba { w: 64, h: 64, px: [10, 20, 240, 255].repeat(64 * 64) };
        let done = install(&root, "test_car", &parse_upload(&upload(serde_json::json!({ "base": "00_red", "texture": "Skin_00.dds", "name": "Small" }), &paint)).unwrap(), &bk(&root)).unwrap();
        let b = std::fs::read(root.join("content/cars/test_car/skins").join(&done.id).join("Skin_00.dds")).unwrap();
        assert_eq!(&b[84..88], b"DXT5");
        assert!(b.len() < liverydds::encode(&paint).len() / 3);
        let back = liverydds::decode(&b).unwrap();
        // close in colour (5:6:5), the base's alpha exactly
        assert!(back.px.chunks_exact(4).all(|p| (i32::from(p[2]) - 240).abs() <= 8 && p[3] == 77));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn finish_mask_sets_alpha_and_a_matte_map() {
        let root = car("finish");
        let paint = Rgba { w: 4, h: 4, px: [10, 20, 240, 255].repeat(16) };
        // rows: as base, gloss, matte, metallic
        let mut fpx = vec![];
        for c in [[0u8, 0, 0, 255], [255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]] {
            fpx.extend(c.repeat(4));
        }
        let finish = Rgba { w: 4, h: 4, px: fpx };
        let base_map = std::fs::read(root.join("content/cars/test_car/skins/00_red/Skin_00_MAP.dds")).unwrap();
        let done = install(&root, "test_car", &parse_upload(&upload2(serde_json::json!({ "base": "00_red", "texture": "Skin_00.dds", "name": "Finish", "compress": false }), &paint, &finish)).unwrap(), &bk(&root)).unwrap();
        let d = root.join("content/cars/test_car/skins").join(&done.id);
        let back = liverydds::decode(&std::fs::read(d.join("Skin_00.dds")).unwrap()).unwrap();
        let a: Vec<u8> = (0..4).map(|row| back.px[row * 16 + 3]).collect();
        assert_eq!(a, vec![77, liveryfinish::GLOSS_ALPHA, liveryfinish::MATTE_ALPHA, liveryfinish::METAL_ALPHA]);
        // the map: turned down on the matte row only; listed once
        let map = liverydds::decode(&std::fs::read(d.join("Skin_00_MAP.dds")).unwrap()).unwrap();
        assert_eq!(&map.px[..4], &[200, 200, 200, 255]);
        assert_eq!(&map.px[32..36], &[50, 60, 20, 255]);
        assert_eq!(done.files.iter().filter(|f| f.eq_ignore_ascii_case("Skin_00_MAP.dds")).count(), 1);
        // the base skin's map is untouched
        assert_eq!(std::fs::read(root.join("content/cars/test_car/skins/00_red/Skin_00_MAP.dds")).unwrap(), base_map);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reinstalls_over_ours_only_with_a_backup() {
        let root = car("reinstall");
        let skins = root.join("content/cars/test_car/skins");
        // a skin named like ours but not made by us, and a link to a real skin
        std::fs::create_dir_all(skins.join("lt_someone")).unwrap();
        std::fs::write(skins.join("lt_someone/Skin_00.dds"), b"theirs").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(skins.join("00_red"), skins.join("lt_link")).unwrap();
        let before = not_ours(&root);
        let blue = Rgba { w: 4, h: 4, px: [10, 20, 240, 255].repeat(16) };
        let green = Rgba { w: 4, h: 4, px: [10, 240, 20, 255].repeat(16) };
        let meta = |replace: Option<&str>| serde_json::json!({ "base": "00_red", "texture": "Skin_00.dds", "name": "Mine", "compress": false, "replace": replace, "project": { "name": "Mine", "layers": [] } });
        let first = install(&root, "test_car", &parse_upload(&upload(meta(None), &blue)).unwrap(), &bk(&root)).unwrap();
        assert_eq!((first.id.as_str(), first.backup.as_deref()), ("lt_mine", None));
        let again = install(&root, "test_car", &parse_upload(&upload(meta(Some("lt_mine")), &green)).unwrap(), &bk(&root)).unwrap();
        // same folder, the new paint, the old one in the backups (outside the game)
        assert_eq!(again.id, "lt_mine");
        let now = liverydds::decode(&std::fs::read(skins.join("lt_mine/Skin_00.dds")).unwrap()).unwrap();
        assert_eq!(&now.px[..3], &[10, 240, 20]);
        let b = PathBuf::from(again.backup.unwrap());
        assert!(b.starts_with(bk(&root)));
        let old = liverydds::decode(&std::fs::read(b.join("Skin_00.dds")).unwrap()).unwrap();
        assert_eq!(&old.px[..3], &[10, 20, 240]);
        assert!(b.join(MARKER).is_file());
        // never over a skin that is not ours
        for r in ["00_red", "01_blue", "lt_someone", "lt_link", "lt_nope", "../00_red"] {
            assert!(install(&root, "test_car", &parse_upload(&upload(meta(Some(r)), &green)).unwrap(), &bk(&root)).is_err(), "{r}");
        }
        // reopening reads our project; theirs are refused
        assert_eq!(liveryskins::read(&root, "test_car", "lt_mine").unwrap()["project"]["name"], "Mine");
        assert!(liveryskins::read(&root, "test_car", "lt_someone").is_err());
        assert!(liveryskins::read(&root, "test_car", "00_red").is_err());
        // a few backups are kept, not all
        for _ in 0..liveryskins::KEEP + 2 {
            install(&root, "test_car", &parse_upload(&upload(meta(Some("lt_mine")), &green)).unwrap(), &bk(&root)).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(std::fs::read_dir(bk(&root).join("test_car")).unwrap().count(), liveryskins::KEEP);
        assert_eq!(not_ours(&root), before);
        assert!(std::fs::read_dir(&skins).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with('.')));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn duplicates_and_deletes_ours_only() {
        let root = car("dupdel");
        let skins = root.join("content/cars/test_car/skins");
        std::fs::create_dir_all(skins.join("lt_someone")).unwrap();
        std::fs::write(skins.join("lt_someone/ui_skin.json"), b"{}").unwrap();
        let before = not_ours(&root);
        let paint = Rgba { w: 4, h: 4, px: [10, 20, 240, 255].repeat(16) };
        let meta = serde_json::json!({ "base": "00_red", "texture": "Skin_00.dds", "name": "Mine", "project": { "name": "Mine", "layers": [] } });
        install(&root, "test_car", &parse_upload(&upload(meta, &paint)).unwrap(), &bk(&root)).unwrap();
        let dup = liveryskins::duplicate(&root, "test_car", "lt_mine", "Mine copy").unwrap();
        assert_eq!(dup.id, "lt_mine_copy");
        assert_eq!(std::fs::read(skins.join("lt_mine/Skin_00.dds")).unwrap(), std::fs::read(skins.join("lt_mine_copy/Skin_00.dds")).unwrap());
        let ui: Value = serde_json::from_slice(&std::fs::read(skins.join("lt_mine_copy/ui_skin.json")).unwrap()).unwrap();
        assert_eq!(ui["skinname"], "Mine copy");
        assert_eq!(liveryskins::read(&root, "test_car", "lt_mine_copy").unwrap()["project"]["name"], "Mine copy");
        assert!(car_info(&root, "test_car").unwrap().skins.iter().any(|s| s.id == "lt_mine_copy" && s.ours));
        // only ours can be copied or deleted
        assert!(liveryskins::duplicate(&root, "test_car", "00_red", "x").is_err());
        assert!(liveryskins::duplicate(&root, "test_car", "lt_someone", "x").is_err());
        for id in ["00_red", "01_blue", "lt_someone", "..", "lt_nope"] {
            assert!(liveryskins::delete(&root, "test_car", id, &bk(&root)).is_err(), "{id}");
        }
        // deleting moves it to the backups
        let b = PathBuf::from(liveryskins::delete(&root, "test_car", "lt_mine", &bk(&root)).unwrap());
        assert!(!skins.join("lt_mine").exists());
        assert!(b.join("Skin_00.dds").is_file() && b.starts_with(bk(&root)));
        assert!(skins.join("lt_mine_copy").is_dir());
        assert_eq!(not_ours(&root), before);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn most_common_alpha() {
        let img = Rgba { w: 3, h: 1, px: vec![0, 0, 0, 10, 0, 0, 0, 200, 0, 0, 0, 200] };
        assert_eq!(common_alpha(&img), 200);
    }

    #[test]
    fn skin_names() {
        assert_eq!(skin_id("Blue #7"), "lt_blue_7");
        assert_eq!(skin_id("  Été — Racing!! "), "lt_t_racing");
        assert_eq!(skin_id("###"), "lt_livery");
    }

    /// The real thing, on a copy: LAPTRACE_LIVERY_CAR=/path/to/assettocorsa/content/cars/<car>
    /// is copied to a temp dir, a skin is installed there and read back.
    #[test]
    #[ignore]
    fn real_car_copy() {
        let src = PathBuf::from(std::env::var("LAPTRACE_LIVERY_CAR").expect("LAPTRACE_LIVERY_CAR"));
        let car = src.file_name().unwrap().to_string_lossy().into_owned();
        let root = std::env::temp_dir().join(format!("laptrace-livery-real-{}", std::process::id()));
        let dst = root.join("content/cars").join(&car);
        let _ = std::fs::remove_dir_all(&root);
        fn copy(a: &Path, b: &Path) {
            std::fs::create_dir_all(b).unwrap();
            for e in std::fs::read_dir(a).unwrap().flatten() {
                if e.path().is_dir() {
                    copy(&e.path(), &b.join(e.file_name()));
                } else {
                    std::fs::copy(e.path(), b.join(e.file_name())).unwrap();
                }
            }
        }
        copy(&src, &dst);
        let i = car_info(&root, &car).unwrap();
        let tex = i.textures.iter().find(|t| Some(&t.name) == i.livery.as_ref()).unwrap();
        eprintln!("{car}: model {} preview {} paint {} {}x{}", i.model, i.preview, tex.name, tex.w, tex.h);
        let m = liverykn5::parse(&std::fs::read(dst.join(&i.preview)).unwrap(), true).unwrap();
        eprintln!("mesh bytes {}", mesh_bytes(&m).len());
        let base = &i.skins[0].id;
        let paint = texture(&root, &car, base, &tex.name).unwrap();
        let body = upload(serde_json::json!({ "base": base, "texture": tex.name, "name": "laptrace test", "compress": false }), &paint);
        let done = install(&root, &car, &parse_upload(&body).unwrap(), &bk(&root)).unwrap();
        let back = liverydds::decode(&std::fs::read(dst.join("skins").join(&done.id).join(&tex.name)).unwrap()).unwrap();
        assert_eq!((back.w, back.h), (paint.w, paint.h));
        let a = common_alpha(&paint);
        assert!(back.px.chunks_exact(4).zip(paint.px.chunks_exact(4)).all(|(b, p)| b[..3] == p[..3] && b[3] == a));
        eprintln!("alpha {a}");
        eprintln!("installed {} ({} files)", done.id, done.files.len());
        let _ = std::fs::remove_dir_all(root);
    }
}
