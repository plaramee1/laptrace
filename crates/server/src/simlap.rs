//! Simulated lap from the car's learned limits (#97).
//!
//! A quasi-steady-state lap-time simulation, as real lap-time simulators do it,
//! but with the car described only by what it has actually done:
//!
//! 1. **Envelope** from every valid lap of the car/track (`learn`): per 10 km/h
//!    speed bin, a high percentile (`ENV_PCT`) of the lateral acceleration
//!    (v² × path curvature), braking deceleration and forward acceleration
//!    (v dv/ds) the laps *sustained* — held for `HOLD_S`, so bumps, kerbs,
//!    sensor spikes and a moment's slide are not counted as grip — smoothed
//!    across bins, braking never falling and acceleration never rising with
//!    speed; plus how far the laps combined braking or throttle with
//!    cornering (the exponent of the friction "ellipse"). The best held per
//!    bin (#100) made every corner as fast as the luckiest sample and the
//!    laps 8 % under the PB.
//! 2. **Line** (`prepare_line`): the track's AI line where the game has one,
//!    otherwise the best lap's own path; resampled every `STEP_M` and smoothed,
//!    exactly as each lap is for the envelope, so curvature means the same thing.
//! 3. **Speed** (`speed_profile`): the corner-speed limit at each point from the
//!    lateral envelope, a backward pass for braking and a forward pass for
//!    acceleration, each limited by a friction ellipse — what is left of the
//!    longitudinal grip once the corner has taken its share. On the best lap's
//!    own path the sim is never slower than that lap at any point: where the
//!    driver beat the envelope, the speed he reached there is allowed
//!    (`floor`), locally, without raising the envelope everywhere. With an AI
//!    line, that line is simulated too and the faster lap is kept.
//!
//! Corners in the grip table are the track's shared list (crate::corners).
//!
//! Not modelled: tyres (temperature, wear), kerbs, balance (under/oversteer),
//! gear-shift time, elevation and banking beyond what the laps already show.

use crate::lockups;
use crate::recorder;
use crate::store;
use crate::Shared;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Serialize;

/// Spacing of every resampled path, metres.
pub const STEP_M: f32 = 2.0;
/// Path smoothing: moving average over ±this many points, applied twice.
const SMOOTH_PTS: usize = 5;
/// Curvature from the circle through points ±this many steps apart.
const CHORD_PTS: usize = 3;
/// Speed bins of the envelope, km/h.
const BIN_KMH: f32 = 10.0;
const BINS: usize = 40;
/// A value counts only as what the lap held for this long, seconds (the
/// least over ±half of it): a bump, a kerb or a moment's slide is not grip.
const HOLD_S: f32 = 0.5;
/// The envelope per bin: this percentile of the held values.
const ENV_PCT: f32 = 0.95;
/// A bin needs this many samples to count; others are filled from neighbours.
const MIN_BIN: usize = 5;
/// Friction-ellipse exponents tried, roundest first, and the share of combined
/// samples allowed outside the chosen one. No flatter than 4: past that the
/// "ellipse" is a square — full braking and full cornering at once, which
/// tyres do not do (it let the sim take 8 % off the PB, #97).
const COMBINE: [f32; 5] = [2.0, 2.5, 3.0, 3.5, 4.0];
const COMBINE_OUT: f32 = 0.03;
/// Points this near a lap's start/finish are not learnt from: the path closes
/// there with a kink (a gap between the last and first sample) and the speed
/// smoothing does not wrap. Metres.
const SKIP_LINE_M: f32 = 30.0;
/// More than this (m/s², about 6 g) is a glitch, not a car.
const MAX_ACC: f32 = 60.0;
/// A bin's best counts only up to this much above the 95th percentile of it
/// and its two neighbours: further out is a glitch in the path (a kink in x/z
/// makes a curvature spike that survives the smoothing), not the car.
const OUTLIER: f32 = 1.3;
const OUTLIER_PCT: f32 = 0.95;
const OUTLIER_MIN: usize = 20;
/// Lateral samples only where the car is really cornering (m/s²) — a high
/// percentile of a bin full of straight-line samples would say nothing.
const MIN_CORNER_ACC: f32 = 3.0;
/// A jump between consecutive samples larger than this (m) is a teleport: the lap is skipped.
const MAX_JUMP_M: f32 = 40.0;

// ---------------------------------------------------------------- geometry

/// Resample a closed path (a lap ends where it starts) into equal steps of
/// about `step` metres along its own length, the closing segment included,
/// carrying `extra` (e.g. speed) along. Points at the origin (no position) are
/// dropped. Returns (x, z, extra, actual step). `None` when the path is too
/// short, jumps, or does not close.
pub fn resample(x: &[f32], z: &[f32], extra: Option<&[f32]>, step: f32) -> Option<(Vec<f32>, Vec<f32>, Vec<f32>, f32)> {
    let mut pts: Vec<(f32, f32, f32)> = (0..x.len().min(z.len()))
        .filter(|&i| !(x[i] == 0.0 && z[i] == 0.0))
        .map(|i| (x[i], z[i], extra.and_then(|e| e.get(i).copied()).unwrap_or(0.0)))
        .collect();
    if pts.len() < 4 {
        return None;
    }
    pts.push(pts[0]);
    let mut cum = vec![0.0f32];
    for w in pts.windows(2) {
        let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
        if d > MAX_JUMP_M {
            return None;
        }
        cum.push(cum.last().unwrap() + d);
    }
    let total = *cum.last().unwrap();
    let n = (total / step).round() as usize;
    if n < 10 {
        return None;
    }
    let h = total / n as f32;
    let (mut ox, mut oz, mut oe) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
    let mut j = 0;
    for k in 0..n {
        let s = k as f32 * h;
        while j + 2 < cum.len() && cum[j + 1] < s {
            j += 1;
        }
        let (a, b) = (pts[j], pts[j + 1]);
        let seg = cum[j + 1] - cum[j];
        let t = if seg > 0.0 { ((s - cum[j]) / seg).clamp(0.0, 1.0) } else { 0.0 };
        ox.push(a.0 + (b.0 - a.0) * t);
        oz.push(a.1 + (b.1 - a.1) * t);
        oe.push(a.2 + (b.2 - a.2) * t);
    }
    Some((ox, oz, oe, h))
}

