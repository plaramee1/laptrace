//! What a mastery level (mastery.rs) and the pace rating (ratings.rs) are
//! measured against, per car/track. The first that exists is used:
//!
//! 1. **Kunos special events** (AC): `content/specialevents/*/event.ini` in
//!    the AC folder. A Hotlap event (`[SESSION_0] TYPE=4`) with `TYPE=TIME`
//!    conditions gives bronze, silver and gold lap times (ms) for its
//!    `TRACK`/`CONFIG_TRACK` and the player's `MODEL` (`[RACE]`, else
//!    `[CAR_0]`). Club = bronze, Pro = silver, Alien = gold. Read from the
//!    game folder (read-only) and kept until the folder changes; the times are
//!    never copied into the repo. Two events for one car/track: the faster gold.
//! 2. **AC's AI at 100 %**: one AI lap, measured on request (`start_measure`:
//!    a `MEASURE_LAPS`-lap race against one AI car of the same model at 100 %
//!    strength, through the launcher, aclaunch.rs, which puts AI cars on the
//!    grid in races only; the player starts behind and does not drive, and a
//!    race under 2 laps of his does not count for the race rating, ratings.rs).
//!    While a measurement is open, every valid
//!    timed AI lap of that car/track (`on_other_lap`, from main.rs's writer)
//!    lowers the stored time. Club ≤ 104 %, Pro ≤ 101.5 %, Alien ≤ 100 %.
//! 3. **Your target**: a time typed in (a friend's lap, a hotlap video).
//!    Same thresholds as the AI.
//! 4. **Self**: the simulated lap (simlap.rs), learned from your own laps, so
//!    only after `SIM_MIN_LAPS` valid laps. Club ≤ 104 %, Pro ≤ 101 % with
//!    consistency (at least half of the latest 20 valid laps within 1 % of the
//!    PB, `consistent`), Alien ≤ 100 %: beat your own simulated limit.
//!
//! EVO: its package has medal fields (`golden_time`, `silver_time`,
//! `bronze_time` in `system\gamemodes\simexpo.backendresponsespecialevents.json`)
//! but they are all 0 there: the times come from Kunos' servers. Academy
//! events are cone/A-to-B exercises, not laps. So EVO is on 3 and 4.

use crate::aclaunch::{self, Ini, Mode, Pick};
use crate::store::{self, Context};
use crate::Shared;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// Valid laps before the self-learned simulated lap gives a level.
pub const SIM_MIN_LAPS: usize = 15;
/// Valid laps before a level against a fixed time (Kunos, AI, target).
pub const REF_MIN_LAPS: usize = 1;
/// Laps of the AI reference race (the first is a standing start).
pub const MEASURE_LAPS: u32 = 4;
/// A measurement the AI never finished is dropped after this long.
pub const MEASURE_TTL_MS: i64 = 3 * 3_600_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Kunos,
    Ai,
    Target,
    Sim,
}

/// The times a PB is held against: at or under `alien_ms` is Alien, and so on.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reference {
    pub kind: Kind,
    /// The reference lap itself: Kunos gold, the AI's lap, the target, the simulated lap.
    pub base_ms: i32,
    pub club_ms: i32,
    pub pro_ms: i32,
    pub alien_ms: i32,
    /// "Kunos gold", "AI 100 %", "Your target", "Self (simulated lap)".
    pub label: String,
    /// The Kunos event's name, the target's note.
    pub detail: Option<String>,
    /// Pro and Alien also need `consistent` (self only).
    pub needs_consistency: bool,
    /// Valid laps before this reference gives a level.
    pub min_laps: usize,
}

/// `pct` per mille of `ms`, rounded down: the slowest lap still in.
fn per_mille(ms: i32, pm: i64) -> i32 {
    (ms as i64 * pm / 1000) as i32
}

impl Reference {
    pub fn kunos(e: &KunosEvent) -> Reference {
        Reference {
            kind: Kind::Kunos,
            base_ms: e.gold_ms,
            club_ms: e.bronze_ms,
            pro_ms: e.silver_ms,
            alien_ms: e.gold_ms,
            label: "Kunos gold".into(),
            detail: Some(e.name.clone()),
            needs_consistency: false,
            min_laps: REF_MIN_LAPS,
        }
    }

