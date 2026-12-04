// 3D replay (#308): the world around the road — sky dome with a soft sun,
// asphalt and grass textures, white edge lines, a worn-grass verge, red-white
// kerbs and gravel at the corners (from the track's corner list), and low
// hills on the horizon for depth. All generated here; no image files.
//
// The geometry helpers are pure (positions in, arrays out) and unit-tested;
// the three.js objects are built by `world()`.

import {
  BackSide, BufferAttribute, BufferGeometry, CanvasTexture, Color, DoubleSide, Group, Mesh, MeshBasicMaterial,
  MeshLambertMaterial, RepeatWrapping, SphereGeometry, SRGBColorSpace, Vector3,
} from 'three';
import type { Ribbon } from './replay3dpose';

type P3 = [number, number, number];

/** A corner as the server lists it: lap fractions, and the side it turns to. */
export interface CornerIn {
  apex: number;
  start: number;
  end: number;
  dir?: 'L' | 'R' | '' | undefined;
}

/** Light comes from here (unit vector toward the sun). */
export const SUN_DIR = new Vector3(0.5, 0.62, 0.42).normalize();
export const HORIZON = 0xc9d9e6;
const ZENITH = 0x3f78b8;

/** The road's two edges (driver's left, right) and centre, as xyz points. */
export function edgesOf(road: Ribbon): { left: P3[]; right: P3[]; center: P3[] } {
  const n = road.positions.length / 6;
  const left: P3[] = [], right: P3[] = [];
  for (let i = 0; i < n; i++) {
    const k = i * 6, p = road.positions;
    left.push([p[k], p[k + 1], p[k + 2]]);
    right.push([p[k + 3], p[k + 4], p[k + 5]]);
  }
  return { left, right, center: road.center };
}

/** Cumulative distance along a polyline (xz). */
export function cumDist(pts: P3[]): Float32Array {
  const d = new Float32Array(pts.length);
  for (let i = 1; i < pts.length; i++) d[i] = d[i - 1] + Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][2] - pts[i - 1][2]);
  return d;
}

/** Index of the point nearest (x, z). */
export function nearest(pts: P3[], x: number, z: number): number {
  let best = Infinity, bi = 0;
  pts.forEach((p, i) => {
    const d = (p[0] - x) ** 2 + (p[2] - z) ** 2;
    if (d < best) { best = d; bi = i; }
  });
  return bi;
}

/** Index along `d` (cumulative distances) `m` metres from `i` (negative = back), wrapping when closed. */
export function stepBy(d: Float32Array, i: number, m: number, closed: boolean): number {
  const n = d.length, len = d[n - 1];
  let target = d[i] + m;
  if (closed && len > 0) target = ((target % len) + len) % len;
  else target = Math.max(0, Math.min(len, target));
  let lo = 0, hi = n - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (d[mid] <= target) lo = mid;
    else hi = mid;
  }
  return target - d[lo] < d[hi] - target ? lo : hi;
}

/** Turn direction from the centre line around `i`: 'L' when the heading swings to the driver's left. */
export function turnAt(c: P3[], i: number, closed: boolean, span = 6): 'L' | 'R' {
  const n = c.length;
  const at = (k: number) => c[closed ? ((k % n) + n) % n : Math.max(0, Math.min(n - 1, k))];
  const a = at(i - span), b = at(i), e = at(i + span);
  const h1 = Math.atan2(b[0] - a[0], b[2] - a[2]), h2 = Math.atan2(e[0] - b[0], e[2] - b[2]);
  // yaw = atan2(fx, fz) grows as the heading swings to the driver's left (replay3dpose.ts)
  return Math.atan2(Math.sin(h2 - h1), Math.cos(h2 - h1)) >= 0 ? 'L' : 'R';
}

export interface Span {
  side: 'L' | 'R';
  /** Centre-line indices, from → to along the lap. */
  from: number;
  to: number;
}

export interface CornerMarks {
  kerbs: Span[];
  gravel: Span[];
}

/** Lap fraction → centre-line index, through the lap's own path (its distance fraction). */
export type FracToIndex = (f: number) => number;

/** A corner placed on the centre line: apex and end indices, and the side it turns to. */
export interface CornerAt {
  ia: number;
  ie: number;
  dir?: 'L' | 'R' | '';
}

