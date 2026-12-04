// Livery editor, phase 4 (docs/livery-editor.md): how a decal's picture is
// drawn — fonts, number plates, gradient and pattern fills — and the base's
// gradient/pattern in the car's own space (the CPU reference for the shader
// in livery3d.ts). No DOM beyond a 2D canvas; tested in liveryfill.test.ts.

import { rgb, type Fill, type Layer, type Pattern, type Plate } from './liverymodel';

// ------------------------------------------------------------------ fonts

/** The fonts in web/public/fonts (SIL OFL 1.1, listed in NOTICE). */
export interface LiveryFont { id: string; label: string; file: string; weight: string }
export const FONTS: LiveryFont[] = [
  { id: 'russo', label: 'Russo One', file: 'RussoOne-Regular.ttf', weight: '400' },
  { id: 'racing', label: 'Racing Sans One', file: 'RacingSansOne-Regular.ttf', weight: '400' },
  { id: 'audiowide', label: 'Audiowide', file: 'Audiowide-Regular.ttf', weight: '400' },
  { id: 'bebas', label: 'Bebas Neue', file: 'BebasNeue-Regular.ttf', weight: '400' },
  { id: 'orbitron', label: 'Orbitron', file: 'Orbitron-Variable.ttf', weight: '800' },
];
export const fontOf = (id?: string) => FONTS.find((f) => f.id === id) ?? FONTS[0];
/** The CSS family a font is registered under. */
export const fontFamily = (f: LiveryFont) => `LaptraceLivery-${f.id}`;
/** A canvas font string for a layer at `px` pixels. */
export const fontCss = (id: string | undefined, px: number) => {
  const f = fontOf(id);
  return `${f.weight} ${Math.max(1, Math.round(px))}px "${fontFamily(f)}", system-ui, sans-serif`;
};

let fontsLoad: Promise<void> | null = null;
/** Load every livery font once (they are small: 40-150 kB each). */
export function loadFonts(): Promise<void> {
  fontsLoad ??= Promise.all(FONTS.map((f) => new FontFace(fontFamily(f), `url(/fonts/${f.file})`, f.id === 'orbitron' ? { weight: '400 900' } : {})
    .load().then((x) => { document.fonts.add(x); }).catch(() => {}))).then(() => {});
  return fontsLoad;
}

// ------------------------------------------------------------------ gradients and patterns

const fract = (x: number) => x - Math.floor(x);
const SQ3 = Math.sqrt(3);

/**
 * How much of colors[1] a pattern shows at (u, v), in pattern cells (0..1).
 * The shader in livery3d.ts is this, with its edges smoothed.
 */
export function patternAt(p: Pattern, u: number, v: number): number {
  switch (p) {
    case 'chequer': return (Math.floor(u) + Math.floor(v)) & 1 ? 1 : 0;
    case 'pinstripe': return 0.5 - Math.abs(fract(u) - 0.5) < 0.06 ? 1 : 0;
    case 'hex': {
      // honeycomb lines: the distance to the nearest hexagon's centre
      const m = (x: number, k: number) => x - k * Math.floor(x / k);
      const ax = m(u, 1) - 0.5, ay = m(v, SQ3) - SQ3 / 2;
      const bx = m(u - 0.5, 1) - 0.5, by = m(v - SQ3 / 2, SQ3) - SQ3 / 2;
      const [gx, gy] = ax * ax + ay * ay < bx * bx + by * by ? [Math.abs(ax), Math.abs(ay)] : [Math.abs(bx), Math.abs(by)];
      const e = Math.max((gx * 1 + gy * SQ3) / 2, gx);
      return 0.5 - e < 0.05 ? 1 : 0;
    }
    case 'carbon': {
      // a 2x2 weave: tows alternate direction, bright along their middle
      const i = Math.floor(u * 2), j = Math.floor(v * 2), fu = fract(u * 2), fv = fract(v * 2);
      const o = (i + j) & 1;
      const across = o ? fv : fu, along = o ? fu : fv;
      return Math.pow(Math.sin(Math.PI * across), 0.6) * (0.7 + 0.3 * Math.cos(2 * Math.PI * (along - 0.5)));
    }
  }
}

/** A colour along a 2- or 3-stop ramp at t (0..1), as [r, g, b] 0..1. */
export function ramp(colors: string[], t: number): [number, number, number] {
  const c = colors.slice(0, 3).map(rgb);
  if (c.length < 2) return c[0] ?? [0, 0, 0];
  const x = Math.max(0, Math.min(1, t)) * (c.length - 1);
  const k = Math.min(c.length - 2, Math.floor(x)), f = x - k;
  return [0, 1, 2].map((i) => c[k][i] + (c[k + 1][i] - c[k][i]) * f) as [number, number, number];
}

export const newFill = (type: Fill['type'], base: string): Fill => ({
  type, angle: type === 'linear' ? 0 : 0, scale: 0.08, pattern: 'chequer',
  colors: type === 'pattern' ? [base, '#111111'] : [base, '#1d4fd8'],
});