/// Circular moving average over ±`half` points.
fn smooth_closed(v: &[f32], half: usize) -> Vec<f32> {
    let n = v.len();
    if n == 0 || half == 0 {
        return v.to_vec();
    }
    let w = (2 * half + 1) as f32;
    (0..n)
        .map(|i| (0..=2 * half).map(|k| v[(i + n + k - half) % n]).sum::<f32>() / w)
        .collect()
}

/// Unsigned curvature (1/m) of a closed path, from the circle through the
/// points `CHORD_PTS` either side of each point.
pub fn curvature(x: &[f32], z: &[f32]) -> Vec<f32> {
    let n = x.len();
    let k = CHORD_PTS.min(n / 3).max(1);
    (0..n)
        .map(|i| {
            let (a, b, c) = ((i + n - k) % n, i, (i + k) % n);
            let (ax, az, bx, bz, cx, cz) = (x[a], z[a], x[b], z[b], x[c], z[c]);
            let ab = ((bx - ax).powi(2) + (bz - az).powi(2)).sqrt();
            let bc = ((cx - bx).powi(2) + (cz - bz).powi(2)).sqrt();
            let ca = ((ax - cx).powi(2) + (az - cz).powi(2)).sqrt();
            let cross = ((bx - ax) * (cz - az) - (bz - az) * (cx - ax)).abs();
            let den = ab * bc * ca;
            if den < 1e-6 { 0.0 } else { 2.0 * cross / den }
        })
        .collect()
}

/// A line ready to simulate: resampled, smoothed, with its curvature.
#[derive(Clone, Debug)]
pub struct Line {
    /// Spacing of the points, metres (`STEP_M`, adjusted so the lap closes evenly).
    pub step: f32,
    pub x: Vec<f32>,
    pub z: Vec<f32>,
    pub kappa: Vec<f32>,
}

/// Resample a closed path every `STEP_M`, smooth it and compute its curvature.
pub fn prepare_line(x: &[f32], z: &[f32]) -> Option<Line> {
    let (rx, rz, _, h) = resample(x, z, None, STEP_M)?;
    Some(smoothed(rx, rz, h))
}

fn smoothed(rx: Vec<f32>, rz: Vec<f32>, step: f32) -> Line {
    let sx = smooth_closed(&smooth_closed(&rx, SMOOTH_PTS), SMOOTH_PTS);
    let sz = smooth_closed(&smooth_closed(&rz, SMOOTH_PTS), SMOOTH_PTS);
    let kappa = smooth_closed(&curvature(&sx, &sz), CHORD_PTS);
    Line { step, x: sx, z: sz, kappa }
}

/// One lap in the distance domain: every `STEP_M`, speed (m/s),
/// lateral and longitudinal acceleration (m/s²).
pub struct Profile {
    pub step: f32,
    /// The smoothed path (metres).
    pub x: Vec<f32>,
    pub z: Vec<f32>,
    pub v: Vec<f32>,
    pub ay: Vec<f32>,
    pub ax: Vec<f32>,
}

/// Distance-domain profile of a driven lap (x, z in metres, speed in km/h).
pub fn profile(x: &[f32], z: &[f32], speed_kmh: &[f32]) -> Option<Profile> {
    let (rx, rz, rs, h) = resample(x, z, Some(speed_kmh), STEP_M)?;
    let line = smoothed(rx, rz, h);
    let n = rs.len();
    let raw: Vec<f32> = rs.iter().map(|s| s / 3.6).collect();
    // Speed smoothed lightly, not wrapped (a lap's start and end speeds differ a little).
    let v: Vec<f32> = (0..n)
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(3), (i + 3).min(n - 1));
            raw[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32
        })
        .collect();
    let ax: Vec<f32> = (0..n)
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(1), (i + 1).min(n - 1));
            if hi == lo { 0.0 } else { (v[hi].powi(2) - v[lo].powi(2)) / (2.0 * h * (hi - lo) as f32) }
        })
        .collect();
    let ay: Vec<f32> = (0..n).map(|i| v[i] * v[i] * line.kappa[i]).collect();
    Some(Profile { step: h, x: line.x, z: line.z, v, ay, ax })
}

// ---------------------------------------------------------------- envelope

/// What the car has shown it can do, by speed. Accelerations in m/s².
#[derive(Clone, Debug, Serialize)]
pub struct Envelope {
    pub bin_kmh: f32,
    pub lat: Vec<f32>,
    pub brake: Vec<f32>,
    pub accel: Vec<f32>,
    /// Top speed reached, m/s.
    pub vmax: f32,
    /// Friction-ellipse exponent: (lat/lat_max)^p + (long/long_max)^p ≤ 1.
    pub combine: f32,
}

/// The bin's value (a step per bin, not interpolated, so no speed inside a bin
/// gets less than the best done in it).
fn interp(table: &[f32], bin_kmh: f32, v: f32) -> f32 {
    let i = ((v.max(0.0) * 3.6 / bin_kmh) as usize).min(table.len().saturating_sub(1));
    table.get(i).copied().unwrap_or(0.0)
}

impl Envelope {
    pub fn lat_at(&self, v: f32) -> f32 {
        interp(&self.lat, self.bin_kmh, v)
    }
    pub fn brake_at(&self, v: f32) -> f32 {
        interp(&self.brake, self.bin_kmh, v)
    }
    pub fn accel_at(&self, v: f32) -> f32 {
        if v >= self.vmax { 0.0 } else { interp(&self.accel, self.bin_kmh, v) }
    }
    /// The same limits at every speed (tests).
    #[cfg(test)]
    pub fn constant(lat: f32, brake: f32, accel: f32, vmax: f32) -> Self {
        Envelope { bin_kmh: BIN_KMH, lat: vec![lat; BINS], brake: vec![brake; BINS], accel: vec![accel; BINS], vmax, combine: 2.0 }
    }
}

/// What a lap held at each point: the least of `v` over the `HOLD_S` around
/// it (at the speed `speed` there, points `step` m apart).
fn held(v: &[f32], speed: &[f32], step: f32) -> Vec<f32> {
    let n = v.len();
    (0..n)
        .map(|i| {
            let half = ((HOLD_S / 2.0 * speed[i] / step).ceil() as usize).max(1);
            v[i.saturating_sub(half)..=(i + half).min(n - 1)].iter().copied().fold(f32::INFINITY, f32::min)
        })
        .collect()
}

