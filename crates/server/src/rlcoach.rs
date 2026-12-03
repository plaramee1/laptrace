//! Coaching from the RL driver (#208): per-corner tips from the RL ghost's lap
//! against the player's best, shown on the compare page and spoken by the coach.
//!
//! - **Tips**: every corner of the track's one corner list (`corners`), measured
//!   through its zone (`cornercoach::Section`, the windows the corner times use)
//!   on the ghost and on the player's PB lap, with `cornercoach::read`: brake point,
//!   minimum speed, how tight the apex is (driver's left = (fz, -fx)), full
//!   throttle and the speed at the end of the zone. A corner gets a tip when
//!   the ghost is at least `MIN_GAIN_S` quicker through it and at least one of
//!   those is past its threshold; the two furthest past make the sentence
//!   ("T10: brake 12 m later, carry 20 km/h more to the apex"). Tips are ranked
//!   by the time the ghost gains there.
//! - **The ideal lap**: per corner, the player's quickest pass among their fastest
//!   valid laps (what their ideal lap is stitched from) is compared too, so a tip
//!   says when the player has already been that quick there on another lap.
//! - **Track edges**: no tip from a corner where the ghost runs past the edges
//!   (its centre more than `OFF_M` outside: all four wheels off). Edges as
//!   /api/track-edges: the AI line for AC, the driven road for EVO/ACC.
//! - **Live** (coach mode, practice only): one tip at a time, the top one not
//!   done yet, said before that corner's braking zone with the corner coach's
//!   timing (`cornercoach::trigger_m`, dropped when it could no longer end
//!   before the brake point). After the pass it checks the tip's first measure:
//!   applied when it moved at least half way from the PB lap's value to the
//!   ghost's. Applied: the next tip. Not applied after `TRIES` passes: the next
//!   tip too. Off while the corner coach trains a section the player picked, and
//!   with the switch on the compare page (setting `rlcoach_live`).

use crate::cornercoach::{self, read, Out, Pass, Read, Section, Tick};
use crate::corners::{self, TrackCorner};
use crate::edges::{self, Edges};
use crate::engineer::{capitalize, say_diff, words, Chattiness};
use crate::practice::Say;
use crate::recorder;
use crate::store;
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

// ---------------------------------------------------------------- tuning

/// The live call's message kind (the engineer lets it through on the approach, as the corner coach's).
pub const KIND: &str = "rlcoach";
/// A corner gets a tip when the ghost is at least this much quicker through it, seconds.
pub const MIN_GAIN_S: f32 = 0.03;
/// The ghost's centre this far past an edge is off the track (a car is ~1.9 m wide), metres.
pub const OFF_M: f32 = 1.0;
/// Worth saying from: metres of brake point, km/h at the apex or the exit,
/// metres of full throttle, metres tighter at the apex.
pub(crate) const BRAKE_M: f32 = 10.0;
const SPEED_KMH: f32 = 3.0;
const EXIT_KMH: f32 = 3.0;
pub(crate) const THROTTLE_M: f32 = 15.0;
const WIDE_M: f32 = 1.0;
/// The player's fastest valid laps searched for their best pass through each corner.
const IDEAL_LAPS: usize = 20;
/// Applied when the measure moved at least this share of the way to the ghost's.
const APPLIED: f32 = 0.5;
/// Passes with a tip said before moving on to the next one.
pub const TRIES: u32 = 3;
/// A section without braking: the call ends this far before the apex, metres.
const NO_BRAKE_M: f32 = 80.0;
/// A hole longer than this ends the pass (a reset, the pits), metres.
const MAX_GAP_M: f32 = 60.0;
/// Pass times closer than this are the same, seconds.
const SAME_S: f32 = 0.05;

// ---------------------------------------------------------------- tips

/// What a tip measures, to check on the next pass whether it was applied.
/// In driving order: the two said are said in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// Brake point, metres into the zone (larger = later).
    Brake,
    /// Slowest speed around the apex, km/h.
    MinSpeed,
    /// Metres wider than the ghost at the apex.
    Wide,
    /// Full throttle, metres after the apex (smaller = sooner).
    Throttle,
    /// Speed at the end of the zone, km/h.
    Exit,
}

/// One thing the ghost does differently in a corner.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub measure: Measure,
    /// How far past its threshold (ranks the items of a corner).
    pub score: f32,
    /// "brake 12 m later"
    pub text: String,
    /// "brake twelve metres later"
    pub speech: String,
    /// The player's PB lap's value and the ghost's.
    pub base: f32,
    pub target: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Tip {
    pub n: u32,
    pub dir: &'static str,
    /// Apex and the corner's zone in lap metres, for zooming the charts.
    pub apex_m: f32,
    pub from_m: f32,
    pub to_m: f32,
    /// Seconds the ghost is quicker through the zone than the PB lap.
    pub gain_s: f32,
    /// The player's quickest pass through the zone among their fastest laps: its lap,
    /// and the ghost's gain on it (negative = the player has been quicker there).
    pub best_lap_id: Option<i64>,
    pub best_gain_s: Option<f32>,
    pub items: Vec<Item>,
    /// "T10: brake 12 m later, carry 20 km/h more to the apex"
    pub text: String,
    /// "Turn ten, brake twelve metres later and carry twenty k p h more to the apex."
    pub speech: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub ghost_id: i64,
    pub ghost_ms: i32,
    pub pb_id: i64,
    pub pb_ms: i32,
    /// Ranked by `gain_s`, largest first.
    pub tips: Vec<Tip>,
    /// Corners left out because the ghost runs past the track edges there.
    pub off_track: Vec<u32>,
    /// The edges checked were built from driven laps, not the game's own.
    pub edges_approx: bool,
    pub edges_known: bool,
}

