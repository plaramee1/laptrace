//! Corner coach (#160): in practice, with a corner (or a run of corners) picked
//! to train on, the engineer says one short, concrete thing just before the
//! braking zone, from how the LAST pass through that section differed from the
//! reference pass: the best pass of this session or the PB lap's, whichever is
//! quicker.
//!
//! - **Picking the section**: directly (track page, launcher, pit wall: PUT
//!   /api/cornercoach), by push-to-talk ("train turn five", "train turns five
//!   to seven", "stop training": `heard`), or from the session focus when it is
//!   a corner one (#146, `from_focus`). A direct pick wins over the focus.
//! - **What is said**: one of brake point (metres earlier/later, measured as
//!   `brakepoints::find` does), minimum speed at the apex, full throttle sooner,
//!   coasting between brake and throttle (pedal thresholds as fundamentals.rs),
//!   trail braking (brake still on at turn-in, as trailbrake.rs), or a wide
//!   apex (lateral offset at the apex, driver's left = (fz, -fx)). The one
//!   furthest past its threshold wins. "Same again" when the last pass was the
//!   best; advice that worked (said, then the pass was quicker) is not repeated.
//! - **When**: the section's window is the corners' zones (`consistency::segments`,
//!   as the corner times use). The call is timed from speed so that, after the
//!   voice's latency and the words themselves, it ends `MARGIN_M` before the
//!   first brake point of the section (the earlier of the last pass's and the
//!   reference's). It is queued with a deadline: if the radio is busy until it
//!   could no longer finish in time, it is dropped, never said in the braking zone.
//! - **After the pass**: a one-line result when the time through the section
//!   changed by `SAME_S` or more ("Turn five, two tenths better.").
//! - Practice only (never in a race), one call per lap, below urgent calls, and
//!   through the engineer's own queue, so it follows the voice settings.

use crate::brakepoints;
use crate::consistency::segments;
use crate::corners::{self, TrackCorner};
use crate::engineer::{say_diff, words, Chattiness, Input};
use crate::practice::Say;
use crate::recorder;
use crate::reference;
use crate::store;
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

// ---------------------------------------------------------------- tuning

/// The call's message kind (the engineer lets it through on the approach).
pub const KIND: &str = "cornercoach";

/// From handing the message out to the first word: synthesis (cached phrases are
/// quicker), the websocket, the radio click. Seconds.
pub const LATENCY_S: f32 = 1.0;
/// Kokoro at speed 1.0 says about 155 words a minute.
pub const WORDS_PER_S: f32 = 2.6;
/// The call ends at least this far before the brake point, metres.
pub const MARGIN_M: f32 = 20.0;
/// Seconds of slack before the last moment, for the engineer's queue (quiet on a straight).
pub const SLACK_S: f32 = 1.0;
/// Other messages are held this long before the call, so none takes the radio just before it.
pub const HOLD_S: f32 = 4.0;
/// A section without braking: the call ends this far before the first apex, metres.
const NO_BRAKE_M: f32 = 80.0;
/// A pass with a hole longer than this is not judged (a reset, the pits), metres.
const MAX_GAP_M: f32 = 60.0;
/// Pedals: off below this, full throttle from this (as fundamentals.rs).
const PEDAL_OFF: f32 = 0.05;
const FULL: f32 = 0.95;
/// Coasting only counts above this speed (as fundamentals.rs), km/h.
const MOVING_KMH: f32 = 20.0;
/// Worth saying from: metres of brake point, km/h at the apex, metres of throttle,
/// seconds coasting, metres wide at the apex.
const BRAKE_M: f32 = 10.0;
const SPEED_KMH: f32 = 3.0;
const THROTTLE_M: f32 = 15.0;
const COAST_S: f32 = 0.25;
const WIDE_M: f32 = 1.0;
/// Trail braking: the reference still has this much brake at turn-in, the last pass at most `TRAIL_OFF`.
const TRAIL_ON: f32 = 0.15;
const TRAIL_OFF: f32 = 0.05;
/// A trail-braking miss weighs as much as this many thresholds.
const TRAIL_SCORE: f32 = 1.5;
/// Section times closer than this are the same, seconds.
pub const SAME_S: f32 = 0.05;
/// Slower than the reference by more than this is a mistake or traffic: no advice from it, seconds.
const MISTAKE_S: f32 = 1.5;
/// Minimum speed is looked for this far around the apex, metres.
const APEX_BEFORE_M: f32 = 80.0;
const APEX_AFTER_M: f32 = 40.0;

// ---------------------------------------------------------------- the section

/// The window over one or more corners, in metres from its start (`r`).
#[derive(Clone, Debug)]
pub struct Section {
    pub from: u32,
    pub to: u32,
    len_m: f32,
    /// Where the window starts, metres from the line, and its length.
    w0: f32,
    pub span: f32,
    /// The section's corners with apex/start/end as fractions of the lap measured from `w0`.
    shifted: Vec<TrackCorner>,
}

impl Section {
    /// Turns `from`..=`to` of `list` (corner numbers), or None when one is missing.
    pub fn new(list: &[TrackCorner], len_m: f32, from: u32, to: u32) -> Option<Section> {
        let (from, to) = (from.min(to), from.max(to));
        if !(len_m > 0.0) || list.is_empty() {
            return None;
        }
        let i0 = list.iter().position(|c| c.n == from)?;
        let i1 = list.iter().position(|c| c.n == to)?;
        let seg = segments(list, len_m);
        let w0 = seg[i0].0 * len_m;
        let span = (seg[i1].1 * len_m - w0).rem_euclid(len_m);
        if !(span > 1.0) || span > 0.8 * len_m {
            return None;
        }
        let rel = |f: f32| (f * len_m - w0).rem_euclid(len_m) / len_m;
        let shifted = list[i0..=i1].iter().map(|c| TrackCorner { apex: rel(c.apex), start: rel(c.start), end: rel(c.end), ..c.clone() }).collect();
        Some(Section { from, to, len_m, w0, span, shifted })
    }

    /// Lap position → metres into the window; the gap after it is split in two:
    /// its first half is past the window (> span), its second half before it (< 0).
    pub fn rel(&self, pos: f32) -> f32 {
        let r = (pos * self.len_m - self.w0).rem_euclid(self.len_m);
        if r > self.span + (self.len_m - self.span) / 2.0 {
            r - self.len_m
        } else {
            r
        }
    }

    fn apex_r(&self, k: usize) -> f32 {
        self.shifted[k].apex * self.len_m
    }

    /// "turn five" / "turns five to seven".
    fn spoken(&self) -> String {
        if self.from == self.to {
            format!("Turn {}", words(self.from))
        } else {
            format!("Turns {} to {}", words(self.from), words(self.to))
        }
    }

    fn caption(&self) -> String {
        if self.from == self.to {
            format!("T{}", self.from)
        } else {
            format!("T{}–{}", self.from, self.to)
        }
    }
}

// ---------------------------------------------------------------- one pass

/// The samples of one pass through the window, `r` increasing.
#[derive(Clone, Debug, Default)]
pub struct Pass {
    pub r: Vec<f32>,
    pub t_ms: Vec<f32>,
    pub speed: Vec<f32>,
    pub gas: Vec<f32>,
    pub brake: Vec<f32>,
    pub steer: Vec<f32>,
    pub x: Vec<f32>,
    pub z: Vec<f32>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    r: f32,
    t_ms: f32,
    speed: f32,
    gas: f32,
    brake: f32,
    steer: f32,
    x: f32,
    z: f32,
}

