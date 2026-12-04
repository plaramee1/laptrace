// Livery editor (docs/livery-editor.md): the parts with no DOM — the layer
// model, its maths (hit tests, move/scale/rotate handles), undo, the stripe
// rules the 3D projection pass uses, the mesh the server sends (LVM1) and the
// install upload (LVI1). Tested in livery.test.ts.

export type Kind = 'stripes' | 'band' | 'rect' | 'circle' | 'number' | 'text' | 'image' | 'brush';

/** Painted in car space by the GPU (they follow the body across UV islands). */
export const PROJECTED: Kind[] = ['stripes', 'band'];
export const isProjected = (k: Kind) => PROJECTED.includes(k);

export const KIND_LABEL: Record<Kind, string> = {
  stripes: 'Stripes', band: 'Side band', rect: 'Shape', circle: 'Circle', number: 'Number', text: 'Text', image: 'Picture', brush: 'Brush',
};

export interface Layer {
  id: string;
  kind: Kind;
  visible: boolean;
  opacity: number;
  color: string;
  /** Outline of a number or text. */
  color2: string;
  // ---- decals, in texture space: centre and size as 0..1 of the texture, rotation in degrees
  x: number; y: number; w: number; h: number; rot: number;
  text?: string;
  /** Outline width, as a fraction of the height. */
  outline?: number;
  /** Corner radius of a shape, 0..0.5 of its short side. */
  round?: number;
  /** Picture id in Project.images. */
  img?: string;
  /** Drawn mirrored (a UV island the model maps mirrored, like one side of the car). */
  flip?: boolean;
  // ---- projected, in the car's space (metres across, 0..1 of its height)
  count?: number; width?: number; gap?: number; offset?: number;
  y0?: number; y1?: number;
  /** Band on: 0 both sides, 1 or -1 one side. */
  side?: number;
  /** Gloss, matte or metallic in the game ('base': as the base skin). */
  finish?: Finish;
  /** A whole painted texture (an imported PNG): drawn flat over the full texture, never projected. */
  sheet?: boolean;
  // ---- phase 4 (liveryfill.ts, liverybrush.ts)
  /** Also painted on the other side of the car: the artwork mirrored, or kept readable. */
  pair?: Pair;
  /** A number's plate: roundel, rounded square or endurance plate. */
  plate?: Plate;
  /** The plate's colour, and the endurance plate's class colour. */
  plateColor?: string; classColor?: string;
  /** Font of a number or text (FONTS id). */
  font?: string;
  /** Fill of a shape (solid when absent). */
  fill?: Fill;
  /** Brush strokes, painted on the 3D car. */
  strokes?: Stroke[];
  /** The brush's next stroke: radius (m), hardness 0..1, eraser, both sides. */
  size?: number; hard?: number; erase?: boolean; sym?: boolean;
}

/** A decal also painted on the car's other side: 'mirror' mirrors the artwork, 'readable' keeps text reading forwards. */
export type Pair = 'mirror' | 'readable';
export type Plate = 'circle' | 'square' | 'endurance';
export const PLATE_LABEL: Record<Plate, string> = { circle: 'Roundel', square: 'Rounded square', endurance: 'Endurance plate' };
/** A plate's width / height in pixels. */
export const PLATE_ASPECT: Record<Plate, number> = { circle: 1, square: 1, endurance: 1.3 };

export type FillType = 'solid' | 'linear' | 'radial' | 'pattern';
export type Pattern = 'chequer' | 'hex' | 'carbon' | 'pinstripe';
export const PATTERNS: Pattern[] = ['chequer', 'hex', 'carbon', 'pinstripe'];
export const PATTERN_LABEL: Record<Pattern, string> = { chequer: 'Chequer', hex: 'Hex', carbon: 'Carbon', pinstripe: 'Pinstripe' };
/**
 * A gradient or pattern. Gradients run through `colors` (2 or 3 stops) at
 * `angle` degrees; patterns draw colors[1] over colors[0]. On a shape, angle
 * 0 is left to right and `scale` is a pattern cell as a fraction of its
 * height; on the base it is painted in the car's space: angle 0 runs front
 * to back, 90 bottom to top, and `scale` is a cell in metres.
 */
export interface Fill { type: FillType; colors: string[]; angle: number; pattern?: Pattern; scale: number }

