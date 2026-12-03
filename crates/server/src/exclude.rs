//! Exclude, restore or delete a session (#90).
//!
//! Excluding marks every lap of a session `excluded`: the laps stay stored but
//! every stat reads `store::player_laps` / `best_lap` / `valid_laps` /
//! `fastest_other`, which leave them out. Other drivers' laps kept from the
//! same run (fastest, winner) are excluded with it. Deleting removes those
//! laps plus the session's race-log row and goals. Either way, when the live
//! reference lap is for the session's car/track it is reloaded.

use crate::debrief;
use crate::races::{self, Race, SessionSpan};
use crate::sessions::{group_sessions, is_excluded, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::{Shared, WriterMsg};
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::HashSet;

/// Other drivers' laps up to this long after the player's last lap belong to
/// the session (the race winner crosses the line after you, or you retired).
const OTHERS_AFTER_MS: i64 = 5 * 60_000;

/// What a session-level action works on.
#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    pub key: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub track_length_m: f32,
    /// Start of the first lap, end of the last (unix ms).
    pub start_ms: i64,
    pub end_ms: i64,
    pub player_ids: Vec<i64>,
    pub excluded: bool,
}

impl Scope {
    pub fn combo(&self) -> String {
        format!("{}|{}|{}|{}", self.game, self.track, self.layout, self.car)
    }
}

fn spans<'a>(groups: &'a [Vec<&'a PlayerLap>]) -> Vec<SessionSpan<'a>> {
    groups
        .iter()
        .map(|s| SessionSpan { key: s[0].id, combo: s[0].combo(), start_ms: s[0].recorded_at - s[0].lap_ms as i64, end_ms: s[s.len() - 1].recorded_at })
        .collect()
}

/// The session with key `key`, excluded or not.
pub fn scope(conn: &Connection, key: i64) -> rusqlite::Result<Option<Scope>> {
    let (laps, ex) = store::player_laps_with_excluded(conn)?;
    let groups = group_sessions(&laps, SESSION_GAP_MS);
    Ok(groups.iter().find(|s| s[0].id == key).map(|s| {
        let (first, last) = (s[0], s[s.len() - 1]);
        Scope {
            key,
            game: first.game.clone(),
            track: first.track.clone(),
            layout: first.layout.clone(),
            car: first.car.clone(),
            track_length_m: s.iter().map(|l| l.track_length_m).fold(0.0, f32::max),
            start_ms: first.recorded_at - first.lap_ms as i64,
            end_ms: last.recorded_at,
            player_ids: s.iter().map(|l| l.id).collect(),
            excluded: is_excluded(s, &ex),
        }
    }))
}

const OTHERS: &str = "source IN ('ai', 'remote') AND game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4 AND recorded_at BETWEEN ?5 AND ?6";

/// Exclude (`on`) or restore a session's laps; returns how many of the player's laps changed.
pub fn set_excluded(conn: &mut Connection, s: &Scope, on: bool) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let mut n = 0;
    {
        let mut upd = tx.prepare("UPDATE laps SET excluded = ?1 WHERE id = ?2 AND source = 'player'")?;
        for id in &s.player_ids {
            n += upd.execute(params![on, id])?;
        }
    }
    tx.execute(
        &format!("UPDATE laps SET excluded = ?7 WHERE {OTHERS}"),
        params![s.game, s.track, s.layout, s.car, s.start_ms, s.end_ms + OTHERS_AFTER_MS, on],
    )?;
    tx.commit()?;
    Ok(n)
}

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Deleted {
    pub laps: usize,
    pub other_laps: usize,
    pub races: usize,
    pub goals: usize,
}

