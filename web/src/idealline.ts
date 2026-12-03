// The game's own ideal racing line (#204): EVO's ideal line from its content
// package, AC's AI line from fast_lane.ai (GET /api/ideal-line). One toggle
// shows or hides it on the track map, the road-scale follow view and the
// corner views; the corner cards say how far each lap was from it at the apex.

import './idealline.css';

export interface IdealLine {
  /** World (x, z) per point, in driving order. */
  points: [number, number][];
  d: number[];
  length: number;
  source: string;
}

type Project = (x: number, z: number) => [number, number];

export const IDEAL_COLOR = '#f2d64b';
const KEY = 'laptrace.idealLine';

export async function fetchIdealLine(game: string, track: string, layout: string): Promise<IdealLine | null> {
  const q = `game=${encodeURIComponent(game)}&track=${encodeURIComponent(track)}&layout=${encodeURIComponent(layout)}`;
  try {
    const r = await fetch(`/api/ideal-line?${q}`);
    if (!r.ok) return null;
    const l = (await r.json()) as IdealLine;
    return l.points?.length > 1 ? l : null;
  } catch {
    return null;
  }
}

/** Shown unless turned off (remembered in this browser). */
export function idealShown(): boolean {
  try {
    return localStorage.getItem(KEY) !== 'off';
  } catch {
    return true;
  }
}

function saveShown(on: boolean) {
  try {
    localStorage.setItem(KEY, on ? 'on' : 'off');
  } catch { /* private mode */ }
}

/**
 * Signed sideways distance (m) of (x, z) from the line, + = the driver's left
 * of it, with the nearest point's index. AC/EVO's world is left-handed: the
 * driver's left of a heading (fx, fz) is (fz, -fx).
 */
export function offsetFromLine(line: IdealLine, x: number, z: number): { off: number; i: number; gap: number } {
  const p = line.points, n = p.length;
  let i = 0, best = Infinity;
  for (let j = 0; j < n; j++) {
    const dd = (p[j][0] - x) ** 2 + (p[j][1] - z) ** 2;
    if (dd < best) { best = dd; i = j; }
  }
  const a = p[(i - 1 + n) % n], b = p[(i + 1) % n];
  const fx = b[0] - a[0], fz = b[1] - a[1];
  const len = Math.hypot(fx, fz) || 1;
  const off = ((x - p[i][0]) * fz - (z - p[i][1]) * fx) / len;
  return { off, i, gap: Math.sqrt(best) };
}

/** Lines further than this from the ideal line are on another part of the track. */
const MAX_GAP_M = 30;

/**
 * Distance from the ideal line at distance `d` of a lap, + = on the inside of
 * a corner turning `dir`, − = outside. Null when the lap is nowhere near it.
 */
export function insideOfIdeal(line: IdealLine, r: { d: number[]; x: number[]; z: number[] }, d: number, dir: 'L' | 'R' | string | undefined): number | null {
  if (!r.d.length || (dir !== 'L' && dir !== 'R')) return null;
  const step = r.d[1] - r.d[0] || 2;
  const k = Math.min(r.d.length - 1, Math.max(0, Math.round(d / step)));
  const { off, gap } = offsetFromLine(line, r.x[k], r.z[k]);
  if (gap > MAX_GAP_M) return null;
  return dir === 'L' ? off : -off;
}

export function fmtInside(v: number): string {
  if (Math.abs(v) < 0.25) return 'on it';
  return `${Math.abs(v).toFixed(1)} m ${v > 0 ? 'inside' : 'outside'}`;
}

export function drawLine(ctx: CanvasRenderingContext2D, project: Project, line: IdealLine, width: number, dash: number[]) {
  ctx.save();
  ctx.strokeStyle = IDEAL_COLOR;
  ctx.globalAlpha = 0.9;
  ctx.lineWidth = width;
  ctx.lineCap = ctx.lineJoin = 'round';
  ctx.setLineDash(dash);
  ctx.beginPath();
  line.points.forEach(([x, z], i) => {
    const [px, py] = project(x, z);
    if (i === 0) ctx.moveTo(px, py); else ctx.lineTo(px, py);
  });
  ctx.closePath();
  ctx.stroke();
  ctx.restore();
}

/** What the compare page's map, follow view and corner views share. */
export interface IdealLayer {
  line: IdealLine | null;
  /** Track map (small scale): thin. */
  drawMap(ctx: CanvasRenderingContext2D, project: Project): void;
  /** Road-scale views. */
  drawRoad(ctx: CanvasRenderingContext2D, project: Project): void;
  /** Called again whenever the toggle changes. */
  onChange(fn: () => void): void;
  /** The "Ideal line" switch (empty when the game has no line for this track). */
  toggle: HTMLElement;
  /** "Ideal line at the apex: B 1.2 m inside (A on it)", or an empty span. */
  apexFacts(c: { apexD: number; dir?: string; line?: { apex: { d: number } } }, ra: { d: number[]; x: number[]; z: number[] }, rb: { d: number[]; x: number[]; z: number[] }): HTMLElement;
}

export function idealLayer(line: IdealLine | null): IdealLayer {
  let on = idealShown();
  const subs: (() => void)[] = [];
  const toggle = document.createElement('label');
  toggle.className = 'ideal-toggle';
  if (line) {
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.checked = on;
    box.onchange = () => {
      on = box.checked;
      saveShown(on);
      for (const f of subs) f();
    };
    const sw = document.createElement('span');
    sw.className = 'ideal-swatch';
    toggle.title = line.source;
    toggle.append(box, sw, document.createTextNode('Ideal line'));
  } else {
    toggle.hidden = true;
  }
  return {
    line,
    drawMap(ctx, project) {
      if (line && on) drawLine(ctx, project, line, 1.5, [4, 3]);
    },
    drawRoad(ctx, project) {
      if (line && on) drawLine(ctx, project, line, 2, [8, 6]);
    },
    onChange(fn) {
      subs.push(fn);
    },
    toggle,
    apexFacts(c, ra, rb) {
      const box = document.createElement('div');
      box.className = 'facts muted ideal-apex';
      if (!line) return box;
      const d = c.line?.apex.d ?? c.apexD;
      const b = insideOfIdeal(line, rb, d, c.dir);
      const a = insideOfIdeal(line, ra, d, c.dir);
      if (b == null) return box;
      const sw = document.createElement('span');
      sw.className = 'ideal-swatch';
      box.append(sw, `Ideal line at the apex: B ${fmtInside(b)}${a != null ? ` (A ${fmtInside(a)})` : ''}`);
      return box;
    },
  };
}