impl Pass {
    fn push(&mut self, s: Sample) {
        self.r.push(s.r);
        self.t_ms.push(s.t_ms);
        self.speed.push(s.speed);
        self.gas.push(s.gas);
        self.brake.push(s.brake);
        self.steer.push(s.steer);
        self.x.push(s.x);
        self.z.push(s.z);
    }

    fn last_r(&self) -> f32 {
        self.r.last().copied().unwrap_or(f32::NEG_INFINITY)
    }

    /// `v` at `r`, linearly between samples.
    fn at(&self, v: &[f32], r: f32) -> f32 {
        let i = self.r.partition_point(|&x| x < r);
        if i == 0 {
            return v[0];
        }
        if i >= self.r.len() {
            return v[v.len() - 1];
        }
        let (a, b) = (self.r[i - 1], self.r[i]);
        let f = if b > a { (r - a) / (b - a) } else { 1.0 };
        v[i - 1] + (v[i] - v[i - 1]) * f
    }

    /// Time through the window (ms), when the pass covers all of it without holes.
    pub fn time_ms(&self, span: f32) -> Option<f32> {
        let n = self.r.len();
        if n < 2 || self.r[0] > 0.0 || self.r[n - 1] < span || self.r.windows(2).any(|w| w[1] - w[0] > MAX_GAP_M || w[1] < w[0]) {
            return None;
        }
        Some(self.at(&self.t_ms, span) - self.at(&self.t_ms, 0.0))
    }

    /// A stored lap's pass (lap columns as recorded). A window across the line
    /// takes the start of the same lap, its clock a lap on.
    pub fn of_lap(sec: &Section, cols: &[Vec<f32>], lap_ms: i32) -> Option<Pass> {
        let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i));
        let (pos, t) = (col("pos")?, col("t_ms")?);
        let (speed, gas, brake, steer, x, z) = (col("speed_kmh")?, col("gas")?, col("brake")?, col("steer")?, col("x")?, col("z")?);
        let d: Vec<f32> = reference::unwrap_positions(pos).into_iter().map(|p| p * sec.len_m).collect();
        let n = d.len().min(t.len()).min(speed.len()).min(gas.len()).min(brake.len()).min(steer.len()).min(x.len()).min(z.len());
        let mut all: Vec<Sample> = Vec::new();
        for k in [-1.0f32, 0.0, 1.0] {
            for i in 0..n {
                let r = d[i] + k * sec.len_m - sec.w0;
                if (-MAX_GAP_M..=sec.span + MAX_GAP_M).contains(&r) {
                    all.push(Sample { r, t_ms: t[i] + k * lap_ms as f32, speed: speed[i], gas: gas[i], brake: brake[i], steer: steer[i], x: x[i], z: z[i] });
                }
            }
        }
        all.sort_by(|a, b| a.r.total_cmp(&b.r));
        let mut p = Pass::default();
        for s in all {
            if s.r > p.last_r() {
                p.push(s);
            }
        }
        p.time_ms(sec.span).is_some().then_some(p)
    }
}

// ---------------------------------------------------------------- reading a pass

/// One corner of one pass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Read {
    pub n: u32,
    /// Brake point, metres into the window; None when not braked for.
    pub brake_r: Option<f32>,
    /// Brake at turn-in (0..1); None without braking or without a turn-in.
    pub at_turn_in: Option<f32>,
    /// Slowest speed around the apex, km/h, and where (r).
    pub min_kmh: f32,
    pub min_r: f32,
    /// Full throttle, metres after the apex; None when it never comes in the window.
    pub full_m: Option<f32>,
    /// Seconds off both pedals from the brake point (or the approach) to full throttle.
    pub coast_s: f32,
    /// Where the car was at the apex, and the direction it was going.
    pub apex_xz: (f32, f32),
    pub heading: (f32, f32),
}

/// How a pass took each corner of the section.
pub fn read(sec: &Section, p: &Pass) -> Vec<Read> {
    let found = brakepoints::find(&sec.shifted, sec.len_m, &p.r, &p.brake, &p.steer);
    (0..sec.shifted.len())
        .map(|k| {
            let apex = sec.apex_r(k);
            let f = found.iter().find(|f| f.corner == k);
            let brake_r = f.map(|f| apex - f.to_apex_m);
            let at_turn_in = f.and_then(|f| f.to_turn_in_m.map(|t| p.at(&p.brake, apex - f.to_apex_m + t)));
            let near: Vec<usize> = (0..p.r.len()).filter(|&i| (apex - APEX_BEFORE_M..=apex + APEX_AFTER_M).contains(&p.r[i])).collect();
            let i_min = near.iter().copied().min_by(|&a, &b| p.speed[a].total_cmp(&p.speed[b]));
            let (min_kmh, min_r) = i_min.map_or((p.at(&p.speed, apex), apex), |i| (p.speed[i], p.r[i]));
            let i_from = i_min.unwrap_or_else(|| p.r.partition_point(|&x| x < apex));
            let i_full = (i_from..p.r.len()).find(|&i| p.gas[i] >= FULL);
            let full_m = i_full.map(|i| p.r[i] - apex);
            // Coasting: off both pedals, from the brake point (or the approach) to full throttle.
            let c0 = brake_r.unwrap_or(apex - APEX_BEFORE_M);
            let c1 = i_full.map_or(apex + APEX_AFTER_M, |i| p.r[i]);
            let coast_ms: f32 = (1..p.r.len())
                .filter(|&i| p.r[i] > c0 && p.r[i] <= c1 && p.gas[i] < PEDAL_OFF && p.brake[i] < PEDAL_OFF && p.speed[i] > MOVING_KMH)
                .map(|i| (p.t_ms[i] - p.t_ms[i - 1]).clamp(0.0, 250.0))
                .sum();
            let xz = |r: f32| (p.at(&p.x, r), p.at(&p.z, r));
            let (a, b) = (xz(apex - 5.0), xz(apex + 5.0));
            let h = ((b.0 - a.0), (b.1 - a.1));
            let hl = (h.0 * h.0 + h.1 * h.1).sqrt();
            Read {
                n: sec.shifted[k].n,
                brake_r,
                at_turn_in,
                min_kmh,
                min_r,
                full_m,
                coast_s: coast_ms / 1000.0,
                apex_xz: xz(apex),
                heading: if hl > 0.0 { (h.0 / hl, h.1 / hl) } else { (0.0, 0.0) },
            }
        })
        .collect()
}

// ---------------------------------------------------------------- advice

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    BrakeLater,
    BrakeEarlier,
    MinSpeed,
    Throttle,
    Coast,
    Trail,
    Line,
    Same,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    pub n: u32,
    pub kind: Kind,
    pub text: String,
    pub speech: String,
}

fn round5(m: f32) -> u32 {
    ((m / 5.0).round() * 5.0).max(5.0) as u32
}

