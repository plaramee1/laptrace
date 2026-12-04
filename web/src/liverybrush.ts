// Livery editor, phase 4 (docs/livery-editor.md): the free-hand brush,
// painted on the 3D car. A stroke is kept as its dabs — points on the car
// with their normals — not as pixels, so it is its own layer that undo,
// saving and reopening carry, and it is painted by distance on the car: a
// stroke over a UV seam carries on over the next island, as decals do.
// Symmetric strokes are also painted mirrored across the car's centre plane.
//
// Each dab colours the paint texels whose car point is within its radius
// and whose surface faces the same way (not the panel behind). Texels are
// found through a grid of the paint triangles, and only the part of each
// triangle the dab can reach is visited. Tested in liverybrush.test.ts.

import { rgb, type MeshPart, type Stroke } from './liverymodel';

const CELL = 0.1; // grid cell, metres
const key = (i: number, j: number, k: number) => ((i + 1024) * 2048 + (j + 1024)) * 2048 + (k + 1024);
const smooth = (a: number, b: number, x: number) => { const t = Math.max(0, Math.min(1, (x - a) / (b - a))); return t * t * (3 - 2 * t); };

/** One dab: a point on the car and the surface's normal there. */
export type Dab = [number, number, number, number, number, number];

/** The paint triangles, ready for dabs on a W x H texture. */
export class BrushIndex {
  /** Per triangle: corner positions (9), normals (9), texel coordinates (6), texels per metre along x and y (6). */
  readonly pos: Float32Array; readonly nrm: Float32Array; readonly px: Float32Array; readonly grad: Float32Array;
  readonly count: number;
  private grid = new Map<number, number[]>();
  private seen: Uint32Array;
  private stamp = 0;
  /** `cx`: the car's centre plane (x), for symmetric strokes. */
  constructor(parts: MeshPart[], readonly W: number, readonly H: number, readonly cx = 0) {
    let n = 0;
    for (const m of parts) n += Math.floor(m.idx.length / 3);
    this.pos = new Float32Array(n * 9);
    this.nrm = new Float32Array(n * 9);
    this.px = new Float32Array(n * 6);
    this.grad = new Float32Array(n * 6);
    let t = 0;
    for (const m of parts) {
      for (let q = 0; q + 2 < m.idx.length; q += 3, t++) {
        for (let c = 0; c < 3; c++) {
          const i = m.idx[q + c];
          for (let a = 0; a < 3; a++) { this.pos[t * 9 + c * 3 + a] = m.pos[i * 3 + a]; this.nrm[t * 9 + c * 3 + a] = m.nrm[i * 3 + a]; }
          this.px[t * 6 + c * 2] = m.uv[i * 2] * W;
          this.px[t * 6 + c * 2 + 1] = m.uv[i * 2 + 1] * H;
        }
        this.gradient(t);
        this.insert(t);
      }
    }
    this.count = t;
    this.seen = new Uint32Array(t);
  }

  /** How texel x and y change per metre on triangle t (zero when it is degenerate). */
  private gradient(t: number) {
    const P = this.pos, X = this.px, o = t * 9, u = t * 6;
    const e1 = [P[o + 3] - P[o], P[o + 4] - P[o + 1], P[o + 5] - P[o + 2]];
    const e2 = [P[o + 6] - P[o], P[o + 7] - P[o + 1], P[o + 8] - P[o + 2]];
    const g11 = e1[0] * e1[0] + e1[1] * e1[1] + e1[2] * e1[2], g12 = e1[0] * e2[0] + e1[1] * e2[1] + e1[2] * e2[2], g22 = e2[0] * e2[0] + e2[1] * e2[1] + e2[2] * e2[2];
    const det = g11 * g22 - g12 * g12;
    if (Math.abs(det) < 1e-18) return;
    // a point P = A + a e1 + b e2: a and b as linear functions of P - A
    const ga = [0, 1, 2].map((k) => (e1[k] * g22 - e2[k] * g12) / det), gb = [0, 1, 2].map((k) => (e2[k] * g11 - e1[k] * g12) / det);
    const dx1 = X[u + 2] - X[u], dx2 = X[u + 4] - X[u], dy1 = X[u + 3] - X[u + 1], dy2 = X[u + 5] - X[u + 1];
    for (let k = 0; k < 3; k++) {
      this.grad[u + k] = ga[k] * dx1 + gb[k] * dx2;
      this.grad[u + 3 + k] = ga[k] * dy1 + gb[k] * dy2;
    }
  }

