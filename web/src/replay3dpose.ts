// 3D replay (#308 step 1): the pure half — the lap's pose stream from
// GET /api/laps/{id}/pose, the car's heading/pitch/roll derived from its path,
// and the track ribbon's vertices. No three.js here, so the main bundle stays
// small and this is unit-tested; replay3d.ts draws it.
//
// Coordinates are AC/EVO world metres used as-is in three.js (y up): seen from
// above with x to the right, +z runs down the screen — the same picture as the
// 2D maps. The driver's left of a heading (fx, fz) is (fz, -fx), which is also
// the car model's local +x once it is turned by yaw = atan2(fx, fz).

export interface Pose {
  n: number;
  t: Float32Array;
  x: Float32Array;
  y: Float32Array;
  z: Float32Array;
  speed: Float32Array;
  gear: Float32Array;
  gas: Float32Array;
  brake: Float32Array;
  steer: Float32Array;
}

const COLUMNS = ['t', 'x', 'y', 'z', 'speed', 'gear', 'gas', 'brake', 'steer'] as const;

/** Parse the LTP1 payload (crates/server/src/replay3d.rs). */
export function parsePose(buf: ArrayBuffer): Pose {
  const dv = new DataView(buf);
  if (buf.byteLength < 12 || dv.getUint32(0, false) !== 0x4c545031) throw new Error('not a pose payload');
  const n = dv.getUint32(4, true);
  const c = dv.getUint32(8, true);
  if (c < COLUMNS.length || buf.byteLength < 12 + n * c * 4) throw new Error('pose payload is short');
  const out = { n } as Pose;
  COLUMNS.forEach((k, i) => {
    const col = new Float32Array(n);
    const off = 12 + i * n * 4;
    for (let j = 0; j < n; j++) col[j] = dv.getFloat32(off + j * 4, true);
    out[k] = col;
  });
  return out;
}

/** Per-sample orientation (radians) and cumulative path distance (m). */
export interface Attitude {
  yaw: Float32Array;
  pitch: Float32Array;
  roll: Float32Array;
  dist: Float32Array;
  /** Gear for the readout: the stored gear, with shift neutrals bridged (see shownGears). */
  gear: Float32Array;
}

/** Longest neutral counted as a gear change rather than the car really in neutral. */
const SHIFT_MS = 500;

/**
 * The stored gear is the real one (-1 R, 0 N, 1.. forward: recorder.rs stores AC's
 * raw gear − 1; cars.rs and EVO the same). Each shift passes through ~250 ms of 0,
 * which would flash N on the readout; a neutral that short, with a gear on both
 * sides and the car moving, shows the gear being engaged instead.
 */
export function shownGears(p: Pose): Float32Array {
  const out = Float32Array.from(p.gear);
  let i = 0;
  while (i < p.n) {
    if (p.gear[i] !== 0) { i++; continue; }
    let j = i;
    while (j < p.n && p.gear[j] === 0) j++;
    // neutral run [i, j)
    if (i > 0 && j < p.n && p.t[j] - p.t[i - 1] <= SHIFT_MS && p.speed[i] > 5) out.fill(p.gear[j], i, j);
    i = j;
  }
  return out;
}

/** "R", "N", "1".. for a real gear. */
export function gearLabel(g: number): string {
  return g < 0 ? 'R' : g === 0 ? 'N' : String(Math.round(g));
}

/** Body roll per g of lateral acceleration, for the look only (no roll in the samples). */
const ROLL_PER_G = (1.6 * Math.PI) / 180;
const PITCH_PER_G = (0.9 * Math.PI) / 180;

/** Index of the first sample at least `d` metres along from `i` (or the end). */
function ahead(dist: Float32Array, i: number, d: number): number {
  let j = i;
  while (j < dist.length - 1 && dist[j] - dist[i] < d) j++;
  return j;
}
function behind(dist: Float32Array, i: number, d: number): number {
  let j = i;
  while (j > 0 && dist[i] - dist[j] < d) j--;
  return j;
}

const wrap = (a: number) => Math.atan2(Math.sin(a), Math.cos(a));

/**
 * Heading and slope from the path (over ±1.5 m, so sample jitter does not
 * shake the car), plus an estimated body roll and dive from lateral and
 * longitudinal g — the samples have no roll or pitch of their own.
 */
