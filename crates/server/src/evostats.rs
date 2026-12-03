//! Per-car numbers for the EVO launcher's car cards (#128): from laptrace's
//! own EVO laps (km, laps, sessions, best lap per track, last driven) and from
//! EVO's `Saved Games/ACE/Results/*.sessionresults.json` (races, wins,
//! podiums, DNFs). Read-only; laptrace's race log is used for a car with no
//! EVO result files.

use crate::evolaunch::same_car;
use crate::sessions::SESSION_GAP_MS;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct TrackBest {
    pub track: String,
    pub layout: String,
    pub best_ms: i64,
    pub laps: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CarStats {
    pub km: f64,
    pub laps: i64,
    pub sessions: i64,
    /// Best valid timed lap per track and layout, fastest track first by name.
    pub best: Vec<TrackBest>,
    pub races: i64,
    pub wins: i64,
    pub podiums: i64,
    pub dnfs: i64,
    /// unix ms of the last lap or race.
    pub last_driven: Option<i64>,
}

impl CarStats {
    pub fn driven(&self) -> bool {
        self.laps > 0 || self.races > 0
    }
}

/// One player lap, as far as the cards need it.
#[derive(Clone, Debug)]
pub struct Lap {
    pub car: String,
    pub track: String,
    pub layout: String,
    pub lap_ms: i64,
    pub valid_timed: bool,
    pub recorded_at: i64,
    pub m: f64,
}

/// The player's result in one EVO race.
#[derive(Clone, Debug, PartialEq)]
pub struct RaceResult {
    pub car: String,
    /// 0 = winner.
    pub position: usize,
    pub dnf: bool,
    pub at: Option<i64>,
}

#[derive(Deserialize)]
struct ResultsFile {
    #[serde(default)]
    session: String,
    #[serde(default)]
    drivers: Vec<ResultDriver>,
}

#[derive(Deserialize)]
struct ResultDriver {
    #[serde(default)]
    position: usize,
    #[serde(default)]
    driver_name: String,
    #[serde(default)]
    car_name: String,
    #[serde(default)]
    laps: u64,
    #[serde(default)]
    total_time: String,
}

/// EVO marks AI drivers with a bullet ("•Brandon"); the player has none.
fn is_ai(name: &str) -> bool {
    name.starts_with('\u{2022}')
}

/// "261130-1215_SP_Race.sessionresults.json" -> unix ms (the name's local
/// time, read as UTC: only used for "last driven").
pub fn file_time(name: &str) -> Option<i64> {
    let d = name.get(..11)?;
    let n = |r: std::ops::Range<usize>| d.get(r)?.parse::<i64>().ok();
    if d.as_bytes().get(6) != Some(&b'-') {
        return None;
    }
    let (y, m, day, h, mi) = (2000 + n(0..2)?, n(2..4)?, n(4..6)?, n(7..9)?, n(9..11)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    // days from civil (Howard Hinnant)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(((days * 24 + h) * 60 + mi) * 60_000)
}

/// The player's line of a race results file; None for practice or no player.
pub fn race_result(json: &str, file_name: &str) -> Option<RaceResult> {
    let f: ResultsFile = serde_json::from_str(json).ok()?;
    if f.session != "Race" {
        return None;
    }
    let me = f.drivers.iter().find(|d| !is_ai(&d.driver_name))?;
    let most = f.drivers.iter().map(|d| d.laps).max().unwrap_or(0);
    Some(RaceResult {
        car: me.car_name.clone(),
        position: me.position,
        dnf: me.total_time.trim().is_empty() || me.laps < most,
        at: file_time(file_name),
    })
}

pub fn read_results(dir: &Path) -> Vec<RaceResult> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".sessionresults.json") {
            continue;
        }
        if let Some(r) = std::fs::read_to_string(e.path()).ok().and_then(|t| race_result(&t, &name)) {
            out.push(r);
        }
    }
    out
}