/** One brush stroke: colour, radius (m), hardness, eraser, both sides; dabs as x, y, z, nx, ny, nz on the car. */
export interface Stroke { c: string; r: number; h: number; e?: boolean; s?: boolean; p: number[] }

/** How a layer shines in AC (liveryfinish.rs): written to the paint's alpha and its _MAP. */
export type Finish = 'base' | 'gloss' | 'matte' | 'metallic';
export const FINISH_LABEL: Record<Finish, string> = { base: 'As the base skin', gloss: 'Gloss', matte: 'Matte', metallic: 'Metallic' };
/** The finish mask the server reads: R gloss, G matte, B metallic, black "as the base skin". */
export const FINISH_COLOR: Record<Finish, string> = { base: '#000000', gloss: '#ff0000', matte: '#00ff00', metallic: '#0000ff' };
/** A layer's finish, 'base' meaning the project's own. */
export const finishOf = (l: Layer, p: Project): Finish => (!l.finish || l.finish === 'base' ? p.finish : l.finish);

/**
 * The 3D view's look for a finish mask pixel (R gloss, G matte, B metallic,
 * 0..255): three.js roughness and metalness, 0..1.
 */
export function finishLook(r: number, g: number, b: number): [number, number] {
  const s = Math.max(1, r + g + b) / 255;
  const [wg, wm, wx] = s > 1 ? [r / 255 / s, g / 255 / s, b / 255 / s] : [r / 255, g / 255, b / 255];
  const inherit = Math.max(0, 1 - wg - wm - wx);
  return [inherit * 0.32 + wg * 0.16 + wm * 0.85 + wx * 0.28, 0.05 + wx * 0.7];
}

export interface Project {
  v: 1;
  car: string;
  texture: string;
  base: string;
  baseColor: string;
  /** 0: just the base colour; 1: the base skin's paint as it is. */
  keep: number;
  /** The base skin's shading (panel lines, shadows) multiplied over everything, 0..1. */
  details: number;
  layers: Layer[];
  /** Uploaded pictures, as data URLs. */
  images: Record<string, string>;
  name: string;
  number: string;
  driver: string;
  /** The finish of the plain body and of layers set to 'base'. */
  finish: Finish;
  /** Write DXT5 (a quarter of the size; Kunos ship it) rather than uncompressed. */
  compress: boolean;
  /** The skin of ours this livery was opened from (or last installed as): "Update" writes over it. */
  skin?: string;
  /** The base painted as a gradient or pattern in the car's space (solid when absent). */
  baseFill?: Fill;
}

let seq = 0;
export const newId = () => `l${Date.now().toString(36)}${(seq++).toString(36)}`;

export function newProject(car: string, texture: string, base: string): Project {
  return { v: 1, car, texture, base, baseColor: '#e9edf2', keep: 0, details: 0, layers: [], images: {}, name: 'My livery', number: '', driver: '', finish: 'base', compress: true };
}

/** A new layer of a kind, centred in the texture. `aspect` = picture width / height. */
export function newLayer(kind: Kind, aspect = 1): Layer {
  const l: Layer = { id: newId(), kind, visible: true, opacity: 1, color: '#d22b2b', color2: '#ffffff', x: 0.5, y: 0.5, w: 0.2, h: 0.2, rot: 0 };
  switch (kind) {
    case 'stripes': return { ...l, color: '#1d4fd8', count: 2, width: 0.22, gap: 0.06, offset: 0 };
    case 'band': return { ...l, color: '#1d4fd8', y0: 0.38, y1: 0.48, side: 0 };
    case 'rect': return { ...l, w: 0.3, h: 0.08, round: 0 };
    case 'circle': return { ...l, color: '#ffffff', w: 0.12, h: 0.12 };
    case 'number': return { ...l, color: '#111111', color2: '#ffffff', text: '7', w: 0.1, h: 0.1, outline: 0.06 };
    case 'text': return { ...l, color: '#111111', color2: '#ffffff', text: 'TEAM', w: 0.25, h: 0.06, outline: 0 };
    case 'image': return { ...l, w: 0.2 * Math.min(1, aspect), h: 0.2 / Math.max(1, aspect) };
    case 'brush': return { ...l, color: '#d22b2b', strokes: [], size: 0.04, hard: 0.7, erase: false, sym: false };
  }
}