/** The server's corners on the centre line. */
export function cornersAt(corners: CornerIn[], toIdx: FracToIndex): CornerAt[] {
  return corners.map((c) => ({ ia: toIdx(c.apex), ie: toIdx(c.end > c.apex ? c.end : c.apex), dir: c.dir || '' }));
}

/**
 * Where the kerbs and gravel go: an inside kerb around each apex, an outside
 * kerb where the corner lets go, and gravel on the outside from the apex out.
 */
export function cornerMarks(center: P3[], closed: boolean, corners: CornerAt[]): CornerMarks {
  const d = cumDist(center);
  const kerbs: Span[] = [], gravel: Span[] = [];
  if (center.length < 4) return { kerbs, gravel };
  for (const { ia, ie, dir } of corners) {
    const inside = dir === 'L' || dir === 'R' ? dir : turnAt(center, ia, closed);
    const outside = inside === 'L' ? 'R' : 'L';
    kerbs.push({ side: inside, from: stepBy(d, ia, -16, closed), to: stepBy(d, ia, 16, closed) });
    const exit = Math.max(30, Math.min(120, spanM(d, ia, ie, closed)));
    kerbs.push({ side: outside, from: stepBy(d, ia, exit - 22, closed), to: stepBy(d, ia, exit + 8, closed) });
    gravel.push({ side: outside, from: stepBy(d, ia, -12, closed), to: stepBy(d, ia, exit + 25, closed) });
  }
  return { kerbs, gravel };
}

/** Metres from index a forward to b. */
function spanM(d: Float32Array, a: number, b: number, closed: boolean): number {
  const len = d[d.length - 1];
  const m = d[b] - d[a];
  return m >= 0 ? m : closed ? m + len : 0;
}

/**
 * A band beside one edge between centre indices `from` and `to` (wrapping when
 * closed): `d0`..`d1` metres outward from the edge (negative = onto the road),
 * resampled every `step` m so stripes have an even length. Returns per quad
 * corner positions (non-indexed triangles) and the quad number of each vertex.
 */
export function band(edge: P3[], other: P3[], span: { from: number; to: number }, closed: boolean, d0: number, d1: number, step: number, lift = 0) {
  const n = edge.length;
  // closed with from === to: once all the way round
  const count = closed ? ((span.to - span.from + n) % n || n) : Math.max(0, span.to - span.from);
  // the edge's points over the span, with outward unit vectors
  const pts: { p: P3; o: [number, number] }[] = [];
  for (let s = 0; s <= count; s++) {
    const i = (span.from + s) % n;
    const ox = edge[i][0] - other[i][0], oz = edge[i][2] - other[i][2], h = Math.hypot(ox, oz) || 1;
    pts.push({ p: edge[i], o: [ox / h, oz / h] });
  }
  const pos: number[] = [], quad: number[] = [];
  if (pts.length < 2) return { pos: new Float32Array(0), quad: new Uint16Array(0) };
  // resample every `step` metres
  const rs: { p: P3; o: [number, number] }[] = [pts[0]];
  let carry = 0;
  for (let k = 1; k < pts.length; k++) {
    const a = pts[k - 1], b = pts[k];
    const seg = Math.hypot(b.p[0] - a.p[0], b.p[2] - a.p[2]);
    let t = step - carry;
    while (t <= seg) {
      const u = t / seg;
      const ox = a.o[0] + (b.o[0] - a.o[0]) * u, oz = a.o[1] + (b.o[1] - a.o[1]) * u, h = Math.hypot(ox, oz) || 1;
      rs.push({ p: [a.p[0] + (b.p[0] - a.p[0]) * u, a.p[1] + (b.p[1] - a.p[1]) * u, a.p[2] + (b.p[2] - a.p[2]) * u], o: [ox / h, oz / h] });
      t += step;
    }
    carry = seg - (t - step);
  }
  const corner = (r: { p: P3; o: [number, number] }, dd: number): P3 => [r.p[0] + r.o[0] * dd, r.p[1] + lift, r.p[2] + r.o[1] * dd];
  for (let k = 0; k < rs.length - 1; k++) {
    const a0 = corner(rs[k], d0), a1 = corner(rs[k], d1), b0 = corner(rs[k + 1], d0), b1 = corner(rs[k + 1], d1);
    pos.push(...a0, ...a1, ...b0, ...a1, ...b1, ...b0);
    for (let j = 0; j < 6; j++) quad.push(k);
  }
  return { pos: new Float32Array(pos), quad: Uint16Array.from(quad) };
}