/// Bins with too few samples take the nearest filled bins' values (linear
/// between two, flat beyond the ends).
fn fill(vals: &[Option<f32>]) -> Option<Vec<f32>> {
    let known: Vec<usize> = (0..vals.len()).filter(|&i| vals[i].is_some()).collect();
    let (&first, &last) = (known.first()?, known.last()?);
    Some(
        (0..vals.len())
            .map(|i| {
                if let Some(v) = vals[i] {
                    return v;
                }
                if i < first {
                    return vals[first].unwrap();
                }
                if i > last {
                    return vals[last].unwrap();
                }
                let lo = *known.iter().rev().find(|&&k| k < i).unwrap();
                let hi = *known.iter().find(|&&k| k > i).unwrap();
                let k = (i - lo) as f32 / (hi - lo) as f32;
                vals[lo].unwrap() * (1.0 - k) + vals[hi].unwrap() * k
            })
            .collect(),
    )
}

/// Light smoothing across bins (1-2-1), the ends held.
fn smooth_bins(v: &[f32]) -> Vec<f32> {
    let n = v.len();
    (0..n).map(|i| (v[i.saturating_sub(1)] + 2.0 * v[i] + v[(i + 1).min(n - 1)]) / 4.0).collect()
}

/// The weighted least-squares fit to `v` that never rises with the index
/// (pool adjacent violators): neither raised to the highest bin nor pulled
/// down to the lowest.
fn non_increasing(v: &[f32], w: &[f32]) -> Vec<f32> {
    // (mean, weight, bins)
    let mut blocks: Vec<(f32, f32, usize)> = Vec::new();
    for (&x, &wx) in v.iter().zip(w) {
        blocks.push((x, wx.max(1e-3), 1));
        while blocks.len() > 1 && blocks[blocks.len() - 2].0 < blocks[blocks.len() - 1].0 {
            let (b, a) = (blocks.pop().unwrap(), blocks.pop().unwrap());
            let wt = a.1 + b.1;
            blocks.push(((a.0 * a.1 + b.0 * b.1) / wt, wt, a.2 + b.2));
        }
    }
    blocks.into_iter().flat_map(|(m, _, k)| std::iter::repeat_n(m, k)).collect()
}

fn non_decreasing(v: &[f32], w: &[f32]) -> Vec<f32> {
    let rv: Vec<f32> = v.iter().rev().copied().collect();
    let rw: Vec<f32> = w.iter().rev().copied().collect();
    let mut out = non_increasing(&rv, &rw);
    out.reverse();
    out
}

/// Which way a limit may move with speed.
#[derive(Clone, Copy)]
enum Trend {
    Free,
    /// Braking: drag and downforce only add to it.
    Rising,
    /// Acceleration: power over speed, less drag.
    Falling,
}

/// The car's envelope from its laps' profiles.
pub fn learn(laps: &[Profile]) -> Option<Envelope> {
    let mut lat: Vec<Vec<f32>> = vec![Vec::new(); BINS];
    let mut brk: Vec<Vec<f32>> = vec![Vec::new(); BINS];
    let mut acc: Vec<Vec<f32>> = vec![Vec::new(); BINS];
    let mut vmax = 0.0f32;
    let mut count = 0;
    let bin = |v: f32| ((v * 3.6 / BIN_KMH) as usize).min(BINS - 1);
    // Per lap: lateral, braking and forward acceleration held for HOLD_S.
    let held_laps: Vec<(Vec<f32>, Vec<f32>, Vec<f32>)> = laps
        .iter()
        .map(|p| {
            let dec: Vec<f32> = p.ax.iter().map(|a| (-a).max(0.0)).collect();
            let fwd: Vec<f32> = p.ax.iter().map(|a| a.max(0.0)).collect();
            (held(&p.ay, &p.v, p.step), held(&dec, &p.v, p.step), held(&fwd, &p.v, p.step))
        })
        .collect();
    let skip = |p: &Profile, i: usize| {
        let edge = (SKIP_LINE_M / p.step) as usize;
        i < edge || i + edge >= p.v.len()
    };
    for (p, (ay, dec, fwd)) in laps.iter().zip(&held_laps) {
        for i in 0..p.v.len() {
            let v = p.v[i];
            if v < 5.0 || skip(p, i) || ay[i] > MAX_ACC || dec[i] > MAX_ACC || fwd[i] > MAX_ACC {
                continue;
            }
            count += 1;
            vmax = vmax.max(v);
            let b = bin(v);
            if ay[i] > MIN_CORNER_ACC {
                lat[b].push(ay[i]);
            }
            if dec[i] > 1.0 {
                brk[b].push(dec[i]);
            } else if fwd[i] > 0.2 {
                acc[b].push(fwd[i]);
            }
        }
    }
    if count < 100 {
        return None;
    }
    let pick = |bins: &Vec<Vec<f32>>, trend: Trend| -> Option<Vec<f32>> {
        // The cap per bin from the pooled 95th percentile.
        let caps: Vec<Option<f32>> = (0..BINS)
            .map(|b| {
                let mut pool: Vec<f32> = bins[b.saturating_sub(1)..=(b + 1).min(BINS - 1)].iter().flatten().copied().collect();
                (pool.len() >= OUTLIER_MIN).then(|| {
                    pool.sort_by(|a, b| a.total_cmp(b));
                    pool[((pool.len() - 1) as f32 * OUTLIER_PCT).round() as usize] * OUTLIER
                })
            })
            .collect();
        let caps = fill(&caps)?;
        let mut weight = Vec::with_capacity(BINS);
        let top: Vec<Option<f32>> = bins
            .iter()
            .zip(&caps)
            .map(|(b, &cap)| {
                let mut ok: Vec<f32> = b.iter().copied().filter(|&x| x <= cap).collect();
                weight.push(ok.len() as f32);
                (ok.len() >= MIN_BIN).then(|| {
                    ok.sort_by(|a, b| a.total_cmp(b));
                    ok[((ok.len() - 1) as f32 * ENV_PCT).round() as usize]
                })
            })
            .collect();
        let v = fill(&top)?;
        let v = match trend {
            Trend::Free => v,
            Trend::Rising => non_decreasing(&v, &weight),
            Trend::Falling => non_increasing(&v, &weight),
        };
        Some(smooth_bins(&v))
    };
    let lat = pick(&lat, Trend::Free)?;
    let brake = pick(&brk, Trend::Rising)?;
    let mut accel = pick(&acc, Trend::Falling)?;
    // Bins above the top speed seen: no more push.
    for (b, a) in accel.iter_mut().enumerate() {
        if b as f32 * BIN_KMH / 3.6 > vmax {
            *a = 0.0;
        }
    }
    let mut env = Envelope { bin_kmh: BIN_KMH, lat, brake, accel, vmax, combine: 2.0 };
    // The roundest friction ellipse the laps' combined braking/throttle and cornering fit in.
    let mut used: Vec<(f32, f32)> = Vec::new();
    for (p, (ay, dec, fwd)) in laps.iter().zip(&held_laps) {
        for i in 0..p.v.len() {
            let v = p.v[i];
            if v < 5.0 || skip(p, i) {
                continue;
            }
            let rl = (ay[i] / env.lat_at(v).max(0.1)).min(1.0);
            let rx = if dec[i] > 0.0 { dec[i] / env.brake_at(v).max(0.1) } else { fwd[i] / env.accel_at(v).max(0.1) }.min(1.0);
            if rl > 0.2 && rx > 0.2 {
                used.push((rl, rx));
            }
        }
    }
    env.combine = *COMBINE
        .iter()
        .find(|&&q| used.iter().filter(|(a, b)| a.powf(q) + b.powf(q) > 1.01).count() as f32 <= COMBINE_OUT * used.len() as f32)
        .unwrap_or(COMBINE.last().unwrap());
    Some(env)
}