/// Every difference worth saying, with how far past its threshold it is.
pub fn candidates(sec: &Section, last: &[Read], refr: &[Read]) -> Vec<(f32, Advice)> {
    let mut out = Vec::new();
    for (k, (l, r)) in last.iter().zip(refr).enumerate() {
        let n = l.n;
        let t = words(n);
        let mut add = |score: f32, kind: Kind, text: String, speech: String| out.push((score, Advice { n, kind, text, speech }));
        if let (Some(lb), Some(rb)) = (l.brake_r, r.brake_r) {
            let early = rb - lb; // > 0: braked before the reference
            let m = round5(early.abs());
            if early >= BRAKE_M {
                add(early / BRAKE_M, Kind::BrakeLater, format!("T{n}: brake {m} m later"), format!("Turn {t}, brake {} metres later.", words(m)));
            } else if -early >= BRAKE_M {
                add(-early / BRAKE_M, Kind::BrakeEarlier, format!("T{n}: brake {m} m earlier"), format!("Turn {t}, brake {} metres earlier.", words(m)));
            }
        }
        let dv = r.min_kmh - l.min_kmh;
        if dv >= SPEED_KMH {
            let v = dv.round() as u32;
            add(dv / SPEED_KMH, Kind::MinSpeed, format!("T{n}: +{v} km/h at the apex"), format!("Turn {t}, carry {} k p h more to the apex.", words(v)));
        }
        match (l.full_m, r.full_m) {
            (Some(lf), Some(rf)) if lf - rf >= THROTTLE_M => {
                let m = round5(lf - rf);
                add((lf - rf) / THROTTLE_M, Kind::Throttle, format!("T{n}: full throttle {m} m sooner"), format!("Turn {t}, full throttle {} metres sooner.", words(m)));
            }
            _ => {}
        }
        let dc = l.coast_s - r.coast_s;
        if dc >= COAST_S {
            add(dc / COAST_S, Kind::Coast, format!("T{n}: no coasting (+{dc:.1} s)"), format!("Turn {t}, no coasting. Straight from brake to throttle."));
        }
        if let (Some(lt), Some(rt)) = (l.at_turn_in, r.at_turn_in) {
            if rt >= TRAIL_ON && lt <= TRAIL_OFF {
                add(TRAIL_SCORE, Kind::Trail, format!("T{n}: trail the brake in"), format!("Turn {t}, trail the brake into the turn."));
            }
        }
        // Wide at the apex: further to the outside than the reference. The
        // driver's left in AC's world is (fz, -fx); the inside of a left is left.
        let inside = match sec.shifted[k].dir {
            "L" => 1.0,
            "R" => -1.0,
            _ => 0.0,
        };
        let (fx, fz) = r.heading;
        if inside != 0.0 && (fx != 0.0 || fz != 0.0) {
            let (dx, dz) = (l.apex_xz.0 - r.apex_xz.0, l.apex_xz.1 - r.apex_xz.1);
            let left = dx * fz + dz * -fx;
            let wide = -left * inside;
            if wide >= WIDE_M {
                let m = wide.round().max(1.0) as u32;
                let unit = if m == 1 { "metre" } else { "metres" };
                add(wide / WIDE_M, Kind::Line, format!("T{n}: {m} m tighter at the apex"), format!("Turn {t}, {} {unit} tighter at the apex.", words(m)));
            }
        }
    }
    out
}

fn same(sec: &Section, worked: bool) -> Advice {
    let (text, speech) = if worked {
        (format!("{}: that worked, same again", sec.caption()), format!("{}, that worked. Same again.", sec.spoken()))
    } else {
        (format!("{}: same again", sec.caption()), format!("{}, same again.", sec.spoken()))
    };
    Advice { n: sec.from, kind: Kind::Same, text, speech }
}

/// What to say before the next pass, from the last pass against the reference.
/// `worked`: advice said earlier that made a pass quicker, not to be said again.
pub fn advise(sec: &Section, last: &Pass, last_ms: f32, refp: &Pass, ref_ms: f32, worked: &[(u32, Kind)]) -> Option<Advice> {
    if last_ms <= ref_ms {
        return Some(same(sec, false));
    }
    if last_ms - ref_ms > MISTAKE_S * 1000.0 {
        return None;
    }
    let mut c = candidates(sec, &read(sec, last), &read(sec, refp));
    c.sort_by(|a, b| b.0.total_cmp(&a.0));
    match c.into_iter().map(|c| c.1).find(|a| !worked.contains(&(a.n, a.kind))) {
        Some(a) => Some(a),
        None if !worked.is_empty() => Some(same(sec, true)),
        None => None,
    }
}

// ---------------------------------------------------------------- timing

/// How long the voice takes to say `speech`, seconds.
pub fn speech_s(speech: &str, voice_speed: f32) -> f32 {
    speech.split_whitespace().count() as f32 / (WORDS_PER_S * voice_speed.max(0.5))
}

/// Metres before the brake point at which a call of `speech_s` must be handed
/// out at `kmh` to end `MARGIN_M` before it.
pub fn last_moment_m(kmh: f32, speech_s: f32) -> f32 {
    kmh.max(0.0) / 3.6 * (LATENCY_S + speech_s) + MARGIN_M
}

/// Where the call is made: `SLACK_S` before the last moment.
pub fn trigger_m(kmh: f32, speech_s: f32) -> f32 {
    last_moment_m(kmh, speech_s) + kmh.max(0.0) / 3.6 * SLACK_S
}

// ---------------------------------------------------------------- live

/// One engineer tick, what the coach looks at.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tick {
    pub now_ms: u64,
    pub pos: f32,
    pub speed_kmh: f32,
    pub gas: f32,
    pub brake: f32,
    pub steer: f32,
    pub x: f32,
    pub z: f32,
    /// The voice setting's speed (1.0 = normal).
    pub voice_speed: f32,
}

impl Tick {
    pub fn of(inp: &Input, voice_speed: f32) -> Tick {
        Tick { now_ms: inp.now_ms, pos: inp.norm_pos, speed_kmh: inp.speed_kmh, gas: inp.gas, brake: inp.brake, steer: inp.steer, x: inp.x, z: inp.z, voice_speed }
    }
}

/// Coaching a section: practice only, on track, no yellow.
pub fn active(coaching: bool, inp: &Input) -> bool {
    coaching && inp.live && !inp.race && !inp.in_pit && !inp.yellow
}

/// What the coach wants said.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Before the braking zone; never said after `until_ms` (engineer clock).
    /// `before_m`: metres to the brake point when made.
    Call { say: Say, until_ms: u64, before_m: f32 },
    /// After the pass.
    After(Say),
}

/// The live coach: one per engineer.
#[derive(Default)]
pub struct Coach {
    /// (track key, from, to, PB lap id) the section was built for.
    key: Option<(String, u32, u32, Option<i64>)>,
    sec: Option<Section>,
    pb: Option<(Pass, f32)>,
    best: Option<(Pass, f32)>,
    last: Option<(Pass, f32)>,
    cur: Option<Pass>,
    prev: Option<Sample>,
    /// To say on the next approach.
    next: Option<Advice>,
    /// Said on the pass under way.
    said: Option<Advice>,
    /// Already called (or too late) on this approach.
    called: bool,
    /// Where the call must end before: the section's first brake point (r).
    target: f32,
    /// A call is coming up: other messages wait.
    holding: bool,
    worked: Vec<(u32, Kind)>,
}

