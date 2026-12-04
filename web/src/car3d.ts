// 3D replay (#308): a generic GT race car built from code — no mesh file, no
// maker's shape, badge or livery (the repo is GPL; brand designs are not ours).
// A lofted body (wedge nose, arches over the wheels, fastback cabin with tinted
// glass), splitter, diffuser, swan-neck rear wing, mirrors, lights, and four
// wheels that roll with distance and steer from the steering channel. An
// optional generic livery: twin stripes and a race number on a roundel.
//
// Local frame: nose toward +z, +x = driver's left, origin at the recorded
// position, RIDE_HEIGHT (0.35 m) above the road.

import {
  BoxGeometry, BufferAttribute, BufferGeometry, CanvasTexture, Color, CylinderGeometry, DoubleSide, Group, LatheGeometry,
  Material, Mesh, MeshBasicMaterial, MeshLambertMaterial, MeshStandardMaterial, PlaneGeometry, SRGBColorSpace, Vector2,
} from 'three';
import { mergeGeometries } from 'three/examples/jsm/utils/BufferGeometryUtils.js';

/** One cross-section of a loft. */
export interface Section {
  z: number;
  /** Half width at the waist, m. */
  hw: number;
  /** Bottom and top, m. */
  yb: number;
  yt: number;
  /** Top narrower than the waist by this fraction (tumblehome). */
  taper?: number;
  /** Bonnet lower than the wings by this much at the centre, m. */
  dip?: number;
  /** 0..1: how far the lower side is cut in for a wheel arch. */
  arch?: number;
  /** Arch top (local y) where `arch` applies. */
  archY?: number;
}

/** Arc-length texture scale: 1 u = this many metres around a section. */
export const U_M = 5.2;
/** Car body z range, for v (along the car). */
export const Z0 = -2.34, Z1 = 2.4;
/** Ring points per section. */
const RING = 40;

/** Superellipse exponent: 2 = ellipse, higher = boxier. */
const EXP = 3.2;
/** Inner face of the arches (half width), m: just inside the tyres. */
const ARCH_IN = 0.66;

const sgnPow = (v: number, p: number) => Math.sign(v) * Math.abs(v) ** p;

/** The ring of a section as (x, y) points, bottom centre first, going up the +x side. */
export function ring(s: Section, n = RING): { x: number; y: number; dark: number }[] {
  const out: { x: number; y: number; dark: number }[] = [];
  const mid = (s.yb + s.yt) / 2, hh = (s.yt - s.yb) / 2;
  for (let k = 0; k <= n; k++) {
    const th = -Math.PI / 2 + (2 * Math.PI * k) / n;
    const c = Math.cos(th), sn = Math.sin(th);
    let x = s.hw * sgnPow(c, 2 / EXP);
    let y = mid + hh * sgnPow(sn, 2 / EXP);
    if (sn > 0) x *= 1 - (s.taper ?? 0) * sn;
    if (sn > 0 && s.dip) y -= s.dip * Math.max(0, 1 - (x / s.hw) ** 2) * sn;
    let dark = sn < -0.55 ? 1 : 0; // the floor
    if (s.arch && sn < 0.7 && y < (s.archY ?? 0.1) && Math.abs(x) > ARCH_IN) { // the side only: the wing still covers the tyre from above
      x = Math.sign(x) * (Math.abs(x) + (ARCH_IN - Math.abs(x)) * s.arch);
      dark = Math.max(dark, s.arch);
    }
    out.push({ x, y, dark });
  }
  return out;
}

/**
 * A loft through `secs` (z descending or ascending), capped at both ends.
 * u = 0.5 at the top centre, in arc metres / U_M; v = z across Z0..Z1.
 * Vertex colour darkens the floor and the arch wells. `group(si, k)` picks a
 * material group per quad (section si→si+1, ring k→k+1).
 */