// ---------------------------------------------------------------- simulation

/// The highest speed (m/s) at which the lateral envelope holds the car on a
/// curvature `kappa`.
pub fn corner_limit(env: &Envelope, kappa: f32) -> f32 {
    if kappa < 1e-6 {
        return env.vmax;
    }
    let ok = |v: f32| v * v * kappa <= env.lat_at(v);
    if ok(env.vmax) {
        return env.vmax;
    }
    let mut v = env.vmax;
    while v > 1.0 && !ok(v) {
        v -= 0.25;
    }
    if v <= 1.0 {
        return 1.0;
    }
    // Refine between v and v + 0.25.
    let (mut lo, mut hi) = (v, (v + 0.25).min(env.vmax));
    for _ in 0..12 {
        let m = (lo + hi) / 2.0;
        if ok(m) { lo = m } else { hi = m }
    }
    lo
}

/// Longitudinal grip left once cornering at `v` on `kappa` takes its share (friction ellipse).
fn ellipse(env: &Envelope, v: f32, kappa: f32) -> f32 {
    let lat = env.lat_at(v).max(0.1);
    let p = env.combine;
    let used = (v * v * kappa / lat).min(1.0);
    (1.0 - used.powf(p)).max(0.0).powf(1.0 / p)
}

/// Speed (m/s) at every point of a path of curvature `kappa` spaced `step` m.
/// `closed`: a lap (the speed where the path ends is the speed it starts with).
/// Open: starts at `v0` and ends free. `floor`: a speed per point the car has
/// actually done there (the best lap on its own path), always allowed.
pub fn speed_profile(kappa: &[f32], step: f32, env: &Envelope, closed: bool, v0: f32, floor: Option<&[f32]>) -> Vec<f32> {
    let n = kappa.len();
    if n == 0 {
        return Vec::new();
    }
    let floor = floor.filter(|f| f.len() == n);
    let low = |i: usize| floor.map_or(0.0, |f| f[i]);
    let vlim: Vec<f32> = kappa.iter().enumerate().map(|(i, &k)| corner_limit(env, k).max(low(i))).collect();
    // A closed lap is solved from its slowest point, where the speed is surely the corner limit.
    let start = if closed { (0..n).min_by(|&a, &b| vlim[a].total_cmp(&vlim[b])).unwrap_or(0) } else { 0 };
    let at = |i: usize| (start + i) % n;
    let m = if closed { n + 1 } else { n };
    let k = |i: usize| kappa[at(i)];
    let lim = |i: usize| vlim[at(i)];
    let fl = |i: usize| low(at(i));
    // Backward: how fast the car may arrive so it can still brake for what follows.
    let mut back = vec![0.0f32; m];
    back[m - 1] = lim(m - 1);
    for i in (0..m - 1).rev() {
        let v = back[i + 1];
        let dec = env.brake_at(v) * ellipse(env, v, k(i + 1));
        back[i] = lim(i).min((v * v + 2.0 * step * dec).sqrt()).max(fl(i));
    }
    // Forward: how fast it can get there accelerating out of what came before.
    let mut fwd = vec![0.0f32; m];
    fwd[0] = if closed { lim(0) } else { v0.min(back[0]) };
    for i in 0..m - 1 {
        let v = fwd[i];
        let a = env.accel_at(v) * ellipse(env, v, k(i));
        fwd[i + 1] = back[i + 1].min((v * v + 2.0 * step * a).sqrt()).max(fl(i + 1));
    }
    let mut out = vec![0.0f32; n];
    for (i, v) in fwd.into_iter().take(n).enumerate() {
        out[at(i)] = v;
    }
    out
}

/// A simulated lap on a closed line.
pub struct SimLap {
    pub line: Line,
    /// m/s at each point.
    pub v: Vec<f32>,
    /// Seconds from the start line at each point.
    pub t: Vec<f32>,
    pub lap_s: f32,
    pub gas: Vec<f32>,
    pub brake: Vec<f32>,
}

