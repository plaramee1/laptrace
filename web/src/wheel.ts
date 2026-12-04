// Wheel health (#309): per car, what the force feedback, the steering and the
// pedals are doing wrong, and a map of where the FFB clips and where the
// steering runs out of lock. Data from /api/wheel and /api/wheel/map
// (crates/server/src/ffbhealth.rs).

import './wheel.css';
import { pretty } from './api';
import { pageHead } from './pagehead';
import { compareBlock, fixBlock, restoreBlock, type Compare, type FixStatus, type Suggestion } from './wheelfix';

export type Level = 'warn' | 'info' | 'ok' | 'none';

export interface Finding {
  key: string;
  level: Level;
  title: string;
  detail: string;
}

export interface TrackRef { track: string; layout: string; laps: number }

export interface CarHealth {
  game: string;
  car: string;
  laps: number;
  ffb_laps: number;
  findings: Finding[];
  tracks: TrackRef[];
  suggestions: Suggestion[];
  change: Compare | null;
}

export interface AcControls {
  input: string;
  lock: number | null;
  ff_gain: number | null;
  filter_ff: number | null;
  min_ff: number | null;
  steer_filter: number | null;
  steer_gamma: number | null;
  brake_gamma: number | null;
  throttle_gamma: number | null;
}

export interface Health { cars: CarHealth[]; ac_controls: AcControls | null }

export interface CornerHealth { n: number; dir: string; x: number; z: number; clip_s_per_lap: number; clip_laps: number; lock_laps: number }
export interface Spot { kind: 'clip' | 'lock'; x: number; z: number; ms: number }
export interface WheelMap { laps: number; ffb_laps: number; outline: [number, number][]; corners: CornerHealth[]; spots: Spot[] }

export interface Pick { game: string; car: string; track: string; layout: string }

// ------------------------------------------------------------------ logic (tested)

/** The car's overall state: its worst finding that has data. */
export function overall(f: Finding[]): Level {
  for (const l of ['warn', 'info', 'ok'] as Level[]) if (f.some((x) => x.level === l)) return l;
  return 'none';
}

export const LEVEL_LABEL: Record<Level, string> = { warn: 'Fix', info: 'Check', ok: 'OK', none: 'No data' };

/** "2 to fix, 1 to check" / "All good". */
export function summary(f: Finding[]): string {
  const w = f.filter((x) => x.level === 'warn').length;
  const i = f.filter((x) => x.level === 'info').length;
  const parts = [w ? `${w} to fix` : '', i ? `${i} to check` : ''].filter(Boolean);
  if (parts.length) return parts.join(', ');
  return f.some((x) => x.level === 'ok') ? 'All good' : 'No data yet';
}

export function wheelHash(p: Pick): string {
  return `#/wheel?${new URLSearchParams({ game: p.game, car: p.car, track: p.track, layout: p.layout })}`;
}

export function parseWheelHash(hash: string): Pick | null {
  const i = hash.indexOf('?');
  if (i < 0) return null;
  const q = new URLSearchParams(hash.slice(i + 1));
  const game = q.get('game'), car = q.get('car'), track = q.get('track');
  if (!game || !car || !track) return null;
  return { game, car, track, layout: q.get('layout') ?? '' };
}

export interface View { minX: number; minZ: number; scale: number; w: number; h: number }

/** Fit the track into a box of width `W` keeping its shape (AC world: x right, +z down). */
export function fitView(pts: [number, number][], W: number, pad = 16): View | null {
  if (pts.length < 2) return null;
  let minX = Infinity, maxX = -Infinity, minZ = Infinity, maxZ = -Infinity;
  for (const [x, z] of pts) {
    minX = Math.min(minX, x); maxX = Math.max(maxX, x);
    minZ = Math.min(minZ, z); maxZ = Math.max(maxZ, z);
  }
  const spanX = Math.max(maxX - minX, 1), spanZ = Math.max(maxZ - minZ, 1);
  const scale = (W - 2 * pad) / spanX;
  const h = Math.min(spanZ * scale + 2 * pad, W * 1.2);
  const s = Math.min(scale, (h - 2 * pad) / spanZ);
  return { minX: minX - pad / s, minZ: minZ - pad / s, scale: s, w: W, h };
}