export function attitude(p: Pose): Attitude {
  const n = p.n;
  const dist = new Float32Array(n);
  for (let i = 1; i < n; i++) dist[i] = dist[i - 1] + Math.hypot(p.x[i] - p.x[i - 1], p.z[i] - p.z[i - 1]);
  const yaw = new Float32Array(n), pitch = new Float32Array(n), roll = new Float32Array(n);
  let lastYaw = 0, lastPitch = 0, seen = false;
  for (let i = 0; i < n; i++) {
    const a = behind(dist, i, 1.5), b = ahead(dist, i, 1.5);
    const fx = p.x[b] - p.x[a], fz = p.z[b] - p.z[a], h = Math.hypot(fx, fz);
    if (h > 0.5) {
      lastYaw = Math.atan2(fx, fz);
      lastPitch = Math.atan2(p.y[b] - p.y[a], h);
      if (!seen) { yaw.fill(lastYaw, 0, i); pitch.fill(lastPitch, 0, i); seen = true; }
    }
    yaw[i] = lastYaw;
    pitch[i] = lastPitch;
  }
  // Lateral g = v² × curvature, curvature from the heading change over ±6 m;
  // + = turning to the driver's left, which rolls the body to the right (+ about the nose).
  const G = 9.81;
  for (let i = 0; i < n; i++) {
    const a = behind(dist, i, 6), b = ahead(dist, i, 6);
    const ds = dist[b] - dist[a];
    const v = p.speed[i] / 3.6;
    // yaw = atan2(fx, fz) grows as the heading swings toward the driver's left (fz, -fx).
    const k = ds > 1 ? wrap(yaw[b] - yaw[a]) / ds : 0;
    const lat = Math.max(-3, Math.min(3, (v * v * k) / G));
    roll[i] = lat * ROLL_PER_G;
  }
  // Dive/squat from longitudinal g (speed change over ±0.1 s); nose down = + here, applied as −pitch.
  for (let i = 0; i < n; i++) {
    let a = i, b = i;
    while (a > 0 && p.t[i] - p.t[a] < 100) a--;
    while (b < n - 1 && p.t[b] - p.t[i] < 100) b++;
    const dt = (p.t[b] - p.t[a]) / 1000;
    const lon = dt > 0.02 ? Math.max(-3, Math.min(3, (p.speed[b] - p.speed[a]) / 3.6 / dt / G)) : 0;
    pitch[i] += lon * PITCH_PER_G; // accelerating squats the nose up
  }
  return { yaw, pitch, roll, dist, gear: shownGears(p) };
}

/** Fractional sample index at lap time `ms` (clamped to the ends). */
export function indexAt(t: Float32Array, ms: number): number {
  const last = t.length - 1;
  if (last < 0) return 0;
  if (ms <= t[0]) return 0;
  if (ms >= t[last]) return last;
  let lo = 0, hi = last;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (t[mid] <= ms) lo = mid;
    else hi = mid;
  }
  const span = t[hi] - t[lo];
  return span > 0 ? lo + (ms - t[lo]) / span : lo;
}

export interface CarState {
  x: number; y: number; z: number;
  yaw: number; pitch: number; roll: number;
  speed: number; gear: number; gas: number; brake: number; steer: number;
}

/** The car at lap time `ms`, interpolated between samples (angles the short way round). */
export function stateAt(p: Pose, att: Attitude, ms: number): CarState {
  const f = indexAt(p.t, ms);
  const i = Math.floor(f), j = Math.min(p.n - 1, i + 1), u = f - i;
  const l = (c: Float32Array) => c[i] + (c[j] - c[i]) * u;
  return {
    x: l(p.x), y: l(p.y), z: l(p.z),
    yaw: att.yaw[i] + wrap(att.yaw[j] - att.yaw[i]) * u,
    pitch: l(att.pitch), roll: l(att.roll),
    speed: l(p.speed), gear: att.gear[u < 0.5 ? i : j], gas: l(p.gas), brake: l(p.brake), steer: l(p.steer),
  };
}

/** Height (world y) for each (x, z) from the nearest lap sample, via a 10 m grid. */
export function heightsFrom(pts: [number, number][], p: Pose): Float32Array {
  const CELL = 10;
  const cells = new Map<string, number[]>();
  const key = (cx: number, cz: number) => `${cx},${cz}`;
  for (let i = 0; i < p.n; i++) {
    const k = key(Math.floor(p.x[i] / CELL), Math.floor(p.z[i] / CELL));
    const c = cells.get(k);
    if (c) c.push(i);
    else cells.set(k, [i]);
  }
  const out = new Float32Array(pts.length);
  const found = new Uint8Array(pts.length);
  pts.forEach(([x, z], k) => {
    const cx = Math.floor(x / CELL), cz = Math.floor(z / CELL);
    let best = Infinity, bi = -1;
    for (let r = 0; r <= 4 && bi < 0; r++) {
      for (let dx = -r; dx <= r; dx++) for (let dz = -r; dz <= r; dz++) {
        if (Math.max(Math.abs(dx), Math.abs(dz)) !== r) continue;
        for (const i of cells.get(key(cx + dx, cz + dz)) ?? []) {
          const d = (p.x[i] - x) ** 2 + (p.z[i] - z) ** 2;
          if (d < best) { best = d; bi = i; }
        }
      }
      // one more ring after the first hit: a nearer sample may sit in it
      if (bi >= 0 && r < 4) {
        const rr = r + 1;
        for (let dx = -rr; dx <= rr; dx++) for (let dz = -rr; dz <= rr; dz++) {
          if (Math.max(Math.abs(dx), Math.abs(dz)) !== rr) continue;
          for (const i of cells.get(key(cx + dx, cz + dz)) ?? []) {
            const d = (p.x[i] - x) ** 2 + (p.z[i] - z) ** 2;
            if (d < best) { best = d; bi = i; }
          }
        }
      }
    }
    if (bi >= 0) { out[k] = p.y[bi]; found[k] = 1; }
  });
  // Points the lap never came near (a pit lane, a short out-lap): the last known height along the line.
  const any = found.indexOf(1);
  if (any < 0) return out.fill(p.n ? p.y[0] : 0);
  let last = out[any];
  for (let k = 0; k < pts.length; k++) {
    if (found[k]) last = out[k];
    else out[k] = last;
  }
  return out;
}

