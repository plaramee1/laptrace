//! Page background (#271): a random picture from the user's own game
//! screenshots behind every page, under a dark overlay the page draws.
//!
//! The pictures are read at runtime from the user's folders — AC's `screens`,
//! ACC's and EVO's screenshot folders, Steam's screenshot folders for those
//! app ids, plus any custom folders — and never bundled: game art is not ours
//! to redistribute. Each one is served as a resized JPEG kept in a disk cache
//! next to the database, so a page never downloads a 4K PNG. Read-only on the
//! source folders.

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::routing::{get, put};
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SETTINGS_KEY: &str = "backgrounds";
const EXTENSIONS: [&str; 3] = ["jpg", "jpeg", "png"];
/// Width of the cached copy: enough for a 1440p screen under a blur.
pub const CACHE_W: u32 = 1920;
const QUALITY: u8 = 82;
/// Re-list the folders at most this often.
const RESCAN: Duration = Duration::from_secs(60);
/// Pictures per folder considered (newest first), so a huge folder stays cheap.
const PER_FOLDER: usize = 2000;
/// Source files larger than this are skipped (a 4K PNG is ~25 MB).
const MAX_BYTES: u64 = 80 << 20;

const AC: &str = "244210";
const ACC: &str = "805550";
const EVO: &str = "3058630";

// ------------------------------------------------------------------ settings

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// Overlay opacity, 0.3–0.95.
    pub darkness: f64,
    /// Blur in px, 0–20.
    pub blur: f64,
    /// Look in the games' and Steam's screenshot folders.
    pub game_folders: bool,
    /// Extra folders of the user's own.
    pub folders: Vec<String>,
    /// Prefer pictures whose file name names the car or track last driven.
    pub favour_current: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: true, darkness: 0.78, blur: 6.0, game_folders: true, folders: Vec::new(), favour_current: true }
    }
}

impl Settings {
    fn clamped(mut self) -> Self {
        self.darkness = if self.darkness.is_finite() { self.darkness.clamp(0.3, 0.95) } else { 0.78 };
        self.blur = if self.blur.is_finite() { self.blur.clamp(0.0, 20.0) } else { 6.0 };
        self.folders = self.folders.iter().map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).collect();
        self.folders.dedup();
        self
    }
}

