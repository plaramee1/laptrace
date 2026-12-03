//! Ghost laps (#98): laps driven by the ML driver in its lap simulator
//! (ml/laptrace_ml/export_ghost.py), imported so they open in the normal lap
//! view — track map, road-scale follow view, traces, compare and replay.
//!
//! A ghost is stored as a `laps` row with `source = 'ghost'` (so every lap
//! endpoint works on it unchanged) plus a row in the `ghosts` table with what
//! made it: the model, its training run, and whether it finished. Every
//! personal best, reference, ideal, progress and session query reads
//! `source = 'player'` only, so a ghost never counts as one of the player's laps;
//! the tests below hold that.

use crate::recorder::{FinishedLap, LapKind, Sample};
use crate::store::{self, Context, LapSetup, Owner};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;

/// What a ghost lap is stored as in `laps.source`.
pub const SOURCE: &str = "ghost";
/// The default driver name shown in the lap list.
pub const LABEL: &str = "RL driver";
pub const MAX_IMPORT: usize = 32 * 1024 * 1024;

pub fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS ghosts (
            id          INTEGER PRIMARY KEY,
            lap_id      INTEGER NOT NULL UNIQUE,   -- laps.id (source = 'ghost')
            label       TEXT    NOT NULL,
            dnf         INTEGER NOT NULL DEFAULT 0,
            off_at_m    REAL,                      -- where a DNF left the track, metres from the line
            model       TEXT    NOT NULL,          -- JSON: what drove it (policy, run, update)
            imported_at INTEGER NOT NULL
        )",
    )
}

/// The file `export_ghost.py` writes (format "laptrace-ghost/1").
#[derive(Deserialize, Debug)]
pub struct GhostFile {
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub label: Option<String>,
    pub game: String,
    pub track: String,
    #[serde(default)]
    pub layout: String,
    pub car: String,
    pub track_length_m: f32,
    /// Lap time; null for a DNF.
    pub lap_ms: Option<i32>,
    #[serde(default)]
    pub dnf: bool,
    #[serde(default)]
    pub off_at_m: Option<f32>,
    #[serde(default)]
    pub model: serde_json::Value,
    pub samples: Columns,
}

/// Samples as named columns, in laptrace's own units (`recorder::FIELDS`).
#[derive(Deserialize, Debug, Default)]
pub struct Columns {
    pub t_ms: Vec<f32>,
    pub pos: Vec<f32>,
    pub speed_kmh: Vec<f32>,
    pub gas: Vec<f32>,
    pub brake: Vec<f32>,
    pub steer: Vec<f32>,
    #[serde(default)]
    pub gear: Vec<f32>,
    #[serde(default)]
    pub rpm: Vec<f32>,
    pub x: Vec<f32>,
    #[serde(default)]
    pub y: Vec<f32>,
    pub z: Vec<f32>,
}

impl Columns {
    fn samples(&self) -> Result<Vec<Sample>, String> {
        let n = self.t_ms.len();
        if n < 10 {
            return Err(format!("only {n} samples"));
        }
        for (name, v) in [("pos", &self.pos), ("speed_kmh", &self.speed_kmh), ("gas", &self.gas), ("brake", &self.brake), ("steer", &self.steer), ("x", &self.x), ("z", &self.z)] {
            if v.len() != n {
                return Err(format!("{name} has {} values, t_ms has {n}", v.len()));
            }
        }
        for (name, v) in [("gear", &self.gear), ("rpm", &self.rpm), ("y", &self.y)] {
            if !v.is_empty() && v.len() != n {
                return Err(format!("{name} has {} values, t_ms has {n}", v.len()));
            }
        }
        if self.t_ms.windows(2).any(|w| !(w[1] >= w[0])) {
            return Err("t_ms must not go backwards".into());
        }
        let opt = |v: &Vec<f32>, i: usize| v.get(i).copied().unwrap_or(0.0);
        Ok((0..n)
            .map(|i| Sample {
                t_ms: self.t_ms[i],
                pos: self.pos[i],
                speed_kmh: self.speed_kmh[i],
                gas: self.gas[i],
                brake: self.brake[i],
                steer: self.steer[i],
                gear: opt(&self.gear, i),
                rpm: opt(&self.rpm, i),
                x: self.x[i],
                y: opt(&self.y, i),
                z: self.z[i],
                tyres_out: 0.0,
            })
            .collect())
    }
}

pub fn parse(body: &[u8]) -> Result<GhostFile, String> {
    let f: GhostFile = serde_json::from_slice(body).map_err(|e| format!("not a ghost file: {e}"))?;
    if !f.format.is_empty() && !f.format.starts_with("laptrace-ghost/") {
        return Err(format!("unknown format {:?}", f.format));
    }
    if f.game.is_empty() || f.track.is_empty() || f.car.is_empty() {
        return Err("game, track and car are required".into());
    }
    if !f.dnf && f.lap_ms.unwrap_or(0) <= 0 {
        return Err("a finished ghost needs lap_ms".into());
    }
    Ok(f)
}

