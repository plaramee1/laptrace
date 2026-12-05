//! Cars page (#284): the Track page (trackpage.rs) turned around. Every car the
//! player drove (`/api/cars`), and per car (`/api/car`) its best lap on every
//! track it ran and where that lap ranks among the player's other cars there,
//! km and time driven, sessions, first-session best → PB per track, incidents
//! per track (ratings.rs weights), setups used and changed (sessions.rs), and
//! the game's own data on the car (carcompare.rs: EVO content, AC ui_car.json;
//! none for ACC).
//!
//! Player laps only; excluded sessions are left out (`store::player_laps`). A
//! car is a game plus the car string the laps carry (an AC folder id, EVO's
//! car name), so a car page's address is the same string the laps use.

use crate::carcompare::{self, Specs};
use crate::ratings::{lap_incidents, Counts};
use crate::store::{self, PlayerLap};
use crate::{distance, evocontent, evolaunch, races, recorder, sessions, trackpage, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// The game's own data on a car, where it has any.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Info {
    /// The game's id of the car (EVO content id, AC folder), for /api/cars/compare.
    pub id: String,
    pub name: String,
    pub brand: String,
    pub year: Option<u64>,
    pub class: String,
    /// URL of a picture of the car.
    pub image: Option<String>,
    pub specs: Option<Specs>,
    /// Where the specs came from, in a few words.
    pub source: String,
}

/// One car in the list.
#[derive(Serialize, Debug, PartialEq)]
pub struct CarRef {
    pub game: String,
    pub car: String,
    pub info: Option<Info>,
    pub laps: usize,
    pub valid_laps: usize,
    pub tracks: usize,
    pub sessions: usize,
    pub km: f64,
    /// Sum of the lap times, ms.
    pub driven_ms: i64,
    pub last_driven: i64,
}

#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct BestLap {
    pub lap_id: i64,
    pub lap_ms: i32,
    pub recorded_at: i64,
}

/// Another of the player's cars at the same track.
#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Rival {
    pub car: String,
    pub lap_id: i64,
    pub lap_ms: i32,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct TrackRow {
    pub track: String,
    pub layout: String,
    pub laps: usize,
    pub valid_laps: usize,
    pub sessions: usize,
    pub km: f64,
    pub last_driven: i64,
    pub best: Option<BestLap>,
    /// 1 = this car is the fastest of the player's cars here; None without a best.
    pub rank: Option<usize>,
    /// Cars with a valid lap here (this one included).
    pub ranked: usize,
    /// The fastest other car here, when it has a valid lap.
    pub fastest_other: Option<Rival>,
    /// Best lap of the first session with a valid lap here.
    pub first_best_ms: Option<i32>,
    /// Each session's best valid lap, oldest first: [end of the session (unix ms), best ms].
    pub history: Vec<[i64; 2]>,
    /// Lap-time spread (sample standard deviation) of the valid laps, ms.
    pub std_ms: Option<f64>,
    /// Distinct setups used here (sessions.rs), and laps with none recorded.
    pub setups: usize,
    pub laps_without_setup: usize,
    pub incidents: Counts,
    /// Incident points per 10 km (ratings.rs weights); None under 1 km.
    pub per10: Option<f64>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct SessionRow {
    pub key: i64,
    pub track: String,
    pub layout: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub lap_count: usize,
    pub valid_laps: usize,
    pub best_ms: Option<i32>,
    pub best_lap_id: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Default)]
pub struct RaceTally {
    pub races: usize,
    pub wins: usize,
    pub podiums: usize,
    pub dnfs: usize,
}

#[derive(Serialize, Debug)]
pub struct CarPage {
    pub game: String,
    pub car: String,
    pub info: Option<Info>,
    pub laps: usize,
    pub valid_laps: usize,
    pub km: f64,
    pub driven_ms: i64,
    pub sessions: usize,
    pub first_driven: i64,
    pub last_driven: i64,
    pub races: RaceTally,
    pub incidents: Counts,
    pub per10: Option<f64>,
    /// Most recently driven first.
    pub tracks: Vec<TrackRow>,
    /// Newest first, at most `RECENT_SESSIONS`.
    pub recent: Vec<SessionRow>,
}

#[derive(Deserialize)]
pub struct CarQuery {
    #[serde(default)]
    pub game: String,
    pub car: String,
}

pub const RECENT_SESSIONS: usize = 12;

// ---------------------------------------------------------------- pure parts (tested)

type Km = HashMap<i64, f64>;

