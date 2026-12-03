//! Driving fundamentals per lap and per session, from the stored samples:
//! coasting, full throttle, throttle lifts and stabs, how the brake comes off,
//! and steering corrections. Placed on the track's shared corners
//! (crate::corners), averaged over a session beside its best lap, with the
//! three things most worth fixing in plain words.
//!
//! What each number means:
//! - **Coasting**: throttle and brake both at 5% or less, moving, for 0.1 s or
//!   more. A lift for a gear change (same pedal before and after, 0.5 s at most)
//!   does not count.
//! - **Full throttle**: share of the lap's time at 95% throttle or more.
//! - **Throttle lift or stab**: the throttle comes back by 15% or more and is
//!   put on again by as much within 1.5 s, not braking, not for a gear change.
//! - **Brake release**: from the end of hard braking (80% of the peak) to off
//!   (5%). Sharp when 60% of the peak or more comes off within 0.1 s.
//! - **Steering correction**: inside a corner the wheel is unwound by 15% of
//!   that corner's lock or more (and 6% of the lap's) and wound on again within 1 s.

use crate::corners::{Corners, TrackCorner};
use crate::recorder;
use crate::sessions;
use crate::store::{self, PlayerLap};
use crate::Shared;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::Json;
use rusqlite::Connection;
use serde::Serialize;

/// A pedal at or under this is off.
const PEDAL_OFF: f32 = 0.05;
const FULL_THROTTLE: f32 = 0.95;
/// Slower than this is standing or crawling: not driving.
const MOVING_KMH: f32 = 20.0;
/// A longer step between samples is a hole in the recording, not time driven.
const MAX_STEP_MS: f32 = 250.0;
/// The foot moving across from one pedal to the other is not coasting.
const COAST_MIN_MS: f32 = 100.0;
const SHIFT_MAX_MS: f32 = 500.0;
const SHIFT_NEAR_MS: f32 = 100.0;
const THROTTLE_DIP: f32 = 0.15;
const THROTTLE_DIP_MS: f32 = 1500.0;
/// Braking lighter than this has no release worth judging.
const BRAKE_PEAK: f32 = 0.3;
/// Brake off for less than this between two presses is one braking.
const BRAKE_GAP_MS: f32 = 200.0;
const SHARP_WINDOW_MS: f32 = 100.0;
pub const SHARP_DROP: f32 = 0.6;
const STEER_DIP: f32 = 0.15;
const STEER_DIP_MS: f32 = 1000.0;
/// An unwind must also be this share of the lap's lock (so a fast kink's small
/// movements do not count), taken at the 99th percentile (not a spin's).
const STEER_FLOOR: f32 = 0.06;
/// Steering under this in a corner is a kink: nothing to correct.
const STEER_MIN: f32 = 0.03;
/// The steering is smoothed over this much time first (kerbs, wheel noise).
const STEER_SMOOTH_MS: f32 = 60.0;
/// A straight's coasting further than this before the next corner belongs to no corner.
const ENTRY_M: f32 = 350.0;
/// Up to here past a corner's end still counts as leaving it.
const EXIT_M: f32 = 40.0;
/// Laps slower than this against the session's best are not averaged (a spin, traffic, a cool-down lap).
const SLOW_LAP: f32 = 1.07;

// ---------------------------------------------------------------- one lap

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Before the apex.
    Into,
    /// Across it.
    Through,
    /// After it.
    Out,
}

impl Phase {
    fn words(self) -> &'static str {
        match self {
            Phase::Into => "into",
            Phase::Through => "through",
            Phase::Out => "out of",
        }
    }
}

/// The measures of a lap or of one corner; averages of them over a session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Numbers {
    pub coast_s: f32,
    pub coast_m: f32,
    pub throttle_lifts: f32,
    /// Brakings whose release was judged, and how many came off sharply.
    pub releases: f32,
    pub sharp_releases: f32,
    /// Average release time; None when nothing was braked for.
    pub release_s: Option<f32>,
    pub steer_corrections: f32,
}

impl Numbers {
    fn release(&mut self, s: f32, sharp: bool) {
        let n = self.releases;
        self.release_s = Some((self.release_s.unwrap_or(0.0) * n + s) / (n + 1.0));
        self.releases += 1.0;
        self.sharp_releases += sharp as u8 as f32;
    }
}

fn mean(v: &[Numbers]) -> Numbers {
    if v.is_empty() {
        return Numbers::default();
    }
    let n = v.len() as f32;
    let avg = |f: fn(&Numbers) -> f32| v.iter().map(f).sum::<f32>() / n;
    let rel: f32 = v.iter().map(|x| x.releases).sum();
    Numbers {
        coast_s: avg(|x| x.coast_s),
        coast_m: avg(|x| x.coast_m),
        throttle_lifts: avg(|x| x.throttle_lifts),
        releases: avg(|x| x.releases),
        sharp_releases: avg(|x| x.sharp_releases),
        release_s: (rel > 0.0).then(|| v.iter().map(|x| x.release_s.unwrap_or(0.0) * x.releases).sum::<f32>() / rel),
        steer_corrections: avg(|x| x.steer_corrections),
    }
}