/// `floor`: speeds a lap actually reached at each point of `line` (see `speed_profile`).
pub fn simulate(line: Line, env: &Envelope, floor: Option<&[f32]>) -> SimLap {
    let n = line.kappa.len();
    let h = line.step;
    let v = speed_profile(&line.kappa, h, env, true, 0.0, floor);
    let mut t = vec![0.0f32; n];
    let (mut gas, mut brake) = (vec![0.0f32; n], vec![0.0f32; n]);
    for i in 0..n {
        let j = (i + 1) % n;
        let dt = 2.0 * h / (v[i] + v[j]).max(0.1);
        if j != 0 {
            t[j] = t[i] + dt;
        }
        let a = (v[j] * v[j] - v[i] * v[i]) / (2.0 * h);
        if a < -0.5 {
            brake[i] = (-a / env.brake_at(v[i]).max(0.1)).clamp(0.0, 1.0);
        } else if v[i] >= 0.99 * env.vmax {
            gas[i] = 1.0; // flat out at the top speed seen
        } else {
            // Holding speed at the corner limit takes some throttle; accelerating, as much as the grip allows.
            gas[i] = (a.max(0.0) / env.accel_at(v[i]).max(0.1)).clamp(0.3, 1.0);
        }
    }
    let last = n - 1;
    let lap_s = t[last] + 2.0 * h / (v[last] + v[0]).max(0.1);
    SimLap { line, v, t, lap_s, gas, brake }
}

impl SimLap {
    /// Sample columns in recorder::FIELDS order, positions spread over the lap.
    pub fn columns(&self) -> Vec<Vec<f32>> {
        let n = self.v.len();
        let mut cols = vec![Vec::with_capacity(n + 1); recorder::FIELDS.len()];
        for i in 0..=n {
            let j = i % n;
            let row = [
                if i == n { self.lap_s * 1000.0 } else { self.t[j] * 1000.0 },
                i as f32 / n as f32,
                self.v[j] * 3.6,
                self.gas[j],
                self.brake[j],
                0.0,
                0.0,
                0.0,
                self.line.x[j],
                0.0,
                self.line.z[j],
                0.0,
            ];
            for (c, v) in cols.iter_mut().zip(row) {
                c.push(v);
            }
        }
        cols
    }
}

// ---------------------------------------------------------------- grip use

#[derive(Serialize, Debug, Clone)]
pub struct CornerGrip {
    /// Turn number from the track's shared list (crate::corners).
    pub n: usize,
    pub pos: f32,
    /// The sim's slowest speed through the corner.
    pub sim_kmh: f32,
    /// The lap's slowest speed through the same corner.
    pub lap_kmh: f32,
    /// Fraction of the lateral envelope the lap reached around the apex.
    pub grip_use: f32,
}

/// Window either side of an apex in which the lap's peak cornering counts, metres.
const APEX_WINDOW_M: f32 = 25.0;
/// How far from a listed apex the sim's slowest point is looked for, metres
/// (the list's lap fractions and the sim line's differ a little).
const FIND_M: f32 = 40.0;
/// Grip use is held over ±this many points (±8 m) around the lap's peak.
const HOLD_PTS: isize = 4;

/// For each corner (`apexes`: lap fractions in lap order, the shared list;
/// empty = the sim's own speed minima), the sim's and the lap's slowest speed
/// there and how much of the car's lateral grip the lap used.
pub fn grip_use(sim: &SimLap, env: &Envelope, lap: &Profile, apexes: &[f32]) -> Vec<CornerGrip> {
    let n = sim.v.len();
    let m = lap.v.len();
    if m == 0 || n == 0 {
        return Vec::new();
    }
    let kmh: Vec<f32> = sim.v.iter().map(|v| v * 3.6).collect();
    let own;
    let apexes = if apexes.is_empty() {
        let pos: Vec<f32> = (0..n).map(|i| i as f32 / n as f32).collect();
        own = lockups::apexes(&kmh, &pos);
        &own
    } else {
        apexes
    };
    let wrap = |i: isize, len: usize| i.rem_euclid(len as isize) as usize;
    let find = (FIND_M / sim.line.step) as isize;
    let win = (APEX_WINDOW_M / lap.step) as isize;
    apexes
        .iter()
        .enumerate()
        .map(|(k, &p)| {
            // The sim's slowest point near the listed apex.
            let c = (p * n as f32).round() as isize;
            let si = (-find..=find).map(|d| wrap(c + d, n)).min_by(|&a, &b| sim.v[a].total_cmp(&sim.v[b])).unwrap_or(0);
            // The lap's point nearest it on the map (searched near the same share of the lap).
            let (sx, sz) = (sim.line.x[si], sim.line.z[si]);
            let lc = (si as f32 / n as f32 * m as f32).round() as isize;
            let reach = (m / 8) as isize;
            let li = (-reach..=reach)
                .map(|d| wrap(lc + d, m))
                .min_by(|&a, &b| ((lap.x[a] - sx).powi(2) + (lap.z[a] - sz).powi(2)).total_cmp(&((lap.x[b] - sx).powi(2) + (lap.z[b] - sz).powi(2))))
                .unwrap_or(0) as isize;
            let at_i = |d: isize| wrap(li + d, m);
            let lap_min = (-win..=win).map(|d| lap.v[at_i(d)]).fold(f32::INFINITY, f32::min);
            let ratio = |i: usize| lap.ay[i] / env.lat_at(lap.v[i]).max(0.1);
            // Sustained, not a spike: the best ±`HOLD_PTS` mean within the window.
            let best = (-win..=win)
                .map(|d| (-HOLD_PTS..=HOLD_PTS).map(|h| ratio(at_i(d + h))).sum::<f32>() / (2 * HOLD_PTS + 1) as f32)
                .fold(0.0f32, f32::max);
            CornerGrip { n: k + 1, pos: p, sim_kmh: kmh[si], lap_kmh: lap_min * 3.6, grip_use: best }
        })
        .collect()
}

// ---------------------------------------------------------------- HTTP

#[derive(Serialize)]
pub struct Summary {
    pub lap_ms: i32,
    /// "ai" (the game's AI line) or "lap" (the best lap's own path).
    pub line: &'static str,
    pub laps_used: usize,
    pub pb_ms: Option<i32>,
    pub this_lap_ms: i32,
    pub corners: Vec<CornerGrip>,
    pub envelope: Envelope,
}

fn xyz(cols: &[Vec<f32>]) -> (&[f32], &[f32], &[f32]) {
    let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).unwrap_or(0);
    (&cols[col("x")], &cols[col("z")], &cols[col("speed_kmh")])
}

/// Simulate the lap for lap `id`'s car/track, and how lap `id` used the grip.
fn run(app: &crate::App, id: i64) -> Result<(Summary, SimLap), StatusCode> {
    let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    compute(&conn, &app.ac_root, id)
}

