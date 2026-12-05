//! Pictures for the ACC and AC Rally launcher cards.
//!
//! ACC's own pictures cannot be read: its pak index is encrypted, and laptrace
//! does not decrypt. AC Rally's car pictures can (unencrypted IoStore; carpics.rs
//! reads them and adds them, and matched screenshots, as `Index::pics`, which
//! the page shows after the user's own and before the photo). The cards get, in order:
//! 1. the user's own picture: an upload, or a frame from one of their own
//!    screen recordings of that car or track (video.rs), stored next to the
//!    database in `launchpics/<game>/`;
//! 2. a Wikimedia Commons photo of the real car or place, shipped with the
//!    site (web/public/launchpics, credits in its content.json; the hand-made
//!    map id → Commons file is web/public/launchpics/map.json, fetched by
//!    tools/launchpics-fetch.py). The page shows those; this module does not;
//! 3. the route the user drove, drawn from their own recorded laps (x/z);
//! 4. a plain card the page draws.
//!
//! Keys: `track:<acc id>`, `car:<acc id>`, `car:<rally folder>`,
//! `stage:<rally stage id>`, `location:<rally location>` (a recorded stage
//! whose cut cannot be told from its name).

use crate::{rallylaunch, recorder, store, video};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const GAMES: [&str; 2] = ["acc", "rally"];
/// Width of a stored own picture.
const OWN_W: u32 = 960;
const QUALITY: u8 = 84;
const MAX_UPLOAD: usize = 40 << 20;
/// Points kept in a route outline.
const ROUTE_POINTS: usize = 240;
/// The outline's box (the card picture is 16:9).
const VIEW_W: f32 = 160.0;
const VIEW_H: f32 = 90.0;
const PAD: f32 = 8.0;

// ------------------------------------------------------------------ keys (pure, tested)

/// One recorded player lap, as far as pictures care.
#[derive(Clone, Debug, PartialEq)]
pub struct LapRow {
    pub id: i64,
    pub track: String,
    pub car: String,
    pub lap_ms: i64,
    pub recorded_at: i64,
    /// Valid timed lap in a session not excluded (preferred for the outline;
    /// any other lap still draws the line when there is nothing better).
    pub clean: bool,
}

/// The card keys one recorded lap belongs to.
pub fn keys_for(game: &str, lap: &LapRow, rally: &rallylaunch::Catalogue) -> Vec<String> {
    match game {
        "acc" => vec![format!("track:{}", lap.track.to_lowercase()), format!("car:{}", lap.car.to_lowercase())],
        "rally" => {
            let mut k = Vec::new();
            if let Some(s) = rallylaunch::match_stage(&lap.track, &rally.stages) {
                k.push(format!("stage:{}", s.id));
            } else if let Some(l) = rallylaunch::match_location(&lap.track) {
                k.push(format!("location:{}", l.0.unwrap_or(l.3)));
            }
            if let Some(c) = rallylaunch::match_car(&lap.car, &rally.cars) {
                k.push(format!("car:{}", c.id));
            }
            k
        }
        _ => Vec::new(),
    }
}

/// Whether a key names a place (gets a route) or a car.
fn is_place(key: &str) -> bool {
    key.starts_with("track:") || key.starts_with("stage:") || key.starts_with("location:")
}

/// A key the page may send: a known prefix and a short printable id.
pub fn valid_key(key: &str) -> bool {
    let Some((kind, id)) = key.split_once(':') else { return false };
    matches!(kind, "track" | "car" | "stage" | "location") && !id.is_empty() && id.len() <= 120 && id.chars().all(|c| c.is_ascii_alphanumeric() || "_-./ ".contains(c)) && !id.contains("..")
}

/// File name of an own picture: the key in hex, so any id maps to one safe name.
pub fn file_name(key: &str) -> String {
    key.bytes().map(|b| format!("{b:02x}")).collect::<String>() + ".jpg"
}

pub fn key_of_file(name: &str) -> Option<String> {
    let hex = name.strip_suffix(".jpg")?;
    if hex.len() % 2 != 0 {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok()).collect();
    String::from_utf8(bytes?).ok()
}

/// The lap whose line draws a place: the fastest clean lap, else the newest.
pub fn route_lap<'a>(laps: &[&'a LapRow]) -> Option<&'a LapRow> {
    laps.iter().filter(|l| l.clean).min_by_key(|l| (l.lap_ms, l.id)).or_else(|| laps.iter().max_by_key(|l| l.recorded_at)).copied()
}