/// One lap as stored: (laps.id, lap_ms, decoded columns).
pub type LapCols<'a> = (i64, i32, &'a [Vec<f32>]);

fn round5(m: f32) -> u32 {
    ((m / 5.0).round() * 5.0).max(5.0) as u32
}

/// `v` at `r`, linearly between samples.
fn at(p: &Pass, v: &[f32], r: f32) -> f32 {
    let i = p.r.partition_point(|&x| x < r);
    if i == 0 {
        return v[0];
    }
    if i >= p.r.len() {
        return v[v.len() - 1];
    }
    let (a, b) = (p.r[i - 1], p.r[i]);
    let f = if b > a { (r - a) / (b - a) } else { 1.0 };
    v[i - 1] + (v[i] - v[i - 1]) * f
}

/// Metres the pass at `read` is wider than the ghost at its apex (positive = to the outside).
fn wide_of(dir: &str, me: &Read, ghost: &Read) -> Option<f32> {
    let inside = match dir {
        "L" => 1.0,
        "R" => -1.0,
        _ => return None,
    };
    let (fx, fz) = ghost.heading;
    if fx == 0.0 && fz == 0.0 {
        return None;
    }
    let (dx, dz) = (me.apex_xz.0 - ghost.apex_xz.0, me.apex_xz.1 - ghost.apex_xz.1);
    let left = dx * fz + dz * -fx;
    Some(-left * inside)
}

/// The value of `m` on a pass (read `me`), against the ghost's read.
fn measure(m: Measure, dir: &str, sec: &Section, p: &Pass, me: &Read, ghost: &Read) -> Option<f32> {
    match m {
        Measure::Brake => me.brake_r,
        Measure::MinSpeed => Some(me.min_kmh),
        Measure::Wide => wide_of(dir, me, ghost),
        Measure::Throttle => me.full_m,
        Measure::Exit => Some(at(p, &p.speed, sec.span)),
    }
}

/// Every difference worth a tip, furthest past its threshold first.
pub fn items(dir: &str, sec: &Section, me_p: &Pass, me: &Read, gh_p: &Pass, gh: &Read) -> Vec<Item> {
    let mut out = Vec::new();
    let mut add = |measure, score: f32, text: String, speech: String, base: f32, target: f32| out.push(Item { measure, score, text, speech, base, target });
    if let (Some(lb), Some(gb)) = (me.brake_r, gh.brake_r) {
        let later = gb - lb;
        let m = round5(later.abs());
        if later >= BRAKE_M {
            add(Measure::Brake, later / BRAKE_M, format!("brake {m} m later"), format!("brake {} metres later", words(m)), lb, gb);
        } else if -later >= BRAKE_M {
            add(Measure::Brake, -later / BRAKE_M, format!("brake {m} m earlier"), format!("brake {} metres earlier", words(m)), lb, gb);
        }
    }
    let dv = gh.min_kmh - me.min_kmh;
    if dv >= SPEED_KMH {
        let v = dv.round() as u32;
        add(Measure::MinSpeed, dv / SPEED_KMH, format!("carry {v} km/h more to the apex"), format!("carry {} k p h more to the apex", words(v)), me.min_kmh, gh.min_kmh);
    }
    if let Some(w) = wide_of(dir, me, gh).filter(|w| *w >= WIDE_M) {
        let m = w.round().max(1.0) as u32;
        let unit = if m == 1 { "metre" } else { "metres" };
        add(Measure::Wide, w / WIDE_M, format!("{m} m tighter at the apex"), format!("{} {unit} tighter at the apex", words(m)), w, 0.0);
    }
    if let (Some(lf), Some(gf)) = (me.full_m, gh.full_m) {
        if lf - gf >= THROTTLE_M {
            let m = round5(lf - gf);
            add(Measure::Throttle, (lf - gf) / THROTTLE_M, format!("full throttle {m} m sooner"), format!("full throttle {} metres sooner", words(m)), lf, gf);
        }
    }
    let (le, ge) = (at(me_p, &me_p.speed, sec.span), at(gh_p, &gh_p.speed, sec.span));
    if ge - le >= EXIT_KMH {
        let v = (ge - le).round() as u32;
        add(Measure::Exit, (ge - le) / EXIT_KMH, format!("{v} km/h more on the exit"), format!("{} k p h more on the exit", words(v)), le, ge);
    }
    // The two furthest past their thresholds are said, in driving order; the
    // first of them is what the next pass is checked on.
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    let k = out.len().min(2);
    out[..k].sort_by_key(|i| i.measure);
    out
}

/// "T10: brake 12 m later, carry 20 km/h more to the apex" and its spoken form.
pub fn sentence(n: u32, items: &[Item]) -> (String, String) {
    let top: Vec<&Item> = items.iter().take(2).collect();
    let text = format!("T{n}: {}", top.iter().map(|i| i.text.as_str()).collect::<Vec<_>>().join(", "));
    let speech = format!("Turn {}, {}.", words(n), top.iter().map(|i| i.speech.as_str()).collect::<Vec<_>>().join(" and "));
    (text, speech)
}

