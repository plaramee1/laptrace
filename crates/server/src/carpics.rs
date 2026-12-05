//! Car pictures for AC Rally and ACC (the Cars page and the launcher cards).
//!
//! Where a picture comes from, first that has one:
//! 1. the user's own pick: a cropped screenshot or an upload, stored by
//!    launchpics.rs as `car:<id>` (the launcher cards read the same file);
//! 2. **the game's own car picture** (AC Rally only). AC Rally's IoStore
//!    containers are NOT encrypted (62 of 62: flags Compressed|Indexed, zero
//!    key GUID), only Oodle-compressed, so iostore.rs reads them as they are.
//!    The car select pictures are `Data/UITextures/Cars/T_<name>` (BC7,
//!    2000×972, every mip inline). Decoded once into `<data>/carpics/rally/`,
//!    never committed (game art is not ours to redistribute). ACC's pak index
//!    IS encrypted (`bEncryptedIndex` = 1), so ACC has no game route;
//!    laptrace never decrypts;
//! 3. the newest of the user's screenshots taken while laptrace recorded that
//!    car (game folders, Steam's F12 folders, the desktop's Screenshots folder),
//!    cropped to 16:9 around the centre;
//! 4. the Wikimedia Commons photo (web/public/launchpics), chosen by the page.

use crate::carpage::Info;
use crate::{backgrounds, evoimages, iostore, launchpics, rallylaunch, store};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// AC Rally car folder → the stem of its car-select picture
/// (`Data/UITextures/Cars/T_<stem>`), build 26756580. Porsche 911 ST and
/// Celica GT-Four have no picture of their own in that build.
pub const RALLY_ART: [(&str, &str); 20] = [
    ("AlfaRomeoGiuliaGTA1300Junior", "AlfaRomeoGT1300"),
    ("MiniCooperS1275", "MiniCooper"),
    ("AlpineA110", "AlpineA110"),
    ("AudiQuattro", "AudiQuattro"),
    ("Fiat124Abarth", "Fiat124Abarth"),
    ("Fiat131Abarth", "Fiat121Abarth"),
    ("LanciaFulviaCoupeHF", "LanciaFulvia"),
    ("LanciaStratos", "LanciaStratos"),
    ("LanciaDeltaIntegraleEvo", "LanciaIntegraleDelta"),
    ("SubaruImprezaS3", "SubaruImpresa"),
    ("LanciaDeltaS4", "LanciaDeltaS4"),
    ("LanciaRally037Evo2", "LanciaDelta37"),
    ("LanciaDeltaS4Evo2", "LanciaDeltaS4Evo"),
    ("Peugeot306IIMaxi", "Peugeot306Maxi"),
    ("VWPoloGTI", "VolkswagenPolo"),
    ("HyundaiI20", "Hyundai20"),
    ("SkodaFabiaRS", "SkodaFabia"),
    ("Peugeot208", "Peugeot208"),
    ("CitroenXsara", "CitroenXara"),
    ("Peugeot206", "Peugeot206"),
];
const ART_DIR: &str = "../../../acr/Content/Data/UITextures/Cars/T_";
/// Width of a stored picture (the hero is at most ~640 px wide).
const OUT_W: usize = 960;
const QUALITY: u8 = 86;
/// Width a screenshot is served at for the crop editor.
const SHOT_W: u32 = 1600;
/// A screenshot belongs to a run taken from this long before its first lap…
const BEFORE_MS: i64 = 5 * 60_000;
/// …to this long after its last.
const AFTER_MS: i64 = 3 * 60_000;
/// Laps closer than this are one run.
const RUN_GAP_MS: i64 = 20 * 60_000;
const RESCAN: Duration = Duration::from_secs(60);
/// Screenshots per car offered on its page.
const MAX_SHOTS: usize = 24;

pub const ACC_APP: &str = "805550";
pub const RALLY_APP: &str = "3917090";

/// The game a Steam app id is.
pub fn game_of_app(app: &str) -> Option<&'static str> {
    match app {
        "244210" => Some("ac"),
        ACC_APP => Some("acc"),
        "3058630" => Some("evo"),
        RALLY_APP => Some("rally"),
        _ => None,
    }
}

pub fn art_stem(folder: &str) -> Option<&'static str> {
    RALLY_ART.iter().find(|r| r.0 == folder).map(|r| r.1)
}

/// The launchpics key of a car: rally → its catalogue folder, acc → its id lowercased.
pub fn car_key(game: &str, car: &str, rally: &rallylaunch::Catalogue) -> Option<(String, String)> {
    match game {
        "rally" => rallylaunch::match_car(car, &rally.cars).map(|c| (c.id.clone(), format!("car:{}", c.id))),
        "acc" if !car.is_empty() => Some((car.to_lowercase(), format!("car:{}", car.to_lowercase()))),
        _ => None,
    }
}