    /// AI at 100 % or your target: Club 104 %, Pro 101.5 %, Alien 100 %.
    pub fn fixed(kind: Kind, ms: i32, detail: Option<String>) -> Reference {
        Reference {
            kind,
            base_ms: ms,
            club_ms: per_mille(ms, 1040),
            pro_ms: per_mille(ms, 1015),
            alien_ms: ms,
            label: if kind == Kind::Ai { "AI 100 %".into() } else { "Your target".into() },
            detail,
            needs_consistency: false,
            min_laps: REF_MIN_LAPS,
        }
    }

    /// The simulated lap: Club 104 %, Pro 101 % (and consistent), Alien 100 %.
    pub fn sim(ms: i32) -> Reference {
        Reference {
            kind: Kind::Sim,
            base_ms: ms,
            club_ms: per_mille(ms, 1040),
            pro_ms: per_mille(ms, 1010),
            alien_ms: ms,
            label: "Self (simulated lap)".into(),
            detail: None,
            needs_consistency: true,
            min_laps: SIM_MIN_LAPS,
        }
    }

    /// The level the time alone reaches (before any consistency cap).
    pub fn pace_level(&self, ms: i32) -> crate::mastery::Level {
        use crate::mastery::Level;
        if ms <= self.alien_ms {
            Level::Alien
        } else if ms <= self.pro_ms {
            Level::Pro
        } else if ms <= self.club_ms {
            Level::Club
        } else {
            Level::Rookie
        }
    }

    /// The slowest lap in a level (Rookie: none).
    pub fn target(&self, l: crate::mastery::Level) -> Option<i32> {
        use crate::mastery::Level;
        match l {
            Level::Rookie => None,
            Level::Club => Some(self.club_ms),
            Level::Pro => Some(self.pro_ms),
            Level::Alien => Some(self.alien_ms),
        }
    }

    /// What a level's time is, said short: "Kunos silver", "AI 100 %".
    pub fn against(&self, l: crate::mastery::Level) -> String {
        use crate::mastery::Level;
        match (self.kind, l) {
            (Kind::Kunos, Level::Club) => "Kunos bronze".into(),
            (Kind::Kunos, Level::Pro) => "Kunos silver".into(),
            (Kind::Kunos, _) => "Kunos gold".into(),
            _ => self.label.clone(),
        }
    }

    /// The old pace scale's percentage for a lap: the reference's Alien time
    /// is 102 %, Pro 104 %, Club 107 % (ratings.rs maps those to 2500, 2000
    /// and 1250), straight lines between; beyond them one point per percent
    /// of the reference lap.
    pub fn pace_pct(&self, ms: i32) -> f64 {
        let (t, a, p, c, b) = (ms as f64, self.alien_ms as f64, self.pro_ms as f64, self.club_ms as f64, self.base_ms.max(1) as f64);
        let between = |t: f64, from: f64, to: f64, pf: f64, pt: f64| if to > from { pf + (t - from) / (to - from) * (pt - pf) } else { pf };
        if t <= a {
            102.0 - (a - t) / b * 100.0
        } else if t <= p {
            between(t, a, p, 102.0, 104.0)
        } else if t <= c {
            between(t, p, c, 104.0, 107.0)
        } else {
            107.0 + (t - c) / b * 100.0
        }
    }
}

/// Of the latest valid laps (`within` of `of` within 1 % of the PB), enough
/// for Pro or Alien against the self-learned lap: at least half.
pub fn consistent(within: usize, of: usize) -> bool {
    of > 0 && within * 2 >= of
}

// ------------------------------------------------------------------ Kunos special events

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KunosEvent {
    pub id: String,
    pub name: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub bronze_ms: i32,
    pub silver_ms: i32,
    pub gold_ms: i32,
}

/// A special event's lap times, or None (not a Hotlap with three TIME conditions).
pub fn parse_event(id: &str, text: &str) -> Option<KunosEvent> {
    let ini = Ini::parse(text);
    if ini.get("SESSION_0", "TYPE") != Some("4") {
        return None;
    }
    let model = |s: &str| ini.get(s, "MODEL").filter(|m| !m.is_empty() && *m != "-").map(str::to_string);
    let car = model("RACE").or_else(|| model("CAR_0"))?;
    let mut times: Vec<i32> = Vec::new();
    for i in 0..3 {
        let s = format!("CONDITION_{i}");
        if ini.get(&s, "TYPE") != Some("TIME") {
            return None;
        }
        times.push(ini.get(&s, "OBJECTIVE")?.parse().ok().filter(|&t: &i32| t > 0)?);
    }
    times.sort();
    Some(KunosEvent {
        id: id.into(),
        name: ini.get("EVENT", "NAME").unwrap_or(id).to_string(),
        track: ini.get("RACE", "TRACK")?.to_string(),
        layout: ini.get("RACE", "CONFIG_TRACK").unwrap_or("").to_string(),
        car,
        gold_ms: times[0],
        silver_ms: times[1],
        bronze_ms: times[2],
    })
}