/** Moving average over ±w points (wrapping when closed). */
export function smooth(v: Float32Array, w: number, closed: boolean): Float32Array {
  const n = v.length, out = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    let s = 0, c = 0;
    for (let d = -w; d <= w; d++) {
      let j = i + d;
      if (closed) j = (j + n) % n;
      else if (j < 0 || j >= n) continue;
      s += v[j];
      c++;
    }
    out[i] = s / c;
  }
  return out;
}

export interface Ribbon {
  /** xyz per vertex: left0, right0, left1, right1, … */
  positions: Float32Array;
  /** Triangles. */
  index: Uint32Array;
  closed: boolean;
  minY: number;
  /** Centre line with heights, for the start line and the camera. */
  center: [number, number, number][];
}

/** Ground below the sample positions (car reference point is above the road). */
export const RIDE_HEIGHT = 0.35;

/**
 * The road as a triangle strip between the left and right edges, at the lap's
 * height (smoothed) minus RIDE_HEIGHT; closed when the ends meet.
 */
export function ribbon(left: [number, number][], right: [number, number][], center: [number, number][], p: Pose): Ribbon {
  const n = Math.min(left.length, right.length, center.length);
  const first = center[0], last = center[n - 1];
  const closed = n > 3 && Math.hypot(first[0] - last[0], first[1] - last[1]) < 30;
  const h = smooth(heightsFrom(center.slice(0, n), p), 3, closed);
  const positions = new Float32Array(n * 6);
  let minY = Infinity;
  for (let i = 0; i < n; i++) {
    const y = h[i] - RIDE_HEIGHT;
    minY = Math.min(minY, y);
    positions.set([left[i][0], y, left[i][1], right[i][0], y, right[i][1]], i * 6);
  }
  const segs = closed ? n : n - 1;
  const index = new Uint32Array(Math.max(0, segs) * 6);
  for (let i = 0; i < segs; i++) {
    const a = i * 2, b = ((i + 1) % n) * 2;
    index.set([a, a + 1, b, a + 1, b + 1, b], i * 6);
  }
  return { positions, index, closed, minY: Number.isFinite(minY) ? minY : 0, center: center.slice(0, n).map(([x, z], i) => [x, h[i] - RIDE_HEIGHT, z]) };
}

/**
 * Edges from the lap itself when the track has none: its path every ~4 m,
 * `half` metres either side.
 */
export function edgesFromPath(p: Pose, half = 6): { left: [number, number][]; right: [number, number][]; center: [number, number][] } {
  const left: [number, number][] = [], right: [number, number][] = [], center: [number, number][] = [];
  let lx = NaN, lz = NaN;
  for (let i = 0; i < p.n; i++) {
    if (Number.isFinite(lx) && Math.hypot(p.x[i] - lx, p.z[i] - lz) < 4) continue;
    lx = p.x[i]; lz = p.z[i];
    center.push([lx, lz]);
  }
  for (let i = 0; i < center.length; i++) {
    const a = center[Math.max(0, i - 1)], b = center[Math.min(center.length - 1, i + 1)];
    const fx = b[0] - a[0], fz = b[1] - a[1], h = Math.hypot(fx, fz) || 1;
    const lxv = fz / h, lzv = -fx / h; // driver's left
    left.push([center[i][0] + lxv * half, center[i][1] + lzv * half]);
    right.push([center[i][0] - lxv * half, center[i][1] - lzv * half]);
  }
  return { left, right, center };
}

/** "1:23.456" for lap time in ms. */
export function fmtT(ms: number): string {
  const m = Math.floor(Math.max(0, ms) / 60000);
  const s = (Math.max(0, ms) % 60000) / 1000;
  return `${m}:${s.toFixed(1).padStart(4, '0')}`;
}