/// The ghost's centre runs more than `OFF_M` past an edge somewhere in the zone.
pub fn off_track(e: &Edges, sec: &Section, p: &Pass) -> bool {
    let n = e.center.len();
    if n < 3 || e.left.len() != n || e.right.len() != n {
        return false;
    }
    let mut prev: Option<usize> = None;
    for i in 0..p.r.len() {
        if !(0.0..=sec.span).contains(&p.r[i]) {
            continue;
        }
        let (x, z) = (p.x[i], p.z[i]);
        let d2 = |j: usize| (e.center[j][0] - x).powi(2) + (e.center[j][1] - z).powi(2);
        let j = match prev {
            Some(k) => (-60isize..=60).map(|o| (k as isize + o).rem_euclid(n as isize) as usize).min_by(|&a, &b| d2(a).total_cmp(&d2(b))).unwrap(),
            None => (0..n).min_by(|&a, &b| d2(a).total_cmp(&d2(b))).unwrap(),
        };
        prev = Some(j);
        let c = e.center[j];
        let (px, pz) = (x - c[0], z - c[1]);
        for side in [e.left[j], e.right[j]] {
            let (sx, sz) = (side[0] - c[0], side[1] - c[1]);
            let half = (sx * sx + sz * sz).sqrt();
            if half < 0.1 {
                continue;
            }
            if (px * sx + pz * sz) / half > half + OFF_M {
                return true;
            }
        }
    }
    false
}

/// One corner's measures, kept for the live check.
#[derive(Clone, Debug)]
pub struct Corner {
    pub tip: Tip,
    pub sec: Section,
    pub ghost_read: Read,
    pub pb_ms: f32,
    /// Where the call must end before: the earlier of the PB lap's and the ghost's brake points (r).
    pub target_r: f32,
}

/// Tips for a track from the ghost lap against the player's PB (and their other fast laps).
pub fn tips(list: &[TrackCorner], len_m: f32, pb: LapCols, ghost: LapCols, others: &[LapCols], e: Option<&Edges>) -> (Report, Vec<Corner>) {
    let mut out = Vec::new();
    let mut off = Vec::new();
    for c in list {
        let Some(sec) = Section::new(list, len_m, c.n, c.n) else { continue };
        let (Some(pp), Some(gp)) = (Pass::of_lap(&sec, pb.2, pb.1), Pass::of_lap(&sec, ghost.2, ghost.1)) else { continue };
        let (Some(pt), Some(gt)) = (pp.time_ms(sec.span), gp.time_ms(sec.span)) else { continue };
        let gain = (pt - gt) / 1000.0;
        if gain < MIN_GAIN_S {
            continue;
        }
        if e.is_some_and(|e| off_track(e, &sec, &gp)) {
            off.push(c.n);
            continue;
        }
        let (pr, gr) = (read(&sec, &pp), read(&sec, &gp));
        let (Some(pr), Some(gr)) = (pr.into_iter().next(), gr.into_iter().next()) else { continue };
        let its = items(c.dir, &sec, &pp, &pr, &gp, &gr);
        if its.is_empty() {
            continue;
        }
        let best = others
            .iter()
            .chain(std::iter::once(&pb))
            .filter_map(|l| Pass::of_lap(&sec, l.2, l.1).and_then(|p| p.time_ms(sec.span)).map(|t| (l.0, t)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let (text, speech) = sentence(c.n, &its);
        let apex_r = sec.rel(c.apex);
        let target_r = [pr.brake_r, gr.brake_r].into_iter().flatten().reduce(f32::min).unwrap_or(apex_r - NO_BRAKE_M).max(0.0);
        let from_m = (c.apex * len_m - apex_r).rem_euclid(len_m);
        let tip = Tip {
            n: c.n,
            dir: c.dir,
            apex_m: c.apex * len_m,
            from_m,
            to_m: from_m + sec.span,
            gain_s: gain,
            best_lap_id: best.map(|b| b.0),
            best_gain_s: best.map(|b| (b.1 - gt) / 1000.0),
            items: its,
            text,
            speech,
        };
        out.push(Corner { tip, sec, ghost_read: gr, pb_ms: pt, target_r });
    }
    out.sort_by(|a, b| b.tip.gain_s.total_cmp(&a.tip.gain_s));
    let report = Report {
        ghost_id: ghost.0,
        ghost_ms: ghost.1,
        pb_id: pb.0,
        pb_ms: pb.1,
        tips: out.iter().map(|c| c.tip.clone()).collect(),
        off_track: off,
        edges_approx: e.is_some_and(|e| e.approx),
        edges_known: e.is_some(),
    };
    (report, out)
}

// ---------------------------------------------------------------- from the database

static AC_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Where AC is installed (its AI line holds the track edges). Call once at start-up.
pub fn init(ac_root: PathBuf) {
    let _ = AC_ROOT.set(ac_root);
}

/// The combo's fastest finished ghost: (id, lap_ms, samples).
fn ghost_lap(conn: &Connection, ctx: &store::Context) -> rusqlite::Result<Option<(i64, i32, Vec<u8>)>> {
    conn.query_row(
        "SELECT id, lap_ms, samples FROM laps
          WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4 AND source = 'ghost' AND valid = 1 AND kind = 'timed' AND lap_ms > 0
          ORDER BY lap_ms, id LIMIT 1",
        params![ctx.game, ctx.track, ctx.layout, ctx.car],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()
}

/// The track's edges, as /api/track-edges gives them.
pub fn edges_for(conn: &Connection, game: &str, track: &str, layout: &str) -> Option<Edges> {
    if game.is_empty() || game == "ac" {
        if let Some(e) = AC_ROOT.get().and_then(|root| edges::find(root, track, layout)).and_then(|p| std::fs::read(p).ok()).and_then(|b| edges::parse(&b)) {
            return Some(e);
        }
    }
    let blobs = store::track_paths(conn, game, track, layout, 60).ok()?;
    let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).unwrap_or(0);
    let paths: Vec<edges::Path2> = blobs
        .iter()
        .map(|b| {
            let mut c = recorder::decode_columns(b);
            edges::Path2 { x: std::mem::take(&mut c[col("x")]), z: std::mem::take(&mut c[col("z")]), speed: std::mem::take(&mut c[col("speed_kmh")]) }
        })
        .collect();
    edges::from_laps(&paths)
}

/// Tips for a car/track, or None without a ghost or a valid lap of the player's.
pub fn for_combo(conn: &Connection, ctx: &store::Context) -> Option<(Report, Vec<Corner>)> {
    let (gid, gms, gblob) = ghost_lap(conn, ctx).ok()??;
    let (pid, pms, pblob) = store::best_lap(conn, ctx).ok()??;
    let len = conn
        .query_row("SELECT track_length_m FROM laps WHERE id = ?1", [pid], |r| r.get::<_, f64>(0))
        .ok()
        .map(|v| v as f32)
        .filter(|v| *v > 0.0)
        .unwrap_or(ctx.track_length_m);
    let list = corners::for_track(conn, &ctx.game, &ctx.track, &ctx.layout).corners.clone();
    let gcols = recorder::decode_columns(&gblob);
    let pcols = recorder::decode_columns(&pblob);
    let mut laps = store::valid_laps(conn, ctx).unwrap_or_default();
    laps.sort_by_key(|l| l.1);
    let others: Vec<(i64, i32, Vec<Vec<f32>>)> = laps.into_iter().filter(|l| l.0 != pid).take(IDEAL_LAPS).map(|l| (l.0, l.1, recorder::decode_columns(&l.3))).collect();
    let others: Vec<LapCols> = others.iter().map(|o| (o.0, o.1, o.2.as_slice())).collect();
    let e = edges_for(conn, &ctx.game, &ctx.track, &ctx.layout);
    Some(tips(&list, len, (pid, pms, &pcols), (gid, gms, &gcols), &others, e.as_ref()))
}

// ---------------------------------------------------------------- live

/// The tips for the combo being driven (the lap writer reloads them with the reference lap).
struct LivePlan {
    key: String,
    ids: (i64, i64),
    corners: Vec<Corner>,
}

fn live_plan() -> &'static RwLock<Option<Arc<LivePlan>>> {
    static L: OnceLock<RwLock<Option<Arc<LivePlan>>>> = OnceLock::new();
    L.get_or_init(RwLock::default)
}

static ENABLED: AtomicBool = AtomicBool::new(true);
const SETTING: &str = "rlcoach_live";

/// main.rs, with the reference lap: the tips for the car/track being driven.
pub fn load_live(conn: &Connection, ctx: &store::Context) {
    ENABLED.store(store::setting(conn, SETTING).as_deref() != Some("false"), Ordering::Relaxed);
    let plan = for_combo(conn, ctx).map(|(r, corners)| {
        eprintln!("rlcoach: {} tips for {} from ghost lap {} (off track: {:?})", r.tips.len(), ctx.combo(), r.ghost_id, r.off_track);
        Arc::new(LivePlan { key: cornercoach::track_key(&ctx.game, &ctx.track, &ctx.layout), ids: (r.ghost_id, r.pb_id), corners })
    });
    *live_plan().write().unwrap() = plan;
}

/// What happened to a tip once said.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Applied,
    NotYet,
    GaveUp,
}