export function loft(secs: Section[], group?: (si: number, k: number) => number): BufferGeometry {
  const rings = secs.map((s) => ring(s));
  const n = RING + 1;
  const pos: number[] = [], uv: number[] = [], col: number[] = [];
  rings.forEach((r, si) => {
    // arc length from the top centre (index RING/2), signed: +x side positive
    const arc = new Float32Array(n);
    const top = RING / 2;
    for (let k = top + 1; k < n; k++) arc[k] = arc[k - 1] - Math.hypot(r[k].x - r[k - 1].x, r[k].y - r[k - 1].y);
    for (let k = top - 1; k >= 0; k--) arc[k] = arc[k + 1] + Math.hypot(r[k].x - r[k + 1].x, r[k].y - r[k + 1].y);
    const v = (secs[si].z - Z0) / (Z1 - Z0);
    r.forEach((p, k) => {
      pos.push(p.x, p.y, secs[si].z);
      uv.push(0.5 - arc[k] / U_M, v);
      const c = 1 - 0.88 * p.dark;
      col.push(c, c, c);
    });
  });
  const groups = new Map<number, number[]>();
  const add = (g: number, ...ix: number[]) => { if (!groups.has(g)) groups.set(g, []); groups.get(g)!.push(...ix); };
  const flip = secs.length > 1 && secs[1].z > secs[0].z; // keep the faces outward either way
  for (let si = 0; si < secs.length - 1; si++) {
    for (let k = 0; k < RING; k++) {
      const a = si * n + k, b = a + 1, c = a + n, d = c + 1;
      const g = group ? group(si, k) : 0;
      if (flip) add(g, a, b, c, b, d, c);
      else add(g, a, c, b, b, c, d);
    }
  }
  // caps: a fan to each end ring's centre
  for (const [si, outward] of [[0, flip ? -1 : 1], [secs.length - 1, flip ? 1 : -1]] as const) {
    const r = rings[si];
    const cx = 0, cy = r.reduce((s, p) => s + p.y, 0) / r.length;
    const ci = pos.length / 3;
    pos.push(cx, cy, secs[si].z);
    uv.push(0.5, (secs[si].z - Z0) / (Z1 - Z0));
    col.push(1, 1, 1);
    for (let k = 0; k < RING; k++) {
      const a = si * n + k, b = a + 1;
      const g = group ? group(-1, k) : 0;
      if (outward > 0) add(g, ci, b, a);
      else add(g, ci, a, b);
    }
  }
  const geo = new BufferGeometry();
  geo.setAttribute('position', new BufferAttribute(new Float32Array(pos), 3));
  geo.setAttribute('uv', new BufferAttribute(new Float32Array(uv), 2));
  geo.setAttribute('color', new BufferAttribute(new Float32Array(col), 3));
  const index: number[] = [];
  [...groups.keys()].sort((a, b) => a - b).forEach((g) => {
    const ix = groups.get(g)!;
    geo.addGroup(index.length, ix.length, g);
    index.push(...ix);
  });
  geo.setIndex(index);
  geo.computeVertexNormals();
  return geo;
}

/** Wheel centres (x = half track, z), radius. */
export const WHEELS = { r: 0.34, x: 0.84, zf: 1.42, zr: -1.42, wf: 0.3, wr: 0.34 };
const WY = WHEELS.r - 0.35; // wheel centre y: tyre on the road (RIDE_HEIGHT below the origin)

/** Arch sections around a wheel at `zc`: cut in below a curve that follows the tyre. */
function archSecs(zc: number, base: (z: number) => Section): Section[] {
  const out: Section[] = [];
  for (const dz of [0.5, 0.42, 0.3, 0.15, 0, -0.15, -0.3, -0.42, -0.5]) {
    const z = zc + dz;
    const s = base(z);
    const a = Math.abs(dz);
    // arch outline: a circle 0.08 m outside the tyre, cut off where it meets the floor
    const r = WHEELS.r + 0.08;
    const archY = a < r ? WY + Math.sqrt(r * r - a * a) : -1;
    out.push({ ...s, arch: a < 0.46 ? 1 : 0, archY });
  }
  return out;
}

