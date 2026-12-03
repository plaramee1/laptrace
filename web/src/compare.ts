// Pure lap maths: put two laps on a common distance axis and compute the
// running time delta. No DOM here, so it is unit-tested.

import type { LapSamples } from './api';

/**
 * Distance along the lap in metres for each sample. A timed lap can start a
 * hair before the line (pos 0.999) and AC's normalized position wraps there,
 * so positions are unwrapped, then forced non-decreasing (cars do not drive
 * backwards on a valid lap; small jitter would break interpolation).
 */
export function distanceAxis(pos: number[], trackLen: number): number[] {
  const out = new Array<number>(pos.length);
  if (pos.length === 0) return out;
  let offset = pos[0] > 0.5 ? -1 : 0;
  let prev = pos[0];
  for (let i = 0; i < pos.length; i++) {
    const p = pos[i];
    // Only a jump across the line itself is a wrap.
    if (i > 0 && prev > 0.9 && p < 0.1) offset += 1; // 0.99 → 0.01
    if (i > 0 && prev < 0.1 && p > 0.9) offset -= 1; // 0.01 → 0.99 (backwards over the line)
    out[i] = (p + offset) * trackLen;
    prev = p;
  }
  for (let i = 1; i < out.length; i++) out[i] = Math.max(out[i], out[i - 1]);
  return out;
}

export interface Resampled {
  /** Distance in metres, a uniform grid from 0 to the track length. */
  d: number[];
  /** Elapsed lap time in ms at each grid point. */
  t: number[];
  speed: number[];
  gas: number[];
  brake: number[];
  steer: number[];
  gear: number[];
  rpm: number[];
  x: number[];
  z: number[];
}

/**
 * Resample a lap onto `grid` (metres). Continuous channels are linearly
 * interpolated; gear takes the value of the sample at or before the point.
 */
export function resample(lap: LapSamples, trackLen: number, grid: number[]): Resampled {
  const dist = distanceAxis(lap.pos, trackLen);
  const n = grid.length;
  const out: Resampled = {
    d: grid,
    t: new Array(n),
    speed: new Array(n),
    gas: new Array(n),
    brake: new Array(n),
    steer: new Array(n),
    gear: new Array(n),
    rpm: new Array(n),
    x: new Array(n),
    z: new Array(n),
  };
  let j = 0;
  const last = dist.length - 1;
  for (let i = 0; i < n; i++) {
    const g = grid[i];
    while (j < last - 1 && dist[j + 1] <= g) j++;
    const d0 = dist[j];
    const d1 = dist[Math.min(j + 1, last)];
    let f = d1 > d0 ? (g - d0) / (d1 - d0) : 0;
    f = Math.min(1, Math.max(0, f));
    const k = Math.min(j + 1, last);
    const lerp = (a: number[]) => a[j] + (a[k] - a[j]) * f;
    out.t[i] = lerp(lap.t_ms);
    out.speed[i] = lerp(lap.speed_kmh);
    out.gas[i] = lerp(lap.gas);
    out.brake[i] = lerp(lap.brake);
    out.steer[i] = lerp(lap.steer);
    out.rpm[i] = lerp(lap.rpm);
    out.x[i] = lerp(lap.x);
    out.z[i] = lerp(lap.z);
    out.gear[i] = f < 1 ? lap.gear[j] : lap.gear[k];
  }
  return out;
}

export function grid(trackLen: number, step = 2): number[] {
  const n = Math.max(2, Math.floor(trackLen / step) + 1);
  return Array.from({ length: n }, (_, i) => Math.min(trackLen, i * step));
}

/** Running delta in seconds: positive = B is behind A at that point. */
export function delta(a: Resampled, b: Resampled): number[] {
  return a.t.map((ta, i) => (b.t[i] - ta) / 1000);
}

/** Value of `ys` at `x` on a sorted `xs` (linear, clamped). */
function interpAt(xs: number[], ys: number[], x: number): number {
  if (x <= xs[0]) return ys[0];
  const last = xs.length - 1;
  if (x >= xs[last]) return ys[last];
  let lo = 0;
  let hi = last;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (xs[mid] <= x) lo = mid;
    else hi = mid;
  }
  const f = xs[hi] > xs[lo] ? (x - xs[lo]) / (xs[hi] - xs[lo]) : 0;
  return ys[lo] + (ys[hi] - ys[lo]) * f;
}

/**
 * Sector times for a lap the game gave no splits for (AC's first lap of a
 * session), using where the reference lap's sector lines fall on the track.
 */
export function deriveSectors(ref: Resampled, refSectors: number[], lap: Resampled, lapMs: number): number[] {
  const out: number[] = [];
  let cum = 0;
  let prev = 0;
  for (let k = 0; k < refSectors.length - 1; k++) {
    cum += refSectors[k];
    const lineAt = interpAt(ref.t, ref.d, cum); // distance of sector line k
    const t = interpAt(lap.d, lap.t, lineAt);
    out.push(Math.round(t - prev));
    prev = t;
  }
  out.push(Math.round(lapMs - prev));
  return out;
}

/**
 * How fast B is gaining (negative) or losing (positive) time at each grid
 * point, in seconds per 100 m, from the slope of the delta over a centred
 * window of `windowM` metres.
 */
export function lossRate(delta: number[], d: number[], windowM = 30): number[] {
  const n = delta.length;
  const out = new Array<number>(n).fill(0);
  if (n < 2) return out;
  const step = (d[n - 1] - d[0]) / (n - 1) || 1;
  const half = Math.max(1, Math.round(windowM / step / 2));
  for (let i = 0; i < n; i++) {
    const lo = Math.max(0, i - half);
    const hi = Math.min(n - 1, i + half);
    const span = d[hi] - d[lo];
    out[i] = span > 0 ? ((delta[hi] - delta[lo]) / span) * 100 : 0;
  }
  return out;
}

/**
 * Moving average of a line's x/z over ±`halfM` metres. The stitched ideal lap
 * joins mini-sectors from different laps, so its line can step a metre or two
 * at each join; this blends the steps out.
 */
export function smoothLine(r: Resampled, halfM = 8): Resampled {
  const step = r.d.length > 1 ? r.d[1] - r.d[0] : 1;
  const h = Math.max(1, Math.round(halfM / step));
  const avg = (v: number[]) =>
    v.map((_, i) => {
      let sum = 0, n = 0;
      for (let k = Math.max(0, i - h); k <= Math.min(v.length - 1, i + h); k++) { sum += v[k]; n++; }
      return sum / n;
    });
  return { ...r, x: avg(r.x), z: avg(r.z) };
}
