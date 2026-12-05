//! AC EVO liveries, colours and number (#322 phase 6, #/livery/evo).
//!
//! EVO's paint shop has no pictures: it saves each car the player paints as a
//! plain-protobuf file, `ProfileData/<profile>/OpenData/SavedCars/<car>_<guid>.
//! carfinalstatewithconsumable` under Saved Games/ACE (experiment of
//! 2026-12-04, docs/livery-editor.md "EVO"). Field map, build 25170311:
//!
//! ```text
//! 2 car { 1 .car path, 2 .actor path,
//!         10 visual { 1 mech preset, 2 visual preset,
//!                     3|4 material { 1 name, 2 { 1 .material path,
//!                                               2|3|4 channel { 1 colour {1 R, 2 G, 3 B: f32, linear},
//!                                                               2..6 f32 finish values,
//!                                                               10 preset colour path, 20 {} } } },
//!                     100 visual GUID (also the thumbnail's name), 101 the same GUID as 2 x u64 },
//!         20 rims { same material entries as 10 }, 30 parts, 52 this saved car's GUID,
//!         74 race number }
//! ```
//!
//! The colour floats are linear, not sRGB: the 296's green G = 0.787412 is
//! sRGB 0.9 and the default grey 0.005981 is sRGB 0.07, both within one ulp.
//! What finish values 2..6 mean is not known (the 296 picker wrote 3 = 0.3,
//! 4 = 0.6), so they are shown by field number only.
//!
//! Edits go through `pb::exact` at every level touched, so everything we do
//! not change is written back byte for byte, field order included. Only
//! existing saved cars are edited: a new one would need guid_map and garage
//! entries, which we never touch. Saving refuses while EVO runs and first
//! copies the file to laptrace's data folder (`evoliv-backups/<ms>/`).