/** The body's outline along z (nose +z), interpolated between key sections. */
const KEYS: Section[] = [
  { z: 2.4, hw: 0.78, yb: -0.22, yt: -0.12, taper: 0.05 },
  { z: 2.32, hw: 0.92, yb: -0.26, yt: -0.02, taper: 0.06 },
  { z: 2.12, hw: 0.97, yb: -0.27, yt: 0.12, taper: 0.08, dip: 0.04 },
  { z: 1.8, hw: 1.0, yb: -0.27, yt: 0.3, taper: 0.1, dip: 0.1 },
  { z: 1.42, hw: 1.01, yb: -0.27, yt: 0.44, taper: 0.12, dip: 0.15 },
  { z: 0.95, hw: 0.98, yb: -0.27, yt: 0.42, taper: 0.13, dip: 0.11 },
  { z: 0.6, hw: 0.94, yb: -0.27, yt: 0.4, taper: 0.15, dip: 0.03 },
  { z: 0.0, hw: 0.93, yb: -0.27, yt: 0.43, taper: 0.17 },
  { z: -0.75, hw: 0.96, yb: -0.27, yt: 0.46, taper: 0.17 },
  { z: -1.1, hw: 1.02, yb: -0.27, yt: 0.52, taper: 0.15, dip: 0.06 },
  { z: -1.42, hw: 1.04, yb: -0.27, yt: 0.55, taper: 0.13, dip: 0.08 },
  { z: -1.85, hw: 1.01, yb: -0.26, yt: 0.54, taper: 0.12, dip: 0.03 },
  { z: -2.2, hw: 0.96, yb: -0.2, yt: 0.5, taper: 0.1 },
  { z: -2.34, hw: 0.92, yb: -0.12, yt: 0.46, taper: 0.1 },
];

/** Key sections interpolated at `z` (linear between the neighbours). */
export function bodyAt(z: number, keys = KEYS): Section {
  const ks = keys;
  if (z >= ks[0].z) return { ...ks[0], z };
  if (z <= ks[ks.length - 1].z) return { ...ks[ks.length - 1], z };
  let i = 0;
  while (ks[i + 1].z > z) i++;
  const a = ks[i], b = ks[i + 1], u = (a.z - z) / (a.z - b.z);
  const l = (p: number | undefined, q: number | undefined) => (p ?? 0) + ((q ?? 0) - (p ?? 0)) * u;
  return { z, hw: l(a.hw, b.hw), yb: l(a.yb, b.yb), yt: l(a.yt, b.yt), taper: l(a.taper, b.taper), dip: l(a.dip, b.dip) };
}

/** Every section of the body, nose first, with the arches cut in. */
export function bodySections(): Section[] {
  const zs = new Set<number>();
  for (const k of KEYS) zs.add(k.z);
  const arch = [...archSecs(WHEELS.zf, bodyAt), ...archSecs(WHEELS.zr, bodyAt)];
  for (const s of arch) zs.delete(s.z);
  const byZ = new Map<number, Section>();
  for (const z of zs) {
    // key sections inside an arch span are replaced by the arch sections
    if (Math.abs(z - WHEELS.zf) < 0.5 || Math.abs(z - WHEELS.zr) < 0.5) continue;
    byZ.set(z, bodyAt(z));
  }
  for (const s of arch) byZ.set(s.z, s);
  return [...byZ.values()].sort((a, b) => b.z - a.z);
}

