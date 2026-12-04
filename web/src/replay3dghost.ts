// 3D replay (#308 steps 2+3): the pure half of the ghost and the overlays.
// A second lap is put on the main lap's distance axis by nearest point, which
// gives the time delta, the line gap (where the two lines diverge), the
// distance-aligned ghost and the colours of the racing-line overlay. Also the
// brake/throttle markers, the trackside camera spots and the ghost picker's
// options. No three.js here, so it is unit-tested; replay3dscene.ts draws it.

import type { Lap } from './api';
import type { Resampled } from './compare';
import { heightsFrom, type Attitude, type Pose } from './replay3dpose';

/** Value of `ys` at `x` on a non-decreasing `xs` (linear, clamped to the ends). */
export function interp(xs: ArrayLike<number>, ys: ArrayLike<number>, x: number): number {
  const last = xs.length - 1;
  if (last < 0) return 0;
  if (x <= xs[0]) return ys[0];
  if (x >= xs[last]) return ys[last];
  let lo = 0, hi = last;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (xs[mid] <= x) lo = mid;
    else hi = mid;
  }
  const span = xs[hi] - xs[lo];
  return span > 0 ? ys[lo] + ((ys[hi] - ys[lo]) * (x - xs[lo])) / span : ys[lo];
}

/** How far ahead (m) along the main path the nearest-point search looks from the last match. */
const LOOK_AHEAD = 60;
const LOOK_BACK = 15;

/** Nearest point to (x, z) on segment k→k+1 of the main path: [squared distance, distance along]. */
function onSegment(p: Pose, dist: Float32Array, k: number, x: number, z: number): [number, number] {
  const j = Math.min(p.n - 1, k + 1);
  const sx = p.x[j] - p.x[k], sz = p.z[j] - p.z[k];
  const l2 = sx * sx + sz * sz;
  const u = l2 > 0 ? Math.max(0, Math.min(1, ((x - p.x[k]) * sx + (z - p.z[k]) * sz) / l2)) : 0;
  const px = p.x[k] + sx * u, pz = p.z[k] + sz * u;
  return [(px - x) ** 2 + (pz - z) ** 2, dist[k] + (dist[j] - dist[k]) * u];
}

/**
 * For each sample of `ghost`, the distance along the main lap's path (`dist`,
 * attitude().dist) of the nearest point on it. The search walks forward from
 * the last match, so a hairpin or a crossing never pulls the ghost onto the
 * wrong part of the track; the result never decreases.
 */
export function mapOnto(main: Pose, dist: Float32Array, ghost: Pose): Float32Array {
  const out = new Float32Array(ghost.n);
  if (main.n < 2 || ghost.n === 0) return out;
  // First sample: the nearest anywhere in the first quarter of the lap (both laps start at the line).
  let k0 = 0, best = Infinity;
  const quarter = dist[main.n - 1] / 4;
  for (let k = 0; k < main.n - 1 && dist[k] <= quarter; k++) {
    const d = (main.x[k] - ghost.x[0]) ** 2 + (main.z[k] - ghost.z[0]) ** 2;
    if (d < best) { best = d; k0 = k; }
  }
  let cur = k0;
  for (let g = 0; g < ghost.n; g++) {
    const x = ghost.x[g], z = ghost.z[g];
    let a = cur;
    while (a > 0 && dist[cur] - dist[a] < LOOK_BACK) a--;
    let bd = Infinity, bk = cur, along = dist[cur];
    for (let k = a; k < main.n - 1 && dist[k] - dist[cur] <= LOOK_AHEAD; k++) {
      const [d2, s] = onSegment(main, dist, k, x, z);
      if (d2 < bd) { bd = d2; bk = k; along = s; }
    }
    cur = bk;
    out[g] = g > 0 ? Math.max(out[g - 1], along) : along;
  }
  return out;
}

/** The main lap's path distance (m) at its lap time `ms`. */
export function distAt(main: Pose, att: Attitude, ms: number): number {
  return interp(main.t, att.dist, ms);
}