impl Coach {
    /// Use `sec` (and the PB lap's pass through it); a new section starts over.
    pub fn set(&mut self, sec: Option<Section>, pb: Option<Pass>) {
        *self = Coach::default();
        self.pb = sec.as_ref().and_then(|s| pb.and_then(|p| p.time_ms(s.span).map(|t| (p, t))));
        self.sec = sec;
    }

    /// Feed one tick against the training section of the track being driven.
    pub fn feed(&mut self, on: bool, t: &Tick) -> Vec<Out> {
        if on {
            self.follow_live();
        }
        let out = self.step(on, t);
        for o in &out {
            log(o, t);
        }
        out
    }

    /// Rebuild the section when the pick, the track or the PB lap changed.
    fn follow_live(&mut self) {
        let lt = live().read().unwrap().clone();
        let want = lt.as_ref().and_then(|lt| training(&lt.key).map(|tr| (lt.key.clone(), tr.from, tr.to, lt.pb.as_ref().map(|p| p.0))));
        if want == self.key {
            return;
        }
        let (sec, pb) = match (&lt, &want) {
            (Some(lt), Some((_, from, to, _))) => {
                let sec = Section::new(&lt.list, lt.len_m, *from, *to);
                let pb = sec.as_ref().zip(lt.pb.as_ref()).and_then(|(s, (_, ms, cols))| Pass::of_lap(s, cols, *ms));
                (sec, pb)
            }
            _ => (None, None),
        };
        self.set(sec, pb);
        self.key = want;
    }

    fn reference(&self) -> Option<&(Pass, f32)> {
        [self.best.as_ref(), self.pb.as_ref()].into_iter().flatten().min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The first brake point of the section: the earlier of the last pass's and the reference's.
    fn target_r(&self, sec: &Section) -> f32 {
        let first = |p: &Pass| read(sec, p).iter().find_map(|r| r.brake_r);
        let pts: Vec<f32> = [self.last.as_ref(), self.reference()].into_iter().flatten().filter_map(|p| first(&p.0)).collect();
        pts.into_iter().reduce(f32::min).unwrap_or(sec.apex_r(0) - NO_BRAKE_M).max(0.0)
    }

    fn step(&mut self, on: bool, t: &Tick) -> Vec<Out> {
        let mut out = Vec::new();
        let Some(sec) = self.sec.clone().filter(|_| on) else {
            self.cur = None;
            self.prev = None;
            self.said = None;
            self.holding = false;
            return out;
        };
        let s = Sample { r: sec.rel(t.pos), t_ms: t.now_ms as f32, speed: t.speed_kmh, gas: t.gas, brake: t.brake, steer: t.steer, x: t.x, z: t.z };
        if let Some(p) = self.cur.as_mut() {
            let lr = p.last_r();
            if s.r < lr - 1.0 || s.r - lr > MAX_GAP_M {
                self.cur = None; // a jump: a reset, the pits
                self.said = None;
            } else {
                p.push(s);
                if s.r > sec.span {
                    let p = self.cur.take().unwrap();
                    out.extend(self.finish(&sec, p));
                }
            }
        } else if (0.0..=sec.span).contains(&s.r) {
            if let Some(q) = self.prev.filter(|q| q.r < 0.0 && s.r - q.r <= MAX_GAP_M) {
                let mut p = Pass::default();
                p.push(q);
                p.push(s);
                self.cur = Some(p);
            }
        }
        if s.r > sec.span {
            self.called = false;
        }
        self.prev = Some(s);

        // The call, before the first brake point.
        self.holding = false;
        if !self.called && s.r < sec.span {
            if let Some(a) = self.next.clone() {
                let rem = self.target - s.r;
                let secs = speech_s(&a.speech, t.voice_speed);
                self.holding = rem > 0.0 && rem <= trigger_m(t.speed_kmh, secs) + t.speed_kmh / 3.6 * HOLD_S;
                if rem > 0.0 && rem <= trigger_m(t.speed_kmh, secs) {
                    self.called = true;
                    let v = t.speed_kmh.max(1.0) / 3.6;
                    let spare_s = (rem - last_moment_m(t.speed_kmh, secs)) / v;
                    if spare_s >= 0.0 {
                        self.said = Some(a.clone());
                        let until_ms = t.now_ms + (spare_s * 1000.0) as u64;
                        out.push(Out::Call { say: Say { kind: KIND, high: true, level: Chattiness::Normal, text: a.text, speech: a.speech }, until_ms, before_m: rem });
                    }
                }
            }
        }
        out
    }

    fn finish(&mut self, sec: &Section, p: Pass) -> Vec<Out> {
        let mut out = Vec::new();
        let said = self.said.take();
        let Some(ms) = p.time_ms(sec.span) else { return out };
        let prev_ms = self.last.as_ref().map(|l| l.1);
        if let Some(prev) = prev_ms {
            let d = (ms - prev) / 1000.0;
            if let Some(a) = &said {
                if d.abs() >= SAME_S {
                    let diff = capitalize_first(&say_diff((d.abs() * 1000.0).round() as i32));
                    let (word, sign) = if d < 0.0 { ("better", "−") } else { ("slower", "+") };
                    out.push(Out::After(Say {
                        kind: "cornerresult",
                        high: false,
                        level: Chattiness::Normal,
                        text: format!("{}: {sign}{:.2} s", sec.caption(), d.abs()),
                        speech: format!("{}. {diff} {word}.", sec.spoken()),
                    }));
                }
                if d <= -SAME_S && a.kind != Kind::Same && !self.worked.contains(&(a.n, a.kind)) {
                    self.worked.push((a.n, a.kind));
                }
            }
            if d >= 2.0 * SAME_S {
                self.worked.clear(); // slower again: what worked is fair game
            }
        }
        let Some((refp, ref_ms)) = self.reference().cloned() else {
            self.best = Some((p.clone(), ms));
            self.last = Some((p, ms));
            return out;
        };
        if ms - ref_ms > MISTAKE_S * 1000.0 {
            self.next = None; // a mistake or traffic: nothing to learn from it
            return out;
        }
        self.next = advise(sec, &p, ms, &refp, ref_ms, &self.worked);
        self.last = Some((p.clone(), ms));
        self.target = self.target_r(sec);
        if self.best.as_ref().is_none_or(|b| ms < b.1) {
            self.best = Some((p, ms));
        }
        out
    }

    /// A call is coming up in the next few seconds: hold other non-urgent messages.
    pub fn holding(&self) -> bool {
        self.holding
    }

    #[cfg(test)]
    fn next(&self) -> Option<&Advice> {
        self.next.as_ref()
    }
}

fn capitalize_first(s: &str) -> String {
    crate::engineer::capitalize(s)
}

// ---------------------------------------------------------------- live track and the pick

/// The track being driven: its corners and the PB lap (the live delta's reference).
struct LiveTrack {
    key: String,
    list: Vec<TrackCorner>,
    len_m: f32,
    pb: Option<(i64, i32, Arc<Vec<Vec<f32>>>)>,
}

fn live() -> &'static RwLock<Option<Arc<LiveTrack>>> {
    static L: OnceLock<RwLock<Option<Arc<LiveTrack>>>> = OnceLock::new();
    L.get_or_init(RwLock::default)
}