pub fn load(conn: &Connection) -> Settings {
    crate::store::setting(conn, SETTINGS_KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save(conn: &Connection, s: &Settings) -> rusqlite::Result<()> {
    crate::store::set_setting(conn, SETTINGS_KEY, &serde_json::to_string(s).unwrap_or_default())
}

// ------------------------------------------------------------------ folders

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Folder {
    pub label: String,
    pub path: PathBuf,
    /// Steam app id of the game (empty for custom folders).
    #[serde(skip)]
    pub app: &'static str,
    /// Whether the folder was chosen by the user (custom) rather than found.
    pub custom: bool,
}

/// Where each game keeps screenshots, for one Steam library. Through the
/// platform module: inside the Proton prefix on Linux, the real user folders
/// on Windows.
pub fn game_folders_in(library: &Path) -> Vec<Folder> {
    let f = |label: &str, app: &'static str, known: &str, rel: &str| Folder { label: label.into(), path: crate::platform::game_user_dir(library, app, known, rel), app, custom: false };
    vec![
        f("Assetto Corsa", AC, "Documents", "Assetto Corsa/screens"),
        f("ACC", ACC, "Documents", "Assetto Corsa Competizione/Screenshots"),
        f("AC EVO", EVO, "Pictures", "Screenshots"),
        f("AC EVO", EVO, "Documents", "ACE/Screenshots"),
    ]
}

/// Steam's own screenshot folders (F12) for the three games:
/// `<steam>/userdata/<user>/760/remote/<app>/screenshots`.
pub fn steam_folders_in(root: &Path) -> Vec<Folder> {
    let Ok(users) = std::fs::read_dir(root.join("userdata")) else { return Vec::new() };
    let mut out = Vec::new();
    for u in users.flatten() {
        for (label, app) in [("Steam · AC", AC), ("Steam · ACC", ACC), ("Steam · EVO", EVO)] {
            out.push(Folder { label: label.into(), path: u.path().join("760/remote").join(app).join("screenshots"), app, custom: false });
        }
    }
    out
}

/// Every folder to look in. Game folders that exist (else the first expected
/// place, so the page can say where it looked), Steam folders that exist,
/// then the custom ones.
pub fn folders(s: &Settings) -> Vec<Folder> {
    let mut out: Vec<Folder> = Vec::new();
    if s.game_folders {
        let libs = crate::platform::steam_libraries();
        // Each candidate, and whether the game is installed in that library.
        let found: Vec<(Folder, bool)> = libs
            .iter()
            .flat_map(|l| game_folders_in(l).into_iter().map(move |f| {
                let here = l.join(format!("steamapps/appmanifest_{}.acf", f.app)).is_file();
                (f, here)
            }))
            .collect();
        let labels: Vec<String> = found.iter().map(|(f, _)| f.label.clone()).fold(Vec::new(), |mut v, l| {
            if !v.contains(&l) {
                v.push(l);
            }
            v
        });
        for l in labels {
            let mine: Vec<&(Folder, bool)> = found.iter().filter(|(f, _)| f.label == l).collect();
            let present: Vec<Folder> = mine.iter().filter(|(f, _)| f.path.is_dir()).map(|(f, _)| f.clone()).collect();
            if present.is_empty() {
                // Where it would be: in the library the game is installed in.
                let best = mine.iter().find(|(_, here)| *here).or(mine.first());
                out.extend(best.map(|(f, _)| f.clone()));
            } else {
                out.extend(present);
            }
        }
        for r in crate::platform::steam_roots() {
            out.extend(steam_folders_in(&r).into_iter().filter(|f| f.path.is_dir()));
        }
    }
    out.extend(s.folders.iter().map(|p| Folder { label: "Custom".into(), path: PathBuf::from(p), app: "", custom: true }));
    let mut seen: Vec<PathBuf> = Vec::new();
    out.retain(|f| {
        let k = std::fs::canonicalize(&f.path).unwrap_or_else(|_| f.path.clone());
        let fresh = !seen.contains(&k);
        seen.push(k);
        fresh
    });
    out
}

// ------------------------------------------------------------------ pictures

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Hash of path, size and mtime: stable while the file is unchanged.
    pub id: String,
    pub path: PathBuf,
    pub folder: usize,
    /// The file name, lowercased, letters and digits only (for matching).
    pub key: String,
}

pub fn is_picture(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Letters and digits only, lowercased: "ks_laguna_seca" and "Laguna Seca"
/// both become comparable to a file name.
pub fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

pub fn picture_id(path: &Path, bytes: u64, mtime: u64) -> String {
    let mut h = Sha256::new();
    h.update(path.to_string_lossy().as_bytes());
    h.update(bytes.to_le_bytes());
    h.update(mtime.to_le_bytes());
    h.finalize().iter().take(10).map(|b| format!("{b:02x}")).collect()
}

/// The pictures directly inside `dir` (not recursive: Steam keeps its
/// thumbnails in a sub-folder), newest first, at most PER_FOLDER.
pub fn scan_dir(dir: &Path, folder: usize) -> Vec<Picture> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<(u64, Picture)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let m = e.metadata().ok()?;
            if !m.is_file() || !is_picture(&p) || m.len() == 0 || m.len() > MAX_BYTES {
                return None;
            }
            let mt = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            Some((mt, Picture { id: picture_id(&p, m.len(), mt), key: squash(&name), path: p, folder }))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(PER_FOLDER).map(|(_, p)| p).collect()
}

struct Scan {
    at: Instant,
    settings: Settings,
    folders: Vec<Folder>,
    pictures: Vec<Picture>,
}

static SCAN: Mutex<Option<Scan>> = Mutex::new(None);

/// The folders and their pictures, re-listed when older than RESCAN or the
/// settings changed.
fn scanned(s: &Settings, force: bool) -> (Vec<Folder>, Vec<Picture>) {
    let mut g = SCAN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(sc) = g.as_ref() {
        if !force && sc.settings == *s && sc.at.elapsed() < RESCAN {
            return (sc.folders.clone(), sc.pictures.clone());
        }
    }
    let folders = folders(s);
    let pictures: Vec<Picture> = folders.iter().enumerate().flat_map(|(i, f)| scan_dir(&f.path, i)).collect();
    *g = Some(Scan { at: Instant::now(), settings: s.clone(), folders: folders.clone(), pictures: pictures.clone() });
    (folders, pictures)
}

/// Pictures whose name mentions one of `words` (already squashed, at least 4
/// characters so "gp" or "rs" match nothing).
pub fn matching<'a>(pics: &'a [Picture], words: &[String]) -> Vec<&'a Picture> {
    let words: Vec<&String> = words.iter().filter(|w| w.len() >= 4).collect();
    if words.is_empty() {
        return Vec::new();
    }
    pics.iter().filter(|p| words.iter().any(|w| p.key.contains(w.as_str()))).collect()
}

