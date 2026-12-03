//! Kilometres driven (#125): each of the player's laps measured along its own
//! samples (x/z), so out laps and partial laps count for what was driven.
//! Every lap kind counts; laps of excluded sessions are summed separately
//! (the kilometres were still driven). A lap's distance never changes, so it
//! is measured once and cached by lap id.

use crate::{recorder, store, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};

/// A step longer than this between two samples is a teleport (back to the
/// pits, a reset), not driving: left out. Metres.
const MAX_STEP_M: f32 = 100.0;

/// Metres driven along a lap's path.
pub fn path_m(x: &[f32], z: &[f32]) -> f64 {
    x.windows(2)
        .zip(z.windows(2))
        .map(|(a, b)| (a[1] - a[0]).hypot(b[1] - b[0]))
        .filter(|d| d.is_finite() && *d <= MAX_STEP_M)
        .map(|d| d as f64)
        .sum()
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Km {
    /// Laps of sessions that count.
    pub km: f64,
    /// Laps of excluded sessions.
    pub excluded_km: f64,
    pub laps: usize,
}

impl Km {
    fn add(&mut self, m: f64, excluded: bool) {
        if excluded {
            self.excluded_km += m / 1000.0;
        } else {
            self.km += m / 1000.0;
        }
        self.laps += 1;
    }
    fn rounded(mut self) -> Self {
        self.km = (self.km * 10.0).round() / 10.0;
        self.excluded_km = (self.excluded_km * 10.0).round() / 10.0;
        self
    }
}

#[derive(Serialize, Debug)]
pub struct CarKm {
    pub car: String,
    #[serde(flatten)]
    pub km: Km,
}

#[derive(Serialize, Debug)]
pub struct TrackKm {
    pub game: String,
    pub track: String,
    pub layout: String,
    #[serde(flatten)]
    pub km: Km,
}

#[derive(Serialize, Debug)]
pub struct ComboKm {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    #[serde(flatten)]
    pub km: Km,
}

/// Totals, and per car, per track and per car at each track — most km first.
#[derive(Serialize, Debug)]
pub struct Distance {
    pub total: Km,
    pub cars: Vec<CarKm>,
    pub tracks: Vec<TrackKm>,
    pub combos: Vec<ComboKm>,
}

/// One measured lap.
#[derive(Clone, Debug)]
pub struct LapKm {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub excluded: bool,
    pub recorded_at: i64,
    pub m: f64,
}

/// Sum measured laps (those with `recorded_at` in `from..to`).
pub fn summarise(laps: &[LapKm], from: Option<i64>, to: Option<i64>) -> Distance {
    let mut total = Km::default();
    let mut cars: BTreeMap<&str, Km> = BTreeMap::new();
    let mut tracks: BTreeMap<(&str, &str, &str), Km> = BTreeMap::new();
    let mut combos: BTreeMap<(&str, &str, &str, &str), Km> = BTreeMap::new();
    for l in laps.iter().filter(|l| from.is_none_or(|f| l.recorded_at >= f) && to.is_none_or(|t| l.recorded_at < t)) {
        total.add(l.m, l.excluded);
        cars.entry(&l.car).or_default().add(l.m, l.excluded);
        tracks.entry((&l.game, &l.track, &l.layout)).or_default().add(l.m, l.excluded);
        combos.entry((&l.game, &l.track, &l.layout, &l.car)).or_default().add(l.m, l.excluded);
    }
    let all = |k: &Km| -(k.km + k.excluded_km);
    let mut cars: Vec<CarKm> = cars.into_iter().map(|(car, km)| CarKm { car: car.into(), km: km.rounded() }).collect();
    cars.sort_by(|a, b| all(&a.km).total_cmp(&all(&b.km)));
    let mut tracks: Vec<TrackKm> =
        tracks.into_iter().map(|((g, t, l), km)| TrackKm { game: g.into(), track: t.into(), layout: l.into(), km: km.rounded() }).collect();
    tracks.sort_by(|a, b| all(&a.km).total_cmp(&all(&b.km)));
    let mut combos: Vec<ComboKm> = combos
        .into_iter()
        .map(|((g, t, l, c), km)| ComboKm { game: g.into(), track: t.into(), layout: l.into(), car: c.into(), km: km.rounded() })
        .collect();
    combos.sort_by(|a, b| all(&a.km).total_cmp(&all(&b.km)));
    Distance { total: total.rounded(), cars, tracks, combos }
}

fn cache() -> &'static Mutex<HashMap<i64, f64>> {
    static C: OnceLock<Mutex<HashMap<i64, f64>>> = OnceLock::new();
    C.get_or_init(Mutex::default)
}