/// One stretch of coasting.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Coast {
    /// Lap position (0..1) and world position where it began.
    pub pos: f32,
    pub x: f32,
    pub z: f32,
    pub s: f32,
    pub m: f32,
    pub corner: Option<u32>,
    pub phase: Option<Phase>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CornerNumbers {
    pub corner: u32,
    /// Where most of its coasting was.
    pub phase: Option<Phase>,
    #[serde(flatten)]
    pub n: Numbers,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LapFundamentals {
    pub lap_id: i64,
    pub lap_ms: i32,
    /// False: the lap carries no pedal data (another car's lap).
    pub has_inputs: bool,
    /// The samples cover the whole lap.
    pub complete: bool,
    pub full_throttle_pct: f32,
    #[serde(flatten)]
    pub n: Numbers,
    pub coasts: Vec<Coast>,
    /// One per corner of the track's shared list, in lap order.
    pub corners: Vec<CornerNumbers>,
    /// Up to three things to fix on this lap.
    pub fixes: Vec<Fix>,
}

/// One of a lap's columns by name, cut to the shortest.
struct Cols<'a> {
    n: usize,
    t: &'a [f32],
    pos: &'a [f32],
    speed: &'a [f32],
    gas: &'a [f32],
    brake: &'a [f32],
    steer: &'a [f32],
    gear: &'a [f32],
    x: &'a [f32],
    z: &'a [f32],
}

impl<'a> Cols<'a> {
    fn of(cols: &'a [Vec<f32>]) -> Self {
        let c = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i)).map(|v| v.as_slice()).unwrap_or(&[]);
        let (t, pos, speed, gas, brake) = (c("t_ms"), c("pos"), c("speed_kmh"), c("gas"), c("brake"));
        let (steer, gear, x, z) = (c("steer"), c("gear"), c("x"), c("z"));
        let n = [t, pos, speed, gas, brake, steer, gear, x, z].iter().map(|v| v.len()).min().unwrap_or(0);
        Cols { n, t, pos, speed, gas, brake, steer, gear, x, z }
    }
    /// Time from sample `i` to the next, ms: 0 over a hole or a timer jump.
    fn dt(&self, i: usize) -> f32 {
        if i + 1 >= self.n {
            return 0.0;
        }
        let d = self.t[i + 1] - self.t[i];
        if d > 0.0 && d <= MAX_STEP_MS { d } else { 0.0 }
    }
    fn span_ms(&self, a: usize, b: usize) -> f32 {
        (a..b).map(|i| self.dt(i)).sum()
    }
    fn span_m(&self, a: usize, b: usize) -> f32 {
        (a..b).map(|i| self.dt(i) / 1000.0 * self.speed[i] / 3.6).sum()
    }
    /// The first sample `ms` or more before / after `i`.
    fn back(&self, i: usize, ms: f32) -> usize {
        let mut k = i;
        while k > 0 && self.t[i] - self.t[k] < ms && self.t[k - 1] <= self.t[k] {
            k -= 1;
        }
        k
    }
    fn fwd(&self, i: usize, ms: f32) -> usize {
        let mut k = i;
        while k + 1 < self.n && self.t[k] - self.t[i] < ms && self.t[k + 1] >= self.t[k] {
            k += 1;
        }
        k
    }
    /// A gear change between samples `a` and `b`, or within `SHIFT_NEAR_MS` of them.
    fn shifts(&self, a: usize, b: usize) -> bool {
        let (a, b) = (self.back(a, SHIFT_NEAR_MS), self.fwd(b, SHIFT_NEAR_MS));
        (a + 1..=b.min(self.n - 1)).any(|i| self.gear[i] != self.gear[i - 1])
    }
}

/// `to` minus `from` as a lap fraction, wrapped to -0.5..0.5.
fn rel(from: f32, to: f32) -> f32 {
    let d = (to - from).rem_euclid(1.0);
    if d > 0.5 { d - 1.0 } else { d }
}

/// A corner's start and end around its apex as signed lap fractions. Corners
/// from a speed trace have no extent: 60 m each way, not past half-way to a neighbour.
fn extent(list: &[TrackCorner], k: usize, length_m: f32) -> (f32, f32) {
    let c = &list[k];
    let (a, b) = (rel(c.apex, c.start).min(0.0), rel(c.apex, c.end).max(0.0));
    if (b - a) * length_m >= 15.0 || length_m <= 0.0 {
        return (a, b);
    }
    let r = 60.0 / length_m;
    let n = list.len();
    if n < 2 {
        return (-r, r);
    }
    let (prev, next) = (&list[(k + n - 1) % n], &list[(k + 1) % n]);
    (-r.min((c.apex - prev.apex).rem_euclid(1.0) / 2.0), r.min((next.apex - c.apex).rem_euclid(1.0) / 2.0))
}

/// Index of the corner lap position `pos` belongs to: the one it is in, the one
/// just left, else the one coming up. None on a straight far from any.
pub fn place(list: &[TrackCorner], pos: f32, length_m: f32) -> Option<usize> {
    let ext: Vec<(f32, f32)> = (0..list.len()).map(|k| extent(list, k, length_m)).collect();
    let inside = (0..list.len())
        .filter(|&k| (ext[k].0..=ext[k].1).contains(&rel(list[k].apex, pos)))
        .min_by(|&a, &b| rel(list[a].apex, pos).abs().total_cmp(&rel(list[b].apex, pos).abs()));
    if inside.is_some() {
        return inside;
    }
    let nearest = |f: &dyn Fn(usize) -> f32| (0..list.len()).map(|k| (k, f(k) * length_m)).min_by(|a, b| a.1.total_cmp(&b.1));
    let (next, to_m) = nearest(&|k| (list[k].apex + ext[k].0 - pos).rem_euclid(1.0))?;
    let (prev, from_m) = nearest(&|k| (pos - list[k].apex - ext[k].1).rem_euclid(1.0))?;
    if from_m <= EXIT_M && from_m < to_m {
        Some(prev)
    } else {
        (to_m <= ENTRY_M).then_some(next)
    }
}

/// A fall from a high and the rise after it, both by `thr` or more: where the
/// fall began, the lowest point, and where the rise reached `thr`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dip {
    pub from: usize,
    pub low: usize,
    pub to: usize,
}

