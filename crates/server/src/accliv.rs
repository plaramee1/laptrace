//! ACC custom liveries (docs/livery-editor.md, "ACC"): the livery editor's
//! ACC mode writes a livery ACC loads from its Documents folder:
//!
//! ```text
//! Documents/Assetto Corsa Competizione/Customs/
//!   Cars/lt_<name>.json        the car: model, colours, materials, number, customSkinName
//!   Liveries/lt_<name>/
//!     decals.png  sponsors.png   RGBA, 2048x2048 (or 4096)
//!     decals.json sponsors.json  their material (roughness, clear coat, metallic)
//!     laptrace-acc-livery.json   marks the livery as ours and keeps the project
//! ```
//!
//! What this rests on, read from a real install (read-only):
//! - a car file ACC wrote (`testdata/acc/customs/car.real.json`): UTF-16LE
//!   without a BOM, 4-space indent, LF, no final newline, the keys in
//!   [`CAR_KEYS`] order. [`car_json`] writes exactly that shape.
//! - the strings of ACC's exe: `decals.png`, `decals.json`, `sponsors.png`,
//!   `sponsors.json` next to each other, `customSkinName`, the
//!   `Stickers{BaseRoughness,ClearCoat,ClearCoatRoughness,Metallic}`
//!   material parameters, and an image loader that resizes the PNG, makes
//!   mips and saves a BC7 `.dds` beside it ("LoadAndCompress", "SaveToDDS").
//!   Those DDS caches are why an update deletes every `.dds` in the folder:
//!   otherwise ACC keeps showing the old picture.
//!
//! Safety, as for AC skins: only folders named `lt_*`, real folders holding
//! the marker, and car files named `lt_*.json` that the marker names, are
//! ever written, moved or read back. A new livery never overwrites anything
//! (`_2`, `_3` ...). Update and delete move the old one to laptrace's own
//! `livery-backups/acc/` beside the database, never inside the game.
//!
//! UV templates (the guide layer) are the user's own download from Kunos and
//! stay in laptrace's data folder (`acc-templates/<carModel>.<ext>`), never
//! in the game folder or the repo.

use crate::acclaunch::{self, Enc};
use crate::livery::{safe, skin_id};
use crate::liveryskins;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, State};
use axum::http::{header, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const MARKER: &str = "laptrace-acc-livery.json";
const DOCS_ENV: &str = "LAPTRACE_ACC_DOCS";
const MAX_UPLOAD: usize = 160 << 20;
const MAX_TEMPLATE: usize = 64 << 20;

/// The car file's keys, in the order ACC writes them.
pub const CAR_KEYS: [&str; 30] = [
    "carGuid", "teamGuid", "raceNumber", "raceNumberPadding", "auxLightKey", "auxLightColor", "skinTemplateKey", "skinColor1Id", "skinColor2Id", "skinColor3Id",
    "sponsorId", "skinMaterialType1", "skinMaterialType2", "skinMaterialType3", "rimColor1Id", "rimColor2Id", "rimMaterialType1", "rimMaterialType2", "teamName", "nationality",
    "displayName", "competitorName", "competitorNationality", "teamTemplateKey", "carModelType", "cupCategory", "licenseType", "useEnduranceKit", "customSkinName", "bannerTemplateKey",
];
const STRING_KEYS: [&str; 4] = ["teamName", "displayName", "competitorName", "customSkinName"];

/// The values of the car file, by key. Missing keys take ACC's own defaults
/// (those of the car file ACC wrote).
pub type CarFields = serde_json::Map<String, Value>;

fn default_of(key: &str) -> Value {
    match key {
        k if STRING_KEYS.contains(&k) => Value::from(""),
        "auxLightColor" | "skinColor1Id" => Value::from(341),
        "skinTemplateKey" => Value::from(100),
        "skinColor2Id" | "rimColor1Id" => Value::from(1),
        "skinColor3Id" => Value::from(243),
        "rimColor2Id" => Value::from(340),
        "rimMaterialType1" => Value::from(2),
        "rimMaterialType2" | "useEnduranceKit" => Value::from(1),
        _ => Value::from(0),
    }
}

/// The car file's text, in ACC's own layout (before encoding).
pub fn car_text(f: &CarFields) -> String {
    let mut s = String::from("{\n");
    for (i, k) in CAR_KEYS.iter().enumerate() {
        let v = f.get(*k).cloned().unwrap_or_else(|| default_of(k));
        let v = if STRING_KEYS.contains(k) {
            Value::from(v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()))
        } else {
            Value::from(v.as_f64().map_or(0, |n| n.round() as i64))
        };
        s.push_str(&format!("    \"{k}\": {v}{}\n", if i + 1 < CAR_KEYS.len() { "," } else { "" }));
    }
    s.push('}');
    s
}