/// An SVG path ("M…L…", optionally closed) of the x/z line fitted into the
/// 160×90 box, x right and z down (AC's world is left-handed: +z is down the
/// screen). None for a line too short to draw.
pub fn route_path(x: &[f32], z: &[f32], closed: bool) -> Option<String> {
    let pts: Vec<(f32, f32)> = x.iter().zip(z).map(|(&a, &b)| (a, b)).filter(|(a, b)| a.is_finite() && b.is_finite() && (*a != 0.0 || *b != 0.0)).collect();
    if pts.len() < 8 {
        return None;
    }
    let (mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for &(a, b) in &pts {
        x0 = x0.min(a);
        x1 = x1.max(a);
        z0 = z0.min(b);
        z1 = z1.max(b);
    }
    let (w, h) = (x1 - x0, z1 - z0);
    if w.max(h) < 50.0 {
        return None;
    }
    let s = ((VIEW_W - 2.0 * PAD) / w.max(1e-3)).min((VIEW_H - 2.0 * PAD) / h.max(1e-3));
    let (ox, oz) = ((VIEW_W - w * s) / 2.0, (VIEW_H - h * s) / 2.0);
    let step = (pts.len() as f32 / ROUTE_POINTS as f32).max(1.0);
    let mut out = String::new();
    let mut i = 0.0f32;
    let mut last = None;
    while (i as usize) < pts.len() {
        let (a, b) = pts[i as usize];
        let p = (ox + (a - x0) * s, oz + (b - z0) * s);
        let txt = format!("{:.1} {:.1}", p.0, p.1);
        if last.as_ref() != Some(&txt) {
            out.push_str(if out.is_empty() { "M" } else { "L" });
            out.push_str(&txt);
            last = Some(txt);
        }
        i += step;
    }
    if closed {
        out.push('Z');
    }
    Some(out)
}

/// A circuit's lap ends where it starts; a rally stage does not.
fn closes(game: &str) -> bool {
    game == "acc"
}

// ------------------------------------------------------------------ data

fn player_laps(conn: &Connection, game: &str) -> Vec<LapRow> {
    let Ok(mut st) = conn.prepare(
        "SELECT id, track, car, lap_ms, recorded_at, valid = 1 AND kind = 'timed' AND excluded = 0 FROM laps
          WHERE game = ?1 AND source = 'player'",
    ) else {
        return Vec::new();
    };
    st.query_map([game], |r| Ok(LapRow { id: r.get(0)?, track: r.get(1)?, car: r.get(2)?, lap_ms: r.get(3)?, recorded_at: r.get(4)?, clean: r.get::<_, i64>(5)? != 0 }))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

fn rally_catalogue(game: &str) -> rallylaunch::Catalogue {
    if game == "rally" {
        rallylaunch::catalogue(&rallylaunch::find_root())
    } else {
        rallylaunch::Catalogue::default()
    }
}

fn own_dir(db: &Path, game: &str) -> PathBuf {
    db.parent().map(Path::to_path_buf).unwrap_or_default().join("launchpics").join(game)
}

/// Own pictures: key → version (file time, ms) for cache busting.
fn own_list(dir: &Path) -> BTreeMap<String, u64> {
    let Ok(rd) = std::fs::read_dir(dir) else { return BTreeMap::new() };
    rd.flatten()
        .filter_map(|e| {
            let key = key_of_file(&e.file_name().to_string_lossy())?;
            let t = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
            Some((key, t))
        })
        .collect()
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Index {
    /// Place key → outline path in a 160×90 box.
    pub routes: BTreeMap<String, String>,
    /// Key → version of the user's own picture.
    pub own: BTreeMap<String, u64>,
    /// Keys with a screen recording a frame can come from.
    pub frames: Vec<String>,
    /// Key → the game's own car picture or a matched screenshot (carpics.rs).
    pub pics: BTreeMap<String, String>,
}

fn index(db: &Path, game: &str) -> Index {
    let mut out = Index { own: own_list(&own_dir(db, game)), pics: crate::carpics::card_pics(db, game), ..Index::default() };
    let Ok(conn) = store::open(db) else { return out };
    let laps = player_laps(&conn, game);
    let cat = rally_catalogue(game);
    let mut by_key: BTreeMap<String, Vec<&LapRow>> = BTreeMap::new();
    for l in &laps {
        for k in keys_for(game, l, &cat) {
            by_key.entry(k).or_default().push(l);
        }
    }
    let _ = video::create_table(&conn);
    let recs = video::list(&conn).unwrap_or_default();
    for (k, ls) in &by_key {
        if ls.iter().any(|l| video::find_for_lap(&recs, l.recorded_at - l.lap_ms, l.recorded_at).is_some()) {
            out.frames.push(k.clone());
        }
        if !is_place(k) {
            continue;
        }
        let Some(lap) = route_lap(ls) else { continue };
        let blob: Option<Vec<u8>> = conn.query_row("SELECT samples FROM laps WHERE id = ?1", [lap.id], |r| r.get(0)).ok();
        let cols = blob.map(|b| recorder::decode_columns(&b)).unwrap_or_default();
        let (xi, zi) = (recorder::FIELDS.iter().position(|f| *f == "x").unwrap_or(8), recorder::FIELDS.iter().position(|f| *f == "z").unwrap_or(10));
        if let (Some(x), Some(z)) = (cols.get(xi), cols.get(zi)) {
            if let Some(p) = route_path(x, z, closes(game)) {
                out.routes.insert(k.clone(), p);
            }
        }
    }
    out
}

/// Decode, shrink to OWN_W wide (never enlarge), encode as JPEG.
pub fn to_jpeg(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|_| "Not a JPEG or PNG picture.".to_string())?;
    let img = if img.width() > OWN_W { img.thumbnail(OWN_W, u32::MAX) } else { img };
    let rgb = img.to_rgb8();
    let (w, h) = (u16::try_from(rgb.width()).map_err(|e| e.to_string())?, u16::try_from(rgb.height()).map_err(|e| e.to_string())?);
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, QUALITY).encode(rgb.as_raw(), w, h, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    Ok(out)
}

fn save_own(db: &Path, game: &str, key: &str, bytes: &[u8]) -> Result<u64, String> {
    let jpg = to_jpeg(bytes)?;
    let dir = own_dir(db, game);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(file_name(key));
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, &jpg).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| e.to_string())?;
    Ok(own_list(&dir).get(key).copied().unwrap_or(0))
}