/// "game|track|layout", lower case: the launcher and telemetry do not always agree on case.
pub fn track_key(game: &str, track: &str, layout: &str) -> String {
    format!("{game}|{track}|{layout}").to_lowercase()
}

/// The lap writer, when it (re)loads the reference lap of the live delta (main.rs).
pub fn load_live(conn: &Connection, ctx: &store::Context) {
    let list = corners::for_track(conn, &ctx.game, &ctx.track, &ctx.layout).corners.clone();
    let pb = store::best_lap(conn, ctx).ok().flatten().map(|(id, ms, blob)| (id, ms, Arc::new(recorder::decode_columns(&blob))));
    *live().write().unwrap() = Some(Arc::new(LiveTrack { key: track_key(&ctx.game, &ctx.track, &ctx.layout), list, len_m: ctx.track_length_m, pb }));
}

/// The section being trained, per track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Training {
    pub from: u32,
    pub to: u32,
    /// "pick" (a page), "talk" (push-to-talk) or "focus" (the session focus).
    pub source: String,
}

fn picks() -> &'static Mutex<HashMap<String, Training>> {
    static P: OnceLock<Mutex<HashMap<String, Training>>> = OnceLock::new();
    P.get_or_init(Mutex::default)
}

pub fn training(key: &str) -> Option<Training> {
    picks().lock().unwrap().get(key).cloned()
}

fn set_training(key: String, from: u32, to: u32, source: &str) {
    picks().lock().unwrap().insert(key, Training { from: from.min(to), to: from.max(to), source: source.into() });
}

fn clear_training(key: &str) {
    picks().lock().unwrap().remove(key);
}

/// focus.rs: a corner focus trains that corner, unless a section was picked by hand.
pub fn from_focus(game: &str, track: &str, layout: &str, goal: &crate::focus::Goal) {
    use crate::focus::Goal;
    let key = track_key(game, track, layout);
    let mut p = picks().lock().unwrap();
    if p.get(&key).is_some_and(|t| t.source != "focus") {
        return;
    }
    match goal {
        Goal::Corner { n, .. } | Goal::Fix { n, .. } => p.insert(key, Training { from: *n, to: *n, source: "focus".into() }),
        _ => p.remove(&key),
    };
}

// ---------------------------------------------------------------- what was said

#[derive(Clone, Debug, Serialize)]
pub struct Logged {
    pub at_ms: i64,
    /// "call" or "result".
    pub kind: &'static str,
    pub text: String,
    pub speech: String,
    /// Calls: speed when made, and metres to the brake point then.
    pub kmh: Option<f32>,
    pub before_m: Option<f32>,
}

fn said_log() -> &'static Mutex<VecDeque<Logged>> {
    static L: OnceLock<Mutex<VecDeque<Logged>>> = OnceLock::new();
    L.get_or_init(Mutex::default)
}

fn log(o: &Out, t: &Tick) {
    let at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let (kind, s, kmh, before_m) = match o {
        Out::Call { say, before_m, .. } => ("call", say, Some(t.speed_kmh), Some(*before_m)),
        Out::After(say) => ("result", say, None, None),
    };
    let ahead = before_m.map_or(String::new(), |m| format!(", {m:.0} m before braking"));
    eprintln!("cornercoach: {kind} \"{}\" ({:.1} s of speech) at lap {:.3}, {:.0} km/h{ahead}", s.text, speech_s(&s.speech, t.voice_speed), t.pos, t.speed_kmh);
    let mut l = said_log().lock().unwrap();
    l.push_front(Logged { at_ms, kind, text: s.text.clone(), speech: s.speech.clone(), kmh, before_m });
    l.truncate(20);
}

// ---------------------------------------------------------------- push-to-talk

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Train(u32, u32),
    Stop,
}

fn number(w: &str) -> Option<u32> {
    const W: [&str; 21] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen",
        "sixteen", "seventeen", "eighteen", "nineteen", "twenty",
    ];
    let w = w.strip_prefix('t').filter(|r| r.chars().next().is_some_and(|c| c.is_ascii_digit())).unwrap_or(w);
    w.parse::<u32>().ok().or_else(|| W.iter().position(|x| *x == w).map(|i| i as u32)).or(match w {
        "won" => Some(1),
        "too" | "to" => None,
        "for" => Some(4),
        _ => None,
    })
}

/// "train turn five", "practice turns 5 to 7", "work on T3", "stop training".
pub fn heard(text: &str) -> Option<Heard> {
    let t: String = text.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let w: Vec<&str> = t.split_whitespace().collect();
    let has = |xs: &[&str]| w.iter().any(|x| xs.contains(x));
    let coach_words = ["train", "training", "practice", "practise", "practicing", "practising", "coach", "coaching"];
    if has(&["stop", "cancel", "enough", "end"]) && has(&coach_words) {
        return Some(Heard::Stop);
    }
    let work_on = t.contains("work on") || t.contains("working on");
    if !(has(&coach_words) || work_on) {
        return None;
    }
    // Numbers after "turn(s)"/"corner(s)", or a "t5".
    let at = w.iter().position(|x| matches!(*x, "turn" | "turns" | "corner" | "corners")).map(|i| i + 1);
    let nums: Vec<u32> = match at {
        Some(i) => w[i..].iter().take(4).filter_map(|x| number(x)).filter(|n| *n > 0).collect(),
        None => w.iter().filter(|x| x.len() > 1 && x.starts_with('t')).filter_map(|x| number(x)).filter(|n| *n > 0).collect(),
    };
    match nums[..] {
        [a] => Some(Heard::Train(a, a)),
        [a, b, ..] => Some(Heard::Train(a.min(b), a.max(b))),
        _ => None,
    }
}

/// talk.rs: act on a training request for the track being driven; (caption, speech).
pub fn on_heard(text: &str) -> Option<(String, String)> {
    let h = heard(text)?;
    let lt = live().read().unwrap().clone();
    let Some(lt) = lt else { return Some(("No track yet".into(), "I don't know the track yet.".into())) };
    Some(match h {
        Heard::Stop => {
            clear_training(&lt.key);
            ("Corner coaching off".into(), "Copy, no more corner coaching.".into())
        }
        Heard::Train(a, b) => {
            if let Some(m) = [a, b].into_iter().find(|n| !lt.list.iter().any(|c| c.n == *n)) {
                return Some((format!("No turn {m} here"), format!("There's no turn {} here.", words(m))));
            }
            set_training(lt.key.clone(), a, b, "talk");
            let sec = Section { from: a, to: b, len_m: 1.0, w0: 0.0, span: 0.0, shifted: Vec::new() };
            (format!("Training {}", sec.caption()), format!("Copy. Training {}.", sec.spoken().to_lowercase()))
        }
    })
}

// ---------------------------------------------------------------- HTTP

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/cornercoach", get(get_http).put(put_http).delete(delete_http))
}

#[derive(Deserialize, Default)]
struct TrackQuery {
    #[serde(default)]
    game: String,
    #[serde(default)]
    track: String,
    #[serde(default)]
    layout: String,
}

#[derive(Serialize)]
struct CornerItem {
    n: u32,
    dir: &'static str,
    apex: f32,
}