/** The cabin: windscreen, roof, fastback to the rear deck (nose first). */
const CABIN: Section[] = [
  { z: 0.8, hw: 0.8, yb: -0.12, yt: 0.04, taper: 0.22 },
  { z: 0.5, hw: 0.8, yb: -0.12, yt: 0.22, taper: 0.26 },
  { z: 0.08, hw: 0.78, yb: -0.12, yt: 0.46, taper: 0.3 },
  { z: -0.3, hw: 0.77, yb: -0.12, yt: 0.51, taper: 0.31 },
  { z: -0.7, hw: 0.78, yb: -0.12, yt: 0.48, taper: 0.31 },
  { z: -1.15, hw: 0.8, yb: -0.12, yt: 0.35, taper: 0.28 },
  { z: -1.65, hw: 0.8, yb: -0.12, yt: 0.25, taper: 0.24 },
  { z: -1.98, hw: 0.78, yb: -0.12, yt: 0.18, taper: 0.2 },
];

/** Paint (0) or glass (1) for a cabin quad. Ring k: 0 bottom, RING/4 the +x waist, RING/2 the roof centre. */
export function cabinGlass(si: number, k: number): number {
  if (si < 0) return 0;
  const q = RING / 4, h = RING / 2;
  const up = Math.min(k, RING - 1 - k); // 0 at the bottom, h-1 at the top centre
  if (up < q - 1) return 0; // below the waist: hidden in the body anyway
  if (si <= 1) return 1; // windscreen
  if (si <= 4) return up >= q && up < h - 5 ? 1 : 0; // side windows under a painted roof
  if (si === 5) return up >= h - 4 && up < h - 1 ? 1 : 0; // rear window on the fastback
  return 0;
}

export interface CarOpts {
  /** CSS colour. */
  color: string;
  ghost?: boolean;
  /** Generic livery: stripes and this race number (no livery when absent). */
  number?: string;
}

/** Livery canvas: base colour, twin stripes along the top, a number roundel each side. */
function liveryTexture(color: string, num: string | null, sideU: number, doorV: number): CanvasTexture {
  const S = num ? 1024 : 256;
  const cv = document.createElement('canvas');
  cv.width = cv.height = S;
  const g = cv.getContext('2d')!;
  g.fillStyle = color;
  g.fillRect(0, 0, S, S);
  // u across (x), v along (y, canvas y down = v down; three flips v so canvas top = v 1 = nose)
  const px = (u: number) => u * S;
  const m = S / U_M; // pixels per metre across
  g.fillStyle = '#f4f4f0';
  for (const off of [-0.2, 0.08]) g.fillRect(px(0.5) + off * m, 0, 0.12 * m, S);
  g.fillStyle = '#16181d';
  for (const off of [-0.23, 0.2]) g.fillRect(px(0.5) + off * m, 0, 0.03 * m, S);
  // roundels: vMetres per pixel differs from u; keep the circle round in metres
  const vm = S / (Z1 - Z0);
  const cy = (1 - doorV) * S;
  for (const [u, rot] of num ? [[0.5 - sideU, 1], [0.5 + sideU, -1]] as const : []) {
    g.save();
    g.translate(px(u), cy);
    g.scale(m, vm);
    g.beginPath();
    g.ellipse(0, 0, 0.26, 0.26, 0, 0, Math.PI * 2);
    g.fillStyle = '#f4f4f0';
    g.fill();
    g.lineWidth = 0.025;
    g.strokeStyle = '#16181d';
    g.stroke();
    // text upright on the car's side: canvas x runs up the side, canvas y along the car
    g.rotate((rot * Math.PI) / 2);
    g.fillStyle = '#16181d';
    g.font = 'bold 0.3px system-ui, sans-serif';
    g.textAlign = 'center';
    g.textBaseline = 'middle';
    g.fillText(num!, 0, 0.015);
    g.restore();
  }
  const t = new CanvasTexture(cv);
  t.colorSpace = SRGBColorSpace;
  t.anisotropy = 4;
  return t;
}

