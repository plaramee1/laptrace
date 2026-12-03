//! Ghost car in AC through the CSP app (#205).
//!
//! The in-game app (csp-app/laptrace/ghost.lua) asks which lap to show for the
//! track and car it is on, downloads that lap's path once, and draws it time-
//! synced to the player's own lap timer. Which lap is a setting chosen in the
//! web app: off, my best, the RL driver's best, or one pinned lap.
//!
//! Both answers are plain text, not JSON, so the Lua side parses them with a
//! few `string.match` calls:
//!
//! `GET /api/cspghost/pick?track=&layout=&car=`
//!   `lap <id> <lap_ms> <label>` or `none <reason>`
//! `GET /api/cspghost/lap/{id}`
//!   `laptrace-ghost 1 <id> <lap_ms> <n>` then n lines `t_ms x y z`
//!   (time in ms from the line, AC world metres), thinned to 20 Hz.

use crate::recorder;
use crate::store;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

const SETTING_KEY: &str = "cspghost";
/// Points closer together in time than this are dropped (20 Hz is smooth once
/// interpolated, and keeps a 2-minute lap near 100 KB of text).
const MIN_STEP_MS: f32 = 50.0;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    #[default]
    Best,
    Rl,
    Lap,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Settings {
    #[serde(default)]
    pub mode: Mode,
    /// The pinned lap for `Mode::Lap`.
    #[serde(default)]
    pub lap_id: Option<i64>,
}

pub fn load(conn: &Connection) -> Settings {
    store::setting(conn, SETTING_KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save(conn: &Connection, s: &Settings) -> rusqlite::Result<()> {
    store::set_setting(conn, SETTING_KEY, &serde_json::to_string(s).unwrap_or_default())
}

#[derive(Deserialize, Debug, Default, Clone)]
pub struct Where {
    #[serde(default)]
    pub track: String,
    #[serde(default)]
    pub layout: String,
    #[serde(default)]
    pub car: String,
}

#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Pick {
    pub id: i64,
    pub lap_ms: i32,
    pub label: String,
}

/// The fastest valid timed lap of a source on an AC track/layout, same car first.
fn fastest(conn: &Connection, source: &str, w: &Where, same_car: bool) -> rusqlite::Result<Option<(i64, i32, String)>> {
    conn.query_row(
        "SELECT id, lap_ms, car FROM laps
          WHERE game = 'ac' AND track = ?1 AND layout = ?2 AND source = ?3 AND (?4 = 0 OR car = ?5)
            AND valid = 1 AND kind = 'timed' AND excluded = 0 AND lap_ms > 0
          ORDER BY lap_ms, id LIMIT 1",
        params![w.track, w.layout, source, same_car as i32, w.car],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()
}

/// Which lap the in-game app should show where it is, or why none.
pub fn pick(conn: &Connection, s: &Settings, w: &Where) -> Result<Pick, String> {
    let db = |e: rusqlite::Error| e.to_string();
    if w.track.is_empty() {
        return Err("no track".into());
    }
    match s.mode {
        Mode::Off => Err("ghost is off".into()),
        Mode::Best => match fastest(conn, "player", w, true).map_err(db)? {
            Some((id, ms, _)) => Ok(Pick { id, lap_ms: ms, label: "My best".into() }),
            None => Err("no valid lap of yours in this car here yet".into()),
        },
        Mode::Rl => {
            let hit = match fastest(conn, crate::ghost::SOURCE, w, true).map_err(db)? {
                Some(h) => Some(h),
                None => fastest(conn, crate::ghost::SOURCE, w, false).map_err(db)?,
            };
            match hit {
                Some((id, ms, car)) if car == w.car => Ok(Pick { id, lap_ms: ms, label: crate::ghost::LABEL.into() }),
                Some((id, ms, car)) => Ok(Pick { id, lap_ms: ms, label: format!("{} ({car})", crate::ghost::LABEL) }),
                None => Err("no RL driver lap on this track".into()),
            }
        }
        Mode::Lap => {
            let id = s.lap_id.ok_or("no lap pinned")?;
            let row: Option<(String, String, String, i32, String, String)> = conn
                .query_row("SELECT game, track, layout, lap_ms, driver, source FROM laps WHERE id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
                })
                .optional()
                .map_err(db)?;
            let (game, track, layout, ms, driver, source) = row.ok_or(format!("lap #{id} is gone"))?;
            if game != "ac" || track != w.track || layout != w.layout {
                return Err(format!("pinned lap #{id} is on {track}{}", if layout.is_empty() { String::new() } else { format!(" {layout}") }));
            }
            let label = if source == "player" { format!("Lap #{id}") } else { format!("{driver} #{id}") };
            Ok(Pick { id, lap_ms: ms, label })
        }
    }
}

/// One line of `pick` for the app: no newlines or tabs in the label.
pub fn pick_text(p: &Result<Pick, String>) -> String {
    let clean = |s: &str| s.replace(['\n', '\r', '\t'], " ");
    match p {
        Ok(p) => format!("lap {} {} {}\n", p.id, p.lap_ms, clean(&p.label)),
        Err(e) => format!("none {}\n", clean(e)),
    }
}

/// The lap's path as text: header, then `t x y z` per point, thinned to
/// `MIN_STEP_MS` and with the time running forward only.
pub fn path_text(id: i64, lap_ms: i32, blob: &[u8]) -> String {
    let cols = recorder::decode_columns(blob);
    let (t, x, y, z) = (&cols[0], &cols[8], &cols[9], &cols[10]);
    let mut lines = Vec::with_capacity(t.len());
    let mut last: Option<f32> = None;
    for i in 0..t.len() {
        if !(t[i].is_finite() && x[i].is_finite() && y[i].is_finite() && z[i].is_finite()) {
            continue;
        }
        let keep = match last {
            None => true,
            Some(l) => t[i] >= l + MIN_STEP_MS || (i + 1 == t.len() && t[i] > l),
        };
        if keep {
            lines.push(format!("{:.0} {:.2} {:.2} {:.2}", t[i], x[i], y[i], z[i]));
            last = Some(t[i]);
        }
    }
    let mut out = format!("laptrace-ghost 1 {id} {lap_ms} {}\n", lines.len());
    for l in lines {
        out.push_str(&l);
        out.push('\n');
    }
    out
}

/// What the app last asked for, for the chooser to show ("AC asked 3 s ago…").
#[derive(Serialize, Clone, Debug)]
pub struct LastAsk {
    pub at_ms: i64,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub pick: Option<Pick>,
    pub reason: Option<String>,
}

static LAST: Mutex<Option<LastAsk>> = Mutex::new(None);

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn text(body: String) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], body)
}