// ------------------------------------------------------------------ geometry

export interface Pt { x: number; y: number }

/** A point (texture 0..1) in a layer's own frame: the box is -w/2..w/2, -h/2..h/2. */
export function toLocal(l: Layer, p: Pt, aspect = 1): Pt {
  // `aspect` = texture width / height, so rotation is in pixels, not in 0..1 units
  const dx = (p.x - l.x) * aspect, dy = p.y - l.y;
  const a = (-l.rot * Math.PI) / 180;
  return { x: (dx * Math.cos(a) - dy * Math.sin(a)) / aspect, y: dx * Math.sin(a) + dy * Math.cos(a) };
}

export function inside(l: Layer, p: Pt, aspect = 1): boolean {
  if (isProjected(l.kind) || l.kind === 'brush' || !l.visible || l.sheet) return false;
  const q = toLocal(l, p, aspect);
  if (l.kind === 'circle') return (q.x / (l.w / 2)) ** 2 + (q.y / (l.h / 2)) ** 2 <= 1;
  return Math.abs(q.x) <= l.w / 2 && Math.abs(q.y) <= l.h / 2;
}

/** The topmost decal under a point (layers are drawn first to last). */
export function pick(layers: Layer[], p: Pt, aspect = 1): Layer | undefined {
  for (let i = layers.length - 1; i >= 0; i--) if (inside(layers[i], p, aspect)) return layers[i];
  return undefined;
}

export type Handle = 'move' | 'scale' | 'rotate';

/** Where the handles are, in texture 0..1: four corners (scale) and a knob above the top (rotate). */
export function handles(l: Layer, aspect = 1, knob = 0.04): { corners: Pt[]; rotate: Pt } {
  const a = (l.rot * Math.PI) / 180;
  const at = (lx: number, ly: number): Pt => {
    const x = lx * aspect;
    return { x: l.x + (x * Math.cos(a) - ly * Math.sin(a)) / aspect, y: l.y + x * Math.sin(a) + ly * Math.cos(a) };
  };
  const [hw, hh] = [l.w / 2, l.h / 2];
  return { corners: [at(-hw, -hh), at(hw, -hh), at(hw, hh), at(-hw, hh)], rotate: at(0, -hh - knob) };
}

/** Which handle a press at `p` grabs; `r` is the grab radius in texture units. */
export function grab(l: Layer, p: Pt, aspect = 1, r = 0.015): Handle | null {
  const h = handles(l, aspect, r * 2.5);
  const near = (q: Pt) => Math.hypot((q.x - p.x) * aspect, q.y - p.y) <= r;
  if (near(h.rotate)) return 'rotate';
  if (h.corners.some(near)) return 'scale';
  return inside(l, p, aspect) ? 'move' : null;
}

/** A layer dragged from `from` to `to` by a handle; `start` is the layer when the drag began. */
export function drag(start: Layer, h: Handle, from: Pt, to: Pt, aspect = 1, keepRatio = true): Layer {
  if (h === 'move') return { ...start, x: start.x + to.x - from.x, y: start.y + to.y - from.y };
  if (h === 'rotate') {
    const ang = Math.atan2(to.y - start.y, (to.x - start.x) * aspect) * 180 / Math.PI + 90;
    let rot = ((ang % 360) + 540) % 360 - 180;
    // snap to 15 degrees when close
    const snap = Math.round(rot / 15) * 15;
    if (Math.abs(rot - snap) < 3) rot = snap;
    return { ...start, rot };
  }
  const a = toLocal(start, from, aspect), b = toLocal(start, to, aspect);
  const sx = Math.abs(a.x) > 1e-6 ? Math.abs(b.x / a.x) : 1;
  const sy = Math.abs(a.y) > 1e-6 ? Math.abs(b.y / a.y) : 1;
  const s = Math.max(0.02, keepRatio ? Math.max(sx, sy) : 1);
  const [fx, fy] = keepRatio ? [s, s] : [Math.max(0.02, sx), Math.max(0.02, sy)];
  return { ...start, w: Math.max(0.005, start.w * fx), h: Math.max(0.005, start.h * fy) };
}

// ------------------------------------------------------------------ placing on the car