/// A random picture, not `avoid` when there is another. With `favour`
/// pictures, three picks in four come from them.
pub fn pick<'a>(pics: &'a [Picture], favour: &[&'a Picture], avoid: &[String], seed: u64) -> Option<&'a Picture> {
    let mut r = Rng(seed | 1);
    let pool: Vec<&Picture> = if !favour.is_empty() && r.next() % 4 != 0 { favour.to_vec() } else { pics.iter().collect() };
    let fresh: Vec<&Picture> = pool.iter().copied().filter(|p| !avoid.contains(&p.id)).collect();
    let pool = if fresh.is_empty() { pool } else { fresh };
    if pool.is_empty() {
        return None;
    }
    Some(pool[(r.next() % pool.len() as u64) as usize])
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

fn seed() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64)
}

/// Car and track of the last lap the player drove, squashed.
fn current_words(conn: &Connection) -> Vec<String> {
    conn.query_row("SELECT car, track FROM laps WHERE source = 'player' ORDER BY recorded_at DESC LIMIT 1", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map(|(c, t)| vec![squash(&c), squash(&t)])
        .unwrap_or_default()
}

// ------------------------------------------------------------------ cache

pub fn cache_dir(db_path: &Path) -> PathBuf {
    db_path.parent().map(Path::to_path_buf).unwrap_or_default().join("background-cache")
}

/// Decode, shrink to CACHE_W wide (never enlarge) and encode as JPEG.
pub fn resized_jpeg(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let img = if img.width() > CACHE_W {
        let h = (u64::from(img.height()) * u64::from(CACHE_W) / u64::from(img.width())).max(1) as u32;
        img.thumbnail_exact(CACHE_W, h)
    } else {
        img
    };
    let rgb = img.to_rgb8();
    let (w, h) = (u16::try_from(rgb.width()).map_err(|e| e.to_string())?, u16::try_from(rgb.height()).map_err(|e| e.to_string())?);
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, QUALITY).encode(rgb.as_raw(), w, h, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    Ok(out)
}

/// One resize at a time: a burst of page loads must not decode ten 4K PNGs at once.
static RESIZING: Mutex<()> = Mutex::new(());

/// The cached JPEG for `pic`, made on first use. Old entries beyond
/// `keep` files are removed, oldest first.
pub fn cached(dir: &Path, pic: &Picture, keep: usize) -> Result<Vec<u8>, String> {
    let file = dir.join(format!("{}.jpg", pic.id));
    if let Ok(b) = std::fs::read(&file) {
        return Ok(b);
    }
    let _g = RESIZING.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(b) = std::fs::read(&file) {
        return Ok(b);
    }
    let src = std::fs::read(&pic.path).map_err(|e| e.to_string())?;
    let out = resized_jpeg(&src)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{}.tmp", pic.id));
    std::fs::write(&tmp, &out).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| e.to_string())?;
    prune(dir, keep);
    Ok(out)
}

fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut v: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jpg"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if v.len() <= keep {
        return;
    }
    v.sort();
    for (_, p) in v.iter().take(v.len() - keep) {
        let _ = std::fs::remove_file(p);
    }
}

/// Cached copies kept on disk (~300 KB each).
const KEEP: usize = 400;

// ------------------------------------------------------------------ http

type HttpErr = (StatusCode, String);

fn err500<E: std::fmt::Display>(e: E) -> HttpErr {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, HttpErr> + Send + 'static) -> Result<T, HttpErr> {
    tokio::task::spawn_blocking(f).await.map_err(err500)?
}

fn open(db: &Path) -> Result<Connection, HttpErr> {
    crate::store::open(db).map_err(err500)
}

fn folder_json(folders: &[Folder], pics: &[Picture]) -> Vec<Value> {
    folders
        .iter()
        .enumerate()
        .map(|(i, f)| json!({ "label": f.label, "path": f.path, "custom": f.custom, "exists": f.path.is_dir(), "count": pics.iter().filter(|p| p.folder == i).count() }))
        .collect()
}

/// GET /api/backgrounds: settings, folders and how many pictures each has.
async fn status_http(State(app): State<crate::Shared>) -> Result<Json<Value>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let s = load(&open(&db)?);
        let (folders, pics) = scanned(&s, true);
        Ok(Json(json!({ "settings": s, "folders": folder_json(&folders, &pics), "count": pics.len() })))
    })
    .await
}