/// Delete a session for good: its laps, other drivers' laps from it, its race-log row and its goals.
pub fn delete(conn: &mut Connection, s: &Scope) -> rusqlite::Result<Deleted> {
    races::ensure(conn)?;
    let (laps, _) = store::player_laps_with_excluded(conn)?;
    let groups = group_sessions(&laps, SESSION_GAP_MS);
    let sp = spans(&groups);
    let race_ids: Vec<i64> = races::list(conn, i64::MAX)?.into_iter().filter(|r| races::link_session(r, &sp) == Some(s.key)).map(|r| r.id).collect();
    let tx = conn.transaction()?;
    let mut d = Deleted::default();
    {
        let mut del = tx.prepare("DELETE FROM laps WHERE id = ?1 AND source = 'player'")?;
        for id in &s.player_ids {
            d.laps += del.execute([id])?;
        }
        let mut del = tx.prepare("DELETE FROM races WHERE id = ?1")?;
        for id in &race_ids {
            d.races += del.execute([id])?;
        }
    }
    d.other_laps = tx.execute(&format!("DELETE FROM laps WHERE {OTHERS}"), params![s.game, s.track, s.layout, s.car, s.start_ms, s.end_ms + OTHERS_AFTER_MS])?;
    // The same window `goals::session_goals` reads a session's goals from.
    d.goals = tx.execute(
        "DELETE FROM goals WHERE combo = ?1 AND created_ms BETWEEN ?2 AND ?3",
        params![s.combo(), s.start_ms - SESSION_GAP_MS, s.end_ms],
    )?;
    debrief::ensure(&tx)?;
    debrief::delete(&tx, s.key)?;
    crate::spokendebrief::delete(&tx, s.key)?;
    tx.commit()?;
    Ok(d)
}

/// Drop races that belong to an excluded session from the race log (and its stats).
pub fn drop_excluded_races(conn: &Connection, list: &mut Vec<Race>) {
    let Ok((laps, ex)) = store::player_laps_with_excluded(conn) else { return };
    if ex.is_empty() {
        return;
    }
    let groups = group_sessions(&laps, SESSION_GAP_MS);
    let gone: HashSet<i64> = groups.iter().filter(|s| is_excluded(s, &ex)).map(|s| s[0].id).collect();
    let sp = spans(&groups);
    list.retain(|r| races::link_session(r, &sp).is_none_or(|k| !gone.contains(&k)));
}

/// Reload the live delta's reference when it is (or would be) for this car/track.
fn reload_reference(app: &Shared, s: &Scope) {
    let combo = s.combo();
    let held = app.reference.lock().unwrap().as_ref().is_some_and(|(c, _)| *c == combo);
    let live = app.live.lock().unwrap().ref_combo.as_deref() == Some(combo.as_str());
    if held || live {
        let ctx = store::Context { game: s.game.clone(), track: s.track.clone(), layout: s.layout.clone(), car: s.car.clone(), driver: String::new(), track_length_m: s.track_length_m };
        let _ = app.writer.lock().unwrap().send(WriterMsg::LoadRef(ctx));
    }
}

#[derive(Serialize)]
pub struct Changed {
    pub key: i64,
    pub excluded: bool,
    pub laps: usize,
}

