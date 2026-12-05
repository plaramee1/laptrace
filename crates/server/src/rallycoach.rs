//! Rally coaching (#76): where a stage's time goes, corner by corner.
//!
//! A stage is cut into one segment per pace-note corner (pacenotes.rs finds the
//! corners from the best run's route). A segment runs from halfway along the
//! straight before its corner to halfway along the straight after it, so the
//! segments cover the timed stage from the start line to the finish line with no
//! gap and their times add up to the run's time. The first starts at the start
//! line and the last ends at the finish line.
//!
//! For every run and corner: the time over the segment, where the brake went on
//! (distance along the stage), the slowest speed through the corner and the speed
//! at its exit. Against the stage's best run, and against the best time anyone
//! (the player's valid runs) has done each segment in; the sum of those best
//! segments is the stage's theoretical best.
//!
//! After a run (rally.rs counts the finish, main.rs stores it), the race engineer
//! gives at most two short tips ([`tips`]) from the biggest **consistent**
//! losses: a corner the run just driven lost at least `MIN_TIP_LOSS_MS` on, and
//! where at least half the recent runs lost time too. Never from a single run
//! (there is nothing to compare to). The first tip is said at Normal, the second
//! only at Chatty; Minimal says neither (engineer.rs `say`).
//!
//! `GET /api/stages/coach?track=&layout=` serves the lot to the Stages page
//! (web/src/rallycoach.ts).

