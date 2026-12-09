//! The free roam world (EVO 0.10) for #/evo/freeroam: the Eifel map composed
//! from EVO's own world-map tiles, the free roam key art, the time-attack
//! routes and the welcome tips, copied out of `content.kspkg` into the
//! content cache (evocontent.rs). Display only; nothing is written back.
//!
//! The map (build 27201243, docs/evo-launcher.md "Free roam map"):
//! `content\tracks\eifel\generated\chart\{background,roads}_<level>_<x>_<y>`
//! are 1024 x 1024 textures, terrain in BC1 and roads in BC3 with alpha.
//! At level 4 a tile is 8192 m square; tile (x, y) covers world
//! x in [x * 8192, (x + 1) * 8192) and z in [y * 8192, (y + 1) * 8192), with
//! z growing down the picture. Fitted against the free roam towns, whose
//! spawn points land on the built-up areas of the map only this way.

use crate::evocontent::Package;
use crate::evoimages::{self, Rgb};
use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use serde::{Deserialize, Serialize};

pub const CHART: &str = "content\\tracks\\eifel\\generated\\chart\\";
pub const LEVEL: i32 = 4;
/// World metres a level-4 chart tile covers.
pub const TILE_M: f64 = 8192.0;
/// The widest map kept, in pixels.
pub const MAP_MAX_W: usize = 4096;
pub const ART: &str = "uiresources\\images\\tracks\\eifel-freeroam";
pub const ART_W: usize = 1920;
pub const TIME_ATTACKS: &str = "system\\gamemodes\\free_roam.timeattackelements.json";
pub const SPRINTS: &str = "system\\gamemodes\\free_roam.atobelements.json";
pub const WELCOME: &str = "uiresources\\localization\\freeroam\\welcome.en.loc";

/// Cache files (under the content cache): the JSON, and the pictures the
/// image route serves as `/api/evo/image/freeroam/<file>`.
pub const WORLD_JSON: &str = "freeroam/world.json";
pub const IMAGES_DIR: &str = "images/freeroam";

/// Where the map picture sits in the world: world (x, z) at its top-left and bottom-right corners.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MapBounds {
    pub w: usize,
    pub h: usize,
    pub x0: f64,
    pub z0: f64,
    pub x1: f64,
    pub z1: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Point {
    pub name: String,
    pub x: f32,
    pub z: f32,
}