  private insert(t: number) {
    const P = this.pos, o = t * 9;
    const lo = [0, 1, 2].map((a) => Math.floor(Math.min(P[o + a], P[o + 3 + a], P[o + 6 + a]) / CELL));
    const hi = [0, 1, 2].map((a) => Math.floor(Math.max(P[o + a], P[o + 3 + a], P[o + 6 + a]) / CELL));
    for (let i = lo[0]; i <= hi[0]; i++) for (let j = lo[1]; j <= hi[1]; j++) for (let k = lo[2]; k <= hi[2]; k++) {
      const c = key(i, j, k);
      const list = this.grid.get(c);
      if (list) list.push(t); else this.grid.set(c, [t]);
    }
  }

  /** The triangles near a sphere, each once. */
  near(x: number, y: number, z: number, r: number): number[] {
    this.stamp++;
    if (this.stamp === 0xffffffff) { this.seen.fill(0); this.stamp = 1; }
    const out: number[] = [];
    const lo = [x - r, y - r, z - r].map((v) => Math.floor(v / CELL)), hi = [x + r, y + r, z + r].map((v) => Math.floor(v / CELL));
    for (let i = lo[0]; i <= hi[0]; i++) for (let j = lo[1]; j <= hi[1]; j++) for (let k = lo[2]; k <= hi[2]; k++) {
      const list = this.grid.get(key(i, j, k));
      if (!list) continue;
      for (const t of list) if (this.seen[t] !== this.stamp) { this.seen[t] = this.stamp; out.push(t); }
    }
    return out;
  }

  /**
   * Paint one dab into `cov` (0..255 per texel, the stroke's own coverage,
   * kept at the max of its dabs). Texels whose coverage rose are pushed to
   * `changed`.
   */
  dab(d: Dab, r: number, hard: number, cov: Uint8Array, changed: number[]) {
    const [cx, cy, cz] = d;
    const nl = Math.hypot(d[3], d[4], d[5]) || 1;
    const [nx, ny, nz] = [d[3] / nl, d[4] / nl, d[5] / nl];
    const inner = Math.min(0.98, Math.max(0, hard)) * r;
    const { W, H, pos: P, nrm: N, px: X, grad: G } = this;
    for (const t of this.near(cx, cy, cz, r)) {
      const o = t * 9, u = t * 6;
      // only the part of the triangle the dab can reach: around the dab's centre on its plane
      const gxl = Math.hypot(G[u], G[u + 1], G[u + 2]), gyl = Math.hypot(G[u + 3], G[u + 4], G[u + 5]);
      if (!gxl && !gyl) continue;
      const dx = cx - P[o], dy = cy - P[o + 1], dz = cz - P[o + 2];
      const qx = X[u] + G[u] * dx + G[u + 1] * dy + G[u + 2] * dz, qy = X[u + 1] + G[u + 3] * dx + G[u + 4] * dy + G[u + 5] * dz;
      const x0 = Math.max(0, Math.floor(Math.max(Math.min(X[u], X[u + 2], X[u + 4]), qx - r * gxl)));
      const x1 = Math.min(W - 1, Math.ceil(Math.min(Math.max(X[u], X[u + 2], X[u + 4]), qx + r * gxl)));
      const y0 = Math.max(0, Math.floor(Math.max(Math.min(X[u + 1], X[u + 3], X[u + 5]), qy - r * gyl)));
      const y1 = Math.min(H - 1, Math.ceil(Math.min(Math.max(X[u + 1], X[u + 3], X[u + 5]), qy + r * gyl)));
      if (x0 > x1 || y0 > y1) continue;
      const [ax, ay, bx, by, ccx, ccy] = [X[u], X[u + 1], X[u + 2], X[u + 3], X[u + 4], X[u + 5]];
      const den = (by - ccy) * (ax - ccx) + (ccx - bx) * (ay - ccy);
      if (Math.abs(den) < 1e-12) continue;
      for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) {
        const sx = x + 0.5, sy = y + 0.5;
        const b0 = ((by - ccy) * (sx - ccx) + (ccx - bx) * (sy - ccy)) / den;
        const b1 = ((ccy - ay) * (sx - ccx) + (ax - ccx) * (sy - ccy)) / den;
        const b2 = 1 - b0 - b1;
        if (b0 < -1e-6 || b1 < -1e-6 || b2 < -1e-6) continue;
        const px = P[o] * b0 + P[o + 3] * b1 + P[o + 6] * b2 - cx;
        const py = P[o + 1] * b0 + P[o + 4] * b1 + P[o + 7] * b2 - cy;
        const pz = P[o + 2] * b0 + P[o + 5] * b1 + P[o + 8] * b2 - cz;
        const dd = Math.sqrt(px * px + py * py + pz * pz);
        if (dd >= r) continue;
        const mx = N[o] * b0 + N[o + 3] * b1 + N[o + 6] * b2, my = N[o + 1] * b0 + N[o + 4] * b1 + N[o + 7] * b2, mz = N[o + 2] * b0 + N[o + 5] * b1 + N[o + 8] * b2;
        const ml = Math.hypot(mx, my, mz) || 1;
        const k = (1 - smooth(inner, r, dd)) * smooth(0.2, 0.45, (mx * nx + my * ny + mz * nz) / ml);
        const c = Math.round(k * 255);
        const i = y * W + x;
        if (c > cov[i]) { cov[i] = c; changed.push(i); }
      }
    }
  }

  /** A stroke's dabs into `cov`, mirrored too when it is symmetric. */
  stroke(s: Stroke, cov: Uint8Array, changed: number[], from = 0) {
    for (let i = from * 6; i + 5 < s.p.length; i += 6) {
      const d = s.p.slice(i, i + 6) as Dab;
      this.dab(d, s.r, s.h, cov, changed);
      if (s.s) this.dab(mirrorDab(d, this.cx), s.r, s.h, cov, changed);
    }
  }
}