pub fn dips(v: &[f32], thr: f32) -> Vec<Dip> {
    let mut out = Vec::new();
    if v.is_empty() {
        return out;
    }
    let (mut high, mut high_i, mut low_i, mut falling) = (v[0], 0, 0, false);
    for i in 1..v.len() {
        if !falling {
            if v[i] > high {
                high = v[i];
            }
            if v[i] >= high - 0.2 * thr {
                high_i = i;
            }
            if v[i] <= high - thr {
                falling = true;
                low_i = i;
            }
        } else {
            if v[i] < v[low_i] {
                low_i = i;
            }
            if v[i] >= v[low_i] + thr {
                out.push(Dip { from: high_i, low: low_i, to: i });
                falling = false;
                high = v[i];
                high_i = i;
            }
        }
    }
    out
}

/// Stretches of coasting as sample ranges (end exclusive).
fn coast_runs(c: &Cols) -> Vec<(usize, usize)> {
    let off = |i: usize| c.gas[i] <= PEDAL_OFF && c.brake[i] <= PEDAL_OFF && c.speed[i] >= MOVING_KMH;
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.n {
        if !off(i) {
            i += 1;
            continue;
        }
        let a = i;
        while i < c.n && off(i) {
            i += 1;
        }
        let ms = c.span_ms(a, i.min(c.n - 1));
        if ms < COAST_MIN_MS {
            continue;
        }
        // A lift for a gear change: the same pedal before and after.
        if a > 0 && i < c.n && ms <= SHIFT_MAX_MS && c.shifts(a, i) {
            let gas = c.gas[a - 1] > PEDAL_OFF && c.gas[i] > PEDAL_OFF;
            let brake = c.brake[a - 1] > PEDAL_OFF && c.brake[i] > PEDAL_OFF;
            if gas || brake {
                continue;
            }
        }
        out.push((a, i));
    }
    out
}

/// One braking's release.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Release {
    /// Sample where the brake was off.
    off: usize,
    s: f32,
    /// Largest share of the peak that came off within `SHARP_WINDOW_MS`.
    drop: f32,
}

fn releases(c: &Cols) -> Vec<Release> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.n {
        if c.brake[i] <= PEDAL_OFF {
            i += 1;
            continue;
        }
        let a = i;
        let mut off;
        loop {
            while i < c.n && c.brake[i] > PEDAL_OFF {
                i += 1;
            }
            off = i;
            // Pressed again at once: the same braking.
            let mut k = i;
            while k < c.n && c.brake[k] <= PEDAL_OFF && c.span_ms(off, k) < BRAKE_GAP_MS {
                k += 1;
            }
            if k < c.n && c.brake[k] > PEDAL_OFF {
                i = k;
            } else {
                break;
            }
        }
        if off >= c.n {
            break; // still braking at the end of the lap
        }
        let peak = c.brake[a..off].iter().copied().fold(0.0, f32::max);
        let moving = c.speed[off] >= MOVING_KMH;
        if peak < BRAKE_PEAK || !moving {
            continue;
        }
        let hard = (a..off).rev().find(|&k| c.brake[k] >= 0.8 * peak).unwrap_or(a);
        let mut drop: f32 = 0.0;
        let mut w = hard;
        for k in hard..=off {
            while c.t[k] - c.t[w] > SHARP_WINDOW_MS {
                w += 1;
            }
            drop = drop.max((c.brake[w] - c.brake[k]) / peak);
        }
        out.push(Release { off, s: c.span_ms(hard, off) / 1000.0, drop });
    }
    out
}

/// Steering smoothed over ± half of `STEER_SMOOTH_MS`.
fn smooth(c: &Cols) -> Vec<f32> {
    let (mut a, mut b) = (0, 0);
    let half = STEER_SMOOTH_MS / 2.0;
    (0..c.n)
        .map(|i| {
            while a < i && (c.t[i] - c.t[a] > half || c.t[a] > c.t[i]) {
                a += 1;
            }
            b = b.max(i);
            while b + 1 < c.n && c.t[b + 1] - c.t[i] <= half && c.t[b + 1] >= c.t[i] {
                b += 1;
            }
            c.steer[a..=b].iter().sum::<f32>() / (b - a + 1) as f32
        })
        .collect()
}

/// Corrections in one corner: `steer` and `t` over its samples.
fn corrections(steer: &[f32], t: &[f32], floor: f32) -> usize {
    let sgn = if steer.iter().sum::<f32>() >= 0.0 { 1.0 } else { -1.0 };
    let v: Vec<f32> = steer.iter().map(|s| s * sgn).collect();
    let peak = v.iter().copied().fold(0.0, f32::max);
    if peak < STEER_MIN {
        return 0;
    }
    // From turn-in to unwinding: the wheel past 30% of the corner's lock.
    let on = |s: &f32| *s >= 0.3 * peak;
    let (Some(a), Some(b)) = (v.iter().position(on), v.iter().rposition(on)) else { return 0 };
    dips(&v[a..=b], (STEER_DIP * peak).max(floor)).iter().filter(|d| t[a + d.to] - t[a + d.from] <= STEER_DIP_MS).count()
}

/// Did the lap drive the whole way round (48 of 50 slices of the lap, moving)?
fn covers(c: &Cols) -> bool {
    let mut seen = [false; 50];
    for i in 0..c.n {
        if c.speed[i] >= MOVING_KMH && (0.0..1.0).contains(&c.pos[i]) {
            seen[(c.pos[i] * 50.0) as usize] = true;
        }
    }
    seen.iter().filter(|s| **s).count() >= 48
}

