//! Moments worth a clip (#305, step 1): personal bests, a new fastest sector,
//! overtakes and positions lost, contacts, off-tracks and spins, close battles
//! and the race finish — each with its time range, and where that range is in
//! the OBS recording (video sync, #247/#258).
//!
//! Where each kind comes from:
//!
//! - **pb**: a counting lap faster than every earlier counting lap of its
//!   game/track/layout/car (the very first lap there is not a PB).
//! - **sector**: on a counting lap that is not a PB, a sector faster than that
//!   sector on every earlier counting lap.
//! - **off** / **spin**: offtrack.rs's incidents (#239/#244) — `off` beyond
//!   track limits, `slow` (a spin, a stop, a big moment); lock-ups and
//!   wheelspin are left out (there are dozens a session). Placed in time from
//!   the lap's own samples.
//! - **overtake** / **lost** / **contact** / **battle**: the race trace, a
//!   small table this module writes once a second during a race: position,
//!   gaps to the cars ahead and behind (CSP cars feed; AC only) and a contact
//!   flag (damage rise, as the race log counts it). A battle is the gap ahead
//!   or behind under `BATTLE_GAP_MS` for at least `BATTLE_MIN_MS`. Races
//!   driven before the trace existed have no overtakes or battles.
//! - **finish**: a race in the race log (#75) that ran to the flag: the line
//!   is the end of the player's lap number `laps` of that race.
//!
//! Times are unix ms; a moment's `video` is the same range in seconds of the
//! recording that holds it (video::find_for_lap, video::video_time_s).

use crate::recorder;
use crate::sessions;
use crate::store::{self, PlayerLap};
use crate::video;
use crate::{offtrack, App, Live, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Gap ahead or behind under this is a battle…
pub const BATTLE_GAP_MS: i64 = 500;
/// …when it lasts at least this long.
pub const BATTLE_MIN_MS: i64 = 15_000;
/// Trace rows further apart than this are not one stretch (pause, pits, a new race).
const TRACE_HOLE_MS: i64 = 3_000;
/// A position held for less than this is timing-line flicker, not a pass.
const FLICKER_MS: i64 = 3_000;
/// A pass is shown with this much before it and after it.
const PASS_BEFORE_MS: i64 = 8_000;
const PASS_AFTER_MS: i64 = 4_000;
/// Incidents: this much before and after.
const INCIDENT_BEFORE_MS: i64 = 5_000;
const INCIDENT_AFTER_MS: i64 = 5_000;
/// The finish: the run to the line and a few seconds after it.
const FINISH_BEFORE_MS: i64 = 20_000;
const FINISH_AFTER_MS: i64 = 8_000;
/// Damage rise in one zone that counts as a contact (races.rs's figure).
const CONTACT_DAMAGE: f32 = 1.0;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS race_trace (
    at_ms         INTEGER NOT NULL,   -- unix ms
    position      INTEGER NOT NULL,
    field_size    INTEGER NOT NULL DEFAULT 0,
    laps          INTEGER NOT NULL DEFAULT 0,
    gap_ahead_ms  INTEGER,            -- NULL when the game does not say
    gap_behind_ms INTEGER,
    ahead         TEXT,
    behind        TEXT,
    contact       INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS race_trace_at ON race_trace (at_ms);
";

pub fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)
}

// ------------------------------------------------------------------ race trace (live)

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TraceRow {
    pub at_ms: i64,
    pub position: i32,
    pub field_size: i32,
    pub laps: i32,
    pub gap_ahead_ms: Option<i64>,
    pub gap_behind_ms: Option<i64>,
    pub ahead: Option<String>,
    pub behind: Option<String>,
    pub contact: bool,
}

#[derive(Default)]
struct TraceState {
    last_write: Option<Instant>,
    last_position: i32,
    dmg_base: Option<[f32; 5]>,
}

static TRACE: Mutex<Option<TraceState>> = Mutex::new(None);
static TRACE_TX: OnceLock<Mutex<mpsc::Sender<TraceRow>>> = OnceLock::new();