/// Every Hotlap special event under `<ac_root>/content/specialevents`.
pub fn read_events(ac_root: &Path) -> Vec<KunosEvent> {
    let dir = ac_root.join("content/specialevents");
    let mut out: Vec<KunosEvent> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().to_string();
            let b = std::fs::read(e.path().join("event.ini")).ok()?;
            parse_event(&id, &String::from_utf8_lossy(&b))
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The events, read again when the folder changes (or after an hour).
pub fn kunos_events(ac_root: &Path) -> Vec<KunosEvent> {
    type Cache = Option<(PathBuf, Option<SystemTime>, SystemTime, Vec<KunosEvent>)>;
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    let c = C.get_or_init(Mutex::default);
    let m = mtime(&ac_root.join("content/specialevents"));
    let now = SystemTime::now();
    if let Some((root, at, read, v)) = c.lock().unwrap().as_ref() {
        if root == ac_root && *at == m && now.duration_since(*read).unwrap_or_default() < Duration::from_secs(3600) {
            return v.clone();
        }
    }
    let v = read_events(ac_root);
    *c.lock().unwrap() = Some((ac_root.to_path_buf(), m, now, v.clone()));
    v
}

/// The Kunos event for an AC car/track: the hardest gold when there are several.
pub fn kunos_for<'a>(events: &'a [KunosEvent], track: &str, layout: &str, car: &str) -> Option<&'a KunosEvent> {
    events.iter().filter(|e| e.track == track && e.layout == layout && e.car == car).min_by_key(|e| (e.gold_ms, e.id.clone()))
}

// ------------------------------------------------------------------ stored: AI and target

pub fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS lap_references (
            game TEXT NOT NULL, track TEXT NOT NULL, layout TEXT NOT NULL, car TEXT NOT NULL,
            kind TEXT NOT NULL, lap_ms INTEGER NOT NULL, note TEXT, set_at INTEGER NOT NULL,
            PRIMARY KEY (game, track, layout, car, kind));
         CREATE TABLE IF NOT EXISTS ai_measures (
            game TEXT NOT NULL, track TEXT NOT NULL, layout TEXT NOT NULL, car TEXT NOT NULL,
            started_at INTEGER NOT NULL, best_ms INTEGER, laps INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (game, track, layout, car));",
    )
}