// ------------------------------------------------------------------ texture (pure, tested)

/// One cooked UTexture2D's platform data, as far as the picture goes.
#[derive(Debug, PartialEq)]
pub struct Texture<'a> {
    pub format: String,
    /// (width, height, bytes) of every inline mip, largest first.
    pub mips: Vec<(usize, usize, &'a [u8])>,
}

fn i32at(b: &[u8], o: usize) -> Option<i32> {
    b.get(o..o + 4).map(|s| i32::from_le_bytes(s.try_into().unwrap()))
}

/// Bytes of one mip of `format`; None for a format laptrace does not decode.
pub fn mip_bytes(format: &str, w: usize, h: usize) -> Option<usize> {
    let blocks = w.div_ceil(4).max(1) * h.div_ceil(4).max(1);
    match format {
        "PF_DXT1" | "PF_BC4" => Some(blocks * 8),
        "PF_DXT5" | "PF_BC5" | "PF_BC7" => Some(blocks * 16),
        "PF_B8G8R8A8" => Some(w * h * 4),
        _ => None,
    }
}

/// Find FTexturePlatformData in an export (the `.uasset` chunk): SizeX, SizeY,
/// PackedData, then the pixel format as an FString (`PF_BC7`), then
/// FirstMipToSerialize, NumMips and per mip: a bulk-data index, the inline
/// payload, SizeX, SizeY, SizeZ (UE 5.6, as AC Rally cooks it).
pub fn parse_texture(b: &[u8]) -> Result<Texture<'_>, String> {
    let mut from = 0;
    while let Some(rel) = b.get(from..).and_then(|s| s.windows(3).position(|w| w == b"PF_")) {
        let pos = from + rel;
        from = pos + 3;
        if pos < 16 {
            continue;
        }
        let Some(n) = i32at(b, pos - 4) else { continue };
        if !(5..=32).contains(&n) || b.get(pos + n as usize - 1) != Some(&0) {
            continue;
        }
        let format = String::from_utf8_lossy(&b[pos..pos + n as usize - 1]).to_string();
        let (w, h, packed) = (i32at(b, pos - 16).unwrap_or(0), i32at(b, pos - 12).unwrap_or(0), i32at(b, pos - 8).unwrap_or(0) as u32);
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) || packed & 0x3fff_ffff != 1 {
            continue;
        }
        let mut o = pos + n as usize;
        if packed & (1 << 30) != 0 {
            o += 8; // optional data: ExtData, NumMipsInTail
        }
        let (Some(first), Some(count)) = (i32at(b, o), i32at(b, o + 4)) else { continue };
        o += 8;
        if first != 0 || !(1..=16).contains(&count) {
            continue;
        }
        let mut mips = Vec::new();
        for k in 0..count as usize {
            let (mw, mh) = ((w as usize >> k).max(1), (h as usize >> k).max(1));
            let Some(size) = mip_bytes(&format, mw, mh) else { return Err(format!("{format} is not a format laptrace decodes")) };
            let Some(data) = b.get(o + 4..o + 4 + size) else { break };
            let after = o + 4 + size;
            if i32at(b, after) != Some(mw as i32) || i32at(b, after + 4) != Some(mh as i32) {
                break; // not inline (bulk data elsewhere): keep what was read
            }
            mips.push((mw, mh, data));
            o = after + 12;
        }
        if mips.is_empty() {
            return Err("no inline mip".into());
        }
        return Ok(Texture { format, mips });
    }
    Err("no texture data found".into())
}

/// The mip to decode: the smallest at least `want` wide, else the largest.
pub fn pick_mip(t: &Texture, want: usize) -> usize {
    t.mips.iter().rposition(|m| m.0 >= want).unwrap_or(0)
}

fn over(p: u32) -> [u8; 3] {
    // texture2ddecoder packs a pixel as 0xAARRGGBB.
    let (a, r, g, bl) = ((p >> 24) as u16, (p >> 16) as u8, (p >> 8) as u8, p as u8);
    let mix = |c: u8, k: u8| ((u16::from(c) * a + u16::from(k) * (255 - a) + 127) / 255) as u8;
    let bd = evoimages::BACKDROP;
    [mix(r, bd[0]), mix(g, bd[1]), mix(bl, bd[2])]
}