fn trace_tx(db: &Path) -> mpsc::Sender<TraceRow> {
    TRACE_TX
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<TraceRow>();
            let db = db.to_path_buf();
            std::thread::spawn(move || {
                let Ok(conn) = store::open(&db) else { return };
                let _ = conn.busy_timeout(Duration::from_secs(5));
                if ensure(&conn).is_err() {
                    return;
                }
                for r in rx {
                    if let Err(e) = insert_trace(&conn, &r) {
                        eprintln!("laptrace-server: race trace: {e}");
                    }
                }
            });
            Mutex::new(tx)
        })
        .lock()
        .unwrap()
        .clone()
}

pub fn insert_trace(conn: &Connection, r: &TraceRow) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO race_trace (at_ms, position, field_size, laps, gap_ahead_ms, gap_behind_ms, ahead, behind, contact)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![r.at_ms, r.position, r.field_size, r.laps, r.gap_ahead_ms, r.gap_behind_ms, r.ahead, r.behind, r.contact as i64],
    )?;
    Ok(())
}

pub fn trace_between(conn: &Connection, from_ms: i64, to_ms: i64) -> rusqlite::Result<Vec<TraceRow>> {
    ensure(conn)?;
    conn.prepare(
        "SELECT at_ms, position, field_size, laps, gap_ahead_ms, gap_behind_ms, ahead, behind, contact
           FROM race_trace WHERE at_ms BETWEEN ?1 AND ?2 ORDER BY at_ms",
    )?
    .query_map(params![from_ms, to_ms], |r| {
        Ok(TraceRow {
            at_ms: r.get(0)?,
            position: r.get(1)?,
            field_size: r.get(2)?,
            laps: r.get(3)?,
            gap_ahead_ms: r.get(4)?,
            gap_behind_ms: r.get(5)?,
            ahead: r.get(6)?,
            behind: r.get(7)?,
            contact: r.get::<_, i64>(8)? != 0,
        })
    })?
    .collect()
}

/// Hook for every cars/graphics page (beside races::on_frame): during a race,
/// one trace row a second, and at once when the position changes or the car
/// is hit.
pub fn on_frame(l: &Live, app: &App) {
    let Some(o) = crate::races::obs(l) else { return };
    let mut guard = TRACE.lock().unwrap();
    let st = guard.get_or_insert_with(TraceState::default);
    if !o.race || !o.live || o.position <= 0 {
        if !o.race {
            *st = TraceState::default();
        }
        return;
    }
    let base = st.dmg_base.get_or_insert(o.damage);
    let mut contact = false;
    for i in 0..5 {
        if o.damage[i] < base[i] {
            base[i] = o.damage[i];
        } else if o.damage[i] - base[i] >= CONTACT_DAMAGE {
            contact = true;
        }
    }
    if contact {
        *base = o.damage;
    }
    let due = st.last_write.is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
    if !(due || contact || o.position != st.last_position) {
        return;
    }
    st.last_write = Some(Instant::now());
    st.last_position = o.position;
    drop(guard);
    let mut row = TraceRow { at_ms: o.now_ms, position: o.position, field_size: o.field_size, laps: o.laps, contact, ..Default::default() };
    let fresh = l.cars_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
    if let Some(c) = l.cars.as_ref().filter(|_| fresh) {
        if let Some(i) = c.cars.iter().position(|x| x.index as i32 == c.player) {
            if i > 0 {
                row.gap_ahead_ms = c.cars[i].gap_ahead_s.map(|g| (g * 1000.0).round() as i64);
                row.ahead = Some(c.cars[i - 1].name.clone());
            }
            if let Some(b) = c.cars.get(i + 1) {
                row.gap_behind_ms = b.gap_ahead_s.map(|g| (g * 1000.0).round() as i64);
                row.behind = Some(b.name.clone());
            }
        }
    }
    let _ = trace_tx(&app.db_path).send(row);
}