type V3 = [number, number, number];
const sub = (a: V3, b: V3): V3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a: V3, b: V3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: V3, b: V3): V3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];

/**
 * How a decal tapped onto a triangle must turn (and whether mirror) so it
 * stands upright on the car: up is the sky on the sides, the windscreen on
 * the bonnet, roof and boot (the car's front is +z). `p` are the triangle's
 * corners in the car, `t` its UVs (0..1), `aspect` the texture's width/height.
 */
export function orient(p: [V3, V3, V3], t: [Pt, Pt, Pt], aspect = 1): { rot: number; flip: boolean } | null {
  const e1 = sub(p[1], p[0]), e2 = sub(p[2], p[0]);
  const n = cross(e1, e2);
  const nl = Math.hypot(...n);
  if (nl < 1e-12) return null;
  const nn: V3 = [n[0] / nl, n[1] / nl, n[2] / nl];
  const want: V3 = Math.abs(nn[1]) > 0.75 ? [0, 0, -1] : [0, 1, 0];
  // up and right in the triangle's plane (right = up x normal, as seen from outside)
  const k = dot(want, nn);
  const up: V3 = [want[0] - nn[0] * k, want[1] - nn[1] * k, want[2] - nn[2] * k];
  const right = cross(up, nn);
  // a direction in the plane as UV pixels: solve w = a e1 + b e2
  const g11 = dot(e1, e1), g12 = dot(e1, e2), g22 = dot(e2, e2), det = g11 * g22 - g12 * g12;
  if (Math.abs(det) < 1e-18) return null;
  const toUv = (w: V3): Pt => {
    const r1 = dot(w, e1), r2 = dot(w, e2);
    const a = (r1 * g22 - r2 * g12) / det, b = (r2 * g11 - r1 * g12) / det;
    return { x: (a * (t[1].x - t[0].x) + b * (t[2].x - t[0].x)) * aspect, y: a * (t[1].y - t[0].y) + b * (t[2].y - t[0].y) };
  };
  const u = toUv(up), r = toUv(right);
  if (Math.hypot(u.x, u.y) < 1e-12) return null;
  // canvas: a layer turned by rot has its up at (sin, -cos) and its right at (cos, sin)
  const rot = Math.round((Math.atan2(u.x, -u.y) * 180) / Math.PI);
  const a = (rot * Math.PI) / 180;
  const flip = r.x * Math.cos(a) + r.y * Math.sin(a) < 0;
  return { rot: ((rot + 540) % 360) - 180, flip };
}

// ------------------------------------------------------------------ projected layers

/** How much of a stripe set covers a point `x` metres across the car (0 or 1; the GPU smooths the edges). */
export function stripeAt(l: Layer, x: number): number {
  const n = Math.max(1, Math.round(l.count ?? 1)), w = l.width ?? 0.2, g = l.gap ?? 0;
  const total = n * w + (n - 1) * g;
  const t = x - (l.offset ?? 0) + total / 2;
  if (t < 0 || t > total) return 0;
  return t - Math.floor(t / (w + g)) * (w + g) <= w ? 1 : 0;
}

/** Stripes run over the top (and nose and tail), not down the sides. */
export const onTop = (nx: number) => Math.abs(nx) < 0.7;

/** A side band at `hn` (0..1 of the car's height), on a surface facing `nx` across. */
export function bandAt(l: Layer, hn: number, nx: number): number {
  if (Math.abs(nx) < 0.35) return 0;
  if ((l.side ?? 0) !== 0 && Math.sign(nx) !== Math.sign(l.side ?? 0)) return 0;
  return hn >= (l.y0 ?? 0) && hn <= (l.y1 ?? 1) ? 1 : 0;
}

/** What a projected layer's pixels depend on: re-render only when this changes. */
export const projKey = (l: Layer) => JSON.stringify([l.kind, l.color, l.count, l.width, l.gap, l.offset, l.y0, l.y1, l.side]);

// ------------------------------------------------------------------ undo