export function project(v: View, x: number, z: number): [number, number] {
  return [(x - v.minX) * v.scale, (z - v.minZ) * v.scale];
}

/** Corners worth naming on the map, worst first. */
export function badCorners(cs: CornerHealth[]): CornerHealth[] {
  return cs.filter((c) => c.clip_laps > 0 || c.lock_laps > 0)
    .sort((a, b) => b.clip_s_per_lap - a.clip_s_per_lap || b.lock_laps - a.lock_laps || a.n - b.n);
}

// ------------------------------------------------------------------ page

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function svg(tag: string, attrs: Record<string, string | number> = {}, ...kids: Node[]) {
  const e = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  e.append(...kids);
  return e;
}

const where = (t: { track: string; layout: string }) => `${pretty(t.track)}${t.layout ? ' · ' + pretty(t.layout) : ''}`;

function card(c: CarHealth, pick: Pick | null, st: FixStatus | null, reload: () => void): HTMLElement {
  const lvl = overall(c.findings);
  const rows = el('ul', { class: 'wh-findings' });
  for (const f of c.findings) {
    rows.append(el('li', { class: `wh-f ${f.level}` },
      el('span', { class: `chip wh-lvl ${f.level}` }, LEVEL_LABEL[f.level]),
      el('div', {}, el('div', { class: 'wh-ft' }, f.title), f.detail ? el('div', { class: 'wh-fd muted' }, f.detail) : '')));
  }
  const tracks = el('div', { class: 'wh-tracks' }, el('span', { class: 'muted' }, 'Map: '));
  for (const t of c.tracks) {
    const p = { game: c.game, car: c.car, track: t.track, layout: t.layout };
    const on = pick && pick.game === c.game && pick.car === c.car && pick.track === t.track && pick.layout === t.layout;
    tracks.append(el('a', { class: `btn sm ${on ? '' : 'ghost'}`, href: wheelHash(p) }, `${where(t)} (${t.laps})`));
  }
  return el('section', { class: `panel wh-card ${lvl}` },
    el('div', { class: 'wh-head' },
      el('h2', {}, pretty(c.car)),
      el('span', { class: 'muted' }, `${c.game.toUpperCase()} · ${c.laps} lap${c.laps === 1 ? '' : 's'} · FFB on ${c.ffb_laps}`),
      el('span', { class: `chip wh-lvl ${lvl}` }, summary(c.findings))),
    rows, fixBlock(c.game, c.car, c.suggestions ?? [], st, reload) ?? '', c.change ? compareBlock(c.change) : '', tracks);
}