/** Road texture coordinates: u across in metres / tile, v along in metres / tile. */
export function roadUVs(road: Ribbon, tile: number): Float32Array {
  const { left, right } = edgesOf(road);
  const mid: P3[] = left.map((l, i) => [(l[0] + right[i][0]) / 2, 0, (l[2] + right[i][2]) / 2]);
  const d = cumDist(mid);
  const uv = new Float32Array(left.length * 4);
  left.forEach((l, i) => {
    const w = Math.hypot(l[0] - right[i][0], l[2] - right[i][2]);
    uv.set([0, d[i] / tile, w / tile, d[i] / tile], i * 4);
  });
  return uv;
}

/** Deterministic pseudo-random in [0, 1). */
function rnd(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

/** Noise texture: `base` colour speckled ±`amp`, with a few larger blotches. */
function noiseTex(base: [number, number, number], amp: number, blotch: number, seed: number, size = 256): CanvasTexture {
  const cv = document.createElement('canvas');
  cv.width = cv.height = size;
  const g = cv.getContext('2d')!;
  const img = g.createImageData(size, size);
  const r = rnd(seed);
  for (let i = 0; i < size * size; i++) {
    const v = (r() - 0.5) * 2 * amp;
    img.data[i * 4] = base[0] + v;
    img.data[i * 4 + 1] = base[1] + v;
    img.data[i * 4 + 2] = base[2] + v * 0.8;
    img.data[i * 4 + 3] = 255;
  }
  g.putImageData(img, 0, 0);
  for (let k = 0; k < 40; k++) {
    const x = r() * size, y = r() * size, rad = 8 + r() * 30;
    const gr = g.createRadialGradient(x, y, 0, x, y, rad);
    const dark = r() < 0.5;
    gr.addColorStop(0, `rgba(${dark ? '0,0,0' : '255,255,230'},${blotch})`);
    gr.addColorStop(1, 'rgba(0,0,0,0)');
    g.fillStyle = gr;
    // draw wrapped so the tile repeats without seams
    for (const dx of [-size, 0, size]) for (const dy of [-size, 0, size]) {
      g.save();
      g.translate(dx, dy);
      g.fillRect(x - rad, y - rad, rad * 2, rad * 2);
      g.restore();
    }
  }
  const t = new CanvasTexture(cv);
  t.wrapS = t.wrapT = RepeatWrapping;
  t.colorSpace = SRGBColorSpace;
  t.anisotropy = 8;
  return t;
}

/** Sky dome: horizon haze to a blue zenith, warmer around the sun. Follows the camera. */
export function skyDome(radius: number): Mesh {
  const geo = new SphereGeometry(radius, 32, 16);
  const pos = geo.attributes.position;
  const col = new Float32Array(pos.count * 3);
  const hz = new Color(HORIZON), zn = new Color(ZENITH), sunC = new Color(0xfff3d6), ground = new Color(0x9aa89a);
  const c = new Color(), v = new Vector3();
  for (let i = 0; i < pos.count; i++) {
    v.fromBufferAttribute(pos, i).normalize();
    if (v.y >= 0) c.copy(hz).lerp(zn, Math.pow(v.y, 0.55));
    else c.copy(hz).lerp(ground, Math.min(1, -v.y * 4));
    const s = Math.max(0, v.dot(SUN_DIR));
    c.lerp(sunC, Math.pow(s, 12) * 0.85 + Math.pow(s, 3) * 0.12);
    col.set([c.r, c.g, c.b], i * 3);
  }
  geo.setAttribute('color', new BufferAttribute(col, 3));
  const m = new Mesh(geo, new MeshBasicMaterial({ vertexColors: true, side: BackSide, fog: false, depthWrite: false, depthTest: false }));
  m.renderOrder = -10;
  m.frustumCulled = false;
  return m;
}

/** Hill heights around the horizon (m) at angle `a`, deterministic. */
export function hillHeight(a: number): number {
  return Math.max(8, 38 + 26 * Math.sin(3 * a + 1.1) + 18 * Math.sin(7 * a + 2.3) + 9 * Math.sin(13 * a + 0.4) + 5 * Math.sin(29 * a));
}

/** A ring of low hills `r` metres around (cx, cz), base at `y0`. */
export function hills(cx: number, cz: number, r: number, y0: number): Mesh {
  const N = 180;
  const rows: [number, number, number][] = [[0, 0, 0.0], [140, 1, 0.55], [420, 0.62, 1]]; // [radial offset, height factor, colour mix]
  const pos: number[] = [], col: number[] = [], idx: number[] = [];
  const near = new Color(0x4d6a45), far = new Color(0x7d93a0), c = new Color();
  for (let i = 0; i <= N; i++) {
    const a = (i / N) * Math.PI * 2, h = hillHeight(a);
    for (const [dr, hf, mix] of rows) {
      const rr = r + dr;
      pos.push(cx + Math.cos(a) * rr, y0 + h * hf, cz + Math.sin(a) * rr);
      c.copy(near).lerp(far, mix);
      col.push(c.r, c.g, c.b);
    }
  }
  const R = rows.length;
  for (let i = 0; i < N; i++) for (let j = 0; j < R - 1; j++) {
    const a = i * R + j, b = a + R;
    idx.push(a, a + 1, b, a + 1, b + 1, b);
  }
  const geo = new BufferGeometry();
  geo.setAttribute('position', new BufferAttribute(new Float32Array(pos), 3));
  geo.setAttribute('color', new BufferAttribute(new Float32Array(col), 3));
  geo.setIndex(idx);
  geo.computeVertexNormals();
  return new Mesh(geo, new MeshLambertMaterial({ vertexColors: true, side: DoubleSide }));
}

const overlay = (over: number) => ({ polygonOffset: true, polygonOffsetFactor: -over, polygonOffsetUnits: -over, side: DoubleSide });

function bandMesh(b: { pos: Float32Array }, mat: MeshLambertMaterial | MeshBasicMaterial, colors?: Float32Array, itemSize = 3): Mesh | null {
  if (!b.pos.length) return null;
  const g = new BufferGeometry();
  g.setAttribute('position', new BufferAttribute(b.pos, 3));
  if (colors) g.setAttribute('color', new BufferAttribute(colors, itemSize));
  g.computeVertexNormals();
  return new Mesh(g, mat);
}

export interface World {
  group: Group;
  sky: Mesh;
  roadTex: CanvasTexture;
  grassTex: CanvasTexture;
  /** Fog far distance and camera far plane that keep the hills in view. */
  fogFar: number;
  camFar: number;
}

/**
 * The dressing around `road`: edge lines, verges, kerbs, gravel, hills. `corners` may be
 * empty (no corner list): kerbs then go at the centre line's sharpest bends.
 */
export function world(road: Ribbon, corners: CornerIn[], toIdx: FracToIndex): World {
  const group = new Group();
  const { left, right, center } = edgesOf(road);
  const closed = road.closed;
  const n = left.length;
  const side = (s: 'L' | 'R') => (s === 'L' ? [left, right] : [right, left]);

  // white edge lines just inside the road, worn-grass verge fading outward
  const lineMat = new MeshBasicMaterial({ color: 0xf2f2ee, ...overlay(3) });
  const vergeMat = new MeshLambertMaterial({ vertexColors: true, transparent: true, depthWrite: false, ...overlay(1) });
  for (const s of ['L', 'R'] as const) {
    const [e, o] = side(s);
    const full = closed ? { from: 0, to: 0 } : { from: 0, to: n - 1 };
    const lm = bandMesh(band(e, o, full, closed, -0.45, -0.2, 3, 0.01), lineMat);
    if (lm) group.add(lm);
    const verge = band(e, o, full, closed, 0, 5, 4, -0.01);
    const vc = new Float32Array((verge.pos.length / 3) * 4);
    const c0 = new Color(0x7c8a55), c1 = new Color(0x5a7140);
    for (let v = 0; v < verge.pos.length / 3; v++) {
      // even vertices of each quad corner pair sit on the edge (d0), odd outward (d1): triangles a0 a1 b0 a1 b1 b0
      const outer = [1, 3, 4].includes(v % 6);
      const c = outer ? c1 : c0;
      vc.set([c.r, c.g, c.b, outer ? 0 : 0.85], v * 4);
    }
    const vm = bandMesh(verge, vergeMat, vc, 4);
    if (vm) { vm.receiveShadow = true; group.add(vm); }
  }

  // kerbs and gravel at the corners
  const at = corners.length ? cornersAt(corners, toIdx) : sharpBends(center, closed).map((i) => ({ ia: i, ie: i }));
  const marks = cornerMarks(center, closed, at);
  const kerbMat = new MeshLambertMaterial({ vertexColors: true, ...overlay(4) });
  const red = new Color(0xd8262c), white = new Color(0xf4f2ee);
  for (const k of marks.kerbs) {
    const [e, o] = side(k.side);
    const b = band(e, o, k, closed, -0.25, 1.1, 1.4, 0.04);
    const cols = new Float32Array(b.pos.length);
    for (let v = 0; v < b.quad.length; v++) {
      const c = b.quad[v] % 2 ? white : red;
      cols.set([c.r, c.g, c.b], v * 3);
    }
    const m = bandMesh(b, kerbMat, cols);
    if (m) { m.receiveShadow = true; group.add(m); }
  }
  const gravelTex = noiseTex([196, 178, 140], 26, 0.12, 7, 128);
  gravelTex.repeat.set(1 / 6, 1 / 6);
  const gravelMat = new MeshLambertMaterial({ color: 0xffffff, map: gravelTex, ...overlay(2) });
  for (const g of marks.gravel) {
    const [e, o] = side(g.side);
    const b = band(e, o, g, closed, 3.5, 13, 3, -0.02);
    if (!b.pos.length) continue;
    // world-space uv so the gravel grain is even
    const uv = new Float32Array((b.pos.length / 3) * 2);
    for (let v = 0; v < b.pos.length / 3; v++) uv.set([b.pos[v * 3], b.pos[v * 3 + 2]], v * 2);
    const m = bandMesh(b, gravelMat);
    if (m) { m.geometry.setAttribute('uv', new BufferAttribute(uv, 2)); m.receiveShadow = true; group.add(m); }
  }

  // hills: a ring beyond the track's extent
  let minX = Infinity, maxX = -Infinity, minZ = Infinity, maxZ = -Infinity;
  for (const p of center) { minX = Math.min(minX, p[0]); maxX = Math.max(maxX, p[0]); minZ = Math.min(minZ, p[2]); maxZ = Math.max(maxZ, p[2]); }
  const cx = (minX + maxX) / 2, cz = (minZ + maxZ) / 2;
  const half = Math.max(200, Math.hypot(maxX - minX, maxZ - minZ) / 2);
  const r = half + 700;
  group.add(hills(cx, cz, r, road.minY - 3));

  const roadTex = noiseTex([92, 93, 97], 22, 0.08, 3);
  const grassTex = noiseTex([86, 112, 62], 18, 0.09, 5);
  return { group, sky: skyDome(1), roadTex, grassTex, fogFar: r + half + 600, camFar: r + half * 2 + 1200 };
}

/** Centre-line indices of the sharpest bends (heading change over ±15 m above 25°), at least 80 m apart. */
export function sharpBends(center: P3[], closed: boolean): number[] {
  const d = cumDist(center);
  const n = center.length;
  if (n < 6) return [];
  const turn = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const a = center[stepBy(d, i, -15, closed)], b = center[i], c = center[stepBy(d, i, 15, closed)];
    if (Math.hypot(b[0] - a[0], b[2] - a[2]) < 8 || Math.hypot(c[0] - b[0], c[2] - b[2]) < 8) continue; // at an open end
    const h1 = Math.atan2(b[0] - a[0], b[2] - a[2]), h2 = Math.atan2(c[0] - b[0], c[2] - b[2]);
    turn[i] = Math.abs(Math.atan2(Math.sin(h2 - h1), Math.cos(h2 - h1)));
  }
  const order = [...turn.keys()].filter((i) => turn[i] > (25 * Math.PI) / 180).sort((a, b) => turn[b] - turn[a]);
  const out: number[] = [];
  for (const i of order) {
    if (out.every((j) => {
      const m = Math.abs(d[i] - d[j]);
      return Math.min(m, closed ? d[n - 1] - m : m) > 80;
    })) out.push(i);
  }
  return out.sort((a, b) => a - b);
}
