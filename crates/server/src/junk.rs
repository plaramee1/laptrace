//! Sessions that look like tests (#107): very few timed laps, mostly out or
//! partial laps, no valid lap, a race left early, or recording paused part-way.
//!
//! This only suggests: the sessions list asks "looks like a test, exclude?"
//! and the exclude itself goes through #90's `/api/sessions/{key}/exclude`.
//! Nothing is ever excluded here.
//!
//! Pauses are not in the laps, so the pause switch (#66) logs each change in
//! `rec_pauses`; a session with a change between its first and last lap was
//! paused part-way.

use crate::races::{self, Race, SessionSpan};
use crate::sessions::{group_sessions, is_excluded, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::Shared;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::HashSet;

/// Fewer timed laps than this is "very few".
pub const MIN_TIMED_LAPS: usize = 3;

/// Why a session looks like a test. Serialised as a short code; `text` is what the list shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    NoValidLap,
    FewTimedLaps { timed: usize },
    MostlyOutLaps { other: usize, total: usize },
    RaceLeftEarly,
    RecordingPaused,
}

impl Reason {
    pub fn text(&self) -> String {
        match self {
            Reason::NoValidLap => "no valid lap".into(),
            Reason::FewTimedLaps { timed: 0 } => "no timed lap".into(),
            Reason::FewTimedLaps { timed: 1 } => "only 1 timed lap".into(),
            Reason::FewTimedLaps { timed } => format!("only {timed} timed laps"),
            Reason::MostlyOutLaps { other, total } => format!("{other} of {total} laps are out or partial laps"),
            Reason::RaceLeftEarly => "race left early".into(),
            Reason::RecordingPaused => "recording paused part-way".into(),
        }
    }
}

/// What else is known about a session besides its laps.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// A race linked to the session was left before the flag.
    pub race_left_early: bool,
    /// The pause switch changed between the session's first and last lap.
    pub paused_part_way: bool,
    /// One of its laps is the all-time best of its car/track.
    pub holds_pb: bool,
}

/// Why `laps` (one session, oldest first) looks like a test; empty when it does not.
/// A session holding the car/track best is never suggested.
pub fn reasons(laps: &[&PlayerLap], ctx: &Context) -> Vec<Reason> {
    if laps.is_empty() || ctx.holds_pb {
        return Vec::new();
    }
    let total = laps.len();
    let timed = laps.iter().filter(|l| l.kind == "timed").count();
    let valid = laps.iter().filter(|l| l.counts()).count();
    let mut out = Vec::new();
    if valid == 0 && timed > 0 {
        // With no timed lap at all, "no timed lap" says it already.
        out.push(Reason::NoValidLap);
    }
    if timed < MIN_TIMED_LAPS {
        out.push(Reason::FewTimedLaps { timed });
    } else if total - timed > timed {
        // Only worth saying when "few timed laps" did not already.
        out.push(Reason::MostlyOutLaps { other: total - timed, total });
    }
    if ctx.race_left_early {
        out.push(Reason::RaceLeftEarly);
    }
    if ctx.paused_part_way {
        out.push(Reason::RecordingPaused);
    }
    out
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Suspect {
    /// The session's key (id of its first lap).
    pub key: i64,
    pub reasons: Vec<Reason>,
    /// The reasons in words, joined: "only 1 timed lap, no valid lap".
    pub text: String,
}

/// Every session that looks like a test, newest first. Excluded sessions and
/// one that may still be running (ended less than a session gap before `now_ms`) are left out.
pub fn suspects(laps: &[PlayerLap], ex: &HashSet<i64>, races: &[Race], pauses: &[i64], now_ms: i64) -> Vec<Suspect> {
    let groups = group_sessions(laps, SESSION_GAP_MS);
    let spans: Vec<SessionSpan> = groups
        .iter()
        .map(|s| SessionSpan { key: s[0].id, combo: s[0].combo(), start_ms: s[0].recorded_at - s[0].lap_ms as i64, end_ms: s[s.len() - 1].recorded_at })
        .collect();
    let left_early: HashSet<i64> = races.iter().filter(|r| !r.finished).filter_map(|r| races::link_session(r, &spans)).collect();
    // All-time best per car/track, over the laps that count.
    let mut best: std::collections::HashMap<(&str, &str, &str, &str), (i32, i64)> = std::collections::HashMap::new();
    for l in laps.iter().filter(|l| l.counts() && !ex.contains(&l.id)) {
        let e = best.entry(l.combo()).or_insert((l.lap_ms, l.id));
        if (l.lap_ms, l.id) < *e {
            *e = (l.lap_ms, l.id);
        }
    }
    groups
        .iter()
        .zip(&spans)
        .filter(|(s, span)| !is_excluded(s, ex) && now_ms - span.end_ms >= SESSION_GAP_MS)
        .filter_map(|(s, span)| {
            let ctx = Context {
                race_left_early: left_early.contains(&span.key),
                paused_part_way: pauses.iter().any(|&t| t > span.start_ms && t < span.end_ms),
                holds_pb: best.get(&span.combo).is_some_and(|(_, id)| s.iter().any(|l| l.id == *id)),
            };
            let reasons = reasons(s, &ctx);
            (!reasons.is_empty()).then(|| Suspect {
                key: span.key,
                text: reasons.iter().map(Reason::text).collect::<Vec<_>>().join(", "),
                reasons,
            })
        })
        .collect()
}

// ------------------------------------------------------------------ pause log

fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS rec_pauses (at INTEGER NOT NULL, paused INTEGER NOT NULL)")
}