pub type Key = (String, String, String, String);

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Stored {
    pub lap_ms: i32,
    pub note: Option<String>,
    pub set_at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct StoredRefs {
    pub ai: Option<Stored>,
    pub target: Option<Stored>,
}

pub fn stored(conn: &Connection) -> rusqlite::Result<HashMap<Key, StoredRefs>> {
    ensure(conn)?;
    let mut st = conn.prepare("SELECT game, track, layout, car, kind, lap_ms, note, set_at FROM lap_references")?;
    let rows = st.query_map([], |r| Ok(((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?), r.get::<_, String>(4)?, Stored { lap_ms: r.get(5)?, note: r.get(6)?, set_at: r.get(7)? })))?;
    let mut out: HashMap<Key, StoredRefs> = HashMap::new();
    for row in rows {
        let (k, kind, s) = row?;
        let e = out.entry(k).or_default();
        match kind.as_str() {
            "ai" => e.ai = Some(s),
            "target" => e.target = Some(s),
            _ => {}
        }
    }
    Ok(out)
}

fn set(conn: &Connection, k: &Key, kind: &str, ms: i32, note: Option<&str>, at: i64) -> rusqlite::Result<()> {
    ensure(conn)?;
    conn.execute(
        "INSERT INTO lap_references (game, track, layout, car, kind, lap_ms, note, set_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(game, track, layout, car, kind) DO UPDATE SET lap_ms = excluded.lap_ms, note = excluded.note, set_at = excluded.set_at",
        params![k.0, k.1, k.2, k.3, kind, ms, note, at],
    )?;
    Ok(())
}

pub fn set_target(conn: &Connection, k: &Key, ms: i32, note: Option<&str>, at: i64) -> rusqlite::Result<()> {
    set(conn, k, "target", ms, note, at)
}

pub fn clear(conn: &Connection, k: &Key, kind: &str) -> rusqlite::Result<()> {
    ensure(conn)?;
    conn.execute("DELETE FROM lap_references WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4 AND kind = ?5", params![k.0, k.1, k.2, k.3, kind])?;
    if kind == "ai" {
        conn.execute("DELETE FROM ai_measures WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4", params![k.0, k.1, k.2, k.3])?;
    }
    Ok(())
}

/// An open measurement: (started_at, best lap so far, laps).
pub fn measuring(conn: &Connection, k: &Key, now: i64) -> rusqlite::Result<Option<(i64, Option<i32>, i32)>> {
    ensure(conn)?;
    conn.query_row(
        "SELECT started_at, best_ms, laps FROM ai_measures WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4 AND started_at > ?5",
        params![k.0, k.1, k.2, k.3, now - MEASURE_TTL_MS],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()
}

/// What the AI reference run writes into race.ini: a short race against one
/// AI car of the same model at 100 % strength, no aggression, the player
/// starting behind it.
pub fn measure_pick(k: &Key) -> Pick {
    Pick {
        mode: Some(Mode::Race),
        car: Some(k.3.clone()),
        track: Some(format!("{}|{}", k.1, k.2)),
        laps: Some(MEASURE_LAPS),
        ai: Some(1),
        ai_level: Some(100),
        aggression: Some(0),
        start: Some(2),
        ..Pick::default()
    }
}

/// Start measuring the AI reference: `launch` writes race.ini and starts AC
/// (the launcher; a fake in tests). The measurement opens only when it did.
pub fn start_measure(conn: &Connection, k: &Key, now: i64, launch: impl FnOnce(&Pick) -> Result<(), String>) -> Result<(), String> {
    if k.0 != "ac" {
        return Err("The AI reference is measured in Assetto Corsa only.".into());
    }
    launch(&measure_pick(k))?;
    ensure(conn).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO ai_measures (game, track, layout, car, started_at, best_ms, laps) VALUES (?1, ?2, ?3, ?4, ?5, NULL, 0)
         ON CONFLICT(game, track, layout, car) DO UPDATE SET started_at = excluded.started_at, best_ms = NULL, laps = 0",
        params![k.0, k.1, k.2, k.3, now],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Another car's lap (main.rs's writer): while its car/track is being
/// measured, a valid timed AI lap becomes the AI reference when it is faster.
pub fn on_other_lap(conn: &Connection, ctx: &Context, remote: bool, valid_timed: bool, lap_ms: i32, now: i64) {
    if remote || !valid_timed || lap_ms <= 0 {
        return;
    }
    let k: Key = (ctx.game.clone(), ctx.track.clone(), ctx.layout.clone(), ctx.car.clone());
    let Ok(Some((started, best, laps))) = measuring(conn, &k, now) else { return };
    if best.is_some_and(|b| b <= lap_ms) {
        let _ = conn.execute("UPDATE ai_measures SET laps = ?5 WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4", params![k.0, k.1, k.2, k.3, laps + 1]);
        return;
    }
    let _ = conn.execute(
        "UPDATE ai_measures SET best_ms = ?5, laps = ?6 WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4",
        params![k.0, k.1, k.2, k.3, lap_ms, laps + 1],
    );
    let note = format!("measured {}", started);
    if let Err(e) = set(conn, &k, "ai", lap_ms, Some(&note), now) {
        eprintln!("laptrace-server: AI reference: {e}");
    } else {
        eprintln!("laptrace-server: AI reference for {} {} {}: {lap_ms} ms", k.1, k.2, k.3);
    }
}

// ------------------------------------------------------------------ choosing

/// Everything known for the references, loaded once per request.
#[derive(Clone, Debug, Default)]
pub struct Refs {
    pub kunos: Vec<KunosEvent>,
    pub stored: HashMap<Key, StoredRefs>,
}

impl Refs {
    pub fn load(conn: &Connection, ac_root: &Path) -> Refs {
        Refs { kunos: kunos_events(ac_root), stored: stored(conn).unwrap_or_default() }
    }

    /// The fixed reference for a car/track (Kunos, AI, target), or None (self).
    pub fn fixed(&self, game: &str, track: &str, layout: &str, car: &str) -> Option<Reference> {
        if game == "ac" {
            if let Some(e) = kunos_for(&self.kunos, track, layout, car) {
                return Some(Reference::kunos(e));
            }
        }
        let s = self.stored.get(&(game.to_string(), track.to_string(), layout.to_string(), car.to_string()))?;
        if let Some(a) = &s.ai {
            return Some(Reference::fixed(Kind::Ai, a.lap_ms, None));
        }
        s.target.as_ref().map(|t| Reference::fixed(Kind::Target, t.lap_ms, t.note.clone()))
    }
}

// ------------------------------------------------------------------ HTTP

#[derive(Deserialize)]
pub struct ComboQ {
    pub game: String,
    pub track: String,
    #[serde(default)]
    pub layout: String,
    pub car: String,
}

impl ComboQ {
    fn key(&self) -> Key {
        (self.game.clone(), self.track.clone(), self.layout.clone(), self.car.clone())
    }
}

#[derive(Serialize)]
pub struct ComboRefs {
    pub kunos: Option<KunosEvent>,
    pub ai: Option<Stored>,
    pub target: Option<Stored>,
    /// An AI measurement still open: when it started, and its best lap so far.
    pub measuring: Option<(i64, Option<i32>, i32)>,
    /// The fixed reference used (None: self, the simulated lap).
    pub used: Option<Reference>,
    /// The AI reference can be measured here (AC).
    pub can_measure: bool,
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

type Err = (StatusCode, String);

fn e500(e: impl std::fmt::Display) -> Err {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

pub fn combo_refs(conn: &Connection, ac_root: &Path, k: &Key, now: i64) -> rusqlite::Result<ComboRefs> {
    let refs = Refs::load(conn, ac_root);
    let s = refs.stored.get(k).cloned().unwrap_or_default();
    Ok(ComboRefs {
        kunos: if k.0 == "ac" { kunos_for(&refs.kunos, &k.1, &k.2, &k.3).cloned() } else { None },
        ai: s.ai,
        target: s.target,
        measuring: measuring(conn, k, now)?,
        used: refs.fixed(&k.0, &k.1, &k.2, &k.3),
        can_measure: k.0 == "ac",
    })
}

/// GET /api/references?game&track&layout&car
async fn get_http(State(app): State<Shared>, Query(q): Query<ComboQ>) -> Result<Json<ComboRefs>, Err> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(e500)?;
        combo_refs(&conn, &app.ac_root, &q.key(), now_ms()).map(Json).map_err(e500)
    })
    .await
    .map_err(e500)?
}

#[derive(Deserialize)]
struct TargetIn {
    game: String,
    track: String,
    #[serde(default)]
    layout: String,
    car: String,
    lap_ms: i32,
    note: Option<String>,
}

/// PUT /api/references/target {game, track, layout, car, lap_ms, note}
async fn target_http(State(app): State<Shared>, Json(t): Json<TargetIn>) -> Result<Json<ComboRefs>, Err> {
    if !(10_000..=3_600_000).contains(&t.lap_ms) {
        return Err((StatusCode::BAD_REQUEST, "A target lap is between 0:10 and 60:00.".into()));
    }
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(e500)?;
        let k: Key = (t.game, t.track, t.layout, t.car);
        let note = t.note.as_deref().map(str::trim).filter(|n| !n.is_empty());
        set_target(&conn, &k, t.lap_ms, note, now_ms()).map_err(e500)?;
        combo_refs(&conn, &app.ac_root, &k, now_ms()).map(Json).map_err(e500)
    })
    .await
    .map_err(e500)?
}