use crate::evolaunch::pb::{self, Field, Val};
use axum::extract::{Path as UrlPath, State};
use axum::http::{header, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const EXT: &str = "carfinalstatewithconsumable";
/// The visual (body) and rim groups inside field 2.
pub const GROUPS: [u32; 2] = [10, 20];
const NUMBER: u32 = 74;
const NUMBER_MAX: u64 = 999;

// ------------------------------------------------------------------ reading

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    /// 2, 3 or 4 in the material entry.
    pub slot: u32,
    /// Linear RGB; absent fields read as 0. None when the channel uses a preset colour.
    pub rgb: Option<[f32; 3]>,
    /// The preset colour's file stem (`ferrari_rim_grigio_matte`), when set.
    pub preset: Option<String>,
    /// Other float fields (field number, value), in file order.
    pub finish: Vec<(u32, f32)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    /// 10 body, 20 rims.
    pub group: u32,
    /// Position of the entry among the group's fields: its address for an edit.
    pub at: usize,
    pub name: String,
    pub material: String,
    pub channels: Vec<Channel>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SavedCar {
    /// `<profile>/<file name>`: the id edits address.
    pub id: String,
    /// Car folder (`ks_ferrari_296_gt3`).
    pub car: String,
    pub name: String,
    /// Race number; None: the file has none.
    pub number: Option<u64>,
    /// The visual GUID: the thumbnail's name.
    pub visual: Option<String>,
    pub thumb: bool,
    pub materials: Vec<Material>,
}

fn f32_of(v: &Val) -> Option<f32> {
    match v {
        Val::I32(b) => Some(f32::from_le_bytes(*b)),
        _ => None,
    }
}

/// `content\cars\ks_ferrari_296_gt3\…` -> `ks_ferrari_296_gt3`.
pub fn car_folder(path: &str) -> Option<String> {
    let mut it = path.split('\\');
    while let Some(p) = it.next() {
        if p.eq_ignore_ascii_case("cars") {
            return it.next().filter(|s| !s.is_empty()).map(str::to_string);
        }
    }
    None
}

/// `ks_ferrari_296_gt3` -> "Ferrari 296 GT3" (when the content tables are not cached).
pub fn pretty(folder: &str) -> String {
    folder
        .strip_prefix("ks_")
        .unwrap_or(folder)
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            if w.chars().any(|c| c.is_ascii_digit()) {
                w.to_uppercase()
            } else {
                let mut c = w.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

fn stem(path: &str) -> String {
    let f = path.rsplit('\\').next().unwrap_or_default();
    f.rsplit_once('.').map_or(f, |x| x.0).to_string()
}

fn channel(slot: u32, b: &[u8]) -> Option<Channel> {
    let f = pb::parse(b)?;
    let preset = pb::string(&f, 10).map(|p| stem(&p));
    let rgb = if preset.is_some() {
        None
    } else {
        let c = pb::bytes(&f, 1).and_then(pb::parse).unwrap_or_default();
        let ch = |n| pb::get(&c, n).and_then(f32_of).unwrap_or(0.0);
        Some([ch(1), ch(2), ch(3)])
    };
    let finish = f.iter().filter(|x| x.num != 1).filter_map(|x| Some((x.num, f32_of(&x.val)?))).collect();
    Some(Channel { slot, rgb, preset, finish })
}

fn materials(group: u32, visual: &[Field]) -> Vec<Material> {
    let mut out = Vec::new();
    for (at, f) in visual.iter().enumerate() {
        let (3 | 4, Val::Len(b)) = (f.num, &f.val) else { continue };
        let Some(m) = pb::parse(b) else { continue };
        let name = pb::string(&m, 1).unwrap_or_default();
        let Some(body) = pb::bytes(&m, 2).and_then(pb::parse) else { continue };
        let channels: Vec<Channel> = body.iter().filter(|x| (2..=4).contains(&x.num)).filter_map(|x| channel(x.num, pb::bytes(std::slice::from_ref(x), x.num)?)).collect();
        if channels.is_empty() {
            continue;
        }
        out.push(Material { group, at, name, material: stem(&pb::string(&body, 1).unwrap_or_default()), channels });
    }
    out
}

/// Read a saved car. None unless the file re-encodes byte-exact (then we could not write it safely).
pub fn read(id: &str, b: &[u8]) -> Option<SavedCar> {
    let top = pb::exact(b)?;
    let car = pb::exact(pb::bytes(&top, 2)?)?;
    let folder = pb::string(&car, 2).or_else(|| pb::string(&car, 1)).and_then(|p| car_folder(&p)).unwrap_or_default();
    let mut mats = Vec::new();
    let mut visual = None;
    for g in GROUPS {
        if let Some(v) = pb::bytes(&car, g).and_then(pb::parse) {
            if g == 10 {
                visual = pb::string(&v, 100);
            }
            mats.extend(materials(g, &v));
        }
    }
    Some(SavedCar { id: id.into(), name: pretty(&folder), car: folder, number: pb::uint(&car, NUMBER), visual, thumb: false, materials: mats })
}

// ------------------------------------------------------------------ writing

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ChannelEdit {
    pub group: u32,
    pub at: usize,
    /// The material's name, checked against the file so a stale page cannot edit the wrong entry.
    pub name: String,
    pub slot: u32,
    /// Linear RGB, 0..1.
    pub rgb: Option<[f32; 3]>,
    /// Finish values to change; only fields already in the file.
    #[serde(default)]
    pub finish: Vec<(u32, f32)>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Edit {
    pub id: String,
    pub number: Option<u64>,
    #[serde(default)]
    pub channels: Vec<ChannelEdit>,
}

/// Run `f` on the parsed Len field at index `at` (field number `num`) and write it back.
fn edit_at(fs: &mut [Field], at: usize, num: u32, f: impl FnOnce(&mut Vec<Field>) -> Result<(), String>) -> Result<(), String> {
    let field = fs.get_mut(at).filter(|x| x.num == num).ok_or_else(|| format!("field {num} not found"))?;
    let Val::Len(b) = &mut field.val else { return Err(format!("field {num} is not a message")) };
    let mut inner = pb::exact(b).ok_or_else(|| format!("field {num} does not re-encode exactly"))?;
    f(&mut inner)?;
    *b = pb::encode(&inner);
    Ok(())
}

/// The first field `num`.
fn edit_first(fs: &mut [Field], num: u32, f: impl FnOnce(&mut Vec<Field>) -> Result<(), String>) -> Result<(), String> {
    let at = fs.iter().position(|x| x.num == num).ok_or_else(|| format!("field {num} not found"))?;
    edit_at(fs, at, num, f)
}

/// Set a float field, leaving the bytes alone when the value is the same, and
/// not adding a field for 0 (protobuf's default, which EVO itself omits).
fn set_f32(fs: &mut Vec<Field>, num: u32, v: f32) {
    let old = pb::get(fs, num).and_then(f32_of);
    if old.map(f32::to_bits) == Some(v.to_bits()) || (old.is_none() && v == 0.0) {
        return;
    }
    pb::set(fs, num, Val::I32(v.to_le_bytes()));
}

fn unit(v: f32) -> Result<f32, String> {
    if v.is_finite() && (0.0..=1.0).contains(&v) {
        Ok(v)
    } else {
        Err(format!("{v} is not a value from 0 to 1"))
    }
}

fn apply_channel(car: &mut [Field], e: &ChannelEdit) -> Result<(), String> {
    if !GROUPS.contains(&e.group) || !(2..=4).contains(&e.slot) {
        return Err("unknown colour".into());
    }
    edit_first(car, e.group, |visual| {
        let num = visual.get(e.at).map(|x| x.num).filter(|n| *n == 3 || *n == 4).ok_or("material not found")?;
        edit_at(visual, e.at, num, |m| {
            if pb::string(m, 1).unwrap_or_default() != e.name {
                return Err(format!("the file changed: {} is not at that place any more; reload", e.name));
            }
            edit_first(m, 2, |body| {
                edit_first(body, e.slot, |ch| {
                    for (n, v) in &e.finish {
                        if *n == 1 || *n == 10 || *n == 20 || pb::get(ch, *n).and_then(f32_of).is_none() {
                            return Err(format!("finish field {n} is not in this colour"));
                        }
                        set_f32(ch, *n, unit(*v)?);
                    }
                    let Some(rgb) = e.rgb else { return Ok(()) };
                    if pb::get(ch, 10).is_some() {
                        return Err(format!("{} uses a preset colour; laptrace does not replace presets", e.name));
                    }
                    let rgb = [unit(rgb[0])?, unit(rgb[1])?, unit(rgb[2])?];
                    if pb::get(ch, 1).is_none() {
                        pb::set(ch, 1, Val::Len(Vec::new()));
                    }
                    edit_first(ch, 1, |c| {
                        for (i, v) in rgb.iter().enumerate() {
                            set_f32(c, i as u32 + 1, *v);
                        }
                        Ok(())
                    })
                })
            })
        })
    })
}

/// Apply an edit to a saved car's bytes. Unchanged values leave their bytes alone.
pub fn apply(b: &[u8], e: &Edit) -> Result<Vec<u8>, String> {
    let mut top = pb::exact(b).ok_or("this file is not one laptrace can write back exactly")?;
    edit_first(&mut top, 2, |car| {
        for c in &e.channels {
            apply_channel(car, c)?;
        }
        if let Some(n) = e.number {
            if n > NUMBER_MAX {
                return Err(format!("race number {n}: 0 to {NUMBER_MAX}"));
            }
            if pb::uint(car, NUMBER) != Some(n) && !(n == 0 && pb::get(car, NUMBER).is_none()) {
                pb::set(car, NUMBER, Val::Varint(n));
            }
        }
        Ok(())
    })?;
    let out = pb::encode(&top);
    read("", &out).ok_or("the edited file does not read back")?;
    Ok(out)
}

// ------------------------------------------------------------------ disk

pub struct Dirs {
    /// Saved Games/ACE.
    pub saved: PathBuf,
    pub backups: PathBuf,
}

impl Dirs {
    pub fn new(db_path: &Path) -> Dirs {
        let data = db_path.parent().map(Path::to_path_buf).unwrap_or_default();
        Dirs { saved: crate::evomods::Paths::from_env().saved, backups: data.join("evoliv-backups") }
    }
}

/// Every saved car file, as (id, path), sorted.
pub fn files(saved: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for p in std::fs::read_dir(saved.join("ProfileData")).into_iter().flatten().flatten() {
        let profile = p.file_name().to_string_lossy().to_string();
        for f in std::fs::read_dir(p.path().join("OpenData/SavedCars")).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if name.ends_with(&format!(".{EXT}")) && f.path().is_file() {
                out.push((format!("{profile}/{name}"), f.path()));
            }
        }
    }
    out.sort();
    out
}

fn thumb_base(saved: &Path, guid: &str) -> Option<PathBuf> {
    let ok = guid.len() == 36 && guid.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    ok.then(|| saved.join("SavedCars/Thumbnails").join(guid))
}

/// The paint shop's thumbnail (512 x 512 RGBA8) as a JPEG.
pub fn thumbnail(saved: &Path, guid: &str) -> Option<Vec<u8>> {
    let base = thumb_base(saved, guid)?;
    let h = crate::evoimages::header(&std::fs::read(base.with_extension("texture")).ok()?)?;
    if h.format != crate::evoimages::FORMAT_RGBA8 || h.width > 4096 || h.height > 4096 || !h.decodable(0) {
        return None;
    }
    let (off, len) = h.range(0);
    let mips = std::fs::read(base.with_extension("texturemips")).ok()?;
    let img = crate::evoimages::decode(&h, 0, mips.get(off as usize..off as usize + len)?)?;
    crate::evoimages::jpeg(&img, 85)
}

pub fn list(saved: &Path, names: &dyn Fn(&str) -> Option<String>) -> Vec<SavedCar> {
    files(saved)
        .into_iter()
        .filter_map(|(id, p)| {
            let mut c = read(&id, &std::fs::read(p).ok()?)?;
            if let Some(n) = names(&c.car) {
                c.name = n;
            }
            c.thumb = c.visual.as_deref().and_then(|g| thumb_base(saved, g)).is_some_and(|b| b.with_extension("texturemips").is_file());
            Some(c)
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct Saved {
    pub backup: String,
    pub car: SavedCar,
}

/// Write an edit in place: refuse while EVO runs, back the file up, then write atomically.
pub fn save(d: &Dirs, e: &Edit, running: bool) -> Result<Saved, String> {
    if running {
        return Err("EVO is running. Close it first: it keeps its saved cars in memory and would write over the change.".into());
    }
    let (id, path) = files(&d.saved).into_iter().find(|(id, _)| *id == e.id).ok_or_else(|| format!("no saved car {}", e.id))?;
    let old = std::fs::read(&path).map_err(|e| e.to_string())?;
    let new = apply(&old, e)?;
    let mut ts = crate::evolaunch::now_ms();
    while d.backups.join(ts.to_string()).exists() {
        ts += 1;
    }
    let to = d.backups.join(ts.to_string()).join(&id);
    std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| format!("backup: {e}"))?;
    std::fs::copy(&path, &to).map_err(|e| format!("backup: {e}"))?;
    if new != old {
        let tmp = path.with_extension("laptrace-tmp");
        std::fs::write(&tmp, &new).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    }
    let mut car = read(&id, &new).ok_or("the written file does not read back")?;
    car.thumb = car.visual.as_deref().and_then(|g| thumb_base(&d.saved, g)).is_some_and(|b| b.with_extension("texturemips").is_file());
    Ok(Saved { backup: to.display().to_string(), car })
}

// ------------------------------------------------------------------ http

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/evoliv", get(list_http))
        .route("/api/evoliv/save", post(save_http))
        .route("/api/evoliv/thumb/{guid}", get(thumb_http))
}

type Err = (StatusCode, String);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::CONFLICT, e.to_string()))?.map_err(|e| (StatusCode::CONFLICT, e))
}

#[derive(Serialize)]
struct Status {
    saved: String,
    cars: Vec<SavedCar>,
    running: bool,
}

async fn list_http(State(app): State<crate::Shared>) -> Result<Json<Status>, Err> {
    blocking(move || {
        let d = Dirs::new(&app.db_path);
        let content = crate::evocontent::load(&app.db_path);
        let names = |car: &str| content.cars.iter().find(|c| c.id.eq_ignore_ascii_case(car)).map(|c| c.name.clone()).filter(|n| !n.is_empty());
        Ok(Status { cars: list(&d.saved, &names), saved: d.saved.display().to_string(), running: crate::evolaunch::evo_running() })
    })
    .await
    .map(Json)
}

async fn save_http(State(app): State<crate::Shared>, Json(e): Json<Edit>) -> Result<Json<Saved>, Err> {
    blocking(move || save(&Dirs::new(&app.db_path), &e, crate::evolaunch::evo_running())).await.map(Json)
}

async fn thumb_http(State(app): State<crate::Shared>, UrlPath(guid): UrlPath<String>) -> Result<([(header::HeaderName, &'static str); 2], Vec<u8>), Err> {
    blocking(move || thumbnail(&Dirs::new(&app.db_path).saved, &guid).ok_or_else(|| "no thumbnail".into()))
        .await
        .map(|b| ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "no-store")], b))
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    const F296: &str = "ks_ferrari_296_gt3_4d112cbe-c196-08e6-4c66-73fb10d1d58d.carfinalstatewithconsumable";
    const ABARTH: &str = "ks_abarth_695_biposto_4897e621-6076-28c2-70d4-cc332c74e4ad.carfinalstatewithconsumable";

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/evo/savedcars").join(name)).unwrap()
    }

    fn srgb_to_linear(s: f32) -> f32 {
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    }

    /// (offset, old, new) for every differing byte, and the length change.
    fn diff(a: &[u8], b: &[u8]) -> (Vec<(usize, u8, u8)>, isize) {
        let d = a.iter().zip(b).enumerate().filter(|(_, (x, y))| x != y).map(|(i, (x, y))| (i, *x, *y)).collect();
        (d, b.len() as isize - a.len() as isize)
    }

    #[test]
    fn real_files_round_trip_byte_exact() {
        for n in [F296, ABARTH] {
            let b = fixture(n);
            assert_eq!(pb::encode(&pb::exact(&b).unwrap()), b);
            assert_eq!(apply(&b, &Edit::default()).unwrap(), b, "{n}: an empty edit changes nothing");
            let c = read("p/x", &b).unwrap();
            // Writing back every value as read changes nothing either.
            let e = Edit {
                number: c.number,
                channels: c.materials.iter().flat_map(|m| m.channels.iter().map(|ch| ChannelEdit { group: m.group, at: m.at, name: m.name.clone(), slot: ch.slot, rgb: ch.rgb, finish: ch.finish.clone() })).collect(),
                ..Edit::default()
            };
            assert_eq!(apply(&b, &e).unwrap(), b, "{n}: rewriting the same values");
        }
    }

    #[test]
    fn reads_the_296_green_and_42() {
        let c = read("p/x", &fixture(F296)).unwrap();
        assert_eq!(c.car, "ks_ferrari_296_gt3");
        assert_eq!(c.name, "Ferrari 296 GT3");
        assert_eq!(c.number, Some(42));
        assert_eq!(c.visual.as_deref(), Some("407df269-8a7c-1b9b-f7f0-e402e67eba97"));
        let skin = c.materials.iter().find(|m| m.name == "EXT SKIN DESIGN").unwrap();
        assert_eq!((skin.group, skin.material.as_str()), (10, "EXT_SKIN_DESIGN_PRES"));
        let main = &skin.channels[0];
        assert_eq!(main.slot, 2);
        let [r, g, b] = main.rgb.unwrap();
        assert_eq!((r, b), (0.0, 0.0));
        // Linear: what the paint shop's sRGB 0.9 green becomes (one ulp off EVO's own conversion).
        assert!((g - srgb_to_linear(0.9)).abs() < 1e-6, "{g}");
        assert_eq!(main.finish, vec![(3, 0.3), (4, 0.6)]);
        // The default grey of channels 3 and 4 is sRGB 0.07.
        assert!((skin.channels[1].rgb.unwrap()[0] - srgb_to_linear(0.07)).abs() < 1e-6);
        // Rims: one preset colour, read only.
        let rim = c.materials.iter().find(|m| m.group == 20 && m.name == "RIM").unwrap();
        assert_eq!(rim.channels[0].preset.as_deref(), Some("ferrari_rim_grigio_matte"));
        assert_eq!(rim.channels[0].rgb, None);
        // The abarth has no number at all.
        assert_eq!(read("p/x", &fixture(ABARTH)).unwrap().number, None);
    }

    fn blue7(c: &SavedCar) -> Edit {
        let skin = c.materials.iter().find(|m| m.name == "EXT SKIN DESIGN").unwrap();
        Edit { id: c.id.clone(), number: Some(7), channels: vec![ChannelEdit { group: 10, at: skin.at, name: skin.name.clone(), slot: 2, rgb: Some([0.0, 0.0, 0.8]), finish: vec![] }] }
    }

    #[test]
    fn number_edit_changes_only_its_byte() {
        let b = fixture(F296);
        let e = Edit { number: Some(7), ..Edit::default() };
        let out = apply(&b, &e).unwrap();
        let (d, grow) = diff(&b, &out);
        println!("number 42 -> 7: {d:?}");
        assert_eq!((d, grow), (vec![(b.len() - 1, 42, 7)], 0));
        assert_eq!(read("", &out).unwrap().number, Some(7));
    }

    #[test]
    fn colour_edit_changes_only_its_bytes() {
        let b = fixture(F296);
        let c = read("p/x", &b).unwrap();
        // Same-size change: green 0.787 -> 0.5 (G is present, R/B stay absent).
        let skin = c.materials.iter().find(|m| m.name == "EXT SKIN DESIGN").unwrap();
        let e = Edit { channels: vec![ChannelEdit { group: 10, at: skin.at, name: skin.name.clone(), slot: 2, rgb: Some([0.0, 0.5, 0.0]), finish: vec![(3, 0.9)] }], ..Edit::default() };
        let out = apply(&b, &e).unwrap();
        let (d, grow) = diff(&b, &out);
        println!("green 0.787 -> 0.5, finish 3 0.3 -> 0.9: {d:?}");
        assert_eq!(grow, 0);
        // Only the 4 bytes of G and the 4 of finish 3 may differ.
        let g_at = b.windows(4).position(|w| w == [0xdb, 0x93, 0x49, 0x3f]).unwrap();
        let f_at = b.windows(4).position(|w| w == 0.3f32.to_le_bytes()).unwrap();
        assert!(d.iter().all(|(i, _, _)| (g_at..g_at + 4).contains(i) || (f_at..f_at + 4).contains(i)), "{d:?}");
        let m = read("", &out).unwrap();
        let ch = &m.materials.iter().find(|m| m.name == "EXT SKIN DESIGN").unwrap().channels[0];
        assert_eq!((ch.rgb, ch.finish.clone()), (Some([0.0, 0.5, 0.0]), vec![(3, 0.9), (4, 0.6)]));
    }

    #[test]
    fn blue_and_7_adds_the_blue_field_and_nothing_else() {
        let b = fixture(F296);
        let c = read("p/x", &b).unwrap();
        let out = apply(&b, &blue7(&c)).unwrap();
        let (_, grow) = diff(&b, &out);
        // G becomes 0 (kept as an explicit 0), B is a new 5-byte field.
        assert_eq!(grow, 5);
        let back = read("p/x", &out).unwrap();
        assert_eq!(back.number, Some(7));
        let ch = &back.materials.iter().find(|m| m.name == "EXT SKIN DESIGN").unwrap().channels[0];
        assert_eq!(ch.rgb, Some([0.0, 0.0, 0.8]));
        // Everything else reads the same.
        let mut want = c.clone();
        let mut got = back.clone();
        for x in [&mut want, &mut got] {
            x.number = None;
            x.materials.retain(|m| m.name != "EXT SKIN DESIGN");
        }
        assert_eq!(want, got);
        // The bytes before the visual group and after it are untouched (lengths aside).
        assert_eq!(&b[..15], &out[..15]);
        let tail_old = &b[b.len() - 60..b.len() - 1];
        let tail_new = &out[out.len() - 60..out.len() - 1];
        assert_eq!(tail_old, tail_new);
    }

    #[test]
    fn number_is_added_where_protobuf_puts_it() {
        let b = fixture(ABARTH);
        let out = apply(&b, &Edit { number: Some(12), ..Edit::default() }).unwrap();
        assert_eq!(read("", &out).unwrap().number, Some(12));
        assert_eq!(&out[out.len() - 3..], &[0xd0, 0x04, 12], "field 74 varint at the end, after field 70");
        // 0 on a car without a number adds nothing.
        assert_eq!(apply(&b, &Edit { number: Some(0), ..Edit::default() }).unwrap(), b);
    }

    #[test]
    fn refuses_bad_edits() {
        let b = fixture(F296);
        let c = read("p/x", &b).unwrap();
        let rim = c.materials.iter().find(|m| m.name == "RIM").unwrap();
        let preset = Edit { channels: vec![ChannelEdit { group: 20, at: rim.at, name: "RIM".into(), slot: 2, rgb: Some([1.0, 0.0, 0.0]), finish: vec![] }], ..Edit::default() };
        assert!(apply(&b, &preset).unwrap_err().contains("preset"));
        let mut stale = blue7(&c);
        stale.channels[0].name = "EXT BANNER 1".into();
        assert!(apply(&b, &stale).unwrap_err().contains("reload"));
        let mut range = blue7(&c);
        range.channels[0].rgb = Some([2.0, 0.0, 0.0]);
        assert!(apply(&b, &range).is_err());
        assert!(apply(&b, &Edit { number: Some(1000), ..Edit::default() }).is_err());
        let mut newfin = blue7(&c);
        newfin.channels[0].finish = vec![(5, 0.1)];
        assert!(apply(&b, &newfin).unwrap_err().contains("not in this colour"));
        assert!(apply(b"\x08", &Edit::default()).is_err());
    }

    fn scratch(tag: &str) -> (PathBuf, Dirs, String) {
        let root = std::env::temp_dir().join(format!("laptrace-evoliv-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("ACE/ProfileData/prof/OpenData/SavedCars");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(F296), fixture(F296)).unwrap();
        let d = Dirs { saved: root.join("ACE"), backups: root.join("data/evoliv-backups") };
        (root, d, format!("prof/{F296}"))
    }

    #[test]
    fn refuses_while_evo_runs_and_writes_nothing() {
        let (root, d, id) = scratch("running");
        let c = read(&id, &fixture(F296)).unwrap();
        let err = save(&d, &blue7(&c), true).unwrap_err();
        assert!(err.contains("EVO is running"), "{err}");
        assert_eq!(std::fs::read(d.saved.join("ProfileData/prof/OpenData/SavedCars").join(F296)).unwrap(), fixture(F296));
        assert!(!d.backups.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn save_backs_up_then_writes_in_place() {
        let (root, d, id) = scratch("save");
        let names = |_: &str| None;
        let listed = list(&d.saved, &names);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id);
        assert!(!listed[0].thumb);
        let s = save(&d, &blue7(&listed[0]), false).unwrap();
        assert_eq!(std::fs::read(&s.backup).unwrap(), fixture(F296));
        let now = std::fs::read(d.saved.join("ProfileData/prof/OpenData/SavedCars").join(F296)).unwrap();
        assert_eq!(read(&id, &now).unwrap().number, Some(7));
        assert_eq!(s.car.number, Some(7));
        // Nothing else appeared in the folder (no temp file left).
        assert_eq!(std::fs::read_dir(d.saved.join("ProfileData/prof/OpenData/SavedCars")).unwrap().count(), 1);
        assert!(save(&d, &Edit { id: "prof/../../x".into(), ..Edit::default() }, false).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn thumbnail_decodes_rgba8() {
        let (root, d, _) = scratch("thumb");
        let t = d.saved.join("SavedCars/Thumbnails");
        std::fs::create_dir_all(&t).unwrap();
        let g = "407df269-8a7c-1b9b-f7f0-e402e67eba97";
        // The real header (512 x 512, 1 mip, format 3) and a flat green picture.
        std::fs::write(t.join(format!("{g}.texture")), fixture("thumb-rgba8.texture")).unwrap();
        std::fs::write(t.join(format!("{g}.texturemips")), [0u8, 200, 0, 255].repeat(512 * 512)).unwrap();
        let j = thumbnail(&d.saved, g).unwrap();
        assert_eq!(&j[..2], &[0xFF, 0xD8]);
        assert!(thumbnail(&d.saved, "../../etc/passwd").is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn names() {
        assert_eq!(pretty("ks_abarth_695_biposto"), "Abarth 695 Biposto");
        assert_eq!(car_folder("content\\cars\\ks_bmw_m4_gt3\\x.actor").as_deref(), Some("ks_bmw_m4_gt3"));
    }
}