/// The car file's bytes as ACC writes them: UTF-16LE, no BOM.
pub fn car_json(f: &CarFields) -> Vec<u8> {
    acclaunch::encode(&car_text(f), Enc::Utf16)
}

/// The material of decals.png or sponsors.png. Field names follow ACC's
/// `Stickers*` material parameters, lower camel case as its JSON files use.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Material {
    pub base_roughness: f64,
    pub clear_coat: f64,
    pub clear_coat_roughness: f64,
    pub metallic: f64,
}

impl Material {
    fn text(&self) -> String {
        let c = |v: f64| v.clamp(0.0, 1.0);
        format!(
            "{{\n    \"baseRoughness\": {},\n    \"clearCoat\": {},\n    \"clearCoatRoughness\": {},\n    \"metallic\": {}\n}}\n",
            c(self.base_roughness), c(self.clear_coat), c(self.clear_coat_roughness), c(self.metallic)
        )
    }
}

impl Default for Material {
    fn default() -> Self {
        Material { base_roughness: 0.4, clear_coat: 1.0, clear_coat_roughness: 0.04, metallic: 0.0 }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub name: String,
    #[serde(default)]
    pub car: CarFields,
    #[serde(default)]
    pub decals_material: Material,
    #[serde(default)]
    pub sponsors_material: Material,
    /// The editor's project (layers, settings), kept in the marker for reopening.
    #[serde(default)]
    pub project: Value,
    /// Write over this livery of ours instead of making a new one.
    #[serde(default)]
    pub update: Option<String>,
}

pub struct Upload {
    pub meta: Meta,
    pub decals: Vec<u8>,
    pub sponsors: Vec<u8>,
}

/// `ACL1`, then three parts, each a u32 LE length and its bytes: the meta
/// JSON, decals.png, sponsors.png.
pub fn parse_upload(b: &[u8]) -> Result<Upload, String> {
    let rest = b.strip_prefix(b"ACL1").ok_or("not an ACC livery upload")?;
    let mut parts = Vec::new();
    let mut i = 0;
    while parts.len() < 3 {
        let n = rest.get(i..i + 4).ok_or("upload cut short")?;
        let n = u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize;
        parts.push(rest.get(i + 4..i + 4 + n).ok_or("upload cut short")?.to_vec());
        i += 4 + n;
    }
    let meta: Meta = serde_json::from_slice(&parts[0]).map_err(|e| format!("livery settings: {e}"))?;
    Ok(Upload { meta, sponsors: parts.pop().unwrap(), decals: parts.pop().unwrap() })
}

/// A PNG ACC can take: square, 1024, 2048 or 4096.
pub fn check_png(b: &[u8], what: &str) -> Result<u32, String> {
    if !b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(format!("{what} is not a PNG"));
    }
    let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(b), image::ImageFormat::Png).into_dimensions().map_err(|e| format!("{what}: {e}"))?;
    if w != h || ![1024, 2048, 4096].contains(&w) {
        return Err(format!("{what} is {w}x{h}: ACC takes a square 2048 (or 1024/4096) picture"));
    }
    Ok(w)
}

// ------------------------------------------------------------------ files

/// `Customs` in ACC's Documents folder.
pub fn customs_dir() -> Option<PathBuf> {
    crate::setupwrite::steam_documents(DOCS_ENV, acclaunch::APP_ID, "Assetto Corsa Competizione").map(|d| d.join("Customs"))
}

pub fn backups_dir(db: &Path) -> PathBuf {
    liveryskins::backups_dir(db)
}

fn templates_dir(db: &Path) -> PathBuf {
    db.parent().unwrap_or(Path::new(".")).join("acc-templates")
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Marker {
    laptrace: u32,
    car_file: String,
    #[serde(default)]
    project: Value,
}

/// The folder of one of our liveries and its marker, or why it is not one.
pub fn ours(customs: &Path, id: &str) -> Result<(PathBuf, Value), String> {
    let d = customs.join("Liveries").join(id);
    let real_dir = std::fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir());
    let not = || format!("{id} is not a livery laptrace made: it is left alone.");
    if !safe(id) || !id.starts_with("lt_") || !real_dir {
        return Err(not());
    }
    let m = std::fs::read(d.join(MARKER)).map_err(|_| not())?;
    let m: Value = serde_json::from_slice(&m).map_err(|_| not())?;
    Ok((d, m))
}

