//! AC EVO's own content tables (#128): every track, layout and car the game
//! ships, read from the encrypted `content.kspkg` (read-only) and cached.
//!
//! The package (format: github.com/ntpopgetdope/ace-kspkg, checked against
//! build 25170311, see docs/evo-launcher.md) is blobs followed by a file table
//! at the very end: 0x100-byte entries (path, flags, size, offset), the whole
//! table XORed with an 8-byte key. The table was 32 MiB in January 2025 and is
//! 64 MiB now, so its size is found, not assumed: the first size whose start
//! is an entry with no entry just before it (build 27201243 has so many files
//! that 32 MiB from the end is a real entry mid-table). The key is the last 8 bytes
//! (the table ends in zero padding, and key ^ 0 = key).
//!
//! Only a few small files are read: `system\tracks.table`,
//! `system\track_containers.table`, `system\cars.table`, `system\track_layouts.table` (protobuf tables whose
//! schemas come from the descriptors in the exe), each car's `CarData` (for its
//! mass) and the layout maps `uiresources\images\trackmaps\*.svg`. They are
//! copied to `<data>/evo-content-cache/` and read from there until the
//! package's size or mtime, or Steam's build id, changes. The package is opened
//! read-only and only seeked into; it is never written, renamed or locked.

use crate::evolaunch::{pb, Mode};
use crate::evomods::{build_id, Paths};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use crate::platform::read_exact_at;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// ------------------------------------------------------------------ the package

const ENTRY: usize = 0x100;
const PATH_MAX: usize = 0xE0;
/// Table sizes to try, smallest first: 32 MiB (Jan 2025), 64 MiB (build 25170311), and room to grow.
pub const TABLE_SIZES: [u64; 4] = [0x200_0000, 0x400_0000, 0x800_0000, 0x1000_0000];
const FLAG_DIR: u16 = 1;
const FLAG_XOR: u16 = 0x100;
/// Nothing we extract is near this; a bigger "file" means a misread table.
const MAX_FILE: u64 = 16 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub flags: u16,
    pub size: u64,
    pub offset: u64,
}

pub struct Package {
    file: File,
    key: [u8; 8],
    pub table_bytes: u64,
    entries: HashMap<String, Entry>,
}

