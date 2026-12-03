//! The game's own ideal racing line (#204), for drawing on the track map, the
//! road-scale follow view and the corner views.
//!
//! - AC: the AI line in `ai/fast_lane.ai` (parsed by edges.rs) is the line the
//!   AI drives, so its centre points are the ideal line.
//! - AC EVO: `content\tracks\<track>\layouts\<layout>.ideal_line.aisplinedata`
//!   inside `content.kspkg` (read-only, through evocontent::Package):
//!   protobuf `{1: {1: [node {1: {1 x, 2 y, 3 z}, 2 metres, 3 index}], 2 length}}`,
//!   one node every ~1.7 m (the layout found by ml/laptrace_ml/edges.py, #201).
//!   EVO's world is the same left-handed x/z as the laps' samples.
//!
//! Lines are cached in memory per track/layout and, for EVO, on disk under
//! `<data>/ideal-line-cache/` stamped with the package's size and mtime, so the
//! 64 MiB file table is read once per package version. Nothing is ever written
//! next to the game.

use crate::evocontent;
use crate::evolaunch::pb;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct IdealLine {
    /// World (x, z) of each point, in driving order.
    pub points: Vec<[f32; 2]>,
    /// Distance along the line from its first point, metres.
    pub d: Vec<f32>,
    /// Length of the closed line, metres.
    pub length: f32,
    /// Where it came from, for the page's hint.
    pub source: String,
}

// ------------------------------------------------------------------ EVO

fn num(v: &pb::Val) -> Option<f32> {
    match v {
        pb::Val::I32(b) => Some(f32::from_le_bytes(*b)),
        pb::Val::I64(b) => Some(f64::from_le_bytes(*b) as f32),
        pb::Val::Varint(n) => Some(*n as f32),
        pb::Val::Len(_) => None,
    }
}

fn vec3(b: &[u8]) -> Option<[f32; 3]> {
    let f = pb::parse(b)?;
    let c = |n| pb::get(&f, n).and_then(num).unwrap_or(0.0);
    Some([c(1), c(2), c(3)])
}

/// An `.ideal_line.aisplinedata` file: the nodes' world (x, z), in order.
pub fn parse_evo(raw: &[u8]) -> Option<IdealLine> {
    let top = pb::parse(raw)?;
    let spline = pb::parse(pb::bytes(&top, 1)?)?;
    let mut points = Vec::new();
    for node in spline.iter().filter(|f| f.num == 1) {
        let pb::Val::Len(nb) = &node.val else { continue };
        let nf = pb::parse(nb)?;
        let p = vec3(pb::bytes(&nf, 1)?)?;
        if p.iter().all(|v| v.is_finite()) {
            points.push([p[0], p[2]]);
        }
    }
    if points.len() < 10 {
        return None;
    }
    Some(with_distance(points, "AC EVO's ideal line (content.kspkg)"))
}

fn with_distance(points: Vec<[f32; 2]>, source: &str) -> IdealLine {
    let mut d = Vec::with_capacity(points.len());
    let mut acc = 0f32;
    for (i, p) in points.iter().enumerate() {
        if i > 0 {
            acc += dist(points[i - 1], *p);
        }
        d.push(acc);
    }
    let close = match (points.first(), points.last()) {
        (Some(a), Some(z)) => dist(*a, *z),
        _ => 0.0,
    };
    IdealLine { points, d, length: acc + close, source: source.to_string() }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Letters and digits only, lower case: "Layout 1A-V2" and "layout_1a_v2" both give "layout1av2".
fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

const SUFFIX: &str = ".ideal_line.aisplinedata";

/// The package path of a layout's ideal line, from the package's file list.
/// `folder` is the track's folder from tracks.table (`content\tracks\kyalami`).
/// The layout's file is `layout_<layout>` ("GP" → layout_gp); a track with one
/// line (Laguna Seca's `layout_laguna_seca`, Mount Panorama's `track_layout`)
/// uses it whatever the layout is called. `_dst` variants are skipped.
pub fn evo_file<'a>(paths: impl Iterator<Item = &'a str>, folder: &str, layout: &str) -> Option<String> {
    let dir = format!("{}\\layouts\\", folder.to_lowercase().replace('/', "\\"));
    let mut cands: Vec<(String, String)> = paths
        .map(|p| p.to_lowercase().replace('/', "\\"))
        .filter_map(|p| {
            let stem = p.strip_prefix(&dir)?.strip_suffix(SUFFIX)?.to_string();
            (!stem.contains('\\') && !stem.ends_with("_dst")).then_some((stem, p))
        })
        .collect();
    cands.sort();
    let want = squash(layout);
    let hit = cands.iter().find(|(s, _)| {
        let s = squash(s);
        s == want || s == format!("layout{want}")
    });
    match hit {
        Some((_, p)) => Some(p.clone()),
        None if cands.len() == 1 => Some(cands[0].1.clone()),
        None => None,
    }
}