function mapView(m: WheelMap, p: Pick): HTMLElement {
  const box = el('section', { class: 'panel wh-map' }, el('h2', {}, `${pretty(p.car)} at ${where(p)}`));
  const v = fitView(m.outline, 720, 28);
  if (!v) {
    box.append(el('p', { class: 'muted' }, 'No laps with a track line here.'));
    return box;
  }
  const plot = svg('svg', { viewBox: `0 0 ${v.w} ${v.h}`, class: 'wh-svg' });
  const d = m.outline.map(([x, z], i) => { const [X, Y] = project(v, x, z); return `${i ? 'L' : 'M'}${X.toFixed(1)},${Y.toFixed(1)}`; }).join('');
  plot.append(svg('path', { d, class: 'wh-line' }));
  for (const s of m.spots) {
    const [X, Y] = project(v, s.x, s.z);
    plot.append(svg('circle', { cx: X.toFixed(1), cy: Y.toFixed(1), r: s.kind === 'clip' ? Math.min(9, 3 + s.ms / 150) : 4, class: `wh-spot ${s.kind}` }));
  }
  for (const c of m.corners) {
    const [X, Y] = project(v, c.x, c.z);
    const bad = c.clip_laps > 0 || c.lock_laps > 0;
    plot.append(svg('text', { x: (X + 8).toFixed(1), y: (Y - 6).toFixed(1), class: `wh-turn${bad ? ' bad' : ''}` }, document.createTextNode(`T${c.n}`)));
  }
  box.append(plot, el('div', { class: 'wh-legend muted' },
    el('span', { class: 'dot clip' }), ' FFB at full force ', el('span', { class: 'dot lock' }), ' steering at full lock',
    ` · ${m.laps} lap${m.laps === 1 ? '' : 's'}, ${m.ffb_laps} with FFB`));
  const bad = badCorners(m.corners);
  if (bad.length) {
    const t = el('table', { class: 'wh-corners' }, el('tr', {}, ...['Corner', 'FFB clipping', 'Full lock'].map((h) => el('th', {}, h))));
    for (const c of bad) {
      t.append(el('tr', {},
        el('td', {}, `T${c.n}${c.dir ? ' ' + c.dir : ''}`),
        el('td', { class: 'num' }, c.clip_laps ? `${c.clip_s_per_lap.toFixed(2)} s a lap (${c.clip_laps}/${m.ffb_laps} laps)` : '—'),
        el('td', { class: 'num' }, c.lock_laps ? `${c.lock_laps}/${m.laps} laps` : '—')));
    }
    box.append(t);
  } else {
    box.append(el('p', { class: 'muted' }, m.ffb_laps ? 'No corner clips or runs out of lock.' : 'No corner runs out of lock. No FFB recorded here yet.'));
  }
  return box;
}

function settings(c: AcControls, st: FixStatus | null, reload: () => void): HTMLElement {
  const f = (v: number | null, unit = '') => (v == null ? '—' : `${v}${unit}`);
  const items: [string, string][] = [
    ['Rotation', f(c.lock, '°')], ['FFB gain', f(c.ff_gain)], ['FFB filter', f(c.filter_ff)], ['Min force', f(c.min_ff)],
    ['Steering filter', f(c.steer_filter)], ['Steering gamma', f(c.steer_gamma)], ['Brake gamma', f(c.brake_gamma)], ['Throttle gamma', f(c.throttle_gamma)],
  ];
  return el('section', { class: 'panel wh-ac' }, el('h2', {}, 'AC wheel settings'),
    el('div', { class: 'wh-kv' }, ...items.map(([k, v]) => el('div', { class: 'stat' }, el('div', { class: 'lbl' }, k), el('div', { class: 'wh-v' }, v)))),
    el('p', { class: 'muted hint' }, 'From AC\'s controls.ini. laptrace changes it only when you press Apply.'),
    (st && restoreBlock(st, reload)) ?? '');
}

export async function showWheel(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Checking your wheel…'));
  const pick = parseWheelHash(location.hash);
  let h: Health;
  let m: WheelMap | null = null;
  let st: FixStatus | null = null;
  try {
    st = await fetch('/api/wheel/status').then((r) => (r.ok ? r.json() : null), () => null);
    const r = await fetch('/api/wheel');
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    h = await r.json();
    if (pick) {
      const q = new URLSearchParams({ game: pick.game, car: pick.car, track: pick.track, layout: pick.layout });
      const rm = await fetch(`/api/wheel/map?${q}`);
      if (rm.ok) m = await rm.json();
    }
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load wheel health: ${e}`));
    return;
  }
  const page = el('div', { class: 'wheel-page' }, pageHead({ title: 'Wheel health', sub: 'Force feedback, steering and pedals, per car, from your laps.' }));
  if (h.cars.length === 0) page.append(el('p', { class: 'muted' }, 'No laps yet.'));
  if (pick && m) page.append(mapView(m, pick));
  const grid = el('div', { class: 'wh-grid' });
  const reload = () => void showWheel(app);
  for (const c of h.cars) grid.append(card(c, pick, st, reload));
  page.append(grid);
  if (h.ac_controls) page.append(settings(h.ac_controls, st, reload));
  app.replaceChildren(page);
}
