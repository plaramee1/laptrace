// RL driver: start from the pits (#98). The pit-exit path that
// ml/laptrace_ml/pitout.py averaged from the player's own pit exits, drawn over
// the racing line and track edges around it (GET /api/mldrive/pitout), with
// the live car on it; and the small helpers the drive card uses for the
// "Start from the pits" option and the driver's phase.

import './mlpitout.css';

export interface Departure {
  laps: number[];
  metres: number;
  seconds: number;
  end: string;
  max_kmh: number;
  xz?: [number, number][];
}

export interface PitoutFile {
  combo: string;
  x: number[];
  z: number[];
  v: number[];
  /** 0 = the player's laps averaged, 1 = a merge onto the line nobody drove, 2 = the racing line. */
  src: number[];
  count?: number[];
  handover_from: number;
  length_m: number;
  pit_limit_kmh: number;
  merge?: 'driven' | 'synthetic';
  made?: string;
  departures?: Departure[];
  line?: [number, number][];
  left?: [number, number][];
  right?: [number, number][];
}

type Snap = {
  connected?: boolean;
  graphics?: { is_in_pit?: number | boolean; is_in_pit_lane?: number | boolean; coords?: number[] } | null;
  cars?: { cars?: { ai?: boolean; in_pitlane?: boolean }[] } | null;
} | null;

/** The car is in the pits (EVO: is_in_pit stays 0, so cars[].in_pitlane too, as drive.py). */
export function inPits(snap: Snap): boolean {
  if (!snap?.connected) return false;
  const g = snap.graphics;
  if (g && (g.is_in_pit || g.is_in_pit_lane)) return true;
  const me = snap.cars?.cars?.find((c) => !c.ai);
  return !!me?.in_pitlane;
}

/** The live car's x, z, or null. */
export function carXZ(snap: Snap): [number, number] | null {
  const c = snap?.connected ? snap.graphics?.coords : null;
  return c && c.length >= 3 ? [c[0], c[2]] : null;
}

export const PHASES: Record<string, string> = { 'pit exit': 'Pit exit', handover: 'Handing over', rl: 'RL' };

export function phaseLabel(p: string | null | undefined): string | null {
  return p ? PHASES[p] ?? p : null;
}

/** The phase chips while driving from the pits: done, now, or to come. */
export function phaseSteps(p: string | null | undefined): { label: string; state: 'done' | 'now' | 'next' }[] {
  const keys = Object.keys(PHASES);
  const at = p ? keys.indexOf(p) : -1;
  if (at < 0) return [];
  return keys.map((k, i) => ({ label: PHASES[k], state: i < at ? 'done' : i === at ? 'now' : 'next' }));
}

/** One line under the map: what the path is made of. */
export function pitoutSummary(f: PitoutFile): string {
  const deps = f.departures ?? [];
  const laps = deps.flatMap((d) => d.laps);
  const demoM = f.src.filter((s) => s === 0).length;
  const from = deps.length ? `${deps.length} of your pit exit${deps.length > 1 ? 's' : ''} (lap${laps.length > 1 ? 's' : ''} ${laps.join(', ')})` : 'your pit exits';
  const merge = f.merge === 'synthetic'
    ? ` The last ${Math.round(f.length_m - demoM)} m onto the racing line were never driven: added to join the line, check it the first time.`
    : '';
  return `${Math.round(demoM)} m averaged from ${from}. Hands over to the RL policy from ${Math.round(f.handover_from)} m.${merge}`;
}

/** Map world (x right, +z down the screen, as the rest of laptrace) into a w x h box. */
export function fitView(pts: [number, number][], w: number, h: number, pad = 12): (p: [number, number]) => [number, number] {
  let x0 = Infinity, x1 = -Infinity, z0 = Infinity, z1 = -Infinity;
  for (const [x, z] of pts) {
    x0 = Math.min(x0, x); x1 = Math.max(x1, x);
    z0 = Math.min(z0, z); z1 = Math.max(z1, z);
  }
  if (!Number.isFinite(x0)) return () => [w / 2, h / 2];
  const k = Math.min((w - 2 * pad) / Math.max(x1 - x0, 1), (h - 2 * pad) / Math.max(z1 - z0, 1));
  const ox = (w - k * (x1 - x0)) / 2, oz = (h - k * (z1 - z0)) / 2;
  return ([x, z]) => [ox + (x - x0) * k, oz + (z - z0) * k];
}

/** The path split into runs of the same src, each an SVG points string. */
export function runs(f: PitoutFile, map: (p: [number, number]) => [number, number]): { src: number; points: string }[] {
  const out: { src: number; points: string }[] = [];
  let cur: { src: number; pts: string[] } | null = null;
  for (let i = 0; i < f.x.length; i++) {
    const [a, b] = map([f.x[i], f.z[i]]);
    const s = `${a.toFixed(1)},${b.toFixed(1)}`;
    if (!cur || cur.src !== f.src[i]) {
      if (cur) out.push({ src: cur.src, points: cur.pts.join(' ') });
      cur = { src: f.src[i], pts: cur ? [cur.pts[cur.pts.length - 1], s] : [s] };
    } else cur.pts.push(s);
  }
  if (cur) out.push({ src: cur.src, points: cur.pts.join(' ') });
  return out;
}

