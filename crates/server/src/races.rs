//! Race log (#75): one row per race the player drove — date, game, track, car,
//! start and finish position, laps, best lap, contacts, penalties and winner.
//!
//! A race is followed live from the cars list (AC: the CSP cars feed, with each
//! car's race position; ACC/EVO: built from the graphics page, so only the
//! player's position is known). It is written when the race session ends: a new
//! session starts, the session type changes, or the game stops sending for 20 s
//! (left early or closed after the flag). Races with no lap completed are not kept.

use crate::sessions::{group_sessions, SESSION_GAP_MS};
use crate::{store, App, Live, Shared};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use laptrace_proto::{Game, Page};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::Path;
use std::time::{Duration, Instant};

/// CSP session type of a race (ACC/EVO are mapped to it).
const RACE: i32 = 3;
/// AC graphics `flag` value for a penalty (AC_FLAG_TYPE 6).
const AC_PENALTY_FLAG: i32 = 6;
/// Damage rise in one zone that counts as a contact (same as the engineer's call).
const CONTACT_DAMAGE: f32 = 1.0;
/// No frame for this long ends the race.
pub const IDLE: Duration = Duration::from_secs(20);

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS races (
    id              INTEGER PRIMARY KEY,
    started_at      INTEGER NOT NULL,   -- unix ms
    ended_at        INTEGER NOT NULL,
    game            TEXT    NOT NULL,
    track           TEXT    NOT NULL,
    layout          TEXT    NOT NULL DEFAULT '',
    car             TEXT    NOT NULL,
    driver          TEXT    NOT NULL DEFAULT '',
    start_position  INTEGER,
    finish_position INTEGER,
    field_size      INTEGER NOT NULL DEFAULT 0,
    laps            INTEGER NOT NULL,
    total_laps      INTEGER NOT NULL DEFAULT 0,  -- 0 = timed race
    best_lap_ms     INTEGER,
    incidents       INTEGER NOT NULL DEFAULT 0,
    penalties       INTEGER,                     -- NULL when the game does not say
    winner          TEXT,
    finished        INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS races_started ON races (started_at);
";

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Race {
    pub id: i64,
    pub started_at: i64,
    pub ended_at: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub driver: String,
    pub start_position: Option<i32>,
    pub finish_position: Option<i32>,
    pub field_size: i32,
    pub laps: i32,
    pub total_laps: i32,
    pub best_lap_ms: Option<i32>,
    /// Contacts: a damage rise in one zone (the engineer's "Contact" call).
    pub incidents: i32,
    /// Penalties shown to the player (AC only; None elsewhere).
    pub penalties: Option<i32>,
    pub winner: Option<String>,
    /// Ran to the flag (lap count reached, or the clock ran out); false = left early.
    pub finished: bool,
    /// The session page this race belongs to (id of its first lap), when its laps were recorded.
    pub session_key: Option<i64>,
}

/// What one frame says about the race, taken from the live state.
#[derive(Clone, Debug, Default)]
pub struct Obs {
    pub now_ms: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub driver: String,
    pub race: bool,
    /// Game is live (not paused, not a replay): only then are values taken.
    pub live: bool,
    pub position: i32,
    /// From the session tracker (CSP feed); 0 when unknown.
    pub start_position: i32,
    pub field_size: i32,
    pub laps: i32,
    pub total_laps: i32,
    pub best_ms: i32,
    pub time_left_ms: f32,
    pub winner: Option<String>,
    pub damage: [f32; 5],
    /// Penalty flag shown (None when the game does not say).
    pub penalty: Option<bool>,
}

/// Follows the race in progress; `observe` returns a race once it is over.
#[derive(Default)]
pub struct Tracker {
    cur: Option<Race>,
    dmg_base: Option<[f32; 5]>,
    pen_on: bool,
    time_left: f32,
    last_obs: Option<Instant>,
    /// Lap count when the race in progress was first seen: a race must add a lap
    /// to count (EVO keeps showing a finished race's lap count on the results
    /// screen, which logged a phantom second race the moment the first ended).
    start_laps: i32,
}

impl Tracker {
    pub fn observe(&mut self, o: &Obs) -> Option<Race> {
        self.last_obs = Some(Instant::now());
        if !o.race {
            return self.finish();
        }
        let mut done = None;
        if let Some(c) = &self.cur {
            let other = (c.game.as_str(), c.track.as_str(), c.layout.as_str(), c.car.as_str())
                != (o.game.as_str(), o.track.as_str(), o.layout.as_str(), o.car.as_str());
            // Restarted: the clock jumped back up, or the lap count went back.
            let restart = o.live && (o.time_left_ms > self.time_left + 5_000.0 || o.laps < c.laps);
            if other || restart {
                done = self.finish();
            }
        }
        if !o.live {
            return done;
        }
        if self.cur.is_none() {
            self.start_laps = o.laps;
        }
        let c = self.cur.get_or_insert_with(|| Race {
            started_at: o.now_ms,
            game: o.game.clone(),
            track: o.track.clone(),
            layout: o.layout.clone(),
            car: o.car.clone(),
            driver: o.driver.clone(),
            ..Race::default()
        });
        if c.start_position.is_none() {
            let s = if o.start_position > 0 { o.start_position } else { o.position };
            c.start_position = (s > 0).then_some(s);
        }
        if o.position > 0 {
            c.finish_position = Some(o.position);
        }
        c.ended_at = o.now_ms;
        c.field_size = c.field_size.max(o.field_size);
        c.laps = c.laps.max(o.laps);
        c.total_laps = o.total_laps;
        if o.best_ms > 0 && c.best_lap_ms.is_none_or(|b| o.best_ms < b) {
            c.best_lap_ms = Some(o.best_ms);
        }
        if o.winner.is_some() {
            c.winner = o.winner.clone();
        }
        // Contacts: a rise of at least CONTACT_DAMAGE in a zone since the last one.
        let base = self.dmg_base.get_or_insert(o.damage);
        let mut hit = false;
        for i in 0..5 {
            if o.damage[i] < base[i] {
                base[i] = o.damage[i]; // repaired
            } else if o.damage[i] - base[i] >= CONTACT_DAMAGE {
                hit = true;
            }
        }
        if hit {
            *base = o.damage;
            c.incidents += 1;
        }
        if let Some(p) = o.penalty {
            if p && !self.pen_on {
                *c.penalties.get_or_insert(0) += 1;
            } else if c.penalties.is_none() {
                c.penalties = Some(0);
            }
            self.pen_on = p;
        }
        c.finished = if o.total_laps > 0 { c.laps >= o.total_laps } else { o.time_left_ms <= 0.0 && c.laps > 0 };
        self.time_left = o.time_left_ms;
        done
    }

    /// No frame for `IDLE`: the race is over (game closed or left).
    pub fn idle(&mut self) -> Option<Race> {
        if self.cur.is_some() && self.last_obs.is_some_and(|t| t.elapsed() > IDLE) {
            return self.finish();
        }
        None
    }

    fn finish(&mut self) -> Option<Race> {
        self.dmg_base = None;
        self.pen_on = false;
        self.time_left = 0.0;
        let start_laps = std::mem::take(&mut self.start_laps);
        self.cur.take().filter(|r| r.laps >= 1 && r.laps > start_laps)
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// The race as the live state shows it, or None when there is not enough to say.
pub(crate) fn obs(l: &Live) -> Option<Obs> {
    let st = l.statics.as_ref()?;
    let g = l.graphics.as_ref()?;
    let game = l.game?;
    let cars = l.cars.as_ref().filter(|_| l.cars_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2)));
    let me = cars.and_then(|c| c.cars.iter().find(|x| x.index as i32 == c.player));
    // AC without the CSP app: AC's own session type (2 = race) and position.
    let race = match cars {
        Some(c) => c.session_type == RACE,
        None => game == Game::Ac && g.session == 2,
    };
    let position = me.map(|m| m.race_position).filter(|&p| p > 0).unwrap_or(g.position);
    let winner = if position == 1 {
        Some(if st.player.is_empty() { "You".to_string() } else { st.player.clone() })
    } else {
        cars.and_then(|c| c.cars.iter().find(|x| x.race_position == 1)).map(|x| x.name.clone())
    };
    let penalty = (game == Game::Ac).then(|| {
        let raw = &l.raw[Page::Graphics as usize - 1];
        raw.get(crate::ac::FLAG..crate::ac::FLAG + 4).is_some_and(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) == AC_PENALTY_FLAG)
    });
    Some(Obs {
        now_ms: now_ms(),
        game: game.name().to_string(),
        track: st.track.clone(),
        layout: st.track_config.clone(),
        car: st.car.clone(),
        driver: st.player.clone(),
        race,
        live: g.status == 2,
        position,
        start_position: me.map_or(0, |m| m.start_position),
        field_size: cars.map_or(0, |c| c.cars.len() as i32),
        laps: me.map_or(g.completed_laps, |m| m.lap_count.max(g.completed_laps)),
        total_laps: g.number_of_laps,
        best_ms: if g.best_ms > 0 { g.best_ms } else { me.map_or(0, |m| m.best_lap_ms) },
        time_left_ms: g.session_time_left_ms,
        winner,
        damage: l.physics.as_ref().map_or([0.0; 5], |p| p.car_damage),
        penalty,
    })
}