/// A time attack / A-to-B road: its start, way points and finish.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Route {
    pub name: String,
    pub points: Vec<Point>,
    /// "Time attack", "A to B".
    pub kinds: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Tip {
    pub title: String,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Tips {
    pub title: String,
    pub intro: String,
    pub sections: Vec<Tip>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct World {
    pub map: Option<MapBounds>,
    pub art: bool,
    pub routes: Vec<Route>,
    pub tips: Option<Tips>,
}

/// `background_4_-3_2.texture` -> (-3, 2), for the level asked.
pub fn tile_of(path: &str, level: i32) -> Option<(i32, i32)> {
    let n = path.to_lowercase();
    let rest = n.strip_prefix(CHART)?.strip_prefix(&format!("background_{level}_"))?.strip_suffix(".texture")?;
    let (x, y) = rest.split_once('_')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// The routes in one of EVO's free roam element files. Time attacks list
/// `points`; A-to-B elements have `start`, `int_points`, `finish`. The
/// detection zone and EVO's test roads are left out.
pub fn routes(json: &[u8], kind: &str) -> Vec<Route> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(json) else { return vec![] };
    let pos = |p: &serde_json::Value| -> Option<Point> {
        let at = &p["transform"]["position"];
        Some(Point { name: p["name"].as_str()?.to_string(), x: at["x"].as_f64()? as f32, z: at["z"].as_f64()? as f32 })
    };
    let mut out = vec![];
    for e in v["elements"].as_array().into_iter().flatten() {
        let Some(name) = e["name"].as_str() else { continue };
        if name.to_lowercase().starts_with("test") {
            continue;
        }
        let raw: Vec<&serde_json::Value> = if let Some(ps) = e["points"].as_array() {
            ps.iter().collect()
        } else {
            std::iter::once(&e["start"]).chain(e["int_points"].as_array().into_iter().flatten()).chain(std::iter::once(&e["finish"])).collect()
        };
        let points: Vec<Point> = raw.into_iter().filter_map(pos).filter(|p| !p.name.ends_with("Detection")).collect();
        if points.len() >= 2 {
            out.push(Route { name: name.to_string(), points, kinds: vec![kind.to_string()] });
        }
    }
    out
}

/// Time attacks and A-to-B runs on the same road become one route with both kinds.
pub fn merge_routes(mut a: Vec<Route>, b: Vec<Route>) -> Vec<Route> {
    for r in b {
        match a.iter_mut().find(|x| x.name == r.name) {
            Some(x) => x.kinds.extend(r.kinds),
            None => a.push(r),
        }
    }
    a
}

/// EVO's welcome text: `# title`, an intro, `## _**HEADING**_` sections. The emphasis marks are dropped.
pub fn tips(loc: &str) -> Option<Tips> {
    let clean = |s: &str| s.replace(['_', '*'], "").trim().to_string();
    let mut t = Tips::default();
    for line in loc.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(h) = line.strip_prefix("## ") {
            t.sections.push(Tip { title: clean(h), text: String::new() });
        } else if let Some(h) = line.strip_prefix("# ") {
            t.title = clean(h);
        } else {
            let line = clean(line);
            if line.is_empty() {
                continue;
            }
            let into = match t.sections.last_mut() {
                Some(s) => &mut s.text,
                None => &mut t.intro,
            };
            if !into.is_empty() {
                into.push('\n');
            }
            into.push_str(&line);
        }
    }
    (!t.title.is_empty() || !t.sections.is_empty()).then_some(t)
}

fn differs(a: &[u8], b: &[u8]) -> bool {
    a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > 10)
}

