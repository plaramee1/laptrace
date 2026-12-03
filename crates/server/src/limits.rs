//! Track limits explained (#69).
//!
//! Every excursion beyond the limit (more than `MAX_TYRES_OUT` wheels off) is
//! kept with the lap as a `lockups::WheelEvent` of kind `off` in the laps
//! table's `events` column, `wheel` holding how many wheels were out. Games
//! that publish no tyres-out count (EVO, ACC) get one event where their own
//! lap-invalid flag went down, with `wheel` 0.
//!
//! Laps stored before this existed still carry the tyres-out count in their
//! samples, so `lap_offs` rebuilds their excursions from those.
//!
//! Also here: the per-session "Track limits" report (cuts per corner, corner =
//! nearest apex of the session's best lap) and the coach's call when the same
//! corner is cut again.

use crate::engineer::Chattiness;
use crate::lockups::{self, Kind, LapWheels, WheelEvent};
use crate::practice::Say;
use crate::recorder::{self, Frame};
use crate::sessions;
use crate::store::{self, PlayerLap};
use crate::Shared;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::Json;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

/// AC lets two wheels leave the track; more than that is a cut (as recorder.rs).
pub const MAX_TYRES_OUT: i32 = 2;
/// Back inside the limits this long ends an excursion (kerb hops merge).
const GAP_MS: i32 = 250;

/// What the tracker reads from one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Reading {
    pub t_ms: i32,
    pub pos: f32,
    pub speed_kmh: f32,
    pub tyres_out: i32,
    /// The game's verdict on the lap in progress, when it publishes one.
    pub game_valid: Option<bool>,
    pub x: f32,
    pub z: f32,
}

impl Reading {
    pub fn of(g: &Frame) -> Self {
        Reading { t_ms: g.current_ms, pos: g.norm_pos, speed_kmh: g.speed_kmh, tyres_out: g.tyres_out, game_valid: g.game_valid, x: g.coords[0], z: g.coords[2] }
    }
}

#[derive(Clone, Copy, Debug)]
struct Open {
    start_t: i32,
    last_t: i32,
    pos: f32,
    speed_kmh: f32,
    x: f32,
    z: f32,
    wheels: i32,
}

impl Open {
    fn close(&self) -> WheelEvent {
        WheelEvent {
            pos: self.pos,
            wheel: self.wheels.clamp(0, 4) as u8,
            kind: Kind::Off,
            speed_kmh: self.speed_kmh,
            duration_ms: (self.last_t - self.start_t).max(0) as u32,
            x: self.x,
            z: self.z,
        }
    }
}

/// Finds excursions frame by frame. Runs across laps; the recorder keeps what
/// it returns with the lap in progress.
#[derive(Clone, Debug, Default)]
pub struct Tracker {
    open: Option<Open>,
    last_t: Option<i32>,
    /// The game has reported a wheel off at least once: it publishes the count,
    /// so its lap-invalid flag is not needed.
    counts_tyres: bool,
    prev_valid: Option<bool>,
}

impl Tracker {
    /// End the excursion in progress (menu, replay, lap timer jumped back).
    pub fn flush(&mut self) -> Vec<WheelEvent> {
        self.last_t = None;
        self.prev_valid = None;
        self.open.take().map(|o| o.close()).into_iter().collect()
    }