/// Decode one mip to RGB (transparent pixels over the EVO thumbnails' grey).
pub fn decode(format: &str, w: usize, h: usize, data: &[u8]) -> Result<evoimages::Rgb, String> {
    if format == "PF_B8G8R8A8" {
        let px = data.chunks_exact(4).take(w * h).flat_map(|p| over(u32::from_le_bytes([p[0], p[1], p[2], p[3]]))).collect();
        return Ok(evoimages::Rgb { w, h, px });
    }
    let (pw, ph) = (w.div_ceil(4) * 4, h.div_ceil(4) * 4);
    let mut out = vec![0u32; pw * ph];
    let r = match format {
        "PF_BC7" => texture2ddecoder::decode_bc7(data, pw, ph, &mut out),
        "PF_DXT5" => texture2ddecoder::decode_bc3(data, pw, ph, &mut out),
        "PF_DXT1" => texture2ddecoder::decode_bc1(data, pw, ph, &mut out),
        "PF_BC5" => texture2ddecoder::decode_bc5(data, pw, ph, &mut out),
        "PF_BC4" => texture2ddecoder::decode_bc4(data, pw, ph, &mut out),
        f => return Err(format!("{f} is not decoded")),
    };
    r.map_err(|e| e.to_string())?;
    let mut px = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for p in &out[y * pw..y * pw + w] {
            px.extend_from_slice(&over(*p));
        }
    }
    Ok(evoimages::Rgb { w, h, px })
}

/// An export's bytes → a JPEG at most OUT_W wide.
pub fn texture_jpeg(export: &[u8]) -> Result<Vec<u8>, String> {
    let t = parse_texture(export)?;
    let (w, h, data) = t.mips[pick_mip(&t, OUT_W)];
    let img = decode(&t.format, w, h, data)?;
    evoimages::jpeg(&evoimages::resize(&img, OUT_W), QUALITY).ok_or_else(|| "could not encode".into())
}

// ------------------------------------------------------------------ the game's files

fn paks(root: &Path) -> PathBuf {
    root.join("acr/Content/Paks")
}

/// Where each car picture is: stem → (utoc, entry).
#[derive(Default, Debug)]
struct ArtIndex {
    found: BTreeMap<String, (PathBuf, usize)>,
    containers: usize,
    encrypted: usize,
    error: Option<String>,
}

static ART: Mutex<Option<(PathBuf, Instant, Arc<ArtIndex>)>> = Mutex::new(None);
/// One extraction at a time (the launcher asks for 20 at once).
static EXTRACT: Mutex<()> = Mutex::new(());

fn art_index(root: &Path) -> Arc<ArtIndex> {
    let mut g = ART.lock().unwrap();
    if let Some((r, at, v)) = g.as_ref() {
        if r == root && at.elapsed() < Duration::from_secs(600) {
            return v.clone();
        }
    }
    let mut ix = ArtIndex::default();
    match std::fs::read_dir(paks(root)) {
        Err(e) => ix.error = Some(format!("{}: {e}", paks(root).display())),
        Ok(rd) => {
            let mut tocs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "utoc")).collect();
            tocs.sort();
            for p in tocs {
                ix.containers += 1;
                let head = std::fs::File::open(&p).and_then(|mut f| {
                    let mut b = vec![0u8; 144];
                    std::io::Read::read_exact(&mut f, &mut b).map(|_| b)
                });
                if let Ok(h) = head {
                    if iostore::encryption(&h).is_ok_and(|(e, g)| e || g) {
                        ix.encrypted += 1;
                        continue;
                    }
                }
                let Ok(t) = iostore::Toc::open(&p) else { continue };
                for (path, &entry) in t.files.range(ART_DIR.to_string()..) {
                    let Some(rest) = path.strip_prefix(ART_DIR) else { break };
                    if let Some(stem) = rest.strip_suffix(".uasset").filter(|s| !s.contains('/')) {
                        ix.found.insert(stem.to_string(), (p.clone(), entry));
                    }
                }
            }
        }
    }
    let v = Arc::new(ix);
    *g = Some((root.to_path_buf(), Instant::now(), v.clone()));
    v
}

pub fn art_dir(db: &Path, game: &str) -> PathBuf {
    db.parent().map(Path::to_path_buf).unwrap_or_default().join("carpics").join(game)
}

/// Whether the game has a picture of this rally car (no decoding).
pub fn has_art(root: &Path, folder: &str) -> bool {
    art_stem(folder).is_some_and(|s| art_index(root).found.contains_key(s))
}

pub fn art_url(folder: &str) -> String {
    format!("/api/carpics/art/rally/{folder}")
}

/// The cached JPEG of a rally car's picture, decoded from the game on first use
/// (and again when the container is newer than the copy).
pub fn rally_art(db: &Path, root: &Path, folder: &str) -> Result<Vec<u8>, String> {
    let stem = art_stem(folder).ok_or("no picture of this car in the game")?;
    let ix = art_index(root);
    let (utoc, entry) = ix.found.get(stem).cloned().ok_or("no picture of this car in the game")?;
    let file = art_dir(db, "rally").join(format!("{folder}.jpg"));
    let newer = |a: &Path, b: &Path| -> bool {
        let t = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        matches!((t(a), t(b)), (Some(x), Some(y)) if x >= y)
    };
    if newer(&file, &utoc.with_extension("ucas")) {
        if let Ok(b) = std::fs::read(&file) {
            return Ok(b);
        }
    }
    let _one = EXTRACT.lock().unwrap_or_else(|e| e.into_inner());
    if newer(&file, &utoc.with_extension("ucas")) {
        if let Ok(b) = std::fs::read(&file) {
            return Ok(b);
        }
    }
    let toc = iostore::Toc::open(&utoc)?;
    let jpg = texture_jpeg(&toc.read(entry)?)?;
    std::fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, &jpg).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| e.to_string())?;
    Ok(jpg)
}