/// A frame from the user's newest recording of `key`: 40 % into the newest
/// lap that a recording holds.
fn grab_frame(db: &Path, game: &str, key: &str) -> Result<Vec<u8>, String> {
    let conn = store::open(db).map_err(|e| e.to_string())?;
    let cat = rally_catalogue(game);
    let mut laps: Vec<LapRow> = player_laps(&conn, game).into_iter().filter(|l| keys_for(game, l, &cat).iter().any(|k| k == key)).collect();
    laps.sort_by_key(|l| std::cmp::Reverse(l.recorded_at));
    video::create_table(&conn).map_err(|e| e.to_string())?;
    let recs = video::list(&conn).map_err(|e| e.to_string())?;
    let (lap, rec) = laps
        .iter()
        .find_map(|l| video::find_for_lap(&recs, l.recorded_at - l.lap_ms, l.recorded_at).map(|r| (l, r)))
        .ok_or("No screen recording of it yet.")?;
    let at = video::video_time_s(rec, lap.recorded_at - lap.lap_ms) + lap.lap_ms as f64 * 0.4 / 1000.0;
    let out = std::process::Command::new(crate::clips::ffmpeg_bin())
        .args(["-v", "error", "-ss", &format!("{:.2}", at.max(0.0)), "-i", &rec.path, "-frames:v", "1", "-vf", &format!("scale={OWN_W}:-2"), "-f", "image2", "-c:v", "mjpeg", "pipe:1"])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("could not run ffmpeg: {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("ffmpeg made no frame").to_string());
    }
    Ok(out.stdout)
}

// ------------------------------------------------------------------ http

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/launchpics/{game}", get(index_http))
        .route("/api/launchpics/{game}/own", get(own_http).put(put_http).delete(delete_http).layer(DefaultBodyLimit::max(MAX_UPLOAD)))
        .route("/api/launchpics/{game}/frame", post(frame_http))
}

type Err = (StatusCode, String);

#[derive(Deserialize)]
struct KeyQ {
    key: String,
}

