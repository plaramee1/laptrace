//! Sharing laps between laptrace installs (#22): one lap — metadata, setup and
//! every sample — as a `.laptrace.json.gz` file, and importing such a file as a
//! lap with source "import" (never the player's PB, reference or ideal).

use crate::recorder::{self, FinishedLap, LapKind, Sample};
use crate::store;
use axum::body::Bytes;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};

/// What the file says it is; anything else is refused on import.
pub const FORMAT: &str = "laptrace-lap";
pub const VERSION: u32 = 1;
/// Largest file accepted (a 3-minute lap is about 0.5 MB gzipped, 2.5 MB plain).
pub const MAX_IMPORT: usize = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LapFile {
    pub format: String,
    pub version: u32,
    pub game: String,
    pub track: String,
    #[serde(default)]
    pub layout: String,
    pub car: String,
    /// Who drove it: the AC player name, or whoever it was imported from.
    #[serde(default)]
    pub driver: String,
    pub lap_number: i32,
    pub lap_ms: i32,
    #[serde(default)]
    pub sector_ms: Vec<i32>,
    pub valid: bool,
    /// "timed" or "outlap".
    pub kind: String,
    #[serde(default)]
    pub invalid_reason: Option<String>,
    #[serde(default)]
    pub track_length_m: f32,
    /// Unix ms when the lap was driven.
    pub recorded_at: i64,
    /// Setup INI text, when it was captured.
    #[serde(default)]
    pub setup: Option<String>,
    /// In-car settings (brake bias, TC, ABS...), when captured.
    #[serde(default)]
    pub incar: Option<serde_json::Value>,
    /// One column per `recorder::FIELDS` name, all the same length.
    pub samples: BTreeMap<String, Vec<f32>>,
}