/// ACC: (readable, what was found). Its pak's footer says whether the index is encrypted.
pub fn acc_check(root: &Path) -> (bool, String) {
    let pak = root.join("AC2/Content/Paks/AC2-WindowsNoEditor.pak");
    let tail = std::fs::File::open(&pak).and_then(|mut f| {
        use std::io::{Read, Seek, SeekFrom};
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(300)))?;
        let mut b = Vec::new();
        f.read_to_end(&mut b).map(|_| b)
    });
    let Ok(t) = tail else { return (false, format!("ACC not found ({})", pak.display())) };
    match pak_index_encrypted(&t) {
        Some(true) => (false, "ACC's pak index is encrypted; laptrace does not decrypt game files.".into()),
        Some(false) => (false, "ACC's pak index is not encrypted, but its pak format is not read yet.".into()),
        None => (false, "ACC's pak footer was not recognised.".into()),
    }
}

/// The footer's `bEncryptedIndex` (the byte before the magic 0x5A6F12E1).
pub fn pak_index_encrypted(tail: &[u8]) -> Option<bool> {
    let magic = 0x5A6F_12E1u32.to_le_bytes();
    let i = tail.windows(4).rposition(|w| w == magic)?;
    (i >= 1).then(|| tail[i - 1] != 0)
}

// ------------------------------------------------------------------ screenshots (matching pure, tested)

/// A stretch of laps in one car, ms.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub game: String,
    pub car: String,
    pub start: i64,
    pub end: i64,
}

/// Laps (game, car, start, end) → runs: same car, gaps under RUN_GAP_MS.
pub fn runs_of(mut laps: Vec<(String, String, i64, i64)>) -> Vec<Run> {
    laps.sort_by(|a, b| (&a.0, &a.1, a.2).cmp(&(&b.0, &b.1, b.2)));
    let mut out: Vec<Run> = Vec::new();
    for (g, c, s, e) in laps {
        match out.last_mut() {
            Some(r) if r.game == g && r.car == c && s - r.end <= RUN_GAP_MS => r.end = r.end.max(e),
            _ => out.push(Run { game: g, car: c, start: s, end: e }),
        }
    }
    out
}

/// The run a screenshot taken at `at` (ms) shows: inside a run's window, the
/// nearest run; `game` limits it to that game (a game's own folder).
pub fn match_shot<'a>(at: i64, game: Option<&str>, runs: &'a [Run]) -> Option<&'a Run> {
    runs.iter()
        .filter(|r| game.map_or(true, |g| g == r.game))
        .filter(|r| at >= r.start - BEFORE_MS && at <= r.end + AFTER_MS)
        .min_by_key(|r| if at < r.start { r.start - at } else { (at - r.end).max(0) })
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Shot {
    /// backgrounds::picture_id: stable while the file is unchanged.
    pub id: String,
    #[serde(skip)]
    pub path: PathBuf,
    /// Taken at (file time), ms.
    pub at: i64,
    /// Where it was found ("Assetto Corsa", "Steam · AC Rally", "Desktop"…).
    pub label: String,
    #[serde(skip)]
    pub game: Option<&'static str>,
}

/// Every folder screenshots are looked for in: the page background's list
/// (backgrounds.rs: game folders, Steam's for AC/ACC/EVO, custom ones), plus
/// AC Rally's own and Steam folders, and the desktop's Screenshots folder
/// (any game: those only count when they fall inside a recorded run).
fn shot_folders(conn: &Connection) -> Vec<(String, PathBuf, Option<&'static str>)> {
    let mut s = backgrounds::load(conn);
    s.game_folders = true;
    let mut out: Vec<(String, PathBuf, Option<&'static str>)> = backgrounds::folders(&s).into_iter().map(|f| (f.label, f.path, game_of_app(f.app))).collect();
    for lib in crate::platform::steam_libraries() {
        out.push(("AC Rally".into(), crate::platform::game_user_dir(&lib, RALLY_APP, "Pictures", "Screenshots"), Some("rally")));
    }
    for root in crate::platform::steam_roots() {
        if let Ok(users) = std::fs::read_dir(root.join("userdata")) {
            for u in users.flatten() {
                out.push(("Steam · AC Rally".into(), u.path().join("760/remote").join(RALLY_APP).join("screenshots"), Some("rally")));
            }
        }
    }
    if let Some(h) = crate::platform::home_dir() {
        out.push(("Desktop".into(), h.join("Pictures/Screenshots"), None));
    }
    let mut seen = Vec::new();
    out.retain(|(_, p, _)| {
        let k = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
        let fresh = p.is_dir() && !seen.contains(&k);
        seen.push(k);
        fresh
    });
    out
}

fn scan(conn: &Connection) -> Vec<Shot> {
    let mut out = Vec::new();
    for (label, dir, game) in shot_folders(conn) {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(m) = e.metadata() else { continue };
            if !m.is_file() || !backgrounds::is_picture(&p) || m.len() == 0 || m.len() > 80 << 20 {
                continue;
            }
            let Some(t) = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()) else { continue };
            out.push(Shot { id: backgrounds::picture_id(&p, m.len(), t.as_secs()), path: p, at: t.as_millis() as i64, label: label.clone(), game });
        }
    }
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
}