fn check(game: &str, key: Option<&str>) -> Result<(), Err> {
    if !GAMES.contains(&game) {
        return Err((StatusCode::NOT_FOUND, "no such game".into()));
    }
    if key.is_some_and(|k| !valid_key(k)) {
        return Err((StatusCode::BAD_REQUEST, "bad key".into()));
    }
    Ok(())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, Err> + Send + 'static) -> Result<T, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

async fn index_http(State(app): State<crate::Shared>, UrlPath(game): UrlPath<String>) -> Result<Json<Index>, Err> {
    check(&game, None)?;
    let db = app.db_path.clone();
    blocking(move || Ok(Json(index(&db, &game)))).await
}

async fn own_http(State(app): State<crate::Shared>, UrlPath(game): UrlPath<String>, Query(q): Query<KeyQ>) -> Result<impl IntoResponse, Err> {
    check(&game, Some(&q.key))?;
    let file = own_dir(&app.db_path, &game).join(file_name(&q.key));
    let b = tokio::fs::read(file).await.map_err(|_| (StatusCode::NOT_FOUND, "no picture".into()))?;
    // The page asks with ?v=<version>, so a changed picture has a new URL.
    Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "max-age=31536000, immutable")], b))
}

async fn put_http(State(app): State<crate::Shared>, UrlPath(game): UrlPath<String>, Query(q): Query<KeyQ>, body: Bytes) -> Result<Json<u64>, Err> {
    check(&game, Some(&q.key))?;
    let db = app.db_path.clone();
    blocking(move || save_own(&db, &game, &q.key, &body).map(Json).map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e))).await
}

