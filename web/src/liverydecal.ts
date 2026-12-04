// Livery editor (docs/livery-editor.md): decals painted in the car's own
// space, so one placed across a UV seam carries on over the next island.
//
// A decal (shape, number, text, picture) is still placed and edited in
// texture space. To paint it, the texture point under its centre is found on
// the model: that triangle gives the decal a plane on the car (a point, a
// normal and how texture u/v run in metres). Every paint triangle is then
// coloured by where it is on the car, projected onto that plane: the MX-5's
// bonnet, two islands in the texture, gets the whole "LAPTRACE" across both.
// Surfaces facing away or far off the plane are left alone.
//
// livery3d.ts runs this on the GPU; `projectDecalCpu` is the same maths on
// the CPU (tests, and the reference for the shader). `bleedMap` lists the
// texels just outside the islands and the island texel each copies, so
// filtering at a seam never pulls in the background.

import { toLocal, type Layer, type MeshPart } from './liverymodel';

export type V3 = [number, number, number];
const sub = (a: V3, b: V3): V3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const add = (a: V3, b: V3): V3 => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const mul = (a: V3, k: number): V3 => [a[0] * k, a[1] * k, a[2] * k];
const dot = (a: V3, b: V3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: V3, b: V3): V3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const norm = (a: V3): V3 => { const l = Math.hypot(...a); return l > 1e-12 ? mul(a, 1 / l) : [0, 0, 0]; };
const smooth = (a: number, b: number, x: number) => { const t = Math.max(0, Math.min(1, (x - a) / (b - a))); return t * t * (3 - 2 * t); };

/** A decal's plane on the car. */
export interface DecalFrame {
  /** The car point under the decal's centre. */
  a: V3;
  /** The surface's normal there. */
  n: V3;
  /** Texture u and v per metre: du = mu . (X - a), dv = mv . (X - a). */
  mu: V3; mv: V3;
  /** How far off the plane (m) a surface may be and still get the decal. */
  depth: number;
}

/** The decal picture covers its box times this (text outlines reach past the box). */
export const decalExt = (l: Layer) => (l.kind === 'text' || (l.kind === 'number' && !l.plate) ? 1 + 4 * Math.max(0.05, l.outline ?? 0) : 1);

/** Whether a layer is painted through the car (a decal) rather than drawn flat in the texture. */
export const isDecal = (l: Layer) => (l.kind === 'rect' || l.kind === 'circle' || l.kind === 'number' || l.kind === 'text' || l.kind === 'image') && !l.sheet;

/** What a decal's projected pixels depend on. */
export const decalKey = (l: Layer, w: number, h: number) =>
  JSON.stringify([l.kind, l.color, l.color2, l.x, l.y, l.w, l.h, l.rot, l.flip, l.text, l.outline, l.round, l.img, w, h, l.pair, l.plate, l.plateColor, l.classColor, l.font, l.fill]);

/**
 * A decal's frame mirrored across the car's centre plane x = cx: painted
 * from it, the decal lands on the other side as the exact mirror image (the
 * same point of the picture at the mirrored car point). For a 'readable'
 * pair the picture is also flipped, so text reads forwards on both doors.
 */
export function mirrorFrame(f: DecalFrame, cx: number): DecalFrame {
  return { a: [2 * cx - f.a[0], f.a[1], f.a[2]], n: [-f.n[0], f.n[1], f.n[2]], mu: [-f.mu[0], f.mu[1], f.mu[2]], mv: [-f.mv[0], f.mv[1], f.mv[2]], depth: f.depth };
}
/** The layer the twin of a pair is painted as. */
export const twinLayer = (l: Layer): Layer => (l.pair === 'readable' ? { ...l, flip: !l.flip } : l);

/**
 * How far seams bleed (texels): far enough that the game's smaller mip
 * levels (each texel averaging 2, 4, 8 ... of the full size) still find
 * island colour, not the background, at an island's edge.
 */
export const bleedRadius = (w: number, h: number) => Math.max(8, Math.min(64, Math.round(Math.max(w, h) / 64)));

const vtx = (m: MeshPart, i: number): { p: V3; n: V3; u: number; v: number } => ({
  p: [m.pos[i * 3], m.pos[i * 3 + 1], m.pos[i * 3 + 2]], n: [m.nrm[i * 3], m.nrm[i * 3 + 1], m.nrm[i * 3 + 2]], u: m.uv[i * 2], v: m.uv[i * 2 + 1],
});