/** The ghost's lap time where it reaches main-path distance `d`. */
export function ghostTimeAt(ghost: Pose, gd: Float32Array, d: number): number {
  return interp(gd, ghost.t, d);
}

/**
 * Running delta in seconds at each main sample: positive = the main lap is
 * behind the ghost there (the compare page's "B behind A" for B = main).
 */
export function deltaAlong(main: Pose, att: Attitude, ghost: Pose, gd: Float32Array): Float32Array {
  const out = new Float32Array(main.n);
  if (!main.n || !ghost.n) return out;
  const m0 = main.t[0], g0 = ghost.t[0];
  for (let i = 0; i < main.n; i++) out[i] = (main.t[i] - m0 - (ghostTimeAt(ghost, gd, att.dist[i]) - g0)) / 1000;
  return out;
}

/** Slope of the delta over ±windowM/2, seconds per 100 m: negative = gaining. */
export function lossRateAlong(delta: Float32Array, dist: Float32Array, windowM = 30): Float32Array {
  const n = delta.length, out = new Float32Array(n);
  let lo = 0, hi = 0;
  for (let i = 0; i < n; i++) {
    while (lo < i && dist[i] - dist[lo] > windowM / 2) lo++;
    if (hi < i) hi = i;
    while (hi < n - 1 && dist[hi + 1] - dist[i] <= windowM / 2) hi++;
    const span = dist[hi] - dist[lo];
    out[i] = span > 1 ? ((delta[hi] - delta[lo]) / span) * 100 : 0;
  }
  return out;
}

/**
 * Sideways gap at each main sample to where the ghost is at the same
 * distance, metres: + = the ghost runs to the driver's left of the main line.
 */
export function lineGap(main: Pose, att: Attitude, ghost: Pose, gd: Float32Array): Float32Array {
  const out = new Float32Array(main.n);
  if (!ghost.n) return out;
  for (let i = 0; i < main.n; i++) {
    const d = att.dist[i];
    const gx = interp(gd, ghost.x, d), gz = interp(gd, ghost.z, d);
    const fx = Math.sin(att.yaw[i]), fz = Math.cos(att.yaw[i]);
    out[i] = (gx - main.x[i]) * fz + (gz - main.z[i]) * -fx; // driver's left = (fz, −fx)
  }
  return out;
}

/** The ghost's position at main-path distance `d`. */
export function ghostPointAt(ghost: Pose, gd: Float32Array, d: number): [number, number, number] {
  return [interp(gd, ghost.x, d), interp(gd, ghost.y, d), interp(gd, ghost.z, d)];
}

/** Sample indices about every `step` metres along a path, first and last included. */
export function stations(dist: Float32Array, step: number): number[] {
  const n = dist.length;
  if (!n) return [];
  const out = [0];
  let next = dist[0] + step;
  for (let i = 1; i < n - 1; i++) {
    if (dist[i] >= next) {
      out.push(i);
      next = dist[i] + step;
    }
  }
  if (n > 1) out.push(n - 1);
  return out;
}

type RGB = [number, number, number];

/** Slow (blue) → fast (red) through cyan, green and yellow; `lo`/`hi` in km/h. */
export function speedColor(kmh: number, lo: number, hi: number): RGB {
  const u = hi > lo ? Math.max(0, Math.min(1, (kmh - lo) / (hi - lo))) : 0.5;
  const stops: RGB[] = [[0.2, 0.35, 1], [0.1, 0.85, 0.95], [0.25, 0.85, 0.35], [1, 0.85, 0.15], [1, 0.25, 0.2]];
  const f = u * (stops.length - 1), i = Math.min(stops.length - 2, Math.floor(f)), w = f - i;
  return [0, 1, 2].map((c) => stops[i][c] + (stops[i + 1][c] - stops[i][c]) * w) as RGB;
}