async fn delete_http(State(app): State<crate::Shared>, UrlPath(game): UrlPath<String>, Query(q): Query<KeyQ>) -> Result<StatusCode, Err> {
    check(&game, Some(&q.key))?;
    let file = own_dir(&app.db_path, &game).join(file_name(&q.key));
    match tokio::fs::remove_file(file).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(StatusCode::NO_CONTENT),
        Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

async fn frame_http(State(app): State<crate::Shared>, UrlPath(game): UrlPath<String>, Query(q): Query<KeyQ>) -> Result<Json<u64>, Err> {
    check(&game, Some(&q.key))?;
    let db = app.db_path.clone();
    blocking(move || {
        let jpg = grab_frame(&db, &game, &q.key).map_err(|e| (StatusCode::NOT_FOUND, e))?;
        save_own(&db, &game, &q.key, &jpg).map(Json).map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e))
    })
    .await
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn lap(id: i64, track: &str, car: &str, ms: i64, at: i64, clean: bool) -> LapRow {
        LapRow { id, track: track.into(), car: car.into(), lap_ms: ms, recorded_at: at, clean }
    }

    #[test]
    fn acc_keys_are_lower_case_ids() {
        let k = keys_for("acc", &lap(1, "Monza", "porsche_992_gt3_r", 1, 1, true), &rallylaunch::Catalogue::default());
        assert_eq!(k, vec!["track:monza", "car:porsche_992_gt3_r"]);
    }

    #[test]
    fn rally_keys_match_the_catalogue() {
        let cat = rallylaunch::catalogue_from(None);
        let k = keys_for("rally", &lap(1, "Sisteron", "Lancia Delta HF Integrale Evo", 1, 1, true), &cat);
        assert!(k.iter().any(|k| k.starts_with("stage:MonteCarloS2Sisteron") || k == "location:MonteCarloS2Sisteron"), "{k:?}");
        assert!(k.contains(&"car:LanciaDeltaIntegraleEvo".to_string()), "{k:?}");
        assert!(keys_for("rally", &lap(1, "Nowhere at all", "Trabant", 1, 1, true), &cat).is_empty());
    }

    #[test]
    fn keys_are_checked() {
        for ok in ["track:spa", "car:porsche_992_gt3_r", "stage:MonteCarloS2Sisteron/C1F", "location:ColCharbonnier", "car:ToyotaCelicaGT-4ST165"] {
            assert!(valid_key(ok), "{ok}");
        }
        for bad in ["spa", "track:", "foo:spa", "track:../../etc", "track:a\u{0}b", &format!("car:{}", "x".repeat(200))] {
            assert!(!valid_key(bad), "{bad}");
        }
    }

    #[test]
    fn file_names_round_trip() {
        for k in ["track:spa", "stage:MonteCarloS2Sisteron/C1F"] {
            let f = file_name(k);
            assert!(f.chars().all(|c| c.is_ascii_hexdigit() || c == '.' || c == 'j' || c == 'p' || c == 'g'));
            assert_eq!(key_of_file(&f).as_deref(), Some(k));
        }
        assert_eq!(key_of_file("nothex.jpg"), None);
        assert_eq!(key_of_file("abc.jpg"), None);
    }

    #[test]
    fn the_fastest_clean_lap_draws_the_route() {
        let a = lap(1, "t", "c", 100_000, 10, true);
        let b = lap(2, "t", "c", 90_000, 20, false);
        let c = lap(3, "t", "c", 95_000, 30, true);
        assert_eq!(route_lap(&[&a, &b, &c]).map(|l| l.id), Some(3));
        assert_eq!(route_lap(&[&b]).map(|l| l.id), Some(2));
        assert_eq!(route_lap(&[]), None);
    }

    #[test]
    fn route_fits_the_box_with_z_down() {
        // A square, 1 km a side, driven x+ then z+ (down the screen).
        let mut x = Vec::new();
        let mut z = Vec::new();
        for i in 0..100 {
            let t = i as f32 * 40.0;
            let (a, b) = match t as i32 / 1000 {
                0 => (t, 0.0),
                1 => (1000.0, t - 1000.0),
                2 => (3000.0 - t, 1000.0),
                _ => (0.0, 4000.0 - t),
            };
            x.push(a + 500.0);
            z.push(b - 200.0);
        }
        let p = route_path(&x, &z, true).unwrap();
        assert!(p.starts_with('M') && p.ends_with('Z'));
        let nums: Vec<f32> = p.trim_end_matches('Z').split(['M', 'L', ' ']).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap()).collect();
        let (xs, zs): (Vec<f32>, Vec<f32>) = nums.chunks(2).map(|c| (c[0], c[1])).unzip();
        let (xmin, xmax) = (xs.iter().cloned().fold(f32::MAX, f32::min), xs.iter().cloned().fold(f32::MIN, f32::max));
        let (zmin, zmax) = (zs.iter().cloned().fold(f32::MAX, f32::min), zs.iter().cloned().fold(f32::MIN, f32::max));
        assert!(xmin >= PAD - 0.1 && xmax <= VIEW_W - PAD + 0.1 && zmin >= PAD - 0.1 && zmax <= VIEW_H - PAD + 0.1);
        // Square stays square, centred.
        assert!(((xmax - xmin) - (zmax - zmin)).abs() < 0.5);
        assert!(((xmin + xmax) / 2.0 - VIEW_W / 2.0).abs() < 0.5);
        // Second leg goes down the screen: z grows.
        assert!(zs[30] > zs[10]);
    }

    #[test]
    fn short_or_empty_lines_have_no_route() {
        assert_eq!(route_path(&[0.0; 4], &[0.0; 4], true), None);
        assert_eq!(route_path(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0], &[1.0; 9], false), None);
        let x: Vec<f32> = (0..500).map(|i| i as f32).collect();
        let z = vec![5.0; 500];
        let p = route_path(&x, &z, false).unwrap();
        assert!(!p.ends_with('Z'));
        assert!(p.matches('L').count() <= ROUTE_POINTS);
    }

    #[test]
    fn own_pictures_are_stored_as_small_jpegs() {
        let dir = std::env::temp_dir().join(format!("launchpics-test-{}", std::process::id()));
        let db = dir.join("x.db");
        std::fs::create_dir_all(&dir).unwrap();
        let mut png = Vec::new();
        image::RgbImage::from_pixel(2000, 1000, image::Rgb([200, 30, 30])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let v = save_own(&db, "acc", "track:spa", &png).unwrap();
        assert!(v > 0);
        let list = own_list(&own_dir(&db, "acc"));
        assert_eq!(list.keys().collect::<Vec<_>>(), vec!["track:spa"]);
        let jpg = std::fs::read(own_dir(&db, "acc").join(file_name("track:spa"))).unwrap();
        let img = image::load_from_memory(&jpg).unwrap();
        assert_eq!((img.width(), img.height()), (OWN_W, OWN_W / 2));
        assert!(save_own(&db, "acc", "track:spa", b"not a picture").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