/// A race from laptrace's own race log (EVO game only): car, finish position (1-based), ended_at.
#[derive(Clone, Debug)]
pub struct LoggedRace {
    pub car: String,
    pub finish: Option<i64>,
    pub finished: bool,
    pub ended_at: i64,
}

/// Stats for one car (its EVO display name).
pub fn stats(name: &str, laps: &[Lap], results: &[RaceResult], logged: &[LoggedRace]) -> CarStats {
    let mut s = CarStats::default();
    let mut mine: Vec<&Lap> = laps.iter().filter(|l| same_car(name, &l.car)).collect();
    mine.sort_by_key(|l| l.recorded_at);
    let mut best: BTreeMap<(String, String), TrackBest> = BTreeMap::new();
    let mut prev: Option<&Lap> = None;
    for l in &mine {
        s.laps += 1;
        s.km += l.m / 1000.0;
        if prev.is_none_or(|p| l.recorded_at - p.recorded_at > SESSION_GAP_MS || p.track != l.track || p.layout != l.layout) {
            s.sessions += 1;
        }
        prev = Some(l);
        let b = best.entry((l.track.clone(), l.layout.clone())).or_insert_with(|| TrackBest { track: l.track.clone(), layout: l.layout.clone(), best_ms: 0, laps: 0 });
        b.laps += 1;
        if l.valid_timed && l.lap_ms > 0 && (b.best_ms == 0 || l.lap_ms < b.best_ms) {
            b.best_ms = l.lap_ms;
        }
    }
    s.km = (s.km * 10.0).round() / 10.0;
    s.best = best.into_values().collect();
    s.last_driven = mine.last().map(|l| l.recorded_at);

    let evo: Vec<&RaceResult> = results.iter().filter(|r| same_car(name, &r.car)).collect();
    if !evo.is_empty() {
        for r in &evo {
            s.races += 1;
            s.wins += i64::from(!r.dnf && r.position == 0);
            s.podiums += i64::from(!r.dnf && r.position <= 2);
            s.dnfs += i64::from(r.dnf);
            s.last_driven = s.last_driven.max(r.at);
        }
    } else {
        for r in logged.iter().filter(|r| same_car(name, &r.car)) {
            s.races += 1;
            match r.finish.filter(|_| r.finished) {
                Some(p) => {
                    s.wins += i64::from(p == 1);
                    s.podiums += i64::from((1..=3).contains(&p));
                }
                None => s.dnfs += 1,
            }
            s.last_driven = s.last_driven.max(Some(r.ended_at));
        }
    }
    s
}

/// Every EVO player lap with its measured distance.
pub fn evo_laps(db: &Path) -> Vec<Lap> {
    let Ok(conn) = crate::store::open(db) else { return vec![] };
    let measured: BTreeMap<(i64, String), f64> = crate::distance::measured(&conn)
        .map(|v| v.into_iter().filter(|l| l.game == "evo").map(|l| ((l.recorded_at, l.car), l.m)).collect())
        .unwrap_or_default();
    let q = "SELECT car, track, layout, lap_ms, valid = 1 AND kind = 'timed' AND excluded = 0, recorded_at FROM laps WHERE game = 'evo' AND source = 'player'";
    let Ok(mut st) = conn.prepare(q) else { return vec![] };
    st.query_map([], |r| {
        Ok(Lap { car: r.get(0)?, track: r.get(1)?, layout: r.get(2)?, lap_ms: r.get(3)?, valid_timed: r.get::<_, i64>(4)? != 0, recorded_at: r.get(5)?, m: 0.0 })
    })
    .map(|rows| {
        rows.flatten()
            .map(|mut l| {
                l.m = measured.get(&(l.recorded_at, l.car.clone())).copied().unwrap_or(0.0);
                l
            })
            .collect()
    })
    .unwrap_or_default()
}

