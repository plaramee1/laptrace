//! Track edges from AC's AI line (`content/tracks/<track>[/<layout>]/ai/fast_lane.ai`):
//! each spline point carries the distance to the left and right edge.
//! Format (version 7): header 4×i32 (version, count, lap time, samples); count ×
//! {x, y, z, length: f32, id: i32}; i32 extra count; extra × 18 f32 where
//! [0] = AI speed, [4] = radius of the line (metres; huge on straights),
//! [5] = side left, [6] = side right, [13..16] = forward vector.
//! The spline's own length field is what AC's normalized lap position is
//! measured along, so `d / length` puts each point on the lap's distance axis.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize, Debug, Clone)]
pub struct Edges {
    /// (x, z) world coordinates.
    pub center: Vec<[f32; 2]>,
    pub left: Vec<[f32; 2]>,
    pub right: Vec<[f32; 2]>,
    /// Distance along the AI line from its start (the lap's start line), metres.
    pub d: Vec<f32>,
    /// AI target speed at each point (the game's own unit; only its shape is used).
    pub speed: Vec<f32>,
    /// Radius of the AI line at each point, metres (large = straight).
    pub radius: Vec<f32>,
    /// Length of the closed AI line, metres (last point back to the first included).
    pub length: f32,
    /// Built from driven laps (games without an AI line file): where cars have
    /// been, widened a little, not the painted edge.
    pub approx: bool,
    /// Laps the approximate edges were built from (0 for an AI line).
    pub laps: usize,
}