/// Everything about one lap. `cols` are `recorder::FIELDS` columns.
pub fn measure(lap_id: i64, lap_ms: i32, cols: &[Vec<f32>], track: &Corners, length_m: f32) -> LapFundamentals {
    let c = Cols::of(cols);
    let list = &track.corners;
    let mut corners: Vec<CornerNumbers> = list.iter().map(|t| CornerNumbers { corner: t.n, phase: None, n: Numbers::default() }).collect();
    let mut out = LapFundamentals { lap_id, lap_ms, ..Default::default() };
    out.has_inputs = c.n > 1 && c.gas[..c.n].iter().any(|g| *g > 0.3);
    if !out.has_inputs {
        return out;
    }
    out.complete = covers(&c);
    let length = if length_m > 0.0 { length_m } else { c.span_m(0, c.n - 1).max(1.0) };

    let total = c.span_ms(0, c.n - 1);
    let full: f32 = (0..c.n).filter(|&i| c.gas[i] >= FULL_THROTTLE && c.speed[i] >= MOVING_KMH).map(|i| c.dt(i)).sum();
    out.full_throttle_pct = if total > 0.0 { 100.0 * full / total } else { 0.0 };

    let mut longest = vec![0.0f32; list.len()];
    for (a, b) in coast_runs(&c) {
        let e = b.min(c.n - 1);
        let (s, m) = (c.span_ms(a, e) / 1000.0, c.span_m(a, e));
        out.n.coast_s += s;
        out.n.coast_m += m;
        let k = place(list, c.pos[(a + e) / 2], length);
        let phase = k.map(|k| {
            let (r0, r1) = (rel(list[k].apex, c.pos[a]), rel(list[k].apex, c.pos[e]));
            if r1 <= 0.0 {
                Phase::Into
            } else if r0 >= 0.0 {
                Phase::Out
            } else {
                Phase::Through
            }
        });
        if let Some(k) = k {
            corners[k].n.coast_s += s;
            corners[k].n.coast_m += m;
            if s > longest[k] {
                longest[k] = s;
                corners[k].phase = phase;
            }
        }
        out.coasts.push(Coast { pos: c.pos[a], x: c.x[a], z: c.z[a], s, m, corner: k.map(|k| list[k].n), phase });
    }

    for d in dips(&c.gas[..c.n], THROTTLE_DIP) {
        let braking = (d.from..=d.to).any(|i| c.brake[i] > PEDAL_OFF);
        if braking || c.speed[d.low] < MOVING_KMH || c.t[d.to] - c.t[d.from] > THROTTLE_DIP_MS || c.shifts(d.from, d.to) {
            continue;
        }
        out.n.throttle_lifts += 1.0;
        if let Some(k) = place(list, c.pos[d.low], length) {
            corners[k].n.throttle_lifts += 1.0;
        }
    }

    for r in releases(&c) {
        let sharp = r.drop >= SHARP_DROP;
        out.n.release(r.s, sharp);
        if let Some(k) = place(list, c.pos[r.off], length) {
            corners[k].n.release(r.s, sharp);
        }
    }

    let steer = smooth(&c);
    let mut locks: Vec<f32> = steer.iter().map(|s| s.abs()).collect();
    locks.sort_by(f32::total_cmp);
    let floor = STEER_FLOOR * locks[(locks.len() - 1) * 99 / 100];
    for (k, tc) in list.iter().enumerate() {
        let (a, b) = extent(list, k, length);
        // Runs of consecutive samples in the corner (one per pass).
        let mut i = 0;
        while i < c.n {
            let inside = |i: usize| (a..=b).contains(&rel(tc.apex, c.pos[i])) && c.speed[i] >= MOVING_KMH;
            if !inside(i) {
                i += 1;
                continue;
            }
            let s = i;
            while i < c.n && inside(i) {
                i += 1;
            }
            corners[k].n.steer_corrections += corrections(&steer[s..i], &c.t[s..i], floor) as f32;
        }
        out.n.steer_corrections += corners[k].n.steer_corrections;
    }
    out.corners = corners;
    out.fixes = fixes(&[&out], None);
    out
}

// ---------------------------------------------------------------- what to fix

/// One thing to fix, in plain words.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fix {
    /// "coast", "throttle", "brake" or "steering".
    pub kind: &'static str,
    pub corner: u32,
    pub text: String,
    /// How the best lap did there (sessions only).
    pub best: Option<String>,
    /// What the list is ordered by; rough seconds, not a measured time loss.
    #[serde(skip)]
    pub score: f32,
}

/// "on every lap", "on most laps", "on 3 of 8 laps"; "" for a single lap.
fn on_laps(k: usize, n: usize) -> String {
    if n <= 1 {
        String::new()
    } else if k == n {
        " on every lap".into()
    } else if 2 * k > n {
        " on most laps".into()
    } else {
        format!(" on {k} of {n} laps")
    }
}

fn times(v: f32) -> String {
    match v.round() as i32 {
        ..=1 => "once".into(),
        2 => "twice".into(),
        n => format!("{n} times"),
    }
}