/// The live coach: one per engineer (in `practice::Practice`).
#[derive(Default)]
pub struct Live {
    ids: Option<(i64, i64)>,
    key: String,
    corners: Vec<Corner>,
    /// Index into `corners` of the tip being worked on.
    idx: usize,
    tries: u32,
    cur: Option<Pass>,
    prev: Option<(f32, Tick)>,
    called: bool,
    /// Said for the pass under way.
    said: bool,
    holding: bool,
}

impl Live {
    /// Work through `corners` (ranked) from the top.
    pub fn set(&mut self, corners: Vec<Corner>) {
        *self = Live { corners, ..Live::default() };
    }

    /// The tip being worked on.
    pub fn current(&self) -> Option<&Tip> {
        self.corners.get(self.idx).map(|c| &c.tip)
    }

    /// New tips for the same track (the RL shadow's run grew a lap, #246): the
    /// corners already done stay done, and the tip being worked on keeps its
    /// tries and the pass under way when it is still there.
    pub fn update(&mut self, corners: Vec<Corner>) {
        let done: Vec<Corner> = self.corners[..self.idx.min(self.corners.len())].to_vec();
        let cur = self.current().map(|t| t.n);
        let mut fresh: Vec<Corner> = corners.into_iter().filter(|c| !done.iter().any(|d| d.tip.n == c.tip.n)).collect();
        match cur.and_then(|n| fresh.iter().position(|c| c.tip.n == n)) {
            Some(i) => {
                let c = fresh.remove(i);
                fresh.insert(0, c);
            }
            None => {
                self.tries = 0;
                self.cur = None;
                self.called = false;
                self.said = false;
                self.holding = false;
            }
        }
        self.idx = done.len();
        self.corners = done;
        self.corners.extend(fresh);
    }

    /// A call is coming up: other non-urgent messages wait.
    pub fn holding(&self) -> bool {
        self.holding
    }