fn xor(buf: &mut [u8], key: &[u8; 8]) {
    for (i, b) in buf.iter_mut().enumerate() {
        *b ^= key[i & 7];
    }
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn le64(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// One decrypted table entry, or None (padding, or not a table at all).
pub fn parse_entry(e: &[u8], table_start: u64) -> Option<Entry> {
    let len = usize::from(le16(e, 0xE6));
    if len == 0 || len > PATH_MAX || le64(e, 0xE8) == 0 {
        return None;
    }
    let path = std::str::from_utf8(&e[..len]).ok().filter(|p| p.bytes().all(|b| b.is_ascii_graphic() || b == b' '))?;
    let (size, offset) = (le64(e, 0xF0), le64(e, 0xF8));
    (offset.checked_add(size)? <= table_start).then(|| Entry { path: path.to_string(), flags: le16(e, 0xE4), size, offset })
}

fn norm_path(p: &str) -> String {
    p.replace('/', "\\").to_lowercase()
}

impl Package {
    pub fn open(path: &Path) -> Result<Package, String> {
        Package::open_with(path, &TABLE_SIZES)
    }

    /// Open read-only, find the table and read it. `sizes` are the table sizes to try.
    pub fn open_with(path: &Path, sizes: &[u64]) -> Result<Package, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        let mut key = [0u8; 8];
        if len < 8 {
            return Err("package too small".into());
        }
        read_exact_at(&file, &mut key, len - 8).map_err(|e| e.to_string())?;
        for &size in sizes {
            if size > len || size % 8 != 0 {
                continue;
            }
            let start = len - size;
            let mut first = [0u8; ENTRY];
            read_exact_at(&file, &mut first, start).map_err(|e| e.to_string())?;
            xor(&mut first, &key);
            if parse_entry(&first, start).is_none() {
                continue;
            }
            // Entries are 0x100-aligned, so a size that is too small can land on a
            // real entry in the middle of the table (build 27201243, 9 Dec 2026: 32 MiB
            // hit entry 130,000 of 150,000). The table's first entry has blob bytes
            // before it, not another entry.
            if start >= ENTRY as u64 {
                let mut prev = [0u8; ENTRY];
                read_exact_at(&file, &mut prev, start - ENTRY as u64).map_err(|e| e.to_string())?;
                xor(&mut prev, &key);
                if parse_entry(&prev, start).is_some() {
                    continue;
                }
            }
            let mut table = vec![0u8; size as usize];
            read_exact_at(&file, &mut table, start).map_err(|e| e.to_string())?;
            xor(&mut table, &key);
            let mut entries = HashMap::new();
            for e in table.chunks_exact(ENTRY) {
                if le64(e, 0xE8) == 0 {
                    break;
                }
                if let Some(en) = parse_entry(e, start) {
                    entries.insert(norm_path(&en.path), en);
                }
            }
            return Ok(Package { file, key, table_bytes: size, entries });
        }
        Err("no file table found at the end of the package (format changed?)".into())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.values()
    }

    /// A file's bytes, decrypted. Case-insensitive, `/` or `\`.
    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        let e = self.entries.get(&norm_path(path))?;
        if e.flags & FLAG_DIR != 0 || e.size > MAX_FILE {
            return None;
        }
        let mut b = vec![0u8; e.size as usize];
        read_exact_at(&self.file, &mut b, e.offset).ok()?;
        if e.flags & FLAG_XOR != 0 {
            xor(&mut b, &self.key);
        }
        Some(b)
    }

    /// `len` bytes of a file from `off`, decrypted; for the large `.texturemips`
    /// files, of which only one mip is read.
    pub fn read_at(&self, path: &str, off: u64, len: usize) -> Option<Vec<u8>> {
        let e = self.entries.get(&norm_path(path))?;
        if e.flags & FLAG_DIR != 0 || off.checked_add(len as u64)? > e.size || len as u64 > MAX_FILE {
            return None;
        }
        let mut b = vec![0u8; len];
        read_exact_at(&self.file, &mut b, e.offset + off).ok()?;
        if e.flags & FLAG_XOR != 0 {
            for (i, x) in b.iter_mut().enumerate() {
                *x ^= self.key[(off as usize + i) & 7];
            }
        }
        Some(b)
    }
}

// ------------------------------------------------------------------ the tables

pub const TRACKS_TABLE: &str = "system\\tracks.table";
pub const CONTAINERS_TABLE: &str = "system\\track_containers.table";
/// New in build 27201243; absent before, so optional.
pub const LAYOUTS_TABLE: &str = "system\\track_layouts.table";
pub const CARS_TABLE: &str = "system\\cars.table";
const TRACKMAPS: &str = "uiresources\\images\\trackmaps\\";

/// A `.table` is `{ 2: { 3: [ { <inner>: Row } ] } }`.
pub fn table_rows_of(table: &[u8], inner: u32) -> Vec<Vec<pb::Field>> {
    rows(table, inner)
}

fn rows(table: &[u8], inner: u32) -> Vec<Vec<pb::Field>> {
    let Some(top) = pb::parse(table) else { return vec![] };
    let mut out = Vec::new();
    for t in top.iter().filter(|f| f.num == 2) {
        let pb::Val::Len(body) = &t.val else { continue };
        for r in pb::parse(body).unwrap_or_default().iter().filter(|f| f.num == 3) {
            let pb::Val::Len(rb) = &r.val else { continue };
            if let Some(row) = pb::bytes(&pb::parse(rb).unwrap_or_default(), inner).and_then(pb::parse) {
                out.push(row);
            }
        }
    }
    out
}

fn s(f: &[pb::Field], n: u32) -> String {
    pb::string(f, n).unwrap_or_default()
}

fn flag(f: &[pb::Field], n: u32) -> bool {
    pb::uint(f, n).unwrap_or(0) != 0
}

/// `TrackContentData` (row field 2).
#[derive(Clone, Debug, PartialEq)]
pub struct TrackRow {
    pub name: String,
    pub nation: String,
    pub continent: String,
    pub folder: String,
    pub release: bool,
    pub testing_disabled: bool,
}

