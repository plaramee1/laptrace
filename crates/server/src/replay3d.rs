//! 3D replay (#308 step 1): a lap's positions for the browser's three.js viewer.
//!
//! GET /api/laps/{id}/pose returns only the columns the viewer draws, as raw
//! little-endian f32 instead of JSON: a 2-minute lap at ~120 Hz is ~0.6 MB here
//! against ~2.4 MB as /samples JSON, and needs no parsing in the browser.
//!
//! Layout: b"LTP1", u32 sample count n, u32 column count c, then c columns of
//! n f32 each, in `COLUMNS` order.

use axum::{
    extract::{Path as UrlPath, State},
    http::{header, StatusCode},
    response::IntoResponse,
};
use rusqlite::OptionalExtension;

use crate::{recorder, store, Shared};

/// The columns sent, in order (names from `recorder::FIELDS`).
pub const COLUMNS: [&str; 9] = ["t_ms", "x", "y", "z", "speed_kmh", "gear", "gas", "brake", "steer"];

/// The pose payload for a lap's stored sample blob.
pub fn encode(blob: &[u8]) -> Vec<u8> {
    let cols = recorder::decode_columns(blob);
    let pick: Vec<&Vec<f32>> = COLUMNS
        .iter()
        .map(|name| &cols[recorder::FIELDS.iter().position(|f| f == name).expect("pose column is a recorder field")])
        .collect();
    let n = pick[0].len();
    let mut out = Vec::with_capacity(12 + n * COLUMNS.len() * 4);
    out.extend_from_slice(b"LTP1");
    out.extend_from_slice(&(n as u32).to_le_bytes());
    out.extend_from_slice(&(COLUMNS.len() as u32).to_le_bytes());
    for c in pick {
        for v in c.iter().take(n) {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// GET /api/laps/{id}/pose
pub async fn pose(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<impl IntoResponse, StatusCode> {
    let path = app.db_path.clone();
    let body = tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let blob: Option<Vec<u8>> = conn
            .query_row("SELECT samples FROM laps WHERE id = ?1", [id], |r| r.get(0))
            .optional()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        blob.map(|b| encode(&b)).ok_or(StatusCode::NOT_FOUND)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-cache")], body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::Sample;

    fn sample(i: f32) -> Sample {
        Sample { t_ms: i * 10.0, pos: i / 100.0, speed_kmh: 100.0 + i, gas: 0.5, brake: 0.0, steer: -i, gear: 3.0, rpm: 6000.0, x: i, y: 2.0 * i, z: -i, tyres_out: 0.0 }
    }

    fn f(b: &[u8], i: usize) -> f32 {
        f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
    }

    #[test]
    fn columns_are_recorder_fields() {
        for c in COLUMNS {
            assert!(recorder::FIELDS.contains(&c), "{c}");
        }
    }

    #[test]
    fn encodes_header_and_columns() {
        let s: Vec<Sample> = (0..5).map(|i| sample(i as f32)).collect();
        let b = encode(&recorder::encode_samples(&s));
        assert_eq!(&b[..4], b"LTP1");
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 5);
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()), COLUMNS.len() as u32);
        assert_eq!(b.len(), 12 + 5 * COLUMNS.len() * 4);
        let body = &b[12..];
        // t_ms column, then x, y, z, speed.
        assert_eq!(f(body, 4), 40.0);
        assert_eq!(f(body, 5 + 4), 4.0);
        assert_eq!(f(body, 10 + 4), 8.0);
        assert_eq!(f(body, 15 + 4), -4.0);
        assert_eq!(f(body, 20 + 4), 104.0);
        assert_eq!(f(body, 40 + 4), -4.0); // steer
    }

    #[test]
    fn empty_blob_is_empty_pose() {
        let b = encode(&[]);
        assert_eq!(b.len(), 12);
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 0);
    }
}
