// Progress over time (#53): per car/track, your PB so far and each session's
// best and average across days, and where the time came from between the
// first and the latest session.

import './progress.css';
import { fmtDelta, fmtLap, pretty } from './api';
import { pageHead } from './pagehead';

export interface ComboRef {
  game: string;
  track: string;
  layout: string;
  car: string;
  last_driven: number;
  sessions: number;
}

export interface ProgressPoint {
  key: number;
  start_ms: number;
  end_ms: number;
  lap_count: number;
  valid_laps: number;
  best_ms: number | null;
  best_lap_id: number | null;
  avg_ms: number | null;
  /** PB at the end of this session. */
  pb_ms: number | null;
}

export interface GainPart {
  label: string;
  first_ms: number;
  latest_ms: number;
  delta_ms: number;
}

export interface Gain {
  from_key: number;
  to_key: number;
  from_lap_id: number;
  to_lap_id: number;
  from_ms: number;
  to_ms: number;
  delta_ms: number;
  sessions: number;
  by: 'sector' | 'third' | 'none';
  parts: GainPart[];
}

export interface Progress {
  combos: ComboRef[];
  combo: ComboRef | null;
  sessions: ProgressPoint[];
  gain: Gain | null;
}

type ComboId = Pick<ComboRef, 'game' | 'track' | 'layout' | 'car'>;

// ------------------------------------------------------------------ maths (tested)

/** Link to the progress page of one car/track. */
export function progressHash(c: ComboId): string {
  const q = new URLSearchParams({ game: c.game, track: c.track, layout: c.layout, car: c.car });
  return `#/progress?${q}`;
}

/** The car/track asked for in a #/progress hash (null fields when none). */
export function parseProgressHash(hash: string): Partial<ComboId> {
  const i = hash.indexOf('?');
  if (i < 0) return {};
  const q = new URLSearchParams(hash.slice(i + 1));
  const out: Partial<ComboId> = {};
  for (const k of ['game', 'track', 'layout', 'car'] as const) {
    const v = q.get(k);
    if (v != null) out[k] = v;
  }
  return out;
}

/** Seconds with a sign: 1 decimal from a second up, 2 below. */
export function signedSecs(ms: number): string {
  const a = Math.abs(ms) / 1000;
  const s = a >= 1 ? a.toFixed(1) : a.toFixed(2);
  const sign = ms < 0 ? '−' : ms > 0 ? '+' : '±';
  return `${sign}${s}`;
}

/** Below this the change reads as "no change". */
export const SAME_MS = 50;

/** "−1.6 s over 3 sessions, most of it in sector 2 (−0.9)". */
export function gainText(g: Gain): string {
  const head = `${signedSecs(g.delta_ms)} s over ${g.sessions} sessions`;
  if (Math.abs(g.delta_ms) < SAME_MS) return `No real change over ${g.sessions} sessions (${signedSecs(g.delta_ms)} s)`;
  if (g.parts.length === 0) return head;
  const dir = Math.sign(g.delta_ms);
  const same = g.parts.filter((p) => Math.sign(p.delta_ms) === dir);
  if (same.length === 0) return head;
  const top = same.reduce((a, b) => (Math.abs(b.delta_ms) > Math.abs(a.delta_ms) ? b : a));
  const lost = dir < 0 ? '' : 'lost ';
  const share = Math.abs(top.delta_ms) / Math.abs(g.delta_ms);
  let text = `${head}, ${share >= 0.5 ? 'most of it' : 'the biggest part'} ${lost}in ${top.label} (${signedSecs(top.delta_ms)})`;
  // A part that went the other way by a noticeable amount is worth a mention.
  const against = g.parts.filter((p) => Math.sign(p.delta_ms) === -dir && Math.abs(p.delta_ms) >= 100);
  if (against.length) {
    const worst = against.reduce((a, b) => (Math.abs(b.delta_ms) > Math.abs(a.delta_ms) ? b : a));
    text += `; ${dir < 0 ? 'lost' : 'gained'} ${signedSecs(worst.delta_ms).slice(1)} in ${worst.label}`;
  }
  return text;
}

export interface ChartGeom {
  x: (i: number) => number;
  y: (ms: number) => number;
  lo: number;
  hi: number;
}

/** Scales for the progress chart: evenly spaced sessions, lap times padded. */
export function chartGeom(points: ProgressPoint[], W: number, H: number, pad = { L: 64, R: 16, T: 12, B: 30 }): ChartGeom | null {
  const vals = points.flatMap((p) => [p.best_ms, p.avg_ms, p.pb_ms]).filter((v): v is number => v != null);
  if (vals.length === 0) return null;
  let lo = Math.min(...vals), hi = Math.max(...vals);
  const margin = Math.max(300, (hi - lo) * 0.12);
  lo -= margin;
  hi += margin;
  const n = points.length;
  const x = (i: number) => pad.L + (n === 1 ? (W - pad.L - pad.R) / 2 : (i * (W - pad.L - pad.R)) / (n - 1));
  const y = (ms: number) => pad.T + (1 - (ms - lo) / (hi - lo)) * (H - pad.T - pad.B);
  return { x, y, lo, hi };
}