/// The map: every level-4 tile, roads over terrain, cropped to the land (the
/// sea colour around it is EVO's own), at most [`MAP_MAX_W`] wide.
pub fn compose(pkg: &Package) -> Option<(Rgb, MapBounds)> {
    let tiles: Vec<(i32, i32)> = pkg.entries().filter_map(|e| tile_of(&e.path, LEVEL)).collect();
    let (tx0, ty0) = (tiles.iter().map(|t| t.0).min()?, tiles.iter().map(|t| t.1).min()?);
    let (tx1, ty1) = (tiles.iter().map(|t| t.0).max()?, tiles.iter().map(|t| t.1).max()?);
    let base = |kind: &str, (x, y): (i32, i32)| format!("{CHART}{kind}_{LEVEL}_{x}_{y}");
    let ts = evoimages::header(&pkg.read(&format!("{}.texture", base("background", tiles[0])))?)?.width as usize;
    if ts == 0 {
        return None;
    }
    // Pass 1: the sea colour (the top-left corner of the top-left tile) and the land's extent.
    let corner = tiles.iter().min_by_key(|t| (t.1, t.0)).copied()?;
    let sea: [u8; 3] = {
        let t = evoimages::load_rgba(pkg, &base("background", corner), 0)?;
        [t.px[0], t.px[1], t.px[2]]
    };
    let (mut l, mut t, mut r, mut b) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for &tile in &tiles {
        let Some(img) = evoimages::load_rgba(pkg, &base("background", tile), 0) else { continue };
        if img.w != ts || img.h != ts {
            continue;
        }
        let (ox, oy) = ((tile.0 - tx0) as usize * ts, (tile.1 - ty0) as usize * ts);
        for (i, p) in img.px.chunks_exact(4).enumerate() {
            if differs(&p[..3], &sea) {
                let (x, y) = (ox + i % ts, oy + i / ts);
                (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
            }
        }
    }
    if l > r || t > b {
        return None;
    }
    let (gw, gh) = ((tx1 - tx0 + 1) as usize * ts, (ty1 - ty0 + 1) as usize * ts);
    let m = ts / 16;
    let (cx, cy) = (l.saturating_sub(m), t.saturating_sub(m));
    let (cw, ch) = ((r + m + 1).min(gw) - cx, (b + m + 1).min(gh) - cy);
    // Pass 2: terrain, then roads over it, into the crop.
    let mut px: Vec<u8> = sea.iter().copied().cycle().take(cw * ch * 3).collect();
    for &tile in &tiles {
        let (ox, oy) = ((tile.0 - tx0) as usize * ts, (tile.1 - ty0) as usize * ts);
        if ox + ts <= cx || oy + ts <= cy || ox >= cx + cw || oy >= cy + ch {
            continue;
        }
        for kind in ["background", "roads"] {
            let Some(img) = evoimages::load_rgba(pkg, &base(kind, tile), 0) else { continue };
            if img.w != ts || img.h != ts {
                continue;
            }
            for y in oy.max(cy)..(oy + ts).min(cy + ch) {
                for x in ox.max(cx)..(ox + ts).min(cx + cw) {
                    let s = ((y - oy) * ts + (x - ox)) * 4;
                    let d = ((y - cy) * cw + (x - cx)) * 3;
                    let a = img.px[s + 3] as u32;
                    for c in 0..3 {
                        px[d + c] = ((img.px[s + c] as u32 * a + px[d + c] as u32 * (255 - a)) / 255) as u8;
                    }
                }
            }
        }
    }
    let k = TILE_M / ts as f64;
    let at = |u: usize, tile0: i32| tile0 as f64 * TILE_M + u as f64 * k;
    let img = evoimages::resize(&Rgb { w: cw, h: ch, px }, MAP_MAX_W);
    let bounds = MapBounds { w: img.w, h: img.h, x0: at(cx, tx0), z0: at(cy, ty0), x1: at(cx + cw, tx0), z1: at(cy + ch, ty0) };
    Some((img, bounds))
}

/// Copy the world into the cache; a free roam that is missing (before 0.10) leaves nothing.
pub fn extract(pkg: &Package, put: &(dyn Fn(&str, &[u8]) -> Result<(), String> + Sync)) -> Result<(), String> {
    let mut w = World {
        routes: merge_routes(
            pkg.read(TIME_ATTACKS).map(|b| routes(&b, "Time attack")).unwrap_or_default(),
            pkg.read(SPRINTS).map(|b| routes(&b, "A to B")).unwrap_or_default(),
        ),
        tips: pkg.read(WELCOME).and_then(|b| tips(&String::from_utf8_lossy(&b))),
        ..Default::default()
    };
    if let Some((img, bounds)) = compose(pkg) {
        if let Some(j) = evoimages::jpeg(&img, 82) {
            put(&format!("{IMAGES_DIR}/map.jpg"), &j)?;
            w.map = Some(bounds);
        }
    }
    if pkg.read(&format!("{ART}.texture")).is_some() {
        if let Some(j) = evoimages::load(pkg, ART, ART_W).and_then(|i| evoimages::jpeg(&evoimages::resize(&i, ART_W), 85)) {
            put(&format!("{IMAGES_DIR}/art.jpg"), &j)?;
            w.art = true;
        }
    }
    if w.map.is_some() || w.art || !w.routes.is_empty() || w.tips.is_some() {
        put(WORLD_JSON, &serde_json::to_vec(&w).map_err(|e| e.to_string())?)?;
    }
    Ok(())
}

/// What the page gets: the world, with the pictures' URLs.
#[derive(Serialize, Default)]
pub struct WorldOut {
    #[serde(flatten)]
    pub world: World,
    pub map_url: Option<String>,
    pub art_url: Option<String>,
}

async fn world_http(State(app): State<crate::Shared>) -> Result<Json<WorldOut>, StatusCode> {
    let db = app.db_path.clone();
    let c = tokio::task::spawn_blocking(move || crate::evocontent::load(&db)).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let dir = crate::evocontent::cache_dir(&app.db_path);
    let world: World = std::fs::read(dir.join(WORLD_JSON)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let v = c.meta.as_ref().map_or(0, |m| m.extracted_at);
    let url = |f: &str| c.image("freeroam", f).map(|u| format!("{u}?v={v}"));
    Ok(Json(WorldOut { map_url: world.map.as_ref().and(url("map.jpg")), art_url: world.art.then(|| url("art.jpg")).flatten(), world }))
}

pub fn routes_http() -> Router<crate::Shared> {
    Router::new().route("/api/evo/freeroam/world", get(world_http))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_names() {
        assert_eq!(tile_of("content\\tracks\\eifel\\generated\\chart\\background_4_-3_2.texture", 4), Some((-3, 2)));
        assert_eq!(tile_of("Content\\Tracks\\Eifel\\Generated\\Chart\\Background_4_0_0.texture", 4), Some((0, 0)));
        assert_eq!(tile_of("content\\tracks\\eifel\\generated\\chart\\background_3_0_0.texture", 4), None);
        assert_eq!(tile_of("content\\tracks\\eifel\\generated\\chart\\roads_4_0_0.texture", 4), None);
        assert_eq!(tile_of("content\\tracks\\eifel\\generated\\chart\\background_4_0_0.texturemips", 4), None);
    }

    fn p(name: &str, x: f32, z: f32) -> String {
        format!(r#"{{"name":"{name}","transform":{{"position":{{"x":{x},"y":500,"z":{z}}}}}}}"#)
    }

    #[test]
    fn time_attacks_and_sprints_become_one_route() {
        let ta = format!(
            r#"{{"elements":[{{"name":"Quiddelbach","points":[{},{},{},{}]}},{{"name":"TestMesh","points":[{},{}]}}]}}"#,
            p("Quiddelbach Detection", 1009.0, 5853.0),
            p("Quiddelbach Start", 1092.0, 5723.0),
            p("Quiddelbach 0", 1508.0, 5257.0),
            p("Quiddelbach Finish", 1803.0, 4637.0),
            p("TestMesh Start", 0.0, 0.0),
            p("TestMesh Finish", 1.0, 1.0),
        );
        let ab = format!(
            r#"{{"elements":[{{"name":"Quiddelbach","detection":{},"start":{},"int_points":[{}],"finish":{}}},{{"name":"Herschbroich","start":{},"int_points":[],"finish":{}}}]}}"#,
            p("Quiddelbach Detection", 1009.0, 5853.0),
            p("Quiddelbach Start", 1092.0, 5723.0),
            p("Quiddelbach 0", 1508.0, 5257.0),
            p("Quiddelbach Finish", 1803.0, 4637.0),
            p("Herschbroich Start", 4941.0, 4180.0),
            p("Herschbroich Finish", 3158.0, 2302.0),
        );
        let a = routes(ta.as_bytes(), "Time attack");
        assert_eq!(a.len(), 1, "the test road is left out");
        assert_eq!(a[0].points.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Quiddelbach Start", "Quiddelbach 0", "Quiddelbach Finish"]);
        let b = routes(ab.as_bytes(), "A to B");
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].points, a[0].points, "both files describe the same road");
        let m = merge_routes(a, b);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].kinds, ["Time attack", "A to B"]);
        assert_eq!(m[1].kinds, ["A to B"]);
        assert!(routes(b"not json", "x").is_empty());
    }

    #[test]
    fn welcome_tips() {
        let loc = "# WELCOME IN EIFEL REGION!\r\nBefore you set off, a few tips.\r\n**\r\n## _**WORLD MAP**_\r\nOpen the _World Map_ from the *Pause Menu*.\r\nIt shows places.\r\n## _**CAR RESET**_\r\nBack on the road.\r\n";
        let t = tips(loc).unwrap();
        assert_eq!(t.title, "WELCOME IN EIFEL REGION!");
        assert_eq!(t.intro, "Before you set off, a few tips.");
        assert_eq!(t.sections.len(), 2);
        assert_eq!(t.sections[0], Tip { title: "WORLD MAP".into(), text: "Open the World Map from the Pause Menu.\nIt shows places.".into() });
        assert_eq!(t.sections[1].title, "CAR RESET");
        assert_eq!(tips(""), None);
    }
}