/// laptrace's race log rows for EVO.
pub fn logged_races(db: &Path) -> Vec<LoggedRace> {
    let Ok(conn) = crate::store::open(db) else { return vec![] };
    let Ok(mut st) = conn.prepare("SELECT car, finish_position, finished, ended_at FROM races WHERE game = 'evo'") else { return vec![] };
    st.query_map([], |r| Ok(LoggedRace { car: r.get(0)?, finish: r.get(1)?, finished: r.get::<_, i64>(2)? != 0, ended_at: r.get(3)? }))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RACE: &str = r#"{"session":"Race","track":"Kyalami","layout":"GP Race","drivers":[
        {"position":0,"driver_name":"•Diego","car_name":"Ferrari 296 GT3","laps":5,"total_time":"09:36.590"},
        {"position":4,"driver_name":"charlie","car_name":"BMW M4 GT3 Evo","laps":5,"total_time":"09:53.441"}]}"#;

    fn lap(car: &str, track: &str, ms: i64, valid: bool, at: i64, m: f64) -> Lap {
        Lap { car: car.into(), track: track.into(), layout: "GP".into(), lap_ms: ms, valid_timed: valid, recorded_at: at, m }
    }

    #[test]
    fn results_file_gives_the_players_race() {
        let r = race_result(RACE, "261130-1549_SP_Race.sessionresults.json").unwrap();
        assert_eq!((r.car.as_str(), r.position, r.dnf), ("BMW M4 GT3 Evo", 4, false));
        assert_eq!(r.at, Some(1_796_053_740_000), "2026-11-30 15:49");
        assert!(race_result(&RACE.replace("\"Race\",\"track", "\"Practice\",\"track"), "x").is_none());
        let dnf = RACE.replace("\"laps\":5,\"total_time\":\"09:53.441\"", "\"laps\":2,\"total_time\":\"\"");
        assert!(race_result(&dnf, "x").unwrap().dnf);
        assert_eq!(file_time("261129-2251_SP_Race"), Some(1_795_992_660_000));
        assert_eq!(file_time("nonsense-name"), None);
    }

    #[test]
    fn stats_per_car() {
        let h = 3_600_000;
        let laps = vec![
            lap("Ferrari 296 GT3", "Kyalami", 111_261, true, 1000, 4500.0),
            lap("Ferrari 296 GT3", "Kyalami", 110_000, false, 2000, 4500.0),
            lap("Ferrari 296 GT3", "Kyalami", 112_000, true, 2000 + h, 4500.0),
            lap("Ferrari 296 GT3", "Laguna Seca", 89_067, true, 3000 + h, 3600.0),
            lap("BMW M4 GT3 Evo", "Kyalami", 111_615, true, 5000, 4500.0),
        ];
        let results = vec![
            RaceResult { car: "Ferrari 296 GT3".into(), position: 0, dnf: false, at: Some(9 * h) },
            RaceResult { car: "Ferrari 296 GT3".into(), position: 2, dnf: false, at: Some(h) },
            RaceResult { car: "Ferrari 296 GT3".into(), position: 3, dnf: true, at: Some(h) },
        ];
        let s = stats("Ferrari 296 GT3", &laps, &results, &[]);
        assert_eq!((s.laps, s.sessions, s.km), (4, 3, 17.1));
        assert_eq!(s.best.iter().map(|b| (b.track.as_str(), b.best_ms, b.laps)).collect::<Vec<_>>(), [("Kyalami", 111_261, 3), ("Laguna Seca", 89_067, 1)]);
        assert_eq!((s.races, s.wins, s.podiums, s.dnfs), (3, 1, 2, 1));
        assert_eq!(s.last_driven, Some(9 * h));
        let b = stats("BMW M4 GT3", &laps, &results, &[LoggedRace { car: "BMW M4 GT3 Evo".into(), finish: Some(3), finished: true, ended_at: 7 }]);
        assert_eq!((b.laps, b.races, b.podiums, b.wins), (1, 1, 1, 0), "race log used when EVO has no results for the car");
        assert!(!stats("Porsche 935", &laps, &results, &[]).driven());
    }
}