/** Loss rate (s/100 m) → green (gaining) / grey / red (losing), as map.ts's rateColor. Full colour at ±0.15. */
export function lossColor(rate: number): RGB {
  const k = Math.max(-1, Math.min(1, rate / 0.15));
  const grey: RGB = [120 / 255, 128 / 255, 140 / 255];
  const to: RGB = k < 0 ? [76 / 255, 195 / 255, 138 / 255] : [1, 92 / 255, 92 / 255];
  const a = Math.abs(k);
  return [0, 1, 2].map((c) => grey[c] + (to[c] - grey[c]) * a) as RGB;
}

/** Speed range for the colour scale: the 3rd and 97th percentile, so one spike does not flatten it. */
export function speedRange(speed: Float32Array): [number, number] {
  const s = Array.from(speed).sort((a, b) => a - b);
  if (!s.length) return [0, 1];
  const q = (f: number) => s[Math.min(s.length - 1, Math.floor(f * (s.length - 1)))];
  return [q(0.03), q(0.97)];
}

export interface PedalMarker {
  i: number;
  kind: 'brake' | 'throttle';
}

/** A pedal counts as released for a marker after this long below its threshold, ms. */
const QUIET_MS = 400;

/**
 * Where the driver goes on the brakes (brake past 20 % after 0.4 s under 5 %)
 * and back to full throttle (past 95 % after 0.4 s under 90 %), while moving.
 */
export function pedalMarkers(p: Pose): PedalMarker[] {
  const out: PedalMarker[] = [];
  // Per pedal: start and end of the last run "released" (under its low threshold).
  const run = (lowAt: (i: number) => boolean, highAt: (i: number) => boolean, kind: PedalMarker['kind']) => {
    let from = NaN, to = NaN;
    for (let i = 0; i < p.n; i++) {
      const t = p.t[i];
      if (lowAt(i)) {
        if (!(to >= t - 50)) from = t; // a new released run (samples are ~8 ms apart)
        to = t;
      } else if (highAt(i) && to - from >= QUIET_MS && t - to < 400 && p.speed[i] > 20) {
        out.push({ i, kind });
        from = to = NaN;
      }
    }
  };
  run((i) => p.brake[i] < 0.05, (i) => p.brake[i] >= 0.2, 'brake');
  run((i) => p.gas[i] < 0.9, (i) => p.gas[i] >= 0.95, 'throttle');
  out.sort((a, b) => a.i - b.i);
  // Markers at the very start of the lap are left-overs of the previous one.
  return out.filter((m) => p.t[m.i] - p.t[0] > 300);
}

export interface Spot {
  x: number; y: number; z: number;
  /** Distance along the main path (m). */
  d: number;
}

/**
 * Trackside camera spots: every `every` metres along the main lap's path,
 * `off` metres to the outside of the bend there (the left on a straight) and
 * `height` up — a TV camera on the verge.
 */
export function tracksideSpots(p: Pose, att: Attitude, every = 140, off = 14, height = 4.5): Spot[] {
  const out: Spot[] = [];
  for (const i of stations(att.dist, every)) {
    if (i === p.n - 1 && out.length) break;
    // Which way the path bends over ±40 m: + = to the driver's left.
    let a = i, b = i;
    while (a > 0 && att.dist[i] - att.dist[a] < 40) a--;
    while (b < p.n - 1 && att.dist[b] - att.dist[i] < 40) b++;
    const turn = Math.atan2(Math.sin(att.yaw[b] - att.yaw[a]), Math.cos(att.yaw[b] - att.yaw[a]));
    const side = turn > 0.05 ? -1 : 1; // bending left: outside is the right
    const fx = Math.sin(att.yaw[i]), fz = Math.cos(att.yaw[i]);
    out.push({ x: p.x[i] + fz * off * side, y: p.y[i] + height, z: p.z[i] - fx * off * side, d: att.dist[i] });
  }
  return out;
}

/**
 * The spot to film from at distance `d`: the first one ahead of the car, kept
 * until the car is `past` metres beyond it — the car drives at the camera,
 * then away from it, and the cut comes once it has gone by.
 */
export function spotFor(spots: Spot[], d: number, past = 45): number {
  if (!spots.length) return -1;
  for (let k = 0; k < spots.length; k++) if (spots[k].d + past >= d) return k;
  return spots.length - 1;
}