    /// Feed one frame; returns the excursions that ended on it. A timer that
    /// went back (the line, a reset) ends the one in progress first, so a cut
    /// into the last corner stays with the lap it happened on.
    pub fn feed(&mut self, r: &Reading) -> Vec<WheelEvent> {
        let mut out = Vec::new();
        if self.last_t.is_some_and(|t| r.t_ms + 500 < t) {
            out.extend(self.open.take().map(|o| o.close()));
        }
        self.last_t = Some(r.t_ms);
        self.counts_tyres |= r.tyres_out > 0;
        if r.tyres_out > MAX_TYRES_OUT {
            match &mut self.open {
                Some(o) => {
                    o.last_t = r.t_ms;
                    o.wheels = o.wheels.max(r.tyres_out);
                }
                None => self.open = Some(Open { start_t: r.t_ms, last_t: r.t_ms, pos: r.pos, speed_kmh: r.speed_kmh, x: r.x, z: r.z, wheels: r.tyres_out }),
            }
        } else if self.open.is_some_and(|o| r.t_ms - o.last_t > GAP_MS) {
            out.extend(self.open.take().map(|o| o.close()));
        }
        // No tyres-out count (EVO, ACC): where the game's own flag went down.
        if !self.counts_tyres && self.prev_valid == Some(true) && r.game_valid == Some(false) {
            out.push(WheelEvent { pos: r.pos, wheel: 0, kind: Kind::Off, speed_kmh: r.speed_kmh, duration_ms: 0, x: r.x, z: r.z });
        }
        self.prev_valid = r.game_valid;
        out
    }
}

/// Excursions rebuilt from a stored lap's sample columns (`recorder::FIELDS`).
pub fn from_samples(cols: &[Vec<f32>]) -> Vec<WheelEvent> {
    let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i));
    let (Some(t), Some(pos), Some(speed), Some(x), Some(z), Some(out)) = (col("t_ms"), col("pos"), col("speed_kmh"), col("x"), col("z"), col("tyres_out")) else {
        return Vec::new();
    };
    let mut tr = Tracker::default();
    let mut evs = Vec::new();
    for i in 0..t.len().min(pos.len()).min(speed.len()).min(x.len()).min(z.len()).min(out.len()) {
        evs.extend(tr.feed(&Reading { t_ms: t[i] as i32, pos: pos[i], speed_kmh: speed[i], tyres_out: out[i] as i32, game_valid: None, x: x[i], z: z[i] }));
    }
    evs.extend(tr.flush());
    evs
}

/// A lap's excursions: the stored ones, else rebuilt from its samples.
pub fn lap_offs(stored: Option<&[WheelEvent]>, cols: &[Vec<f32>]) -> Vec<WheelEvent> {
    let kept: Vec<WheelEvent> = stored.unwrap_or_default().iter().filter(|e| e.kind == Kind::Off).cloned().collect();
    if kept.is_empty() { from_samples(cols) } else { kept }
}

/// The corner (1-based) whose apex is nearest `pos`, across the line too.
pub fn nearest_corner(apexes: &[f32], pos: f32) -> Option<u32> {
    let dist = |a: f32| {
        let d = (a - pos).abs();
        d.min(1.0 - d)
    };
    apexes.iter().enumerate().min_by(|(_, a), (_, b)| dist(**a).total_cmp(&dist(**b))).map(|(i, _)| i as u32 + 1)
}

// ---------------------------------------------------------------- session report

/// One corner's cuts over a session.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CornerCuts {
    /// 1-based, the way the engineer counts them.
    pub corner: u32,
    /// Apex: lap position and world position on the reference lap.
    pub pos: f32,
    pub x: f32,
    pub z: f32,
    /// Ids of the laps cut here, in session order.
    pub laps: Vec<i64>,
}

/// One excursion with the lap it is on.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LapOff {
    pub lap_id: i64,
    /// 1-based, in the session's lap list.
    pub lap_index: usize,
    pub corner: Option<u32>,
    #[serde(flatten)]
    pub event: WheelEvent,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionLimits {
    /// Timed laps (valid or not): what "of n laps" counts.
    pub laps: usize,
    /// Lap the corners come from.
    pub ref_lap_id: Option<i64>,
    /// Most-cut first.
    pub corners: Vec<CornerCuts>,
    pub offs: Vec<LapOff>,
}

/// One lap's part in the report.
pub struct LapInput {
    pub id: i64,
    pub timed: bool,
    pub offs: Vec<WheelEvent>,
}

/// The report from the session's laps (in order) and the reference lap's
/// columns (pos, speed, x, z).
#[cfg(test)]
pub fn report(laps: &[LapInput], ref_lap_id: Option<i64>, ref_cols: &[Vec<f32>]) -> SessionLimits {
    report_with(laps, ref_lap_id, ref_cols, None)
}

