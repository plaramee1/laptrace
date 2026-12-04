//! Driver ratings (#152): a race rating (Elo), a pace rating and a safety
//! grade, all worked out from stored data each time (cached until it changes).
//!
//! - **Race rating** starts at `START`. Every race against the AI is scored as
//!   pairwise Elo: the player against each other car, a win when he finished
//!   ahead. All AI cars in a race get one rating from the AI strength
//!   (`ai_rating`). The K-factor is shared out over the opponents, so a
//!   20-car race moves the rating no more than a 1-against-1 would; the first
//!   `PROVISIONAL` races count double so a new rating settles quickly. A DNF
//!   loses to everyone still running. Races under `MIN_RACE_LAPS` laps (quit
//!   on lap 1 included) do not count. Sources: EVO's
//!   `Results/*.sessionresults.json` (every driver), else laptrace's race log
//!   (races.rs: only the player's position). One rating overall and one per
//!   class (GT3, GT4, Cup, Formula, Road…).
//! - **Pace rating**, from laps: per car/track, each session's best valid lap
//!   against the reference mastery uses (references.rs: Kunos medals, AI at
//!   100 %, your target, else the simulated lap): `Reference::pace_pct` puts
//!   the reference's Alien time at 102 %, Pro at 104 %, Club at 107 %,
//!   `pace_of` maps that to 0–3000 (Alien = 2500), and the sessions are
//!   averaged with the newest weighing most
//!   (`PACE_HALF_LIFE`), so a slow session pulls it down. Overall: weighted by
//!   km driven per car/track.
//! - **Safety**: incident points per 10 km over the last `WINDOW_KM` km:
//!   track limits, lock-ups, spins/big moments, race contacts and penalties,
//!   graded A–D (`grade`).
//!
//! Excluded sessions count for none of them.

use crate::evolaunch::{pb, Mode};
use crate::lockups::{Kind, WheelEvent};
use crate::sessions::{group_sessions, is_excluded, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::references::Reference;
use crate::{distance, limits, mastery, races, recorder, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

// ---------------------------------------------------------------- race rating

/// Everyone starts here.
pub const START: f64 = 1500.0;
/// Most a race can move the rating (all opponents together).
pub const K: f64 = 64.0;
/// The first races count this many times.
pub const PROVISIONAL_K: f64 = 2.0;
pub const PROVISIONAL: usize = 5;
/// A race needs this many laps completed by the player to count.
pub const MIN_RACE_LAPS: i32 = 2;
/// AI strength (%) assumed when the game does not say.
pub const AI_DEFAULT: f64 = 90.0;
/// AI rating at 90 %, and per percentage point: 80 % = 1200, 100 % = 1800.
pub const AI_AT_90: f64 = 1500.0;
pub const AI_PER_PCT: f64 = 30.0;

/// The rating of an AI car at this strength (%).
pub fn ai_rating(strength: f64) -> f64 {
    AI_AT_90 + (strength - 90.0) * AI_PER_PCT
}

/// Expected score against one opponent.
pub fn expected(me: f64, them: f64) -> f64 {
    1.0 / (1.0 + 10f64.powf((them - me) / 400.0))
}

/// Rating change for one race: `wins` and `losses` against opponents all rated `opp`.
pub fn race_delta(me: f64, opp: f64, wins: i32, losses: i32, k: f64) -> f64 {
    let n = wins + losses;
    if n <= 0 {
        return 0.0;
    }
    k * (wins as f64 - n as f64 * expected(me, opp)) / n as f64
}

/// One driver's line of a race, for pairwise scoring.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    /// 0 = winner.
    pub position: usize,
    pub dnf: bool,
}

/// Whether `me` beat `them`: a DNF loses to everyone still running; otherwise by position.
pub fn beat(me: Line, them: Line) -> bool {
    match (me.dnf, them.dnf) {
        (true, false) => false,
        (false, true) => true,
        _ => me.position < them.position,
    }
}

/// A race as the rating sees it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RaceIn {
    /// unix ms, race start and end.
    pub started_at: i64,
    pub at: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    /// "evo results" or "race log".
    pub source: &'static str,
    /// Laps the player completed.
    pub laps: i32,
    /// 1-based; 0 = unknown.
    pub position: i32,
    pub field: i32,
    pub dnf: bool,
    pub wins: i32,
    pub losses: i32,
    pub ai_strength: f64,
    /// "save" (EVO's race save) or "default".
    pub ai_from: &'static str,
    pub session_key: Option<i64>,
}

/// Why a race does not count, or None when it does.
pub fn skip_reason(r: &RaceIn) -> Option<&'static str> {
    if r.laps < MIN_RACE_LAPS {
        Some("under 2 laps")
    } else if r.position <= 0 {
        Some("position unknown")
    } else if r.wins + r.losses == 0 {
        Some("no opponents")
    } else {
        None
    }
}