// ------------------------------------------------------------------ moments (pure, tested)

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct VideoSpan {
    pub recording_id: i64,
    /// Seconds into the file.
    pub start_s: f64,
    pub end_s: f64,
    /// The file's length, seconds (0 = unknown).
    pub duration_s: f64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Moment {
    /// Stable within a session: kind and start, e.g. "pb-1796058661817".
    pub id: String,
    /// pb, sector, overtake, lost, contact, off, spin, battle, finish, lap.
    pub kind: &'static str,
    pub title: String,
    pub detail: String,
    pub lap_id: Option<i64>,
    pub lap_number: Option<i32>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub video: Option<VideoSpan>,
}

fn moment(kind: &'static str, title: String, detail: String, lap: Option<&PlayerLap>, start_ms: i64, end_ms: i64) -> Moment {
    Moment { id: format!("{kind}-{start_ms}"), kind, title, detail, lap_id: lap.map(|l| l.id), lap_number: lap.map(|l| l.lap_number), start_ms, end_ms, video: None }
}

pub fn lap_start(l: &PlayerLap) -> i64 {
    l.recorded_at - l.lap_ms as i64
}

pub fn fmt_ms(ms: i64) -> String {
    let m = ms / 60_000;
    let s = (ms % 60_000) as f64 / 1000.0;
    if m > 0 { format!("{m}:{s:06.3}") } else { format!("{s:.3}") }
}

/// PBs and fastest sectors on `session` laps, against every earlier counting
/// lap of the same combo in `combo` (all the player's laps of it, any order).
pub fn bests(session: &[&PlayerLap], combo: &[&PlayerLap]) -> Vec<Moment> {
    let mut earlier: Vec<&PlayerLap> = combo.iter().copied().filter(|l| l.counts()).collect();
    earlier.sort_by_key(|l| (l.recorded_at, l.id));
    let mut out = Vec::new();
    for l in session.iter().filter(|l| l.counts()) {
        let before: Vec<&PlayerLap> = earlier.iter().copied().filter(|e| (e.recorded_at, e.id) < (l.recorded_at, l.id)).collect();
        if before.is_empty() {
            continue;
        }
        let prev_best = before.iter().map(|e| e.lap_ms).min().unwrap();
        let start = lap_start(l);
        if l.lap_ms < prev_best {
            let d = fmt_ms((prev_best - l.lap_ms) as i64);
            out.push(moment("pb", format!("Personal best {}", fmt_ms(l.lap_ms as i64)), format!("Lap {}, {d} s quicker", l.lap_number), Some(l), start, l.recorded_at));
            continue;
        }
        let mut at = start;
        for (i, &s) in l.sector_ms.iter().enumerate() {
            let prev = before.iter().filter(|e| e.sector_ms.len() == l.sector_ms.len()).filter_map(|e| e.sector_ms.get(i).copied()).filter(|&v| v > 0).min();
            if let Some(p) = prev.filter(|&p| s > 0 && s < p) {
                out.push(moment("sector", format!("Fastest sector {}", i + 1), format!("Lap {}, {} ({} s quicker)", l.lap_number, fmt_ms(s as i64), fmt_ms((p - s) as i64)), Some(l), at, at + s as i64));
            }
            at += s.max(0) as i64;
        }
    }
    out
}

/// Positions held for less than `FLICKER_MS` are dropped (timing-line noise),
/// then every change is a pass: (at, from, to, rival passed or passed by).
pub fn position_changes(rows: &[TraceRow]) -> Vec<(i64, i32, i32, Option<String>)> {
    // Runs of one position: (start, end, position, row index of the start).
    let mut runs: Vec<(i64, i64, i32, usize)> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        match runs.last_mut() {
            Some(last) if last.2 == r.position && r.at_ms - last.1 <= TRACE_HOLE_MS => last.1 = r.at_ms,
            _ => runs.push((r.at_ms, r.at_ms, r.position, i)),
        }
    }
    // Keep runs that last; the last run is kept whatever its length (the race ended in it).
    let n = runs.len();
    let kept: Vec<_> = runs.into_iter().enumerate().filter(|(i, r)| *i + 1 == n || r.1 - r.0 >= FLICKER_MS || *i == 0).map(|(_, r)| r).collect();
    let mut out = Vec::new();
    for w in kept.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a.2 == b.2 || b.0 - a.1 > TRACE_HOLE_MS * 10 {
            continue; // the same place after flicker, or a different race
        }
        // Who: when gaining, the car that was ahead just before; when losing, the car now ahead.
        let who = if b.2 < a.2 { rows[..b.3].iter().rev().find_map(|r| r.ahead.clone()) } else { rows[b.3..].iter().find_map(|r| r.ahead.clone()) };
        out.push((b.0, a.2, b.2, who));
    }
    out
}