/// The car file our marker names, if it is one of ours (an `lt_*.json`, a real file).
fn our_car_file(customs: &Path, marker: &Value) -> Option<PathBuf> {
    let f = marker.get("car_file")?.as_str()?;
    let p = customs.join("Cars").join(f);
    let real = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file());
    (safe(f) && f.starts_with("lt_") && f.ends_with(".json") && real).then_some(p)
}

#[derive(Clone, Debug, Serialize)]
pub struct Installed {
    pub id: String,
    pub car_file: String,
    pub files: Vec<String>,
    pub backup: Option<String>,
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

fn write(p: &Path, b: &[u8]) -> Result<(), String> {
    std::fs::write(p, b).map_err(|e| format!("{}: {e}", p.display()))
}

/// A new file, never over an existing one.
fn create_new(p: &Path, b: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    f.write_all(b).map_err(|e| format!("{}: {e}", p.display()))
}

/// Install a livery: a new `lt_` folder and car file, or (with `update`) over one of ours.
pub fn install(customs: &Path, u: &Upload, backups: &Path) -> Result<Installed, String> {
    if !customs.is_dir() {
        return Err("ACC's Customs folder does not exist yet: start ACC once and open the livery menu.".into());
    }
    check_png(&u.decals, "decals.png")?;
    check_png(&u.sponsors, "sponsors.png")?;
    let model = u.meta.car.get("carModelType").and_then(Value::as_u64).ok_or("no car picked")?;
    if !acclaunch::CARS.iter().any(|r| u64::from(r.0) == model) {
        return Err(format!("{model} is not an ACC car model laptrace knows"));
    }
    let livs = customs.join("Liveries");
    let cars = customs.join("Cars");
    std::fs::create_dir_all(&livs).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&cars).map_err(|e| e.to_string())?;

    // which folder and car file
    let (id, car_file, old) = match &u.meta.update {
        Some(id) => {
            let (dir, marker) = ours(customs, id)?;
            let car = match our_car_file(customs, &marker) {
                Some(p) => p.file_name().unwrap().to_string_lossy().into_owned(),
                None if std::fs::symlink_metadata(cars.join(format!("{id}.json"))).is_ok() => return Err(format!("{id}.json is not a car file laptrace made: it is left alone.")),
                None => format!("{id}.json"),
            };
            (id.clone(), car, Some(dir))
        }
        None => {
            if !u.meta.name.chars().any(|c| c.is_ascii_alphanumeric()) {
                return Err("Give the livery a name (letters or digits).".into());
            }
            let stem = skin_id(&u.meta.name);
            let mut n = 1;
            loop {
                let id = if n == 1 { stem.clone() } else { format!("{stem}_{n}") };
                let car = format!("{id}.json");
                if !livs.join(&id).exists() && !cars.join(&car).exists() && std::fs::symlink_metadata(livs.join(&id)).is_err() {
                    break (id, car, None);
                }
                n += 1;
            }
        }
    };
    // the car file may only be one we made (named in our marker), or a new one
    let car_path = cars.join(&car_file);
    if std::fs::symlink_metadata(&car_path).is_ok() && old.is_none() {
        return Err(format!("{car_file} exists: it is left alone."));
    }