/// A stored lap as a share file.
pub fn export(conn: &Connection, id: i64) -> rusqlite::Result<Option<LapFile>> {
    let row = conn
        .query_row(
            "SELECT game, track, layout, car, driver, lap_number, lap_ms, sector_ms, valid, kind, invalid_reason,
                    track_length_m, recorded_at, setup, incar, samples
               FROM laps WHERE id = ?1",
            [id],
            |r| {
                let sectors: String = r.get(7)?;
                let incar: Option<String> = r.get(14)?;
                let blob: Vec<u8> = r.get(15)?;
                Ok(LapFile {
                    format: FORMAT.into(),
                    version: VERSION,
                    game: r.get(0)?,
                    track: r.get(1)?,
                    layout: r.get(2)?,
                    car: r.get(3)?,
                    driver: r.get(4)?,
                    lap_number: r.get(5)?,
                    lap_ms: r.get(6)?,
                    sector_ms: serde_json::from_str(&sectors).unwrap_or_default(),
                    valid: r.get(8)?,
                    kind: r.get(9)?,
                    invalid_reason: r.get(10)?,
                    track_length_m: r.get(11)?,
                    recorded_at: r.get(12)?,
                    setup: r.get(13)?,
                    incar: incar.and_then(|j| serde_json::from_str(&j).ok()),
                    samples: recorder::FIELDS.iter().map(|f| f.to_string()).zip(recorder::decode_columns(&blob)).collect(),
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// Read a share file, gzipped or plain JSON, and check it can be stored.
pub fn parse(bytes: &[u8]) -> Result<LapFile, String> {
    let mut plain = Vec::new();
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        flate2::read::GzDecoder::new(bytes).take(MAX_IMPORT as u64 * 8).read_to_end(&mut plain).map_err(|e| format!("not a valid .gz file: {e}"))?;
        &plain[..]
    } else {
        bytes
    };
    let f: LapFile = serde_json::from_slice(bytes).map_err(|e| format!("not a laptrace lap file: {e}"))?;
    if f.format != FORMAT {
        return Err(format!("not a laptrace lap file (format {:?})", f.format));
    }
    if f.version > VERSION {
        return Err(format!("made by a newer laptrace (file version {}, this one reads {VERSION})", f.version));
    }
    if f.game.is_empty() || f.track.is_empty() || f.car.is_empty() {
        return Err("the file has no game, track or car".into());
    }
    let n = f.samples.get("t_ms").map_or(0, Vec::len);
    if n == 0 {
        return Err("the file has no samples".into());
    }
    for name in recorder::FIELDS {
        match f.samples.get(name) {
            Some(c) if c.len() == n => {}
            Some(_) => return Err(format!("sample column {name} has the wrong length")),
            None => return Err(format!("sample column {name} is missing")),
        }
    }
    Ok(f)
}

/// The file's samples as recorder samples.
fn samples_of(f: &LapFile) -> Vec<Sample> {
    let c = |k: &str| &f.samples[k];
    (0..c("t_ms").len())
        .map(|i| Sample {
            t_ms: c("t_ms")[i],
            pos: c("pos")[i],
            speed_kmh: c("speed_kmh")[i],
            gas: c("gas")[i],
            brake: c("brake")[i],
            steer: c("steer")[i],
            gear: c("gear")[i],
            rpm: c("rpm")[i],
            x: c("x")[i],
            y: c("y")[i],
            z: c("z")[i],
            tyres_out: c("tyres_out")[i],
        })
        .collect()
}

/// Store an imported lap; importing the same lap twice returns the first one's id.
/// Returns (id, newly stored).
pub fn import(conn: &Connection, f: &LapFile) -> rusqlite::Result<(i64, bool)> {
    let driver = if f.driver.trim().is_empty() { "friend".to_string() } else { f.driver.trim().to_string() };
    let ctx = store::Context {
        game: f.game.clone(),
        track: f.track.clone(),
        layout: f.layout.clone(),
        car: f.car.clone(),
        driver,
        track_length_m: f.track_length_m,
    };
    if let Some(id) = store::find_import(conn, &ctx, f.lap_ms, f.recorded_at)? {
        return Ok((id, false));
    }
    let lap = FinishedLap {
        lap_number: f.lap_number,
        lap_ms: f.lap_ms,
        sector_ms: f.sector_ms.clone(),
        valid: f.valid,
        kind: LapKind::parse(&f.kind),
        invalid_reason: f.invalid_reason.clone(),
        samples: samples_of(f),
        tyres: None,
        events: None,
        balance: None,
    };
    let setup = store::LapSetup { text: f.setup.clone(), incar: f.incar.as_ref().map(|v| v.to_string()) };
    let id = store::insert_at(conn, &ctx, &lap, &setup, &store::Owner { source: "import", tag: None }, f.recorded_at)?;
    Ok((id, true))
}

/// "laguna_seca-911_gt3-max-1m39.435.laptrace.json.gz": safe on every file system.
pub fn file_name(f: &LapFile, gz: bool) -> String {
    let clean = |s: &str| -> String {
        let s: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        s.trim_matches('_').chars().take(40).collect()
    };
    let t = f.lap_ms.max(0);
    let time = format!("{}m{:02}.{:03}", t / 60_000, (t / 1000) % 60, t % 1000);
    let mut parts = vec![clean(&f.track)];
    if !f.layout.is_empty() {
        parts.push(clean(&f.layout));
    }
    parts.push(clean(&f.car));
    if !f.driver.is_empty() {
        parts.push(clean(&f.driver));
    }
    parts.push(time);
    format!("{}.laptrace.json{}", parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-"), if gz { ".gz" } else { "" })
}

pub fn to_bytes(f: &LapFile, gz: bool) -> Vec<u8> {
    let json = serde_json::to_vec(f).unwrap_or_default();
    if !gz {
        return json;
    }
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = enc.write_all(&json);
    enc.finish().unwrap_or(json)
}

// ---------------------------------------------------------------- HTTP

#[derive(Deserialize)]
pub struct ExportQuery {
    /// `?gz=0` for plain JSON; gzipped by default.
    gz: Option<u8>,
}

/// GET /api/laps/{id}/export — the lap as a download.
pub async fn export_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<i64>, Query(q): Query<ExportQuery>) -> Result<impl IntoResponse, StatusCode> {
    let path = app.db_path.clone();
    let gz = q.gz != Some(0);
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let f = export(&conn, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)?;
        let name = file_name(&f, gz);
        let ty = if gz { "application/gzip" } else { "application/json" };
        Ok((
            [(header::CONTENT_TYPE, ty.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))],
            to_bytes(&f, gz),
        ))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// POST /api/laps/import — body is a share file (gzipped or not). Answers
/// `{ id, new }`, or 400 with `{ error }` when the file can't be read.
pub async fn import_http(State(app): State<crate::Shared>, body: Bytes) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let path = app.db_path.clone();
    let fail = |code: StatusCode, msg: String| (code, Json(serde_json::json!({ "error": msg })));
    tokio::task::spawn_blocking(move || {
        let f = parse(&body).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
        let conn = store::open(&path).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let (id, new) = import(&conn, &f).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        eprintln!("laptrace-server: imported {}'s lap ({} ms) as #{id}{}", f.driver, f.lap_ms, if new { "" } else { " (already there)" });
        Ok(Json(serde_json::json!({ "id": id, "new": new })))
    })
    .await
    .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn lap(n: usize) -> FinishedLap {
        // Awkward values on purpose: thirds, tiny and large numbers, negatives.
        let samples = (0..n)
            .map(|i| {
                let f = i as f32;
                Sample {
                    t_ms: f * 8.333_333,
                    pos: f / n as f32,
                    speed_kmh: 100.0 + (f * 0.1).sin() * 87.654_32,
                    gas: (f / 7.0).fract(),
                    brake: 1.0 / (f + 3.0),
                    steer: -(f * 0.013).cos() * 0.3,
                    gear: (i % 6 + 1) as f32,
                    rpm: 7_000.0 + f * 1.234_567,
                    x: -512.123_4 + f * 0.777,
                    y: 1e-7 * f,
                    z: 3.0e4 - f / 3.0,
                    tyres_out: (i % 5 == 0) as u8 as f32,
                }
            })
            .collect();
        FinishedLap { lap_number: 7, lap_ms: 99_435, sector_ms: vec![30_100, 35_000, 34_335], valid: true, kind: LapKind::Timed, invalid_reason: None, samples, tyres: None, events: None, balance: None }
    }

    fn ctx(driver: &str) -> store::Context {
        store::Context { game: "ac".into(), track: "ks_laguna_seca".into(), layout: "".into(), car: "ks_porsche_911_gt3_rs".into(), driver: driver.into(), track_length_m: 3602.0 }
    }

    /// Export → file bytes → import into another database: same samples, setup and metadata.
    #[test]
    fn round_trip_keeps_samples_identical() {
        let theirs = store::open(Path::new(":memory:")).unwrap();
        let setup = store::LapSetup { text: Some("[WING_1]\nVALUE=3\n".into()), incar: Some(r#"{"brake_bias":0.62}"#.into()) };
        let src = store::insert(&theirs, &ctx("Max"), &lap(5_000), &setup, &store::Owner::player()).unwrap();
        let file = export(&theirs, src).unwrap().unwrap();

        for gz in [true, false] {
            let bytes = to_bytes(&file, gz);
            assert_eq!(bytes.starts_with(&[0x1f, 0x8b]), gz);
            let mine = store::open(Path::new(":memory:")).unwrap();
            let read = parse(&bytes).unwrap();
            assert_eq!(read, file);
            let (id, new) = import(&mine, &read).unwrap();
            assert!(new);
            // Bit-identical samples.
            let a = store::samples(&theirs, src).unwrap().unwrap();
            let b = store::samples(&mine, id).unwrap().unwrap();
            assert_eq!(a, b);
            let raw = |c: &Connection, id: i64| -> Vec<Vec<u32>> {
                let blob: Vec<u8> = c.query_row("SELECT samples FROM laps WHERE id = ?1", [id], |r| r.get(0)).unwrap();
                recorder::decode_columns(&blob).into_iter().map(|col| col.into_iter().map(f32::to_bits).collect()).collect()
            };
            assert_eq!(raw(&theirs, src), raw(&mine, id));
            // Metadata and setup survive; the lap is the friend's, not the player's.
            let rows = store::list(&mine, 10).unwrap();
            let r = &rows[0];
            assert_eq!((r.lap_ms, r.lap_number, r.sector_ms.clone(), r.driver.as_str(), r.source.as_str()), (99_435, 7, vec![30_100, 35_000, 34_335], "Max", "import"));
            assert!(r.has_setup && !r.personal_best);
            assert_eq!(store::lap_setup(&mine, id).unwrap().unwrap().0.as_deref(), Some("[WING_1]\nVALUE=3\n"));
            // Re-exporting the import gives the same file back.
            assert_eq!(export(&mine, id).unwrap().unwrap(), file);
            // Importing it again does not duplicate it.
            assert_eq!(import(&mine, &read).unwrap(), (id, false));
            assert_eq!(store::list(&mine, 10).unwrap().len(), 1);
        }
    }

    /// An imported lap, even a faster one, never becomes the player's PB, reference or ideal input.
    #[test]
    fn imports_never_count_as_the_players() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let mut slow = lap(500);
        slow.lap_ms = 101_000;
        let mine = store::insert(&conn, &ctx("Me"), &slow, &store::LapSetup::default(), &store::Owner::player()).unwrap();
        let other = store::open(Path::new(":memory:")).unwrap();
        let fast = store::insert(&other, &ctx("Max"), &lap(500), &store::LapSetup::default(), &store::Owner::player()).unwrap();
        let (imported, _) = import(&conn, &export(&other, fast).unwrap().unwrap()).unwrap();
        let rows = store::list(&conn, 10).unwrap();
        assert!(rows.iter().find(|r| r.id == mine).unwrap().personal_best);
        assert!(!rows.iter().find(|r| r.id == imported).unwrap().personal_best);
        assert_eq!(store::best_lap(&conn, &ctx("Me")).unwrap().unwrap().0, mine);
        assert!(store::valid_laps(&conn, &ctx("Me")).unwrap().iter().all(|l| l.0 == mine));
        // Nor does it stand in for the fastest AI/online lap kept from races.
        assert!(store::fastest_other(&conn, &ctx("Me")).unwrap().is_none());
        assert!(store::player_laps(&conn).unwrap().iter().all(|l| l.id == mine));
    }

    #[test]
    fn refuses_bad_files() {
        assert!(parse(b"not json").is_err());
        assert!(parse(br#"{"format":"other"}"#).is_err());
        let conn = store::open(Path::new(":memory:")).unwrap();
        let id = store::insert(&conn, &ctx("Max"), &lap(10), &store::LapSetup::default(), &store::Owner::player()).unwrap();
        let mut f = export(&conn, id).unwrap().unwrap();
        f.version = VERSION + 1;
        assert!(parse(&to_bytes(&f, true)).unwrap_err().contains("newer"));
        f.version = VERSION;
        f.samples.get_mut("rpm").unwrap().pop();
        assert!(parse(&to_bytes(&f, false)).unwrap_err().contains("rpm"));
        f.samples.remove("rpm");
        assert!(parse(&to_bytes(&f, false)).unwrap_err().contains("missing"));
    }

    #[test]
    fn file_names_are_safe() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let id = store::insert(&conn, &ctx("Max O'Neil/2"), &lap(10), &store::LapSetup::default(), &store::Owner::player()).unwrap();
        let f = export(&conn, id).unwrap().unwrap();
        assert_eq!(file_name(&f, true), "ks_laguna_seca-ks_porsche_911_gt3_rs-Max_O_Neil_2-1m39.435.laptrace.json.gz");
        assert!(file_name(&f, false).ends_with(".laptrace.json"));
    }
}