/// Hook for every cars/graphics page: follow the race, write it when it ends.
pub fn on_frame(l: &mut Live, app: &App) {
    let Some(o) = obs(l) else { return };
    if let Some(r) = l.races.observe(&o) {
        save_async(app, r);
    }
}

/// Hook for the server's 5 s tick: a race whose feed went quiet is over.
pub fn on_tick(l: &mut Live, app: &App) {
    if let Some(r) = l.races.idle() {
        save_async(app, r);
    }
}

fn save_async(app: &App, r: Race) {
    let path = app.db_path.clone();
    std::thread::spawn(move || match open(&path).and_then(|c| insert(&c, &r)) {
        Ok(id) => eprintln!(
            "laptrace-server: race #{id} logged: {} {} P{} → P{}, {} laps{}",
            r.track,
            r.car,
            r.start_position.unwrap_or(0),
            r.finish_position.unwrap_or(0),
            r.laps,
            if r.finished { "" } else { " (left early)" }
        ),
        Err(e) => eprintln!("laptrace-server: could not log the race: {e}"),
    });
}

pub fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    let conn = store::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    ensure(&conn)?;
    Ok(conn)
}

pub fn insert(conn: &Connection, r: &Race) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO races (started_at, ended_at, game, track, layout, car, driver, start_position, finish_position,
                            field_size, laps, total_laps, best_lap_ms, incidents, penalties, winner, finished)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            r.started_at, r.ended_at, r.game, r.track, r.layout, r.car, r.driver, r.start_position, r.finish_position,
            r.field_size, r.laps, r.total_laps, r.best_lap_ms, r.incidents, r.penalties, r.winner, r.finished
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Every race, newest first.
pub fn list(conn: &Connection, limit: i64) -> rusqlite::Result<Vec<Race>> {
    let mut stmt = conn.prepare(
        "SELECT id, started_at, ended_at, game, track, layout, car, driver, start_position, finish_position,
                field_size, laps, total_laps, best_lap_ms, incidents, penalties, winner, finished
           FROM races ORDER BY started_at DESC, id DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |r| {
        Ok(Race {
            id: r.get(0)?,
            started_at: r.get(1)?,
            ended_at: r.get(2)?,
            game: r.get(3)?,
            track: r.get(4)?,
            layout: r.get(5)?,
            car: r.get(6)?,
            driver: r.get(7)?,
            start_position: r.get(8)?,
            finish_position: r.get(9)?,
            field_size: r.get(10)?,
            laps: r.get(11)?,
            total_laps: r.get(12)?,
            best_lap_ms: r.get(13)?,
            incidents: r.get(14)?,
            penalties: r.get(15)?,
            winner: r.get(16)?,
            finished: r.get(17)?,
            session_key: None,
        })
    })?;
    rows.collect()
}