pub async fn pick_http(State(app): State<crate::Shared>, Query(w): Query<Where>) -> Result<impl IntoResponse, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let p = pick(&conn, &load(&conn), &w);
        *LAST.lock().unwrap() = Some(LastAsk {
            at_ms: now_ms(),
            track: w.track.clone(),
            layout: w.layout.clone(),
            car: w.car.clone(),
            pick: p.as_ref().ok().cloned(),
            reason: p.as_ref().err().cloned(),
        });
        Ok(text(pick_text(&p)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

pub async fn lap_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>) -> Result<impl IntoResponse, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let (_, lap_ms, blob) = store::lap_with_context(&conn, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)?;
        Ok(text(path_text(id, lap_ms, &blob)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// GET /api/cspghost/settings: the setting plus what the app last asked.
pub async fn settings_get(State(app): State<crate::Shared>) -> Result<Json<serde_json::Value>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let last = LAST.lock().unwrap().clone();
        Ok(Json(serde_json::json!({ "settings": load(&conn), "last": last, "now_ms": now_ms() })))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

pub async fn settings_put(State(app): State<crate::Shared>, Json(s): Json<Settings>) -> Result<Json<Settings>, (StatusCode, String)> {
    if s.mode == Mode::Lap && s.lap_id.is_none() {
        return Err((StatusCode::BAD_REQUEST, "pick a lap to pin".into()));
    }
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        save(&conn, &s).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(s))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{FinishedLap, LapKind, Sample};
    use crate::store::{Context, LapSetup, Owner};
    use std::path::Path;

    fn db() -> Connection {
        store::open(Path::new(":memory:")).unwrap()
    }

    fn ctx(track: &str, layout: &str, car: &str) -> Context {
        Context { game: "ac".into(), track: track.into(), layout: layout.into(), car: car.into(), driver: "".into(), track_length_m: 2400.0 }
    }

    fn add(conn: &Connection, c: &Context, ms: i32, valid: bool, source: &'static str) -> i64 {
        let n = 1000; // ~10 ms apart for a 10 s lap
        let samples = (0..n)
            .map(|i| {
                let f = i as f32 / n as f32;
                Sample { t_ms: f * ms as f32, pos: f, speed_kmh: 120.0, x: (f * 6.283).cos() * 300.0, y: 12.5, z: (f * 6.283).sin() * 300.0, ..Default::default() }
            })
            .collect();
        let lap = FinishedLap { lap_number: 1, lap_ms: ms, sector_ms: vec![], valid, kind: LapKind::Timed, invalid_reason: None, samples, tyres: None, events: None, balance: None };
        store::insert(conn, c, &lap, &LapSetup::default(), &Owner { source, tag: None }).unwrap()
    }

    fn here() -> Where {
        Where { track: "rt_lime_rock_park".into(), layout: "no_chicane".into(), car: "ks_mazda_mx5_cup".into() }
    }

    #[test]
    fn settings_default_to_best_and_round_trip() {
        let conn = db();
        assert_eq!(load(&conn), Settings { mode: Mode::Best, lap_id: None });
        let s = Settings { mode: Mode::Lap, lap_id: Some(42) };
        save(&conn, &s).unwrap();
        assert_eq!(load(&conn), s);
        let j: Settings = serde_json::from_str(r#"{"mode":"rl"}"#).unwrap();
        assert_eq!(j.mode, Mode::Rl);
    }

    #[test]
    fn best_is_my_fastest_valid_lap_in_this_car() {
        let conn = db();
        let lr = ctx("rt_lime_rock_park", "no_chicane", "ks_mazda_mx5_cup");
        add(&conn, &lr, 60_000, true, "player");
        let best = add(&conn, &lr, 58_000, true, "player");
        add(&conn, &lr, 50_000, false, "player"); // invalid
        add(&conn, &lr, 51_000, true, "ai"); // not mine
        add(&conn, &lr, 52_000, true, "ghost"); // RL driver
        add(&conn, &ctx("rt_lime_rock_park", "no_chicane", "other_car"), 40_000, true, "player");
        add(&conn, &ctx("rt_lime_rock_park", "", "ks_mazda_mx5_cup"), 45_000, true, "player"); // other layout
        let p = pick(&conn, &Settings::default(), &here()).unwrap();
        assert_eq!((p.id, p.lap_ms, p.label.as_str()), (best, 58_000, "My best"));
        assert_eq!(pick_text(&Ok(p)), format!("lap {best} 58000 My best\n"));
    }

    #[test]
    fn rl_prefers_same_car_then_any_car() {
        let conn = db();
        let lr = ctx("rt_lime_rock_park", "no_chicane", "ks_mazda_mx5_cup");
        let other = ctx("rt_lime_rock_park", "no_chicane", "ks_porsche");
        let s = Settings { mode: Mode::Rl, lap_id: None };
        assert_eq!(pick(&conn, &s, &here()).unwrap_err(), "no RL driver lap on this track");
        let fast_other = add(&conn, &other, 50_000, true, "ghost");
        let p = pick(&conn, &s, &here()).unwrap();
        assert_eq!(p.id, fast_other);
        assert_eq!(p.label, "RL driver (ks_porsche)");
        let mine = add(&conn, &lr, 59_000, true, "ghost");
        assert_eq!(pick(&conn, &s, &here()).unwrap().id, mine);
    }

    #[test]
    fn pinned_lap_only_on_its_own_track() {
        let conn = db();
        let id = add(&conn, &ctx("rt_lime_rock_park", "no_chicane", "ks_porsche"), 61_000, true, "remote");
        let s = Settings { mode: Mode::Lap, lap_id: Some(id) };
        let p = pick(&conn, &s, &here()).unwrap(); // a different car is fine
        assert_eq!((p.id, p.lap_ms), (id, 61_000));
        let elsewhere = Where { track: "ks_laguna_seca".into(), layout: "".into(), car: "x".into() };
        assert!(pick(&conn, &s, &elsewhere).unwrap_err().contains("is on rt_lime_rock_park no_chicane"));
        assert!(pick(&conn, &Settings { mode: Mode::Lap, lap_id: Some(9999) }, &here()).unwrap_err().contains("gone"));
        assert_eq!(pick(&conn, &Settings { mode: Mode::Off, lap_id: None }, &here()).unwrap_err(), "ghost is off");
        assert_eq!(pick_text(&Err("a\nb".into())), "none a b\n");
    }

    #[test]
    fn path_is_thinned_to_20_hz_and_parseable() {
        let conn = db();
        let id = add(&conn, &ctx("t", "", "c"), 10_000, true, "player");
        let (_, ms, blob) = store::lap_with_context(&conn, id).unwrap().unwrap();
        let txt = path_text(id, ms, &blob);
        let mut lines = txt.lines();
        let head: Vec<&str> = lines.next().unwrap().split(' ').collect();
        assert_eq!(&head[..4], &["laptrace-ghost", "1", &id.to_string(), "10000"]);
        let n: usize = head[4].parse().unwrap();
        let pts: Vec<Vec<f32>> = lines.map(|l| l.split(' ').map(|v| v.parse().unwrap()).collect()).collect();
        assert_eq!(pts.len(), n);
        assert!((195..=205).contains(&n), "10 s at 20 Hz, got {n}");
        // 50 ms apart, except the lap's last point, which is always kept.
        assert!(pts[..n - 1].windows(2).all(|w| w[1][0] - w[0][0] >= 49.0));
        assert!(pts.windows(2).all(|w| w[1][0] > w[0][0]));
        assert_eq!(pts[0], vec![0.0, 300.0, 12.5, 0.0]);
        assert!(pts.last().unwrap()[0] > 9_900.0);
    }
}