/// PUT /api/backgrounds/settings
async fn settings_http(State(app): State<crate::Shared>, Json(s): Json<Settings>) -> Result<Json<Value>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let s = s.clamped();
        save(&open(&db)?, &s).map_err(err500)?;
        let (folders, pics) = scanned(&s, true);
        Ok(Json(json!({ "settings": s, "folders": folder_json(&folders, &pics), "count": pics.len() })))
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PickQuery {
    /// Comma-separated ids not to repeat (the ones on screen or preloaded).
    not: String,
}

/// GET /api/backgrounds/pick: the look and one random picture (`url` null
/// when off or there are none — the page keeps its plain background).
async fn pick_http(State(app): State<crate::Shared>, Query(q): Query<PickQuery>) -> Result<Json<Value>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db)?;
        let s = load(&conn);
        let look = json!({ "enabled": s.enabled, "darkness": s.darkness, "blur": s.blur });
        if !s.enabled {
            return Ok(Json(json!({ "look": look, "id": null, "url": null })));
        }
        let (_, pics) = scanned(&s, false);
        let words = if s.favour_current { current_words(&conn) } else { Vec::new() };
        let favour = matching(&pics, &words);
        let avoid: Vec<String> = q.not.split(',').map(str::to_string).filter(|x| !x.is_empty()).collect();
        let p = pick(&pics, &favour, &avoid, seed());
        Ok(Json(json!({
            "look": look,
            "id": p.map(|p| p.id.clone()),
            "url": p.map(|p| format!("/api/backgrounds/img/{}", p.id)),
        })))
    })
    .await
}