/** SVG path through the given (index, value) points, skipping gaps; `step` holds each value until the next. */
export function linePath(vals: Array<number | null>, g: Pick<ChartGeom, 'x' | 'y'>, step = false): string {
  let d = '';
  let prev: number | null = null;
  vals.forEach((v, i) => {
    if (v == null) return;
    const X = g.x(i).toFixed(1), Y = g.y(v).toFixed(1);
    if (prev == null) d += `M${X},${Y}`;
    else if (step) d += `H${X}V${Y}`;
    else d += `L${X},${Y}`;
    prev = v;
  });
  return d;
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

const where = (c: ComboId) => `${pretty(c.track)}${c.layout ? ' · ' + pretty(c.layout) : ''} — ${pretty(c.car)}`;
const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
const clock = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
const when = (ms: number) => new Date(ms).toLocaleString(undefined, { weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });

function chart(points: ProgressPoint[]): SVGSVGElement {
  const W = 760, H = 260;
  const plot = svg('svg', { viewBox: `0 0 ${W} ${H}`, class: 'progchart' }) as SVGSVGElement;
  const g = chartGeom(points, W, H);
  if (!g) return plot;
  for (let k = 0; k <= 4; k++) {
    const ms = g.lo + ((g.hi - g.lo) * k) / 4;
    plot.append(svg('line', { x1: 64, x2: W - 16, y1: g.y(ms), y2: g.y(ms), class: 'grid' }),
      svg('text', { x: 58, y: g.y(ms) + 4, 'text-anchor': 'end', class: 'axis' }, document.createTextNode(fmtLap(Math.round(ms)))));
  }
  // The day under the first session of each day, the time under the others; thinned when crowded.
  const every = Math.max(1, Math.ceil(points.length / 10));
  points.forEach((p, i) => {
    if (i % every !== 0) return;
    const d = day(p.start_ms);
    const label = i > 0 && day(points[i - 1].start_ms) === d ? clock(p.start_ms) : d;
    const anchor = points.length > 1 && i === points.length - 1 ? 'end' : i === 0 && points.length > 1 ? 'start' : 'middle';
    plot.append(svg('text', { x: g.x(i), y: H - 10, 'text-anchor': anchor, class: 'axis' }, document.createTextNode(label)));
  });
  plot.append(
    svg('path', { d: linePath(points.map((p) => p.avg_ms), g), class: 'avg' }),
    svg('path', { d: linePath(points.map((p) => p.best_ms), g), class: 'best' }),
    svg('path', { d: linePath(points.map((p) => p.pb_ms), g, true), class: 'pb' }),
  );
  points.forEach((p, i) => {
    const tip = (label: string, ms: number) => svg('title', {}, document.createTextNode(`${when(p.start_ms)}: ${label} ${fmtLap(Math.round(ms))}`));
    if (p.avg_ms != null) plot.append(svg('circle', { cx: g.x(i), cy: g.y(p.avg_ms), r: 3.5, class: 'pt avg' }, tip('average', p.avg_ms)));
    if (p.best_ms != null) {
      const a = svg('a', { href: `#/sessions/${p.key}` }, svg('circle', { cx: g.x(i), cy: g.y(p.best_ms), r: 4.5, class: `pt best${p.best_ms === p.pb_ms ? ' is-pb' : ''}` }, tip('best', p.best_ms)));
      plot.append(a);
    }
  });
  return plot;
}

function breakdown(g: Gain): HTMLElement {
  if (g.parts.length === 0) return el('p', { class: 'muted hint' }, 'No sector splits or position data on these laps, so the change cannot be split up.');
  const max = Math.max(...g.parts.map((p) => Math.abs(p.delta_ms)), 1);
  const table = el('table', { class: 'prog-parts' },
    el('tr', {}, ...[g.by === 'sector' ? 'Sector' : 'Part of the lap', 'First', 'Latest', 'Change', ''].map((h) => el('th', {}, h))));
  for (const p of g.parts) {
    const w = `${Math.round((Math.abs(p.delta_ms) / max) * 100)}%`;
    table.append(el('tr', {},
      el('td', {}, p.label.charAt(0).toUpperCase() + p.label.slice(1)),
      el('td', { class: 'num' }, fmtLap(p.first_ms)),
      el('td', { class: 'num' }, fmtLap(p.latest_ms)),
      el('td', { class: `num ${p.delta_ms < 0 ? 'gain' : p.delta_ms > 0 ? 'loss' : ''}` }, fmtDelta(p.delta_ms)),
      el('td', { class: 'bar-cell' }, el('span', { class: `prog-bar ${p.delta_ms < 0 ? 'gain' : 'loss'}`, style: `width:${w}` })),
    ));
  }
  return table;
}

export async function showProgress(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading progress…'));
  const want = parseProgressHash(location.hash);
  let p: Progress;
  try {
    const q = new URLSearchParams(Object.entries(want) as [string, string][]);
    const r = await fetch(`/api/progress${want.car ? `?${q}` : ''}`);
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    p = await r.json();
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load progress: ${e}`));
    return;
  }
  const c = p.combo;
  if (!c) {
    app.replaceChildren(el('p', { class: 'muted' }, 'No laps yet. Drive some laps and your progress shows here.'));
    return;
  }
  const picker = el('select', { class: 'prog-picker' });
  p.combos.forEach((x, i) => {
    const o = el('option', { value: String(i) }, `${where(x)} · ${x.game.toUpperCase()} (${x.sessions} session${x.sessions === 1 ? '' : 's'})`);
    if (x.game === c.game && x.track === c.track && x.layout === c.layout && x.car === c.car) o.selected = true;
    picker.append(o);
  });
  picker.onchange = () => { location.hash = progressHash(p.combos[Number(picker.value)]); };

  const pts = p.sessions;
  const pb = pts.length ? pts[pts.length - 1].pb_ms : null;
  const stat = (label: string, value: string, sub = '') =>
    el('div', { class: 'stat' }, el('div', { class: 'muted' }, label), el('div', { class: 'big' }, value), sub ? el('div', { class: 'muted hint' }, sub) : '');
  const g = p.gain;
  const head = el('section', { class: 'combo' },
    el('div', { class: 'prog-pick' }, picker),
    el('div', { class: 'stats' },
      stat('Sessions', String(pts.length), `${pts.reduce((n, s) => n + s.valid_laps, 0)} valid laps`),
      stat('PB', pb != null ? fmtLap(pb) : '—'),
      g ? stat('First → latest best', `${fmtLap(g.from_ms)} → ${fmtLap(g.to_ms)}`, `${day(pts.find((s) => s.key === g.from_key)!.start_ms)} → ${day(pts.find((s) => s.key === g.to_key)!.start_ms)}`) : '',
    ),
    el('p', { class: `prog-gain ${g && g.delta_ms <= -SAME_MS ? 'gain' : g && g.delta_ms >= SAME_MS ? 'loss' : ''}` },
      g ? gainText(g) : pts.length < 2 ? 'One session so far: drive another day to see progress.' : 'Only one session with a valid lap so far.'),
  );
  const chartBox = el('section', { class: 'combo' },
    el('div', { class: 'chart-title' }, 'Lap times per session'),
    el('div', { class: 'legend prog-legend' },
      el('span', { class: 'key pb' }), 'PB so far', el('span', { class: 'key best' }), 'session best', el('span', { class: 'key avg' }), 'session average',
      el('span', { class: 'muted hint' }, ' click a best to open the session')),
    chart(pts));
  const parts = g ? el('section', { class: 'combo' },
    el('div', { class: 'chart-title' }, 'Where the time came from'),
    el('p', { class: 'muted hint' },
      `Best lap of the first session against the best lap of the latest, ${g.by === 'sector' ? 'per game sector' : g.by === 'third' ? 'per third of the lap (by track position)' : ''}.`),
    breakdown(g)) : '';
  const table = el('table', { class: 'sessions' },
    el('tr', {}, ...['When', 'Laps', 'Best', 'Average', 'PB so far'].map((h) => el('th', {}, h))));
  for (let i = pts.length - 1; i >= 0; i--) {
    const s = pts[i];
    const prevPb = i > 0 ? pts[i - 1].pb_ms : null;
    const newPb = i > 0 && s.best_ms != null && (prevPb == null || s.best_ms < prevPb);
    table.append(el('tr', {},
      el('td', {}, el('a', { href: `#/sessions/${s.key}` }, when(s.start_ms))),
      el('td', { class: 'num' }, `${s.valid_laps}`, el('span', { class: 'muted' }, ` / ${s.lap_count}`)),
      el('td', { class: 'num' }, s.best_ms != null ? fmtLap(s.best_ms) : '—', newPb ? el('span', { class: 'pb' }, ' 🏁 new PB') : ''),
      el('td', { class: 'num' }, s.avg_ms != null ? fmtLap(Math.round(s.avg_ms)) : '—'),
      el('td', { class: 'num' }, s.pb_ms != null ? fmtLap(s.pb_ms) : '—'),
    ));
  }
  app.replaceChildren(pageHead({ title: 'Progress', sub: `Your best and average lap per session, one car and track at a time · ${c.game.toUpperCase()}` }), head, chartBox, parts, el('section', { class: 'combo' },
    el('div', { class: 'chart-title' }, 'Sessions'), table,
    el('p', { class: 'muted hint' }, 'Your own laps only. Laps = valid / all; best, average and PB use valid timed laps.')));
}

/** Small "Progress" link for a car/track header elsewhere (laps, sessions). */
export function progressLink(c: ComboId, text = 'progress'): HTMLAnchorElement {
  return el('a', { href: progressHash(c), class: 'prog-link' }, text);
}