/** Field of view (degrees) that keeps a car `range` metres away about the same size. */
export function tvFov(range: number): number {
  return Math.max(5, Math.min(55, (2 * Math.atan(6 / Math.max(1, range)) * 180) / Math.PI));
}

/**
 * A pose from a compare-page resampled lap (the ideal or simulated lap A,
 * which has no recording of its own), heights from the main lap.
 */
export function poseFromResampled(r: Resampled, heightsFromPose: Pose): Pose {
  const n = r.t.length;
  const f = (v: number[]) => Float32Array.from(v);
  const pts: [number, number][] = r.x.map((x, i) => [x, r.z[i]]);
  return {
    n,
    t: f(r.t), x: f(r.x), y: heightsFrom(pts, heightsFromPose), z: f(r.z),
    speed: f(r.speed), gear: f(r.gear), gas: f(r.gas), brake: f(r.brake), steer: f(r.steer),
  };
}

export type Align = 'time' | 'dist';

export interface Route3d {
  id: number;
  ghost: number | null;
  align: Align;
}

/** `#/replay3d/<id>?ghost=<id>&align=dist`. */
export function parseRoute(hash: string): Route3d | null {
  const m = hash.match(/^#\/replay3d\/(\d+)(?:\?(.*))?$/);
  if (!m) return null;
  const q = new URLSearchParams(m[2] ?? '');
  const g = Number(q.get('ghost'));
  return { id: Number(m[1]), ghost: Number.isInteger(g) && g > 0 ? g : null, align: q.get('align') === 'dist' ? 'dist' : 'time' };
}

export function routeHash(r: Route3d): string {
  const q = new URLSearchParams();
  if (r.ghost != null) q.set('ghost', String(r.ghost));
  if (r.align === 'dist') q.set('align', 'dist');
  const s = q.toString();
  return `#/replay3d/${r.id}${s ? '?' + s : ''}`;
}

export interface GhostOption {
  id: number;
  label: string;
}

const fmt = (ms: number) => {
  const m = Math.floor(ms / 60000), s = (ms % 60000) / 1000;
  return `${m}:${s.toFixed(3).padStart(6, '0')}`;
};

/**
 * Ghosts worth racing on the main lap's track: the lap it was compared with,
 * your best lap in the car, the RL ghost, and the quickest AI drivers.
 */
export function ghostOptions(main: Lap, laps: Lap[], compareId: number | null): GhostOption[] {
  const out: GhostOption[] = [];
  const seen = new Set<number>([main.id]);
  const add = (l: Lap | undefined, label: string) => {
    if (!l || seen.has(l.id)) return;
    seen.add(l.id);
    out.push({ id: l.id, label: `${label} · ${fmt(l.lap_ms)}` });
  };
  const here = laps.filter((l) => l.game === main.game && l.track === main.track && l.layout === main.layout && l.kind === 'timed' && l.lap_ms > 0 && l.sample_count > 0);
  const fastest = (ls: Lap[]) => ls.filter((l) => l.valid).sort((a, b) => a.lap_ms - b.lap_ms);
  if (compareId != null) {
    const c = laps.find((l) => l.id === compareId);
    add(c, c ? `Compared lap${c.source === 'player' ? ` #${c.lap_number}` : ` (${c.driver})`}` : '');
  }
  const mine = fastest(here.filter((l) => l.source === 'player' && l.car === main.car));
  add(mine[0], 'Your best');
  add(fastest(here.filter((l) => l.source === 'ghost' && l.car === main.car))[0], 'RL ghost');
  const drivers = new Set<string>();
  for (const l of fastest(here.filter((l) => l.source === 'ai' || l.source === 'remote' || l.source === 'import'))) {
    if (drivers.has(l.driver) || drivers.size >= 3) continue;
    drivers.add(l.driver);
    add(l, `${l.driver}${l.car === main.car ? '' : ` (${l.car})`}`);
  }
  for (const l of mine.slice(1, 3)) add(l, `Your lap #${l.lap_number}`);
  return out;
}