#[derive(Serialize)]
struct View {
    /// The track key the view is for; empty when no track is known.
    key: String,
    /// It is the track being driven.
    live: bool,
    corners: Vec<CornerItem>,
    training: Option<Training>,
    /// Latest first; only for the track being driven.
    said: Vec<Logged>,
}

fn view(conn: Option<&Connection>, q: &TrackQuery) -> View {
    let lt = live().read().unwrap().clone();
    let key = if q.track.is_empty() { lt.as_ref().map_or(String::new(), |l| l.key.clone()) } else { track_key(if q.game.is_empty() { "ac" } else { &q.game }, &q.track, &q.layout) };
    let is_live = lt.as_ref().is_some_and(|l| l.key == key);
    let list: Vec<TrackCorner> = match (&lt, conn) {
        (Some(l), _) if is_live => l.list.clone(),
        (_, Some(c)) if !q.track.is_empty() => corners::for_track(c, if q.game.is_empty() { "ac" } else { &q.game }, &q.track, &q.layout).corners.clone(),
        _ => Vec::new(),
    };
    View {
        live: is_live,
        corners: list.iter().map(|c| CornerItem { n: c.n, dir: c.dir, apex: c.apex }).collect(),
        training: training(&key),
        said: if is_live { said_log().lock().unwrap().iter().cloned().collect() } else { Vec::new() },
        key,
    }
}

async fn with_view(app: Shared, q: TrackQuery) -> Result<Json<View>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).ok();
        Json(view(conn.as_ref(), &q))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// GET /api/cornercoach?game&track&layout (none: the track being driven): its corners, the section trained, what was said.
async fn get_http(State(app): State<Shared>, Query(q): Query<TrackQuery>) -> Result<Json<View>, StatusCode> {
    with_view(app, q).await
}

#[derive(Deserialize)]
struct Put {
    #[serde(flatten)]
    track: TrackQuery,
    from: u32,
    to: Option<u32>,
}

fn key_of(q: &TrackQuery) -> Option<String> {
    let lt = live().read().unwrap().clone();
    if q.track.is_empty() {
        return lt.map(|l| l.key.clone());
    }
    let ok = |s: &str| s.len() <= 100 && !s.contains('|');
    (ok(&q.game) && ok(&q.track) && ok(&q.layout)).then(|| track_key(if q.game.is_empty() { "ac" } else { &q.game }, &q.track, &q.layout))
}

/// PUT /api/cornercoach {game, track, layout, from, to}: train turns from..=to (no track: the one being driven).
async fn put_http(State(app): State<Shared>, Json(b): Json<Put>) -> Result<Json<View>, StatusCode> {
    let to = b.to.unwrap_or(b.from);
    if !(1..=99).contains(&b.from) || !(1..=99).contains(&to) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let key = key_of(&b.track).ok_or(StatusCode::BAD_REQUEST)?;
    set_training(key, b.from, to, "pick");
    with_view(app, b.track).await
}