/** The paint triangle under a texture point, or the nearest one within `reach` (texture units). */
export function anchorAt(parts: MeshPart[], u: number, v: number, reach = 0): { part: MeshPart; tri: number } | null {
  let best: { part: MeshPart; tri: number } | null = null, bestD = reach * reach;
  for (const m of parts) {
    for (let t = 0; t + 2 < m.idx.length; t += 3) {
      const [i0, i1, i2] = [m.idx[t], m.idx[t + 1], m.idx[t + 2]];
      const ax = m.uv[i0 * 2], ay = m.uv[i0 * 2 + 1], bx = m.uv[i1 * 2], by = m.uv[i1 * 2 + 1], cx = m.uv[i2 * 2], cy = m.uv[i2 * 2 + 1];
      const d = (by - cy) * (ax - cx) + (cx - bx) * (ay - cy);
      if (Math.abs(d) < 1e-14) continue;
      const w0 = ((by - cy) * (u - cx) + (cx - bx) * (v - cy)) / d, w1 = ((cy - ay) * (u - cx) + (ax - cx) * (v - cy)) / d, w2 = 1 - w0 - w1;
      if (w0 >= -1e-6 && w1 >= -1e-6 && w2 >= -1e-6) return { part: m, tri: t };
      if (reach > 0) {
        const gx = (ax + bx + cx) / 3 - u, gy = (ay + by + cy) / 3 - v;
        const dd = gx * gx + gy * gy;
        if (dd < bestD) { bestD = dd; best = { part: m, tri: t }; }
      }
    }
  }
  return best;
}

/** The plane a decal is painted from, or null when its centre is on no paint triangle. */
export function decalFrame(parts: MeshPart[], l: Layer): DecalFrame | null {
  const hit = anchorAt(parts, l.x, l.y, Math.max(l.w, l.h) / 2);
  if (!hit) return null;
  const m = hit.part;
  const [A, B, C] = [m.idx[hit.tri], m.idx[hit.tri + 1], m.idx[hit.tri + 2]].map((i) => vtx(m, i));
  const e1 = sub(B.p, A.p), e2 = sub(C.p, A.p);
  const d1u = B.u - A.u, d1v = B.v - A.v, d2u = C.u - A.u, d2v = C.v - A.v;
  const det = d1u * d2v - d2u * d1v;
  if (Math.abs(det) < 1e-14) return null;
  // how the car point moves per unit of texture u and v on this triangle
  const dPdu = mul(sub(mul(e1, d2v), mul(e2, d1v)), 1 / det);
  const dPdv = mul(sub(mul(e2, d1u), mul(e1, d2u)), 1 / det);
  const a = add(A.p, add(mul(dPdu, l.x - A.u), mul(dPdv, l.y - A.v)));
  const g11 = dot(dPdu, dPdu), g12 = dot(dPdu, dPdv), g22 = dot(dPdv, dPdv), g = g11 * g22 - g12 * g12;
  if (Math.abs(g) < 1e-18) return null;
  const mu = mul(sub(mul(dPdu, g22), mul(dPdv, g12)), 1 / g);
  const mv = mul(sub(mul(dPdv, g11), mul(dPdu, g12)), 1 / g);
  let n = norm(add(add(A.n, B.n), C.n));
  if (!dot(n, n)) n = norm(cross(dPdu, dPdv));
  const half = 0.5 * Math.hypot(Math.sqrt(g11) * l.w, Math.sqrt(g22) * l.h) * decalExt(l);
  return { a, n, mu, mv, depth: 0.03 + 0.25 * half };
}

/**
 * Where a car point `x` with normal `n` lands in the decal's picture: s, t in
 * 0..1 (left to right, top to bottom) and how much it gets (facing, depth).
 * Null outside the decal. The shader in livery3d.ts is this, line for line.
 */
export function decalAt(f: DecalFrame, l: Layer, aspect: number, x: V3, n: V3): { s: number; t: number; k: number } | null {
  const d = sub(x, f.a);
  const q = toLocal(l, { x: l.x + dot(f.mu, d), y: l.y + dot(f.mv, d) }, aspect);
  const ext = decalExt(l);
  const s = (l.flip ? -q.x : q.x) / (l.w * ext) + 0.5, t = q.y / (l.h * ext) + 0.5;
  if (s < 0 || s > 1 || t < 0 || t > 1) return null;
  const k = smooth(0.2, 0.45, dot(norm(n), f.n)) * (1 - smooth(f.depth * 0.8, f.depth, Math.abs(dot(d, f.n))));
  return k > 0 ? { s, t, k } : null;
}