    // write the new folder beside, hidden, then put it in place in one rename
    let tmp = livs.join(format!(".lt_tmp_{}", now_ms()));
    std::fs::create_dir(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let marker = Marker { laptrace: 1, car_file: car_file.clone(), project: u.meta.project.clone() };
    let res = (|| {
        write(&tmp.join("decals.png"), &u.decals)?;
        write(&tmp.join("sponsors.png"), &u.sponsors)?;
        write(&tmp.join("decals.json"), u.meta.decals_material.text().as_bytes())?;
        write(&tmp.join("sponsors.json"), u.meta.sponsors_material.text().as_bytes())?;
        write(&tmp.join(MARKER), &serde_json::to_vec_pretty(&marker).unwrap())
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }

    let mut fields = u.meta.car.clone();
    fields.insert("customSkinName".into(), Value::from(id.clone()));
    let car_bytes = car_json(&fields);

    let mut backup = None;
    if let Some(dir) = old {
        // the old folder (and its DDS caches) and car file go to the backups
        let to = match liveryskins::backup(&dir, backups, "acc", &id) {
            Ok(to) => to,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&tmp);
                return Err(e);
            }
        };
        if car_path.is_file() {
            let _ = std::fs::copy(&car_path, to.join(format!("Cars-{car_file}")));
        }
        if let Err(e) = std::fs::rename(&tmp, livs.join(&id)) {
            let _ = liveryskins::restore(&to, &dir);
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(format!("could not put the livery in place: {e}"));
        }
        let ctmp = cars.join(format!(".{car_file}.tmp"));
        write(&ctmp, &car_bytes)?;
        std::fs::rename(&ctmp, &car_path).map_err(|e| e.to_string())?;
        backup = Some(to.display().to_string());
    } else {
        create_new(&car_path, &car_bytes).inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&tmp);
        })?;
        if let Err(e) = std::fs::rename(&tmp, livs.join(&id)) {
            let _ = std::fs::remove_dir_all(&tmp);
            let _ = std::fs::remove_file(&car_path);
            return Err(format!("could not put the livery in place: {e}"));
        }
    }
    // any DDS ACC made from an earlier picture must go (a fresh folder has none)
    let dir = livs.join(&id);
    remove_dds(&dir);
    let mut files: Vec<String> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| format!("Liveries/{id}/{}", e.file_name().to_string_lossy())).collect()).unwrap_or_default();
    files.sort();
    files.push(format!("Cars/{car_file}"));
    Ok(Installed { id, car_file, files, backup })
}

/// Remove ACC's DDS caches (`decals_0.dds`, `sponsors_1.dds`, ...) from one of our folders.
pub fn remove_dds(dir: &Path) -> Vec<String> {
    let mut gone = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.to_ascii_lowercase().ends_with(".dds") && e.file_type().is_ok_and(|t| t.is_file()) && std::fs::remove_file(e.path()).is_ok() {
            gone.push(n);
        }
    }
    gone
}

/// Move one of our liveries and its car file to the backups.
pub fn delete(customs: &Path, id: &str, backups: &Path) -> Result<String, String> {
    let (dir, marker) = ours(customs, id)?;
    let car = our_car_file(customs, &marker);
    let to = liveryskins::backup(&dir, backups, "acc", id)?;
    if let Some(c) = car {
        let n = c.file_name().unwrap().to_string_lossy().into_owned();
        std::fs::copy(&c, to.join(format!("Cars-{n}"))).map_err(|e| e.to_string())?;
        std::fs::remove_file(&c).map_err(|e| e.to_string())?;
    }
    Ok(to.display().to_string())
}

#[derive(Clone, Debug, Serialize)]
pub struct OurLivery {
    pub id: String,
    pub car_file: Option<String>,
    pub model: Option<u64>,
    pub name: String,
}

/// Our liveries in the Customs folder (everything else is not listed).
pub fn list(customs: &Path) -> Vec<OurLivery> {
    let mut out: Vec<OurLivery> = std::fs::read_dir(customs.join("Liveries"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            let (_, m) = ours(customs, &id).ok()?;
            let p = m.get("project");
            Some(OurLivery {
                car_file: our_car_file(customs, &m).map(|p| p.file_name().unwrap().to_string_lossy().into_owned()),
                model: p.and_then(|p| p.get("model")).and_then(Value::as_u64),
                name: p.and_then(|p| p.get("name")).and_then(Value::as_str).unwrap_or(&id).to_string(),
                id,
            })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// The car's own field values from a car file ACC (or we) wrote.
pub fn read_car(b: &[u8]) -> Option<CarFields> {
    let (t, _) = acclaunch::decode(b)?;
    match serde_json::from_str::<Value>(&t).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

// ------------------------------------------------------------------ HTTP

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/accliv", get(status_http))
        .route("/api/accliv/install", post(install_http).layer(DefaultBodyLimit::max(MAX_UPLOAD)))
        .route("/api/accliv/livery/{id}", get(livery_http).delete(delete_http))
        .route("/api/accliv/livery/{id}/{file}", get(livery_file_http))
        .route("/api/accliv/template/{model}", get(template_http).put(put_template_http).delete(delete_template_http).layer(DefaultBodyLimit::max(MAX_TEMPLATE)))
}

type Err = (StatusCode, String);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::CONFLICT, e.to_string()))?.map_err(|e| (StatusCode::CONFLICT, e))
}