static SHOTS: Mutex<Option<(Instant, Arc<Vec<Shot>>)>> = Mutex::new(None);

fn shots(conn: &Connection) -> Arc<Vec<Shot>> {
    let mut g = SHOTS.lock().unwrap();
    if let Some((at, v)) = g.as_ref() {
        if at.elapsed() < RESCAN {
            return v.clone();
        }
    }
    let v = Arc::new(scan(conn));
    *g = Some((Instant::now(), v.clone()));
    v
}

fn runs(conn: &Connection) -> Vec<Run> {
    let Ok(mut st) = conn.prepare("SELECT game, car, recorded_at - lap_ms, recorded_at FROM laps WHERE source = 'player'") else { return Vec::new() };
    let laps = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map(|v| v.flatten().collect()).unwrap_or_default();
    runs_of(laps)
}

/// The user's screenshots of one car, newest first.
pub fn shots_of(all: &[Shot], runs: &[Run], game: &str, car: &str) -> Vec<Shot> {
    all.iter().filter(|s| match_shot(s.at, s.game, runs).is_some_and(|r| r.game == game && r.car == car)).take(MAX_SHOTS).cloned().collect()
}

pub fn shot_url(id: &str, crop: bool) -> String {
    format!("/api/carpics/shot/{id}{}", if crop { "?crop=1" } else { "" })
}

/// The middle 16:9 of a picture.
pub fn centre_169(w: u32, h: u32) -> (u32, u32, u32, u32) {
    if w * 9 > h * 16 {
        let cw = h * 16 / 9;
        ((w - cw) / 2, 0, cw, h)
    } else {
        let ch = w * 9 / 16;
        (0, (h - ch) / 2, w, ch)
    }
}

fn shot_jpeg(db: &Path, shot: &Shot, crop: bool) -> Result<Vec<u8>, String> {
    let file = art_dir(db, "shots").join(format!("{}{}.jpg", shot.id, if crop { "-c" } else { "" }));
    if let Ok(b) = std::fs::read(&file) {
        return Ok(b);
    }
    let src = std::fs::read(&shot.path).map_err(|e| e.to_string())?;
    let mut img = image::load_from_memory(&src).map_err(|e| e.to_string())?;
    if crop {
        let (x, y, w, h) = centre_169(img.width(), img.height());
        img = img.crop_imm(x, y, w, h);
    }
    let want = if crop { OUT_W as u32 } else { SHOT_W };
    let img = if img.width() > want { img.thumbnail(want, u32::MAX) } else { img };
    let rgb = img.to_rgb8();
    let mut out = Vec::new();
    let (w, h) = (u16::try_from(rgb.width()).map_err(|e| e.to_string())?, u16::try_from(rgb.height()).map_err(|e| e.to_string())?);
    jpeg_encoder::Encoder::new(&mut out, QUALITY).encode(rgb.as_raw(), w, h, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&file, &out).map_err(|e| e.to_string())?;
    Ok(out)
}

// ------------------------------------------------------------------ what a car shows