pub fn tracks(table: &[u8]) -> Vec<TrackRow> {
    rows(table, 2)
        .iter()
        .map(|f| TrackRow {
            name: s(f, 1),
            nation: s(f, 5),
            continent: s(f, 13),
            folder: s(f, 3),
            release: flag(f, 10),
            testing_disabled: flag(f, 12),
        })
        .collect()
}

/// `TrackContainersContentData` (row field 8): one event on one layout.
#[derive(Clone, Debug, PartialEq)]
pub struct Container {
    pub track: String,
    pub layout: String,
    pub event: String,
    pub max_drivers: u64,
    pub length_m: u64,
    pub instant_race: bool,
    pub time_attack: bool,
    pub for_development: bool,
    pub test_stage: u64,
    /// The layout has a rolling-start line in `track_layouts.table` (build 27201243
    /// on; see [`with_layouts`]). EVO writes it as `TrackItem.is_rolling_start_allowed`.
    pub rolling_start: bool,
}

pub fn containers(table: &[u8]) -> Vec<Container> {
    rows(table, 8)
        .iter()
        .map(|f| Container {
            event: s(f, 1),
            instant_race: flag(f, 5),
            time_attack: flag(f, 6),
            length_m: pb::uint(f, 8).unwrap_or(0),
            max_drivers: pb::uint(f, 9).unwrap_or(0),
            track: s(f, 10),
            layout: s(f, 14),
            test_stage: pb::uint(f, 17).unwrap_or(0),
            for_development: flag(f, 19),
            rolling_start: false,
        })
        .collect()
}

/// `track_layouts.table` (new in build 27201243): `TrackLayoutsContentData`
/// (row field 31), track_name (1), layout_name (2), rolling_start (11, repeated).
/// The (track, layout) pairs that have a rolling start.
pub fn rolling_start_layouts(table: &[u8]) -> std::collections::HashSet<(String, String)> {
    rows(table, 31).iter().filter(|f| f.iter().any(|x| x.num == 11)).map(|f| (s(f, 1), s(f, 2))).collect()
}

/// Containers with `rolling_start` set from `track_layouts.table` (none set when it is empty, as before build 27201243).
pub fn with_layouts(mut cs: Vec<Container>, layouts: &[u8]) -> Vec<Container> {
    let rs = rolling_start_layouts(layouts);
    for c in &mut cs {
        c.rolling_start = rs.contains(&(c.track.clone(), c.layout.clone()));
    }
    cs
}

/// `Content_TestStage_LiveContent`: below it the game hides content from players.
const LIVE: u64 = 10;

/// The session type a container serves in the menus we write: Instant Race
/// containers for Race, Time Attack ones for Practice (EVO's own practice
/// save holds the "GP Time Attack" event).
pub fn container_mode(c: &Container) -> Option<Mode> {
    if c.for_development || c.test_stage < LIVE {
        return None;
    }
    match (c.instant_race, c.time_attack) {
        (true, false) => Some(Mode::Race),
        (false, true) => Some(Mode::Practice),
        _ => None,
    }
}

/// The `TrackItem` EVO writes for a track and container: nation (1), name (2),
/// layout (3), max_drivers (5), event_name (6), is_enabled (7), continent (8),
/// track_length (9), is_rolling_start_allowed (11, build 27201243 on), in that
/// order, defaults left out (proto3).
pub fn track_item(t: &TrackRow, c: &Container) -> Vec<u8> {
    use pb::{Field, Val};
    let text = |num: u32, v: &str| (!v.is_empty()).then(|| Field { num, val: Val::Len(v.as_bytes().to_vec()) });
    let int = |num: u32, v: u64| (v != 0).then_some(Field { num, val: Val::Varint(v) });
    let f: Vec<Field> = [
        text(1, &t.nation),
        text(2, &c.track),
        text(3, &c.layout),
        int(5, c.max_drivers),
        text(6, &c.event),
        int(7, 1),
        text(8, &t.continent),
        int(9, c.length_m),
        int(11, u64::from(c.rolling_start)),
    ]
    .into_iter()
    .flatten()
    .collect();
    pb::encode(&f)
}

/// "Paul Ricard", "Layout 1A-V2" -> "paul_ricard-layout_1a-v2" (the trackmap file name).
pub fn map_slug(track: &str, layout: &str) -> String {
    let sl = |x: &str| x.to_lowercase().replace(' ', "_");
    format!("{}-{}", sl(track), sl(layout))
}

