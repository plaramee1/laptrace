//! Live stage delta for AC Rally (#76, #177): while a stage is driven, the time
//! to the best run of this stage by distance, the split times as each split is
//! passed (purple / green / yellow, as for loop sectors), and the distance to
//! the finish. Shown on the pit wall, the dash, the phone dash and the overlay
//! (web/src/rallylive.ts), sent as `rally` in /api/live and /ws/live.
//!
//! - **Reference:** the player's fastest valid run of this stage in this car,
//!   else in any car (`other_car`), loaded with the loop reference when the
//!   stage or car changes ([`load_live`], a hook in main.rs's writer).
//! - **Splits:** the Stages page's (rallystage.rs): every 10% of the timed
//!   stage, from where the reference run's clock started to where it stopped.
//!   A split is timed the first time the car's distance along the stage passes
//!   it (interpolated between frames); going back (reversing, a reset) does not
//!   time it again. The finish split is the run's time when rally.rs counts it.
//! - **Colours:** purple = the fastest that segment has been driven (any valid
//!   run), green = faster than the reference run's segment, yellow = slower.
//! - **Distance to go:** to the reference run's finish line. With no run of the
//!   stage yet, to the end of the stage's spline, which runs on a few hundred
//!   metres past the finish (Loutraki: 342 m).

use crate::reference::RefLap;
use crate::{ac, rallystage, recorder, store};
use rusqlite::Connection;
use serde::Serialize;
use std::sync::Mutex;