fn own_version(db: &Path, game: &str, key: &str) -> Option<u64> {
    let f = db.parent()?.join("launchpics").join(game).join(launchpics::file_name(key));
    let t = std::fs::metadata(f).ok()?.modified().ok()?;
    Some(t.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct CarPics {
    /// The launchpics key of the car (`car:<id>`); None for a car laptrace cannot key.
    pub key: Option<String>,
    /// The game's car id (rally folder, ACC id).
    pub id: Option<String>,
    /// The picture shown, and where it came from: own, game, screenshot (None: the page's photo or plain).
    pub image: Option<String>,
    pub from: Option<&'static str>,
    /// The user's screenshots of this car, newest first.
    pub shots: Vec<Shot>,
    /// Whether the game's own picture exists (rally).
    pub game_art: bool,
}

fn car_pics(db: &Path, conn: &Connection, game: &str, car: &str, rally: &rallylaunch::Catalogue, root: &Path) -> CarPics {
    let keyed = car_key(game, car, rally);
    let shots = shots_of(&shots(conn), &runs(conn), game, car);
    let mut out = CarPics { key: keyed.as_ref().map(|k| k.1.clone()), id: keyed.as_ref().map(|k| k.0.clone()), image: None, from: None, shots, game_art: false };
    if let Some((id, key)) = &keyed {
        out.game_art = game == "rally" && has_art(root, id);
        if let Some(v) = own_version(db, game, key) {
            out.image = Some(launchpics_own_url(game, key, v));
            out.from = Some("own");
        } else if out.game_art {
            out.image = Some(art_url(id));
            out.from = Some("game");
        }
    }
    if out.image.is_none() {
        if let Some(s) = out.shots.first() {
            out.image = Some(shot_url(&s.id, true));
            out.from = Some("screenshot");
        }
    }
    out
}

fn launchpics_own_url(game: &str, key: &str, v: u64) -> String {
    let enc: String = key.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("/api/launchpics/{game}/own?key={enc}&v={v}")
}

fn rally_root_and_cat(game: &str) -> (PathBuf, rallylaunch::Catalogue) {
    if game == "rally" {
        let root = rallylaunch::find_root();
        let cat = rallylaunch::catalogue(&root);
        (root, cat)
    } else {
        (PathBuf::new(), rallylaunch::Catalogue::default())
    }
}

/// The Cars page's Info for an AC Rally or ACC car (hook in carpage::info).
pub fn car_info(db: &Path, game: &str, car: &str) -> Option<Info> {
    let conn = store::open(db).ok()?;
    let (root, cat) = rally_root_and_cat(game);
    let p = car_pics(db, &conn, game, car, &cat, &root);
    let rc = (game == "rally").then(|| rallylaunch::match_car(car, &cat.cars)).flatten();
    Some(Info {
        id: p.id.clone().unwrap_or_default(),
        name: rc.map_or_else(|| car.to_string(), |c| c.name.clone()),
        class: rc.map(|c| c.group.clone()).unwrap_or_default(),
        image: p.image,
        ..Info::default()
    })
}

/// Pictures for the launcher cards beyond the user's own (hook in
/// launchpics::index): every rally car the game has a picture of, then any
/// car with a matched screenshot. Key → URL.
pub fn card_pics(db: &Path, game: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Ok(conn) = store::open(db) else { return out };
    let (root, cat) = rally_root_and_cat(game);
    if game == "rally" {
        for c in &cat.cars {
            if has_art(&root, &c.id) {
                out.insert(format!("car:{}", c.id), art_url(&c.id));
            }
        }
    }
    let runs = runs(&conn);
    let all = shots(&conn);
    for s in all.iter() {
        let Some(r) = match_shot(s.at, s.game, &runs) else { continue };
        if r.game != game {
            continue;
        }
        if let Some((_, key)) = car_key(game, &r.car, &cat) {
            out.entry(key).or_insert_with(|| shot_url(&s.id, true)); // newest first
        }
    }
    out
}

// ------------------------------------------------------------------ http

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/carpics/status", get(status_http))
        .route("/api/carpics/car", get(car_http))
        .route("/api/carpics/art/rally/{folder}", get(art_http))
        .route("/api/carpics/shot/{id}", get(shot_http))
}

type Err = (StatusCode, String);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, Err> + Send + 'static) -> Result<T, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

fn jpeg_reply(b: Vec<u8>, max_age: u32) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "image/jpeg".to_string()), (header::CACHE_CONTROL, format!("max-age={max_age}"))], b)
}

#[derive(Serialize)]
struct GameStatus {
    readable: bool,
    detail: String,
    pictures: usize,
}

/// GET /api/carpics/status: whether each game's own car pictures can be read.
async fn status_http() -> Result<Json<BTreeMap<&'static str, GameStatus>>, Err> {
    blocking(|| {
        let root = rallylaunch::find_root();
        let ix = art_index(&root);
        let rally = match &ix.error {
            Some(e) => GameStatus { readable: false, detail: format!("AC Rally not found ({e})"), pictures: 0 },
            None => GameStatus {
                readable: ix.encrypted == 0 && !ix.found.is_empty(),
                detail: format!("{} containers, {} encrypted; {} car pictures", ix.containers, ix.encrypted, RALLY_ART.iter().filter(|r| ix.found.contains_key(r.1)).count()),
                pictures: RALLY_ART.iter().filter(|r| ix.found.contains_key(r.1)).count(),
            },
        };
        let (ok, detail) = acc_check(&crate::platform::steam_app_dir("Assetto Corsa Competizione"));
        Ok(Json(BTreeMap::from([("rally", rally), ("acc", GameStatus { readable: ok, detail, pictures: 0 })])))
    })
    .await
}

#[derive(Deserialize)]
struct CarQ {
    game: String,
    car: String,
}