pub(crate) fn compute(conn: &rusqlite::Connection, ac_root: &std::path::Path, id: i64) -> Result<(Summary, SimLap), StatusCode> {
    let (ctx, this_ms, this_blob) = store::lap_with_context(conn, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)?;
    let laps = store::valid_laps(conn, &ctx).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut profiles = Vec::new();
    let mut best: Option<(i32, Vec<Vec<f32>>)> = None;
    for (_, ms, _, blob) in &laps {
        let cols = recorder::decode_columns(blob);
        let (x, z, s) = xyz(&cols);
        if let Some(p) = profile(x, z, s) {
            profiles.push(p);
        }
        if best.as_ref().is_none_or(|(b, _)| ms < b) {
            best = Some((*ms, cols));
        }
    }
    let env = learn(&profiles).ok_or(StatusCode::NOT_FOUND)?;
    let ai = (ctx.game == "ac")
        .then(|| crate::edges::find(ac_root, &ctx.track, &ctx.layout))
        .flatten()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| crate::edges::parse(&b))
        .and_then(|e| {
            let (x, z): (Vec<f32>, Vec<f32>) = e.center.iter().map(|p| (p[0], p[1])).unzip();
            prepare_line(&x, &z)
        });
    // The best lap's own path, never slower than that lap anywhere on it, and
    // the AI line where there is one: the faster sim is kept.
    let own = best.as_ref().and_then(|(_, cols)| {
        let (x, z, s) = xyz(cols);
        Some((prepare_line(x, z)?, profile(x, z, s)?.v))
    });
    let sims: Vec<(SimLap, &'static str)> = ai
        .map(|l| (simulate(l, &env, None), "ai"))
        .into_iter()
        .chain(own.map(|(l, floor)| (simulate(l, &env, Some(&floor)), "lap")))
        .collect();
    let (sim, kind) = sims.into_iter().min_by(|a, b| a.0.lap_s.total_cmp(&b.0.lap_s)).ok_or(StatusCode::NOT_FOUND)?;
    let this_cols = recorder::decode_columns(&this_blob);
    let (x, z, s) = xyz(&this_cols);
    let apexes = crate::corners::for_track(conn, &ctx.game, &ctx.track, &ctx.layout).apexes();
    let corners = profile(x, z, s).map(|p| grip_use(&sim, &env, &p, &apexes)).unwrap_or_default();
    let summary = Summary {
        lap_ms: (sim.lap_s * 1000.0).round() as i32,
        line: kind,
        laps_used: profiles.len(),
        pb_ms: best.map(|(ms, _)| ms),
        this_lap_ms: this_ms,
        corners,
        envelope: env,
    };
    Ok((summary, sim))
}