const NS = 'http://www.w3.org/2000/svg';
function svgEl(tag: string, attrs: Record<string, string | number>): SVGElement {
  const e = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  return e;
}

function line(pts: [number, number][] | undefined, map: (p: [number, number]) => [number, number], cls: string): SVGElement | null {
  if (!pts?.length) return null;
  return svgEl('polyline', { class: cls, points: pts.map((p) => map(p).map((v) => v.toFixed(1)).join(',')).join(' ') });
}

export interface PitoutPanel {
  el: HTMLElement;
  setCombo(combo: string | null): void;
  stop(): void;
}

const W = 640, H = 360;

export function mlpitoutPanel(): PitoutPanel {
  const h = document.createElement('h2');
  h.className = 'mld-h';
  h.textContent = 'Pit exit';
  const note = document.createElement('p');
  note.className = 'mlp-note muted';
  const svg = svgEl('svg', { class: 'mlp-map', viewBox: `0 0 ${W} ${H}`, preserveAspectRatio: 'xMidYMid meet' }) as SVGSVGElement;
  const legend = document.createElement('div');
  legend.className = 'mlp-legend';
  legend.innerHTML = '<span class="k demo"></span>your pit exits, averaged <span class="k merge"></span>joins the line (not driven) '
    + '<span class="k line"></span>racing line <span class="k dep"></span>each exit <span class="k car"></span>car';
  const el = document.createElement('div');
  el.className = 'mld-card mlp-card';
  el.append(h, note, svg, legend);

  let combo: string | null = null;
  let file: PitoutFile | null = null;
  let map: ((p: [number, number]) => [number, number]) | null = null;
  let carDot: SVGElement | null = null;
  let stopped = false;

  const draw = () => {
    svg.replaceChildren();
    if (!file) return;
    const f = file;
    const path: [number, number][] = f.x.map((x, i) => [x, f.z[i]]);
    map = fitView(path, W, H, 40);
    const m = map;
    for (const [pts, cls] of [[f.left, 'edge'], [f.right, 'edge'], [f.line, 'rline']] as const) {
      const e = line(pts, m, `mlp-${cls}`);
      if (e) svg.append(e);
    }
    for (const d of f.departures ?? []) {
      const e = line(d.xz, m, 'mlp-dep');
      if (e) svg.append(e);
    }
    for (const r of runs(f, m)) svg.append(svgEl('polyline', { class: `mlp-path src${r.src}`, points: r.points }));
    const hi = Math.min(Math.round(f.handover_from), f.x.length - 1);
    const [hx, hz] = m([f.x[hi], f.z[hi]]);
    svg.append(svgEl('circle', { class: 'mlp-hand', cx: hx, cy: hz, r: 6 }));
    const lab = svgEl('text', { class: 'mlp-label', x: hx + 9, y: hz - 8 });
    lab.textContent = `RL from here · ${Math.round(f.v[hi])} km/h`;
    svg.append(lab);
    const [sx, sz] = m([f.x[0], f.z[0]]);
    svg.append(svgEl('rect', { class: 'mlp-box', x: sx - 5, y: sz - 5, width: 10, height: 10 }));
    const bl = svgEl('text', { class: 'mlp-label', x: sx + 9, y: sz + 14 });
    bl.textContent = 'pit box';
    svg.append(bl);
    carDot = svgEl('circle', { class: 'mlp-car', cx: -20, cy: -20, r: 5 });
    svg.append(carDot);
  };

  const load = async () => {
    if (!combo) {
      file = null;
      note.textContent = 'No model picked.';
      el.classList.add('empty');
      draw();
      return;
    }
    const want = combo;
    let f: PitoutFile | null = null;
    try {
      const r = await fetch(`/api/mldrive/pitout?combo=${encodeURIComponent(want)}`);
      f = r.ok ? ((await r.json()) as PitoutFile) : null;
    } catch {
      f = null;
    }
    if (stopped || want !== combo) return;
    file = f;
    el.classList.toggle('empty', !f);
    note.textContent = f ? pitoutSummary(f)
      : `No pit-exit path for ${want}: it can only take over on the racing line. Record a lap that leaves the pits, then run pitout.py extract.`;
    draw();
  };

  const tick = async () => {
    if (!file || !map || !carDot) return;
    try {
      const r = await fetch('/api/live');
      const xz = r.ok ? carXZ(await r.json()) : null;
      if (xz && carDot) {
        const [cx, cz] = map(xz);
        const inside = cx >= 0 && cx <= W && cz >= 0 && cz <= H;
        carDot.setAttribute('cx', String(inside ? cx : -20));
        carDot.setAttribute('cy', String(inside ? cz : -20));
      }
    } catch {
      /* the map just keeps the last position */
    }
  };
  const t = setInterval(() => void tick(), 500);

  return {
    el,
    setCombo(c) {
      if (c === combo) return;
      combo = c;
      void load();
    },
    stop() {
      stopped = true;
      clearInterval(t);
    },
  };
}