/// GET /api/carpics/car?game=&car=: the picture a car shows and its screenshots.
async fn car_http(State(app): State<crate::Shared>, Query(q): Query<CarQ>) -> Result<Json<CarPics>, Err> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&db).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let (root, cat) = rally_root_and_cat(&q.game);
        Ok(Json(car_pics(&db, &conn, &q.game, &q.car, &cat, &root)))
    })
    .await
}

async fn art_http(State(app): State<crate::Shared>, UrlPath(folder): UrlPath<String>) -> Result<impl IntoResponse, Err> {
    if art_stem(&folder).is_none() {
        return Err((StatusCode::NOT_FOUND, "no picture of this car in the game".into()));
    }
    let db = app.db_path.clone();
    let b = blocking(move || rally_art(&db, &rallylaunch::find_root(), &folder).map_err(|e| (StatusCode::NOT_FOUND, e))).await?;
    Ok(jpeg_reply(b, 86400))
}

#[derive(Deserialize)]
struct ShotQ {
    #[serde(default)]
    crop: Option<u8>,
}

async fn shot_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<String>, Query(q): Query<ShotQ>) -> Result<impl IntoResponse, Err> {
    if id.len() != 20 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err((StatusCode::BAD_REQUEST, "bad id".into()));
    }
    let db = app.db_path.clone();
    let b = blocking(move || {
        let conn = store::open(&db).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        // Only a file the scan found (in a screenshot folder) is ever read.
        let all = shots(&conn);
        let s = all.iter().find(|s| s.id == id).ok_or((StatusCode::NOT_FOUND, "no such screenshot".to_string()))?;
        shot_jpeg(&db, s, q.crop == Some(1)).map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e))
    })
    .await?;
    Ok(jpeg_reply(b, 86400))
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    /// A cooked-texture blob as AC Rally lays it out: SizeX, SizeY, packed,
    /// "PF_<fmt>", first mip, count, then per mip index + payload + dims.
    fn blob(fmt: &str, w: usize, h: usize, mips: usize, fill: &dyn Fn(usize) -> Vec<u8>) -> Vec<u8> {
        let mut b = vec![0x55u8; 40];
        b.extend(b"PF_ noise PF_");
        for v in [w as i32, h as i32, 1] {
            b.extend(v.to_le_bytes());
        }
        b.extend((fmt.len() as i32 + 1).to_le_bytes());
        b.extend(fmt.as_bytes());
        b.push(0);
        b.extend(0i32.to_le_bytes());
        b.extend((mips as i32).to_le_bytes());
        for k in 0..mips {
            let (mw, mh) = ((w >> k).max(1), (h >> k).max(1));
            b.extend((k as i32).to_le_bytes());
            b.extend(fill(mip_bytes(fmt, mw, mh).unwrap()));
            for v in [mw as i32, mh as i32, 1] {
                b.extend(v.to_le_bytes());
            }
        }
        b.extend([0u8; 16]);
        b
    }

    /// BC7 mode 6 block of one opaque colour.
    fn bc7_solid(r: u8, g: u8, bl: u8) -> [u8; 16] {
        // mode 6: bit 6 set; 7-bit endpoints + p-bit; all indices 0 → endpoint 0.
        let mut bits: u128 = 1 << 6;
        let mut at = 7;
        let mut put = |v: u128, n: u32| {
            bits |= v << at;
            at += n;
        };
        for c in [r, g, bl, 255] {
            put(u128::from(c >> 1), 7);
            put(u128::from(c >> 1), 7);
        }
        put(1, 1);
        put(1, 1);
        bits.to_le_bytes()
    }

    #[test]
    fn finds_the_platform_data_and_every_inline_mip() {
        let b = blob("PF_BC7", 64, 32, 3, &|n| vec![7u8; n]);
        let t = parse_texture(&b).unwrap();
        assert_eq!(t.format, "PF_BC7");
        assert_eq!(t.mips.iter().map(|m| (m.0, m.1, m.2.len())).collect::<Vec<_>>(), vec![(64, 32, 2048), (32, 16, 512), (16, 8, 128)]);
        assert_eq!(pick_mip(&t, 30), 1);
        assert_eq!(pick_mip(&t, 960), 0);
        assert_eq!(pick_mip(&t, 1), 2);
    }

    #[test]
    fn stops_at_a_mip_that_is_not_inline() {
        let mut b = blob("PF_DXT1", 16, 16, 2, &|n| vec![1u8; n]);
        // break mip 1's trailer
        let end = b.len() - 16 - 12;
        b[end] = 99;
        let t = parse_texture(&b).unwrap();
        assert_eq!(t.mips.len(), 1);
        assert!(parse_texture(b"nothing here").is_err());
    }

    #[test]
    fn decodes_a_bc7_texture_to_a_jpeg() {
        let blk = bc7_solid(200, 40, 40);
        let b = blob("PF_BC7", 64, 32, 2, &|n| blk.iter().copied().cycle().take(n).collect());
        let t = parse_texture(&b).unwrap();
        let (w, h, d) = t.mips[0];
        let img = decode(&t.format, w, h, d).unwrap();
        assert_eq!((img.w, img.h), (64, 32));
        let px = &img.px[..3];
        assert!(px[0] > 180 && px[1] < 70 && px[2] < 70, "{px:?}");
        let jpg = texture_jpeg(&b).unwrap();
        assert_eq!(&jpg[..2], &[0xff, 0xd8]);
    }

    #[test]
    fn every_rally_folder_maps_to_one_picture() {
        assert_eq!(art_stem("HyundaiI20"), Some("Hyundai20"));
        assert_eq!(art_stem("Porsche911ST"), None);
        let mut stems: Vec<_> = RALLY_ART.iter().map(|r| r.1).collect();
        stems.sort();
        stems.dedup();
        assert_eq!(stems.len(), RALLY_ART.len());
    }

    #[test]
    fn rally_and_acc_keys() {
        let cat = rallylaunch::catalogue_from(None);
        assert_eq!(car_key("rally", "Hyundai i20N Rally2", &cat), Some(("HyundaiI20".into(), "car:HyundaiI20".into())));
        assert_eq!(car_key("acc", "Porsche_992_GT3_R", &cat), Some(("porsche_992_gt3_r".into(), "car:porsche_992_gt3_r".into())));
        assert_eq!(car_key("ac", "ks_bmw_m4", &cat), None);
    }

    #[test]
    fn pak_footer_says_whether_the_index_is_encrypted() {
        let mut t = vec![0u8; 50];
        t.push(1);
        t.extend(0x5A6F_12E1u32.to_le_bytes());
        t.extend(11u32.to_le_bytes());
        assert_eq!(pak_index_encrypted(&t), Some(true));
        let n = t.len();
        t[n - 9] = 0;
        assert_eq!(pak_index_encrypted(&t), Some(false));
        assert_eq!(pak_index_encrypted(&[0u8; 20]), None);
    }

    fn lap(g: &str, c: &str, s: i64, e: i64) -> (String, String, i64, i64) {
        (g.into(), c.into(), s, e)
    }

    const MIN: i64 = 60_000;

    #[test]
    fn laps_make_runs_and_screenshots_find_their_run() {
        // The real evening of 2026-12-04: the i20 on Loutraki 18:52-19:01, then AC's M4 from 19:11:33.
        let t0 = 0;
        let runs = runs_of(vec![
            lap("ac", "ks_bmw_m4", t0 + 19 * MIN + 33_000, t0 + 22 * MIN),
            lap("rally", "Hyundai i20N Rally2", t0 - 8 * MIN, t0 + 90_000),
            lap("ac", "ks_bmw_m4", t0 + 22 * MIN, t0 + 24 * MIN),
        ]);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs.iter().find(|r| r.game == "ac").map(|r| (r.start, r.end)), Some((t0 + 19 * MIN + 33_000, t0 + 24 * MIN)));
        // 18:58:55 (in the run), Desktop folder → the i20
        assert_eq!(match_shot(t0 - 2 * MIN, None, &runs).map(|r| r.car.as_str()), Some("Hyundai i20N Rally2"));
        // 19:11:32, one second before the M4's first lap → the M4, not the i20 ten minutes earlier
        assert_eq!(match_shot(t0 + 19 * MIN + 32_000, None, &runs).map(|r| r.car.as_str()), Some("ks_bmw_m4"));
        // a game's own folder only matches that game
        assert_eq!(match_shot(t0 - 2 * MIN, Some("ac"), &runs), None);
        // long after anything
        assert_eq!(match_shot(t0 + 3 * 60 * MIN, None, &runs), None);
    }

    #[test]
    fn shots_of_a_car_are_newest_first() {
        let runs = runs_of(vec![lap("rally", "i20", 0, 10 * MIN)]);
        let s = |id: &str, at: i64, game: Option<&'static str>| Shot { id: id.into(), path: PathBuf::new(), at, label: String::new(), game };
        let all = vec![s("c", 9 * MIN, None), s("b", 5 * MIN, Some("rally")), s("x", 5 * MIN, Some("acc")), s("a", MIN, None)];
        assert_eq!(shots_of(&all, &runs, "rally", "i20").iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["c", "b", "a"]);
    }

    #[test]
    fn centre_crop_is_16_by_9() {
        assert_eq!(centre_169(1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(centre_169(5120, 1440), (1280, 0, 2560, 1440));
        assert_eq!(centre_169(1000, 1000), (0, 219, 1000, 562));
    }

    #[test]
    fn own_url_escapes_the_key() {
        assert_eq!(launchpics_own_url("rally", "car:HyundaiI20", 5), "/api/launchpics/rally/own?key=car%3AHyundaiI20&v=5");
    }
}