/// Up to three, worst first, no more than two of one kind. An item needs to be
/// there on at least half of the laps.
pub fn fixes(laps: &[&LapFundamentals], best: Option<&LapFundamentals>) -> Vec<Fix> {
    let n = laps.len();
    let mut all: Vec<Fix> = Vec::new();
    let corner_count = laps.first().map_or(0, |l| l.corners.len());
    for k in 0..corner_count {
        let cs: Vec<&CornerNumbers> = laps.iter().filter_map(|l| l.corners.get(k)).collect();
        let t = cs[0].corner;
        let b = best.and_then(|l| l.corners.get(k)).map(|c| c.n);
        // Average over the laps it happened on, how many those are; None under half.
        let usual = |f: &dyn Fn(&Numbers) -> f32, min: f32| {
            let v: Vec<f32> = cs.iter().map(|c| f(&c.n)).filter(|v| *v >= min).collect();
            (!v.is_empty() && 2 * v.len() >= n).then(|| (v.iter().sum::<f32>() / v.len() as f32, v.len()))
        };
        if let Some((s, on)) = usual(&|x| x.coast_s, 0.3) {
            let ph = [Phase::Into, Phase::Through, Phase::Out]
                .into_iter()
                .max_by_key(|p| cs.iter().filter(|c| c.n.coast_s >= 0.3 && c.phase == Some(*p)).count() * 10 + 2 - *p as usize)
                .unwrap_or(Phase::Into);
            all.push(Fix {
                kind: "coast",
                corner: t,
                text: format!("You coast {s:.1} s {} T{t}{}", ph.words(), on_laps(on, n)),
                best: b.map(|b| if b.coast_s >= 0.05 { format!("{:.1} s on your best lap", b.coast_s) } else { "not on your best lap".into() }),
                score: s * on as f32 / n as f32,
            });
        }
        if let Some((v, on)) = usual(&|x| x.throttle_lifts, 1.0) {
            all.push(Fix {
                kind: "throttle",
                corner: t,
                text: format!("You back off and get on the throttle again {} at T{t}{}", times(v), on_laps(on, n)),
                best: b.map(|b| if b.throttle_lifts > 0.0 { format!("{} on your best lap", times(b.throttle_lifts)) } else { "not on your best lap".into() }),
                score: 0.2 * v * on as f32 / n as f32,
            });
        }
        if let Some((_, on)) = usual(&|x| x.sharp_releases, 1.0) {
            all.push(Fix {
                kind: "brake",
                corner: t,
                text: format!("You let go of most of the brake at once at T{t}{}; ease it off", on_laps(on, n)),
                best: b.map(|b| match b.release_s {
                    Some(_) if b.sharp_releases > 0.0 => "on your best lap too".into(),
                    Some(s) => format!("{s:.1} s release on your best lap"),
                    None => "no braking there on your best lap".into(),
                }),
                score: 0.2 * on as f32 / n as f32,
            });
        }
        if let Some((v, on)) = usual(&|x| x.steer_corrections, 1.0) {
            all.push(Fix {
                kind: "steering",
                corner: t,
                text: format!("You correct the steering {} in T{t}{}", times(v), on_laps(on, n)),
                best: b.map(|b| if b.steer_corrections > 0.0 { format!("{} on your best lap", times(b.steer_corrections)) } else { "not on your best lap".into() }),
                score: 0.15 * v * on as f32 / n as f32,
            });
        }
    }
    all.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.corner.cmp(&b.corner)));
    let mut out: Vec<Fix> = Vec::new();
    for f in all {
        if out.len() < 3 && out.iter().filter(|o| o.kind == f.kind).count() < 2 {
            out.push(f);
        }
    }
    out
}