fn km_of<'a>(laps: impl IntoIterator<Item = &'a PlayerLap>, km: &Km) -> f64 {
    let m: f64 = laps.into_iter().map(|l| km.get(&l.id).copied().unwrap_or(0.0)).sum();
    (m / 100.0).round() / 10.0
}

fn per10(c: &Counts, km: f64) -> Option<f64> {
    (km >= 1.0).then(|| (c.points() / km * 10.0 * 100.0).round() / 100.0)
}

/// Every car driven, most recently driven first. `km` = metres per lap id.
pub fn cars(laps: &[PlayerLap], km: &Km) -> Vec<CarRef> {
    let mut by: BTreeMap<(&str, &str), Vec<&PlayerLap>> = BTreeMap::new();
    for l in laps {
        by.entry((&l.game, &l.car)).or_default().push(l);
    }
    let sess = sessions::group_sessions(laps, sessions::SESSION_GAP_MS);
    let mut out: Vec<CarRef> = by
        .into_iter()
        .map(|((game, car), ls)| CarRef {
            game: game.into(),
            car: car.into(),
            info: None,
            laps: ls.len(),
            valid_laps: ls.iter().filter(|l| l.counts()).count(),
            tracks: ls.iter().map(|l| (&l.track, &l.layout)).collect::<BTreeSet<_>>().len(),
            sessions: sess.iter().filter(|s| s[0].game == game && s[0].car == car).count(),
            km: km_of(ls.iter().copied(), km),
            driven_ms: ls.iter().map(|l| l.lap_ms.max(0) as i64).sum(),
            last_driven: ls.iter().map(|l| l.recorded_at).max().unwrap_or(0),
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.last_driven));
    out
}

/// The car's rows per track, before incidents. Most recently driven first.
pub fn track_rows(laps: &[PlayerLap], game: &str, car: &str, km: &Km) -> Vec<TrackRow> {
    let mine: Vec<&PlayerLap> = laps.iter().filter(|l| l.game == game && l.car == car).collect();
    let where_: BTreeSet<(&str, &str)> = mine.iter().map(|l| (l.track.as_str(), l.layout.as_str())).collect();
    let sess = sessions::group_sessions(laps, sessions::SESSION_GAP_MS);
    let setups = sessions::group_setups(laps);
    let mut out: Vec<TrackRow> = where_
        .into_iter()
        .map(|(track, layout)| {
            let here: Vec<&PlayerLap> = mine.iter().copied().filter(|l| l.track == track && l.layout == layout).collect();
            let all = trackpage::per_car(laps, game, track, layout);
            let mut bests: Vec<(&str, &PlayerLap)> = all.iter().filter_map(|r| Some((r.0.as_str(), r.4?))).collect();
            bests.sort_by_key(|(_, l)| (l.lap_ms, l.id));
            let best = bests.iter().find(|(c, _)| *c == car).map(|(_, l)| *l);
            let rank = best.map(|b| 1 + bests.iter().filter(|(c, l)| *c != car && (l.lap_ms, l.id) < (b.lap_ms, b.id)).count());
            let fastest_other = bests.iter().find(|(c, _)| *c != car).map(|(c, l)| Rival { car: (*c).into(), lap_id: l.id, lap_ms: l.lap_ms });
            // Sessions are newest first; the first one with a valid lap is the last of those.
            let mine_s: Vec<&Vec<&PlayerLap>> = sess.iter().filter(|s| s[0].game == game && s[0].car == car && s[0].track == track && s[0].layout == layout).collect();
            let first_best_ms = mine_s.iter().rev().find_map(|s| sessions::stats(s.iter().copied()).best_ms);
            let st = setups.iter().find(|c| c.game == game && c.car == car && c.track == track && c.layout == layout);
            TrackRow {
                track: track.into(),
                layout: layout.into(),
                laps: here.len(),
                valid_laps: here.iter().filter(|l| l.counts()).count(),
                sessions: mine_s.len(),
                km: km_of(here.iter().copied(), km),
                last_driven: here.iter().map(|l| l.recorded_at).max().unwrap_or(0),
                best: best.map(|b| BestLap { lap_id: b.id, lap_ms: b.lap_ms, recorded_at: b.recorded_at }),
                rank,
                ranked: bests.len(),
                fastest_other,
                first_best_ms,
                history: mine_s.iter().rev().filter_map(|s| Some([s[s.len() - 1].recorded_at, sessions::stats(s.iter().copied()).best_ms? as i64])).collect(),
                std_ms: sessions::stats(here.iter().copied()).std_ms.map(|s| s.round()),
                setups: st.map_or(0, |c| c.setups.len()),
                laps_without_setup: st.map_or(here.len(), |c| c.laps_without_setup),
                incidents: Counts::default(),
                per10: None,
            }
        })
        .collect();
    out.sort_by_key(|t| std::cmp::Reverse(t.last_driven));
    out
}