/** Patterns as 2D canvas tiles, 32 px per cell, keyed by pattern and colours. */
const tiles = new Map<string, HTMLCanvasElement>();
const TILE = 32;
export function patternTile(p: Pattern, c0: string, c1: string): HTMLCanvasElement {
  const key = `${p}|${c0}|${c1}`;
  const hit = tiles.get(key);
  if (hit) return hit;
  // whole periods: chequer 2 x 2 cells, hex 1 x sqrt(3) (rounded), the others 1 x 1
  const tw = p === 'chequer' ? TILE * 2 : TILE, th = p === 'chequer' ? TILE * 2 : p === 'hex' ? Math.round(TILE * SQ3) : TILE;
  const ky = p === 'hex' ? (TILE * SQ3) / th : 1;
  const c = document.createElement('canvas');
  c.width = tw;
  c.height = th;
  const x = c.getContext('2d')!;
  const d = x.createImageData(tw, th);
  const [a, b] = [rgb(c0), rgb(c1)];
  for (let y = 0; y < th; y++) for (let i = 0; i < tw; i++) {
    // 3 x 3 samples per pixel: smooth edges
    let k = 0;
    for (let sy = 0; sy < 3; sy++) for (let sx = 0; sx < 3; sx++) k += patternAt(p, (i + (sx + 0.5) / 3) / TILE, ((y + (sy + 0.5) / 3) / TILE) * ky);
    k /= 9;
    const o = (y * tw + i) * 4;
    for (let ch = 0; ch < 3; ch++) d.data[o + ch] = Math.round((a[ch] + (b[ch] - a[ch]) * k) * 255);
    d.data[o + 3] = 255;
  }
  x.putImageData(d, 0, 0);
  tiles.set(key, c);
  return c;
}

/** The canvas fill for a shape's box (w x h, centred on the origin). */
export function fillStyle(x: CanvasRenderingContext2D, f: Fill | undefined, solid: string, w: number, h: number): string | CanvasGradient | CanvasPattern {
  if (!f || f.type === 'solid' || f.colors.length < 2) return solid;
  const stops = (g: CanvasGradient) => { const n = Math.min(3, f.colors.length); f.colors.slice(0, n).forEach((c, i) => g.addColorStop(i / (n - 1), c)); return g; };
  const a = (f.angle * Math.PI) / 180;
  if (f.type === 'linear') {
    const L = Math.abs((w / 2) * Math.cos(a)) + Math.abs((h / 2) * Math.sin(a));
    return stops(x.createLinearGradient(-Math.cos(a) * L, -Math.sin(a) * L, Math.cos(a) * L, Math.sin(a) * L));
  }
  if (f.type === 'radial') return stops(x.createRadialGradient(0, 0, 0, 0, 0, Math.max(w, h) / 2));
  const pat = x.createPattern(patternTile(f.pattern ?? 'chequer', f.colors[0], f.colors[1]), 'repeat');
  if (!pat) return solid;
  const cell = Math.max(2, (f.scale || 0.1) * h);
  pat.setTransform(new DOMMatrix().translate(-w / 2, -h / 2).rotate(f.angle).scale(cell / TILE));
  return pat;
}

// ------------------------------------------------------------------ the base in the car's space

/** The base fill's direction and extent on the car (b: the paint's [min, max] x, y, z). */
export function baseFillFrame(f: Fill, b: [number, number][]) {
  const a = (f.angle * Math.PI) / 180;
  // side view: 0 runs front (+z) to back, 90 bottom to top
  const dir: [number, number, number] = [0, Math.sin(a), -Math.cos(a)];
  const cen: [number, number, number] = [(b[0][0] + b[0][1]) / 2, (b[1][0] + b[1][1]) / 2, (b[2][0] + b[2][1]) / 2];
  const half: [number, number, number] = [Math.max(1e-3, (b[0][1] - b[0][0]) / 2), Math.max(1e-3, (b[1][1] - b[1][0]) / 2), Math.max(1e-3, (b[2][1] - b[2][0]) / 2)];
  return { dir, cen, half };
}

/** Which two car axes a pattern is laid on for a surface facing `n` (the plane it is most face-on to). */
export function patternPlane(p: [number, number, number], n: [number, number, number]): [number, number] {
  const [ax, ay, az] = n.map(Math.abs);
  if (ax >= ay && ax >= az) return [p[2], p[1]];
  if (ay >= az) return [p[0], p[2]];
  return [p[0], p[1]];
}