/// DELETE /api/cornercoach?game&track&layout: stop training there.
async fn delete_http(State(app): State<Shared>, Query(q): Query<TrackQuery>) -> Result<Json<View>, StatusCode> {
    let key = key_of(&q).ok_or(StatusCode::BAD_REQUEST)?;
    clear_training(&key);
    with_view(app, q).await
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: f32 = 2000.0;

    fn corner(n: u32, apex_m: f32, dir: &'static str) -> TrackCorner {
        TrackCorner { n, apex: apex_m / LEN, start: (apex_m - 40.0) / LEN, end: (apex_m + 40.0) / LEN, dir, min_radius: 40.0 }
    }

    /// Turn 2 (a left at 1000 m) between two others.
    fn list() -> Vec<TrackCorner> {
        vec![corner(1, 400.0, "R"), corner(2, 1000.0, "L"), corner(3, 1600.0, "R")]
    }

    fn sec() -> Section {
        Section::new(&list(), LEN, 2, 2).unwrap()
    }

    /// How a pass takes turn 2 (along +x, so the driver's left is −z).
    #[derive(Clone, Copy)]
    struct Drive {
        /// Brake point, metres before the apex.
        brake_m: f32,
        min_kmh: f32,
        /// Brake kept on (30%) to the turn-in.
        trail: bool,
        /// Off both pedals between the brake and the throttle, metres.
        coast_m: f32,
        /// Full throttle, metres after the apex.
        full_m: f32,
        /// To the outside of the left (+z) at the apex, metres.
        wide_m: f32,
    }

    const GOOD: Drive = Drive { brake_m: 120.0, min_kmh: 90.0, trail: true, coast_m: 0.0, full_m: 10.0, wide_m: 0.0 };

    /// Samples every 2 m of lap distance from 600 to 1500 m: (lap pos, t, speed, gas, brake, steer, x, z).
    fn samples(d: Drive) -> Vec<(f32, f32, f32, f32, f32, f32, f32, f32)> {
        let apex = 1000.0;
        let brake_end = if d.trail { apex - 30.0 } else { apex - 60.0 };
        let throttle_on = brake_end + d.coast_m;
        let full_at = apex + d.full_m;
        let mut t = 0.0;
        let mut out = Vec::new();
        let mut m = 600.0;
        while m <= 1500.0 {
            let bp = apex - d.brake_m;
            let v = if m < bp {
                250.0
            } else if m < apex - 20.0 {
                250.0 + (d.min_kmh - 250.0) * (m - bp) / (apex - 20.0 - bp)
            } else if m < full_at {
                d.min_kmh
            } else {
                (d.min_kmh + (m - full_at) * 0.8).min(250.0)
            };
            let brake = if m >= bp && m < apex - 60.0 { 0.9 } else if d.trail && m >= apex - 60.0 && m < brake_end { 0.3 } else { 0.0 };
            let gas = if m < bp || m >= full_at {
                1.0
            } else if m >= throttle_on && brake == 0.0 {
                0.5
            } else {
                0.0
            };
            let steer = if (apex - 50.0..apex + 40.0).contains(&m) { 0.4 } else { 0.0 };
            let z = if (apex - 30.0..apex + 30.0).contains(&m) { d.wide_m } else { 0.0 };
            out.push((m / LEN, t, v, gas, brake, steer, m, z));
            t += 2.0 / (v / 3.6) * 1000.0;
            m += 2.0;
        }
        out
    }

    fn pass(d: Drive) -> Pass {
        let s = sec();
        let mut p = Pass::default();
        for (pos, t, v, gas, brake, steer, x, z) in samples(d) {
            let r = s.rel(pos);
            if (-MAX_GAP_M..=s.span + MAX_GAP_M).contains(&r) {
                p.push(Sample { r, t_ms: t, speed: v, gas, brake, steer, x, z });
            }
        }
        p
    }

    fn time(d: Drive) -> f32 {
        pass(d).time_ms(sec().span).unwrap()
    }

    fn advice(last: Drive, worked: &[(u32, Kind)]) -> Option<Advice> {
        let s = sec();
        // Slower than the reference by 0.3 s, whatever the model's own time.
        advise(&s, &pass(last), time(GOOD) + 300.0, &pass(GOOD), time(GOOD), worked)
    }

    #[test]
    fn the_section_window_and_a_pass_through_it() {
        let s = sec();
        assert!(s.rel(1000.0 / LEN) > 0.0 && s.rel(1000.0 / LEN) < s.span, "the apex is inside: {s:?}");
        assert!(s.rel(300.0 / LEN) < 0.0, "the far side of the lap is before the window");
        assert!(s.rel(1450.0 / LEN) > s.span, "just past it is after");
        let r = read(&s, &pass(GOOD));
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].n, 2);
        assert!((s.apex_r(0) - r[0].brake_r.unwrap() - 120.0).abs() < 2.5, "{r:?}");
        assert!(r[0].at_turn_in.unwrap() >= 0.29, "{r:?}");
        assert_eq!(r[0].min_kmh, 90.0);
        assert!((r[0].full_m.unwrap() - 10.0).abs() < 2.5, "{r:?}");
        assert!(r[0].coast_s < 0.05, "{r:?}");
        // A range across the line.
        let s = Section::new(&list(), LEN, 2, 1).unwrap();
        assert_eq!((s.from, s.to), (1, 2));
        assert!(Section::new(&list(), LEN, 1, 3).is_none(), "the whole lap is not a section");
        assert!(Section::new(&list(), LEN, 2, 9).is_none());
    }

    #[test]
    fn each_difference_gets_its_advice() {
        let says = |d: Drive| advice(d, &[]).map(|a| (a.kind, a.text, a.speech));
        let (k, text, speech) = says(Drive { brake_m: 145.0, ..GOOD }).unwrap();
        assert_eq!(k, Kind::BrakeLater);
        assert_eq!(text, "T2: brake 25 m later");
        assert_eq!(speech, "Turn two, brake twenty-five metres later.");
        assert_eq!(says(Drive { min_kmh: 82.0, ..GOOD }).unwrap().2, "Turn two, carry eight k p h more to the apex.");
        assert_eq!(says(Drive { full_m: 45.0, ..GOOD }).unwrap().2, "Turn two, full throttle thirty-five metres sooner.");
        assert_eq!(says(Drive { trail: false, full_m: 12.0, ..GOOD }).unwrap().0, Kind::Trail);
        assert_eq!(says(Drive { coast_m: 30.0, full_m: 30.0, ..GOOD }).unwrap().0, Kind::Coast, "coasting 30 m before the throttle");
        let (k, _, speech) = says(Drive { wide_m: 2.2, min_kmh: 88.0, ..GOOD }).unwrap();
        assert_eq!((k, speech.as_str()), (Kind::Line, "Turn two, two metres tighter at the apex."));
        // Braking later than the reference and slower for it.
        assert_eq!(says(Drive { brake_m: 95.0, min_kmh: 89.0, ..GOOD }).unwrap().0, Kind::BrakeEarlier);
    }

    #[test]
    fn the_biggest_miss_wins_and_worked_advice_is_not_repeated() {
        // 25 m early (2.5×) and 6 km/h down (2×): the brake point.
        let d = Drive { brake_m: 145.0, min_kmh: 84.0, ..GOOD };
        assert_eq!(advice(d, &[]).unwrap().kind, Kind::BrakeLater);
        assert_eq!(advice(d, &[(2, Kind::BrakeLater)]).unwrap().kind, Kind::MinSpeed);
        let a = advice(Drive { brake_m: 145.0, ..GOOD }, &[(2, Kind::BrakeLater)]).unwrap();
        assert_eq!(a.speech, "Turn two, that worked. Same again.");
        // Nothing past a threshold, nothing worked: nothing to say.
        assert!(advice(Drive { brake_m: 125.0, min_kmh: 89.0, ..GOOD }, &[]).is_none());
    }

    #[test]
    fn same_again_when_the_last_pass_was_the_best() {
        let s = sec();
        let a = advise(&s, &pass(GOOD), time(GOOD) - 1.0, &pass(Drive { brake_m: 150.0, ..GOOD }), time(GOOD), &[]).unwrap();
        assert_eq!((a.kind, a.speech.as_str()), (Kind::Same, "Turn two, same again."));
        let r = Section::new(&list(), LEN, 2, 3).unwrap();
        assert_eq!(same(&r, false).speech, "Turns two to three, same again.");
        assert_eq!(same(&r, false).text, "T2–3: same again");
    }

    #[test]
    fn a_mistake_gives_no_advice() {
        let s = sec();
        assert!(advise(&s, &pass(Drive { brake_m: 145.0, ..GOOD }), time(GOOD) + 2_000.0, &pass(GOOD), time(GOOD), &[]).is_none());
    }

    #[test]
    fn the_call_ends_before_the_braking_zone_at_any_speed() {
        for kmh in [60.0f32, 120.0, 180.0, 250.0, 320.0] {
            for speech in ["Turn two, same again.", "Turn two, carry eight k p h more to the apex.", "Turns twelve to fourteen, that worked. Same again."] {
                let secs = speech_s(speech, 1.0);
                let v = kmh / 3.6;
                let fire = trigger_m(kmh, secs);
                // Said at the very last moment the queue allows, it still ends MARGIN_M before braking.
                let latest = last_moment_m(kmh, secs);
                assert!(latest - v * (LATENCY_S + secs) >= MARGIN_M - 0.01, "{kmh} {speech}");
                assert!(fire > latest && fire - latest <= v * SLACK_S + 0.01);
                // Slower voice, longer lead.
                assert!(last_moment_m(kmh, speech_s(speech, 0.8)) > latest);
            }
        }
        assert!((speech_s("Turn two, same again.", 1.0) - 4.0 / 2.6).abs() < 1e-4);
    }

    /// Drive laps at 10 Hz through the live coach; (lap, metres to the reference's
    /// brake point when said, the deadline in s, what) for every call and result.
    fn drive_laps(c: &mut Coach, on: bool, laps: &[Drive]) -> Vec<(usize, Option<f32>, Option<f32>, String)> {
        let mut out = Vec::new();
        let mut now = 0u64;
        let target = 1000.0 - 120.0;
        for (k, d) in laps.iter().enumerate() {
            // From 0 to 600 m at 250 km/h, then the samples, then on to the line.
            // (lap pos, ms since the previous tick, speed, gas, brake, steer, x, z)
            let mut ticks: Vec<(f32, u64, f32, f32, f32, f32, f32, f32)> = Vec::new();
            let mut m = 0.0;
            while m < 600.0 {
                ticks.push((m / LEN, 100, 250.0, 1.0, 0.0, 0.0, m, 0.0));
                m += 250.0 / 3.6 * 0.1;
            }
            let s = samples(*d);
            let mut tt = 0.0;
            for (pos, t, v, gas, brake, steer, x, z) in s {
                if t >= tt {
                    ticks.push((pos, if tt == 0.0 { 100 } else { (t - (tt - 100.0)).round() as u64 }, v, gas, brake, steer, x, z));
                    tt = t + 100.0;
                }
            }
            let mut m = 1502.0;
            while m < LEN {
                ticks.push((m / LEN, 100, 250.0, 1.0, 0.0, 0.0, m, 0.0));
                m += 250.0 / 3.6 * 0.1;
            }
            for (pos, dt, v, gas, brake, steer, x, z) in ticks {
                now += dt;
                let t = Tick { now_ms: now, pos, speed_kmh: v, gas, brake, steer, x, z, voice_speed: 1.0 };
                for o in c.step(on, &t) {
                    match o {
                        Out::Call { say, until_ms, .. } => out.push((k, Some(target - pos * LEN), Some((until_ms - now) as f32 / 1000.0), say.text)),
                        Out::After(say) => out.push((k, None, None, say.text)),
                    }
                }
            }
        }
        out
    }

    fn coach() -> Coach {
        let mut c = Coach::default();
        c.set(Some(sec()), Some(pass(GOOD)));
        c
    }

    #[test]
    fn live_one_call_a_lap_before_braking_then_the_result() {
        let mut c = coach();
        let early = Drive { brake_m: 145.0, ..GOOD };
        let s = drive_laps(&mut c, true, &[early, Drive { brake_m: 130.0, ..GOOD }, GOOD]);
        // Lap 0: nothing to compare yet before it; lap 1: the call, then the result; lap 2 the same.
        let calls: Vec<_> = s.iter().filter(|x| x.1.is_some()).collect();
        assert_eq!(calls.len(), 2, "{s:?}");
        assert_eq!(calls[0].0, 1);
        // 25 m early; at 7 m a tick the brake point is known to a few metres.
        assert!(["T2: brake 25 m later", "T2: brake 30 m later"].contains(&calls[0].3.as_str()), "{s:?}");
        let words = speech_s("Turn two, brake thirty metres later.", 1.0);
        // Before the brake point of lap 0 (145 m before the apex): at 250 km/h, the trigger distance.
        let to_bp = calls[0].1.unwrap() - 25.0;
        assert!((to_bp - trigger_m(250.0, words)).abs() < 250.0 / 3.6 * 0.1 + 0.5, "said {to_bp:.0} m before braking: {s:?}");
        assert!(calls[0].2.unwrap() > 0.0 && calls[0].2.unwrap() <= SLACK_S + 0.1, "{s:?}");
        let results: Vec<_> = s.iter().filter(|x| x.1.is_none()).map(|x| x.3.as_str()).collect();
        assert_eq!(results.len(), 2, "{s:?}");
        assert!(results[0].starts_with("T2: −0."), "{s:?}");
        // Braking later made lap 1 quicker: not said again.
        assert_eq!(calls[1].3, "T2: that worked, same again");
        assert_eq!(c.worked, vec![(2, Kind::BrakeLater)]);
        assert_eq!(c.next().unwrap().kind, Kind::Same, "the last pass matched the reference");
    }

    #[test]
    fn no_call_without_a_pass_to_learn_from_or_when_off() {
        let mut c = coach();
        assert!(drive_laps(&mut c, false, &[Drive { brake_m: 145.0, ..GOOD }, Drive { brake_m: 145.0, ..GOOD }]).is_empty());
        assert!(c.next().is_none());
        let mut c = Coach::default();
        assert!(drive_laps(&mut c, true, &[GOOD, GOOD]).is_empty(), "no section");
    }

    #[test]
    fn never_in_a_race_or_the_pits() {
        let inp = Input { live: true, ..Default::default() };
        assert!(active(true, &inp));
        assert!(!active(true, &Input { race: true, ..inp.clone() }), "a race, even with the coach mode forced on");
        assert!(!active(false, &inp), "the race engineer");
        assert!(!active(true, &Input { in_pit: true, ..inp.clone() }));
        assert!(!active(true, &Input { yellow: true, ..inp.clone() }));
        // Switched off mid-lap: the pass is dropped, nothing is said.
        let mut c = coach();
        let d = Drive { brake_m: 145.0, ..GOOD };
        drive_laps(&mut c, true, &[d]);
        assert!(c.next().is_some());
        assert!(drive_laps(&mut c, false, &[d]).is_empty());
    }

    #[test]
    fn the_radio_is_held_a_few_seconds_before_the_call() {
        let mut c = coach();
        drive_laps(&mut c, true, &[Drive { brake_m: 145.0, ..GOOD }]);
        let v = 250.0 / 3.6;
        // (metres to the brake point, holding, called) every tick of the approach at 250 km/h.
        let mut seen = Vec::new();
        let bp = c.target + sec().w0;
        let mut m = bp - 600.0;
        let mut now = 2_000_000;
        while m < bp {
            let out = c.step(true, &Tick { now_ms: now, pos: m / LEN, speed_kmh: 250.0, gas: 1.0, voice_speed: 1.0, x: m, ..Default::default() });
            seen.push((bp - m, c.holding(), !out.is_empty()));
            m += v * 0.1;
            now += 100;
        }
        let first_hold = seen.iter().find(|x| x.1).unwrap().0;
        let call = seen.iter().find(|x| x.2).unwrap().0;
        assert!(first_hold > call + v * (HOLD_S - 0.2) && first_hold <= call + v * (HOLD_S + 0.2), "{seen:?}");
        assert!(!seen.last().unwrap().1, "released once called");
    }

    #[test]
    fn too_late_for_the_call_says_nothing() {
        let mut c = coach();
        drive_laps(&mut c, true, &[Drive { brake_m: 145.0, ..GOOD }]);
        // Joining 40 m before the brake point at 250 km/h: the call could not end in time.
        let mut out = Vec::new();
        let start = (1000.0 - 145.0 - 40.0) / LEN;
        for i in 0..5 {
            let pos = start + i as f32 * 7.0 / LEN;
            out.extend(c.step(true, &Tick { now_ms: 1_000_000 + i * 100, pos, speed_kmh: 250.0, gas: 1.0, voice_speed: 1.0, ..Default::default() }));
        }
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn heard_requests() {
        assert_eq!(heard("Train turn five"), Some(Heard::Train(5, 5)));
        assert_eq!(heard("train turn 5."), Some(Heard::Train(5, 5)));
        assert_eq!(heard("Let's practice turns 7 to 5"), Some(Heard::Train(5, 7)));
        assert_eq!(heard("Coach me through turns twelve and thirteen"), Some(Heard::Train(12, 13)));
        assert_eq!(heard("I want to work on T3"), Some(Heard::Train(3, 3)));
        assert_eq!(heard("Stop training."), Some(Heard::Stop));
        assert_eq!(heard("Stop the coaching please"), Some(Heard::Stop));
        assert_eq!(heard("What's my best lap?"), None);
        assert_eq!(heard("How was turn five?"), None);
        assert_eq!(heard("Training"), None, "no corner");
    }

    #[test]
    fn a_hand_pick_wins_over_the_focus() {
        use crate::focus::Goal;
        let key = track_key("ac", "test_focus_track", "");
        let corner = Goal::Corner { n: 4, from: 0.1, to: 0.2, best_ms: 1, free_ms: 300, target_ms: 150 };
        from_focus("ac", "Test_Focus_Track", "", &corner);
        assert_eq!(training(&key).map(|t| (t.from, t.source)), Some((4, "focus".to_string())));
        set_training(key.clone(), 6, 7, "pick");
        from_focus("ac", "test_focus_track", "", &corner);
        assert_eq!(training(&key).map(|t| (t.from, t.to)), Some((6, 7)));
        clear_training(&key);
        from_focus("ac", "test_focus_track", "", &corner);
        from_focus("ac", "test_focus_track", "", &Goal::Lap { ms: 90_000, pb_ms: None });
        assert_eq!(training(&key), None, "a lap focus trains no corner");
    }
}