/** Tyre profile for a lathe around the axle (r, along axle). */
function tyreGeo(width: number): BufferGeometry {
  const r = WHEELS.r, w = width / 2;
  const pts = [
    [0.22, -w + 0.02], [0.25, -w], [r - 0.035, -w], [r - 0.008, -w + 0.03], [r, -w + 0.07], [r, w - 0.07], [r - 0.008, w - 0.03],
    [r - 0.035, w], [0.25, w], [0.22, w - 0.02],
  ].map(([a, b]) => new Vector2(a, b));
  const g = new LatheGeometry(pts, 22);
  g.rotateZ(-Math.PI / 2); // lathe axis y → x
  return g;
}

/** Rim: barrel, a face disc, five spokes and a centre lock; outer face toward +x. */
function rimGeo(width: number): BufferGeometry {
  const w = width / 2;
  const parts: BufferGeometry[] = [];
  const barrel = new CylinderGeometry(0.235, 0.235, width - 0.05, 18, 1, true);
  barrel.rotateZ(Math.PI / 2);
  parts.push(barrel);
  const lip = new CylinderGeometry(0.24, 0.24, 0.02, 18);
  lip.rotateZ(Math.PI / 2);
  lip.translate(w - 0.03, 0, 0);
  parts.push(lip);
  for (let i = 0; i < 5; i++) {
    const sp = new BoxGeometry(0.03, 0.2, 0.045);
    sp.translate(w - 0.05, 0.12, 0);
    sp.rotateX((i * 2 * Math.PI) / 5);
    parts.push(sp);
  }
  const hub = new CylinderGeometry(0.05, 0.05, 0.06, 8);
  hub.rotateZ(Math.PI / 2);
  hub.translate(w - 0.04, 0, 0);
  parts.push(hub);
  const back = new CylinderGeometry(0.2, 0.2, 0.01, 14);
  back.rotateZ(Math.PI / 2);
  back.translate(0, 0, 0);
  parts.push(back);
  const g = mergeGeometries(parts.map((p) => (p.index ? p.toNonIndexed() : p)));
  parts.forEach((p) => p.dispose());
  return g!;
}

/** Dark bits: splitter, diffuser and strakes, wing, endplates, swan necks, mirrors, side skirts. */
function aeroGeo(): BufferGeometry {
  const parts: BufferGeometry[] = [];
  const box = (w: number, h: number, d: number, x: number, y: number, z: number, rx = 0) => {
    const b = new BoxGeometry(w, h, d);
    if (rx) b.rotateX(rx);
    b.translate(x, y, z);
    parts.push(b);
  };
  box(1.96, 0.025, 0.3, 0, -0.275, 2.36); // splitter
  box(1.5, 0.02, 0.42, 0, -0.2, -2.08, 0.25); // diffuser floor, rising to the back (+rx lifts the rear)
  for (const x of [-0.5, -0.17, 0.17, 0.5]) box(0.015, 0.07, 0.4, x, -0.21, -2.08, 0.25);
  box(1.84, 0.03, 0.34, 0, 0.98, -2.12, 0.16); // wing
  box(1.84, 0.02, 0.12, 0, 1.04, -2.31, 0.5); // gurney / flap
  for (const x of [-0.93, 0.93]) box(0.02, 0.28, 0.46, x, 0.97, -2.16); // endplates
  for (const x of [-0.42, 0.42]) {
    box(0.025, 0.44, 0.08, x, 0.75, -2.0, 0.4); // swan necks
    box(0.025, 0.08, 0.2, x, 1.0, -2.08);
  }
  for (const x of [-0.98, 0.98]) {
    box(0.16, 0.07, 0.1, x, 0.55, 0.45); // mirror heads
    box(0.1, 0.02, 0.05, x * 0.92, 0.5, 0.45);
  }
  for (const x of [-0.93, 0.93]) box(0.06, 0.07, 1.95, x, -0.25, 0.0); // skirts
  const g = mergeGeometries(parts.map((p) => p.toNonIndexed()));
  parts.forEach((p) => p.dispose());
  return g!;
}