/// Every player lap, measured (samples are read only for laps not measured yet).
pub fn measured(conn: &Connection) -> rusqlite::Result<Vec<LapKm>> {
    let mut stmt = conn.prepare("SELECT id, game, track, layout, car, excluded, recorded_at FROM laps WHERE source = 'player'")?;
    let rows: Vec<(i64, LapKm)> = stmt
        .query_map([], |r| {
            Ok((r.get(0)?, LapKm { game: r.get(1)?, track: r.get(2)?, layout: r.get(3)?, car: r.get(4)?, excluded: r.get::<_, i64>(5)? != 0, recorded_at: r.get(6)?, m: 0.0 }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let missing: Vec<i64> = {
        let c = cache().lock().unwrap();
        rows.iter().map(|(id, _)| *id).filter(|id| !c.contains_key(id)).collect()
    };
    if !missing.is_empty() {
        let (xi, zi) = (recorder::FIELDS.iter().position(|f| *f == "x").unwrap(), recorder::FIELDS.iter().position(|f| *f == "z").unwrap());
        let mut blob_stmt = conn.prepare("SELECT samples FROM laps WHERE id = ?1")?;
        for id in missing {
            let blob: Vec<u8> = blob_stmt.query_row([id], |r| r.get(0))?;
            let cols = recorder::decode_columns(&blob);
            let m = match (cols.get(xi), cols.get(zi)) {
                (Some(x), Some(z)) => path_m(x, z),
                _ => 0.0,
            };
            cache().lock().unwrap().insert(id, m);
        }
    }
    let c = cache().lock().unwrap();
    Ok(rows.into_iter().map(|(id, mut l)| {
        l.m = c.get(&id).copied().unwrap_or(0.0);
        l
    }).collect())
}

#[derive(Deserialize, Default)]
pub struct DistanceQuery {
    /// Only laps that ended at or after this (unix ms).
    pub from: Option<i64>,
    /// Only laps that ended before this (unix ms).
    pub to: Option<i64>,
}

/// GET /api/distance[?from=&to=]: kilometres driven, in all and per car, track and car/track.
pub async fn distance_json(State(app): State<Shared>, Query(q): Query<DistanceQuery>) -> Result<Json<Distance>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps = measured(&conn).map_err(|e| {
            eprintln!("laptrace-server: measuring laps failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        Ok(Json(summarise(&laps, q.from, q.to)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(track: &str, car: &str, excluded: bool, at: i64, m: f64) -> LapKm {
        LapKm { game: "evo".into(), track: track.into(), layout: "GP".into(), car: car.into(), excluded, recorded_at: at, m }
    }

    #[test]
    fn path_length_skips_teleports() {
        let x = [0.0, 3.0, 6.0, 506.0, 509.0];
        let z = [0.0, 4.0, 8.0, 8.0, 12.0];
        assert!((path_m(&x, &z) - 15.0).abs() < 1e-6, "5 + 5 + (jump left out) + 5");
        assert_eq!(path_m(&[], &[]), 0.0);
    }

    #[test]
    fn totals_per_car_track_and_both_with_excluded_apart() {
        let laps = vec![
            l("Kyalami", "m4", false, 10, 4_500.0),
            l("Kyalami", "m4", true, 20, 4_500.0),
            l("Kyalami", "296", false, 30, 2_000.0),
            l("Monza", "m4", false, 40, 5_800.0),
        ];
        let d = summarise(&laps, None, None);
        assert_eq!(d.total, Km { km: 12.3, excluded_km: 4.5, laps: 4 });
        assert_eq!(d.cars.iter().map(|c| (c.car.as_str(), c.km.km, c.km.excluded_km)).collect::<Vec<_>>(), vec![("m4", 10.3, 4.5), ("296", 2.0, 0.0)]);
        assert_eq!(d.tracks.iter().map(|t| (t.track.as_str(), t.km.km)).collect::<Vec<_>>(), vec![("Kyalami", 6.5), ("Monza", 5.8)]);
        let k = d.combos.iter().find(|c| c.track == "Kyalami" && c.car == "m4").unwrap();
        assert_eq!((k.km.km, k.km.excluded_km, k.km.laps), (4.5, 4.5, 2));
    }

    #[test]
    fn a_window_keeps_only_its_laps() {
        let laps = vec![l("Kyalami", "m4", false, 10, 1_000.0), l("Kyalami", "m4", false, 20, 2_000.0), l("Kyalami", "m4", false, 30, 4_000.0)];
        let d = summarise(&laps, Some(20), Some(30));
        assert_eq!(d.total.km, 2.0);
        assert_eq!(d.total.laps, 1);
    }
}