/// A session as far as linking goes: its key, combo and time span.
pub struct SessionSpan<'a> {
    pub key: i64,
    pub combo: (&'a str, &'a str, &'a str, &'a str),
    pub start_ms: i64,
    pub end_ms: i64,
}

/// The session whose laps overlap the race in time, same game/track/layout/car.
pub fn link_session(r: &Race, spans: &[SessionSpan]) -> Option<i64> {
    let combo = (r.game.as_str(), r.track.as_str(), r.layout.as_str(), r.car.as_str());
    spans
        .iter()
        .filter(|s| s.combo == combo && s.start_ms <= r.ended_at + 60_000 && s.end_ms >= r.started_at)
        .max_by_key(|s| s.end_ms.min(r.ended_at) - s.start_ms.max(r.started_at))
        .map(|s| s.key)
}

/// GET /api/races: every race, newest first, each linked to its session.
async fn list_json(State(app): State<Shared>) -> Result<Json<Vec<Race>>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let mut races = list(&conn, 2000).map_err(|e| {
            eprintln!("laptrace-server: listing races failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        let laps = store::player_laps(&conn).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let groups = group_sessions(&laps, SESSION_GAP_MS);
        let spans: Vec<SessionSpan> = groups
            .iter()
            .map(|s| SessionSpan {
                key: s[0].id,
                combo: s[0].combo(),
                start_ms: s[0].recorded_at - s[0].lap_ms as i64,
                end_ms: s[s.len() - 1].recorded_at,
            })
            .collect();
        for r in &mut races {
            r.session_key = link_session(r, &spans);
        }
        crate::exclude::drop_excluded_races(&conn, &mut races);
        Ok(Json(races))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/races", get(list_json))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn race_obs(laps: i32, pos: i32) -> Obs {
        Obs {
            now_ms: 1_000 + laps as i64 * 90_000,
            game: "ac".into(),
            track: "monza".into(),
            car: "ks_ferrari_488_gt3".into(),
            driver: "Charlie".into(),
            race: true,
            live: true,
            position: pos,
            start_position: 0,
            field_size: 8,
            laps,
            total_laps: 3,
            best_ms: if laps > 0 { 110_000 - laps * 100 } else { 0 },
            time_left_ms: 1_000_000.0 - laps as f32 * 1000.0,
            winner: Some("Ayrton".into()),
            penalty: Some(false),
            ..Obs::default()
        }
    }

    #[test]
    fn a_race_to_the_flag_then_a_new_session() {
        let mut t = Tracker::default();
        assert!(t.observe(&race_obs(0, 5)).is_none());
        assert!(t.observe(&race_obs(1, 4)).is_none());
        let mut o = race_obs(2, 3);
        o.damage = [2.0, 0.0, 0.0, 0.0, 0.0];
        assert!(t.observe(&o).is_none());
        let mut o = race_obs(3, 2);
        o.damage = [2.5, 0.0, 0.0, 0.0, 0.0]; // +0.5: same contact, not a new one
        o.penalty = Some(true);
        assert!(t.observe(&o).is_none());
        let mut o = race_obs(3, 2);
        o.penalty = Some(true); // still shown: one penalty, not two
        o.damage = [2.5, 0.0, 0.0, 0.0, 0.0];
        assert!(t.observe(&o).is_none());
        // Qualifying starts: the race is over.
        let r = t.observe(&Obs { race: false, ..race_obs(0, 1) }).expect("race logged");
        assert_eq!(r.start_position, Some(5));
        assert_eq!(r.finish_position, Some(2));
        assert_eq!(r.laps, 3);
        assert_eq!(r.best_lap_ms, Some(109_700));
        assert_eq!(r.incidents, 1);
        assert_eq!(r.penalties, Some(1));
        assert_eq!(r.winner.as_deref(), Some("Ayrton"));
        assert!(r.finished);
        assert_eq!(r.field_size, 8);
    }

    #[test]
    fn a_finished_race_still_on_screen_is_not_a_second_race() {
        let mut t = Tracker::default();
        for l in 0..=3 {
            t.observe(&race_obs(l, 2));
        }
        let r = t.observe(&Obs { race: false, ..race_obs(3, 0) }).expect("race logged");
        assert_eq!(r.laps, 3);
        // EVO's results screen: a race session again, lap count still 3, no position.
        assert!(t.observe(&race_obs(3, 0)).is_none());
        assert!(t.observe(&Obs { race: false, ..race_obs(3, 0) }).is_none(), "no phantom race");
    }

    #[test]
    fn restart_and_early_exit() {
        let mut t = Tracker::default();
        t.observe(&race_obs(0, 3));
        t.observe(&race_obs(1, 3));
        // Restart: lap count back to 0 and the clock back up.
        let mut o = race_obs(0, 3);
        o.time_left_ms = 1_800_000.0;
        let r = t.observe(&o).expect("first attempt logged");
        assert_eq!(r.laps, 1);
        assert!(!r.finished);
        // Left on lap 0 of the second attempt: nothing to keep.
        assert!(t.finish().is_none());
    }

    #[test]
    fn start_position_from_the_session_tracker_and_pause_is_ignored() {
        let mut t = Tracker::default();
        let mut o = race_obs(0, 6);
        o.start_position = 7;
        t.observe(&o);
        // Paused frames change nothing and do not end the race.
        assert!(t.observe(&Obs { live: false, position: 1, ..race_obs(1, 1) }).is_none());
        t.observe(&race_obs(1, 6));
        let r = t.finish().unwrap();
        assert_eq!(r.start_position, Some(7));
        assert_eq!(r.finish_position, Some(6));
    }

    #[test]
    fn timed_race_finishes_when_the_clock_runs_out() {
        let mut t = Tracker::default();
        let mut o = race_obs(3, 1);
        o.total_laps = 0;
        o.penalty = None;
        t.observe(&o);
        o.laps = 4;
        o.time_left_ms = 0.0;
        t.observe(&o);
        let r = t.finish().unwrap();
        assert!(r.finished);
        assert_eq!(r.penalties, None);
    }

    #[test]
    fn stored_and_listed_newest_first_and_linked_to_a_session() {
        let conn = Connection::open_in_memory().unwrap();
        ensure(&conn).unwrap();
        let a = Race { started_at: 1_000, ended_at: 500_000, game: "ac".into(), track: "monza".into(), car: "c".into(), laps: 3, finished: true, finish_position: Some(1), penalties: None, ..Race::default() };
        let b = Race { started_at: 900_000, ended_at: 1_500_000, track: "spa".into(), ..a.clone() };
        insert(&conn, &a).unwrap();
        insert(&conn, &b).unwrap();
        let rows = list(&conn, 10).unwrap();
        assert_eq!(rows.iter().map(|r| r.track.as_str()).collect::<Vec<_>>(), ["spa", "monza"]);
        assert_eq!(rows[1].finish_position, Some(1));
        assert!(rows[1].finished);
        let spans = [
            SessionSpan { key: 7, combo: ("ac", "monza", "", "c"), start_ms: 0, end_ms: 400_000 },
            SessionSpan { key: 9, combo: ("ac", "monza", "", "c"), start_ms: 2_000_000, end_ms: 3_000_000 },
            SessionSpan { key: 11, combo: ("ac", "spa", "", "c"), start_ms: 0, end_ms: 400_000 },
        ];
        assert_eq!(link_session(&rows[1], &spans), Some(7));
        assert_eq!(link_session(&rows[0], &spans), None);
    }
}