/// `report`, with the track's shared corner apexes (crate::corners) when known.
pub fn report_with(laps: &[LapInput], ref_lap_id: Option<i64>, ref_cols: &[Vec<f32>], shared: Option<Vec<f32>>) -> SessionLimits {
    let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| ref_cols.get(i)).map(|v| v.as_slice()).unwrap_or(&[]);
    let (pos, speed, xs, zs) = (col("pos"), col("speed_kmh"), col("x"), col("z"));
    let apexes = shared.filter(|a| !a.is_empty()).unwrap_or_else(|| lockups::apexes(speed, pos));
    let at = |p: f32| {
        // World position of the reference lap's sample nearest `p`.
        let i = pos.iter().enumerate().min_by(|a, b| (a.1 - p).abs().total_cmp(&(b.1 - p).abs())).map_or(0, |(i, _)| i);
        (xs.get(i).copied().unwrap_or(0.0), zs.get(i).copied().unwrap_or(0.0))
    };
    let mut corners: Vec<CornerCuts> = Vec::new();
    let mut offs = Vec::new();
    for (i, l) in laps.iter().enumerate() {
        if !l.timed {
            continue;
        }
        for e in &l.offs {
            let corner = nearest_corner(&apexes, e.pos);
            offs.push(LapOff { lap_id: l.id, lap_index: i + 1, corner, event: e.clone() });
            let Some(c) = corner else { continue };
            let entry = match corners.iter_mut().position(|x| x.corner == c) {
                Some(k) => &mut corners[k],
                None => {
                    let p = apexes[c as usize - 1];
                    let (x, z) = at(p);
                    corners.push(CornerCuts { corner: c, pos: p, x, z, laps: Vec::new() });
                    corners.last_mut().unwrap()
                }
            };
            if entry.laps.last() != Some(&l.id) {
                entry.laps.push(l.id);
            }
        }
    }
    corners.sort_by_key(|c| (std::cmp::Reverse(c.laps.len()), c.corner));
    SessionLimits { laps: laps.iter().filter(|l| l.timed).count(), ref_lap_id, corners, offs }
}

/// The lap whose speed trace numbers the corners: the session best, else its
/// fastest timed lap, else its first.
fn ref_lap(s: &[&PlayerLap]) -> Option<i64> {
    sessions::stats(s.iter().copied())
        .best_lap_id
        .or_else(|| s.iter().filter(|l| l.kind == "timed").min_by_key(|l| l.lap_ms).map(|l| l.id))
        .or_else(|| s.first().map(|l| l.id))
}