    fn follow_live(&mut self) {
        let p = live_plan().read().unwrap().clone();
        let ids = p.as_ref().map(|p| p.ids);
        if ids == self.ids {
            return;
        }
        // A new PB keeps the progress through the tips that are still there.
        let done: Vec<u32> = self.corners[..self.idx.min(self.corners.len())].iter().map(|c| c.tip.n).collect();
        let same_track = p.as_ref().is_some_and(|p| p.key == self.key);
        self.set(p.as_ref().map(|p| p.corners.clone()).unwrap_or_default());
        if same_track {
            self.corners.retain(|c| !done.contains(&c.tip.n));
        }
        self.ids = ids;
        self.key = p.map(|p| p.key.clone()).unwrap_or_default();
    }

    /// One engineer tick. `on`: coach mode, on track, no yellow.
    pub fn feed(&mut self, on: bool, t: &Tick) -> Vec<Out> {
        let on = on && ENABLED.load(Ordering::Relaxed);
        if on {
            self.follow_live();
        }
        // The corner coach's own pick wins: one coach on the radio at a time.
        let training = !self.key.is_empty() && cornercoach::training(&self.key).is_some_and(|t| t.source != "focus");
        let out = self.step(on && !training, t);
        for o in &out {
            log(o, t);
        }
        out
    }

    pub fn step(&mut self, on: bool, t: &Tick) -> Vec<Out> {
        let mut out = Vec::new();
        self.holding = false;
        let Some(c) = self.corners.get(self.idx).cloned().filter(|_| on) else {
            self.cur = None;
            self.prev = None;
            self.said = false;
            return out;
        };
        let sec = &c.sec;
        let r = sec.rel(t.pos);
        let push = |p: &mut Pass, r: f32, t: &Tick| {
            p.r.push(r);
            p.t_ms.push(t.now_ms as f32);
            p.speed.push(t.speed_kmh);
            p.gas.push(t.gas);
            p.brake.push(t.brake);
            p.steer.push(t.steer);
            p.x.push(t.x);
            p.z.push(t.z);
        };
        if let Some(p) = self.cur.as_mut() {
            let lr = p.r.last().copied().unwrap_or(f32::NEG_INFINITY);
            if r < lr - 1.0 || r - lr > MAX_GAP_M {
                self.cur = None; // a jump: a reset, the pits
                self.said = false;
            } else {
                push(p, r, t);
                if r > sec.span {
                    let p = self.cur.take().unwrap();
                    out.extend(self.finish(&c, &p));
                }
            }
        } else if (0.0..=sec.span).contains(&r) {
            if let Some((qr, q)) = self.prev.filter(|(qr, _)| *qr < 0.0 && r - qr <= MAX_GAP_M) {
                let mut p = Pass::default();
                push(&mut p, qr, &q);
                push(&mut p, r, t);
                self.cur = Some(p);
            }
        }
        if r > sec.span {
            self.called = false;
        }
        self.prev = Some((r, *t));

        // The call, before the brake point.
        if !self.called && r < sec.span && self.corners.get(self.idx).is_some_and(|x| x.tip.n == c.tip.n) {
            let rem = c.target_r - r;
            let secs = cornercoach::speech_s(&c.tip.speech, t.voice_speed);
            let trig = cornercoach::trigger_m(t.speed_kmh, secs);
            self.holding = rem > 0.0 && rem <= trig + t.speed_kmh / 3.6 * cornercoach::HOLD_S;
            if rem > 0.0 && rem <= trig {
                self.called = true;
                let spare_s = (rem - cornercoach::last_moment_m(t.speed_kmh, secs)) / (t.speed_kmh.max(1.0) / 3.6);
                if spare_s >= 0.0 {
                    self.said = true;
                    let until_ms = t.now_ms + (spare_s * 1000.0) as u64;
                    let say = Say { kind: KIND, high: true, level: Chattiness::Normal, text: format!("RL: {}", c.tip.text), speech: c.tip.speech.clone() };
                    out.push(Out::Call { say, until_ms, before_m: rem });
                }
            }
        }
        out
    }

    /// After a pass with the tip said: was it applied?
    fn finish(&mut self, c: &Corner, p: &Pass) -> Vec<Out> {
        if !std::mem::take(&mut self.said) {
            return Vec::new();
        }
        let Some(ms) = p.time_ms(c.sec.span) else { return Vec::new() };
        let Some(me) = read(&c.sec, p).into_iter().next() else { return Vec::new() };
        let (v, said) = judge(c, p, &me, ms, self.tries + 1);
        match v {
            Verdict::Applied | Verdict::GaveUp => {
                self.idx += 1;
                self.tries = 0;
            }
            Verdict::NotYet => self.tries += 1,
        }
        vec![Out::After(said)]
    }
}

/// Whether the tip's first measure moved at least `APPLIED` of the way from the
/// PB lap's value to the ghost's, and what to say about it. `tries` counts this pass.
pub fn judge(c: &Corner, p: &Pass, me: &Read, ms: f32, tries: u32) -> (Verdict, Say) {
    let n = c.tip.n;
    let d = (ms - c.pb_ms) / 1000.0;
    let item = &c.tip.items[0];
    let now = measure(item.measure, c.tip.dir, &c.sec, p, me, &c.ghost_read);
    let span = item.target - item.base;
    let share = now.map(|v| if span.abs() > 1e-3 { (v - item.base) / span } else { 1.0 });
    let applied = share.is_some_and(|s| s >= APPLIED);
    let time = if d.abs() < SAME_S {
        ("same time".to_string(), "Same time.".to_string())
    } else {
        let w = capitalize(&say_diff((d.abs() * 1000.0).round() as i32));
        if d < 0.0 {
            (format!("−{:.2} s", -d), format!("{w} quicker."))
        } else {
            (format!("+{:.2} s", d), format!("{w} slower."))
        }
    };
    let pct = share.map_or(String::from("–"), |s| format!("{:.0}%", (s * 100.0).clamp(-999.0, 999.0)));
    let (v, text, speech) = if applied {
        (Verdict::Applied, format!("T{n}: tip applied ({pct}), {} vs PB", time.0), format!("Turn {}, that's it. {}", words(n), time.1))
    } else if tries >= TRIES {
        (Verdict::GaveUp, format!("T{n}: not applied after {tries} laps, next tip"), format!("Turn {}, let's leave that one for now.", words(n)))
    } else {
        (Verdict::NotYet, format!("T{n}: not yet ({pct} of the way), {} vs PB", time.0), format!("Turn {}, not yet. {}", words(n), time.1))
    };
    (v, Say { kind: "rlresult", high: false, level: Chattiness::Normal, text, speech })
}