/// `content\tracks\<folder>` for a track's display name ("Kyalami"), from the cached tables.
pub(crate) fn evo_folder(content: &evocontent::Content, track: &str) -> String {
    content
        .tracks
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(track) && !t.folder.is_empty())
        .map(|t| t.folder.clone())
        .unwrap_or_else(|| format!("content\\tracks\\{}", track.to_lowercase().replace(' ', "_")))
}

#[derive(Serialize, Deserialize)]
struct DiskCache {
    stamp: (u64, u64),
    line: IdealLine,
}

fn stamp(p: &Path) -> Option<(u64, u64)> {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some((m.len(), t))
}

fn cache_file(db_path: &Path, game: &str, track: &str, layout: &str) -> PathBuf {
    let safe = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect::<String>();
    db_path.parent().map(Path::to_path_buf).unwrap_or_default().join("ideal-line-cache").join(format!("{game}-{}-{}.json", safe(track), safe(layout)))
}

fn load_evo(db_path: &Path, track: &str, layout: &str) -> Result<IdealLine, String> {
    let pkg_path = crate::evomods::Paths::from_env().install.join("content.kspkg");
    let st = stamp(&pkg_path).ok_or_else(|| format!("{} not found", pkg_path.display()))?;
    let cf = cache_file(db_path, "evo", track, layout);
    if let Some(c) = std::fs::read(&cf).ok().and_then(|b| serde_json::from_slice::<DiskCache>(&b).ok()) {
        if c.stamp == st {
            return Ok(c.line);
        }
    }
    let content = evocontent::load(db_path);
    let folder = evo_folder(&content, track);
    let pkg = evocontent::Package::open(&pkg_path)?;
    let file = evo_file(pkg.entries().map(|e| e.path.as_str()), &folder, layout).ok_or_else(|| format!("no ideal line for {track} {layout} in the package"))?;
    let raw = pkg.read(&file).ok_or("could not read the ideal line")?;
    let line = parse_evo(&raw).ok_or("could not parse the ideal line")?;
    if let Some(dir) = cf.parent() {
        let _ = std::fs::create_dir_all(dir);
        let tmp = cf.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec(&DiskCache { stamp: st, line: line.clone() }).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(&tmp, &cf);
        }
    }
    Ok(line)
}

// ------------------------------------------------------------------ AC

pub fn from_ac(e: &crate::edges::Edges) -> Option<IdealLine> {
    if e.approx || e.center.len() < 10 {
        return None;
    }
    let mut l = with_distance(e.center.clone(), "AC's AI line (fast_lane.ai)");
    if e.length > 0.0 {
        l.length = e.length;
    }
    Some(l)
}

fn load_ac(ac_root: &Path, track: &str, layout: &str) -> Result<IdealLine, String> {
    let path = crate::edges::find(ac_root, track, layout).ok_or("no fast_lane.ai for this track")?;
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let e = crate::edges::parse(&bytes).ok_or("could not parse fast_lane.ai")?;
    from_ac(&e).ok_or_else(|| "fast_lane.ai has no line".into())
}

// ------------------------------------------------------------------ cached entry point

type Key = (String, String, String);
static CACHE: Mutex<Option<HashMap<Key, Arc<IdealLine>>>> = Mutex::new(None);