/// DELETE /api/references/{ai|target}?game&track&layout&car
async fn delete_http(State(app): State<Shared>, UrlPath(kind): UrlPath<String>, Query(q): Query<ComboQ>) -> Result<Json<ComboRefs>, Err> {
    if kind != "ai" && kind != "target" {
        return Err((StatusCode::NOT_FOUND, "ai or target".into()));
    }
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(e500)?;
        clear(&conn, &q.key(), &kind).map_err(e500)?;
        combo_refs(&conn, &app.ac_root, &q.key(), now_ms()).map(Json).map_err(e500)
    })
    .await
    .map_err(e500)?
}

/// POST /api/references/ai/measure {game, track, layout, car}: start AC for one AI lap at 100 %.
async fn measure_http(State(app): State<Shared>, Json(q): Json<ComboQ>) -> Result<Json<ComboRefs>, Err> {
    let connected = {
        let l = app.live.lock().unwrap();
        l.game.is_some() && l.last_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2))
    };
    tokio::task::spawn_blocking(move || {
        let conflict = |e: String| (StatusCode::CONFLICT, e);
        if connected {
            return Err(conflict("A game is already connected to laptrace.".into()));
        }
        let conn = store::open(&app.db_path).map_err(e500)?;
        let k = q.key();
        start_measure(&conn, &k, now_ms(), |pick| {
            if crate::evolaunch::evo_running() {
                return Err("EVO is running. Close it first.".into());
            }
            aclaunch::prepare(&aclaunch::Dirs::new(&app), pick, aclaunch::ac_running())?;
            if std::env::var_os(aclaunch::DOCS_ENV).is_some() {
                return Err(format!("{} is set, so race.ini was written there and AC was not started.", aclaunch::DOCS_ENV));
            }
            aclaunch::launch().map(|_| ())
        })
        .map_err(conflict)?;
        combo_refs(&conn, &app.ac_root, &k, now_ms()).map(Json).map_err(e500)
    })
    .await
    .map_err(e500)?
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/references", get(get_http))
        .route("/api/references/target", put(target_http))
        .route("/api/references/{kind}", axum::routing::delete(delete_http))
        .route("/api/references/ai/measure", post(measure_http))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mastery::Level;

    const EVENT: &str = "[EVENT]\r\nNAME=German Fury\r\n\r\n[RACE]\r\nTRACK=magione\r\nCONFIG_TRACK=\r\nMODEL=bmw_m3_e92_drift\r\n\r\n[CAR_0]\r\nMODEL=-\r\n\r\n[SESSION_0]\r\nNAME=Hotlap\r\nTYPE=4\r\n\r\n[CONDITION_0]\r\nTYPE=TIME\r\nOBJECTIVE=90000\r\n\r\n[CONDITION_1]\r\nTYPE=TIME\r\nOBJECTIVE=87000\r\n\r\n[CONDITION_2]\r\nTYPE=TIME\r\nOBJECTIVE=86000\r\n";

    fn key(game: &str, track: &str, layout: &str, car: &str) -> Key {
        (game.into(), track.into(), layout.into(), car.into())
    }

    #[test]
    fn reads_a_kunos_hotlap_event() {
        let e = parse_event("SPECIAL_EVENT_1", EVENT).unwrap();
        assert_eq!((e.name.as_str(), e.track.as_str(), e.layout.as_str(), e.car.as_str()), ("German Fury", "magione", "", "bmw_m3_e92_drift"));
        assert_eq!((e.bronze_ms, e.silver_ms, e.gold_ms), (90_000, 87_000, 86_000));
        let r = Reference::kunos(&e);
        assert_eq!((r.club_ms, r.pro_ms, r.alien_ms, r.base_ms), (90_000, 87_000, 86_000, 86_000));
        assert_eq!(r.pace_level(86_000), Level::Alien);
        assert_eq!(r.pace_level(86_001), Level::Pro);
        assert_eq!(r.pace_level(87_001), Level::Club);
        assert_eq!(r.pace_level(90_001), Level::Rookie);
        assert_eq!(r.against(Level::Pro), "Kunos silver");
        assert_eq!(Reference::fixed(Kind::Ai, 1, None).against(Level::Pro), "AI 100 %");
    }

    #[test]
    fn other_events_are_not_lap_times() {
        // A race with position conditions, a drift event with points.
        let race = EVENT.replace("TYPE=4", "TYPE=3").replace("TYPE=TIME", "TYPE=AI");
        assert_eq!(parse_event("x", &race), None);
        let drift = EVENT.replace("TYPE=TIME", "TYPE=POINTS   ; TIME / POINTS");
        assert_eq!(parse_event("x", &drift), None);
        // No car of its own: "-" in [RACE] and [CAR_0].
        assert_eq!(parse_event("x", &EVENT.replace("MODEL=bmw_m3_e92_drift", "MODEL=-")), None);
        // The model only in [CAR_0], and a comment after a value.
        let car0 = EVENT.replace("MODEL=bmw_m3_e92_drift", "MODEL=-").replace("[CAR_0]\r\nMODEL=-", "[CAR_0]\r\nMODEL=ks_toyota_gt86").replace("OBJECTIVE=87000", "OBJECTIVE=87000 ; ms");
        let e = parse_event("x", &car0).unwrap();
        assert_eq!((e.car.as_str(), e.silver_ms), ("ks_toyota_gt86", 87_000));
    }

    #[test]
    fn the_hardest_gold_when_two_events_share_a_car_track() {
        let a = parse_event("A", EVENT).unwrap();
        let b = KunosEvent { id: "B".into(), gold_ms: 85_500, ..a.clone() };
        let other = KunosEvent { id: "C".into(), car: "ks_toyota_gt86".into(), gold_ms: 80_000, ..a.clone() };
        let all = [a, b, other];
        assert_eq!(kunos_for(&all, "magione", "", "bmw_m3_e92_drift").map(|e| e.id.as_str()), Some("B"));
        assert_eq!(kunos_for(&all, "magione", "x", "bmw_m3_e92_drift"), None);
    }

    #[test]
    fn reads_the_events_folder() {
        let dir = std::env::temp_dir().join(format!("laptrace-refs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (id, text) in [("SPECIAL_EVENT_1", EVENT.to_string()), ("SPECIAL_EVENT_2", EVENT.replace("TYPE=4", "TYPE=3"))] {
            let d = dir.join("content/specialevents").join(id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("event.ini"), text).unwrap();
        }
        let v = read_events(&dir);
        assert_eq!(v.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["SPECIAL_EVENT_1"]);
        assert_eq!(kunos_events(&dir).len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ai_and_target_thresholds() {
        let r = Reference::fixed(Kind::Ai, 100_000, None);
        assert_eq!((r.club_ms, r.pro_ms, r.alien_ms), (104_000, 101_500, 100_000));
        assert_eq!(r.pace_level(100_000), Level::Alien);
        assert_eq!(r.pace_level(101_500), Level::Pro);
        assert_eq!(r.pace_level(101_501), Level::Club);
        assert_eq!(r.pace_level(104_001), Level::Rookie);
        assert_eq!(Reference::fixed(Kind::Target, 100_000, None).label, "Your target");
        let s = Reference::sim(100_000);
        assert_eq!((s.club_ms, s.pro_ms, s.alien_ms, s.min_laps, s.needs_consistency), (104_000, 101_000, 100_000, SIM_MIN_LAPS, true));
    }

    #[test]
    fn pace_percentages_put_the_levels_where_the_old_scale_had_them() {
        let k = Reference::kunos(&parse_event("A", EVENT).unwrap());
        assert_eq!(k.pace_pct(86_000), 102.0);
        assert_eq!(k.pace_pct(87_000), 104.0);
        assert_eq!(k.pace_pct(90_000), 107.0);
        assert!((k.pace_pct(86_500) - 103.0).abs() < 1e-9);
        assert!((k.pace_pct(85_140) - 101.0).abs() < 1e-9, "{}", k.pace_pct(85_140));
        assert!((k.pace_pct(90_860) - 108.0).abs() < 1e-9);
        // Equal thresholds do not divide by zero.
        let flat = Reference { pro_ms: 86_000, ..k.clone() };
        assert_eq!(flat.pace_pct(86_000), 102.0);
    }

    #[test]
    fn consistency_bar_is_half_the_latest_laps() {
        assert!(consistent(10, 20));
        assert!(!consistent(9, 20));
        assert!(consistent(8, 15));
        assert!(!consistent(0, 0));
    }

    fn mem() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        ensure(&c).unwrap();
        c
    }

    #[test]
    fn the_order_is_kunos_then_ai_then_target() {
        let conn = mem();
        let k = key("ac", "magione", "", "bmw_m3_e92_drift");
        set_target(&conn, &k, 88_000, Some("Marc's lap"), 1).unwrap();
        let mut refs = Refs { kunos: vec![], stored: stored(&conn).unwrap() };
        let r = refs.fixed("ac", "magione", "", "bmw_m3_e92_drift").unwrap();
        assert_eq!((r.kind, r.base_ms, r.detail.as_deref()), (Kind::Target, 88_000, Some("Marc's lap")));
        set(&conn, &k, "ai", 87_500, None, 2).unwrap();
        refs.stored = stored(&conn).unwrap();
        assert_eq!(refs.fixed("ac", "magione", "", "bmw_m3_e92_drift").unwrap().kind, Kind::Ai);
        refs.kunos = vec![parse_event("A", EVENT).unwrap()];
        assert_eq!(refs.fixed("ac", "magione", "", "bmw_m3_e92_drift").unwrap().kind, Kind::Kunos);
        // Kunos times are AC's: an EVO car/track of the same names does not get them.
        assert_eq!(refs.fixed("evo", "magione", "", "bmw_m3_e92_drift"), None);
        clear(&conn, &k, "ai").unwrap();
        clear(&conn, &k, "target").unwrap();
        assert!(stored(&conn).unwrap().is_empty());
    }

    fn ctx(car: &str) -> Context {
        Context { game: "ac".into(), track: "rt_daytona".into(), layout: "sportscar".into(), car: car.into(), driver: "AI".into(), track_length_m: 5700.0 }
    }

    #[test]
    fn measuring_the_ai_keeps_its_fastest_valid_lap_while_open() {
        let conn = mem();
        let k = key("ac", "rt_daytona", "sportscar", "ks_mazda_mx5_cup");
        // No measurement open: AI laps change nothing.
        on_other_lap(&conn, &ctx("ks_mazda_mx5_cup"), false, true, 130_000, 1_000);
        assert!(stored(&conn).unwrap().is_empty());

        let mut picked = None;
        start_measure(&conn, &k, 10_000, |p| {
            picked = Some(p.clone());
            Ok(())
        })
        .unwrap();
        let p = picked.unwrap();
        assert_eq!((p.mode, p.car.as_deref(), p.track.as_deref(), p.ai, p.ai_level, p.aggression, p.start, p.laps), (Some(Mode::Race), Some("ks_mazda_mx5_cup"), Some("rt_daytona|sportscar"), Some(1), Some(100), Some(0), Some(2), Some(MEASURE_LAPS)));
        assert_eq!(measuring(&conn, &k, 11_000).unwrap(), Some((10_000, None, 0)));

        on_other_lap(&conn, &ctx("ks_mazda_mx5_cup"), false, false, 120_000, 20_000); // invalid or out lap
        on_other_lap(&conn, &ctx("ks_mazda_mx5_cup"), true, true, 120_000, 20_000); // someone online
        on_other_lap(&conn, &ctx("ks_mazda_mx5_na"), false, true, 120_000, 20_000); // another car
        assert!(stored(&conn).unwrap().is_empty());
        on_other_lap(&conn, &ctx("ks_mazda_mx5_cup"), false, true, 133_100, 30_000);
        on_other_lap(&conn, &ctx("ks_mazda_mx5_cup"), false, true, 132_400, 40_000);
        on_other_lap(&conn, &ctx("ks_mazda_mx5_cup"), false, true, 132_900, 50_000);
        assert_eq!(stored(&conn).unwrap()[&k].ai.as_ref().unwrap().lap_ms, 132_400);
        assert_eq!(measuring(&conn, &k, 51_000).unwrap(), Some((10_000, Some(132_400), 3)));
        // Closed after the TTL: later AI laps (a race at 90 %) do not count.
        on_other_lap(&conn, &ctx("ks_mazda_mx5_cup"), false, true, 131_000, 10_000 + MEASURE_TTL_MS + 1);
        assert_eq!(stored(&conn).unwrap()[&k].ai.as_ref().unwrap().lap_ms, 132_400);
    }

    #[test]
    fn a_failed_launch_opens_no_measurement_and_evo_is_refused() {
        let conn = mem();
        let k = key("ac", "rt_daytona", "sportscar", "ks_mazda_mx5_cup");
        assert_eq!(start_measure(&conn, &k, 1, |_| Err("AC or Content Manager is running. Close it first.".into())), Err("AC or Content Manager is running. Close it first.".into()));
        assert_eq!(measuring(&conn, &k, 2).unwrap(), None);
        let evo = key("evo", "Kyalami", "GP", "Ferrari 296 GT3");
        assert!(start_measure(&conn, &evo, 1, |_| panic!("not launched")).is_err());
    }
}