/// Stretches with the gap ahead or behind under `BATTLE_GAP_MS` for at least
/// `BATTLE_MIN_MS`: (start, end, closest gap, rival).
pub fn battles(rows: &[TraceRow]) -> Vec<(i64, i64, i64, Option<String>)> {
    let close = |r: &TraceRow| -> Option<(i64, Option<String>)> {
        // 0 is not side by side: cars.rs clamps a car physically ahead of its place to 0.
        let near = |g: &i64| *g > 0 && *g < BATTLE_GAP_MS;
        let a = r.gap_ahead_ms.filter(near).map(|g| (g, r.ahead.clone()));
        let b = r.gap_behind_ms.filter(near).map(|g| (g, r.behind.clone()));
        match (a, b) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (a, b) => a.or(b),
        }
    };
    let mut out = Vec::new();
    let mut cur: Option<(i64, i64, i64, HashMap<String, usize>)> = None;
    let flush = |c: Option<(i64, i64, i64, HashMap<String, usize>)>, out: &mut Vec<(i64, i64, i64, Option<String>)>| {
        if let Some((s, e, g, names)) = c {
            if e - s >= BATTLE_MIN_MS {
                let who = names.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|(n, _)| n);
                out.push((s, e, g, who));
            }
        }
    };
    for r in rows {
        match close(r) {
            Some((g, who)) => {
                let cont = cur.as_ref().is_some_and(|c| r.at_ms - c.1 <= TRACE_HOLE_MS);
                if !cont {
                    flush(cur.take(), &mut out);
                    cur = Some((r.at_ms, r.at_ms, g, HashMap::new()));
                }
                let c = cur.as_mut().unwrap();
                c.1 = r.at_ms;
                c.2 = c.2.min(g);
                if let Some(n) = who {
                    *c.3.entry(n).or_default() += 1;
                }
            }
            None => flush(cur.take(), &mut out),
        }
    }
    flush(cur, &mut out);
    out
}

/// Overtakes, positions lost, contacts and battles from the race trace.
pub fn race_moments(rows: &[TraceRow], laps: &[&PlayerLap]) -> Vec<Moment> {
    let lap_at = |t: i64| laps.iter().copied().find(|l| lap_start(l) <= t && t <= l.recorded_at);
    let mut out = Vec::new();
    for (at, from, to, who) in position_changes(rows) {
        let vs = who.map(|w| format!(" — {w}")).unwrap_or_default();
        let (kind, title) = if to < from { ("overtake", format!("Overtake for P{to}")) } else { ("lost", format!("Lost P{from}")) };
        out.push(moment(kind, title, format!("P{from} → P{to}{vs}"), lap_at(at), at - PASS_BEFORE_MS, at + PASS_AFTER_MS));
    }
    let mut last_contact: Option<i64> = None;
    for r in rows.iter().filter(|r| r.contact) {
        if last_contact.is_some_and(|t| r.at_ms - t < 5_000) {
            continue;
        }
        last_contact = Some(r.at_ms);
        out.push(moment("contact", "Contact".into(), format!("P{}", r.position), lap_at(r.at_ms), r.at_ms - INCIDENT_BEFORE_MS, r.at_ms + INCIDENT_AFTER_MS));
    }
    for (s, e, g, who) in battles(rows) {
        let vs = who.map(|w| format!(" with {w}")).unwrap_or_default();
        out.push(moment("battle", format!("Close battle{vs}"), format!("{} s, closest {} s", (e - s) / 1000, fmt_ms(g)), lap_at(s), s, e));
    }
    out
}

/// Time into a lap (ms) at lap fraction `pos`, from the lap's samples.
pub fn time_at_pos(t_ms: &[f32], pos: &[f32], p: f32) -> Option<i64> {
    let i = pos.iter().position(|&x| x >= p).or_else(|| (!pos.is_empty()).then(|| pos.len() - 1))?;
    t_ms.get(i).map(|&t| t as i64)
}