// ---------------------------------------------------------------- a session

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Totals {
    pub full_throttle_pct: f32,
    #[serde(flatten)]
    pub n: Numbers,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CornerPair {
    pub corner: u32,
    pub phase: Option<Phase>,
    /// Laps with 0.1 s of coasting or more here.
    pub coast_laps: usize,
    pub avg: Numbers,
    pub best: Numbers,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LapTotals {
    pub lap_id: i64,
    /// 1-based, in the session's lap list.
    pub lap_index: usize,
    pub lap_ms: i32,
    #[serde(flatten)]
    pub t: Totals,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SessionFundamentals {
    /// Laps left out (out laps, partial, much slower than the best).
    pub left_out: usize,
    pub best_lap_id: Option<i64>,
    pub best_ms: Option<i32>,
    pub avg: Totals,
    pub best: Totals,
    pub laps: Vec<LapTotals>,
    pub corners: Vec<CornerPair>,
    pub fixes: Vec<Fix>,
}

fn totals(l: &LapFundamentals) -> Totals {
    Totals { full_throttle_pct: l.full_throttle_pct, n: l.n }
}

/// The report from the session's timed laps: (1-based index, valid, measures).
/// `all` is how many laps the session has.
pub fn session_of(timed: &[(usize, bool, LapFundamentals)], all: usize) -> SessionFundamentals {
    let full: Vec<&(usize, bool, LapFundamentals)> = timed.iter().filter(|l| l.2.has_inputs && l.2.complete && l.2.lap_ms > 0).collect();
    // The best valid lap; without one, the fastest.
    let fastest = |valid: bool| full.iter().filter(|l| l.1 || !valid).min_by_key(|l| (l.2.lap_ms, l.2.lap_id)).map(|l| &l.2);
    let Some(best) = fastest(true).or_else(|| fastest(false)) else {
        return SessionFundamentals { left_out: all, ..Default::default() };
    };
    let used: Vec<&&(usize, bool, LapFundamentals)> = full.iter().filter(|l| l.2.lap_ms as f32 <= best.lap_ms as f32 * SLOW_LAP).collect();
    let ls: Vec<&LapFundamentals> = used.iter().map(|l| &l.2).collect();
    let corners = best
        .corners
        .iter()
        .enumerate()
        .map(|(k, b)| {
            let here: Vec<&CornerNumbers> = ls.iter().filter_map(|l| l.corners.get(k)).collect();
            let phase = [Phase::Into, Phase::Through, Phase::Out]
                .into_iter()
                .map(|p| (p, here.iter().filter(|c| c.phase == Some(p)).count()))
                .filter(|p| p.1 > 0)
                .max_by_key(|p| p.1)
                .map(|p| p.0);
            CornerPair {
                corner: b.corner,
                phase,
                coast_laps: here.iter().filter(|c| c.n.coast_s > 0.0).count(),
                avg: mean(&here.iter().map(|c| c.n).collect::<Vec<_>>()),
                best: b.n,
            }
        })
        .collect();
    SessionFundamentals {
        left_out: all - used.len(),
        best_lap_id: Some(best.lap_id),
        best_ms: Some(best.lap_ms),
        avg: Totals {
            full_throttle_pct: ls.iter().map(|l| l.full_throttle_pct).sum::<f32>() / ls.len() as f32,
            n: mean(&ls.iter().map(|l| l.n).collect::<Vec<_>>()),
        },
        best: totals(best),
        laps: used.iter().map(|l| LapTotals { lap_id: l.2.lap_id, lap_index: l.0, lap_ms: l.2.lap_ms, t: totals(&l.2) }).collect(),
        corners,
        fixes: fixes(&ls, (ls.len() > 1).then_some(best)),
    }
}

// ---------------------------------------------------------------- HTTP

fn db(e: rusqlite::Error) -> StatusCode {
    eprintln!("laptrace-server: fundamentals: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

fn lap_report(conn: &Connection, id: i64) -> Result<LapFundamentals, StatusCode> {
    let (ctx, lap_ms, blob) = store::lap_with_context(conn, id).map_err(db)?.ok_or(StatusCode::NOT_FOUND)?;
    let track = crate::corners::for_track(conn, &ctx.game, &ctx.track, &ctx.layout);
    Ok(measure(id, lap_ms, &recorder::decode_columns(&blob), &track, ctx.track_length_m))
}

fn session_report(conn: &Connection, key: i64) -> Result<SessionFundamentals, StatusCode> {
    let all = store::player_laps(conn).map_err(db)?;
    let groups = sessions::group_sessions(&all, sessions::SESSION_GAP_MS);
    let s: &Vec<&PlayerLap> = groups.iter().find(|s| s[0].id == key).ok_or(StatusCode::NOT_FOUND)?;
    let mut timed = Vec::new();
    for (i, l) in s.iter().enumerate().filter(|(_, l)| l.kind == "timed") {
        timed.push((i + 1, l.valid, lap_report(conn, l.id)?));
    }
    Ok(session_of(&timed, s.len()))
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

/// GET /api/fundamentals/lap/{id}
pub async fn lap_json(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<LapFundamentals>, StatusCode> {
    with_conn(app, move |c| lap_report(c, id).map(Json)).await
}

/// GET /api/fundamentals/session/{key}
pub async fn session_json(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<SessionFundamentals>, StatusCode> {
    with_conn(app, move |c| session_report(c, key).map(Json)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: f32 = 4000.0;

    fn track() -> Corners {
        let c = |n: u32, apex: f32, w: f32| TrackCorner { n, apex, start: apex - w, end: apex + w, dir: "L", min_radius: 50.0 };
        Corners { source: "driven", corners: vec![c(1, 0.25, 0.02), c(2, 0.75, 0.02)] }
    }

    #[derive(Clone, Copy)]
    struct S {
        gas: f32,
        brake: f32,
        steer: f32,
        gear: f32,
    }

    /// 100 s at a steady 144 km/h (40 m/s, 4000 m), a sample every 10 ms; `f` gives
    /// the controls at time t (seconds). t = 25 is T1's apex, 75 is T2's.
    fn lap(f: impl Fn(f32) -> S) -> Vec<Vec<f32>> {
        let mut cols = vec![Vec::new(); recorder::FIELDS.len()];
        for i in 0..10_000 {
            let t = i as f32 / 100.0;
            let s = f(t);
            for (k, v) in [t * 1000.0, t / 100.0, 144.0, s.gas, s.brake, s.steer, s.gear, 5000.0, t * 40.0, 0.0, 0.0, 0.0].into_iter().enumerate() {
                cols[k].push(v);
            }
        }
        cols
    }
    const FLAT: S = S { gas: 1.0, brake: 0.0, steer: 0.0, gear: 4.0 };
    fn run(f: impl Fn(f32) -> S) -> LapFundamentals {
        measure(1, 100_000, &lap(f), &track(), LEN)
    }
    fn near(a: f32, b: f32, tol: f32) {
        assert!((a - b).abs() <= tol, "{a} is not {b}");
    }
    fn within(t: f32, a: f32, b: f32) -> bool {
        t >= a && t < b
    }

    #[test]
    fn flat_out_has_nothing_to_fix() {
        let l = run(|_| FLAT);
        assert!(l.has_inputs && l.complete);
        near(l.full_throttle_pct, 100.0, 0.1);
        assert_eq!(l.n, Numbers::default());
        assert!(l.fixes.is_empty());
    }

    #[test]
    fn coasting_is_timed_and_placed() {
        // 0.6 s before T1 (its span starts at t = 23).
        let l = run(|t| if within(t, 22.0, 22.6) { S { gas: 0.04, ..FLAT } } else if within(t, 22.6, 24.0) { S { gas: 0.0, brake: 0.2, ..FLAT } } else { FLAT });
        near(l.n.coast_s, 0.6, 0.011);
        near(l.n.coast_m, 24.0, 0.5);
        assert_eq!(l.coasts.len(), 1);
        assert_eq!((l.coasts[0].corner, l.coasts[0].phase), (Some(1), Some(Phase::Into)));
        near(l.corners[0].n.coast_s, 0.6, 0.011);
        assert_eq!(l.corners[1].n.coast_s, 0.0);
        assert_eq!(l.fixes[0].text, "You coast 0.6 s into T1");
        near(l.full_throttle_pct, 98.0, 0.05);
    }

    #[test]
    fn phases_around_the_apex() {
        let coast = |a: f32, b: f32| run(move |t| if within(t, a, b) { S { gas: 0.0, ..FLAT } } else { FLAT }).coasts[0].phase;
        assert_eq!(coast(24.0, 24.8), Some(Phase::Into));
        assert_eq!(coast(24.8, 25.4), Some(Phase::Through));
        assert_eq!(coast(25.2, 26.0), Some(Phase::Out));
        // Mid-straight, 800 m before T2: no corner.
        assert_eq!(coast(50.0, 51.0), None);
    }

    #[test]
    fn a_lift_for_a_gear_change_is_not_coasting() {
        let gear = |t: f32| if t < 40.15 { 4.0 } else { 5.0 };
        let l = run(|t| S { gear: gear(t), gas: if within(t, 40.0, 40.3) { 0.0 } else { 1.0 }, ..FLAT });
        assert_eq!(l.n.coast_s, 0.0);
        assert_eq!(l.n.throttle_lifts, 0.0);
        // The same lift without the shift counts as both.
        let l = run(|t| S { gas: if within(t, 40.0, 40.3) { 0.0 } else { 1.0 }, ..FLAT });
        near(l.n.coast_s, 0.3, 0.011);
        assert_eq!(l.n.throttle_lifts, 1.0);
        // From throttle to brake with a downshift in between is coasting.
        let l = run(|t| S {
            gear: if t < 22.2 { 4.0 } else { 3.0 },
            gas: if within(t, 22.0, 24.0) { 0.0 } else { 1.0 },
            brake: if within(t, 22.4, 24.0) { 0.2 } else { 0.0 },
            ..FLAT
        });
        near(l.n.coast_s, 0.4, 0.011);
    }

    #[test]
    fn the_foot_crossing_over_and_standing_still_are_not_coasting() {
        let l = run(|t| S { gas: if within(t, 22.0, 24.0) { 0.0 } else { 1.0 }, brake: if within(t, 22.08, 24.0) { 0.2 } else { 0.0 }, ..FLAT });
        assert_eq!(l.n.coast_s, 0.0);
        let mut cols = lap(|_| S { gas: 0.0, ..FLAT });
        cols[2] = vec![0.0; cols[2].len()];
        cols[3][0] = 1.0;
        assert_eq!(measure(1, 1, &cols, &track(), LEN).n.coast_s, 0.0);
    }

    #[test]
    fn throttle_lifts_and_stabs() {
        // On at 60%, back to 30%, then flat: one lift out of T1.
        let l = run(|t| S { gas: if within(t, 24.0, 25.2) { 0.0 } else if within(t, 25.2, 25.6) { 0.6 } else if within(t, 25.6, 25.9) { 0.3 } else { 1.0 }, brake: if within(t, 24.0, 25.2) { 0.2 } else { 0.0 }, ..FLAT });
        assert_eq!(l.n.throttle_lifts, 1.0);
        assert_eq!(l.corners[0].n.throttle_lifts, 1.0);
        // One long planned lift is not a stab; nor are heel-and-toe blips while braking.
        let l = run(|t| S { gas: if within(t, 23.0, 26.0) { 0.0 } else { 1.0 }, ..FLAT });
        assert_eq!(l.n.throttle_lifts, 0.0);
        let l = run(|t| S { gas: if within(t, 23.0, 26.0) { if (t * 4.0) as i32 % 2 == 0 { 0.0 } else { 0.5 } } else { 1.0 }, brake: if within(t, 23.0, 26.0) { 0.4 } else { 0.0 }, ..FLAT });
        assert_eq!(l.n.throttle_lifts, 0.0);
        // Small wobbles are not either.
        let l = run(|t| S { gas: 0.6 + 0.05 * (t * 10.0).sin(), ..FLAT });
        assert_eq!(l.n.throttle_lifts, 0.0);
    }

    #[test]
    fn brake_release_shape() {
        let ramp = |t: f32, a: f32, b: f32| ((t - a) / (b - a)).clamp(0.0, 1.0);
        let braking = move |rel: f32| run(move |t| S { gas: if within(t, 22.0, 26.0) { 0.1 } else { 1.0 }, brake: if t < 22.0 { 0.0 } else { 0.9 * (1.0 - ramp(t, 24.0, 24.0 + rel)) }, ..FLAT });
        let soft = braking(1.0);
        assert_eq!((soft.n.releases, soft.n.sharp_releases), (1.0, 0.0));
        near(soft.n.release_s.unwrap(), 0.75, 0.03); // from 80% to 5%
        let dump = braking(0.08);
        assert_eq!((dump.n.releases, dump.n.sharp_releases), (1.0, 1.0));
        assert_eq!(dump.corners[0].n.sharp_releases, 1.0);
        assert_eq!(dump.fixes[0].kind, "brake");
        // A short gap between two presses is one braking.
        let l = run(|t| S { gas: 0.5, brake: if within(t, 22.0, 24.0) && !within(t, 23.0, 23.1) { 0.8 } else { 0.0 }, ..FLAT });
        assert_eq!(l.n.releases, 1.0);
        // A dab has no release to judge.
        let l = run(|t| S { brake: if within(t, 22.0, 23.0) { 0.2 } else { 0.0 }, ..FLAT });
        assert_eq!(l.n.releases, 0.0);
    }

    #[test]
    fn steering_corrections_mid_corner() {
        let arc = |t: f32| if within(t, 23.0, 27.0) { -0.3 * ((t - 23.0) / 4.0 * std::f32::consts::PI).sin() } else { 0.0 };
        assert_eq!(run(|t| S { steer: arc(t), ..FLAT }).n.steer_corrections, 0.0);
        // Two quick unwinds of a third of the lock, one of them past straight ahead.
        let l = run(|t| S { steer: if within(t, 24.5, 24.8) { -0.15 } else if within(t, 25.4, 25.7) { 0.1 } else { arc(t) }, ..FLAT });
        assert_eq!(l.n.steer_corrections, 2.0);
        assert_eq!(l.corners[0].n.steer_corrections, 2.0);
        // Kerb noise of a few percent is not a correction; nothing outside the corners counts.
        assert_eq!(run(|t| S { steer: arc(t) + 0.01 * (t * 90.0).sin(), ..FLAT }).n.steer_corrections, 0.0);
        assert_eq!(run(|t| S { steer: if within(t, 48.0, 52.0) { 0.2 * (t * 8.0).sin() } else { 0.0 }, ..FLAT }).n.steer_corrections, 0.0);
    }

    #[test]
    fn dips_need_a_fall_and_a_rise() {
        assert_eq!(dips(&[0.0, 0.5, 1.0, 0.5, 0.0], 0.2), vec![]);
        assert_eq!(dips(&[1.0, 1.0, 0.4, 0.4, 1.0], 0.2), vec![Dip { from: 1, low: 2, to: 4 }]);
        assert_eq!(dips(&[], 0.2), vec![]);
        assert_eq!(dips(&[0.0, 0.5, 0.0, 0.5, 0.0, 0.5], 0.2).len(), 2);
    }

    #[test]
    fn places_around_the_start_line_and_speed_trace_corners() {
        let mut t = track();
        t.corners[1] = TrackCorner { n: 2, apex: 0.99, start: 0.97, end: 0.01, dir: "L", min_radius: 50.0 };
        assert_eq!(place(&t.corners, 0.005, LEN), Some(1)); // in T2, past the line
        assert_eq!(place(&t.corners, 0.015, LEN), Some(1)); // 20 m out of it
        assert_eq!(place(&t.corners, 0.95, LEN), Some(1));
        assert_eq!(place(&t.corners, 0.2, LEN), Some(0));
        assert_eq!(place(&t.corners, 0.5, LEN), None);
        assert_eq!(place(&[], 0.5, LEN), None);
        // No extent (a speed trace): 60 m each way.
        t.corners = vec![TrackCorner { n: 1, apex: 0.5, start: 0.5, end: 0.5, dir: "", min_radius: 0.0 }];
        let (a, b) = extent(&t.corners, 0, LEN);
        near(a * LEN, -60.0, 0.1);
        near(b * LEN, 60.0, 0.1);
    }

    #[test]
    fn laps_without_pedals_or_samples() {
        let l = run(|_| S { gas: 0.0, ..FLAT });
        assert!(!l.has_inputs);
        assert!(!measure(1, 0, &[], &track(), LEN).has_inputs);
        assert_eq!(session_of(&[(1, true, l)], 3), SessionFundamentals { left_out: 3, ..Default::default() });
    }

    #[test]
    fn holes_in_the_recording_are_not_coasting() {
        let mut cols = lap(|t| if within(t, 22.0, 22.5) { S { gas: 0.0, ..FLAT } } else { FLAT });
        // Samples 2210..2240 are missing (0.3 s).
        for c in &mut cols {
            c.drain(2210..2240);
        }
        near(measure(1, 100_000, &cols, &track(), LEN).n.coast_s, 0.19, 0.02);
    }

    fn coaster(id: i64, ms: i32, s: f32) -> LapFundamentals {
        let mut l = measure(id, ms, &lap(|t| if within(t, 22.0, 22.0 + s) { S { gas: 0.0, ..FLAT } } else if within(t, 22.0 + s, 24.0) { S { gas: 0.0, brake: 0.2, ..FLAT } } else { FLAT }), &track(), LEN);
        l.lap_ms = ms;
        l
    }

    #[test]
    fn session_averages_beside_the_best_lap() {
        let laps = vec![
            (1, true, coaster(11, 100_000, 0.2)),
            (2, true, coaster(12, 101_000, 0.6)),
            (3, false, coaster(13, 99_000, 0.8)), // invalid: averaged, never the best
            (4, true, coaster(14, 120_000, 2.0)), // too slow
        ];
        let s = session_of(&laps, 6);
        assert_eq!(s.best_lap_id, Some(11));
        assert_eq!(s.left_out, 3);
        assert_eq!(s.laps.iter().map(|l| l.lap_index).collect::<Vec<_>>(), [1, 2, 3]);
        near(s.avg.n.coast_s, 0.533, 0.011);
        near(s.best.n.coast_s, 0.2, 0.011);
        assert_eq!(s.corners[0].coast_laps, 3);
        assert_eq!(s.fixes.len(), 1);
        assert_eq!(s.fixes[0].text, "You coast 0.7 s into T1 on most laps");
        assert_eq!(s.fixes[0].best.as_deref(), Some("0.2 s on your best lap"));
    }

    #[test]
    fn at_most_three_fixes_two_of_a_kind_on_half_the_laps() {
        let mut l = coaster(1, 100_000, 0.5);
        let proto = l.corners[0];
        l.corners = (1..=4).map(|n| CornerNumbers { corner: n, ..proto }).collect();
        l.corners[3].n.steer_corrections = 2.0;
        let f = fixes(&[&l], None);
        assert_eq!(f.iter().map(|f| f.kind).collect::<Vec<_>>(), ["coast", "coast", "steering"]);
        assert_eq!(f[2].text, "You correct the steering twice in T4");
        let clean = LapFundamentals { corners: (1..=4).map(|n| CornerNumbers { corner: n, phase: None, n: Numbers::default() }).collect(), ..l.clone() };
        assert!(fixes(&[&l, &clean, &clean], None).is_empty());
        assert!(fixes(&[&l, &clean], None)[0].text.ends_with("on 1 of 2 laps"));
    }
}