fn need_customs() -> Result<PathBuf, String> {
    customs_dir().ok_or_else(|| "ACC's Documents folder does not exist yet: start ACC once.".into())
}

#[derive(Serialize)]
struct Status {
    customs: Option<String>,
    cars: Vec<acclaunch::Car>,
    liveries: Vec<OurLivery>,
    templates: Vec<u32>,
    running: bool,
}

async fn status_http(State(app): State<crate::Shared>) -> Result<Json<Status>, Err> {
    blocking(move || {
        let customs = customs_dir();
        let tdir = templates_dir(&app.db_path);
        let templates = acclaunch::CARS.iter().map(|r| r.0).filter(|m| template_path(&tdir, *m).is_some()).collect();
        Ok(Status {
            liveries: customs.as_deref().map(list).unwrap_or_default(),
            customs: customs.map(|c| c.display().to_string()),
            cars: acclaunch::cars_in(None),
            templates,
            running: acclaunch::acc_running(),
        })
    })
    .await
    .map(Json)
}

async fn install_http(State(app): State<crate::Shared>, body: Bytes) -> Result<Json<Installed>, Err> {
    blocking(move || install(&need_customs()?, &parse_upload(&body)?, &backups_dir(&app.db_path))).await.map(Json)
}

async fn livery_http(UrlPath(id): UrlPath<String>) -> Result<Json<Value>, Err> {
    blocking(move || {
        let c = need_customs()?;
        let (_, m) = ours(&c, &id)?;
        let car = our_car_file(&c, &m).and_then(|p| std::fs::read(p).ok()).and_then(|b| read_car(&b));
        Ok(serde_json::json!({ "id": id, "project": m.get("project"), "car": car }))
    })
    .await
    .map(Json)
}

async fn livery_file_http(UrlPath((id, file)): UrlPath<(String, String)>) -> Result<([(header::HeaderName, &'static str); 2], Vec<u8>), Err> {
    blocking(move || {
        if file != "decals.png" && file != "sponsors.png" {
            return Err("only decals.png and sponsors.png".into());
        }
        let (d, _) = ours(&need_customs()?, &id)?;
        std::fs::read(d.join(&file)).map_err(|e| e.to_string())
    })
    .await
    .map(|b| ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "no-store")], b))
}

async fn delete_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<String>) -> Result<Json<Value>, Err> {
    blocking(move || delete(&need_customs()?, &id, &backups_dir(&app.db_path)).map(|b| serde_json::json!({ "backup": b }))).await.map(Json)
}

const TEMPLATE_EXTS: [(&str, &str); 3] = [("png", "image/png"), ("jpg", "image/jpeg"), ("webp", "image/webp")];

fn template_path(dir: &Path, model: u32) -> Option<(PathBuf, &'static str)> {
    TEMPLATE_EXTS.iter().map(|(e, t)| (dir.join(format!("{model}.{e}")), *t)).find(|(p, _)| p.is_file())
}

fn known_model(model: u32) -> Result<u32, String> {
    acclaunch::CARS.iter().any(|r| r.0 == model).then_some(model).ok_or_else(|| format!("{model} is not an ACC car model laptrace knows"))
}

/// Save a UV template picture for a car (the user's own download), replacing the old one.
pub fn put_template(dir: &Path, model: u32, b: &[u8]) -> Result<(), String> {
    known_model(model)?;
    let ext = if b.starts_with(b"\x89PNG") {
        "png"
    } else if b.starts_with(&[0xFF, 0xD8]) {
        "jpg"
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "webp"
    } else {
        return Err("a template must be a PNG, JPEG or WebP picture (a PSD: save it as PNG first)".into());
    };
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if let Some((old, _)) = template_path(dir, model) {
        let _ = std::fs::remove_file(old);
    }
    write(&dir.join(format!("{model}.{ext}")), b)
}