/// GET /api/backgrounds/img/{id}: the cached JPEG. Only ids from the scan
/// are served, so no path ever comes from the request.
async fn img_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<String>) -> Result<([(header::HeaderName, &'static str); 2], Vec<u8>), HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let s = load(&open(&db)?);
        let (_, pics) = scanned(&s, false);
        let pic = pics.iter().find(|p| p.id == id).ok_or((StatusCode::NOT_FOUND, "no such picture".into()))?;
        let b = cached(&cache_dir(&db), pic, KEEP).map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e))?;
        // The id changes with the file, so the copy never goes stale.
        Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "max-age=31536000, immutable")], b))
    })
    .await
}

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/backgrounds", get(status_http))
        .route("/api/backgrounds/settings", put(settings_http))
        .route("/api/backgrounds/pick", get(pick_http))
        .route("/api/backgrounds/img/{id}", get(img_http))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("laptrace-bg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A generated picture (a gradient), never a real screenshot.
    fn gradient(w: u32, h: u32) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 128]))
    }

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        gradient(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn pic(id: &str, key: &str) -> Picture {
        Picture { id: id.into(), path: PathBuf::from(format!("/x/{id}.jpg")), folder: 0, key: key.into() }
    }

    #[test]
    fn resize_shrinks_to_cache_width_and_keeps_aspect() {
        let out = resized_jpeg(&png_bytes(3840, 2160)).unwrap();
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!((img.width(), img.height()), (CACHE_W, 1080));
        assert_eq!(&out[..2], &[0xFF, 0xD8], "a JPEG");
    }

    #[test]
    fn resize_never_enlarges() {
        let out = resized_jpeg(&png_bytes(800, 450)).unwrap();
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!((img.width(), img.height()), (800, 450));
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(resized_jpeg(b"not a picture").is_err());
    }

    #[test]
    fn scan_finds_pictures_only_top_level() {
        let d = tmp("scan");
        std::fs::write(d.join("Screenshot_ks_porsche_ks_laguna_seca.png"), png_bytes(64, 36)).unwrap();
        std::fs::write(d.join("b.JPG"), png_bytes(64, 36)).unwrap();
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        std::fs::write(d.join("empty.jpg"), b"").unwrap();
        std::fs::create_dir_all(d.join("thumbnails")).unwrap();
        std::fs::write(d.join("thumbnails/t.jpg"), png_bytes(8, 8)).unwrap();
        let v = scan_dir(&d, 3);
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|p| p.folder == 3 && p.id.len() == 20));
        assert!(v.iter().any(|p| p.key == "screenshotksporschekslagunaseca"));
        assert!(scan_dir(&d.join("missing"), 0).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn id_changes_with_the_file() {
        let p = Path::new("/a/b.jpg");
        assert_eq!(picture_id(p, 10, 5), picture_id(p, 10, 5));
        assert_ne!(picture_id(p, 10, 5), picture_id(p, 11, 5));
        assert_ne!(picture_id(p, 10, 5), picture_id(p, 10, 6));
    }

    #[test]
    fn squash_matches_ids_and_display_names() {
        assert_eq!(squash("ks_laguna_seca"), "kslagunaseca");
        assert_eq!(squash("Ferrari 296 GT3"), "ferrari296gt3");
        let pics = [pic("a", "screenshotksporsche911gt3rskslagunaseca28101261350"), pic("b", "customshowroom1738992118"), pic("c", "ferrari296gt3kyalami")];
        let m = matching(&pics, &[squash("ks_laguna_seca"), squash("ks_porsche_911_gt3_rs")]);
        assert_eq!(m.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["a"]);
        let m = matching(&pics, &[squash("Ferrari 296 GT3"), squash("Kyalami")]);
        assert_eq!(m.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["c"]);
        // Short words ("GP") match nothing rather than everything.
        assert!(matching(&pics, &["gp".into()]).is_empty());
    }

    #[test]
    fn pick_avoids_repeats_and_favours_matches() {
        let pics = [pic("a", "a"), pic("b", "b"), pic("c", "c")];
        for s in 0..200u64 {
            let p = pick(&pics, &[], &["a".into(), "b".into()], s).unwrap();
            assert_eq!(p.id, "c");
        }
        // Only one picture: repeat it rather than show nothing.
        assert_eq!(pick(&pics[..1], &[], &["a".into()], 1).unwrap().id, "a");
        assert!(pick(&[], &[], &[], 1).is_none());
        let fav = [&pics[1]];
        let n = (0..400u64).filter(|s| pick(&pics, &fav, &[], s.wrapping_mul(0x9e37_79b9_7f4a_7c15)).unwrap().id == "b").count();
        assert!(n > 250, "favoured ~3 in 4 plus its share of the rest, got {n}/400");
    }

    #[test]
    fn cache_makes_one_copy_and_prunes() {
        let src = tmp("src");
        let cache = tmp("cache");
        let mut pics = Vec::new();
        for i in 0..3 {
            let p = src.join(format!("{i}.png"));
            std::fs::write(&p, png_bytes(2400, 1350)).unwrap();
            pics.push(Picture { id: format!("id{i}"), path: p, folder: 0, key: String::new() });
        }
        let a = cached(&cache, &pics[0], 2).unwrap();
        assert_eq!(std::fs::read(cache.join("id0.jpg")).unwrap(), a);
        // Second read comes from the cache even if the source is gone.
        std::fs::remove_file(&pics[0].path).unwrap();
        assert_eq!(cached(&cache, &pics[0], 2).unwrap(), a);
        std::thread::sleep(Duration::from_millis(20));
        cached(&cache, &pics[1], 2).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        cached(&cache, &pics[2], 2).unwrap();
        let n = std::fs::read_dir(&cache).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "jpg")).count();
        assert_eq!(n, 2);
        assert!(!cache.join("id0.jpg").exists(), "oldest pruned");
        let _ = std::fs::remove_dir_all(&src);
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn settings_are_clamped_and_stored() {
        let s = Settings { darkness: 2.0, blur: -3.0, folders: vec![" /a ".into(), "".into(), "/a".into()], ..Default::default() }.clamped();
        assert_eq!((s.darkness, s.blur), (0.95, 0.0));
        assert_eq!(s.folders, ["/a"]);
        let d = tmp("db");
        let conn = crate::store::open(&d.join("t.db")).unwrap();
        assert_eq!(load(&conn), Settings::default());
        save(&conn, &s).unwrap();
        assert_eq!(load(&conn), s);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn game_folders_follow_the_platform() {
        let lib = Path::new("/lib");
        let f = game_folders_in(lib);
        assert_eq!(f[0].label, "Assetto Corsa");
        #[cfg(not(windows))]
        assert_eq!(f[0].path, Path::new("/lib/steamapps/compatdata/244210/pfx/drive_c/users/steamuser/Documents/Assetto Corsa/screens"));
        #[cfg(not(windows))]
        assert_eq!(f[2].path, Path::new("/lib/steamapps/compatdata/3058630/pfx/drive_c/users/steamuser/Pictures/Screenshots"));
        let root = tmp("steam");
        std::fs::create_dir_all(root.join("userdata/123/760/remote/244210/screenshots")).unwrap();
        let s = steam_folders_in(&root);
        assert_eq!(s.len(), 3);
        assert!(s[0].path.ends_with("userdata/123/760/remote/244210/screenshots"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_folders_are_listed_once() {
        let d = tmp("custom");
        let s = Settings { game_folders: false, folders: vec![d.display().to_string(), d.display().to_string()], ..Default::default() };
        let f = folders(&s);
        assert_eq!(f.len(), 1);
        assert!(f[0].custom);
        let _ = std::fs::remove_dir_all(&d);
    }
}