/// The finish line: the end of the player's `laps`-th lap that ended inside
/// the race (else the last one), with the result.
pub fn finish_moment(race: &crate::races::Race, laps: &[&PlayerLap]) -> Option<Moment> {
    if !race.finished {
        return None;
    }
    let mut inside: Vec<&PlayerLap> = laps.iter().copied().filter(|l| l.recorded_at >= race.started_at && l.recorded_at <= race.ended_at + 5_000).collect();
    inside.sort_by_key(|l| l.recorded_at);
    let line = inside.get((race.laps as usize).saturating_sub(1)).or(inside.last()).copied();
    let at = line.map_or(race.ended_at, |l| l.recorded_at);
    let pos = race.finish_position.map(|p| format!("P{p}")).unwrap_or_else(|| "Finish".into());
    let from = race.start_position.map(|p| format!("from P{p}, ")).unwrap_or_default();
    Some(moment("finish", format!("Finish {pos}"), format!("{from}{} laps", race.laps), line, at - FINISH_BEFORE_MS, at + FINISH_AFTER_MS))
}

/// Where each moment is in the recordings, when one holds it.
pub fn place_on_video(moments: &mut [Moment], recs: &[video::Recording]) {
    for m in moments {
        m.video = video::find_for_lap(recs, m.start_ms, m.end_ms).map(|r| {
            let dur = r.duration_ms.unwrap_or(0) as f64 / 1000.0;
            let clamp = |t: f64| if dur > 0.0 { t.clamp(0.0, dur) } else { t.max(0.0) };
            VideoSpan { recording_id: r.id, start_s: clamp(video::video_time_s(r, m.start_ms)), end_s: clamp(video::video_time_s(r, m.end_ms)), duration_s: dur }
        });
    }
}

// ------------------------------------------------------------------ from the database

#[derive(Debug, Serialize)]
pub struct MomentsReport {
    /// Session key (its first lap's id).
    pub session: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Rows of race trace in the session: 0 = no overtakes or battles can be known.
    pub trace_rows: usize,
    pub moments: Vec<Moment>,
}

fn same_combo(a: &PlayerLap, b: &PlayerLap) -> bool {
    a.combo() == b.combo()
}

/// Every moment of the session whose key is `key`, oldest first.
pub fn for_session(conn: &Connection, ac_root: &Path, db_path: &Path, key: i64) -> rusqlite::Result<Option<MomentsReport>> {
    let (all, _) = store::player_laps_with_excluded(conn)?;
    let groups = sessions::group_sessions(&all, sessions::SESSION_GAP_MS);
    let Some(laps) = groups.into_iter().find(|s| s.first().is_some_and(|l| l.id == key)) else { return Ok(None) };
    let first = laps[0];
    let (start_ms, end_ms) = (lap_start(first), laps.last().unwrap().recorded_at);
    let combo: Vec<&PlayerLap> = all.iter().filter(|l| same_combo(l, first)).collect();
    let mut out = bests(&laps, &combo);

    // Off-tracks and spins: offtrack.rs's incidents on this session's laps.
    let q = offtrack::ReportQuery { game: first.game.clone(), track: first.track.clone(), layout: first.layout.clone(), car: first.car.clone() };
    if let Some(rep) = offtrack::report(conn, ac_root, db_path, &q)? {
        out.extend(incident_moments(conn, &rep.incidents, &laps)?);
    }

    // Race log: finishes; race trace: passes, contacts, battles.
    crate::races::ensure(conn)?;
    for r in crate::races::list(conn, 10_000)? {
        if r.ended_at < start_ms || r.started_at > end_ms || (r.game.as_str(), r.track.as_str(), r.car.as_str()) != (first.game.as_str(), first.track.as_str(), first.car.as_str()) {
            continue;
        }
        out.extend(finish_moment(&r, &laps));
    }
    let trace = trace_between(conn, start_ms - 60_000, end_ms + 60_000)?;
    out.extend(race_moments(&trace, &laps));

    out.sort_by_key(|m| (m.start_ms, m.kind));
    video::create_table(conn)?;
    place_on_video(&mut out, &video::list(conn)?);
    Ok(Some(MomentsReport { session: key, game: first.game.clone(), track: first.track.clone(), layout: first.layout.clone(), car: first.car.clone(), start_ms, end_ms, trace_rows: trace.len(), moments: out }))
}