async fn template_http(State(app): State<crate::Shared>, UrlPath(model): UrlPath<u32>) -> Result<([(header::HeaderName, &'static str); 2], Vec<u8>), Err> {
    blocking(move || {
        let (p, t) = template_path(&templates_dir(&app.db_path), known_model(model)?).ok_or("no template for this car yet")?;
        Ok(([(header::CONTENT_TYPE, t), (header::CACHE_CONTROL, "no-store")], std::fs::read(p).map_err(|e| e.to_string())?))
    })
    .await
}

async fn put_template_http(State(app): State<crate::Shared>, UrlPath(model): UrlPath<u32>, body: Bytes) -> Result<Json<Value>, Err> {
    blocking(move || put_template(&templates_dir(&app.db_path), model, &body).map(|_| serde_json::json!({ "ok": true }))).await.map(Json)
}

async fn delete_template_http(State(app): State<crate::Shared>, UrlPath(model): UrlPath<u32>) -> Result<Json<Value>, Err> {
    blocking(move || {
        if let Some((p, _)) = template_path(&templates_dir(&app.db_path), known_model(model)?) {
            std::fs::remove_file(p).map_err(|e| e.to_string())?;
        }
        Ok(serde_json::json!({ "ok": true }))
    })
    .await
    .map(Json)
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A car file ACC itself wrote (a custom car, no livery).
    const REAL_CAR: &[u8] = include_bytes!("../testdata/acc/customs/car.real.json");

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("laptrace-accliv-{tag}-{}-{}", std::process::id(), now_ms()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Customs/Cars")).unwrap();
        std::fs::create_dir_all(d.join("Customs/Liveries")).unwrap();
        std::fs::create_dir_all(d.join("Customs/Drivers")).unwrap();
        d
    }

    fn png(size: u32, rgba: [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(size, size, image::Rgba(rgba));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn upload(name: &str, update: Option<&str>, colour: u8) -> Upload {
        let mut car = CarFields::new();
        car.insert("carModelType".into(), Value::from(35));
        car.insert("raceNumber".into(), Value::from(77));
        car.insert("skinColor1Id".into(), Value::from(12));
        car.insert("skinMaterialType1".into(), Value::from(4));
        Upload {
            meta: Meta {
                name: name.into(),
                car,
                decals_material: Material::default(),
                sponsors_material: Material { base_roughness: 0.9, clear_coat: 0.0, clear_coat_roughness: 0.9, metallic: 0.0 },
                project: serde_json::json!({ "model": 35, "name": name, "layers": [] }),
                update: update.map(str::to_owned),
            },
            decals: png(2048, [colour, 0, 0, 255]),
            sponsors: png(2048, [0, 0, 0, 0]),
        }
    }

    /// Every file under `d` with a hash of its bytes.
    fn tree(d: &Path) -> BTreeMap<String, u64> {
        use std::hash::{Hash, Hasher};
        let mut m = BTreeMap::new();
        fn walk(base: &Path, d: &Path, m: &mut BTreeMap<String, u64>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(base, &p, m);
                } else {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    std::fs::read(&p).unwrap().hash(&mut h);
                    m.insert(p.strip_prefix(base).unwrap().display().to_string(), h.finish());
                }
            }
        }
        walk(d, d, &mut m);
        m
    }

    #[test]
    fn car_json_is_byte_for_byte_acc_s_own() {
        // read ACC's file, write it back: identical bytes (UTF-16LE, no BOM, layout, key order)
        let fields = read_car(REAL_CAR).unwrap();
        assert_eq!(fields.len(), CAR_KEYS.len());
        assert!(car_json(&fields) == REAL_CAR, "{}", car_text(&fields));
        // ACC's key order, every key present
        let (text, enc) = acclaunch::decode(REAL_CAR).unwrap();
        assert_eq!(enc, Enc::Utf16);
        let order: Vec<&str> = text.lines().filter_map(|l| l.trim().strip_prefix('"')?.split('"').next()).collect();
        assert_eq!(order, CAR_KEYS);
        // with only the car set, the defaults are those of the file ACC wrote
        let mut only = CarFields::new();
        only.insert("carModelType".into(), fields["carModelType"].clone());
        assert!(car_json(&only) == REAL_CAR, "{}", car_text(&only));
    }

    #[test]
    fn car_json_types_follow_acc() {
        let mut f = CarFields::new();
        f.insert("raceNumber".into(), Value::from(7.0));
        f.insert("teamName".into(), Value::from("Team \"Q\""));
        f.insert("customSkinName".into(), Value::from("lt_blue"));
        let t = car_text(&f);
        assert!(t.contains("    \"raceNumber\": 7,\n"));
        assert!(t.contains("    \"teamName\": \"Team \\\"Q\\\"\",\n"));
        assert!(t.contains("    \"customSkinName\": \"lt_blue\",\n"));
        assert!(t.ends_with("\"bannerTemplateKey\": 0\n}"));
    }

    #[test]
    fn install_writes_the_livery_and_a_new_car_file() {
        let d = tmp("install");
        let c = d.join("Customs");
        std::fs::write(c.join("Cars/0-261204-104241.json"), REAL_CAR).unwrap();
        let before = tree(&c);
        let r = install(&c, &upload("Blue #7", None, 200), &d.join("backups")).unwrap();
        assert_eq!(r.id, "lt_blue_7");
        assert_eq!(r.car_file, "lt_blue_7.json");
        let dir = c.join("Liveries/lt_blue_7");
        for f in ["decals.png", "sponsors.png", "decals.json", "sponsors.json", MARKER] {
            assert!(dir.join(f).is_file(), "{f}");
        }
        // the car file: ACC's encoding and keys, customSkinName = the folder
        let b = std::fs::read(c.join("Cars/lt_blue_7.json")).unwrap();
        assert_eq!(acclaunch::decode(&b).unwrap().1, Enc::Utf16);
        let car = read_car(&b).unwrap();
        assert_eq!(car.keys().cloned().collect::<std::collections::BTreeSet<_>>(), CAR_KEYS.iter().map(|k| k.to_string()).collect());
        assert_eq!(car["customSkinName"], "lt_blue_7");
        assert_eq!(car["carModelType"], 35);
        assert_eq!(car["raceNumber"], 77);
        assert_eq!(car["skinMaterialType1"], 4);
        // the material files
        let m: Material = serde_json::from_slice(&std::fs::read(dir.join("sponsors.json")).unwrap()).unwrap();
        assert_eq!(m.base_roughness, 0.9);
        assert_eq!(m.clear_coat, 0.0);
        // nothing else changed
        let after = tree(&c);
        for (k, v) in &before {
            assert_eq!(after.get(k), Some(v), "{k} changed");
        }
        // a second install of the same name never overwrites
        let r2 = install(&c, &upload("Blue #7", None, 100), &d.join("backups")).unwrap();
        assert_eq!(r2.id, "lt_blue_7_2");
        assert_eq!(std::fs::read(dir.join("decals.png")).unwrap(), upload("x", None, 200).decals);
        assert_eq!(list(&c).iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["lt_blue_7", "lt_blue_7_2"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn update_removes_dds_caches_and_keeps_a_backup() {
        let d = tmp("update");
        let c = d.join("Customs");
        let bk = d.join("backups");
        install(&c, &upload("Red", None, 200), &bk).unwrap();
        let dir = c.join("Liveries/lt_red");
        // ACC made its caches from the first pictures
        for f in ["decals_0.dds", "decals_1.dds", "sponsors_0.dds", "sponsors_1.dds"] {
            std::fs::write(dir.join(f), b"DDS old").unwrap();
        }
        let mut u = upload("Red", Some("lt_red"), 50);
        u.meta.car.insert("raceNumber".into(), Value::from(5));
        let r = install(&c, &u, &bk).unwrap();
        assert_eq!(r.id, "lt_red");
        let names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(!names.iter().any(|n| n.ends_with(".dds")), "{names:?}");
        assert_eq!(std::fs::read(dir.join("decals.png")).unwrap(), u.decals);
        assert_eq!(read_car(&std::fs::read(c.join("Cars/lt_red.json")).unwrap()).unwrap()["raceNumber"], 5);
        // the old one, caches and car file included, is in the backups
        let b = PathBuf::from(r.backup.unwrap());
        assert!(b.starts_with(&bk));
        assert!(b.join("decals_0.dds").is_file());
        assert!(b.join("Cars-lt_red.json").is_file());
        assert_eq!(std::fs::read(b.join("decals.png")).unwrap(), upload("x", None, 200).decals);
        // a stray cache is removed by remove_dds too
        std::fs::write(dir.join("decals_0.DDS"), b"x").unwrap();
        assert_eq!(remove_dds(&dir), ["decals_0.DDS"]);
        // delete: to the backups, car file too
        delete(&c, "lt_red", &bk).unwrap();
        assert!(!dir.exists());
        assert!(!c.join("Cars/lt_red.json").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn never_touches_what_laptrace_did_not_make() {
        let d = tmp("refuse");
        let c = d.join("Customs");
        let bk = d.join("backups");
        // ACC's own car, a livery someone else made, an lt_ folder without our marker, an lt_ link to a real livery
        std::fs::write(c.join("Cars/0-261204-104241.json"), REAL_CAR).unwrap();
        std::fs::create_dir_all(c.join("Liveries/team_red")).unwrap();
        std::fs::write(c.join("Liveries/team_red/decals.png"), png(1024, [1, 2, 3, 255])).unwrap();
        std::fs::write(c.join("Liveries/team_red/decals_0.dds"), b"DDS").unwrap();
        std::fs::create_dir_all(c.join("Liveries/lt_fake")).unwrap();
        std::fs::write(c.join("Liveries/lt_fake/decals_0.dds"), b"DDS").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(c.join("Liveries/team_red"), c.join("Liveries/lt_link")).unwrap();
        // an lt_ car file someone else made, in the way of a new one
        std::fs::write(c.join("Cars/lt_taken.json"), b"{}").unwrap();
        let before = tree(&c);

        for id in ["team_red", "lt_fake", "lt_link", "..", "lt_../team_red", "lt_none"] {
            assert!(install(&c, &upload("x", Some(id), 9), &bk).is_err(), "update {id}");
            assert!(delete(&c, id, &bk).is_err(), "delete {id}");
            assert!(ours(&c, id).is_err(), "ours {id}");
        }
        // a marker naming a car file that is not ours: the car file is left alone
        let r = install(&c, &upload("Taken", None, 9), &bk).unwrap();
        assert_eq!(r.id, "lt_taken_2");
        let m = c.join("Liveries/lt_taken_2").join(MARKER);
        std::fs::write(&m, br#"{"laptrace":1,"car_file":"0-261204-104241.json"}"#).unwrap();
        delete(&c, "lt_taken_2", &bk).unwrap();
        assert!(c.join("Cars/0-261204-104241.json").is_file());
        // only ours are listed
        assert!(list(&c).is_empty());
        let after = tree(&c);
        for (k, v) in &before {
            assert_eq!(after.get(k), Some(v), "{k} changed");
        }
        // remains: our lt_taken_2.json (its marker was pointed elsewhere, so delete left it)
        assert_eq!(after.len(), before.len() + 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_bad_uploads() {
        let d = tmp("bad");
        let c = d.join("Customs");
        let mut u = upload("Ok", None, 1);
        u.decals = png(1000, [0, 0, 0, 0]);
        assert!(install(&c, &u, &d).unwrap_err().contains("1000x1000"));
        let mut u = upload("Ok", None, 1);
        u.sponsors = b"GIF89a".to_vec();
        assert!(install(&c, &u, &d).is_err());
        let mut u = upload("Ok", None, 1);
        u.meta.car.insert("carModelType".into(), Value::from(999));
        assert!(install(&c, &u, &d).is_err());
        assert!(install(&c, &upload("!!!", None, 1), &d).is_err());
        assert!(install(&d.join("nope"), &upload("Ok", None, 1), &d).is_err());
        assert!(std::fs::read_dir(c.join("Liveries")).unwrap().next().is_none());
        assert!(std::fs::read_dir(c.join("Cars")).unwrap().next().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn upload_format_round_trips() {
        let meta = br#"{"name":"A","car":{"carModelType":1},"update":"lt_a"}"#;
        let mut b = b"ACL1".to_vec();
        for p in [&meta[..], b"DEC", b"SPONS"] {
            b.extend((p.len() as u32).to_le_bytes());
            b.extend(p);
        }
        let u = parse_upload(&b).unwrap();
        assert_eq!(u.meta.name, "A");
        assert_eq!(u.meta.update.as_deref(), Some("lt_a"));
        assert_eq!(u.decals, b"DEC");
        assert_eq!(u.sponsors, b"SPONS");
        assert_eq!(u.meta.decals_material, Material::default());
        assert!(parse_upload(&b[..b.len() - 1]).is_err());
        assert!(parse_upload(b"LVI1").is_err());
    }

    #[test]
    fn templates_stay_in_laptrace_s_folder() {
        let d = tmp("tpl");
        let t = d.join("acc-templates");
        put_template(&t, 35, &png(64, [9, 9, 9, 255])).unwrap();
        assert_eq!(template_path(&t, 35).unwrap().1, "image/png");
        put_template(&t, 35, &[0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        assert_eq!(template_path(&t, 35).unwrap().1, "image/jpeg");
        assert_eq!(std::fs::read_dir(&t).unwrap().count(), 1);
        assert!(put_template(&t, 35, b"8BPS psd").is_err());
        assert!(put_template(&t, 999, &png(8, [0; 4])).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