/// Store a ghost; returns (laps.id, newly added). The same model's lap of the
/// same combo and time is not added twice.
pub fn import(conn: &Connection, f: &GhostFile) -> Result<(i64, bool), String> {
    let samples = f.samples.samples()?;
    let label = f.label.clone().filter(|l| !l.trim().is_empty()).unwrap_or_else(|| LABEL.into());
    let model = serde_json::to_string(&f.model).unwrap_or_else(|_| "null".into());
    let last_t = samples.last().map(|s| s.t_ms).unwrap_or(0.0).round() as i32;
    let lap_ms = if f.dnf { f.lap_ms.unwrap_or(last_t) } else { f.lap_ms.unwrap_or(0) };
    let db = |e: rusqlite::Error| e.to_string();
    let existing: Option<i64> = conn
        .query_row(
            "SELECT l.id FROM ghosts g JOIN laps l ON l.id = g.lap_id
              WHERE l.game = ?1 AND l.track = ?2 AND l.layout = ?3 AND l.car = ?4 AND l.lap_ms = ?5 AND g.model = ?6 LIMIT 1",
            params![f.game, f.track, f.layout, f.car, lap_ms, model],
            |r| r.get(0),
        )
        .optional()
        .map_err(db)?;
    if let Some(id) = existing {
        return Ok((id, false));
    }
    let ctx = Context { game: f.game.clone(), track: f.track.clone(), layout: f.layout.clone(), car: f.car.clone(), driver: label.clone(), track_length_m: f.track_length_m };
    let invalid_reason = f.dnf.then(|| match f.off_at_m {
        Some(m) => format!("DNF: off at {m:.0} m"),
        None => "DNF".to_string(),
    });
    let lap = FinishedLap {
        lap_number: 1,
        lap_ms,
        sector_ms: vec![],
        valid: !f.dnf,
        kind: if f.dnf { LapKind::Partial } else { LapKind::Timed },
        invalid_reason,
        samples,
        tyres: None,
        events: None,
        balance: None,
    };
    let owner = Owner { source: SOURCE, tag: Some("rl".into()) };
    let id = store::insert(conn, &ctx, &lap, &LapSetup::default(), &owner).map_err(db)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    conn.execute(
        "INSERT INTO ghosts (lap_id, label, dnf, off_at_m, model, imported_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, label, f.dnf, f.off_at_m, model, now],
    )
    .map_err(db)?;
    Ok((id, true))
}