fn incident_moments(conn: &Connection, incidents: &[offtrack::Incident], laps: &[&PlayerLap]) -> rusqlite::Result<Vec<Moment>> {
    let mut out: Vec<Moment> = Vec::new();
    let mut cols_of: HashMap<i64, Vec<Vec<f32>>> = HashMap::new();
    for i in incidents.iter().filter(|i| matches!(i.kind, "off" | "slow")) {
        let Some(l) = laps.iter().copied().find(|l| l.id == i.lap_id) else { continue };
        if !cols_of.contains_key(&l.id) {
            let blob: Vec<u8> = conn.query_row("SELECT samples FROM laps WHERE id = ?1", [l.id], |r| r.get(0))?;
            cols_of.insert(l.id, recorder::decode_columns(&blob));
        }
        let cols = &cols_of[&l.id];
        let Some(t) = time_at_pos(&cols[0], &cols[1], i.pos) else { continue };
        let at = lap_start(l) + t;
        let (kind, title) = if i.kind == "off" { ("off", "Off track") } else { ("spin", "Spin or big moment") };
        let corner = i.corner.map(|c| format!(" at T{c}")).unwrap_or_default();
        let end = at + i.duration_ms as i64 + INCIDENT_AFTER_MS;
        // One moment per few seconds: a spin is often an off too.
        if let Some(prev) = out.last_mut().filter(|p| p.lap_id == Some(l.id) && at - (p.start_ms + INCIDENT_BEFORE_MS) < 3_000) {
            prev.end_ms = prev.end_ms.max(end);
            if kind == "spin" && prev.kind != "spin" {
                prev.kind = "spin";
                prev.id = format!("spin-{}", prev.start_ms);
                prev.title = title.into();
            }
            continue;
        }
        out.push(moment(kind, format!("{title}{corner}"), format!("Lap {}, {:.0} km/h", l.lap_number, i.speed_kmh), Some(l), at - INCIDENT_BEFORE_MS, end));
    }
    Ok(out)
}

/// The moments of one lap: the lap itself first, then those that overlap it.
pub fn for_lap(conn: &Connection, ac_root: &Path, db_path: &Path, lap_id: i64) -> rusqlite::Result<Option<MomentsReport>> {
    let (all, _) = store::player_laps_with_excluded(conn)?;
    let groups = sessions::group_sessions(&all, sessions::SESSION_GAP_MS);
    let Some(s) = groups.iter().find(|s| s.iter().any(|l| l.id == lap_id)) else { return Ok(None) };
    let key = s[0].id;
    let lap = *s.iter().find(|l| l.id == lap_id).unwrap();
    let Some(mut rep) = for_session(conn, ac_root, db_path, key)? else { return Ok(None) };
    let (a, b) = (lap_start(lap), lap.recorded_at);
    rep.moments.retain(|m| m.end_ms > a && m.start_ms < b);
    let valid = if lap.valid { "" } else { " (invalid)" };
    let mut whole = vec![moment("lap", format!("Lap {}", lap.lap_number), format!("{}{valid}", fmt_ms(lap.lap_ms as i64)), Some(lap), a, b)];
    place_on_video(&mut whole, &video::list(conn)?);
    whole.append(&mut rep.moments);
    rep.moments = whole;
    Ok(Some(rep))
}

// ------------------------------------------------------------------ HTTP

#[derive(Deserialize)]
pub struct MomentsQuery {
    pub session: Option<i64>,
    pub lap: Option<i64>,
}