/// The ideal line for a game/track/layout, or why there is none.
pub fn get(ac_root: &Path, db_path: &Path, game: &str, track: &str, layout: &str) -> Result<Arc<IdealLine>, String> {
    let key = (game.to_string(), track.to_string(), layout.to_string());
    if let Some(l) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&key)) {
        return Ok(l.clone());
    }
    let line = Arc::new(match game {
        "ac" | "" => load_ac(ac_root, track, layout)?,
        "evo" => load_evo(db_path, track, layout)?,
        g => return Err(format!("no ideal line for {g}")),
    });
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(key, line.clone());
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pb::{Field, Val};

    fn f32f(num: u32, v: f32) -> Field {
        Field { num, val: Val::I32(v.to_le_bytes()) }
    }
    fn msg(num: u32, inner: &[Field]) -> Field {
        Field { num, val: Val::Len(pb::encode(inner)) }
    }

    /// A synthetic .aisplinedata in the real shape: a 100 m square, a node every 10 m.
    fn spline() -> Vec<u8> {
        let mut nodes = Vec::new();
        let mut k = 0u64;
        for side in 0..4 {
            for s in 0..10 {
                let t = s as f32 * 10.0;
                let (x, z) = match side {
                    0 => (t, 0.0),
                    1 => (100.0, t),
                    2 => (100.0 - t, 100.0),
                    _ => (0.0, 100.0 - t),
                };
                nodes.push(msg(1, &[msg(1, &[f32f(1, x), f32f(2, 5.0), f32f(3, z)]), f32f(2, k as f32 * 10.0), Field { num: 3, val: Val::Varint(k) }]));
                k += 1;
            }
        }
        nodes.push(f32f(2, 400.0));
        pb::encode(&[msg(1, &nodes)])
    }

    #[test]
    fn parses_an_evo_spline() {
        let l = parse_evo(&spline()).unwrap();
        assert_eq!(l.points.len(), 40);
        assert_eq!(l.points[0], [0.0, 0.0]);
        assert_eq!(l.points[11], [100.0, 10.0], "x and z, not y");
        assert_eq!(l.d[10], 100.0);
        assert!((l.length - 400.0).abs() < 1e-3, "{}", l.length);
    }

    #[test]
    fn refuses_garbage() {
        assert!(parse_evo(b"").is_none());
        assert!(parse_evo(&[0xff, 0xff, 0xff]).is_none());
        assert!(parse_evo(&pb::encode(&[msg(1, &[])])).is_none());
    }

    #[test]
    fn finds_the_layout_file() {
        let files = [
            "content\\tracks\\kyalami\\layouts\\layout_gp.ideal_line.aisplinedata",
            "content\\tracks\\kyalami\\layouts\\layout_gp.trackcontrolpoints",
            "content\\tracks\\laguna_seca\\layouts\\layout_laguna_seca.ideal_line.aisplinedata",
            "content\\tracks\\mount_panorama\\layouts\\track_layout.ideal_line.aisplinedata",
            "content\\tracks\\cota\\layouts\\layout_club.ideal_line.aisplinedata",
            "content\\tracks\\cota\\layouts\\layout_club.ideal_line_dst.aisplinedata",
            "content\\tracks\\cota\\layouts\\layout_gp.ideal_line.aisplinedata",
            "content\\tracks\\paul_ricard\\layouts\\layout_1a_v2.ideal_line.aisplinedata",
            "content\\tracks\\paul_ricard\\layouts\\layout_3a.ideal_line.aisplinedata",
            "content\\tracks\\nurburgring\\content\\layouts\\layout_24h.ideal_line.aisplinedata",
            "content\\tracks\\nurburgring\\layouts\\layout_24h.ideal_line.aisplinedata",
            "content\\tracks\\nurburgring\\layouts\\layout_sprint.ideal_line.aisplinedata",
        ];
        let f = |folder: &str, layout: &str| evo_file(files.iter().copied(), folder, layout);
        assert_eq!(f("content\\tracks\\kyalami", "GP").as_deref(), Some(files[0]));
        assert_eq!(f("content\\tracks\\laguna_seca", "GP").as_deref(), Some(files[2]), "the only line");
        assert_eq!(f("content\\tracks\\mount_panorama", "GP").as_deref(), Some(files[3]));
        assert_eq!(f("content\\tracks\\cota", "Club").as_deref(), Some(files[4]), "not the _dst one");
        assert_eq!(f("Content/Tracks/Paul_Ricard", "Layout 1A-V2").as_deref(), Some(files[7]));
        assert_eq!(f("content\\tracks\\nurburgring", "24h").as_deref(), Some(files[10]), "the layouts dir, not content\\layouts");
        assert_eq!(f("content\\tracks\\cota", "National"), None, "two others, no match: no guess");
        assert_eq!(f("content\\tracks\\nowhere", "GP"), None);
    }

    #[test]
    fn ac_line_is_the_ai_lines_centre() {
        let e = crate::edges::Edges {
            center: (0..20).map(|i| [i as f32, 0.0]).collect(),
            left: vec![],
            right: vec![],
            d: vec![],
            speed: vec![],
            radius: vec![],
            length: 40.0,
            approx: false,
            laps: 0,
        };
        let l = from_ac(&e).unwrap();
        assert_eq!(l.points.len(), 20);
        assert_eq!(l.d[19], 19.0);
        assert_eq!(l.length, 40.0);
        assert!(from_ac(&crate::edges::Edges { approx: true, ..e }).is_none(), "driven-lap edges are not an ideal line");
    }

    #[test]
    fn cache_file_names_are_safe() {
        let p = cache_file(Path::new("/data/laptrace.db"), "evo", "../Kyalami", "GP/x");
        assert_eq!(p, PathBuf::from("/data/ideal-line-cache/evo-___kyalami-gp_x.json"));
    }
}