/** The decal painted into a w x h texture on the CPU (rows from the top): what the GPU pass does. */
export function projectDecalCpu(parts: MeshPart[], f: DecalFrame, l: Layer, w: number, h: number, sample: (s: number, t: number) => [number, number, number, number]): Uint8ClampedArray {
  const out = new Uint8ClampedArray(w * h * 4);
  const aspect = w / h;
  for (const m of parts) {
    for (let t = 0; t + 2 < m.idx.length; t += 3) {
      const V = [m.idx[t], m.idx[t + 1], m.idx[t + 2]].map((i) => vtx(m, i));
      const px = V.map((v) => [v.u * w, v.v * h]);
      const d = (px[1][1] - px[2][1]) * (px[0][0] - px[2][0]) + (px[2][0] - px[1][0]) * (px[0][1] - px[2][1]);
      if (Math.abs(d) < 1e-12) continue;
      const x0 = Math.max(0, Math.floor(Math.min(...px.map((p) => p[0])))), x1 = Math.min(w - 1, Math.ceil(Math.max(...px.map((p) => p[0]))));
      const y0 = Math.max(0, Math.floor(Math.min(...px.map((p) => p[1])))), y1 = Math.min(h - 1, Math.ceil(Math.max(...px.map((p) => p[1]))));
      for (let y = y0; y <= y1; y++) for (let x = x0; x <= x1; x++) {
        const cx = x + 0.5, cy = y + 0.5;
        const b0 = ((px[1][1] - px[2][1]) * (cx - px[2][0]) + (px[2][0] - px[1][0]) * (cy - px[2][1])) / d;
        const b1 = ((px[2][1] - px[0][1]) * (cx - px[2][0]) + (px[0][0] - px[2][0]) * (cy - px[2][1])) / d;
        const b2 = 1 - b0 - b1;
        if (b0 < 0 || b1 < 0 || b2 < 0) continue;
        const P = add(add(mul(V[0].p, b0), mul(V[1].p, b1)), mul(V[2].p, b2));
        const N = add(add(mul(V[0].n, b0), mul(V[1].n, b1)), mul(V[2].n, b2));
        const at = decalAt(f, l, aspect, P, N);
        if (!at) continue;
        const c = sample(at.s, at.t);
        const a = c[3] * at.k;
        const o = (y * w + x) * 4;
        if (a > out[o + 3]) { out[o] = c[0]; out[o + 1] = c[1]; out[o + 2] = c[2]; out[o + 3] = a; }
      }
    }
  }
  return out;
}

/**
 * Seam bleed: for each texel within `r` of an island but outside every one,
 * the island texel to copy (nearest by steps). `cover` is non-zero inside.
 * Returned as pairs [to, from, to, from...].
 */
export function bleedMap(cover: Uint8Array | Uint8ClampedArray, w: number, h: number, r = 4): Int32Array {
  const src = new Int32Array(w * h).fill(-1);
  let ring: number[] = [];
  for (let i = 0; i < w * h; i++) if (cover[i]) { src[i] = i; ring.push(i); }
  const out: number[] = [];
  for (let step = 0; step < r && ring.length; step++) {
    const next: number[] = [];
    for (const i of ring) {
      const x = i % w, y = (i / w) | 0;
      for (const [nx, ny] of [[x - 1, y], [x + 1, y], [x, y - 1], [x, y + 1]]) {
        if (nx < 0 || ny < 0 || nx >= w || ny >= h) continue;
        const j = ny * w + nx;
        if (src[j] >= 0) continue;
        src[j] = src[i];
        next.push(j);
        out.push(j, src[i]);
      }
    }
    ring = next;
  }
  return new Int32Array(out);
}

/** Copy each bleed texel from its island texel (RGBA, in place). */
export function applyBleed(px: Uint8ClampedArray | Uint8Array, map: Int32Array) {
  for (let k = 0; k < map.length; k += 2) {
    const to = map[k] * 4, from = map[k + 1] * 4;
    px[to] = px[from]; px[to + 1] = px[from + 1]; px[to + 2] = px[from + 2]; px[to + 3] = px[from + 3];
  }
}