/// GET /api/moments?session=KEY or ?lap=ID.
pub async fn json(State(app): State<Shared>, Query(q): Query<MomentsQuery>) -> Result<Json<MomentsReport>, (StatusCode, String)> {
    let (root, db) = (app.ac_root.clone(), app.db_path.clone());
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&db).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let rep = match (q.session, q.lap) {
            (Some(s), _) => for_session(&conn, &root, &db, s),
            (None, Some(l)) => for_lap(&conn, &root, &db, l),
            _ => return Err((StatusCode::BAD_REQUEST, "give session= or lap=".into())),
        };
        rep.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map(Json).ok_or((StatusCode::NOT_FOUND, "no such session or lap".into()))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap(id: i64, end_s: i64, ms: i32, sectors: [i32; 3], valid: bool) -> PlayerLap {
        PlayerLap {
            id,
            game: "ac".into(),
            track: "monza".into(),
            layout: String::new(),
            car: "gt3".into(),
            lap_number: id as i32,
            lap_ms: ms,
            sector_ms: sectors.to_vec(),
            valid,
            kind: "timed".into(),
            invalid_reason: None,
            track_length_m: 5000.0,
            recorded_at: end_s * 1000,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn row(at_s: i64, pos: i32, ahead_ms: Option<i64>, behind_ms: Option<i64>) -> TraceRow {
        TraceRow { at_ms: at_s * 1000, position: pos, field_size: 8, gap_ahead_ms: ahead_ms, gap_behind_ms: behind_ms, ahead: Some(format!("car{}", pos - 1)), behind: Some(format!("car{}", pos + 1)), ..Default::default() }
    }

    #[test]
    fn pbs_need_an_earlier_lap_and_sectors_skip_pb_laps() {
        let old = lap(1, 100, 100_000, [30_000, 40_000, 30_000], true);
        let s1 = lap(2, 200, 99_000, [29_000, 40_500, 29_500], true); // PB
        let s2 = lap(3, 300, 99_500, [29_500, 39_000, 31_000], true); // S2 best, not a PB
        let inv = lap(4, 400, 90_000, [20_000, 40_000, 30_000], false); // invalid: nothing
        let combo = [&old, &s1, &s2, &inv];
        let m = bests(&[&old, &s1, &s2, &inv], &combo);
        let kinds: Vec<(&str, Option<i64>)> = m.iter().map(|m| (m.kind, m.lap_id)).collect();
        assert_eq!(kinds, vec![("pb", Some(2)), ("sector", Some(3))]);
        assert_eq!((m[0].start_ms, m[0].end_ms), (101_000, 200_000));
        // S2 of lap 3 runs from 29.5 s to 68.5 s into the lap.
        assert_eq!((m[1].start_ms, m[1].end_ms), (300_000 - 99_500 + 29_500, 300_000 - 99_500 + 68_500));
        assert_eq!(m[1].title, "Fastest sector 2");
    }

    #[test]
    fn passes_ignore_flicker_and_name_the_rival() {
        let mut rows: Vec<TraceRow> = (0..10).map(|s| row(s, 5, Some(800), None)).collect();
        rows.push(row(10, 4, None, Some(300))); // one second at P4: flicker
        rows.extend((11..20).map(|s| row(s, 5, Some(400), None)));
        rows.extend((20..30).map(|s| row(s, 4, Some(2000), Some(600)))); // a real pass
        rows.extend((30..40).map(|s| row(s, 5, None, None))); // and lost again
        let p = position_changes(&rows);
        assert_eq!(p.iter().map(|x| (x.0 / 1000, x.1, x.2)).collect::<Vec<_>>(), vec![(20, 5, 4), (30, 4, 5)]);
        assert_eq!(p[0].3.as_deref(), Some("car4"), "passed the car that was ahead");
        let m = race_moments(&rows, &[]);
        assert_eq!(m.iter().map(|m| m.kind).collect::<Vec<_>>(), vec!["overtake", "lost"]);
        assert_eq!(m[0].title, "Overtake for P4");
        assert_eq!((m[0].start_ms, m[0].end_ms), (12_000, 24_000));
    }

    #[test]
    fn battles_last_long_enough_and_holes_split_them() {
        let mut rows: Vec<TraceRow> = (0..20).map(|s| row(s, 3, Some(450 - s), None)).collect(); // 19 s close
        rows.extend((20..25).map(|s| row(s, 3, Some(900), None)));
        rows.extend((25..35).map(|s| row(s, 3, None, Some(300)))); // 9 s: too short
        rows.extend((60..80).map(|s| row(s, 3, None, Some(200)))); // after a hole: its own, 19 s
        rows.extend((90..120).map(|s| row(s, 3, Some(0), None))); // 0 = unknown, not a battle
        let b = battles(&rows);
        assert_eq!(b.iter().map(|x| (x.0 / 1000, x.1 / 1000, x.2)).collect::<Vec<_>>(), vec![(0, 19, 431), (60, 79, 200)]);
        assert_eq!(b[0].3.as_deref(), Some("car2"));
        assert_eq!(b[1].3.as_deref(), Some("car4"));
    }

    #[test]
    fn contacts_are_one_per_few_seconds() {
        let mut rows: Vec<TraceRow> = (0..20).map(|s| row(s, 3, None, None)).collect();
        rows[5].contact = true;
        rows[6].contact = true;
        rows[15].contact = true;
        let m = race_moments(&rows, &[]);
        assert_eq!(m.iter().filter(|m| m.kind == "contact").map(|m| m.start_ms + INCIDENT_BEFORE_MS).collect::<Vec<_>>(), vec![5_000, 15_000]);
    }

    #[test]
    fn finish_is_the_end_of_the_last_race_lap() {
        let l1 = lap(1, 100, 60_000, [20_000; 3], true);
        let l2 = lap(2, 160, 60_000, [20_000; 3], true);
        let cool = lap(3, 220, 60_000, [20_000; 3], true); // cool-down lap still in the race span
        let r = crate::races::Race { started_at: 35_000, ended_at: 225_000, laps: 2, finished: true, start_position: Some(6), finish_position: Some(3), ..Default::default() };
        let m = finish_moment(&r, &[&l1, &l2, &cool]).unwrap();
        assert_eq!((m.kind, m.lap_id, m.start_ms, m.end_ms), ("finish", Some(2), 160_000 - FINISH_BEFORE_MS, 160_000 + FINISH_AFTER_MS));
        assert_eq!(m.title, "Finish P3");
        assert!(finish_moment(&crate::races::Race { finished: false, ..r }, &[&l1]).is_none(), "left early: no finish");
    }

    #[test]
    fn time_at_pos_reads_the_samples() {
        let t = [0.0, 1000.0, 2000.0, 3000.0];
        let p = [0.0, 0.25, 0.5, 0.75];
        assert_eq!(time_at_pos(&t, &p, 0.4), Some(2000));
        assert_eq!(time_at_pos(&t, &p, 0.9), Some(3000));
        assert_eq!(time_at_pos(&[], &[], 0.1), None);
    }

    #[test]
    fn moments_land_in_the_recording_that_holds_them() {
        let rec = video::Recording { id: 7, path: "/v/a.mkv".into(), start_ms: 100_000, duration_ms: Some(600_000), bytes: 1, source: "obs".into(), offset_ms: 250, keep: false };
        let mut m = vec![
            moment("pb", "PB".into(), String::new(), None, 160_000, 250_000),
            moment("pb", "PB".into(), String::new(), None, 900_000, 960_000), // after the recording
        ];
        place_on_video(&mut m, &[rec]);
        let v = m[0].video.as_ref().unwrap();
        assert_eq!((v.recording_id, v.start_s, v.end_s, v.duration_s), (7, 60.25, 150.25, 600.0));
        assert!(m[1].video.is_none());
    }

    #[test]
    fn session_moments_from_a_database() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let ctx = store::Context { game: "ac".into(), track: "monza".into(), layout: "".into(), car: "gt3".into(), driver: "".into(), track_length_m: 5000.0 };
        let mk = |ms: i32| recorder::FinishedLap {
            lap_number: 1,
            lap_ms: ms,
            sector_ms: vec![ms / 3, ms / 3, ms - 2 * (ms / 3)],
            valid: true,
            kind: recorder::LapKind::Timed,
            invalid_reason: None,
            samples: vec![recorder::Sample { speed_kmh: 150.0, ..Default::default() }; 3],
            tyres: None,
            events: None,
            balance: None,
        };
        let none = store::LapSetup::default();
        let a = store::insert_at(&conn, &ctx, &mk(100_000), &none, &store::Owner::player(), 1_000_000).unwrap();
        store::insert_at(&conn, &ctx, &mk(99_000), &none, &store::Owner::player(), 1_100_000).unwrap();
        ensure(&conn).unwrap();
        for s in 0..20 {
            insert_trace(&conn, &TraceRow { at_ms: 1_010_000 + s * 1000, position: if s < 10 { 3 } else { 2 }, gap_ahead_ms: Some(300), ahead: Some("Bob".into()), ..Default::default() }).unwrap();
        }
        let rep = for_session(&conn, Path::new("/nonexistent"), Path::new(":memory:"), a).unwrap().unwrap();
        let kinds: Vec<&str> = rep.moments.iter().map(|m| m.kind).collect();
        assert!(kinds.contains(&"pb") && kinds.contains(&"overtake") && kinds.contains(&"battle"), "{kinds:?}");
        assert_eq!(rep.trace_rows, 20);
        let lap = for_lap(&conn, Path::new("/nonexistent"), Path::new(":memory:"), a).unwrap().unwrap();
        assert_eq!(lap.moments[0].kind, "lap");
    }
}