fn f(b: &[u8], o: usize) -> Option<f32> {
    Some(f32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn i(b: &[u8], o: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

pub fn parse(b: &[u8]) -> Option<Edges> {
    let n = i(b, 4)?.max(0) as usize;
    let pts = 16;
    let ex_count = i(b, pts + n * 20)?.max(0) as usize;
    let ex = pts + n * 20 + 4;
    if ex_count < n {
        return None;
    }
    let (mut center, mut left, mut right) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
    let (mut d, mut speed, mut radius) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
    for k in 0..n {
        let (x, z) = (f(b, pts + k * 20)?, f(b, pts + k * 20 + 8)?);
        let along = f(b, pts + k * 20 + 12)?;
        let e = ex + k * 72;
        let (side_l, side_r) = (f(b, e + 5 * 4)?, f(b, e + 6 * 4)?);
        let (fx, fz) = (f(b, e + 13 * 4)?, f(b, e + 15 * 4)?);
        let len = (fx * fx + fz * fz).sqrt();
        if len < 1e-6 {
            continue;
        }
        // Driver's left in AC's left-handed world is (fz, -fx) (checked against driven laps).
        let (lx, lz) = (fz / len, -fx / len);
        center.push([x, z]);
        left.push([x + lx * side_l, z + lz * side_l]);
        right.push([x - lx * side_r, z - lz * side_r]);
        d.push(along);
        speed.push(f(b, e)?);
        radius.push(f(b, e + 4 * 4)?.abs());
    }
    let length = match (center.first(), center.last(), d.last()) {
        (Some(a), Some(z), Some(&dl)) => dl + ((a[0] - z[0]).powi(2) + (a[1] - z[1]).powi(2)).sqrt(),
        _ => 0.0,
    };
    Some(Edges { center, left, right, d, speed, radius, length, approx: false, laps: 0 })
}

/// `<root>/content/tracks/<track>/<layout>/ai/fast_lane.ai`, or without the layout.
pub fn find(root: &Path, track: &str, layout: &str) -> Option<PathBuf> {
    let safe = |s: &str| !s.contains("..") && !s.contains('/') && !s.contains('\\');
    if !safe(track) || !safe(layout) {
        return None;
    }
    let base = root.join("content/tracks").join(track);
    let with_layout = base.join(layout).join("ai/fast_lane.ai");
    if !layout.is_empty() && with_layout.is_file() {
        return Some(with_layout);
    }
    let plain = base.join("ai/fast_lane.ai");
    plain.is_file().then_some(plain)
}

// ---------------------------------------------------------------- from driven laps (#44)

/// One driven lap's path: world (x, z) and speed (km/h) per sample.
pub struct Path2 {
    pub x: Vec<f32>,
    pub z: Vec<f32>,
    pub speed: Vec<f32>,
}

/// Spacing of the approximate line, metres.
const STEP_M: f32 = 2.0;
/// Added outside the outermost car centre seen: half a car plus a little.
const MARGIN_M: f32 = 1.2;
/// Never narrower than this either side of the middle (a GT circuit is ~12 m wide).
const MIN_HALF_M: f32 = 5.0;
/// Samples farther than this from the reference line (pits, spins) are ignored.
const MAX_OFF_M: f32 = 25.0;

/// Approximate edges from driven laps for games with no AI line (ACC, EVO).
/// The first lap is the reference: resampled every `STEP_M`, each lap's samples
/// are placed against it and the widest spread either side is kept, smoothed,
/// widened by `MARGIN_M` and held to at least `MIN_HALF_M` from the middle.
pub fn from_laps(laps: &[Path2]) -> Option<Edges> {
    let r = laps.first()?;
    let (cx, cz, cs) = resample(r)?;
    let n = cx.len();
    let at = |i: isize| -> usize { i.rem_euclid(n as isize) as usize };
    // Driver's left, as for the AI line: (fz, -fx).
    let normal: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let (fx, fz) = (cx[at(i as isize + 1)] - cx[at(i as isize - 1)], cz[at(i as isize + 1)] - cz[at(i as isize - 1)]);
            let l = (fx * fx + fz * fz).sqrt().max(1e-6);
            (fz / l, -fx / l)
        })
        .collect();
    let mut lo = vec![f32::INFINITY; n];
    let mut hi = vec![f32::NEG_INFINITY; n];
    let mut used = 0;
    for lap in laps {
        let mut prev: Option<usize> = None;
        let mut any = false;
        for (&x, &z) in lap.x.iter().zip(&lap.z) {
            if x == 0.0 && z == 0.0 {
                continue;
            }
            let d2 = |j: usize| (cx[j] - x).powi(2) + (cz[j] - z).powi(2);
            let best = match prev {
                // Near where the last sample was: a lap moves forward ~1-2 points per sample.
                Some(p) => (-40..=40).map(|k| at(p as isize + k)).min_by(|&a, &b| d2(a).total_cmp(&d2(b)))?,
                None => (0..n).min_by(|&a, &b| d2(a).total_cmp(&d2(b)))?,
            };
            if d2(best) > MAX_OFF_M * MAX_OFF_M {
                prev = None;
                continue;
            }
            prev = Some(best);
            let off = (x - cx[best]) * normal[best].0 + (z - cz[best]) * normal[best].1;
            lo[best] = lo[best].min(off);
            hi[best] = hi[best].max(off);
            any = true;
        }
        used += any as usize;
    }
    // Points no lap reached take their neighbours' spread.
    fill_gaps(&mut lo);
    fill_gaps(&mut hi);
    let w = (6.0 / STEP_M).round() as isize;
    let lo = smooth(&roll(&lo, w, f32::min), w);
    let hi = smooth(&roll(&hi, w, f32::max), w);
    let (mut center, mut left, mut right) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
    for i in 0..n {
        let mid = (lo[i] + hi[i]) / 2.0;
        let half = ((hi[i] - lo[i]) / 2.0 + MARGIN_M).max(MIN_HALF_M);
        let (nx, nz) = normal[i];
        center.push([cx[i] + nx * mid, cz[i] + nz * mid]);
        left.push([cx[i] + nx * (mid + half), cz[i] + nz * (mid + half)]);
        right.push([cx[i] + nx * (mid - half), cz[i] + nz * (mid - half)]);
    }
    let radius = radii(&cx, &cz);
    let d = (0..n).map(|i| i as f32 * STEP_M).collect();
    Some(Edges { center, left, right, d, speed: cs, radius, length: n as f32 * STEP_M, approx: true, laps: used })
}

/// The path every `STEP_M` along its length (closed back to the start).
fn resample(p: &Path2) -> Option<(Vec<f32>, Vec<f32>, Vec<f32>)> {
    let pts: Vec<(f32, f32, f32)> = p.x.iter().zip(&p.z).zip(&p.speed).filter(|((x, z), _)| **x != 0.0 || **z != 0.0).map(|((x, z), s)| (*x, *z, *s)).collect();
    if pts.len() < 50 {
        return None;
    }
    let mut cum = vec![0f32; pts.len() + 1];
    for k in 0..pts.len() {
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        cum[k + 1] = cum[k] + ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    }
    let total = *cum.last()?;
    let n = (total / STEP_M).floor() as usize;
    if n < 50 {
        return None;
    }
    let (mut xs, mut zs, mut ss) = (Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n));
    let mut k = 0;
    for i in 0..n {
        let d = i as f32 * total / n as f32;
        while k + 1 < cum.len() - 1 && cum[k + 1] < d {
            k += 1;
        }
        let seg = (cum[k + 1] - cum[k]).max(1e-6);
        let t = ((d - cum[k]) / seg).clamp(0.0, 1.0);
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        xs.push(a.0 + (b.0 - a.0) * t);
        zs.push(a.1 + (b.1 - a.1) * t);
        ss.push(a.2 + (b.2 - a.2) * t);
    }
    Some((xs, zs, ss))
}

fn fill_gaps(v: &mut [f32]) {
    let n = v.len();
    let Some(seed) = (0..n).find(|&i| v[i].is_finite()) else {
        v.iter_mut().for_each(|x| *x = 0.0);
        return;
    };
    // Walk once round from a known point, carrying the last known value.
    let mut last = v[seed];
    for k in 1..=n {
        let i = (seed + k) % n;
        if v[i].is_finite() {
            last = v[i];
        } else {
            v[i] = last;
        }
    }
}

fn roll(v: &[f32], w: isize, f: fn(f32, f32) -> f32) -> Vec<f32> {
    let n = v.len() as isize;
    (0..n).map(|i| (-w..=w).map(|k| v[(i + k).rem_euclid(n) as usize]).reduce(f).unwrap_or(0.0)).collect()
}