/** A dab mirrored across the car's centre plane x = cx. */
export const mirrorDab = (d: Dab, cx: number): Dab => [2 * cx - d[0], d[1], d[2], -d[3], d[4], d[5]];

/**
 * Texel `i` of `out` (RGBA): the stroke at coverage `cov` over `under`'s
 * texel — paint over it, or (an eraser) take it away.
 */
export function blendTexel(out: Uint8ClampedArray, under: Uint8ClampedArray, i: number, cov: number, s: Stroke, color: [number, number, number]) {
  const o = i * 4, a = cov / 255, da = under[o + 3] / 255;
  if (s.e) {
    out[o] = under[o]; out[o + 1] = under[o + 1]; out[o + 2] = under[o + 2];
    out[o + 3] = Math.round(under[o + 3] * (1 - a));
    return;
  }
  const oa = a + da * (1 - a);
  if (oa <= 0) { out[o + 3] = 0; return; }
  for (let c = 0; c < 3; c++) out[o + c] = Math.round((color[c] * 255 * a + under[o + c] * da * (1 - a)) / oa);
  out[o + 3] = Math.round(oa * 255);
}

/** Every stroke of a brush layer painted into `rgba` (W x H, cleared first). */
export function rasterStrokes(ix: BrushIndex, strokes: Stroke[], rgba: Uint8ClampedArray, cov: Uint8Array = new Uint8Array(ix.W * ix.H)) {
  rgba.fill(0);
  for (const s of strokes) {
    const changed: number[] = [];
    ix.stroke(s, cov, changed);
    const color = rgb(s.c);
    for (const i of changed) {
      if (!cov[i]) continue; // done already
      blendTexel(rgba, rgba, i, cov[i], s, color);
      cov[i] = 0;
    }
  }
}

/** Dabs from `a` to `b` every `step` metres, b included (a gap over `jump` starts afresh). */
export function dabsBetween(a: Dab | null, b: Dab, step: number, jump = 0.5): Dab[] {
  if (!a) return [b];
  const d = Math.hypot(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
  if (d > jump || d < step) return d < step ? [] : [b];
  const n = Math.ceil(d / step);
  const out: Dab[] = [];
  for (let k = 1; k <= n; k++) {
    const t = k / n;
    out.push(a.map((v, i) => v + (b[i] - v) * t) as Dab);
  }
  return out;
}

/** A dab rounded for storing: 0.1 mm, normals to 3 places. */
export const roundDab = (d: Dab): Dab => d.map((v, i) => (i < 3 ? Math.round(v * 1e4) / 1e4 : Math.round(v * 1e3) / 1e3)) as Dab;