/// Every released layout event, as (mode, track row, container), in table order.
pub fn layout_events(tracks: &[TrackRow], cont: &[Container]) -> Vec<(Mode, TrackRow, Container)> {
    let by: HashMap<&str, &TrackRow> = tracks.iter().filter(|t| t.release && !t.testing_disabled).map(|t| (t.name.as_str(), t)).collect();
    cont.iter()
        .filter_map(|c| Some((container_mode(c)?, (*by.get(c.track.as_str())?).clone(), c.clone())))
        .collect()
}

/// `CarContentData` (row field 1).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CarRow {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub year: u64,
    pub class: String,
    #[serde(skip)]
    pub car_data: String,
    #[serde(skip)]
    pub release: bool,
}

/// `CarSubCategorizations.categories`, packed or not.
fn categories(f: &[pb::Field]) -> Vec<u64> {
    let mut out = Vec::new();
    for sc in f.iter().filter(|x| x.num == 30) {
        let pb::Val::Len(b) = &sc.val else { continue };
        for c in pb::parse(b).unwrap_or_default().iter().filter(|x| x.num == 1) {
            match &c.val {
                pb::Val::Varint(v) => out.push(*v),
                pb::Val::Len(p) => {
                    let mut i = 0;
                    while i < p.len() {
                        let mut v = 0u64;
                        let mut sh = 0;
                        while i < p.len() {
                            let b = p[i];
                            i += 1;
                            v |= u64::from(b & 0x7f) << sh;
                            sh += 7;
                            if b < 0x80 {
                                break;
                            }
                        }
                        out.push(v);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// A short class from EVO's sub-categories (CarSubCategoryEnum) and
/// property_1 (0 road, 1 race, 2 track).
pub fn class_of(cats: &[u64], property_1: u64) -> &'static str {
    let has = |c: u64| cats.contains(&c);
    if has(52) {
        "Formula"
    } else if has(42) {
        "GT3"
    } else if has(43) {
        "GT4"
    } else if has(40) {
        "Cup"
    } else if has(41) {
        "GT2"
    } else if has(51) || has(74) {
        "Prototype"
    } else if has(44) {
        "TCX"
    } else if property_1 == 1 {
        "Race"
    } else if property_1 == 2 {
        "Track"
    } else {
        "Road"
    }
}

/// Order of classes on the page: race cars first, road cars last.
pub const CLASS_ORDER: [&str; 10] = ["Formula", "Prototype", "GT2", "GT3", "GT4", "Cup", "TCX", "Race", "Track", "Road"];

pub fn cars(table: &[u8]) -> Vec<CarRow> {
    rows(table, 1)
        .iter()
        .filter(|f| !flag(f, 24) && !flag(f, 18))
        .map(|f| CarRow {
            id: s(f, 1),
            name: s(f, 4),
            brand: s(f, 10),
            year: pb::uint(f, 5).unwrap_or(0),
            class: class_of(&categories(f), pb::uint(f, 41).unwrap_or(0)).into(),
            car_data: s(f, 6),
            release: flag(f, 15),
        })
        .filter(|c| !c.id.is_empty())
        .collect()
}

/// `CarData.general.totalMass` (kg).
pub fn car_mass(car_data: &[u8]) -> Option<f32> {
    let g = pb::parse(pb::bytes(&pb::parse(car_data)?, 1)?)?;
    match pb::get(&g, 1)? {
        pb::Val::I32(b) => Some(f32::from_le_bytes(*b)).filter(|m| m.is_finite() && *m > 0.0),
        _ => None,
    }
}

// ------------------------------------------------------------------ the cache

/// 2: the game's pictures (evoimages.rs) are in the cache too. 3: the liveries (evolivery.rs).
/// 5: free roam spawns. 6: the free roam world (evoworld.rs).
const CACHE_VERSION: u32 = 6;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub version: u32,
    pub package_bytes: u64,
    pub package_mtime: u64,
    pub build_id: Option<String>,
    pub entries: usize,
    pub table_bytes: u64,
    pub extracted_at: u64,
}

fn mtime(p: &Path) -> Option<(u64, u64)> {
    let md = std::fs::metadata(p).ok()?;
    let t = md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some((md.len(), t))
}

fn rel_car(id: &str) -> String {
    format!("cars/{id}.car")
}

/// Copy what we need out of the package into `dir` (via `dir.tmp`, then rename).
pub fn extract(pkg_path: &Path, dir: &Path, build: Option<String>) -> Result<Meta, String> {
    let (bytes, mt) = mtime(pkg_path).ok_or("package not found")?;
    let pkg = Package::open(pkg_path)?;
    let tmp = dir.with_extension("tmp");
    let _ = std::fs::remove_dir_all(&tmp);
    let put = |rel: &str, b: &[u8]| -> Result<(), String> {
        let p = tmp.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&p, b).map_err(|e| format!("{rel}: {e}"))
    };
    for (rel, path) in [("tracks.table", TRACKS_TABLE), ("track_containers.table", CONTAINERS_TABLE), ("cars.table", CARS_TABLE)] {
        put(rel, &pkg.read(path).ok_or(format!("{path} not in the package"))?)?;
    }
    if let Some(b) = pkg.read(LAYOUTS_TABLE) {
        put("track_layouts.table", &b)?;
    }
    if let Some(b) = pkg.read(crate::evofreeroam::SPAWNS_TABLE) {
        put(crate::evofreeroam::SPAWNS_CACHE, &b)?;
    }
    for c in cars(&std::fs::read(tmp.join("cars.table")).unwrap_or_default()) {
        if let Some(b) = pkg.read(&c.car_data) {
            put(&rel_car(&c.id), &b)?;
        }
    }
    let maps: Vec<Entry> = pkg.entries().filter(|e| norm_path(&e.path).starts_with(TRACKMAPS) && e.path.to_lowercase().ends_with(".svg")).cloned().collect();
    for e in maps {
        let name = e.path.rsplit('\\').next().unwrap_or_default().to_lowercase();
        if safe_name(&name) {
            if let Some(b) = pkg.read(&e.path) {
                put(&format!("trackmaps/{name}"), &b)?;
            }
        }
    }
    crate::evolivery::extract(&pkg, &put)?;
    // The game's own pictures (evoimages.rs): only what the launcher shows.
    let layouts: Vec<(String, String)> = layout_events(&tracks(&std::fs::read(tmp.join("tracks.table")).unwrap_or_default()), &containers(&std::fs::read(tmp.join("track_containers.table")).unwrap_or_default()))
        .into_iter()
        .map(|(_, _, c)| (c.track, c.layout))
        .collect();
    let t0 = std::time::Instant::now();
    let r = crate::evoimages::extract(&pkg, &layouts, &put)?;
    crate::evoworld::extract(&pkg, &put)?;
    eprintln!(
        "laptrace-server: EVO pictures: {} tracks, {} cars, {} liveries, {} weather in {:.1} s{}",
        r.tracks,
        r.cars,
        r.liveries,
        r.weather,
        t0.elapsed().as_secs_f32(),
        if r.failed.is_empty() { String::new() } else { format!("; not decoded: {}", r.failed.join(", ")) }
    );
    let meta = Meta {
        version: CACHE_VERSION,
        package_bytes: bytes,
        package_mtime: mt,
        build_id: build,
        entries: pkg.len(),
        table_bytes: pkg.table_bytes,
        extracted_at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()),
    };
    put("meta.json", &serde_json::to_vec_pretty(&meta).unwrap())?;
    let _ = std::fs::remove_dir_all(dir);
    std::fs::rename(&tmp, dir).map_err(|e| e.to_string())?;
    Ok(meta)
}

/// `kyalami-gp.svg`: letters, digits, `_`, `-`, one `.svg`.
pub fn safe_name(n: &str) -> bool {
    n.strip_suffix(".svg").is_some_and(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'))
}

/// What the page gets from the package.
#[derive(Clone, Debug, Default)]
pub struct Content {
    pub tracks: Vec<TrackRow>,
    pub containers: Vec<Container>,
    pub cars: Vec<CarRow>,
    pub mass: HashMap<String, f32>,
    pub maps: Vec<String>,
    /// The game's pictures in the cache, as "<dir>/<file>" under `images/` ("tracks/kyalami-gp.jpg").
    pub images: std::collections::BTreeSet<String>,
    pub liveries: Vec<crate::evolivery::Row>,
    pub meta: Option<Meta>,
    /// Why there is no content, when there is none.
    pub note: Option<String>,
}

impl Content {
    pub fn from_dir(dir: &Path) -> Content {
        let rd = |n: &str| std::fs::read(dir.join(n)).unwrap_or_default();
        let cars = cars(&rd("cars.table"));
        let mass = cars.iter().filter_map(|c| Some((c.id.clone(), car_mass(&std::fs::read(dir.join(rel_car(&c.id))).ok()?)?))).collect();
        let mut maps: Vec<String> = std::fs::read_dir(dir.join("trackmaps"))
            .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        maps.sort();
        let mut images = std::collections::BTreeSet::new();
        for sub in ["tracks", "cars", "liveries", "weather", "freeroam"] {
            for e in std::fs::read_dir(dir.join("images").join(sub)).into_iter().flatten().flatten() {
                images.insert(format!("{sub}/{}", e.file_name().to_string_lossy()));
            }
        }
        Content {
            tracks: tracks(&rd("tracks.table")),
            containers: with_layouts(containers(&rd("track_containers.table")), &rd("track_layouts.table")),
            cars,
            mass,
            maps,
            images,
            liveries: crate::evolivery::load(&rd(crate::evolivery::FILE)),
            meta: serde_json::from_slice(&rd("meta.json")).ok(),
            note: None,
        }
    }

    /// The map file for a layout, if the package has one.
    pub fn map_for(&self, track: &str, layout: &str) -> Option<String> {
        let n = format!("{}.svg", map_slug(track, layout));
        self.maps.binary_search(&n).ok().map(|_| n)
    }

    /// The URL of a cached game picture ("tracks", "kyalami-gp.jpg"), if there is one.
    pub fn image(&self, sub: &str, file: &str) -> Option<String> {
        let k = format!("{sub}/{file}");
        self.images.contains(&k).then(|| format!("/api/evo/image/{k}"))
    }
}

pub fn cache_dir(db_path: &Path) -> PathBuf {
    db_path.parent().map(Path::to_path_buf).unwrap_or_default().join("evo-content-cache")
}

static LOADED: Mutex<Option<(PathBuf, Content)>> = Mutex::new(None);

/// The content, extracting it first if the cache is missing or stale. One
/// extraction at a time (the lock is held across it).
pub fn load(db_path: &Path) -> Content {
    let dir = cache_dir(db_path);
    let paths = Paths::from_env();
    let pkg = paths.install.join("content.kspkg");
    let build = build_id(&paths.install);
    let mut g = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = |m: &Meta| m.version == CACHE_VERSION && mtime(&pkg) == Some((m.package_bytes, m.package_mtime)) && m.build_id == build;
    if let Some((d, c)) = g.as_ref() {
        if *d == dir && c.meta.as_ref().is_some_and(fresh) {
            return c.clone();
        }
    }
    let cached: Option<Meta> = std::fs::read(dir.join("meta.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let c = match cached {
        Some(m) if fresh(&m) => Content::from_dir(&dir),
        _ if !pkg.is_file() => {
            // No package: keep an old cache if there is one, else nothing.
            let mut c = if dir.join("meta.json").is_file() { Content::from_dir(&dir) } else { Content::default() };
            c.note = Some(format!("{} not found", pkg.display()));
            return c;
        }
        _ => match extract(&pkg, &dir, build) {
            Ok(_) => Content::from_dir(&dir),
            Err(e) => {
                eprintln!("laptrace-server: reading EVO content.kspkg failed: {e}");
                let mut c = if dir.join("meta.json").is_file() { Content::from_dir(&dir) } else { Content::default() };
                c.note = Some(format!("Could not read EVO's content package: {e}"));
                return c;
            }
        },
    };
    *g = Some((dir, c.clone()));
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACKS: &[u8] = include_bytes!("../testdata/evo/tracks.table");
    const CONTAINERS: &[u8] = include_bytes!("../testdata/evo/track_containers.table");
    const CARS: &[u8] = include_bytes!("../testdata/evo/cars.table");

    #[test]
    fn reads_the_real_tables() {
        let t = tracks(TRACKS);
        let k = t.iter().find(|t| t.name == "Kyalami").unwrap();
        assert_eq!((k.nation.as_str(), k.continent.as_str(), k.release), ("RSA", "Africa", true));
        assert!(t.iter().find(|t| t.name == "Garage").unwrap().testing_disabled);
        let ev = layout_events(&t, &containers(CONTAINERS));
        let tracks: std::collections::BTreeSet<&str> = ev.iter().map(|(_, t, _)| t.name.as_str()).collect();
        assert_eq!(tracks.len(), 18, "{tracks:?}");
        assert_eq!(ev.iter().filter(|(m, _, _)| *m == Mode::Race).count(), 36);
        assert_eq!(ev.iter().filter(|(m, _, _)| *m == Mode::Practice).count(), 37);
        assert!(!ev.iter().any(|(_, _, c)| c.layout == "Mullenbachschleife"), "test stage 5 is hidden");
        // EVO's own odd name for COTA Club's race event is kept as it is
        assert!(ev.iter().any(|(m, _, c)| *m == Mode::Race && c.event == "Club Time Race"));
    }

    #[test]
    fn cars_with_class() {
        let c = cars(CARS);
        assert_eq!(c.len(), 71);
        let bmw = c.iter().find(|c| c.id == "ks_bmw_m4_gt3").unwrap();
        assert_eq!((bmw.name.as_str(), bmw.brand.as_str(), bmw.year, bmw.class.as_str()), ("BMW M4 GT3 Evo", "BMW", 2025, "GT3"));
        let cls = |id: &str| c.iter().find(|c| c.id == id).unwrap().class.clone();
        assert_eq!(cls("ks_ferrari_488_challenge_evo"), "Cup");
        assert_eq!(cls("ks_ferrari_sf_25"), "Formula");
        assert_eq!(cls("ks_audi_r8_lms_gt4_evo"), "GT4");
        assert_eq!(cls("ks_porsche_935"), "GT2");
        assert_eq!(cls("ks_dallara_exp"), "Track");
        assert_eq!(cls("ks_toyota_gr86"), "Road");
        assert!(c.iter().all(|c| CLASS_ORDER.contains(&c.class.as_str())));
    }

    #[test]
    fn car_mass_from_car_data() {
        // general { totalMass 1385.0, screenName "BMW M4 GT3 Evo" }, as in the real file
        let mut g = vec![0x0d];
        g.extend_from_slice(&1385.0f32.to_le_bytes());
        g.extend_from_slice(b"\x12\x0eBMW M4 GT3 Evo");
        let data = pb::encode(&[pb::Field { num: 1, val: pb::Val::Len(g) }]);
        assert_eq!(car_mass(&data), Some(1385.0));
        assert_eq!(car_mass(b""), None);
    }

    #[test]
    fn rolling_start_from_the_layouts_table() {
        // build 27201243's table: 41 layouts, the Nordschleife-only and test layouts have no rolling start
        let rs = rolling_start_layouts(include_bytes!("../testdata/evo/track_layouts.table"));
        assert!(rs.contains(&("Kyalami".into(), "GP".into())));
        assert!(rs.contains(&("Nurburgring".into(), "Nordschleife".into())));
        assert!(!rs.contains(&("Nurburgring".into(), "Oldtimer".into())));
        assert!(!rs.contains(&("Vallelunga".into(), "01".into())));
        let cs = with_layouts(containers(CONTAINERS), include_bytes!("../testdata/evo/track_layouts.table"));
        let c = cs.iter().find(|c| c.track == "Kyalami" && c.layout == "GP" && c.instant_race).unwrap();
        assert!(c.rolling_start);
        let t = tracks(TRACKS).into_iter().find(|t| t.name == "Kyalami").unwrap();
        let with = track_item(&t, c);
        let without = track_item(&t, &Container { rolling_start: false, ..c.clone() });
        assert_eq!(with, [without.as_slice(), &[0x58, 0x01]].concat(), "field 11 last, varint 1");
        assert!(with_layouts(containers(CONTAINERS), b"").iter().all(|c| !c.rolling_start), "older builds: no table, no field");
    }

    #[test]
    fn slugs_match_the_map_files() {
        assert_eq!(map_slug("Paul Ricard", "Layout 1A-V2"), "paul_ricard-layout_1a-v2");
        assert_eq!(map_slug("Watkins Glen International", "GP Inner Loop"), "watkins_glen_international-gp_inner_loop");
        assert!(safe_name("kyalami-gp.svg"));
        assert!(!safe_name("../x.svg") && !safe_name(".svg") && !safe_name("a.png"));
    }

    /// A tiny package in the real layout: blobs, then a table of `size` bytes, XORed.
    fn fake_pkg(files: &[(&str, &[u8], bool)], size: usize, pad_after: usize) -> Vec<u8> {
        let key = [0xc1, 0x35, 0x11, 0x7d, 0xa9, 0x21, 0x97, 0x9f];
        let mut out = b"blob".to_vec();
        let mut table = vec![0u8; size];
        for (i, (path, body, enc)) in files.iter().enumerate() {
            let off = out.len() as u64;
            let mut b = body.to_vec();
            if *enc {
                xor(&mut b, &key);
            }
            out.extend_from_slice(&b);
            let e = &mut table[i * ENTRY..(i + 1) * ENTRY];
            e[..path.len()].copy_from_slice(path.as_bytes());
            e[0xE4..0xE6].copy_from_slice(&(if *enc { FLAG_XOR } else { 0 }).to_le_bytes());
            e[0xE6..0xE8].copy_from_slice(&(path.len() as u16).to_le_bytes());
            e[0xE8..0xF0].copy_from_slice(&(i as u64 + 7).to_le_bytes());
            e[0xF0..0xF8].copy_from_slice(&(body.len() as u64).to_le_bytes());
            e[0xF8..0x100].copy_from_slice(&off.to_le_bytes());
        }
        out.resize(out.len().div_ceil(8) * 8 + pad_after, 0x55);
        xor(&mut table, &key);
        out.extend_from_slice(&table);
        out
    }

    #[test]
    fn package_reader_finds_the_table_and_decrypts() {
        let dir = std::env::temp_dir().join(format!("laptrace-kspkg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("content.kspkg");
        let files: [(&str, &[u8], bool); 3] = [(TRACKS_TABLE, TRACKS, true), (CARS_TABLE, CARS, false), ("uiresources\\images\\trackmaps\\kyalami-gp.svg", b"<svg/>", true)];
        // the table is the larger of two candidate sizes; the smaller lands in padding
        std::fs::write(&p, fake_pkg(&files, 0x2000, 0)).unwrap();
        let before = std::fs::read(&p).unwrap();
        let pkg = Package::open_with(&p, &[0x1000, 0x2000]).unwrap();
        assert_eq!((pkg.len(), pkg.table_bytes), (3, 0x2000));
        assert_eq!(pkg.read("SYSTEM/tracks.table").unwrap(), TRACKS);
        assert_eq!(pkg.read(CARS_TABLE).unwrap(), CARS);
        assert_eq!(pkg.read("uiresources\\images\\trackmaps\\kyalami-gp.svg").unwrap(), b"<svg/>");
        assert!(pkg.read("nope").is_none());
        let tr = pkg.read(TRACKS_TABLE).unwrap();
        assert_eq!(pkg.read_at(TRACKS_TABLE, 13, 100).unwrap(), tr[13..113], "XOR keyed from the file's first byte");
        assert!(pkg.read_at(TRACKS_TABLE, tr.len() as u64 - 4, 5).is_none(), "past the end");
        assert!(Package::open_with(&p, &[0x1000]).is_err(), "padding is not a table");
        assert_eq!(std::fs::read(&p).unwrap(), before, "the package is never written");
        // a full table: the smaller size lands on a real entry mid-table (build 27201243)
        let many: Vec<(String, Vec<u8>)> = (0..24).map(|i| (format!("content\\f{i:02}.bin"), vec![i as u8; 3])).collect();
        let mut files: Vec<(&str, &[u8], bool)> = many.iter().map(|(p, b)| (p.as_str(), b.as_slice(), true)).collect();
        files.push((TRACKS_TABLE, TRACKS, true));
        std::fs::write(&p, fake_pkg(&files, 0x2000, 0)).unwrap();
        let pkg = Package::open_with(&p, &[0x1000, 0x2000]).unwrap();
        assert_eq!((pkg.len(), pkg.table_bytes), (25, 0x2000), "not the tail of the table");
        assert_eq!(pkg.read(TRACKS_TABLE).unwrap(), TRACKS);
        drop(pkg);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