fn smooth(v: &[f32], w: isize) -> Vec<f32> {
    let n = v.len() as isize;
    (0..n).map(|i| (-w..=w).map(|k| v[(i + k).rem_euclid(n) as usize]).sum::<f32>() / (2 * w + 1) as f32).collect()
}

/// Radius of the line at each point from the circle through ±10 m, smoothed.
fn radii(x: &[f32], z: &[f32]) -> Vec<f32> {
    let n = x.len() as isize;
    let h = (10.0 / STEP_M).round() as isize;
    let at = |i: isize| i.rem_euclid(n) as usize;
    let curv: Vec<f32> = (0..n)
        .map(|i| {
            let (a, b, c) = (at(i - h), at(i), at(i + h));
            let (ax, az, bx, bz, cx, cz) = (x[a], z[a], x[b], z[b], x[c], z[c]);
            let ab = ((bx - ax).powi(2) + (bz - az).powi(2)).sqrt();
            let bc = ((cx - bx).powi(2) + (cz - bz).powi(2)).sqrt();
            let ca = ((ax - cx).powi(2) + (az - cz).powi(2)).sqrt();
            let cross = ((bx - ax) * (cz - az) - (bz - az) * (cx - ax)).abs();
            if ab * bc * ca < 1e-6 { 0.0 } else { 2.0 * cross / (ab * bc * ca) }
        })
        .collect();
    smooth(&curv, h).into_iter().map(|k| if k > 1e-5 { 1.0 / k } else { 100_000.0 }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight along +z: car drives "up" z; left edge 2 m, right edge 3 m.
    fn file() -> Vec<u8> {
        let n = 3;
        let mut b = Vec::new();
        for v in [7i32, n, 0, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for k in 0..n {
            for v in [0.0f32, 0.0, k as f32 * 10.0, k as f32 * 10.0] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            b.extend_from_slice(&k.to_le_bytes());
        }
        b.extend_from_slice(&n.to_le_bytes());
        for k in 0..n {
            let mut e = [0f32; 18];
            e[0] = 50.0 + k as f32;
            e[4] = -120.0;
            e[5] = 2.0;
            e[6] = 3.0;
            e[15] = 1.0; // forward = +z
            for v in e {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn edges_sit_either_side() {
        let e = parse(&file()).unwrap();
        assert_eq!(e.center.len(), 3);
        // forward +z → driver's left is (fz, -fx) = (+1, 0) in x.
        assert_eq!(e.left[1], [2.0, 10.0]);
        assert_eq!(e.right[1], [-3.0, 10.0]);
    }

    #[test]
    fn carries_distance_speed_and_radius() {
        let e = parse(&file()).unwrap();
        assert_eq!(e.d, vec![0.0, 10.0, 20.0]);
        assert_eq!(e.speed, vec![50.0, 51.0, 52.0]);
        assert_eq!(e.radius, vec![120.0, 120.0, 120.0]);
        // 20 m to the last point, then 20 m back to the first.
        assert_eq!(e.length, 40.0);
    }

    #[test]
    fn refuses_path_tricks() {
        assert!(find(Path::new("/tmp"), "../etc", "").is_none());
        assert!(find(Path::new("/tmp"), "a", "b/../c").is_none());
    }

    /// A circle of radius 100 m driven twice, 1.5 m apart.
    fn ring(r: f32) -> Path2 {
        let n = 400;
        let (mut x, mut z, mut speed) = (vec![], vec![], vec![]);
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            x.push(r * a.cos());
            z.push(r * a.sin());
            speed.push(120.0);
        }
        Path2 { x, z, speed }
    }

    #[test]
    fn edges_from_driven_laps() {
        let e = from_laps(&[ring(100.0), ring(101.5)]).unwrap();
        assert!(e.approx && e.laps == 2);
        let circ = std::f32::consts::TAU * 100.0;
        assert!((e.length - circ).abs() < 5.0, "{}", e.length);
        // Width: the spread (1.5 m) + 2 margins, held to at least 2 × MIN_HALF.
        let i = e.center.len() / 3;
        let w = ((e.left[i][0] - e.right[i][0]).powi(2) + (e.left[i][1] - e.right[i][1]).powi(2)).sqrt();
        assert!((w - 2.0 * MIN_HALF_M).abs() < 0.3, "{w}");
        // The middle sits between the two laps.
        let rm = (e.center[i][0].powi(2) + e.center[i][1].powi(2)).sqrt();
        assert!((rm - 100.75).abs() < 0.3, "{rm}");
        // Radius of the line ~ 100 m.
        assert!((e.radius[i] - 100.0).abs() < 5.0, "{}", e.radius[i]);
    }

    #[test]
    fn wide_spread_is_kept() {
        let e = from_laps(&[ring(100.0), ring(112.0)]).unwrap();
        let i = 10;
        let w = ((e.left[i][0] - e.right[i][0]).powi(2) + (e.left[i][1] - e.right[i][1]).powi(2)).sqrt();
        assert!((w - (12.0 + 2.0 * MARGIN_M)).abs() < 0.5, "{w}");
    }
}