/** The base fill's colour at a car point (0..1 rgb): what the GPU pass paints. */
export function baseFillAt(f: Fill, b: [number, number][], p: [number, number, number], n: [number, number, number]): [number, number, number] {
  const { dir, cen, half } = baseFillFrame(f, b);
  const d = [p[0] - cen[0], p[1] - cen[1], p[2] - cen[2]];
  if (f.type === 'linear') {
    const ext = Math.abs(dir[0]) * half[0] + Math.abs(dir[1]) * half[1] + Math.abs(dir[2]) * half[2];
    return ramp(f.colors, (d[0] * dir[0] + d[1] * dir[1] + d[2] * dir[2]) / (2 * ext) + 0.5);
  }
  if (f.type === 'radial') return ramp(f.colors, Math.hypot(d[0] / half[0], d[1] / half[1], d[2] / half[2]));
  if (f.type === 'pattern') {
    const [u, v] = patternPlane(p, n);
    const s = Math.max(0.005, f.scale || 0.08);
    const k = patternAt(f.pattern ?? 'chequer', u / s, v / s);
    const [c0, c1] = [rgb(f.colors[0]), rgb(f.colors[1] ?? f.colors[0])];
    return [0, 1, 2].map((i) => c0[i] + (c1[i] - c0[i]) * k) as [number, number, number];
  }
  return rgb(f.colors[0]);
}

/** What the base fill's pixels depend on. */
export const baseFillKey = (f: Fill) => JSON.stringify([f.type, f.colors, f.angle, f.pattern, f.scale]);

// ------------------------------------------------------------------ number plates and text

/** Where the number sits on a plate, as fractions of the plate: centre y (from the middle) and its box. */
export const PLATE_BOX: Record<Plate, { cy: number; w: number; h: number }> = {
  circle: { cy: 0, w: 0.64, h: 0.5 },
  square: { cy: 0, w: 0.78, h: 0.6 },
  endurance: { cy: 0.12, w: 0.84, h: 0.56 },
};
/** The endurance plate's class band: its share of the plate's height, along the top. */
export const CLASS_BAND = 0.24;

/** Text fitted in a w x h box centred on the origin: stretched to fill it, or kept in proportion. */
function drawText(x: CanvasRenderingContext2D, l: Layer, w: number, h: number, keepRatio: boolean) {
  const t = l.text ?? '';
  if (!t) return;
  x.save();
  x.font = fontCss(l.font, h);
  x.textAlign = 'center';
  x.textBaseline = 'alphabetic';
  const mt = x.measureText(t);
  const tw = Math.max(1, mt.actualBoundingBoxLeft + mt.actualBoundingBoxRight);
  const th = Math.max(1, mt.actualBoundingBoxAscent + mt.actualBoundingBoxDescent);
  let [sx, sy] = [w / tw, h / th];
  if (keepRatio) sx = sy = Math.min(sx, sy);
  x.scale(sx, sy);
  const dy = (mt.actualBoundingBoxAscent - mt.actualBoundingBoxDescent) / 2;
  const dx = (mt.actualBoundingBoxLeft - mt.actualBoundingBoxRight) / 2;
  if ((l.outline ?? 0) > 0) {
    x.lineJoin = 'round';
    x.lineWidth = (l.outline ?? 0) * th * 2;
    x.strokeStyle = l.color2;
    x.strokeText(t, dx, dy);
  }
  x.fillStyle = l.color;
  x.fillText(t, dx, dy);
  x.restore();
}

/** A number on its plate, the plate filling the w x h box. */
function drawPlate(x: CanvasRenderingContext2D, l: Layer, w: number, h: number) {
  const plate = l.plate!;
  x.save();
  x.beginPath();
  if (plate === 'circle') x.ellipse(0, 0, w / 2, h / 2, 0, 0, Math.PI * 2);
  else x.roundRect(-w / 2, -h / 2, w, h, Math.min(w, h) * (plate === 'square' ? 0.18 : 0.08));
  x.fillStyle = l.plateColor ?? '#ffffff';
  x.fill();
  if (plate === 'endurance') {
    x.clip();
    x.fillStyle = l.classColor ?? '#e0262b';
    x.fillRect(-w / 2, -h / 2, w, h * CLASS_BAND);
  }
  x.restore();
  const b = PLATE_BOX[plate];
  x.save();
  x.translate(0, b.cy * h);
  drawText(x, l, w * b.w, h * b.h, true);
  x.restore();
}

/** A decal's picture, centred on the origin, w x h pixels (rotation and mirror are the caller's). */
export function drawDecalShape(x: CanvasRenderingContext2D, l: Layer, w: number, h: number, pic: (id: string) => CanvasImageSource | undefined) {
  if (l.kind === 'rect') {
    x.fillStyle = fillStyle(x, l.fill, l.color, w, h);
    x.beginPath();
    x.roundRect(-w / 2, -h / 2, w, h, Math.max(0, Math.min(0.5, l.round ?? 0)) * Math.min(w, h));
    x.fill();
  } else if (l.kind === 'circle') {
    x.fillStyle = fillStyle(x, l.fill, l.color, w, h);
    x.beginPath();
    x.ellipse(0, 0, w / 2, h / 2, 0, 0, Math.PI * 2);
    x.fill();
  } else if (l.kind === 'number' && l.plate) {
    drawPlate(x, l, w, h);
  } else if (l.kind === 'number' || l.kind === 'text') {
    drawText(x, l, w, h, false);
  } else if (l.kind === 'image' && l.img) {
    const img = pic(l.img);
    if (img) x.drawImage(img, -w / 2, -h / 2, w, h);
  }
}