async fn on_scope<T: Send + 'static>(app: Shared, key: i64, f: impl FnOnce(&mut Connection, &Scope) -> rusqlite::Result<T> + Send + 'static) -> Result<Json<T>, StatusCode> {
    let path = app.db_path.clone();
    let (s, out) = tokio::task::spawn_blocking(move || {
        let err = |e: rusqlite::Error| {
            eprintln!("laptrace-server: session {key}: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        };
        let mut conn = store::open(&path).map_err(err)?;
        let s = scope(&conn, key).map_err(err)?.ok_or(StatusCode::NOT_FOUND)?;
        let out = f(&mut conn, &s).map_err(err)?;
        Ok::<_, StatusCode>((s, out))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    reload_reference(&app, &s);
    Ok(Json(out))
}

/// POST /api/sessions/{key}/exclude
async fn exclude_http(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<Changed>, StatusCode> {
    on_scope(app, key, move |c, s| Ok(Changed { key, excluded: true, laps: set_excluded(c, s, true)? })).await
}

/// POST /api/sessions/{key}/restore
async fn restore_http(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<Changed>, StatusCode> {
    on_scope(app, key, move |c, s| Ok(Changed { key, excluded: false, laps: set_excluded(c, s, false)? })).await
}

/// DELETE /api/sessions/{key}
pub async fn delete_http(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<Deleted>, StatusCode> {
    on_scope(app, key, |c, s| delete(c, s)).await
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/sessions/{key}/exclude", post(exclude_http)).route("/api/sessions/{key}/restore", post(restore_http))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{FinishedLap, LapKind, Sample};
    use crate::store::{Context, LapSetup, Owner};
    use crate::{ideal, recorder, reference};

    const MIN: i64 = 60_000;
    const T0: i64 = 1_700_000_000_000;

    fn ctx() -> Context {
        Context { game: "ac".into(), track: "spa".into(), layout: "".into(), car: "gt3".into(), driver: "Me".into(), track_length_m: 2000.0 }
    }

    /// A lap at an even pace, so its every mini-sector is `ms / n` long.
    fn lap(ms: i32) -> FinishedLap {
        let n = 50;
        let samples = (0..=n)
            .map(|i| Sample { t_ms: ms as f32 * i as f32 / n as f32, pos: i as f32 / n as f32 * 0.999, speed_kmh: 150.0, ..Default::default() })
            .collect();
        FinishedLap { lap_number: 1, lap_ms: ms, sector_ms: vec![ms / 2, ms - ms / 2], valid: true, kind: LapKind::Timed, invalid_reason: None, samples, tyres: None, events: None, balance: None }
    }

    fn at(conn: &Connection, ms: i32, end_min: i64, owner: Owner) -> i64 {
        store::insert_at(conn, &ctx(), &lap(ms), &LapSetup::default(), &owner, T0 + end_min * MIN).unwrap()
    }

    fn ideal_ms(conn: &Connection) -> Option<i32> {
        let laps: Vec<ideal::LapInput> = store::valid_laps(conn, &ctx())
            .unwrap()
            .into_iter()
            .filter_map(|(id, ms, sectors, blob)| {
                let cols = recorder::decode_columns(&blob);
                Some(ideal::LapInput { id, lap_ms: ms, sector_ms: sectors, reference: reference::RefLap::new(id, ms, &cols[1], &cols[0])? })
            })
            .collect();
        ideal::compute(&laps, ideal::mini_sector_count(2000.0), None).ideal_ms
    }

    /// Two sessions: an old one at 60 s, a new one with a 50 s lap and an AI
    /// lap kept from it. Excluding the new one takes it out of the PB, the
    /// ideal lap, the fastest other driver and the session-level stats.
    #[test]
    fn an_excluded_session_no_longer_counts_as_pb_or_ideal() {
        let mut conn = store::open(std::path::Path::new(":memory:")).unwrap();
        let old = at(&conn, 60_000, 0, Owner::player());
        at(&conn, 61_000, 2, Owner::player());
        let new = at(&conn, 52_000, 120, Owner::player());
        let fast = at(&conn, 50_000, 121, Owner::player());
        let ai = at(&conn, 49_000, 123, Owner { source: "ai", tag: Some("fastest".into()) });
        assert_eq!(store::best_lap(&conn, &ctx()).unwrap().unwrap().0, fast);
        let before = ideal_ms(&conn).unwrap();
        assert!((before - 50_000).abs() < 100, "ideal {before}");
        assert_eq!(store::fastest_other(&conn, &ctx()).unwrap().unwrap().0, ai);

        let s = scope(&conn, new).unwrap().unwrap();
        assert_eq!((s.player_ids.clone(), s.excluded), (vec![new, fast], false));
        assert_eq!(set_excluded(&mut conn, &s, true).unwrap(), 2);

        assert_eq!(store::best_lap(&conn, &ctx()).unwrap().unwrap().0, old, "PB falls back to the other session");
        let after = ideal_ms(&conn).unwrap();
        assert!((after - 60_000).abs() < 100, "ideal {after}");
        assert!(store::fastest_other(&conn, &ctx()).unwrap().is_none(), "the AI lap from that run goes with it");
        assert!(store::player_laps(&conn).unwrap().iter().all(|l| l.id != new && l.id != fast));
        assert!(scope(&conn, new).unwrap().unwrap().excluded);

        let (laps, ex) = store::player_laps_with_excluded(&conn).unwrap();
        let list = crate::sessions::list_all(&laps, &ex);
        assert_eq!(list.iter().map(|s| (s.key, s.excluded)).collect::<Vec<_>>(), vec![(new, true), (old, false)]);
        let d = crate::sessions::detail_of(&laps, &ex, new).unwrap();
        assert_eq!((d.session.excluded, d.session.stats.best_ms, d.personal_best_id), (true, Some(50_000), Some(old)));

        assert_eq!(set_excluded(&mut conn, &s, false).unwrap(), 2);
        assert_eq!(store::best_lap(&conn, &ctx()).unwrap().unwrap().0, fast);
        assert_eq!(store::fastest_other(&conn, &ctx()).unwrap().unwrap().0, ai);
    }

    /// A lap that joins an excluded session (still driving) is excluded too.
    #[test]
    fn a_new_lap_in_an_excluded_session_is_excluded() {
        let mut conn = store::open(std::path::Path::new(":memory:")).unwrap();
        let first = at(&conn, 60_000, 0, Owner::player());
        let s = scope(&conn, first).unwrap().unwrap();
        set_excluded(&mut conn, &s, true).unwrap();
        let next = at(&conn, 59_000, 2, Owner::player());
        let later = at(&conn, 58_000, 60, Owner::player());
        let (_, ex) = store::player_laps_with_excluded(&conn).unwrap();
        assert!(ex.contains(&next));
        assert!(!ex.contains(&later), "a new session after a long break counts");
    }

    #[test]
    fn delete_removes_laps_race_and_goals_of_that_session_only() {
        let mut conn = store::open(std::path::Path::new(":memory:")).unwrap();
        races::ensure(&conn).unwrap();
        let keep = at(&conn, 60_000, 0, Owner::player());
        let gone = at(&conn, 52_000, 120, Owner::player());
        at(&conn, 51_000, 122, Owner::player());
        at(&conn, 49_000, 124, Owner { source: "ai", tag: Some("winner".into()) });
        let race = |start_min: i64, end_min: i64| Race {
            started_at: T0 + start_min * MIN,
            ended_at: T0 + end_min * MIN,
            game: "ac".into(),
            track: "spa".into(),
            car: "gt3".into(),
            laps: 2,
            ..Default::default()
        };
        races::insert(&conn, &race(-1, 1)).unwrap();
        races::insert(&conn, &race(119, 123)).unwrap();
        let goal = |created_min: i64| {
            conn.execute(
                "INSERT INTO goals (combo, created_ms, touched_ms, target) VALUES ('ac|spa||gt3', ?1, ?1, '{}')",
                [T0 + created_min * MIN],
            )
            .unwrap()
        };
        goal(-1);
        goal(118);

        // Excluded: its race leaves the race log; the other stays.
        let s = scope(&conn, gone).unwrap().unwrap();
        set_excluded(&mut conn, &s, true).unwrap();
        let mut list = races::list(&conn, 10).unwrap();
        drop_excluded_races(&conn, &mut list);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].started_at, T0 - MIN);

        let d = delete(&mut conn, &s).unwrap();
        assert_eq!(d, Deleted { laps: 2, other_laps: 1, races: 1, goals: 1 });
        assert_eq!(store::list(&conn, 10).unwrap().iter().map(|r| r.id).collect::<Vec<_>>(), vec![keep]);
        assert_eq!(races::list(&conn, 10).unwrap().len(), 1);
        let goals: i64 = conn.query_row("SELECT count(*) FROM goals", [], |r| r.get(0)).unwrap();
        assert_eq!(goals, 1);
        assert!(scope(&conn, gone).unwrap().is_none());
    }
}