/// Sample columns and stored events of one lap.
fn lap_data(conn: &Connection, id: i64) -> rusqlite::Result<Option<(Vec<Vec<f32>>, Option<Vec<WheelEvent>>)>> {
    let row: Option<(Vec<u8>, Option<String>)> = conn.query_row("SELECT samples, events FROM laps WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(row.map(|(blob, ev)| (recorder::decode_columns(&blob), ev.and_then(|j| serde_json::from_str(&j).ok()))))
}

fn offs_of(conn: &Connection, id: i64) -> rusqlite::Result<Option<Vec<WheelEvent>>> {
    Ok(lap_data(conn, id)?.map(|(cols, ev)| lap_offs(ev.as_deref(), &cols)))
}

pub(crate) fn session_report(conn: &Connection, key: i64) -> Result<SessionLimits, StatusCode> {
    let err = |e: rusqlite::Error| {
        eprintln!("laptrace-server: track limits: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let all = store::player_laps(conn).map_err(err)?;
    let groups = sessions::group_sessions(&all, sessions::SESSION_GAP_MS);
    let s = groups.iter().find(|s| s[0].id == key).ok_or(StatusCode::NOT_FOUND)?;
    let mut laps = Vec::new();
    for l in s {
        laps.push(LapInput { id: l.id, timed: l.kind == "timed", offs: offs_of(conn, l.id).map_err(err)?.unwrap_or_default() });
    }
    let rid = ref_lap(s);
    let cols = match rid {
        Some(id) => lap_data(conn, id).map_err(err)?.map(|d| d.0).unwrap_or_default(),
        None => Vec::new(),
    };
    let shared = rid.and_then(|id| crate::corners::for_lap(conn, id)).map(|c| c.apexes());
    Ok(report_with(&laps, rid, &cols, shared))
}

async fn with_conn<T: Send + 'static>(app: Shared, f: impl FnOnce(&Connection) -> Result<T, StatusCode> + Send + 'static) -> Result<T, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        f(&conn)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// GET /api/laps/{id}/limits: the lap's excursions (stored, else from its samples).
pub async fn lap_json(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<Vec<WheelEvent>>, StatusCode> {
    with_conn(app, move |c| offs_of(c, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.map(Json).ok_or(StatusCode::NOT_FOUND)).await
}

/// GET /api/sessions/{key}/limits: cuts per corner over a session.
pub async fn session_json(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<SessionLimits>, StatusCode> {
    with_conn(app, move |c| session_report(c, key).map(Json)).await
}

// ---------------------------------------------------------------- engineer

/// The coach's call when a corner is cut again: once per corner per run.
#[derive(Debug, Default)]
pub struct Calls {
    seen: Option<u64>,
    /// Laps cut per corner this run.
    cut: Vec<(u32, u32)>,
    called: Vec<u32>,
}

impl Calls {
    /// Call once per engineer reading with the recorder's latest lap; speaks
    /// only in coach mode, once a new lap has finished.
    pub fn tick(&mut self, lap: Option<&LapWheels>, coaching: bool) -> Vec<Say> {
        let seq = lap.map_or(0, |l| l.seq);
        let first = self.seen.is_none();
        if self.seen == Some(seq) {
            return Vec::new();
        }
        self.seen = Some(seq);
        let Some(lap) = lap.filter(|_| !first) else { return Vec::new() };
        let mut corners: Vec<u32> = lap.events.iter().filter(|e| e.kind == Kind::Off).filter_map(|e| nearest_corner(&lap.apexes, e.pos)).collect();
        corners.sort_unstable();
        corners.dedup();
        let mut out = Vec::new();
        for c in corners {
            let n = match self.cut.iter_mut().find(|x| x.0 == c) {
                Some(x) => {
                    x.1 += 1;
                    x.1
                }
                None => {
                    self.cut.push((c, 1));
                    1
                }
            };
            if n >= 2 && coaching && !self.called.contains(&c) && out.is_empty() {
                self.called.push(c);
                out.push(Say {
                    kind: "limits",
                    high: false,
                    level: Chattiness::Normal,
                    text: format!("Track limits at turn {c} again ({n} laps)"),
                    speech: format!("Track limits at turn {} again. That's {} laps.", crate::engineer::words(c), crate::engineer::words(n)),
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rd(t: i32, out: i32) -> Reading {
        Reading { t_ms: t, pos: t as f32 / 100_000.0, speed_kmh: 120.0, tyres_out: out, game_valid: None, x: t as f32, z: -1.0 }
    }

    #[test]
    fn an_excursion_over_two_wheels_is_one_event() {
        let mut tr = Tracker::default();
        let mut ev = Vec::new();
        for t in (0..3_000).step_by(10) {
            // Two wheels out is allowed; three for 0.4 s with a kerb flicker inside.
            let out = match t {
                850..=880 => 4,
                500..=900 if !(700..=720).contains(&t) => 3,
                300..=2_000 => 2,
                _ => 0,
            };
            ev.extend(tr.feed(&rd(t, out)));
        }
        assert_eq!(ev.len(), 1, "{ev:?}");
        let e = &ev[0];
        assert_eq!((e.kind, e.wheel), (Kind::Off, 4));
        assert_eq!(e.x, 500.0, "starts where the wheels went out");
        assert!((390..=400).contains(&e.duration_ms), "{}", e.duration_ms);
    }

    #[test]
    fn an_excursion_into_the_line_ends_when_the_timer_goes_back() {
        let mut tr = Tracker::default();
        for t in (98_000..99_000).step_by(10) {
            assert!(tr.feed(&rd(t, 3)).is_empty());
        }
        let ev = tr.feed(&rd(5, 0));
        assert_eq!(ev.len(), 1);
        assert!(ev[0].pos > 0.97);
    }

    #[test]
    fn games_without_a_tyres_out_count_use_their_invalid_flag() {
        let mut tr = Tracker::default();
        let mut ev = Vec::new();
        for t in (0..2_000).step_by(10) {
            let mut r = rd(t, 0);
            r.game_valid = Some(t < 1_200);
            ev.extend(tr.feed(&r));
        }
        assert_eq!(ev.len(), 1, "once, where it went down: {ev:?}");
        assert_eq!((ev[0].wheel, ev[0].x), (0, 1_200.0));
        // A game that counts tyres: its flag adds nothing.
        let mut tr = Tracker::default();
        let mut ev = Vec::new();
        for t in (0..2_000).step_by(10) {
            let mut r = rd(t, if (1_000..1_100).contains(&t) { 3 } else { 0 });
            r.game_valid = Some(t < 1_050);
            ev.extend(tr.feed(&r));
        }
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(ev[0].wheel, 3);
    }

    fn cols(n: usize, f: impl Fn(usize) -> (f32, f32)) -> Vec<Vec<f32>> {
        // t_ms, pos, speed_kmh, gas, brake, steer, gear, rpm, x, y, z, tyres_out
        let mut c = vec![Vec::new(); 12];
        for i in 0..n {
            let (speed, out) = f(i);
            let v = [i as f32 * 100.0, i as f32 / n as f32, speed, 0.0, 0.0, 0.0, 3.0, 5000.0, i as f32, 0.0, -(i as f32), out];
            for (k, x) in v.iter().enumerate() {
                c[k].push(*x);
            }
        }
        c
    }

    #[test]
    fn old_laps_are_rebuilt_from_their_samples_and_stored_ones_win() {
        let c = cols(1_000, |i| (150.0, if (400..410).contains(&i) { 3.0 } else { 0.0 }));
        let ev = lap_offs(None, &c);
        assert_eq!(ev.len(), 1);
        assert!((ev[0].pos - 0.4).abs() < 1e-6 && ev[0].wheel == 3, "{ev:?}");
        let stored = WheelEvent { pos: 0.7, wheel: 0, kind: Kind::Off, speed_kmh: 90.0, duration_ms: 0, x: 1.0, z: 2.0 };
        let lock = WheelEvent { kind: Kind::Lock, ..stored.clone() };
        assert_eq!(lap_offs(Some(&[lock.clone(), stored.clone()][..]), &c), vec![stored]);
        assert_eq!(lap_offs(Some(&[lock][..]), &c).len(), 1, "no stored excursions: from the samples");
    }

    #[test]
    fn old_and_new_events_read_back() {
        let old: Vec<WheelEvent> = serde_json::from_str(r#"[{"pos":0.4,"wheel":1,"kind":"lock","speed_kmh":180,"duration_ms":200,"x":1,"z":2}]"#).unwrap();
        assert_eq!(old[0].kind, Kind::Lock);
        let off = WheelEvent { pos: 0.5, wheel: 3, kind: Kind::Off, speed_kmh: 100.0, duration_ms: 400, x: 0.0, z: 0.0 };
        let j = serde_json::to_string(&vec![off.clone()]).unwrap();
        assert!(j.contains(r#""kind":"off""#), "{j}");
        assert_eq!(serde_json::from_str::<Vec<WheelEvent>>(&j).unwrap(), vec![off]);
    }

    #[test]
    fn nearest_corner_wraps_the_line() {
        let a = [0.1, 0.5, 0.9];
        assert_eq!(nearest_corner(&a, 0.12), Some(1));
        assert_eq!(nearest_corner(&a, 0.62), Some(2));
        assert_eq!(nearest_corner(&a, 0.99), Some(3));
        assert_eq!(nearest_corner(&a, 0.02), Some(1));
        assert_eq!(nearest_corner(&[], 0.5), None);
    }

    fn off(pos: f32) -> WheelEvent {
        WheelEvent { pos, wheel: 3, kind: Kind::Off, speed_kmh: 100.0, duration_ms: 300, x: 0.0, z: 0.0 }
    }

    #[test]
    fn session_report_counts_laps_per_corner() {
        // Two corners: apexes near 0.25 and 0.75.
        let rc = cols(400, |i| (150.0 + 60.0 * (i as f32 / 400.0 * std::f32::consts::TAU * 2.0).cos(), 0.0));
        let laps = vec![
            LapInput { id: 10, timed: false, offs: vec![off(0.74)] }, // out lap: not counted
            LapInput { id: 11, timed: true, offs: vec![off(0.74), off(0.76)] },
            LapInput { id: 12, timed: true, offs: vec![] },
            LapInput { id: 13, timed: true, offs: vec![off(0.78), off(0.27)] },
        ];
        let r = report(&laps, Some(12), &rc);
        assert_eq!(r.laps, 3);
        assert_eq!(r.corners.len(), 2, "{:?}", r.corners);
        assert_eq!((r.corners[0].corner, r.corners[0].laps.clone()), (2, vec![11, 13]), "twice in one lap counts once");
        assert_eq!((r.corners[1].corner, r.corners[1].laps.clone()), (1, vec![13]));
        assert!((r.corners[0].pos - 0.75).abs() < 0.01);
        assert_eq!(r.corners[0].x, r.corners[0].pos * 400.0, "apex placed on the reference lap");
        assert_eq!(r.offs.len(), 4);
        assert_eq!((r.offs[0].lap_index, r.offs[0].corner), (2, Some(2)));
        let j = serde_json::to_value(&r).unwrap();
        assert_eq!(j["offs"][0]["kind"], "off");
        assert_eq!(j["offs"][0]["lap_id"], 11);
    }

    fn lap(seq: u64, offs: &[f32]) -> LapWheels {
        LapWheels { seq, events: offs.iter().map(|&p| off(p)).collect(), apexes: vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8] }
    }

    #[test]
    fn coach_calls_a_corner_cut_again_once_per_run() {
        let mut c = Calls::default();
        assert!(c.tick(None, true).is_empty());
        assert!(c.tick(Some(&lap(1, &[0.69])), true).is_empty(), "once is not a pattern");
        assert!(c.tick(Some(&lap(1, &[0.69])), true).is_empty(), "the same lap is not counted twice");
        assert!(c.tick(Some(&lap(2, &[0.31])), true).is_empty());
        let s = c.tick(Some(&lap(3, &[0.70, 0.71])), true);
        assert_eq!(s.len(), 1, "{s:?}");
        assert_eq!(s[0].speech, "Track limits at turn seven again. That's two laps.");
        assert!(c.tick(Some(&lap(4, &[0.70])), true).is_empty(), "turn seven said once per run");
        let s = c.tick(Some(&lap(5, &[0.30])), true);
        assert_eq!(s[0].text, "Track limits at turn 3 again (2 laps)");
    }

    #[test]
    fn race_engineer_counts_but_stays_quiet() {
        let mut c = Calls::default();
        c.tick(None, false);
        assert!(c.tick(Some(&lap(1, &[0.69])), false).is_empty());
        assert!(c.tick(Some(&lap(2, &[0.69])), false).is_empty());
        let s = c.tick(Some(&lap(3, &[0.69])), true);
        assert_eq!(s[0].speech, "Track limits at turn seven again. That's three laps.");
        // The lap already finished when the engineer started listening is not counted.
        let mut d = Calls::default();
        assert!(d.tick(Some(&lap(9, &[0.69])), true).is_empty());
        assert!(d.tick(Some(&lap(10, &[0.69])), true).is_empty());
    }
}