// ---------------------------------------------------------------- what was said

#[derive(Clone, Debug, Serialize)]
pub struct Logged {
    pub at_ms: i64,
    /// "call" or "result".
    pub kind: &'static str,
    pub text: String,
    pub before_m: Option<f32>,
    pub kmh: Option<f32>,
}

fn said_log() -> &'static Mutex<VecDeque<Logged>> {
    static L: OnceLock<Mutex<VecDeque<Logged>>> = OnceLock::new();
    L.get_or_init(Mutex::default)
}

fn log(o: &Out, t: &Tick) {
    let at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let (kind, s, before_m) = match o {
        Out::Call { say, before_m, .. } => ("call", say, Some(*before_m)),
        Out::After(say) => ("result", say, None),
    };
    eprintln!("rlcoach: {kind} \"{}\" at lap {:.3}, {:.0} km/h", s.text, t.pos, t.speed_kmh);
    let mut l = said_log().lock().unwrap();
    l.push_front(Logged { at_ms, kind, text: s.text.clone(), before_m, kmh: (kind == "call").then_some(t.speed_kmh) });
    l.truncate(20);
}

// ---------------------------------------------------------------- HTTP

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/rlcoach", get(get_http).put(put_http))
}

#[derive(Deserialize)]
struct ComboQuery {
    #[serde(default)]
    game: String,
    track: String,
    #[serde(default)]
    layout: String,
    car: String,
}

#[derive(Serialize)]
struct View {
    report: Option<Report>,
    /// Coach mode speaks the tips.
    live_on: bool,
    /// It is the combo being driven: the tip being worked on and what was said.
    live: bool,
    said: Vec<Logged>,
}

async fn get_http(State(app): State<Shared>, Query(q): Query<ComboQuery>) -> Result<Json<View>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let game = if q.game.is_empty() { "ac".to_string() } else { q.game };
        let ctx = store::Context { game, track: q.track, layout: q.layout, car: q.car, driver: String::new(), track_length_m: 0.0 };
        let report = for_combo(&conn, &ctx).map(|r| r.0);
        let key = cornercoach::track_key(&ctx.game, &ctx.track, &ctx.layout);
        let live = live_plan().read().unwrap().as_ref().is_some_and(|p| p.key == key && report.as_ref().is_some_and(|r| p.ids == (r.ghost_id, r.pb_id)));
        Ok(Json(View {
            report,
            live_on: store::setting(&conn, SETTING).as_deref() != Some("false"),
            live,
            said: if live { said_log().lock().unwrap().iter().cloned().collect() } else { Vec::new() },
        }))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(Deserialize)]
struct Put {
    on: bool,
}