/// The reference run of the stage being driven.
#[derive(Clone, Debug)]
pub struct StageRef {
    pub track: String,
    pub layout: String,
    pub run_id: i64,
    pub run_ms: i32,
    pub run_car: String,
    /// The reference is in another car than the one being driven.
    pub other_car: bool,
    pub start_m: f32,
    pub finish_m: f32,
    pub split_m: Vec<f32>,
    /// The reference run's clock at each split (cumulative).
    pub ref_splits: Vec<Option<i32>>,
    /// Fastest time of each segment over the stage's valid runs.
    pub best_segments: Vec<Option<i32>>,
    pub lap: RefLap,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LiveSplit {
    /// Distance from the start line, metres.
    pub at_m: f32,
    /// Stage clock when it was passed (cumulative ms).
    pub ms: Option<i32>,
    /// vs the reference run at the same split.
    pub delta_ms: Option<i32>,
    /// "purple", "green", "yellow", or "" (no reference).
    pub tone: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LiveStage {
    /// Distance from the start line and to the finish line, metres.
    pub dist_m: f32,
    pub to_go_m: f32,
    /// Timed stage length (start line to finish line), metres.
    pub stage_m: f32,
    /// The finish is the end of the spline (no run of this stage yet).
    pub finish_estimated: bool,
    /// Live time to the reference by distance (positive = slower).
    pub delta_ms: Option<i32>,
    pub ref_ms: Option<i32>,
    pub ref_id: Option<i64>,
    pub ref_car: Option<String>,
    pub other_car: bool,
    pub splits: Vec<LiveSplit>,
    /// Index of the next split to pass.
    pub next: usize,
}

/// The split times of the run being driven.
#[derive(Clone, Debug, Default)]
pub struct Tracker {
    times: Vec<Option<i32>>,
    prev: Option<(i32, f32)>,
    laps: i32,
    key: Vec<u32>,
}

impl Tracker {
    /// One graphics frame: stage clock `t`, distance along the stage `d`, rally.rs's
    /// finished-stage count and the last run's time.
    pub fn feed(&mut self, points: &[f32], t: i32, d: f32, completed: i32, last_ms: i32) {
        let key: Vec<u32> = points.iter().map(|p| p.to_bits()).collect();
        let restarted = self.prev.is_some_and(|(pt, _)| t + 500 < pt) || (t <= 0 && self.times.iter().any(Option::is_some));
        if restarted || key != self.key {
            self.times = vec![None; points.len()];
            self.key = key;
        }
        let finished_now = completed > self.laps;
        self.laps = completed;
        if t > 0 && !points.is_empty() {
            let last = points.len() - 1;
            for (k, &p) in points.iter().enumerate().take(last) {
                if self.times[k].is_none() && d >= p {
                    let at = match self.prev {
                        Some((pt, pd)) if pd < p && d > pd && pt > 0 => pt as f32 + (t - pt) as f32 * (p - pd) / (d - pd),
                        _ => t as f32,
                    };
                    self.times[k] = Some(at.round() as i32);
                }
            }
            if finished_now && self.times[last].is_none() {
                self.times[last] = Some(last_ms);
            }
        }
        self.prev = Some((t, d));
    }

    pub fn times(&self) -> &[Option<i32>] {
        &self.times
    }
}

/// Split colours and deltas from the times so far.
pub fn splits(points: &[f32], start_m: f32, times: &[Option<i32>], r: Option<&StageRef>) -> Vec<LiveSplit> {
    let seg = |v: &[Option<i32>], k: usize| -> Option<i32> {
        let prev = if k == 0 { Some(0) } else { v.get(k - 1).copied().flatten() };
        Some(v.get(k).copied().flatten()? - prev?)
    };
    points
        .iter()
        .enumerate()
        .map(|(k, &p)| {
            let ms = times.get(k).copied().flatten();
            let (delta_ms, tone) = match (ms, r) {
                (Some(m), Some(r)) => {
                    let mine = seg(times, k);
                    let refseg = seg(&r.ref_splits, k);
                    let best = r.best_segments.get(k).copied().flatten();
                    let tone = match mine {
                        Some(s) if best.is_none_or(|b| s <= b) => "purple",
                        Some(s) if refseg.is_some_and(|x| s < x) => "green",
                        Some(_) => "yellow",
                        None => "",
                    };
                    (r.ref_splits.get(k).copied().flatten().map(|x| m - x), tone)
                }
                _ => (None, ""),
            };
            LiveSplit { at_m: p - start_m, ms, delta_ms, tone }
        })
        .collect()
}

/// The live block for one frame.
pub fn live(g: &ac::Graphics, length_m: f32, r: Option<&StageRef>, tracker: &Tracker) -> LiveStage {
    let (start_m, finish_m, points) = match r {
        Some(r) => (r.start_m, r.finish_m, r.split_m.clone()),
        None => (0.0, length_m, rallystage::split_points(length_m, None)),
    };
    let d = g.distance_traveled;
    let times = if tracker.times().len() == points.len() { tracker.times().to_vec() } else { vec![None; points.len()] };
    let next = times.iter().position(Option::is_none).unwrap_or(points.len());
    LiveStage {
        dist_m: (d - start_m).max(0.0),
        to_go_m: (finish_m - d).max(0.0),
        stage_m: (finish_m - start_m).max(0.0),
        finish_estimated: r.is_none(),
        delta_ms: r.filter(|_| g.status == 2).and_then(|r| r.lap.delta(g.current_ms, g.norm_pos)),
        ref_ms: r.map(|r| r.run_ms),
        ref_id: r.map(|r| r.run_id),
        ref_car: r.map(|r| r.run_car.clone()),
        other_car: r.is_some_and(|r| r.other_car),
        splits: splits(&points, start_m, &times, r),
        next,
    }
}

/// The reference run of a stage for a car: the player's fastest valid run in
/// that car, else in any car.
pub fn load(conn: &Connection, track: &str, layout: &str, car: &str) -> rusqlite::Result<Option<StageRef>> {
    let Some(st) = rallystage::stage_runs(conn, track, layout, None)? else { return Ok(None) };
    let mine = |same: bool| st.runs.iter().filter(|r| r.valid && r.source == "player" && (!same || r.car == car)).min_by_key(|r| (r.ms, r.id));
    let Some(run) = mine(true).or_else(|| mine(false)) else { return Ok(None) };
    let blob: Vec<u8> = conn.query_row("SELECT samples FROM laps WHERE id = ?1", [run.id], |r| r.get(0))?;
    let cols = recorder::decode_columns(&blob);
    let Some(lap) = RefLap::new(run.id, run.ms, &cols[1], &cols[0]) else { return Ok(None) };
    // The reference's own start and finish, which the splits are spread over.
    let (start_m, finish_m) = rallystage::run_span(&cols[0], &cols[1], st.length_m, run.ms).unwrap_or((st.start_m, st.finish_m));
    let split_m = rallystage::split_points_between(start_m, finish_m, None);
    let ref_splits = rallystage::split_times(&cols[0], &cols[1], st.length_m, &split_m, run.ms);
    // Best segments over the same points (the stage's may be spread from another run's lines).
    let best_segments = if split_m == st.split_m { st.best_segments.clone() } else { best_segments(conn, track, layout, st.length_m, &split_m)? };
    Ok(Some(StageRef {
        track: track.into(),
        layout: layout.into(),
        run_id: run.id,
        run_ms: run.ms,
        run_car: run.car.clone(),
        other_car: run.car != car,
        start_m,
        finish_m,
        split_m,
        ref_splits,
        best_segments,
        lap,
    }))
}

fn best_segments(conn: &Connection, track: &str, layout: &str, length_m: f32, points: &[f32]) -> rusqlite::Result<Vec<Option<i32>>> {
    let mut stmt = conn.prepare(
        "SELECT lap_ms, samples FROM laps WHERE game = 'rally' AND track = ?1 AND layout = ?2 AND kind = 'timed' AND excluded = 0 AND valid = 1",
    )?;
    let rows: Vec<(i32, Vec<u8>)> = stmt.query_map([track, layout], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut best: Vec<Option<i32>> = vec![None; points.len()];
    for (ms, blob) in rows {
        let cols = recorder::decode_columns(&blob);
        let s = rallystage::split_times(&cols[0], &cols[1], length_m, points, ms);
        for (b, seg) in best.iter_mut().zip(rallystage::segments(&s)) {
            if let Some(seg) = seg {
                *b = Some(b.map_or(seg, |b| b.min(seg)));
            }
        }
    }
    Ok(best)
}

static REF: Mutex<Option<StageRef>> = Mutex::new(None);
static RUN: Mutex<Option<Tracker>> = Mutex::new(None);

/// Load the reference for the combo being driven (main.rs's writer, beside the
/// loop reference). Clears it for any other game.
pub fn load_live(conn: &Connection, ctx: &store::Context) {
    let r = if ctx.game == rallystage::GAME {
        load(conn, &ctx.track, &ctx.layout, &ctx.car).unwrap_or_else(|e| {
            eprintln!("laptrace-server: rally reference failed: {e}");
            None
        })
    } else {
        None
    };
    *REF.lock().unwrap() = r;
}

fn applies(r: &StageRef, st: Option<&ac::Static>) -> bool {
    st.is_some_and(|s| s.track == r.track && s.track_config == r.layout)
}

fn points_now(st: Option<&ac::Static>) -> (Option<StageRef>, Vec<f32>, f32) {
    let len = st.map_or(0.0, |s| s.track_length_m);
    let r = REF.lock().unwrap().clone().filter(|r| applies(r, st));
    let pts = r.as_ref().map_or_else(|| rallystage::split_points(len, None), |r| r.split_m.clone());
    (r, pts, len)
}

/// Every AC Rally graphics frame (main.rs's UDP loop, after rally::on_page).
pub fn on_frame(g: Option<&ac::Graphics>, st: Option<&ac::Static>) {
    let Some(g) = g else { return };
    let (_, pts, _) = points_now(st);
    RUN.lock().unwrap().get_or_insert_with(Tracker::default).feed(&pts, g.current_ms, g.distance_traveled, g.completed_laps, g.last_ms);
}

/// The `rally` block of the live snapshot (None for other games).
pub fn snapshot(is_rally: bool, g: Option<&ac::Graphics>, st: Option<&ac::Static>) -> Option<LiveStage> {
    let g = g.filter(|_| is_rally)?;
    let (r, _, len) = points_now(st);
    let run = RUN.lock().unwrap();
    Some(live(g, len, r.as_ref(), run.as_ref().unwrap_or(&Tracker::default())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{FinishedLap, LapKind, Sample};
    use crate::store::{Context, LapSetup, Owner};
    use std::path::Path;

    /// A 2000 m stage: the clock starts at 100 m and stops at 1900 m after `ms`;
    /// `first_half` of the time is spent before 1000 m.
    fn run(ms: i32, first_half: f32) -> FinishedLap {
        let ms_f = ms as f32;
        let mut samples = vec![Sample { t_ms: 0.0, pos: 0.0, ..Default::default() }, Sample { t_ms: 0.0, pos: 0.05, ..Default::default() }];
        for i in 1..=180 {
            let d = 100.0 + i as f32 * 10.0;
            let f = (d - 100.0) / 1800.0;
            let t = if f <= 0.5 { f * 2.0 * first_half * ms_f } else { first_half * ms_f + (f - 0.5) * 2.0 * (1.0 - first_half) * ms_f };
            samples.push(Sample { t_ms: t, pos: d / 2000.0, x: d, ..Default::default() });
        }
        FinishedLap { lap_number: 1, lap_ms: ms, sector_ms: vec![], valid: true, kind: LapKind::Timed, invalid_reason: None, samples, tyres: None, events: None, balance: None }
    }

    fn db() -> (Connection, i64) {
        let conn = store::open(Path::new(":memory:")).unwrap();
        let ctx = |car: &str| Context { game: "rally".into(), track: "Fakeland Forest".into(), layout: "".into(), car: car.into(), driver: "Charlie".into(), track_length_m: 2000.0 };
        let none = LapSetup::default();
        let best = store::insert(&conn, &ctx("rally2"), &run(100_000, 0.5), &none, &Owner::player()).unwrap();
        store::insert(&conn, &ctx("rally2"), &run(104_000, 0.45), &none, &Owner::player()).unwrap();
        store::insert(&conn, &ctx("rally4"), &run(90_000, 0.5), &none, &Owner::player()).unwrap();
        (conn, best)
    }

    #[test]
    fn reference_is_this_cars_best_run_with_its_own_start_and_finish() {
        let (conn, best) = db();
        let r = load(&conn, "Fakeland Forest", "", "rally2").unwrap().unwrap();
        assert_eq!((r.run_id, r.run_ms, r.other_car), (best, 100_000, false));
        assert_eq!((r.start_m, r.finish_m), (100.0, 1900.0));
        assert_eq!(r.split_m.len(), 10);
        assert!((r.split_m[0] - 280.0).abs() < 0.01);
        assert_eq!(r.ref_splits[4], Some(50_000));
        // The rally4 run (1:30, any car counts) has the fastest segments: 9 s each.
        assert!(r.best_segments[0].is_some_and(|b| (b - 9_000).abs() <= 2), "{:?}", r.best_segments);
        let other = load(&conn, "Fakeland Forest", "", "fiat131").unwrap().unwrap();
        assert!(other.other_car && other.run_ms == 90_000, "no run in this car: the stage's best in any car");
        assert!(load(&conn, "nowhere", "", "rally2").unwrap().is_none());
    }

    #[test]
    fn splits_are_timed_once_coloured_and_reset_on_restart() {
        let (conn, _) = db();
        let r = load(&conn, "Fakeland Forest", "", "rally2").unwrap().unwrap();
        let pts = r.split_m.clone();
        let mut tr = Tracker::default();
        tr.feed(&pts, 0, 50.0, 0, 0); // rolling to the start, clock at 0
        // 9 s to the first split (ref 10 s, best 9 s) → purple, −1.0 s.
        tr.feed(&pts, 8_000, 260.0, 0, 0);
        tr.feed(&pts, 10_000, 300.0, 0, 0);
        assert_eq!(tr.times()[0], Some(9_000), "interpolated between frames");
        // Reverse past the split and drive through it again: not timed again.
        tr.feed(&pts, 12_000, 270.0, 0, 0);
        tr.feed(&pts, 15_000, 300.0, 0, 0);
        assert_eq!(tr.times()[0], Some(9_000));
        // Second split at 20.5 s: a 11.5 s segment (ref 10 s) → yellow, +0.5 s.
        tr.feed(&pts, 20_500, 460.0, 0, 0);
        let s = splits(&pts, r.start_m, tr.times(), Some(&r));
        assert_eq!((s[0].ms, s[0].delta_ms, s[0].tone), (Some(9_000), Some(-1_000), "purple"));
        assert_eq!((s[1].ms, s[1].delta_ms, s[1].tone), (Some(20_500), Some(500), "yellow"));
        assert!((s[0].at_m - 180.0).abs() < 0.01, "from the start line");
        assert_eq!((s[2].ms, s[2].tone), (None, ""));
        // A segment between the reference's and the best's → green.
        let mut tr2 = Tracker::default();
        tr2.feed(&pts, 0, 100.0, 0, 0);
        tr2.feed(&pts, 9_800, 280.0, 0, 0);
        assert_eq!(splits(&pts, r.start_m, tr2.times(), Some(&r))[0].tone, "green");
        // The finish split is the run time rally.rs counted.
        tr.feed(&pts, 99_000, 1_901.0, 1, 98_950);
        assert_eq!(tr.times()[9], Some(98_950));
        // Restart: the clock goes back to 0.
        tr.feed(&pts, 0, 60.0, 1, 98_950);
        assert!(tr.times().iter().all(Option::is_none));
    }

    #[test]
    fn live_block_has_delta_distance_to_go_and_the_next_split() {
        let (conn, _) = db();
        let r = load(&conn, "Fakeland Forest", "", "rally2").unwrap().unwrap();
        let mut tr = Tracker::default();
        tr.feed(&r.split_m, 0, 100.0, 0, 0);
        tr.feed(&r.split_m, 10_500, 290.0, 0, 0);
        let g = ac::Graphics { status: 2, current_ms: 10_500, distance_traveled: 290.0, norm_pos: 290.0 / 2000.0, ..Default::default() };
        let l = live(&g, 2000.0, Some(&r), &tr);
        assert_eq!((l.dist_m, l.to_go_m, l.stage_m, l.next), (190.0, 1610.0, 1800.0, 1));
        // The reference was at 290 m after 10.556 s.
        assert!(l.delta_ms.is_some_and(|d| (d + 56).abs() <= 5), "{:?}", l.delta_ms);
        assert!(!l.finish_estimated);
        // No run of this stage yet: splits every 10% of the spline, to its end.
        let l = live(&g, 2000.0, None, &Tracker::default());
        assert_eq!((l.to_go_m, l.splits.len(), l.delta_ms, l.finish_estimated), (1710.0, 10, None, true));
    }
}