/// POST /api/ghosts: body is a ghost JSON file. Returns {id, new}.
pub async fn import_http(State(app): State<crate::Shared>, body: Bytes) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let path = app.db_path.clone();
    let fail = |code: StatusCode, msg: String| (code, Json(serde_json::json!({ "error": msg })));
    tokio::task::spawn_blocking(move || {
        let f = parse(&body).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
        let conn = store::open(&path).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let (id, new) = import(&conn, &f).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
        eprintln!("laptrace-server: ghost {} {} {} as #{id}{}", f.track, f.car, f.lap_ms.map(|m| format!("{m} ms")).unwrap_or("DNF".into()), if new { "" } else { " (already there)" });
        Ok(Json(serde_json::json!({ "id": id, "new": new })))
    })
    .await
    .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::Sample;
    use std::path::Path;

    fn ctx() -> Context {
        Context { game: "evo".into(), track: "Kyalami".into(), layout: "GP".into(), car: "Ferrari 296 GT3".into(), driver: "".into(), track_length_m: 1000.0 }
    }

    fn player_lap(conn: &Connection, ms: i32) -> i64 {
        let n = 200;
        let samples = (0..n)
            .map(|i| {
                let f = i as f32 / n as f32;
                Sample { t_ms: f * ms as f32, pos: f, speed_kmh: 150.0, x: (f * 6.283).cos() * 150.0, z: (f * 6.283).sin() * 150.0, ..Default::default() }
            })
            .collect();
        let lap = FinishedLap { lap_number: 3, lap_ms: ms, sector_ms: vec![ms / 3, ms / 3, ms - 2 * (ms / 3)], valid: true, kind: LapKind::Timed, invalid_reason: None, samples, tyres: None, events: None, balance: None };
        store::insert(conn, &ctx(), &lap, &LapSetup::default(), &Owner::player()).unwrap()
    }

    fn ghost_json(lap_ms: Option<i32>, dnf: bool) -> String {
        let n = 300;
        let end = lap_ms.unwrap_or(40_000) as f32;
        let col = |f: &dyn Fn(f32) -> f32| (0..n).map(|i| f(i as f32 / n as f32)).collect::<Vec<f32>>();
        serde_json::json!({
            "format": "laptrace-ghost/1",
            "game": "evo", "track": "Kyalami", "layout": "GP", "car": "Ferrari 296 GT3",
            "track_length_m": 1000.0, "lap_ms": lap_ms, "dnf": dnf, "off_at_m": if dnf { Some(420.0) } else { None },
            "model": { "policy": "evo-kyalami.rl.pt", "update": 960 },
            "samples": {
                "t_ms": col(&|f| f * end), "pos": col(&|f| f), "speed_kmh": col(&|_| 160.0),
                "gas": col(&|_| 1.0), "brake": col(&|_| 0.0), "steer": col(&|_| 0.0),
                "x": col(&|f| (f * 6.283).cos() * 150.0), "z": col(&|f| (f * 6.283).sin() * 150.0),
            }
        })
        .to_string()
    }

    #[test]
    fn a_ghost_opens_like_a_lap_but_never_counts_as_the_players() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let mine = player_lap(&conn, 60_000);
        // Faster than the player's best: it must still not be the PB, reference or ideal.
        let (gid, new) = import(&conn, &parse(ghost_json(Some(50_000), false).as_bytes()).unwrap()).unwrap();
        assert!(new);
        let rows = store::list(&conn, 10).unwrap();
        let g = rows.iter().find(|r| r.id == gid).unwrap();
        assert_eq!((g.source.as_str(), g.driver.as_str(), g.valid, g.kind.as_str()), ("ghost", LABEL, true, "timed"));
        assert!(!g.personal_best);
        assert!(rows.iter().find(|r| r.id == mine).unwrap().personal_best);
        // The lap view reads its samples like any lap.
        let s = store::samples(&conn, gid).unwrap().unwrap();
        assert_eq!(s["speed_kmh"].as_array().unwrap().len(), 300);
        assert_eq!(store::lap_with_context(&conn, gid).unwrap().unwrap().1, 50_000);
        // PB / live reference, ideal and sim (valid_laps), sessions and progress
        // (player_laps), another driver's fastest.
        assert_eq!(store::best_lap(&conn, &ctx()).unwrap().unwrap().0, mine);
        assert_eq!(store::valid_laps(&conn, &ctx()).unwrap().iter().map(|l| l.0).collect::<Vec<_>>(), vec![mine]);
        assert!(store::player_laps(&conn).unwrap().iter().all(|l| l.id != gid));
        assert!(store::player_laps_with_excluded(&conn).unwrap().0.iter().all(|l| l.id != gid));
        assert_eq!(store::fastest_other(&conn, &ctx()).unwrap(), None);
        // Approximate track edges are built from driven laps, not the ghost's.
        assert_eq!(store::track_paths(&conn, "evo", "Kyalami", "GP", 10).unwrap().len(), 1);
    }

    #[test]
    fn a_dnf_ghost_is_kept_as_an_invalid_partial_lap() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let (gid, _) = import(&conn, &parse(ghost_json(None, true).as_bytes()).unwrap()).unwrap();
        let g = store::list(&conn, 10).unwrap().into_iter().find(|r| r.id == gid).unwrap();
        assert!(!g.valid);
        assert_eq!(g.kind, "partial");
        assert_eq!(g.invalid_reason.as_deref(), Some("DNF: off at 420 m"));
        let (dnf, off): (bool, f64) = conn.query_row("SELECT dnf, off_at_m FROM ghosts WHERE lap_id = ?1", [gid], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert!(dnf);
        assert_eq!(off, 420.0);
    }

    #[test]
    fn importing_the_same_ghost_twice_keeps_one() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let f = parse(ghost_json(Some(50_000), false).as_bytes()).unwrap();
        let (a, new_a) = import(&conn, &f).unwrap();
        let (b, new_b) = import(&conn, &f).unwrap();
        assert_eq!((a, new_a, b, new_b), (a, true, a, false));
        let n: i64 = conn.query_row("SELECT count(*) FROM ghosts", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn rejects_bad_files() {
        assert!(parse(b"{}").is_err());
        assert!(parse(ghost_json(None, false).as_bytes()).is_err(), "a finished ghost needs a time");
        let mut short: serde_json::Value = serde_json::from_str(&ghost_json(Some(50_000), false)).unwrap();
        short["samples"]["x"] = serde_json::json!([1.0, 2.0]);
        let f = parse(short.to_string().as_bytes()).unwrap();
        let conn = store::open(Path::new(":memory:")).unwrap();
        assert!(import(&conn, &f).unwrap_err().contains("x has 2 values"));
    }
}