export class History {
  private past: string[] = [];
  private future: string[] = [];
  constructor(private now: string, private max = 100) {}
  /** Record a new state (no-op when nothing changed). */
  push(state: string) {
    if (state === this.now) return;
    this.past.push(this.now);
    if (this.past.length > this.max) this.past.shift();
    this.now = state;
    this.future = [];
  }
  undo(): string | null {
    const s = this.past.pop();
    if (s == null) return null;
    this.future.push(this.now);
    this.now = s;
    return s;
  }
  redo(): string | null {
    const s = this.future.pop();
    if (s == null) return null;
    this.past.push(this.now);
    this.now = s;
    return s;
  }
  get canUndo() { return this.past.length > 0; }
  get canRedo() { return this.future.length > 0; }
}

/** The part of a project undo tracks (pictures are kept aside: they only grow). */
export const snapshot = (p: Project) => JSON.stringify({ ...p, images: undefined });
export function restore(p: Project, s: string): Project {
  const o = JSON.parse(s) as Project;
  return { ...o, images: p.images };
}

/** A project read back from storage, or null if it is not one. */
export function loadProject(text: string | null, car: string): Project | null {
  if (!text) return null;
  try {
    const p = JSON.parse(text) as Project;
    if (p?.v !== 1 || p.car !== car || !Array.isArray(p.layers)) return null;
    return { ...newProject(car, p.texture, p.base), ...p, images: p.images ?? {} };
  } catch { return null; }
}

/** Pictures no layer uses any more. */
export function prune(p: Project): Project {
  const used = new Set(p.layers.map((l) => l.img).filter(Boolean));
  return { ...p, images: Object.fromEntries(Object.entries(p.images).filter(([k]) => used.has(k))) };
}

// ------------------------------------------------------------------ server data

export interface TexInfo { name: string; tris: number; w: number; h: number; skins: number }
export interface SkinInfo { id: string; name: string; ours: boolean }
export interface CarInfo { id: string; model: string; preview: string; models: string[]; textures: TexInfo[]; livery: string | null; skins: SkinInfo[] }

export interface MeshPart { texture: string | null; pos: Float32Array; nrm: Float32Array; uv: Float32Array; idx: Uint16Array }

/** The server's mesh (livery.rs mesh_bytes). */
export function parseMesh(buf: ArrayBuffer): MeshPart[] {
  const d = new DataView(buf);
  const magic = String.fromCharCode(d.getUint8(0), d.getUint8(1), d.getUint8(2), d.getUint8(3));
  if (magic !== 'LVM1') throw new Error('not a livery mesh');
  let p = 4;
  const u32 = () => { const v = d.getUint32(p, true); p += 4; return v; };
  const names: string[] = [];
  const dec = new TextDecoder();
  for (let n = u32(); n > 0; n--) {
    const len = u32();
    names.push(dec.decode(new Uint8Array(buf, p, len)));
    p += len;
  }
  const out: MeshPart[] = [];
  for (let n = u32(); n > 0; n--) {
    const t = u32(), nv = u32(), ni = u32();
    const f = (k: number) => { const a = new Float32Array(buf.slice(p, p + k * 4)); p += k * 4; return a; };
    const pos = f(nv * 3), nrm = f(nv * 3), uv = f(nv * 2);
    const idx = new Uint16Array(buf.slice(p, p + ni * 2));
    p += ni * 2 + (ni % 2 ? 2 : 0);
    out.push({ texture: names[t] ?? null, pos, nrm, uv: wrapUv(uv), idx });
  }
  return out;
}

/**
 * kn5 UVs are not kept in 0..1: the MX-5's paint is at v -1..0, which the
 * game's wrapping sampler reads as 0..1. Shift each mesh by whole units so it
 * starts in 0..1 — the same pixels with wrapping on, and the texture's own
 * place for the UV view, the projection pass and taps on the car.
 */
export function wrapUv(uv: Float32Array): Float32Array {
  let mu = Infinity, mv = Infinity;
  for (let i = 0; i < uv.length; i += 2) { mu = Math.min(mu, uv[i]); mv = Math.min(mv, uv[i + 1]); }
  if (!uv.length) return uv;
  const du = -Math.floor(mu + 1e-6), dv = -Math.floor(mv + 1e-6);
  if (!du && !dv) return uv;
  for (let i = 0; i < uv.length; i += 2) { uv[i] += du; uv[i + 1] += dv; }
  return uv;
}

const same = (a: string | null, b: string | null) => (a ?? '').toLowerCase() === (b ?? '').toLowerCase();
export const paintParts = (parts: MeshPart[], texture: string) => parts.filter((m) => same(m.texture, texture));