async fn put_http(State(app): State<Shared>, Json(b): Json<Put>) -> Result<Json<serde_json::Value>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        store::set_setting(&conn, SETTING, if b.on { "true" } else { "false" }).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        ENABLED.store(b.on, Ordering::Relaxed);
        Ok(Json(serde_json::json!({ "on": b.on })))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: f32 = 2000.0;

    fn corner(n: u32, apex_m: f32, dir: &'static str) -> TrackCorner {
        TrackCorner { n, apex: apex_m / LEN, start: (apex_m - 40.0) / LEN, end: (apex_m + 40.0) / LEN, dir, min_radius: 40.0 }
    }

    fn list() -> Vec<TrackCorner> {
        vec![corner(1, 400.0, "R"), corner(2, 1000.0, "L"), corner(3, 1600.0, "R")]
    }

    /// How a lap takes every corner (driving along +x; driver's left is −z).
    #[derive(Clone, Copy)]
    struct Drive {
        brake_m: f32,
        min_kmh: f32,
        /// To the outside at the apex, metres (left corners: +z).
        wide_m: f32,
        /// Lateral offset everywhere in turn 3's zone (off the track when large).
        t3_z: f32,
    }

    const ME: Drive = Drive { brake_m: 120.0, min_kmh: 90.0, wide_m: 0.0, t3_z: 0.0 };

    /// A whole lap's columns (recorder::FIELDS), sampled every 2 m; per corner the
    /// same shape, with `per` overriding turn 2 or 3.
    fn lap(d: impl Fn(u32) -> Drive) -> (i32, Vec<Vec<f32>>) {
        let mut cols = vec![Vec::new(); recorder::FIELDS.len()];
        let mut t = 0.0f32;
        let mut m = 0.0f32;
        while m < LEN {
            let c = list().into_iter().min_by(|a, b| (a.apex * LEN - m).abs().total_cmp(&(b.apex * LEN - m).abs())).unwrap();
            let dr = d(c.n);
            let apex = c.apex * LEN;
            let bp = apex - dr.brake_m;
            let v = if m < bp {
                250.0
            } else if m < apex - 20.0 {
                250.0 + (dr.min_kmh - 250.0) * (m - bp) / (apex - 20.0 - bp)
            } else if m < apex + 10.0 {
                dr.min_kmh
            } else {
                (dr.min_kmh + (m - apex - 10.0) * 0.8).min(250.0)
            };
            let brake = if m >= bp && m < apex - 30.0 { 0.9 } else { 0.0 };
            let gas = if m < bp || m >= apex + 10.0 { 1.0 } else { 0.0 };
            let steer = if (apex - 50.0..apex + 40.0).contains(&m) { 0.4 } else { 0.0 };
            let mut z = if (apex - 30.0..apex + 30.0).contains(&m) { dr.wide_m } else { 0.0 };
            if c.n == 3 {
                z += dr.t3_z;
            }
            let row = [t, m / LEN, v, gas, brake, steer, 3.0, 5000.0, m, 0.0, z, 0.0];
            for (i, x) in row.iter().enumerate() {
                cols[i].push(*x);
            }
            t += 2.0 / (v / 3.6) * 1000.0;
            m += 2.0;
        }
        (t as i32, cols)
    }

    /// A straight road along x, 6 m either side.
    fn road() -> Edges {
        let n = (LEN / 2.0) as usize;
        let xs: Vec<f32> = (0..n).map(|i| i as f32 * 2.0).collect();
        Edges {
            center: xs.iter().map(|&x| [x, 0.0]).collect(),
            left: xs.iter().map(|&x| [x, -6.0]).collect(),
            right: xs.iter().map(|&x| [x, 6.0]).collect(),
            d: xs.clone(),
            speed: vec![100.0; n],
            radius: vec![1000.0; n],
            length: LEN,
            approx: false,
            laps: 0,
        }
    }

    fn report(ghost: impl Fn(u32) -> Drive, others: &[(i64, i32, Vec<Vec<f32>>)]) -> (Report, Vec<Corner>) {
        let (pms, p) = lap(|_| ME);
        let (gms, g) = lap(ghost);
        let o: Vec<LapCols> = others.iter().map(|o| (o.0, o.1, o.2.as_slice())).collect();
        tips(&list(), LEN, (1, pms, &p), (9, gms, &g), &o, Some(&road()))
    }

    #[test]
    fn tips_ranked_by_time_with_the_two_biggest_differences() {
        // Turn 2: much later braking and 20 km/h more; turn 1: a little more speed.
        let (r, _) = report(
            |n| match n {
                1 => Drive { min_kmh: 96.0, ..ME },
                2 => Drive { brake_m: 95.0, min_kmh: 110.0, ..ME },
                _ => ME,
            },
            &[],
        );
        assert_eq!(r.tips.iter().map(|t| t.n).collect::<Vec<_>>(), [2, 1], "{r:?}");
        let t2 = &r.tips[0];
        assert!(t2.gain_s > r.tips[1].gain_s);
        assert_eq!(t2.text, "T2: brake 25 m later, carry 20 km/h more to the apex");
        assert_eq!(t2.speech, "Turn two, brake twenty-five metres later and carry twenty k p h more to the apex.");
        assert_eq!(r.tips[1].text, "T1: carry 6 km/h more to the apex");
        assert!(r.off_track.is_empty());
    }

    #[test]
    fn apex_offset_and_exit() {
        // The player wide in the left-hander: the ghost is 2 m tighter.
        let (pms, p) = lap(|n| if n == 2 { Drive { wide_m: 2.0, ..ME } } else { ME });
        let (gms, g) = lap(|n| if n == 2 { Drive { min_kmh: 95.0, ..ME } } else { ME });
        let (r, _) = tips(&list(), LEN, (1, pms, &p), (9, gms, &g), &[], None);
        let t = r.tips.iter().find(|t| t.n == 2).expect("turn 2");
        let ms: Vec<Measure> = t.items.iter().map(|i| i.measure).collect();
        assert!(ms.contains(&Measure::Wide), "{t:?}");
        assert!(ms.contains(&Measure::MinSpeed), "{t:?}");
        assert!(t.items.iter().any(|i| i.text == "2 m tighter at the apex"), "{t:?}");
    }

    #[test]
    fn no_tip_where_the_ghost_is_slower_or_off_the_track() {
        let (r, _) = report(
            |n| match n {
                2 => Drive { min_kmh: 80.0, ..ME },                         // slower
                3 => Drive { brake_m: 90.0, min_kmh: 120.0, t3_z: 8.0, ..ME }, // quicker, but 2 m past the edge
                _ => ME,
            },
            &[],
        );
        assert!(r.tips.is_empty(), "{:?}", r.tips);
        assert_eq!(r.off_track, [3]);
        // Inside the edges (1 m past the painted line is the limit), it counts.
        let (r, _) = report(|n| if n == 3 { Drive { brake_m: 90.0, min_kmh: 120.0, t3_z: 6.5, ..ME } } else { ME }, &[]);
        assert_eq!(r.tips.iter().map(|t| t.n).collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn the_ideal_lap_says_where_the_player_has_already_been_as_quick() {
        let ghost = |n: u32| if n == 2 { Drive { brake_m: 100.0, min_kmh: 100.0, ..ME } } else { ME };
        let (oms, o) = lap(|n| if n == 2 { Drive { brake_m: 95.0, min_kmh: 104.0, ..ME } } else { ME });
        let (r, _) = report(ghost, &[(5, oms, o)]);
        let t = &r.tips[0];
        assert_eq!(t.best_lap_id, Some(5));
        assert!(t.best_gain_s.unwrap() < 0.0, "lap 5 beat the ghost there: {t:?}");
    }

    // ------------------------------------------------------------ live

    /// Feed a whole lap of `d` at 20 ms ticks from `t0`; returns what was said and the clock after.
    fn drive_lap(live: &mut Live, d: impl Fn(u32) -> Drive, t0: u64) -> (Vec<(f32, f32, Out)>, u64) {
        let (_, c) = lap(d);
        let mut out = Vec::new();
        let mut now = t0;
        for i in 0..c[0].len() {
            now = t0 + c[0][i] as u64;
            let t = Tick { now_ms: now, pos: c[1][i], speed_kmh: c[2][i], gas: c[3][i], brake: c[4][i], steer: c[5][i], x: c[8][i], z: c[10][i], voice_speed: 1.0 };
            for o in live.step(true, &t) {
                out.push((c[8][i], c[2][i], o));
            }
        }
        (out, now + 20)
    }

    fn live_for(ghost: impl Fn(u32) -> Drive) -> Live {
        let (_, corners) = report(ghost, &[]);
        let mut l = Live::default();
        l.set(corners);
        l
    }

    const G2: fn(u32) -> Drive = |n| if n == 2 { Drive { brake_m: 95.0, min_kmh: 110.0, ..ME } } else { ME };

    #[test]
    fn the_call_ends_before_the_brake_point() {
        let mut l = live_for(G2);
        let (out, _) = drive_lap(&mut l, |_| ME, 0);
        let calls: Vec<&(f32, f32, Out)> = out.iter().filter(|o| matches!(o.2, Out::Call { .. })).collect();
        assert_eq!(calls.len(), 1, "one call a lap: {out:?}");
        let (x, kmh, Out::Call { say, until_ms, before_m }) = calls[0] else { unreachable!() };
        assert_eq!(say.kind, KIND);
        assert_eq!(say.speech, "Turn two, brake twenty-five metres later and carry twenty k p h more to the apex.");
        // PB brakes 120 m before the 1000 m apex: made with time to say it all
        // at the speed then (still accelerating out of turn 1), with a second spare at most.
        let secs = cornercoach::speech_s(&say.speech, 1.0);
        let need = cornercoach::last_moment_m(*kmh, secs);
        assert!(*before_m >= need && *before_m <= cornercoach::trigger_m(*kmh, secs), "{before_m} m before braking at {kmh} km/h, {need} needed");
        assert!((*x - (880.0 - before_m)).abs() < 3.0, "made at {x} m");
        assert!(*until_ms > 0);
        assert!(!l.holding(), "past the corner nothing holds the radio");
    }

    #[test]
    fn too_late_on_the_approach_is_not_said() {
        let mut l = live_for(G2);
        // Joining the lap at 860 m (past the moment): no call this lap.
        let (_, c) = lap(|_| ME);
        let mut out = Vec::new();
        for i in 0..c[0].len() {
            if c[8][i] < 860.0 {
                continue;
            }
            let t = Tick { now_ms: c[0][i] as u64, pos: c[1][i], speed_kmh: c[2][i], gas: c[3][i], brake: c[4][i], steer: c[5][i], x: c[8][i], z: c[10][i], voice_speed: 1.0 };
            out.extend(l.step(true, &t));
        }
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn checks_the_next_pass_and_moves_on_when_applied() {
        let mut l = live_for(|n| match n {
            1 => Drive { min_kmh: 100.0, ..ME },
            2 => Drive { brake_m: 95.0, min_kmh: 110.0, ..ME },
            _ => ME,
        });
        assert_eq!(l.current().map(|t| t.n), Some(2));
        // Same as the PB: not yet.
        let (out, t) = drive_lap(&mut l, |_| ME, 0);
        let after: Vec<&Say> = out.iter().filter_map(|o| if let Out::After(s) = &o.2 { Some(s) } else { None }).collect();
        assert_eq!(after.len(), 1, "{out:?}");
        assert_eq!(after[0].speech, "Turn two, not yet. Same time.");
        assert_eq!(l.current().map(|t| t.n), Some(2));
        // Braking 20 m later (80 % of the way): applied, on to turn 1.
        let (out, _) = drive_lap(&mut l, |n| if n == 2 { Drive { brake_m: 100.0, ..ME } } else { ME }, t);
        let s = out.iter().find_map(|o| if let Out::After(s) = &o.2 { Some(s.clone()) } else { None }).unwrap();
        assert!(s.speech.starts_with("Turn two, that's it."), "{}", s.speech);
        assert!(s.text.contains("tip applied ("), "{}", s.text);
        assert_eq!(l.current().map(|t| t.n), Some(1));
    }

    #[test]
    fn gives_up_after_three_passes() {
        let mut l = live_for(G2);
        let mut t = 0;
        let mut last = Vec::new();
        for _ in 0..TRIES {
            let (out, t2) = drive_lap(&mut l, |_| ME, t);
            t = t2;
            last = out;
        }
        let s = last.iter().find_map(|o| if let Out::After(s) = &o.2 { Some(s.clone()) } else { None }).unwrap();
        assert_eq!(s.speech, "Turn two, let's leave that one for now.");
        assert!(l.current().is_none(), "only one tip");
        let (out, _) = drive_lap(&mut l, |_| ME, t);
        assert!(out.is_empty(), "nothing left to say");
    }

    #[test]
    fn nothing_when_off() {
        let mut l = live_for(G2);
        let (_, c) = lap(|_| ME);
        for i in 0..c[0].len() {
            let t = Tick { now_ms: c[0][i] as u64, pos: c[1][i], speed_kmh: c[2][i], ..Tick::default() };
            assert!(l.step(false, &t).is_empty());
        }
    }
}