export interface Car3d {
  readonly group: Group;
  /** Roll the wheels to `dist` metres, steer the fronts by the steering channel, light the brakes. */
  update(dist: number, steer: number, brake: number): void;
  /** Cast a sun shadow (off for the ghost and in Low quality). */
  setShadow(on: boolean): void;
  dispose(): void;
}

/** Steering channel → front wheel angle (rad): the channel is ±~0.2 in a corner, + = right. */
export const STEER_GAIN = -1.6;
export const STEER_MAX = 0.55;
export const frontAngle = (steer: number) => Math.max(-STEER_MAX, Math.min(STEER_MAX, steer * STEER_GAIN));

const shared = { tyre: null as BufferGeometry[] | null, rim: null as BufferGeometry[] | null, refs: 0 };

export function carModel(o: CarOpts): Car3d {
  const ghost = !!o.ghost;
  const g = new Group();
  g.rotation.order = 'YXZ';
  const op = ghost ? { transparent: true, opacity: 0.45, depthWrite: false } : {};
  const mats: Material[] = [];
  const mat = <M extends Material>(m: M) => { mats.push(m); return m; };

  const secs = bodySections();
  const door = bodyAt(-0.15);
  const doorRing = ring(door);
  // u of the side's mid-height (ring index RING/4) for the roundel
  let arc = 0;
  for (let k = RING / 2; k > RING / 4; k--) arc += Math.hypot(doorRing[k].x - doorRing[k - 1].x, doorRing[k].y - doorRing[k - 1].y);
  const tex = !ghost && o.number ? liveryTexture(o.color, o.number, arc / U_M, (-0.15 - Z0) / (Z1 - Z0)) : null;
  const paint = mat(ghost
    ? new MeshLambertMaterial({ color: new Color(o.color), vertexColors: true, ...op })
    : new MeshStandardMaterial({ color: tex ? 0xffffff : new Color(o.color), map: tex, vertexColors: true, roughness: 0.38, metalness: 0.15 }));
  const roofTex = tex ? liveryTexture(o.color, null, 0, 0) : null;
  const roofPaint = roofTex ? mat(new MeshStandardMaterial({ color: 0xffffff, map: roofTex, vertexColors: true, roughness: 0.38, metalness: 0.15 })) : paint;
  const glass = mat(ghost
    ? new MeshLambertMaterial({ color: 0x9fc4ff, transparent: true, opacity: 0.3, depthWrite: false })
    : new MeshStandardMaterial({ color: 0x1c2733, roughness: 0.18, metalness: 0.1 }));
  const dark = mat(new MeshLambertMaterial({ color: 0x15171b, ...op }));
  const rubber = mat(new MeshLambertMaterial({ color: 0x1c1d20, ...op }));
  const alloy = mat(ghost
    ? new MeshLambertMaterial({ color: 0x8a909a, ...op })
    : new MeshStandardMaterial({ color: 0xb4bac3, roughness: 0.4, metalness: 0.25 }));
  const head = mat(new MeshBasicMaterial({ color: 0xf0f4ff, ...op }));
  const tailOff = new Color(0x5c0b0e), tailOn = new Color(0xff2530);
  const tail = mat(new MeshBasicMaterial({ color: tailOff.clone(), ...op }));

  const body = new Mesh(loft(secs), paint);
  const cabin = new Mesh(loft(CABIN, cabinGlass), [roofPaint, glass]);
  cabin.position.y = 0.37; // sits on the body's belt line
  const aero = new Mesh(aeroGeo(), dark);
  g.add(body, cabin, aero);

  // lights: two slanted headlight panes on the nose, a full-width tail bar
  for (const x of [-0.6, 0.6]) {
    const p = new Mesh(new PlaneGeometry(0.36, 0.12), head);
    p.position.set(x, 0.17, 2.06);
    p.rotation.set(-0.85, 0, 0, 'XYZ');
    g.add(p);
  }
  const bar = new Mesh(new BoxGeometry(1.6, 0.05, 0.02), tail);
  bar.position.set(0, 0.36, -2.345);
  g.add(bar);
  for (const x of [-0.7, 0.7]) {
    const lamp = new Mesh(new BoxGeometry(0.22, 0.09, 0.02), tail);
    lamp.position.set(x, 0.35, -2.347);
    g.add(lamp);
  }

  // wheels: pivot (steer) → flip (right side faces out) → spin
  if (!shared.tyre) {
    shared.tyre = [tyreGeo(WHEELS.wf), tyreGeo(WHEELS.wr)];
    shared.rim = [rimGeo(WHEELS.wf), rimGeo(WHEELS.wr)];
  }
  shared.refs++;
  const spins: { grp: Group; sign: number }[] = [];
  const fronts: Group[] = [];
  for (const [side, z, front] of [[1, WHEELS.zf, true], [-1, WHEELS.zf, true], [1, WHEELS.zr, false], [-1, WHEELS.zr, false]] as const) {
    const pivot = new Group();
    pivot.position.set(side * WHEELS.x, WY, z);
    const flip = new Group();
    if (side < 0) flip.rotation.y = Math.PI;
    const spin = new Group();
    const i = front ? 0 : 1;
    spin.add(new Mesh(shared.tyre[i], rubber), new Mesh(shared.rim![i], alloy));
    flip.add(spin);
    pivot.add(flip);
    g.add(pivot);
    spins.push({ grp: spin, sign: side > 0 ? 1 : -1 });
    if (front) fronts.push(pivot);
  }

  const casters = [body, cabin, aero, ...spins.flatMap((s) => s.grp.children as Mesh[])];
  if (ghost) g.renderOrder = 2;
  let lastBrake = -1;
  return {
    group: g,
    update(dist, steer, brake) {
      const a = dist / WHEELS.r;
      for (const s of spins) s.grp.rotation.x = a * s.sign;
      const st = frontAngle(steer);
      for (const f of fronts) f.rotation.y = st;
      const b = brake > 0.05 ? 1 : 0;
      if (b !== lastBrake) {
        lastBrake = b;
        (tail as MeshBasicMaterial).color.copy(b ? tailOn : tailOff);
      }
    },
    setShadow(on) {
      for (const m of casters) m.castShadow = on && !ghost;
    },
    dispose() {
      const keep = new Set<BufferGeometry>([...shared.tyre!, ...shared.rim!]);
      g.traverse((x) => { if (x instanceof Mesh && !keep.has(x.geometry)) x.geometry.dispose(); });
      tex?.dispose();
      roofTex?.dispose();
      mats.forEach((m) => m.dispose());
      if (--shared.refs === 0 && shared.tyre) {
        shared.tyre.forEach((x) => x.dispose());
        shared.rim!.forEach((x) => x.dispose());
        shared.tyre = shared.rim = null;
      }
    },
  };
}

/** A soft dark ellipse under the car, for Low quality (no shadow map) and the ghost. */
export function blobShadow(opacity: number): Mesh {
  const cv = document.createElement('canvas');
  cv.width = cv.height = 64;
  const c = cv.getContext('2d')!;
  const gr = c.createRadialGradient(32, 32, 4, 32, 32, 32);
  gr.addColorStop(0, 'rgba(0,0,0,1)');
  gr.addColorStop(0.55, 'rgba(0,0,0,0.6)');
  gr.addColorStop(1, 'rgba(0,0,0,0)');
  c.fillStyle = gr;
  c.fillRect(0, 0, 64, 64);
  const m = new Mesh(new PlaneGeometry(2.6, 5.4), new MeshBasicMaterial({
    map: new CanvasTexture(cv), transparent: true, opacity, depthWrite: false, side: DoubleSide,
    polygonOffset: true, polygonOffsetFactor: -6, polygonOffsetUnits: -6,
  }));
  m.rotation.x = -Math.PI / 2;
  m.position.y = -0.34;
  m.renderOrder = 1;
  return m;
}