use crate::engineer::{say_diff, words};
use crate::pacenotes::{self, RunCols};
use crate::practice::Say;
use crate::{rallystage, recorder, store, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Brake input that counts as braking.
const BRAKE_ON: f32 = 0.15;
/// The exit speed is read this far past the corner's end (or at the segment's end, if nearer).
const EXIT_AFTER_M: f32 = 20.0;
/// A tip needs the run just driven to lose at least this on a corner...
pub const MIN_TIP_LOSS_MS: i32 = 250;
/// ...and at least half of the recent runs to lose half of that there.
const RECENT_RUNS: usize = 3;
/// What counts as a difference worth naming in a tip.
const BRAKE_EARLY_M: f32 = 15.0;
const SPEED_DIFF_KMH: f32 = 4.0;
/// Tips not said within this long (engineer off, nobody listening) are dropped.
const CALL_TTL: Duration = Duration::from_secs(90);
/// Route points sent to the page, every this many metres.
const ROUTE_STEP_M: f32 = 10.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CoachCorner {
    /// 1-based, in stage order.
    pub n: usize,
    /// The pace note without its distance call: "left 4 long".
    pub text: String,
    pub dir: Option<String>,
    pub severity: Option<u8>,
    /// The corner itself, metres along the stage.
    pub at_m: f32,
    pub end_m: f32,
    /// Its segment, metres along the stage.
    pub from_m: f32,
    pub to_m: f32,
    /// Fastest time over the segment (valid runs), and the run that did it.
    pub best_ms: Option<i32>,
    pub best_run: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RunCorner {
    /// Time over the segment.
    pub ms: Option<i32>,
    /// Where the brake first went on in the segment (up to the corner's end), metres along the stage.
    pub brake_m: Option<f32>,
    pub min_kmh: Option<f32>,
    pub exit_kmh: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CoachRun {
    pub id: i64,
    pub ms: i32,
    pub valid: bool,
    pub car: String,
    pub recorded_at: i64,
    pub corners: Vec<RunCorner>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tip {
    /// Index into `corners`.
    pub corner: usize,
    /// Mean loss over the recent runs (what the tips are ranked by), and the run's own.
    pub mean_loss_ms: i32,
    pub loss_ms: i32,
    pub text: String,
    pub speech: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StageCoach {
    pub track: String,
    pub layout: String,
    pub length_m: f32,
    pub start_m: f32,
    pub finish_m: f32,
    /// The player's fastest valid run (else fastest run).
    pub best_id: Option<i64>,
    /// Sum of the best segments; None until every segment has a valid time.
    pub theoretical_ms: Option<i32>,
    pub corners: Vec<CoachCorner>,
    /// Oldest first.
    pub runs: Vec<CoachRun>,
    /// The engineer's tips for the latest run.
    pub tips: Vec<Tip>,
    /// The best run's line every ROUTE_STEP_M metres from 0: [x, z].
    pub route: Vec<[f32; 2]>,
}

/// One run's columns, distance along the stage in metres.
pub struct Cols {
    pub t: Vec<f32>,
    pub d: Vec<f32>,
    pub speed: Vec<f32>,
    pub brake: Vec<f32>,
}

impl Cols {
    pub fn from_blob(blob: &[u8], length_m: f32) -> (Self, RunCols) {
        let c = recorder::decode_columns(blob);
        let cols = Cols { t: c[0].clone(), d: c[1].iter().map(|p| p * length_m).collect(), speed: c[2].clone(), brake: c[4].clone() };
        (cols, RunCols { pos: c[1].clone(), speed_kmh: c[2].clone(), x: c[8].clone(), y: c[9].clone(), z: c[10].clone() })
    }
}

/// A corner's note without its distance call and "into": "left 4 long".
pub fn label(text: &str) -> String {
    let head = text.split(',').next().unwrap_or("").trim();
    head.strip_suffix(" into").unwrap_or(head).trim().to_string()
}

/// Segment ends (the start line is the first segment's start): halfway between
/// one corner's end and the next one's start, the finish line last. Corners
/// outside the timed stage are dropped first. Returns the kept corners' (at, end)
/// and the ends.
pub fn segment_ends(corners: &[(f32, f32)], start_m: f32, finish_m: f32) -> (Vec<(f32, f32)>, Vec<f32>) {
    let kept: Vec<(f32, f32)> = corners.iter().copied().filter(|&(a, _)| a >= start_m && a < finish_m).collect();
    let mut ends = Vec::with_capacity(kept.len());
    let mut prev = start_m;
    for w in kept.windows(2) {
        let mid = ((w[0].1 + w[1].0) / 2.0).clamp(w[0].0, w[1].0).max(prev);
        ends.push(mid);
        prev = mid;
    }
    if !kept.is_empty() {
        ends.push(finish_m);
    }
    (kept, ends)
}

/// Brake point, slowest speed and exit speed of one run through one corner.
pub fn corner_metrics(c: &Cols, from_m: f32, at_m: f32, end_m: f32, to_m: f32) -> RunCorner {
    let n = c.t.len().min(c.d.len()).min(c.speed.len()).min(c.brake.len());
    let mut out = RunCorner::default();
    let exit_at = (end_m + EXIT_AFTER_M).min(to_m);
    let mut min = f32::INFINITY;
    for i in 0..n {
        let d = c.d[i];
        if out.brake_m.is_none() && d >= from_m && d <= end_m && c.brake[i] >= BRAKE_ON {
            out.brake_m = Some(d);
        }
        if d >= at_m && d <= end_m.max(at_m + 10.0) {
            min = min.min(c.speed[i]);
        }
        if out.exit_kmh.is_none() && d >= exit_at && d <= to_m + 50.0 {
            out.exit_kmh = Some(c.speed[i]);
        }
    }
    out.min_kmh = min.is_finite().then_some(min);
    out
}

/// Everything the Stages page's coach shows, from the stage's runs. `runs` is
/// oldest first; `notes` are the generated pace notes of the best run.
pub fn build(track: &str, layout: &str, length_m: f32, notes: &[pacenotes::Note], runs: Vec<(i64, i32, bool, String, i64, Cols)>, best_id: Option<i64>) -> StageCoach {
    let best_k = runs.iter().position(|r| Some(r.0) == best_id);
    let (start_m, finish_m) = best_k
        .and_then(|k| {
            let r = &runs[k];
            let pos: Vec<f32> = r.5.d.iter().map(|d| d / length_m).collect();
            rallystage::run_span(&r.5.t, &pos, length_m, r.1)
        })
        .unwrap_or((0.0, length_m));
    let raw: Vec<(f32, f32, &pacenotes::Note)> = notes
        .iter()
        .filter(|n| n.kind == "corner")
        .filter_map(|n| n.detail.as_ref().map(|d| (n.at_m, d.end_m, n)))
        .collect();
    let spans: Vec<(f32, f32)> = raw.iter().map(|r| (r.0, r.1)).collect();
    let (kept, ends) = segment_ends(&spans, start_m, finish_m);
    let kept_notes: Vec<&pacenotes::Note> = kept.iter().filter_map(|k| raw.iter().find(|r| r.0 == k.0 && r.1 == k.1).map(|r| r.2)).collect();

    let mut out_runs = Vec::with_capacity(runs.len());
    for (id, ms, valid, car, at, c) in &runs {
        let pos: Vec<f32> = c.d.iter().map(|d| d / length_m).collect();
        let segs = rallystage::segments(&rallystage::split_times(&c.t, &pos, length_m, &ends, *ms));
        let corners = kept
            .iter()
            .enumerate()
            .map(|(j, &(a, e))| {
                let from = if j == 0 { start_m } else { ends[j - 1] };
                RunCorner { ms: segs[j], ..corner_metrics(c, from, a, e, ends[j]) }
            })
            .collect();
        out_runs.push(CoachRun { id: *id, ms: *ms, valid: *valid, car: car.clone(), recorded_at: *at, corners });
    }

    let corners: Vec<CoachCorner> = kept
        .iter()
        .enumerate()
        .map(|(j, &(a, e))| {
            let best = out_runs.iter().filter(|r| r.valid).filter_map(|r| Some((r.corners[j].ms?, r.id))).min();
            let d = kept_notes.get(j).and_then(|n| n.detail.as_ref());
            CoachCorner {
                n: j + 1,
                text: kept_notes.get(j).map_or_else(String::new, |n| label(&n.text)),
                dir: d.and_then(|d| d.dir.clone()),
                severity: d.and_then(|d| d.severity),
                at_m: a,
                end_m: e,
                from_m: if j == 0 { start_m } else { ends[j - 1] },
                to_m: ends[j],
                best_ms: best.map(|b| b.0),
                best_run: best.map(|b| b.1),
            }
        })
        .collect();
    let theoretical_ms = if corners.is_empty() { None } else { corners.iter().map(|c| c.best_ms).sum::<Option<i32>>() };
    let latest = out_runs.iter().max_by_key(|r| (r.recorded_at, r.id)).map(|r| r.id);
    let mut sc = StageCoach {
        track: track.into(),
        layout: layout.into(),
        length_m,
        start_m,
        finish_m,
        best_id,
        theoretical_ms,
        corners,
        runs: out_runs,
        tips: Vec::new(),
        route: Vec::new(),
    };
    sc.tips = latest.map_or_else(Vec::new, |id| tips(&sc, id));
    sc
}

/// At most two tips for run `run_id`, from the biggest consistent losses to the
/// best segments. None with fewer than two valid runs, or for an invalid run.
pub fn tips(sc: &StageCoach, run_id: i64) -> Vec<Tip> {
    let valid: Vec<&CoachRun> = sc.runs.iter().filter(|r| r.valid).collect();
    let Some(k) = valid.iter().position(|r| r.id == run_id) else { return Vec::new() };
    if valid.len() < 2 {
        return Vec::new();
    }
    let run = valid[k];
    let recent = &valid[(k + 1).saturating_sub(RECENT_RUNS)..=k];
    let recent: Vec<&CoachRun> = if recent.len() >= 2 { recent.to_vec() } else { valid.iter().rev().take(RECENT_RUNS).copied().collect() };
    let mut cand: Vec<(usize, i32, i32)> = Vec::new();
    for (j, c) in sc.corners.iter().enumerate() {
        let Some(best) = c.best_ms else { continue };
        let Some(mine) = run.corners[j].ms else { continue };
        let loss = mine - best;
        if loss < MIN_TIP_LOSS_MS {
            continue;
        }
        let losses: Vec<i32> = recent.iter().filter_map(|r| r.corners[j].ms.map(|m| m - best)).collect();
        let losing = losses.iter().filter(|&&l| l >= MIN_TIP_LOSS_MS / 2).count();
        if losses.is_empty() || losing * 2 < losses.len() {
            continue;
        }
        let mean = losses.iter().sum::<i32>() / losses.len() as i32;
        cand.push((j, mean, loss));
    }
    cand.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    cand.into_iter()
        .take(2)
        .map(|(j, mean, loss)| {
            let c = &sc.corners[j];
            let best_run = c.best_run.and_then(|id| sc.runs.iter().find(|r| r.id == id));
            let (why, why_said) = best_run.map_or((String::new(), String::new()), |b| why(&run.corners[j], &b.corners[j], c));
            let km = (c.at_m - sc.start_m).max(0.0) / 1000.0;
            let name = crate::engineer::capitalize(&c.text);
            let text = format!("{name} at {km:.1} km: {:.1} s lost{why}", loss as f32 / 1000.0);
            let tenths = (km * 10.0).round() as u32;
            let speech = format!(
                "{} at {} point {} k, {} lost there{why_said}",
                pacenotes::speech(&name),
                words(tenths / 10),
                words(tenths % 10),
                say_diff(loss)
            );
            Tip { corner: j, mean_loss_ms: mean, loss_ms: loss, text, speech }
        })
        .collect()
}

/// What the run did differently from the segment's best: the caption's and the voice's ending.
fn why(mine: &RunCorner, best: &RunCorner, c: &CoachCorner) -> (String, String) {
    let round5 = |m: f32| ((m / 5.0).round() * 5.0).max(5.0) as u32;
    if let (Some(a), Some(b)) = (mine.brake_m, best.brake_m) {
        if b - a >= BRAKE_EARLY_M {
            let m = round5(b - a);
            return (format!(", braked {m} m early. Brake later."), format!(". You braked {} metres early. Brake later.", words(m)));
        }
    }
    if mine.brake_m.is_some_and(|a| a < c.at_m) && best.brake_m.is_none() {
        return (", braked where your best only lifted.".into(), ". You braked where your best only lifted.".into());
    }
    let slower = |a: Option<f32>, b: Option<f32>| a.zip(b).map(|(a, b)| b - a).filter(|d| *d >= SPEED_DIFF_KMH);
    if let Some(d) = slower(mine.min_kmh, best.min_kmh) {
        let k = d.round() as u32;
        return (format!(", {k} km/h slower in the middle. Carry more speed in."), format!(". {} k p h slower in the middle. Carry more speed in.", words(k)));
    }
    if let Some(d) = slower(mine.exit_kmh, best.exit_kmh) {
        let k = d.round() as u32;
        return (format!(", {k} km/h slower out. Power on earlier."), format!(". {} k p h slower out. Power on earlier.", words(k)));
    }
    (".".into(), ".".into())
}

// ---------------------------------------------------------------- reading a stage

pub fn stage_coach(conn: &Connection, track: &str, layout: &str) -> rusqlite::Result<Option<StageCoach>> {
    let mut stmt = conn.prepare(
        "SELECT id, lap_ms, valid, car, recorded_at, track_length_m, samples FROM laps
          WHERE game = ?1 AND track = ?2 AND layout = ?3 AND kind = 'timed' AND excluded = 0 AND source = 'player'
          ORDER BY recorded_at, id",
    )?;
    type Row = (i64, i32, bool, String, i64, f32, Vec<u8>);
    let rows: Vec<Row> = stmt
        .query_map(params![rallystage::GAME, track, layout], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if rows.is_empty() {
        return Ok(None);
    }
    let length_m = rows.iter().max_by_key(|r| (r.4, r.0)).map_or(0.0, |r| r.5);
    // The best run, as pacenotes.rs picks it: fastest valid, else fastest.
    let best_id = rows.iter().filter(|r| r.2).min_by_key(|r| (r.1, r.0)).or_else(|| rows.iter().min_by_key(|r| (r.1, r.0))).map(|r| r.0);
    let mut cols = Vec::with_capacity(rows.len());
    let mut route_cols = Vec::with_capacity(rows.len());
    for r in &rows {
        let (c, rc) = Cols::from_blob(&r.6, length_m);
        cols.push(c);
        route_cols.push(rc);
    }
    let best_k = rows.iter().position(|r| Some(r.0) == best_id).unwrap_or(0);
    let notes = pacenotes::generate(&route_cols[best_k], &route_cols, length_m);
    let g = pacenotes::resample(&route_cols[best_k], length_m, ROUTE_STEP_M);
    let route = g.x.iter().zip(&g.z).map(|(x, z)| [*x, *z]).collect();
    let runs = rows.into_iter().zip(cols).map(|(r, c)| (r.0, r.1, r.2, r.3, r.4, c)).collect();
    let mut sc = build(track, layout, length_m, &notes, runs, best_id);
    sc.route = route;
    Ok(Some(sc))
}

// ---------------------------------------------------------------- after a run

static CALLS: Mutex<VecDeque<(Instant, Say)>> = Mutex::new(VecDeque::new());

/// main.rs's writer, after a lap is stored: an AC Rally run of the player's
/// queues the engineer's tips for it.
pub fn stored(conn: &Connection, ctx: &store::Context, id: i64, source: &str, timed: bool) {
    if ctx.game != rallystage::GAME || source != "player" || !timed {
        return;
    }
    let sc = match stage_coach(conn, &ctx.track, &ctx.layout) {
        Ok(Some(sc)) => sc,
        Ok(None) => return,
        Err(e) => {
            eprintln!("laptrace-server: rally coach failed: {e}");
            return;
        }
    };
    let says = says(&tips(&sc, id));
    let mut q = CALLS.lock().unwrap();
    q.clear();
    let now = Instant::now();
    q.extend(says.into_iter().map(|s| (now, s)));
}

/// The tips as the engineer's lines: the first at Normal, the second at Chatty.
pub fn says(tips: &[Tip]) -> Vec<Say> {
    use crate::engineer::Chattiness;
    tips.iter()
        .take(2)
        .enumerate()
        .map(|(i, t)| Say {
            kind: if i == 0 { "rally_tip" } else { "rally_tip2" },
            high: false,
            level: if i == 0 { Chattiness::Normal } else { Chattiness::Chatty },
            text: t.text.clone(),
            speech: t.speech.clone(),
        })
        .collect()
}

/// engineer.rs: the next tip to say, if any (stale ones are dropped).
pub fn take_call() -> Option<Say> {
    let mut q = CALLS.lock().unwrap();
    while let Some((at, s)) = q.pop_front() {
        if at.elapsed() < CALL_TTL {
            return Some(s);
        }
    }
    None
}

// ---------------------------------------------------------------- HTTP

#[derive(Deserialize)]
struct CoachQuery {
    track: String,
    #[serde(default)]
    layout: String,
}

async fn coach_json(State(app): State<Shared>, Query(q): Query<CoachQuery>) -> Result<Json<StageCoach>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        match stage_coach(&conn, &q.track, &q.layout) {
            Ok(Some(sc)) => Ok(Json(sc)),
            Ok(None) => Err(StatusCode::NOT_FOUND),
            Err(e) => {
                eprintln!("laptrace-server: rally coach failed: {e}");
                Err(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/stages/coach", get(coach_json))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engineer::Chattiness;
    use crate::recorder::{FinishedLap, LapKind, Sample};
    use crate::store::{Context, LapSetup, Owner};
    use std::path::Path;

    const LEN: f32 = 10_773.611;
    const MS: i32 = 569_967;

    /// Lap 108 (rallycoach_lap108.csv): every 10th sample of the real run.
    fn lap108() -> Vec<Sample> {
        include_str!("rallycoach_lap108.csv")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .map(|l| {
                let v: Vec<f32> = l.split(',').map(|x| x.parse().unwrap()).collect();
                Sample { t_ms: v[0], pos: v[1] / LEN, speed_kmh: v[2], gas: v[3], brake: v[4], x: v[5], y: v[6], z: v[7], ..Default::default() }
            })
            .collect()
    }

    fn finished(samples: Vec<Sample>, ms: i32) -> FinishedLap {
        FinishedLap { lap_number: 1, lap_ms: ms, sector_ms: vec![], valid: true, kind: LapKind::Timed, invalid_reason: None, samples, tyres: None, events: None, balance: None }
    }

    /// Lap 108 with time added (or taken) evenly across some distance ranges, and
    /// the brake put on `early_m` before it did at one place.
    fn perturbed(base: &[Sample], changes: &[(f32, f32, f32)], brake: Option<(f32, f32)>) -> (Vec<Sample>, i32) {
        let shift = |d: f32| -> f32 { changes.iter().map(|&(a, b, ms)| ms * ((d - a) / (b - a)).clamp(0.0, 1.0)).sum() };
        let out = base
            .iter()
            .map(|s| {
                let d = s.pos * LEN;
                let mut s = *s;
                if s.t_ms > 0.0 {
                    s.t_ms += shift(d);
                }
                if let Some((at, early)) = brake {
                    if d >= at - early && d < at {
                        s.brake = 1.0;
                    }
                }
                s
            })
            .collect();
        (out, MS + changes.iter().map(|c| c.2 as i32).sum::<i32>())
    }

    fn ctx() -> Context {
        Context { game: "rally".into(), track: "Greece Loutraki - Aghii Theodori".into(), layout: "".into(), car: "Hyundai i20N Rally2".into(), driver: "MightyHunter".into(), track_length_m: LEN }
    }

    fn db_with_108() -> (Connection, i64) {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let id = store::insert_at(&conn, &ctx(), &finished(lap108(), MS), &LapSetup::default(), &Owner::player(), 1_000).unwrap();
        (conn, id)
    }

    #[test]
    fn labels_drop_the_distance_call() {
        assert_eq!(label("left 4 long, 100"), "left 4 long");
        assert_eq!(label("right 2 into"), "right 2");
        assert_eq!(label("caution hairpin left"), "caution hairpin left");
    }

    #[test]
    fn segments_meet_halfway_and_cover_the_timed_stage() {
        let (kept, ends) = segment_ends(&[(50.0, 80.0), (300.0, 340.0), (400.0, 450.0), (980.0, 1000.0)], 100.0, 900.0);
        assert_eq!(kept, vec![(300.0, 340.0), (400.0, 450.0)], "corners before the start line and past the finish are dropped");
        assert_eq!(ends, vec![370.0, 900.0]);
        assert!(segment_ends(&[], 0.0, 100.0).1.is_empty());
    }

    #[test]
    fn lap108_is_cut_into_its_corners() {
        let (conn, id) = db_with_108();
        let sc = stage_coach(&conn, &ctx().track, "").unwrap().unwrap();
        assert_eq!(sc.best_id, Some(id));
        assert!((sc.start_m - 224.0).abs() < 15.0 && (sc.finish_m - 10_432.0).abs() < 15.0, "{} {}", sc.start_m, sc.finish_m);
        assert!(sc.corners.len() > 40, "{} corners", sc.corners.len());
        // Contiguous, in order, each holding its own corner.
        assert_eq!(sc.corners[0].from_m, sc.start_m);
        assert_eq!(sc.corners.last().unwrap().to_m, sc.finish_m);
        for w in sc.corners.windows(2) {
            assert_eq!(w[0].to_m, w[1].from_m);
        }
        for c in &sc.corners {
            assert!(c.from_m <= c.at_m && c.at_m <= c.to_m, "{c:?}");
            assert!(!c.text.contains(','), "{}", c.text);
        }
        // The segment times add up to the run's time; with one run it is its own best.
        let run = &sc.runs[0];
        let sum: i32 = run.corners.iter().map(|c| c.ms.unwrap()).sum();
        assert_eq!(sum, MS);
        assert_eq!(sc.theoretical_ms, Some(MS));
        // Most corners are braked for on gravel, and every one has speeds.
        assert!(run.corners.iter().filter(|c| c.brake_m.is_some()).count() * 2 > sc.corners.len());
        assert!(run.corners.iter().all(|c| c.min_kmh.is_some() && c.exit_kmh.is_some()));
        assert!(sc.route.len() > 1000);
        assert!(sc.tips.is_empty(), "never advice from a single run");
        assert!(tips(&sc, id).is_empty());
    }

    #[test]
    fn a_second_run_shows_its_losses_the_theoretical_best_and_one_tip() {
        let (conn, id108) = db_with_108();
        let one = stage_coach(&conn, &ctx().track, "").unwrap().unwrap();
        // A braked corner in the middle of the stage to lose on, and another to gain on.
        let k = (10..one.corners.len()).find(|&j| one.runs[0].corners[j].brake_m.is_some_and(|b| b - one.corners[j].from_m > 50.0)).unwrap();
        let j = k + 5;
        let (ck, cj) = (&one.corners[k], &one.corners[j]);
        let brake_at = one.runs[0].corners[k].brake_m.unwrap();
        let (samples, ms) = perturbed(&lap108(), &[(ck.from_m, ck.to_m, 800.0), (cj.from_m, cj.to_m, -300.0)], Some((brake_at, 30.0)));
        let b = store::insert_at(&conn, &ctx(), &finished(samples, ms), &LapSetup::default(), &Owner::player(), 2_000).unwrap();

        let sc = stage_coach(&conn, &ctx().track, "").unwrap().unwrap();
        assert_eq!(sc.best_id, Some(id108), "lap 108 is still the best run");
        assert_eq!(sc.corners.len(), one.corners.len(), "the corners come from the best run");
        let rb = sc.runs.iter().find(|r| r.id == b).unwrap();
        let r108 = sc.runs.iter().find(|r| r.id == id108).unwrap();
        let near = |v: i32, want: i32| assert!((v - want).abs() <= 30, "{v} vs {want}");
        // vs the best run
        near(rb.corners[k].ms.unwrap() - r108.corners[k].ms.unwrap(), 800);
        near(rb.corners[j].ms.unwrap() - r108.corners[j].ms.unwrap(), -300);
        near(rb.corners[k + 1].ms.unwrap() - r108.corners[k + 1].ms.unwrap(), 0);
        // vs the best segment: run B owns corner j's.
        assert_eq!(sc.corners[j].best_run, Some(b));
        assert_eq!(sc.corners[k].best_run, Some(id108));
        near(sc.theoretical_ms.unwrap(), MS - 300);
        // Braked 30 m earlier at corner k.
        let early = r108.corners[k].brake_m.unwrap() - rb.corners[k].brake_m.unwrap();
        assert!((early - 30.0).abs() < 8.0, "{early}");

        // The engineer: one tip (corner k, braking), none about corner j.
        assert_eq!(sc.tips.len(), 1, "{:?}", sc.tips);
        let t = &sc.tips[0];
        assert_eq!(t.corner, k);
        near(t.loss_ms, 800);
        assert!(t.text.contains("braked") && t.text.contains("Brake later"), "{}", t.text);
        assert!(t.speech.contains("eight tenths") && !t.speech.chars().any(|c| c.is_ascii_digit()), "{}", t.speech);
        // Lap 108 is no tip-worthy run: its only loss (corner j) is 0.3 s, but it is the best run on everything else.
        assert!(tips(&sc, id108).iter().all(|t| t.corner == j));

        // Normal says the first tip, Chatty a second; the engineer drops what its level excludes.
        let says = says(&[t.clone(), Tip { corner: 0, ..t.clone() }]);
        assert_eq!((says[0].level, says[1].level), (Chattiness::Normal, Chattiness::Chatty));
        assert_ne!(says[0].kind, says[1].kind, "two kinds, so the second does not replace the first in the queue");
    }

    #[test]
    fn tips_need_a_consistent_loss() {
        // Three runs: the newest loses 0.6 s on corner 0 but the two before were fine there.
        let corner = |ms| RunCorner { ms: Some(ms), brake_m: Some(100.0), min_kmh: Some(60.0), exit_kmh: Some(80.0) };
        let run = |id, at, c0, c1| CoachRun { id, ms: 0, valid: true, car: "c".into(), recorded_at: at, corners: vec![corner(c0), corner(c1)] };
        let c = |n| CoachCorner { n, text: "left 3".into(), dir: None, severity: Some(3), at_m: 100.0 * n as f32, end_m: 100.0 * n as f32 + 20.0, from_m: 0.0, to_m: 0.0, best_ms: None, best_run: None };
        let mut sc = StageCoach {
            track: "t".into(),
            layout: "".into(),
            length_m: 1000.0,
            start_m: 0.0,
            finish_m: 1000.0,
            best_id: Some(1),
            theoretical_ms: None,
            corners: vec![c(1), c(2)],
            runs: vec![run(1, 1, 10_000, 10_000), run(2, 2, 10_050, 10_700), run(3, 3, 10_600, 10_600)],
            tips: vec![],
            route: vec![],
        };
        sc.corners[0].best_ms = Some(10_000);
        sc.corners[0].best_run = Some(1);
        sc.corners[1].best_ms = Some(10_000);
        sc.corners[1].best_run = Some(1);
        let t = tips(&sc, 3);
        assert_eq!(t.len(), 1, "the first corner lost time once in three runs: not consistent");
        assert_eq!(t[0].corner, 1);
        assert!(t[0].text.starts_with("Left 3 at 0.2 km: 0.6 s lost."), "{}", t[0].text);
        // An invalid run gets no tips.
        sc.runs[2].valid = false;
        assert!(tips(&sc, 3).is_empty());
    }
}