/// GET /api/laps/{id}/sim: the simulated lap time, the car's envelope and lap `id`'s grip use per corner.
pub async fn summary_json(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<Summary>, StatusCode> {
    tokio::task::spawn_blocking(move || run(&app, id).map(|(s, _)| Json(s)))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// GET /api/laps/{id}/sim/samples: the simulated lap as sample columns (like the ideal lap's).
pub async fn samples_json(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<serde_json::Value>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let (_, sim) = run(&app, id)?;
        let map: serde_json::Map<String, serde_json::Value> =
            recorder::FIELDS.iter().zip(sim.columns()).map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect();
        Ok(Json(serde_json::Value::Object(map)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn circle(r: f32, n: usize) -> (Vec<f32>, Vec<f32>) {
        (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                (r * a.cos(), r * a.sin())
            })
            .unzip()
    }

    #[test]
    fn curvature_of_a_circle() {
        let (x, z) = circle(80.0, 4000);
        let line = prepare_line(&x, &z).unwrap();
        for &k in &line.kappa {
            assert!((k - 1.0 / 80.0).abs() < 0.0005, "kappa {k}");
        }
    }

    #[test]
    fn circle_runs_at_root_a_r() {
        let (x, z) = circle(100.0, 4000);
        let env = Envelope::constant(15.0, 12.0, 6.0, 90.0);
        let sim = simulate(prepare_line(&x, &z).unwrap(), &env, None);
        let expect = (15.0f32 * 100.0).sqrt();
        for &v in &sim.v {
            assert!((v - expect).abs() < 0.4, "v {v} vs {expect}");
        }
        let circumference = std::f32::consts::TAU * 100.0;
        assert!((sim.lap_s - circumference / expect).abs() < 0.3, "lap {} s", sim.lap_s);
    }

    #[test]
    fn straight_follows_the_acceleration_curve() {
        let env = Envelope::constant(15.0, 12.0, 5.0, 60.0);
        let v = speed_profile(&vec![0.0; 500], 2.0, &env, false, 0.0, None);
        // v² = 2·a·d until the top speed.
        for (i, &vi) in v.iter().enumerate() {
            let d = i as f32 * 2.0;
            let expect = (2.0 * 5.0 * d).sqrt().min(60.0);
            assert!((vi - expect).abs() < 0.05, "at {d} m: {vi} vs {expect}");
        }
        assert!((v[499] - 60.0).abs() < 1e-3);
    }

    #[test]
    fn brakes_before_a_corner_with_the_ellipse() {
        // 600 m straight then a tight corner: speed must fall to the corner limit at the braking rate.
        let mut kappa = vec![0.0f32; 300];
        kappa.extend(vec![1.0 / 30.0; 50]);
        let env = Envelope::constant(15.0, 10.0, 5.0, 70.0);
        let v = speed_profile(&kappa, 2.0, &env, false, 60.0, None);
        let vc = (15.0f32 * 30.0).sqrt();
        assert!((v[310] - vc).abs() < 0.1);
        // 40 m before the corner, at most √(vc² + 2·10·40) — braking full on the straight.
        let max = (vc * vc + 2.0 * 10.0 * 40.0).sqrt();
        assert!(v[280] <= max + 0.1 && v[280] > max - 1.0, "{} vs {max}", v[280]);
    }

    #[test]
    fn ellipse_takes_grip_while_cornering() {
        let env = Envelope::constant(10.0, 10.0, 10.0, 80.0);
        assert!((ellipse(&env, 10.0, 0.0) - 1.0).abs() < 1e-6);
        assert!(ellipse(&env, 10.0, 0.1) < 1e-3, "at the corner limit nothing is left");
        assert!((ellipse(&env, 10.0, 0.05) - (0.75f32).sqrt()).abs() < 1e-3);
    }

    #[test]
    fn corner_limit_uses_speed_dependent_grip() {
        // Grip rising with speed (aero): the limit is where v²κ meets it.
        let mut env = Envelope::constant(10.0, 10.0, 5.0, 80.0);
        env.lat = (0..BINS).map(|b| 10.0 + b as f32).collect();
        let v = corner_limit(&env, 1.0 / 100.0);
        assert!(v * v / 100.0 <= env.lat_at(v) + 1e-3 && v * v / 100.0 > env.lat_at(v) - 1.5, "v {v}");
    }

    #[test]
    fn ellipse_exponent_widens_the_combined_grip() {
        let mut env = Envelope::constant(10.0, 10.0, 10.0, 80.0);
        let round = ellipse(&env, 10.0, 0.08);
        env.combine = 4.0;
        assert!(ellipse(&env, 10.0, 0.08) > round + 0.1);
    }

    #[test]
    fn envelope_is_the_best_held_not_a_spike() {
        // Steady at 20 m/s and 8 m/s² lateral, with one single-point spike to 30.
        let n = 400;
        let mut ay = vec![8.0f32; n];
        ay[200] = 30.0;
        let corner = Profile { step: 2.0, x: vec![0.0; n], z: vec![0.0; n], v: vec![20.0; n], ay, ax: vec![0.0; n] };
        // A straight: braking at 9 m/s² with one point at 20, then accelerating at 4.
        let v: Vec<f32> = (0..n).map(|i| 10.0 + (i % 9) as f32 * 0.5).collect();
        let mut ax: Vec<f32> = (0..n).map(|i| if i < n / 2 { -9.0 } else { 4.0 }).collect();
        ax[100] = -20.0;
        let straight = Profile { step: 2.0, x: vec![0.0; n], z: vec![0.0; n], ay: vec![0.0; n], v, ax };
        let env = learn(&[corner, straight]).unwrap();
        assert!((env.lat_at(20.0) - 8.0).abs() < 1e-3, "lat {}", env.lat_at(20.0));
        assert!((env.brake_at(12.0) - 9.0).abs() < 1e-3, "brake {}", env.brake_at(12.0));
        assert!((env.accel_at(12.0) - 4.0).abs() < 1e-3, "accel {}", env.accel_at(12.0));
    }

    /// A closed, wiggly track: a circle of radius 300 m bent by two harmonics.
    fn track(n: usize) -> (Vec<f32>, Vec<f32>) {
        (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                let r = 300.0 + 90.0 * (3.0 * a).sin() + 35.0 * (7.0 * a + 1.0).cos();
                (r * a.cos(), r * a.sin())
            })
            .unzip()
    }

    /// The regression for #97's follow-up: a sim of a lap's own path with the
    /// envelope learnt from that lap is never slower than the lap, anywhere —
    /// by the lap's own speeds as the floor (#97 calibration), not by inflating
    /// the envelope.
    #[test]
    fn sim_of_a_laps_own_path_is_never_slower_than_the_lap() {
        let (tx, tz) = track(9000);
        // The lap's samples every 2 m along the track, as the recorder's would be.
        let (x, z, _, _) = resample(&tx, &tz, None, STEP_M).unwrap();
        let line = prepare_line(&x, &z).unwrap();
        // The "driver": a lap within a grip that rises with speed, imperfect by up to ±3 %.
        let mut drive = Envelope::constant(11.0, 9.0, 4.5, 68.0);
        drive.lat = (0..BINS).map(|b| 10.0 + 0.25 * b as f32).collect();
        let v = speed_profile(&line.kappa, line.step, &drive, true, 0.0, None);
        let nl = v.len();
        let speed: Vec<f32> = (0..nl).map(|i| v[i] * 3.6 * (1.0 - 0.03 * (i as f32 / nl as f32 * 23.0).sin().abs())).collect();
        let lap = profile(&x, &z, &speed).unwrap();
        let env = learn(std::slice::from_ref(&lap)).unwrap();
        let sim = simulate(prepare_line(&x, &z).unwrap(), &env, Some(&lap.v));
        assert_eq!(sim.v.len(), lap.v.len());
        let worst = (0..lap.v.len()).map(|i| (lap.v[i] - sim.v[i]) / lap.v[i]).fold(f32::NEG_INFINITY, f32::max);
        assert!(worst <= 1e-5, "sim slower than the lap by {:.2} % somewhere", worst * 100.0);
        let lap_s: f32 = (0..nl).map(|i| 2.0 * lap.step / (lap.v[i] + lap.v[(i + 1) % nl])).sum();
        assert!(sim.lap_s <= lap_s, "sim {} s vs lap {lap_s} s", sim.lap_s);
        // And the grip table agrees at every corner.
        for c in grip_use(&sim, &env, &lap, &[]) {
            assert!(c.sim_kmh >= c.lap_kmh - 1.0, "{c:?}");
        }
    }

    /// Laps driven at a known limit, with bumps and kerbs (short spikes of
    /// up to +40 % lateral, a moment's +25 % slide): the learnt envelope stays
    /// near the true limit, and the sim lap near the limit lap — not 8 % under.
    #[test]
    fn spikes_do_not_make_the_envelope() {
        let (tx, tz) = track(9000);
        let (x, z, _, _) = resample(&tx, &tz, None, STEP_M).unwrap();
        let line = prepare_line(&x, &z).unwrap();
        let mut truth = Envelope::constant(11.0, 9.0, 4.5, 68.0);
        truth.lat = (0..BINS).map(|b| 10.0 + 0.25 * b as f32).collect();
        let limit = simulate(line.clone(), &truth, None);
        let nl = limit.v.len();
        let laps: Vec<Profile> = (0..6)
            .map(|k| {
                // 97-100 % of the limit, varying round the lap and from lap to lap.
                let speed: Vec<f32> = (0..nl).map(|i| limit.v[i] * 3.6 * (0.985 + 0.015 * ((i as f32 / nl as f32 * 17.0) + k as f32).sin())).collect();
                let mut p = profile(&x, &z, &speed).unwrap();
                for i in (40 + 7 * k..nl - 40).step_by(61) {
                    p.ay[i] *= 1.4; // a kerb: one point
                    p.ay[i + 1] *= 1.4;
                    p.ax[i] -= 6.0; // a bump in the speed trace
                }
                for i in (100 + 13 * k..nl - 40).step_by(400) {
                    for j in 0..4 {
                        p.ay[i + j] *= 1.25; // a slide, 8 m (≈ 0.2 s)
                    }
                }
                p
            })
            .collect();
        let env = learn(&laps).unwrap();
        for v in [20.0f32, 30.0, 40.0] {
            assert!(env.lat_at(v) <= truth.lat_at(v) * 1.05, "lat at {v}: {} vs {}", env.lat_at(v), truth.lat_at(v));
        }
        let sim = simulate(line, &env, None);
        assert!(sim.lap_s >= limit.lap_s * 0.97, "sim {} s vs the limit lap {} s", sim.lap_s, limit.lap_s);
    }

    #[test]
    fn monotone_fits_pool_not_clip() {
        let v = non_increasing(&[5.0, 4.0, 4.6, 3.0], &[1.0, 1.0, 1.0, 1.0]);
        for (a, b) in v.iter().zip([5.0, 4.3, 4.3, 3.0]) {
            assert!((a - b).abs() < 1e-5, "{v:?}");
        }
        let v = non_decreasing(&[9.0, 8.0, 10.0], &[1.0, 3.0, 1.0]);
        assert_eq!(v, vec![8.25, 8.25, 10.0]);
    }

    #[test]
    fn grip_use_reads_the_apex() {
        // Oval: two straights joined by two half-circles; the lap corners at 80% of the envelope.
        let (r, l) = (60.0f32, 300.0f32);
        let mut x = Vec::new();
        let mut z = Vec::new();
        for i in 0..300 { x.push(i as f32); z.push(0.0); }
        for i in 0..200 { let a = i as f32 / 200.0 * std::f32::consts::PI; x.push(l + r * a.sin()); z.push(r - r * a.cos()); }
        for i in 0..300 { x.push(l - i as f32); z.push(2.0 * r); }
        for i in 0..200 { let a = i as f32 / 200.0 * std::f32::consts::PI; x.push(-r * a.sin()); z.push(r + r * a.cos()); }
        let env = Envelope::constant(15.0, 12.0, 6.0, 70.0);
        let sim = simulate(prepare_line(&x, &z).unwrap(), &env, None);
        let vc = (0.8f32 * 15.0 * r).sqrt() * 3.6;
        let lap = profile(&x, &z, &vec![vc; x.len()]).unwrap();
        let g = grip_use(&sim, &env, &lap, &[]);
        assert_eq!(g.len(), 2, "{g:?}");
        for c in &g {
            assert!((c.grip_use - 0.8).abs() < 0.05, "{c:?}");
            assert!((c.lap_kmh - vc).abs() < 1.0, "{c:?}");
            assert!(c.sim_kmh > c.lap_kmh, "{c:?}");
        }
        // Numbered by a shared list with a kink before the first bend: the bends are 2 and 3.
        let total = 2.0 * l + 2.0 * std::f32::consts::PI * r;
        let mid = (l + std::f32::consts::PI * r / 2.0) / total;
        let g = grip_use(&sim, &env, &lap, &[0.05, mid, mid + 0.5]);
        assert_eq!(g.iter().map(|c| c.n).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert!((g[1].lap_kmh - vc).abs() < 1.0 && (g[2].lap_kmh - vc).abs() < 1.0, "{g:?}");
    }

    /// Real data, as the endpoint computes it: `LAPTRACE_SIM_DB=/tmp/x.db LAPTRACE_SIM_LAP=57,18
    /// LAPTRACE_AC_ROOT=... cargo test -p laptrace-server real_lap -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_lap() {
        let db = std::env::var("LAPTRACE_SIM_DB").unwrap();
        let root = std::path::PathBuf::from(std::env::var("LAPTRACE_AC_ROOT").unwrap_or_default());
        let ids: Vec<i64> = std::env::var("LAPTRACE_SIM_LAP").unwrap().split(',').map(|s| s.parse().unwrap()).collect();
        let conn = store::open(std::path::Path::new(&db)).unwrap();
        for id in ids {
            let (ctx, _, _) = store::lap_with_context(&conn, id).unwrap().unwrap();
            let (sum, sim) = compute(&conn, &root, id).unwrap();
            let laps: Vec<crate::ideal::LapInput> = store::valid_laps(&conn, &ctx)
                .unwrap()
                .into_iter()
                .filter_map(|(id, ms, sectors, blob)| {
                    let cols = recorder::decode_columns(&blob);
                    Some(crate::ideal::LapInput { id, lap_ms: ms, sector_ms: sectors, reference: crate::reference::RefLap::new(id, ms, &cols[1], &cols[0])? })
                })
                .collect();
            let ideal = crate::ideal::compute(&laps, crate::ideal::mini_sector_count(ctx.track_length_m), None).ideal_ms;
            let pb = sum.pb_ms.unwrap();
            println!(
                "{} {} lap {id}: sim {:.3} s on {} ({} laps), PB {:.3} ({:+.1} %), ideal {:?} ms, combine {}",
                ctx.track, ctx.car, sim.lap_s, sum.line, sum.laps_used, pb as f32 / 1000.0,
                (sum.lap_ms - pb) as f32 / pb as f32 * 100.0, ideal, sum.envelope.combine
            );
            let e = &sum.envelope;
            println!("  lat   {:?}", e.lat.iter().take(25).map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>());
            println!("  brake {:?}", e.brake.iter().take(25).map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>());
            println!("  accel {:?}", e.accel.iter().take(25).map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>());
            for c in &sum.corners {
                println!("  T{} {:.3}: sim {:.1} lap {:.1} use {:.2}", c.n, c.pos, c.sim_kmh, c.lap_kmh, c.grip_use);
            }
        }
    }

    #[test]
    fn resample_skips_teleports() {
        let x = vec![0.5, 1.0, 2.0, 3.0, 30.0, 31.0, 32.0, 500.0, 501.0, 1.0];
        let z = vec![0.0; 10];
        assert!(resample(&x, &z, None, 2.0).is_none());
    }
}