/// The car's sessions, newest first, at most `max`.
pub fn recent_sessions(laps: &[PlayerLap], game: &str, car: &str, max: usize) -> Vec<SessionRow> {
    sessions::group_sessions(laps, sessions::SESSION_GAP_MS)
        .into_iter()
        .filter(|s| s[0].game == game && s[0].car == car)
        .take(max)
        .map(|s| {
            let st = sessions::stats(s.iter().copied());
            let (first, last) = (s[0], s[s.len() - 1]);
            SessionRow {
                key: first.id,
                track: first.track.clone(),
                layout: first.layout.clone(),
                start_ms: first.recorded_at - first.lap_ms as i64,
                end_ms: last.recorded_at,
                lap_count: s.len(),
                valid_laps: s.iter().filter(|l| l.counts()).count(),
                best_ms: st.best_ms,
                best_lap_id: st.best_lap_id,
            }
        })
        .collect()
}

/// Races, wins, podiums and DNFs from laptrace's race log.
pub fn tally(list: &[races::Race], game: &str, car: &str) -> RaceTally {
    let mine: Vec<&races::Race> = list.iter().filter(|r| r.game == game && r.car == car).collect();
    let pos = |r: &races::Race| r.finish_position.filter(|p| *p > 0 && r.finished);
    RaceTally {
        races: mine.len(),
        wins: mine.iter().filter(|r| pos(r) == Some(1)).count(),
        podiums: mine.iter().filter(|r| pos(r).is_some_and(|p| p <= 3)).count(),
        dnfs: mine.iter().filter(|r| !r.finished).count(),
    }
}

// ---------------------------------------------------------------- with the database and the games

fn km_map(conn: &Connection) -> Km {
    // distance::measured is keyed like carcompare does it: (recorded_at, car) → id.
    let ids: HashMap<(i64, String), i64> = conn
        .prepare("SELECT id, recorded_at, car FROM laps WHERE source = 'player'")
        .and_then(|mut st| st.query_map([], |r| Ok(((r.get(1)?, r.get(2)?), r.get(0)?)))?.collect())
        .unwrap_or_default();
    distance::measured(conn)
        .map(|v| v.into_iter().filter_map(|l| Some((*ids.get(&(l.recorded_at, l.car))?, l.m))).collect())
        .unwrap_or_default()
}

fn from_side(s: carcompare::Side, with_specs: bool) -> Info {
    let has = s.specs != Specs::default();
    Info { id: s.id, name: s.name, brand: s.brand, year: s.year, class: s.class, image: s.image, specs: (with_specs && has).then_some(s.specs), source: if with_specs && has { s.source } else { String::new() } }
}

/// The game's data on a car, light (list) or with specs (car page).
fn info(db: &Path, ac_root: &Path, content: Option<&evocontent::Content>, game: &str, car: &str, with_specs: bool) -> Option<Info> {
    match game {
        "ac" => carcompare::ac_side(ac_root, car).ok().map(|s| from_side(s, with_specs)),
        "evo" => {
            let c = content?;
            let row = c.cars.iter().find(|r| evolaunch::same_car(&r.name, car))?;
            if with_specs {
                let pkg = carcompare::package(&crate::evomods::Paths::from_env().install.join("content.kspkg"));
                if let Ok(s) = carcompare::evo_side(db, c, pkg.as_deref(), &row.id) {
                    return Some(from_side(s, true));
                }
            }
            Some(Info {
                id: row.id.clone(),
                name: row.name.clone(),
                brand: row.brand.clone(),
                year: Some(row.year).filter(|y| *y > 0),
                class: row.class.clone(),
                image: evolaunch::car_images(c, &row.id).0,
                specs: None,
                source: String::new(),
            })
        }
        "rally" | "acc" => crate::carpics::car_info(db, game, car), // the game's picture, else a screenshot
        _ => None,
    }
}