/** The model's extent along each axis: [min, max] x, y, z. */
export function bounds(parts: MeshPart[]): [number, number][] {
  const b: [number, number][] = [[Infinity, -Infinity], [Infinity, -Infinity], [Infinity, -Infinity]];
  for (const m of parts) for (let i = 0; i < m.pos.length; i++) {
    const a = b[i % 3];
    if (m.pos[i] < a[0]) a[0] = m.pos[i];
    if (m.pos[i] > a[1]) a[1] = m.pos[i];
  }
  return b;
}

/** Unique triangle edges in texture space, for the UV view: [u0, v0, u1, v1] each. */
export function uvEdges(parts: MeshPart[]): Float32Array {
  const seen = new Set<string>();
  const out: number[] = [];
  for (const m of parts) {
    for (let i = 0; i + 2 < m.idx.length; i += 3) {
      for (const [a, b] of [[m.idx[i], m.idx[i + 1]], [m.idx[i + 1], m.idx[i + 2]], [m.idx[i + 2], m.idx[i]]]) {
        const [u0, v0, u1, v1] = [m.uv[a * 2], m.uv[a * 2 + 1], m.uv[b * 2], m.uv[b * 2 + 1]];
        const k = u0 < u1 || (u0 === u1 && v0 <= v1) ? `${u0},${v0},${u1},${v1}` : `${u1},${v1},${u0},${v0}`;
        if (seen.has(k)) continue;
        seen.add(k);
        out.push(u0, v0, u1, v1);
      }
    }
  }
  return new Float32Array(out);
}

// ------------------------------------------------------------------ install

export interface InstallMeta {
  base: string; texture: string; name: string; number: string; driver: string; team: string; country: string;
  project: unknown;
  /** DXT5 (default on the server) or uncompressed. */
  compress?: boolean;
  /** Write over this skin of ours (backed up first). */
  replace?: string;
}

/**
 * The upload livery.rs parse_upload reads: "LVI1", then four u32-length-prefixed
 * parts; "LVI2" with a fifth, the finish mask PNG.
 */
export function uploadBytes(meta: InstallMeta, paint: Uint8Array, preview: Uint8Array, badge: Uint8Array, finish?: Uint8Array): Uint8Array {
  const json = new TextEncoder().encode(JSON.stringify(meta));
  const parts = [json, paint, preview, badge, ...(finish ? [finish] : [])];
  const out = new Uint8Array(4 + parts.reduce((s, x) => s + 4 + x.length, 0));
  out.set([76, 86, 73, finish ? 50 : 49]);
  const d = new DataView(out.buffer);
  let p = 4;
  for (const x of parts) {
    d.setUint32(p, x.length, true);
    out.set(x, p + 4);
    p += 4 + x.length;
  }
  return out;
}

/** The skin folder the server will make for a name (livery.rs skin_id), to show before installing. */
export function skinId(name: string): string {
  let s = 'lt_';
  let gap = false;
  for (const c of name.toLowerCase()) {
    if (/^[a-z0-9]$/.test(c)) {
      if (gap && s.length > 3) s += '_';
      s += c;
      gap = false;
    } else gap = true;
    if (s.length >= 40) break;
  }
  return s.length === 3 ? 'lt_livery' : s;
}

/** "#rrggbb" -> [r, g, b] 0..1. */
export function rgb(hex: string): [number, number, number] {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  const n = m ? parseInt(m[1], 16) : 0;
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

/** A short line naming a layer in the list. */
export function layerLabel(l: Layer): string {
  if (l.sheet) return 'Imported paint';
  if (l.kind === 'number' && l.plate) return `${PLATE_LABEL[l.plate]} “${l.text ?? ''}”`;
  if (l.kind === 'number' || l.kind === 'text') return `${KIND_LABEL[l.kind]} “${l.text ?? ''}”`;
  if (l.kind === 'stripes') return `${l.count ?? 1} stripe${(l.count ?? 1) === 1 ? '' : 's'}`;
  if (l.kind === 'brush') { const n = l.strokes?.length ?? 0; return `Brush · ${n} stroke${n === 1 ? '' : 's'}`; }
  return KIND_LABEL[l.kind];
}