/// Car class from its name: GT3, GT4, GT2, GTE, Cup, Formula, Prototype or Road.
pub fn class_of(car: &str) -> &'static str {
    let c = car.to_lowercase().replace(['_', '-'], " ");
    let has = |w: &str| c.split_whitespace().any(|t| t == w);
    let any = |ws: &[&str]| ws.iter().any(|w| c.contains(w));
    if any(&["gt3"]) {
        "GT3"
    } else if any(&["gt4"]) {
        "GT4"
    } else if any(&["gt2"]) {
        "GT2"
    } else if any(&["gte", "rsr", "gtlm"]) {
        "GTE"
    } else if any(&["formula", "f1", "f2", "f3", "f4", "tatuus", "lotus 98t", "lotus 49", "lotus 72", "sf15", "sf70", "dallara f", "rss formula", "fa1", "exos"]) || has("f2004") {
        "Formula"
    } else if any(&["lmp", "lmh", "lmdh", "hypercar", "p1 ", "sport prototype", "dpi"]) {
        "Prototype"
    } else if any(&["cup", "challenge", "trofeo", "super trofeo", "spec"]) {
        "Cup"
    } else {
        "Road"
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RatedRace {
    #[serde(flatten)]
    pub race: RaceIn,
    pub class: &'static str,
    /// None when the race counted.
    pub skipped: Option<&'static str>,
    pub ai_rating: f64,
    pub before: f64,
    pub after: f64,
    pub delta: f64,
    pub class_before: f64,
    pub class_after: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Point {
    pub at: i64,
    pub value: f64,
    pub delta: f64,
    pub session_key: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ClassRating {
    pub class: &'static str,
    pub rating: f64,
    pub races: usize,
    pub history: Vec<Point>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RaceRating {
    pub rating: f64,
    /// Change in the latest rated race.
    pub delta: Option<f64>,
    pub races: usize,
    pub provisional: bool,
    pub history: Vec<Point>,
    pub classes: Vec<ClassRating>,
    /// Newest first, skipped ones too.
    pub list: Vec<RatedRace>,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Rate the races, oldest first.
pub fn rate(mut list: Vec<RaceIn>) -> RaceRating {
    list.sort_by_key(|r| r.at);
    let mut me = START;
    let mut n = 0usize;
    let mut history = Vec::new();
    let mut classes: BTreeMap<&'static str, (f64, usize, Vec<Point>)> = BTreeMap::new();
    let mut out = Vec::new();
    for r in list {
        let class = class_of(&r.car);
        let opp = ai_rating(r.ai_strength);
        let skipped = skip_reason(&r);
        let c = classes.entry(class).or_insert((START, 0, Vec::new()));
        let (before, class_before) = (me, c.0);
        if skipped.is_none() {
            let k = |count: usize| if count < PROVISIONAL { K * PROVISIONAL_K } else { K };
            me += race_delta(me, opp, r.wins, r.losses, k(n));
            c.0 += race_delta(c.0, opp, r.wins, r.losses, k(c.1));
            n += 1;
            c.1 += 1;
            history.push(Point { at: r.at, value: round1(me), delta: round1(me - before), session_key: r.session_key });
            c.2.push(Point { at: r.at, value: round1(c.0), delta: round1(c.0 - class_before), session_key: r.session_key });
        }
        out.push(RatedRace {
            class,
            skipped,
            ai_rating: opp,
            before: round1(before),
            after: round1(me),
            delta: round1(me - before),
            class_before: round1(class_before),
            class_after: round1(c.0),
            race: r,
        });
    }
    out.reverse();
    RaceRating {
        rating: round1(me),
        delta: history.last().map(|p| p.delta),
        races: n,
        provisional: n < PROVISIONAL,
        history,
        classes: classes
            .into_iter()
            .filter(|(_, v)| v.1 > 0)
            .map(|(class, (rating, races, history))| ClassRating { class, rating: round1(rating), races, history })
            .collect(),
        list: out,
    }
}

// ---------------------------------------------------------------- EVO results

#[derive(Deserialize)]
struct ResultsFile {
    #[serde(default)]
    session: String,
    #[serde(default)]
    track: String,
    #[serde(default)]
    layout: String,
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
    laps: i32,
    #[serde(default)]
    total_time: String,
}

/// "09:38.473" or "1:09:38.473" -> ms.
pub fn parse_time(s: &str) -> Option<i64> {
    let mut ms = 0f64;
    for part in s.trim().split(':') {
        ms = ms * 60.0 + part.parse::<f64>().ok()?;
    }
    (!s.trim().is_empty()).then_some((ms * 1000.0).round() as i64)
}

/// A race results file as a rated race; None for practice, no player or no drivers.
/// `at`: when the file was written (unix ms).
pub fn evo_race(json: &str, at: i64, strength: f64, ai_from: &'static str) -> Option<RaceIn> {
    let f: ResultsFile = serde_json::from_str(json).ok()?;
    if f.session != "Race" {
        return None;
    }
    // EVO marks AI drivers with a bullet ("•Brandon"); the player has none.
    let me_i = f.drivers.iter().position(|d| !d.driver_name.starts_with('\u{2022}'))?;
    let most = f.drivers.iter().map(|d| d.laps).max().unwrap_or(0);
    let line = |d: &ResultDriver| Line { position: d.position, dnf: d.total_time.trim().is_empty() || d.laps < most };
    let me = &f.drivers[me_i];
    let my = line(me);
    let (mut wins, mut losses) = (0, 0);
    for (i, d) in f.drivers.iter().enumerate() {
        if i != me_i {
            if beat(my, line(d)) {
                wins += 1;
            } else {
                losses += 1;
            }
        }
    }
    let length = f.drivers.iter().filter_map(|d| parse_time(&d.total_time)).min().or_else(|| parse_time(&me.total_time)).unwrap_or(0);
    Some(RaceIn {
        started_at: at - length,
        at,
        game: "evo".into(),
        track: f.track,
        layout: f.layout,
        car: me.car_name.clone(),
        source: "evo results",
        laps: me.laps,
        position: me.position as i32 + 1,
        field: f.drivers.len() as i32,
        dnf: my.dnf,
        wins,
        losses,
        ai_strength: strength,
        ai_from,
        session_key: None,
    })
}

/// Every race in EVO's results folder.
pub fn read_evo_results(dir: &Path, strength: f64, ai_from: &'static str) -> Vec<RaceIn> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".sessionresults.json") {
            continue;
        }
        let at = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .or_else(|| crate::evostats::file_time(&name));
        let (Some(at), Ok(text)) = (at, std::fs::read_to_string(e.path())) else { continue };
        out.extend(evo_race(&text, at, strength, ai_from));
    }
    out
}

/// `GameModeSave.sessions` (3) → AI strength (30), a percentage.
const SESSIONS: u32 = 3;
const AI_STRENGTH: u32 = 30;
const AI_STRENGTH_MAX: u32 = 31;

/// AI strength (%) in EVO's race save, when it holds a believable one. EVO
/// keeps a min (field 30) and max (field 31); the AI field is spread across
/// that range, so the midpoint is used. A missing or unbelievable max falls
/// back to the min alone.
pub fn save_strength(save: &[u8]) -> Option<f64> {
    let s = pb::parse(pb::bytes(&pb::parse(save)?, SESSIONS)?)?;
    let ok = |v: &u64| (50..=120).contains(v);
    let min = pb::uint(&s, AI_STRENGTH).filter(ok)?;
    let max = pb::uint(&s, AI_STRENGTH_MAX).filter(ok).filter(|m| *m >= min).unwrap_or(min);
    Some((min + max) as f64 / 2.0)
}

/// A race from laptrace's race log.
pub fn logged_race(r: &races::Race, strength: f64, ai_from: &'static str) -> RaceIn {
    let pos = r.finish_position.unwrap_or(0);
    let field = r.field_size;
    let opponents = (field - 1).max(0);
    let wins = if r.finished && pos > 0 { (field - pos).clamp(0, opponents) } else { 0 };
    RaceIn {
        started_at: r.started_at,
        at: r.ended_at,
        game: r.game.clone(),
        track: r.track.clone(),
        layout: r.layout.clone(),
        car: r.car.clone(),
        source: "race log",
        laps: r.laps,
        position: pos,
        field,
        dnf: !r.finished,
        wins,
        losses: opponents - wins,
        ai_strength: strength,
        ai_from,
        session_key: None,
    }
}

/// EVO results first; a race-log row overlapping one of them is the same race.
pub fn merge(evo: Vec<RaceIn>, logged: Vec<RaceIn>) -> Vec<RaceIn> {
    let slack = 60_000;
    let mut out: Vec<RaceIn> = logged
        .into_iter()
        .filter(|l| !(l.game == "evo" && evo.iter().any(|e| l.started_at <= e.at + slack && l.at >= e.started_at - slack)))
        .collect();
    out.extend(evo);
    out
}

/// A session's span, for linking races and dropping excluded ones.
pub struct Span {
    pub key: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub start: i64,
    pub end: i64,
    pub excluded: bool,
}

/// Link races to the session they overlap (same game; car too when it matches),
/// take its track/layout naming, and drop races in an excluded session.
pub fn link(list: Vec<RaceIn>, spans: &[Span]) -> Vec<RaceIn> {
    let slack = 60_000;
    list.into_iter()
        .filter_map(|mut r| {
            let over = |s: &&Span| s.game == r.game && s.start <= r.at + slack && s.end >= r.started_at - slack;
            let best = spans
                .iter()
                .filter(over)
                .max_by_key(|s| (crate::evolaunch::same_car(&r.car, &s.car) || s.car == r.car, s.end.min(r.at) - s.start.max(r.started_at)));
            if let Some(s) = best {
                if s.excluded {
                    return None;
                }
                r.session_key = Some(s.key);
                r.track = s.track.clone();
                r.layout = s.layout.clone();
            }
            Some(r)
        })
        .collect()
}

// ---------------------------------------------------------------- pace

/// Rating at 100 % of the simulated lap, and points lost per percent slower.
pub const PACE_MAX: f64 = 3000.0;
pub const PACE_PER_PCT: f64 = 250.0;
/// A session this many sessions old (same car/track) weighs half.
pub const PACE_HALF_LIFE: f64 = 2.0;

/// 0–3000 from a lap's place on the pace scale (`Reference::pace_pct`): 102 %
/// = 2500 (the reference's Alien time), 104 % = 2000 (Pro), 107 % = 1250 (Club). None from 112 % up: off the
/// scale (a first slow lap, one lap behind traffic), so it says nothing about pace.
pub fn pace_of(pct: f64) -> Option<f64> {
    let v = PACE_MAX - (pct - 100.0) * PACE_PER_PCT;
    (v > 0.0).then(|| v.min(PACE_MAX))
}

/// One session for the pace rating.
#[derive(Clone, Debug)]
pub struct PaceSession {
    pub key: i64,
    pub at: i64,
    pub combo: (String, String, String, String),
    /// Best valid lap; None = no valid lap.
    pub best_ms: Option<i32>,
    pub m: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ComboPace {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub rating: f64,
    /// The reference lap (Kunos gold, AI, target, simulated lap) and what it is.
    pub ref_ms: i32,
    pub ref_label: String,
    /// The latest session's best valid lap.
    pub last_best_ms: i32,
    pub km: f64,
    pub sessions: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PaceRating {
    pub rating: Option<f64>,
    pub delta: Option<f64>,
    pub history: Vec<Point>,
    pub combos: Vec<ComboPace>,
}

/// Weighted mean of session ratings, oldest first: the newest weighs 1.
fn decayed(rs: &[f64]) -> f64 {
    let n = rs.len();
    let (mut s, mut w) = (0.0, 0.0);
    for (i, r) in rs.iter().enumerate() {
        let wi = 0.5f64.powf((n - 1 - i) as f64 / PACE_HALF_LIFE);
        s += wi * r;
        w += wi;
    }
    s / w
}

/// `sessions` oldest first; `refs`: the reference per combo (none = no level yet).
pub fn pace(sessions: &[PaceSession], refs: &HashMap<(String, String, String, String), Reference>) -> PaceRating {
    #[derive(Default)]
    struct C {
        rs: Vec<f64>,
        m: f64,
        last: i32,
    }
    let mut by: BTreeMap<&(String, String, String, String), C> = BTreeMap::new();
    let mut history: Vec<Point> = Vec::new();
    for s in sessions {
        let c = by.entry(&s.combo).or_default();
        c.m += s.m;
        let (Some(best), Some(r)) = (s.best_ms, refs.get(&s.combo)) else { continue };
        // Off the scale: no pace value, so no point and no weight in the average.
        let Some(v) = pace_of(r.pace_pct(best)) else { continue };
        c.rs.push(v);
        c.last = best;
        let (mut sum, mut km) = (0.0, 0.0);
        for c in by.values().filter(|c| !c.rs.is_empty()) {
            let w = c.m.max(1.0);
            sum += w * decayed(&c.rs);
            km += w;
        }
        let v = (sum / km).round();
        let delta = history.last().map_or(0.0, |p: &Point| v - p.value);
        history.push(Point { at: s.at, value: v, delta, session_key: Some(s.key) });
    }
    let mut combos: Vec<ComboPace> = by
        .into_iter()
        .filter(|(_, c)| !c.rs.is_empty())
        .map(|(k, c)| ComboPace {
            game: k.0.clone(),
            track: k.1.clone(),
            layout: k.2.clone(),
            car: k.3.clone(),
            rating: decayed(&c.rs).round(),
            ref_ms: refs[k].base_ms,
            ref_label: refs[k].label.clone(),
            last_best_ms: c.last,
            km: round1(c.m / 1000.0),
            sessions: c.rs.len(),
        })
        .collect();
    combos.sort_by(|a, b| b.km.total_cmp(&a.km));
    PaceRating { rating: history.last().map(|p| p.value), delta: history.last().map(|p| p.delta), history, combos }
}

// ---------------------------------------------------------------- safety

/// The window the grade looks at, and the least driving it needs.
pub const WINDOW_KM: f64 = 200.0;
pub const MIN_KM: f64 = 20.0;
/// Incident points.
pub const PTS_OFF: f64 = 1.0;
pub const PTS_LOCK: f64 = 0.5;
pub const PTS_SPIN: f64 = 2.0;
pub const PTS_CONTACT: f64 = 4.0;
pub const PTS_PENALTY: f64 = 2.0;
/// Points per 10 km under each bound: A, B, C; D above.
pub const GRADES: [f64; 3] = [2.0, 4.0, 8.0];

pub fn grade(per10: f64) -> &'static str {
    if per10 < GRADES[0] {
        "A"
    } else if per10 < GRADES[1] {
        "B"
    } else if per10 < GRADES[2] {
        "C"
    } else {
        "D"
    }
}

/// Lock-ups of several wheels at one spot are one incident.
pub fn lock_incidents(events: &[WheelEvent]) -> u32 {
    let mut pos: Vec<f32> = events.iter().filter(|e| e.kind == Kind::Lock).map(|e| e.pos).collect();
    pos.sort_by(f32::total_cmp);
    let mut n = 0;
    let mut last = f32::NEG_INFINITY;
    for p in pos {
        if p - last > 0.005 {
            n += 1;
        }
        last = p;
    }
    n
}

/// Spins and big moments: speed down by 40 % or more within 2 s, from over
/// 60 km/h, with the brake off. One per 5 s.
pub fn spins(t_ms: &[f32], speed: &[f32], brake: &[f32]) -> u32 {
    let n = t_ms.len().min(speed.len()).min(brake.len());
    let mut count = 0;
    let mut i = 0;
    while i < n {
        let mut hit = None;
        if speed[i] > 60.0 && brake[i] < 0.1 {
            let mut j = i + 1;
            while j < n && t_ms[j] - t_ms[i] <= 2000.0 {
                if brake[j] >= 0.1 {
                    break;
                }
                if speed[j] <= speed[i] * 0.6 {
                    hit = Some(j);
                    break;
                }
                j += 1;
            }
        }
        if let Some(j) = hit {
            count += 1;
            let t = t_ms[j] + 5000.0;
            i = j;
            while i < n && t_ms[i] < t {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    count
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct LapIncidents {
    pub offs: u32,
    pub locks: u32,
    pub spins: u32,
}

/// What one stored lap holds: track limits (stored, else rebuilt from the
/// samples), lock-ups (only known when the lap stored its events) and spins.
pub fn lap_incidents(events: Option<&[WheelEvent]>, cols: &[Vec<f32>]) -> LapIncidents {
    let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i)).map(Vec::as_slice).unwrap_or(&[]);
    LapIncidents {
        offs: limits::lap_offs(events, cols).len() as u32,
        locks: events.map_or(0, lock_incidents),
        spins: spins(col("t_ms"), col("speed_kmh"), col("brake")),
    }
}

/// One lap or race for the safety window, oldest first.
#[derive(Clone, Debug, Default)]
pub struct SafetyItem {
    pub at: i64,
    pub m: f64,
    pub inc: LapIncidents,
    pub contacts: u32,
    pub penalties: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counts {
    pub offs: u32,
    pub locks: u32,
    pub spins: u32,
    pub contacts: u32,
    pub penalties: u32,
}

impl Counts {
    pub fn points(&self) -> f64 {
        self.offs as f64 * PTS_OFF + self.locks as f64 * PTS_LOCK + self.spins as f64 * PTS_SPIN + self.contacts as f64 * PTS_CONTACT + self.penalties as f64 * PTS_PENALTY
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Window {
    pub km: f64,
    pub counts: Counts,
    pub per10: f64,
    pub grade: Option<&'static str>,
}

/// The window of the last `WINDOW_KM` km up to and including `items[..end]`.
pub fn window(items: &[SafetyItem]) -> Window {
    let mut m = 0.0;
    let mut c = Counts::default();
    for it in items.iter().rev() {
        if m >= WINDOW_KM * 1000.0 {
            break;
        }
        m += it.m;
        c.offs += it.inc.offs;
        c.locks += it.inc.locks;
        c.spins += it.inc.spins;
        c.contacts += it.contacts;
        c.penalties += it.penalties;
    }
    let km = m / 1000.0;
    let per10 = if km > 0.0 { c.points() / km * 10.0 } else { 0.0 };
    Window { km: round1(km), per10: (per10 * 100.0).round() / 100.0, grade: (km >= MIN_KM).then(|| grade(per10)), counts: c }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SafetyPoint {
    pub at: i64,
    pub per10: f64,
    pub grade: Option<&'static str>,
    pub session_key: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Safety {
    #[serde(flatten)]
    pub now: Window,
    /// Change in points per 10 km since the session before the latest.
    pub delta: Option<f64>,
    pub history: Vec<SafetyPoint>,
}

/// `items` oldest first; `ends`: (session key, end time) oldest first.
pub fn safety(items: &[SafetyItem], ends: &[(i64, i64)]) -> Safety {
    let history: Vec<SafetyPoint> = ends
        .iter()
        .map(|&(key, end)| {
            let n = items.partition_point(|i| i.at <= end);
            let w = window(&items[..n]);
            SafetyPoint { at: end, per10: w.per10, grade: w.grade, session_key: Some(key) }
        })
        .collect();
    let delta = (history.len() >= 2).then(|| ((history[history.len() - 1].per10 - history[history.len() - 2].per10) * 100.0).round() / 100.0);
    Safety { now: window(items), delta, history }
}

// ---------------------------------------------------------------- putting it together

#[derive(Clone, Debug, Serialize)]
pub struct Formula {
    pub start: f64,
    pub k: f64,
    pub provisional: usize,
    pub provisional_k: f64,
    pub min_race_laps: i32,
    pub ai_strength: f64,
    /// "save": read from EVO's race save; "default": assumed.
    pub ai_from: &'static str,
    pub ai_at_90: f64,
    pub ai_per_pct: f64,
    pub pace_max: f64,
    pub pace_per_pct: f64,
    pub pace_half_life: f64,
    pub window_km: f64,
    pub min_km: f64,
    pub pts: [f64; 5],
    pub grades: [f64; 3],
}

#[derive(Clone, Debug, Serialize)]
pub struct Ratings {
    pub race: RaceRating,
    pub pace: PaceRating,
    pub safety: Safety,
    pub formula: Formula,
}

/// Everything from the database, EVO's results folder and EVO's race save.
/// `levels`: mastery's combos for these laps (`mastery::live_combos`).
pub fn compute(conn: &Connection, evo_saved: Option<&Path>, levels: impl FnOnce(&[PlayerLap]) -> Vec<mastery::Combo>) -> rusqlite::Result<Ratings> {
    let (all, ex) = store::player_laps_with_excluded(conn)?;
    let groups = group_sessions(&all, SESSION_GAP_MS);
    let spans: Vec<Span> = groups
        .iter()
        .map(|s| {
            let (g, t, l, c) = s[0].combo();
            Span { key: s[0].id, game: g.into(), track: t.into(), layout: l.into(), car: c.into(), start: s[0].recorded_at - s[0].lap_ms as i64, end: s[s.len() - 1].recorded_at, excluded: is_excluded(s, &ex) }
        })
        .collect();

    // Race rating.
    let evo_strength = evo_saved.and_then(|d| std::fs::read(d.join(Mode::Race.file())).ok()).as_deref().and_then(save_strength);
    let (strength, from) = match evo_strength {
        Some(s) => (s, "save"),
        None => (AI_DEFAULT, "default"),
    };
    let evo = evo_saved.map(|d| read_evo_results(&d.join("Results"), strength, from)).unwrap_or_default();
    races::ensure(conn)?;
    let logged: Vec<RaceIn> = races::list(conn, i64::MAX)?
        .iter()
        .map(|r| if r.game == "evo" { logged_race(r, strength, from) } else { logged_race(r, AI_DEFAULT, "default") })
        .collect();
    let race_list = link(merge(evo, logged), &spans);
    let log = races::list(conn, i64::MAX)?;

    // Pace rating.
    let laps: Vec<PlayerLap> = all.iter().filter(|l| !ex.contains(&l.id)).cloned().collect();
    let refs: HashMap<(String, String, String, String), Reference> = levels(&laps)
        .into_iter()
        .filter_map(|c| Some(((c.game, c.track, c.layout, c.car), c.reference?)))
        .collect();
    let km: HashMap<(i64, String), f64> = distance::measured(conn)?.into_iter().filter(|l| !l.excluded).map(|l| ((l.recorded_at, l.car), l.m)).collect();
    let lap_m = |l: &PlayerLap| km.get(&(l.recorded_at, l.car.clone())).copied().unwrap_or(0.0);
    let mut counted: Vec<&Vec<&PlayerLap>> = groups.iter().filter(|s| !is_excluded(s, &ex)).collect();
    counted.reverse(); // oldest first
    let sessions: Vec<PaceSession> = counted
        .iter()
        .map(|s| {
            let (g, t, l, c) = s[0].combo();
            PaceSession {
                key: s[0].id,
                at: s[s.len() - 1].recorded_at,
                combo: (g.into(), t.into(), l.into(), c.into()),
                best_ms: s.iter().filter(|l| l.counts() && !ex.contains(&l.id)).map(|l| l.lap_ms).min(),
                m: s.iter().filter(|l| !ex.contains(&l.id)).map(|l| lap_m(l)).sum(),
            }
        })
        .collect();
    let pace = pace(&sessions, &refs);

    // Safety.
    let incidents = lap_incident_rows(conn)?;
    let mut items: Vec<SafetyItem> = laps
        .iter()
        .filter(|l| l.kind == "timed")
        .map(|l| SafetyItem { at: l.recorded_at, m: lap_m(l), inc: incidents.get(&l.id).copied().unwrap_or_default(), ..SafetyItem::default() })
        .collect();
    let kept = link(log.iter().map(|r| logged_race(r, AI_DEFAULT, "default")).collect(), &spans);
    for r in log.iter().filter(|r| kept.iter().any(|k| k.at == r.ended_at && k.started_at == r.started_at)) {
        if r.incidents > 0 || r.penalties.unwrap_or(0) > 0 {
            items.push(SafetyItem { at: r.ended_at, m: 0.0, contacts: r.incidents.max(0) as u32, penalties: r.penalties.unwrap_or(0).max(0) as u32, ..SafetyItem::default() });
        }
    }
    items.sort_by_key(|i| i.at);
    let ends: Vec<(i64, i64)> = sessions.iter().map(|s| (s.key, s.at)).collect();
    let safety = safety(&items, &ends);

    Ok(Ratings {
        race: rate(race_list),
        pace,
        safety,
        formula: Formula {
            start: START,
            k: K,
            provisional: PROVISIONAL,
            provisional_k: PROVISIONAL_K,
            min_race_laps: MIN_RACE_LAPS,
            ai_strength: strength,
            ai_from: from,
            ai_at_90: AI_AT_90,
            ai_per_pct: AI_PER_PCT,
            pace_max: PACE_MAX,
            pace_per_pct: PACE_PER_PCT,
            pace_half_life: PACE_HALF_LIFE,
            window_km: WINDOW_KM,
            min_km: MIN_KM,
            pts: [PTS_OFF, PTS_LOCK, PTS_SPIN, PTS_CONTACT, PTS_PENALTY],
            grades: GRADES,
        },
    })
}

/// Incidents per player lap, kept by id (each lap's samples are read once).
fn lap_incident_rows(conn: &Connection) -> rusqlite::Result<HashMap<i64, LapIncidents>> {
    static C: OnceLock<Mutex<HashMap<i64, LapIncidents>>> = OnceLock::new();
    let cache = C.get_or_init(Mutex::default);
    let ids: Vec<i64> = conn.prepare("SELECT id FROM laps WHERE source = 'player' AND excluded = 0")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let missing: Vec<i64> = {
        let c = cache.lock().unwrap();
        ids.iter().copied().filter(|id| !c.contains_key(id)).collect()
    };
    let mut st = conn.prepare("SELECT samples, events FROM laps WHERE id = ?1")?;
    for id in missing {
        let (blob, events): (Vec<u8>, Option<String>) = st.query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let events: Option<Vec<WheelEvent>> = events.and_then(|j| serde_json::from_str(&j).ok());
        let inc = lap_incidents(events.as_deref(), &recorder::decode_columns(&blob));
        cache.lock().unwrap().insert(id, inc);
    }
    let c = cache.lock().unwrap();
    Ok(ids.into_iter().filter_map(|id| Some((id, *c.get(&id)?))).collect())
}

/// What the answer depends on: laps, exclusions, races, references, results files, the race save.
fn fingerprint(conn: &Connection, evo_saved: Option<&Path>) -> String {
    let q = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, Option<i64>>(0).map(|v| v.unwrap_or(0))).unwrap_or(-1);
    let mut s = format!(
        "{}/{}/{}/{}/{}",
        q("SELECT count(*) FROM laps WHERE source = 'player'"),
        q("SELECT max(id) FROM laps"),
        q("SELECT sum(excluded) FROM laps"),
        q("SELECT count(*) FROM races"),
        q("SELECT max(ended_at) FROM races"),
    );
    // A target typed or an AI lap measured changes the references (references.rs).
    s.push_str(&format!("|{}/{}", q("SELECT count(*) FROM lap_references"), q("SELECT max(set_at) FROM lap_references")));
    if let Some(d) = evo_saved {
        let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis());
        let mut names: Vec<String> = std::fs::read_dir(d.join("Results")).into_iter().flatten().flatten().map(|e| format!("{}@{}", e.file_name().to_string_lossy(), mtime(&e.path()))).collect();
        names.sort();
        s.push_str(&names.join(","));
        s.push_str(&format!("|{}", mtime(&d.join(Mode::Race.file()))));
    }
    s
}

/// GET /api/ratings
async fn ratings_json(State(app): State<Shared>) -> Result<Json<Ratings>, StatusCode> {
    type Cache = Option<(String, Arc<Ratings>)>;
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let saved = crate::evomods::Paths::from_env().saved;
        let saved = saved.is_dir().then_some(saved);
        let fp = fingerprint(&conn, saved.as_deref());
        let c = C.get_or_init(Mutex::default);
        if let Some((k, v)) = c.lock().unwrap().as_ref() {
            if *k == fp {
                return Ok(Json((**v).clone()));
            }
        }
        let r = Arc::new(compute(&conn, saved.as_deref(), |laps| mastery::live_combos(&conn, &app.ac_root, laps)).map_err(|e| {
            eprintln!("laptrace-server: ratings: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?);
        *c.lock().unwrap() = Some((fp, r.clone()));
        Ok(Json((*r).clone()))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(Deserialize)]
struct ClassQ {
    car: String,
}

/// GET /api/ratings/class?car=NAME: the class a car's races are rated in (the launcher).
async fn class_json(Query(q): Query<ClassQ>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "class": class_of(&q.car) }))
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/ratings", get(ratings_json)).route("/api/ratings/class", get(class_json))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn race(at: i64, car: &str, pos: i32, field: i32, laps: i32, dnf: bool) -> RaceIn {
        let opp = field - 1;
        let wins = if dnf { 0 } else { field - pos };
        RaceIn { started_at: at - 600_000, at, game: "evo".into(), track: "Kyalami".into(), car: car.into(), source: "evo results", laps, position: pos, field, dnf, wins, losses: opp - wins, ai_strength: 90.0, ai_from: "default", ..RaceIn::default() }
    }

    #[test]
    fn ai_strength_maps_to_a_rating() {
        assert_eq!(ai_rating(80.0), 1200.0);
        assert_eq!(ai_rating(90.0), 1500.0);
        assert_eq!(ai_rating(100.0), 1800.0);
        assert_eq!(ai_rating(88.0), 1440.0);
    }

    #[test]
    fn an_even_race_at_your_level_stays_flat() {
        // 1500 against a 90 % field (1500): middle of 11 cars = 5 wins, 5 losses.
        assert!(race_delta(1500.0, 1500.0, 5, 5, K).abs() < 1e-9);
        assert!(race_delta(1500.0, 1500.0, 6, 4, K) > 0.0);
        assert!(race_delta(1500.0, 1500.0, 4, 6, K) < 0.0);
    }

    #[test]
    fn field_size_does_not_multiply_the_swing() {
        let one = race_delta(1500.0, 1500.0, 1, 0, K);
        let nineteen = race_delta(1500.0, 1500.0, 19, 0, K);
        assert!((one - nineteen).abs() < 1e-9, "a win over 19 cars moves the same as over 1");
        assert!((one - K / 2.0).abs() < 1e-9);
        // Half the field beaten, big or small: the same change.
        assert!((race_delta(1600.0, 1500.0, 2, 2, K) - race_delta(1600.0, 1500.0, 10, 10, K)).abs() < 1e-9);
        assert_eq!(race_delta(1500.0, 1500.0, 0, 0, K), 0.0);
    }

    #[test]
    fn a_dnf_loses_to_everyone_still_running() {
        let me = Line { position: 0, dnf: true };
        assert!(!beat(me, Line { position: 5, dnf: false }));
        assert!(beat(Line { position: 9, dnf: false }, Line { position: 0, dnf: true }));
        assert!(beat(Line { position: 2, dnf: true }, Line { position: 4, dnf: true }), "two DNFs: by position");
        // Race log: a race left early is a loss to the whole field.
        let r = races::Race { finish_position: Some(2), field_size: 10, laps: 3, finished: false, ..races::Race::default() };
        let x = logged_race(&r, 90.0, "default");
        assert_eq!((x.wins, x.losses, x.dnf), (0, 9, true));
        let r = races::Race { finished: true, ..r };
        assert_eq!((logged_race(&r, 90.0, "default").wins, logged_race(&r, 90.0, "default").losses), (8, 1));
    }

    #[test]
    fn short_races_do_not_count() {
        let rr = rate(vec![race(1, "Ferrari 296 GT3", 1, 10, 1, false), race(2, "Ferrari 296 GT3", 1, 10, 5, false)]);
        assert_eq!(rr.races, 1);
        assert_eq!(rr.list[1].skipped, Some("under 2 laps"));
        assert_eq!(rr.list[1].delta, 0.0);
        assert!(rr.list[0].skipped.is_none());
        assert_eq!(skip_reason(&race(3, "x", 0, 10, 5, false)), Some("position unknown"));
        assert_eq!(skip_reason(&race(3, "x", 1, 1, 5, false)), Some("no opponents"));
    }

    #[test]
    fn provisional_races_count_double_then_k_settles() {
        let list: Vec<RaceIn> = (0..7).map(|i| race(i, "Ferrari 296 GT3", 6, 11, 5, false)).collect();
        // Every race exactly mid-field against an equal field: no change at all.
        let rr = rate(list);
        assert_eq!(rr.rating, START);
        assert!(!rr.provisional);
        let first = rate(vec![race(1, "Ferrari 296 GT3", 1, 2, 5, false)]);
        assert_eq!(first.rating, START + K * PROVISIONAL_K / 2.0);
        assert!(first.provisional);
    }

    #[test]
    fn a_rating_per_class_and_overall() {
        let rr = rate(vec![race(1, "Ferrari 296 GT3", 1, 10, 5, false), race(2, "Mazda MX-5 ND Cup", 10, 10, 5, false)]);
        assert_eq!(rr.classes.iter().map(|c| (c.class, c.races)).collect::<Vec<_>>(), [("Cup", 1), ("GT3", 1)]);
        assert!(rr.classes[1].rating > START && rr.classes[0].rating < START);
        assert_eq!(rr.history.len(), 2);
        assert_eq!(rr.list[0].class, "Cup");
    }

    #[test]
    fn classes_from_car_names() {
        assert_eq!(class_of("Ferrari 296 GT3"), "GT3");
        assert_eq!(class_of("ks_ferrari_488_gt3"), "GT3");
        assert_eq!(class_of("Porsche 718 Cayman GT4 RS"), "GT4");
        assert_eq!(class_of("Mazda MX-5 ND Cup"), "Cup");
        assert_eq!(class_of("Ferrari 488 Challenge Evo"), "Cup");
        assert_eq!(class_of("tatuusfa1"), "Formula");
        assert_eq!(class_of("ks_mazda_mx5_nd"), "Road");
        assert_eq!(class_of("Alfa Romeo Giulia GTAm"), "Road");
    }

    const RESULTS: &str = r#"{"session":"Race","track":"Kyalami","layout":"GP Race","drivers":[
        {"position":0,"driver_name":"•Diego","car_name":"Ferrari 296 GT3","laps":5,"total_time":"09:36.590"},
        {"position":1,"driver_name":"•Alessandro","car_name":"Ferrari 296 GT3","laps":5,"total_time":"09:47.250"},
        {"position":2,"driver_name":"charlie","car_name":"BMW M4 GT3 Evo","laps":5,"total_time":"09:53.441"},
        {"position":3,"driver_name":"•Nathan","car_name":"Ferrari 488 Challenge Evo","laps":5,"total_time":"11:01.611"},
        {"position":4,"driver_name":"•Niklas","car_name":"Audi R8 LMS GT3 Evo II","laps":3,"total_time":""}]}"#;

    #[test]
    fn evo_results_score_against_every_driver() {
        let r = evo_race(RESULTS, 1_000_000_000, 88.0, "save").unwrap();
        assert_eq!((r.position, r.field, r.wins, r.losses, r.dnf, r.laps), (3, 5, 2, 2, false, 5));
        assert_eq!(r.started_at, 1_000_000_000 - 576_590);
        assert_eq!(r.car, "BMW M4 GT3 Evo");
        let dnf = RESULTS.replace(r#""laps":5,"total_time":"09:53.441""#, r#""laps":2,"total_time":"""#);
        let d = evo_race(&dnf, 0, 88.0, "save").unwrap();
        assert!(d.dnf);
        assert_eq!((d.wins, d.losses), (1, 3), "beats only the car out before it (by position)");
        assert!(evo_race(&RESULTS.replace("\"Race\"", "\"Practice\""), 0, 88.0, "save").is_none());
        assert_eq!(parse_time("1:02:03.5"), Some(3_723_500));
        assert_eq!(parse_time(""), None);
    }

    #[test]
    fn ai_strength_from_the_race_save() {
        let mut session = Vec::new();
        session.extend([0xF0, 0x01, 88]); // field 30, varint 88
        let mut save = vec![0x10, 3, 0x1A, session.len() as u8];
        save.extend(&session);
        assert_eq!(save_strength(&save), Some(88.0), "no max: the min alone");
        assert_eq!(save_strength(&[0x10, 3]), None);
        session.extend([0xF8, 0x01, 93]); // field 31 (max), varint 93
        let mut save = vec![0x10, 3, 0x1A, session.len() as u8];
        save.extend(&session);
        assert_eq!(save_strength(&save), Some(90.5), "midpoint of 88-93");
    }

    #[test]
    fn a_race_log_row_inside_an_evo_result_is_the_same_race() {
        let evo = vec![race(1_000_000, "BMW M4 GT3 Evo", 5, 10, 5, false)];
        let a = RaceIn { started_at: 500_000, at: 700_000, source: "race log", ..race(700_000, "BMW", 4, 10, 2, true) };
        let b = RaceIn { started_at: 5_000_000, at: 5_600_000, source: "race log", ..race(5_600_000, "BMW", 4, 10, 5, false) };
        let ac = RaceIn { game: "ac".into(), ..a.clone() };
        let m = merge(evo, vec![a, b, ac]);
        assert_eq!(m.iter().map(|r| (r.game.as_str(), r.source, r.at)).collect::<Vec<_>>(), [("evo", "race log", 5_600_000), ("ac", "race log", 700_000), ("evo", "evo results", 1_000_000)]);
    }

    #[test]
    fn races_in_excluded_sessions_are_dropped() {
        let span = |key, start, end, excluded| Span { key, game: "evo".into(), track: "Kyalami".into(), layout: "GP".into(), car: "BMW M4 GT3 Evo".into(), start, end, excluded };
        let l = link(vec![race(1_000_000, "BMW M4 GT3 Evo", 1, 10, 5, false), race(9_000_000, "BMW M4 GT3 Evo", 1, 10, 5, false)], &[span(7, 400_000, 1_000_000, false), span(8, 8_500_000, 9_000_000, true)]);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].session_key, l[0].layout.as_str()), (Some(7), "GP"));
    }

    #[test]
    fn pace_maps_the_simulated_lap_to_0_3000() {
        assert_eq!(pace_of(100.0), Some(3000.0));
        assert_eq!(pace_of(98.0), Some(3000.0));
        assert_eq!(pace_of(102.0), Some(2500.0));
        assert_eq!(pace_of(104.0), Some(2000.0));
        assert_eq!(pace_of(107.0), Some(1250.0));
        assert_eq!(pace_of(112.0), None);
        assert_eq!(pace_of(130.0), None);
    }

    /// A reference with the old scale's levels: Alien 102 %, Pro 104 %, Club 107 % of `base`.
    fn scale(base: i32) -> Reference {
        let at = |pct: f64| (base as f64 * pct / 100.0).round() as i32;
        Reference { alien_ms: at(102.0), pro_ms: at(104.0), club_ms: at(107.0), ..Reference::sim(base) }
    }

    #[test]
    fn pace_follows_the_reference_levels() {
        use crate::references::Kind;
        // Kunos: gold 1:26.000 is 2500 (Alien pace), silver 2000, bronze 1250.
        let k = Reference { kind: Kind::Kunos, base_ms: 86_000, club_ms: 90_000, pro_ms: 87_000, alien_ms: 86_000, label: "Kunos gold".into(), detail: None, needs_consistency: false, min_laps: 1 };
        assert_eq!(pace_of(k.pace_pct(86_000)), Some(2500.0));
        assert_eq!(pace_of(k.pace_pct(87_000)), Some(2000.0));
        assert_eq!(pace_of(k.pace_pct(90_000)), Some(1250.0));
        // AI at 100 %: its own lap is 2500, 101.5 % is 2000.
        let ai = Reference::fixed(Kind::Ai, 100_000, None);
        assert_eq!(pace_of(ai.pace_pct(100_000)), Some(2500.0));
        assert_eq!(pace_of(ai.pace_pct(101_500)), Some(2000.0));
        // The simulated lap: Alien pace only at or under it (102 % used to be enough).
        let sim = Reference::sim(100_000);
        assert_eq!(pace_of(sim.pace_pct(100_000)), Some(2500.0));
        assert!(pace_of(sim.pace_pct(101_700)).unwrap() < 2000.0);
    }

    fn ps(key: i64, combo: &str, best: Option<i32>, km: f64) -> PaceSession {
        PaceSession { key, at: key * 1000, combo: ("evo".into(), "Kyalami".into(), "GP".into(), combo.into()), best_ms: best, m: km * 1000.0 }
    }

    #[test]
    fn pace_weighs_recent_sessions_and_km() {
        let sim: HashMap<_, _> = [(("evo".to_string(), "Kyalami".to_string(), "GP".to_string(), "a".to_string()), scale(100_000)), (("evo".into(), "Kyalami".into(), "GP".into(), "b".into()), scale(100_000))].into();
        // a: 104 % then 102 %: newer weighs more, so above the plain mean of 2250.
        let p = pace(&[ps(1, "a", Some(104_000), 10.0), ps(2, "a", Some(102_000), 10.0)], &sim);
        let r = p.rating.unwrap();
        assert!(r > 2250.0 && r < 2500.0, "{r}");
        assert_eq!(p.history.len(), 2);
        assert_eq!(p.history[0].value, 2000.0);
        // A slow session pulls it down.
        let down = pace(&[ps(1, "a", Some(102_000), 10.0), ps(2, "a", Some(106_000), 10.0)], &sim);
        assert!(down.delta.unwrap() < 0.0);
        // Overall by km: 30 km at 2500 and 10 km at 1500 = 2250.
        let mix = pace(&[ps(1, "a", Some(102_000), 30.0), ps(2, "b", Some(106_000), 10.0)], &sim);
        assert_eq!(mix.rating, Some(2250.0));
        assert_eq!(mix.combos[0].car, "a");
        // No simulated lap, or no valid lap: no rating from it (km still counted).
        let none = pace(&[ps(1, "c", Some(100_000), 10.0), ps(2, "a", None, 5.0)], &sim);
        assert_eq!(none.rating, None);
    }

    #[test]
    fn a_session_off_the_scale_is_skipped_not_plotted_as_zero() {
        let sim: HashMap<_, _> = [(("evo".to_string(), "Kyalami".to_string(), "GP".to_string(), "a".to_string()), scale(56_890))].into();
        // Lime Rock's first session: one valid lap of 65.716 = 115.5 %.
        let p = pace(&[ps(1, "a", Some(65_716), 5.0), ps(2, "a", Some(58_297), 10.0)], &sim);
        assert_eq!(p.history.iter().map(|h| h.session_key).collect::<Vec<_>>(), [Some(2)]);
        assert_eq!((p.rating, p.delta), (Some(2382.0), Some(0.0)));
        assert_eq!((p.combos[0].rating, p.combos[0].sessions, p.combos[0].km), (2382.0, 1, 15.0));
        // Later on: no point, and the rating stays.
        let late = pace(&[ps(1, "a", Some(58_297), 10.0), ps(2, "a", Some(65_716), 5.0)], &sim);
        assert_eq!((late.history.len(), late.rating), (1, Some(2382.0)));
        // Nothing but off-scale sessions: no rating at all.
        let only = pace(&[ps(1, "a", Some(65_716), 5.0)], &sim);
        assert!(only.history.is_empty() && only.rating.is_none() && only.combos.is_empty());
    }

    #[test]
    fn race_history_has_no_point_for_a_race_that_did_not_count() {
        let r = rate(vec![race(1, "Ferrari 296 GT3", 1, 10, 1, false), race(2, "Ferrari 296 GT3", 1, 10, 5, false)]);
        assert_eq!(r.history.len(), 1);
        assert!(r.history[0].value > START);
        assert_eq!(r.classes[0].history.len(), 1);
    }

    #[test]
    fn safety_grades_points_per_10_km() {
        assert_eq!(grade(0.0), "A");
        assert_eq!(grade(1.99), "A");
        assert_eq!(grade(2.0), "B");
        assert_eq!(grade(4.0), "C");
        assert_eq!(grade(8.0), "D");
        let lap = |at, offs, locks, spins| SafetyItem { at, m: 5000.0, inc: LapIncidents { offs, locks, spins }, ..SafetyItem::default() };
        // 10 laps of 5 km = 50 km, 2 offs + 2 lock-ups + 1 spin = 2 + 1 + 2 = 5 points → 1.0 per 10 km.
        let items: Vec<SafetyItem> = (0..10).map(|i| lap(i, u32::from(i < 2), u32::from(i >= 8), u32::from(i == 5))).collect();
        let w = window(&items);
        assert_eq!((w.km, w.per10, w.grade), (50.0, 1.0, Some("A")));
        assert_eq!(w.counts, Counts { offs: 2, locks: 2, spins: 1, contacts: 0, penalties: 0 });
        // A contact (4) in a race: 9 points over 50 km = 1.8.
        let mut more = items.clone();
        more.push(SafetyItem { at: 20, contacts: 1, ..SafetyItem::default() });
        assert_eq!(window(&more).per10, 1.8);
        // Too little driving: no grade yet.
        assert_eq!(window(&items[..3]).grade, None);
    }

    #[test]
    fn safety_looks_at_the_last_200_km_only() {
        let mut items: Vec<SafetyItem> = (0..10).map(|i| SafetyItem { at: i, m: 10_000.0, inc: LapIncidents { offs: 5, ..LapIncidents::default() }, ..SafetyItem::default() }).collect();
        items.extend((10..30).map(|i| SafetyItem { at: i, m: 10_000.0, ..SafetyItem::default() }));
        let s = safety(&items, &[(1, 9), (2, 29)]);
        assert_eq!(s.now.km, 200.0);
        assert_eq!(s.now.per10, 0.0, "the early dirty laps fell out of the window");
        assert_eq!(s.history[0].per10, 5.0);
        assert_eq!(s.delta, Some(-5.0));
    }

    #[test]
    fn lock_ups_of_several_wheels_at_one_spot_are_one() {
        let ev = |pos, wheel, kind| WheelEvent { pos, wheel, kind, speed_kmh: 100.0, duration_ms: 200, x: 0.0, z: 0.0 };
        assert_eq!(lock_incidents(&[ev(0.5, 0, Kind::Lock), ev(0.501, 1, Kind::Lock), ev(0.8, 0, Kind::Lock), ev(0.3, 2, Kind::Spin)]), 2);
    }

    #[test]
    fn a_spin_is_a_big_speed_loss_without_the_brake() {
        let t: Vec<f32> = (0..60).map(|i| i as f32 * 100.0).collect();
        // 150 km/h, then down to 60 within a second, brake off.
        let mut v = vec![150.0f32; 60];
        for (i, s) in v.iter_mut().enumerate().skip(20).take(10) {
            *s = 150.0 - (i as f32 - 19.0) * 10.0;
        }
        for s in v.iter_mut().skip(30) {
            *s = 50.0;
        }
        let off = vec![0.0f32; 60];
        assert_eq!(spins(&t, &v, &off), 1);
        // The same under braking is a braking zone.
        assert_eq!(spins(&t, &v, &[1.0f32; 60]), 0);
        // Lifting at 250 km/h: drag takes 50 km/h off in 2 s, not a spin.
        let lift: Vec<f32> = (0..60).map(|i| 250.0 - i as f32 * 2.5).collect();
        assert_eq!(spins(&t, &lift, &off), 0);
    }

    /// Prints the ratings for a database copy and EVO folder (not run by default):
    /// LAPTRACE_RATINGS_DB=/tmp/x.db LAPTRACE_EVO_SAVED=... cargo test -p laptrace-server ratings::tests::real -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real() {
        let db = std::env::var("LAPTRACE_RATINGS_DB").expect("LAPTRACE_RATINGS_DB");
        let conn = store::open(Path::new(&db)).unwrap();
        let saved = crate::evomods::Paths::from_env().saved;
        let root = std::env::var("LAPTRACE_AC_ROOT").unwrap_or_default();
        let r = compute(&conn, Some(&saved), |laps| mastery::live_combos(&conn, Path::new(&root), laps)).unwrap();
        println!("{}", serde_json::to_string_pretty(&r).unwrap());
    }
}