fn list(db: &Path, ac_root: &Path) -> Result<Vec<CarRef>, StatusCode> {
    let conn = store::open(db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let laps = store::player_laps(&conn).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut out = cars(&laps, &km_map(&conn));
    let content = out.iter().any(|c| c.game == "evo").then(|| evocontent::load(db));
    for c in &mut out {
        c.info = info(db, ac_root, content.as_ref(), &c.game, &c.car, false);
    }
    Ok(out)
}

fn page(db: &Path, ac_root: &Path, q: &CarQuery) -> Result<CarPage, StatusCode> {
    let conn = store::open(db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let laps = store::player_laps(&conn).map_err(|e| {
        eprintln!("laptrace-server: reading laps failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let mine: Vec<&PlayerLap> = laps.iter().filter(|l| l.game == q.game && l.car == q.car).collect();
    if mine.is_empty() {
        return Err(StatusCode::NOT_FOUND);
    }
    let km = km_map(&conn);
    let mut tracks = track_rows(&laps, &q.game, &q.car, &km);

    // Incidents per track over the car's timed laps (as carcompare and ratings count them).
    let mut total = Counts::default();
    let mut timed_m: HashMap<(String, String), f64> = HashMap::new();
    if let Ok(mut st) = conn.prepare("SELECT samples, events FROM laps WHERE id = ?1") {
        for l in mine.iter().filter(|l| l.kind == "timed") {
            let Ok((blob, events)) = st.query_row([l.id], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<String>>(1)?))) else { continue };
            let events: Option<Vec<crate::lockups::WheelEvent>> = events.and_then(|j| serde_json::from_str(&j).ok());
            let inc = lap_incidents(events.as_deref(), &recorder::decode_columns(&blob));
            let Some(t) = tracks.iter_mut().find(|t| t.track == l.track && t.layout == l.layout) else { continue };
            for c in [&mut t.incidents, &mut total] {
                c.offs += inc.offs;
                c.locks += inc.locks;
                c.spins += inc.spins;
            }
            *timed_m.entry((l.track.clone(), l.layout.clone())).or_default() += km.get(&l.id).copied().unwrap_or(0.0);
        }
    }
    let race_list = races::list(&conn, i64::MAX).unwrap_or_default();
    for r in race_list.iter().filter(|r| r.game == q.game && r.car == q.car) {
        let (c, p) = (r.incidents.max(0) as u32, r.penalties.unwrap_or(0).max(0) as u32);
        total.contacts += c;
        total.penalties += p;
        if let Some(t) = tracks.iter_mut().find(|t| t.track == r.track && t.layout == r.layout) {
            t.incidents.contacts += c;
            t.incidents.penalties += p;
        }
    }
    for t in &mut tracks {
        t.per10 = per10(&t.incidents, timed_m.get(&(t.track.clone(), t.layout.clone())).copied().unwrap_or(0.0) / 1000.0);
    }
    let content = (q.game == "evo").then(|| evocontent::load(db));
    Ok(CarPage {
        game: q.game.clone(),
        car: q.car.clone(),
        info: info(db, ac_root, content.as_ref(), &q.game, &q.car, true),
        laps: mine.len(),
        valid_laps: mine.iter().filter(|l| l.counts()).count(),
        km: km_of(mine.iter().copied(), &km),
        driven_ms: mine.iter().map(|l| l.lap_ms.max(0) as i64).sum(),
        sessions: tracks.iter().map(|t| t.sessions).sum(),
        first_driven: mine.iter().map(|l| l.recorded_at - l.lap_ms as i64).min().unwrap_or(0),
        last_driven: mine.iter().map(|l| l.recorded_at).max().unwrap_or(0),
        races: tally(&race_list, &q.game, &q.car),
        per10: per10(&total, timed_m.values().sum::<f64>() / 1000.0),
        incidents: total,
        tracks,
        recent: recent_sessions(&laps, &q.game, &q.car, RECENT_SESSIONS),
    })
}

// ---------------------------------------------------------------- HTTP

/// GET /api/cars: every car the player drove, most recent first.
async fn cars_json(State(app): State<Shared>) -> Result<Json<Vec<CarRef>>, StatusCode> {
    tokio::task::spawn_blocking(move || list(&app.db_path, &app.ac_root).map(Json)).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// GET /api/car?game=&car=: one car across every track it ran.
async fn car_json(State(app): State<Shared>, Query(q): Query<CarQuery>) -> Result<Json<CarPage>, StatusCode> {
    tokio::task::spawn_blocking(move || page(&app.db_path, &app.ac_root, &q).map(Json)).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/cars", get(cars_json)).route("/api/car", get(car_json))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap(id: i64, game: &str, track: &str, car: &str, at: i64, ms: i32, valid: bool) -> PlayerLap {
        PlayerLap {
            id,
            game: game.into(),
            track: track.into(),
            layout: "GP".into(),
            car: car.into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: vec![],
            valid,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 4500.0,
            recorded_at: at,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    const H: i64 = 3_600_000;

    fn sample() -> Vec<PlayerLap> {
        vec![
            // m4 at Kyalami: two sessions a day apart, 112 then 110.
            lap(1, "evo", "Kyalami", "m4", 10 * H, 112_000, true),
            lap(2, "evo", "Kyalami", "m4", 10 * H + 120_000, 113_000, true),
            lap(3, "evo", "Kyalami", "m4", 34 * H, 110_000, true),
            lap(4, "evo", "Kyalami", "m4", 34 * H + 120_000, 105_000, false),
            // 296 faster at Kyalami.
            lap(5, "evo", "Kyalami", "296", 40 * H, 108_000, true),
            // m4 alone at Monza, invalid only.
            lap(6, "evo", "Monza", "m4", 50 * H, 100_000, false),
            // Same string in AC is another car.
            lap(7, "ac", "Kyalami", "m4", 60 * H, 90_000, true),
        ]
    }

    #[test]
    fn cars_are_per_game_most_recent_first() {
        let km: Km = [(1, 4500.0), (2, 4500.0), (3, 4500.0)].into_iter().collect();
        let c = cars(&sample(), &km);
        assert_eq!(c.iter().map(|c| (c.game.as_str(), c.car.as_str())).collect::<Vec<_>>(), vec![("ac", "m4"), ("evo", "m4"), ("evo", "296")]);
        let m4 = &c[1];
        assert_eq!((m4.laps, m4.valid_laps, m4.tracks, m4.sessions, m4.km), (5, 3, 2, 3, 13.5));
        assert_eq!(m4.driven_ms, 112_000 + 113_000 + 110_000 + 105_000 + 100_000);
    }

    #[test]
    fn track_rows_rank_against_the_other_cars() {
        let rows = track_rows(&sample(), "evo", "m4", &Km::new());
        assert_eq!(rows.iter().map(|r| r.track.as_str()).collect::<Vec<_>>(), vec!["Monza", "Kyalami"]);
        let k = &rows[1];
        assert_eq!(k.best.as_ref().map(|b| (b.lap_id, b.lap_ms)), Some((3, 110_000)));
        assert_eq!((k.rank, k.ranked, k.sessions), (Some(2), 2, 2));
        assert_eq!(k.fastest_other, Some(Rival { car: "296".into(), lap_id: 5, lap_ms: 108_000 }));
        assert_eq!(k.first_best_ms, Some(112_000), "the first session's best, not the PB");
        assert_eq!(k.history, vec![[10 * H + 120_000, 112_000], [34 * H + 120_000, 110_000]]);
        assert_eq!((k.setups, k.laps_without_setup), (0, 4));
        let m = &rows[0];
        assert!(m.best.is_none() && m.rank.is_none() && m.fastest_other.is_none());
        assert_eq!(m.ranked, 0);
        // The 296 is first at Kyalami, the m4 the fastest other.
        let r = track_rows(&sample(), "evo", "296", &Km::new());
        assert_eq!((r[0].rank, r[0].fastest_other.as_ref().map(|o| o.car.as_str())), (Some(1), Some("m4")));
    }

    #[test]
    fn setups_are_counted_per_track() {
        let mut laps = sample();
        laps[0].setup = Some("[FRONT]\nVALUE=1\n".into());
        laps[1].setup = Some("[FRONT]\nVALUE=1\n".into());
        laps[2].setup = Some("[FRONT]\nVALUE=2\n".into());
        let rows = track_rows(&laps, "evo", "m4", &Km::new());
        assert_eq!((rows[1].setups, rows[1].laps_without_setup), (2, 1));
    }

    #[test]
    fn recent_sessions_are_newest_first_and_capped() {
        let s = recent_sessions(&sample(), "evo", "m4", 2);
        assert_eq!(s.iter().map(|s| (s.key, s.lap_count, s.best_ms)).collect::<Vec<_>>(), vec![(6, 1, None), (3, 2, Some(110_000))]);
    }

    #[test]
    fn race_tally() {
        let race = |car: &str, pos: Option<i32>, finished: bool| races::Race {
            id: 0,
            started_at: 0,
            ended_at: 0,
            game: "evo".into(),
            track: "Kyalami".into(),
            layout: "GP".into(),
            car: car.into(),
            driver: String::new(),
            start_position: None,
            finish_position: pos,
            field_size: 10,
            laps: 5,
            total_laps: 5,
            best_lap_ms: None,
            incidents: 0,
            penalties: None,
            winner: None,
            finished,
            session_key: None,
        };
        let l = vec![race("m4", Some(1), true), race("m4", Some(3), true), race("m4", Some(7), false), race("296", Some(1), true)];
        assert_eq!(tally(&l, "evo", "m4"), RaceTally { races: 3, wins: 1, podiums: 2, dnfs: 1 });
    }
}