/// Log a change of the pause switch (#66) at `at_ms`. Called by PUT /api/recording.
pub fn note_pause(conn: &Connection, paused: bool, at_ms: i64) -> rusqlite::Result<()> {
    ensure(conn)?;
    conn.execute("INSERT INTO rec_pauses (at, paused) VALUES (?1, ?2)", params![at_ms, paused])?;
    Ok(())
}

/// Every logged change of the pause switch (unix ms).
pub fn pause_times(conn: &Connection) -> rusqlite::Result<Vec<i64>> {
    ensure(conn)?;
    let mut stmt = conn.prepare("SELECT at FROM rec_pauses ORDER BY at")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// GET /api/junk: sessions that look like tests, newest first.
async fn junk_json(State(app): State<Shared>) -> Result<Json<Vec<Suspect>>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let read = || -> rusqlite::Result<_> {
            let (laps, ex) = store::player_laps_with_excluded(&conn)?;
            races::ensure(&conn)?;
            let races = races::list(&conn, 100_000)?;
            let pauses = pause_times(&conn)?;
            Ok(suspects(&laps, &ex, &races, &pauses, now_ms()))
        };
        read().map(Json).map_err(|e| {
            eprintln!("laptrace-server: junk sessions failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/junk", get(junk_json))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;
    const T0: i64 = 1_700_000_000_000;
    const LATER: i64 = T0 + 24 * 60 * MIN;

    fn lap(id: i64, end_min: i64, kind: &str, valid: bool) -> PlayerLap {
        PlayerLap {
            id,
            game: "ac".into(),
            track: "monza".into(),
            layout: "".into(),
            car: "gt3".into(),
            lap_number: id as i32,
            lap_ms: 60_000,
            sector_ms: vec![],
            valid,
            kind: kind.into(),
            invalid_reason: None,
            track_length_m: 5800.0,
            recorded_at: T0 + end_min * MIN,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn timed(id: i64, end_min: i64) -> PlayerLap {
        lap(id, end_min, "timed", true)
    }

    fn one(laps: &[PlayerLap], ctx: &Context) -> Vec<Reason> {
        let refs: Vec<&PlayerLap> = laps.iter().collect();
        reasons(&refs, ctx)
    }

    #[test]
    fn a_normal_session_is_fine() {
        let laps = vec![lap(1, 1, "outlap", true), timed(2, 2), timed(3, 3), timed(4, 4), lap(5, 5, "partial", false)];
        assert_eq!(one(&laps, &Context::default()), vec![]);
    }

    #[test]
    fn few_timed_laps_and_no_valid_lap() {
        let laps = vec![lap(1, 1, "outlap", true), lap(2, 2, "timed", false)];
        assert_eq!(one(&laps, &Context::default()), vec![Reason::NoValidLap, Reason::FewTimedLaps { timed: 1 }]);
        let laps = vec![lap(1, 1, "outlap", true), timed(2, 2), timed(3, 3)];
        assert_eq!(one(&laps, &Context::default()), vec![Reason::FewTimedLaps { timed: 2 }]);
        let laps = vec![lap(1, 1, "outlap", true), lap(2, 2, "partial", false)];
        assert_eq!(one(&laps, &Context::default()), vec![Reason::FewTimedLaps { timed: 0 }], "not also \"no valid lap\"");
    }

    #[test]
    fn mostly_out_or_partial_laps() {
        let mut laps: Vec<PlayerLap> = (1..=3).map(|i| timed(i, i)).collect();
        laps.extend((4..=7).map(|i| lap(i, i, if i % 2 == 0 { "outlap" } else { "partial" }, false)));
        assert_eq!(one(&laps, &Context::default()), vec![Reason::MostlyOutLaps { other: 4, total: 7 }]);
        laps.pop(); // 3 timed, 3 other: not "mostly"
        assert_eq!(one(&laps, &Context::default()), vec![]);
    }

    #[test]
    fn race_left_early_and_pause_count_on_their_own() {
        let laps: Vec<PlayerLap> = (1..=5).map(|i| timed(i, i)).collect();
        let ctx = Context { race_left_early: true, paused_part_way: true, holds_pb: false };
        assert_eq!(one(&laps, &ctx), vec![Reason::RaceLeftEarly, Reason::RecordingPaused]);
    }

    #[test]
    fn a_session_holding_the_pb_is_never_suggested() {
        let laps = vec![timed(1, 1)];
        assert_eq!(one(&laps, &Context { holds_pb: true, ..Context::default() }), vec![]);
    }

    #[test]
    fn reasons_read_as_plain_words() {
        assert_eq!(Reason::FewTimedLaps { timed: 1 }.text(), "only 1 timed lap");
        assert_eq!(Reason::FewTimedLaps { timed: 0 }.text(), "no timed lap");
        assert_eq!(Reason::MostlyOutLaps { other: 4, total: 6 }.text(), "4 of 6 laps are out or partial laps");
    }

    #[test]
    fn suspects_skip_excluded_running_and_pb_sessions() {
        let laps = vec![
            // Session A: a proper run with the PB.
            timed(1, 0),
            timed(2, 1),
            timed(3, 2),
            // Session B (30 min later): one slow timed lap.
            timed(10, 40),
            // Session C: two laps, excluded already.
            lap(20, 80, "outlap", true),
            lap(21, 81, "timed", false),
            // Session D: a 2-lap race left early, paused part-way.
            timed(30, 120),
            timed(31, 121),
            timed(32, 122),
            timed(33, 123),
        ];
        let mut laps = laps;
        laps[3].lap_ms = 70_000;
        let ex: HashSet<i64> = [20, 21].into();
        let race = Race { started_at: T0 + 118 * MIN, ended_at: T0 + 123 * MIN, game: "ac".into(), track: "monza".into(), car: "gt3".into(), laps: 4, total_laps: 10, finished: false, ..Race::default() };
        let pauses = vec![T0 + 121 * MIN + 30_000, T0 + 500 * MIN];
        let s = suspects(&laps, &ex, &[race], &pauses, LATER);
        assert_eq!(s.iter().map(|s| s.key).collect::<Vec<_>>(), vec![30, 10], "newest first; A holds the PB, C is excluded");
        assert_eq!(s[0].reasons, vec![Reason::RaceLeftEarly, Reason::RecordingPaused]);
        assert_eq!(s[0].text, "race left early, recording paused part-way");
        assert_eq!(s[1].reasons, vec![Reason::FewTimedLaps { timed: 1 }]);

        // Still driving: session D ended 5 minutes ago.
        let s = suspects(&laps, &ex, &[], &[], T0 + 128 * MIN);
        assert_eq!(s.iter().map(|s| s.key).collect::<Vec<_>>(), vec![10]);
    }

    #[test]
    fn pause_log_round_trips() {
        let conn = store::open(std::path::Path::new(":memory:")).unwrap();
        assert_eq!(pause_times(&conn).unwrap(), Vec::<i64>::new());
        note_pause(&conn, true, 20).unwrap();
        note_pause(&conn, false, 10).unwrap();
        assert_eq!(pause_times(&conn).unwrap(), vec![10, 20]);
    }
}
