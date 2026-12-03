// Consistency card: per corner, how much time a normal lap gives away to the
// best time of the same session through it ("free time"), and whether it gets
// better or worse as the session goes on. The figures come from
// crates/server/src/consistency.rs; this draws them on the session page and, for
// the latest sessions there, on the track page.

import './consistency.css';
import { fmtLap, listSessions, pretty, type Session } from './api';
import { nameOf, trackCornerList, turnLabel } from './corners';
import { isExcluded } from './exclude';

export interface UsedLap {
  id: number;
  /** Place in the session, as the session page numbers laps. */
  no: number;
  lap_ms: number;
}

export interface CornerStats {
  n: number;
  apex: number;
  dir: 'L' | 'R' | '';
  best_ms: number;
  best_lap_id: number;
  median_ms: number;
  std_ms: number;
  free_ms: number;
  trend: 'faster' | 'slower' | '';
  trend_ms: number;
  times: Array<number | null>;
}

export interface Consistency {
  session: number;
  game: string;
  track: string;
  layout: string;
  car: string;
  corner_source: string;
  min_laps: number;
  laps: UsedLap[];
  left_out: number;
  best_ms: number | null;
  median_ms: number | null;
  std_ms: number | null;
  free_ms: number | null;
  corners: CornerStats[];
}

export async function getConsistency(session: number): Promise<Consistency> {
  const r = await fetch(`/api/consistency/${session}`);
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json() as Promise<Consistency>;
}

// ------------------------------------------------------------------ words and maths (tested)

/** "0.21 s". */
export const sec = (ms: number) => `${(Math.max(0, ms) / 1000).toFixed(2)} s`;

/** Less than this is not worth a sentence (ms). */
export const WORTH_MS = 20;
const TOP = 3;

/** The lap whose time through the corner is nearest the median (the best lap itself left out): the normal lap. */
export function typicalLap(c: CornerStats, laps: UsedLap[]): UsedLap | null {
  let pick: UsedLap | null = null;
  let gap = Infinity;
  c.times.forEach((t, i) => {
    if (t == null || laps[i].id === c.best_lap_id) return;
    const g = Math.abs(t - c.median_ms);
    if (g < gap) { gap = g; pick = laps[i]; }
  });
  return pick;
}

/** One corner's finding in plain words. */
export function cornerWords(c: CornerStats, laps: UsedLap[], name?: string): string {
  const no = laps.find((l) => l.id === c.best_lap_id)?.no;
  const label = name ? `${name} (turn ${c.n})` : turnLabel(c.n);
  let s = `${label}: a normal lap loses ${sec(c.free_ms)} here to what you did on lap ${no}.`;
  if (c.trend === 'faster') s += ` You got quicker through the session (${sec(-c.trend_ms)}).`;
  if (c.trend === 'slower') s += ` You got slower through the session (${sec(c.trend_ms)}).`;
  return s;
}

/** The corners worth working on first: up to three, most free time first. */
export function topCorners(c: Consistency): CornerStats[] {
  return c.corners.filter((x) => x.free_ms >= WORTH_MS).slice(0, TOP);
}

/** The card's opening sentence. */
export function headline(c: Consistency): string {
  if (c.laps.length < c.min_laps) return `Needs at least ${c.min_laps} valid laps in the session.`;
  if (!c.corners.length || c.free_ms == null) return 'No corner list for this track yet.';
  const top = topCorners(c);
  if (!top.length) return 'No corner stands out: your normal lap is close to your best through every corner.';
  const share = top.reduce((a, x) => a + x.free_ms, 0);
  return `A normal lap gives away ${sec(c.free_ms)} to times you already drove this session; ${sec(share)} of it in ${top.length === 1 ? 'one corner' : `${top.length} corners`}.`;
}

export const MINI = { w: 170, h: 40, pad: 5 };
/** Smallest time range a mini chart spans (ms), so a steady corner looks steady. */
const MIN_SPAN = 250;

/** Mini chart points: one per lap with a time, slower higher. Laps are evenly spaced. */
export function miniPoints(c: Pick<CornerStats, 'times' | 'median_ms'>): { pts: Array<{ i: number; x: number; y: number; ms: number }>; y: (ms: number) => number } {
  const v = c.times.filter((t): t is number => t != null);
  let lo = Math.min(...v), hi = Math.max(...v);
  const mid = (lo + hi) / 2;
  if (hi - lo < MIN_SPAN) { lo = mid - MIN_SPAN / 2; hi = mid + MIN_SPAN / 2; }
  const n = c.times.length;
  const y = (ms: number) => MINI.pad + (1 - (ms - lo) / (hi - lo)) * (MINI.h - 2 * MINI.pad);
  const x = (i: number) => MINI.pad + (n > 1 ? (i * (MINI.w - 2 * MINI.pad)) / (n - 1) : (MINI.w - 2 * MINI.pad) / 2);
  return { pts: c.times.flatMap((t, i) => (t == null ? [] : [{ i, x: x(i), y: y(t), ms: t }])), y };
}

/** The sessions of a track the card can measure, newest first (`list` is newest first). */
export function trackSessions(list: Session[], t: { game: string; track: string; layout: string }, minLaps = 3, max = 8): Session[] {
  return list.filter((s) => s.game === t.game && s.track === t.track && s.layout === t.layout && !isExcluded(s) && s.valid_laps >= minLaps).slice(0, max);
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const SVG = 'http://www.w3.org/2000/svg';
function svg(tag: string, attrs: Record<string, string | number> = {}, ...kids: Node[]) {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  e.append(...kids);
  return e;
}

function miniChart(c: CornerStats, laps: UsedLap[]): Element {
  const { pts, y } = miniPoints(c);
  const s = svg('svg', { viewBox: `0 0 ${MINI.w} ${MINI.h}`, width: MINI.w, height: MINI.h, class: 'cons-mini', role: 'img', 'aria-label': `Time through turn ${c.n} on each lap` });
  s.append(svg('line', { x1: 0, x2: MINI.w, y1: y(c.median_ms), y2: y(c.median_ms), class: 'med' }));
  s.append(svg('polyline', { points: pts.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(' '), class: 'line' }));
  for (const p of pts) {
    const best = laps[p.i].id === c.best_lap_id;
    s.append(svg('circle', { cx: p.x.toFixed(1), cy: p.y.toFixed(1), r: best ? 4 : 2.5, class: best ? 'best' : 'pt' },
      svg('title', {}, document.createTextNode(`Lap ${laps[p.i].no}: ${sec(p.ms)}${best ? ' (best)' : ''}`))));
  }
  return s;
}

const TREND = { faster: '↘ faster', slower: '↗ slower', '': '' } as const;

/** Everything in the card under its title. */
async function body(c: Consistency): Promise<(Node | string)[]> {
  const names = await trackCornerList(c.game, c.track, c.layout);
  const name = (n: number) => nameOf(names, n);
  const stat = (label: string, value: string, sub: string) =>
    el('div', { class: 'stat' }, el('div', { class: 'muted' }, label), el('div', { class: 'big' }, value), el('div', { class: 'muted hint' }, sub));
  const line = el('p', { class: 'cons-head' }, headline(c));
  if (!c.corners.length) return [line];
  const out: (Node | string)[] = [
    el('div', { class: 'stats' },
      stat('Free time', c.free_ms != null ? sec(c.free_ms) : '—', 'per lap, all corners'),
      stat('Lap time std dev', c.std_ms != null ? sec(c.std_ms) : '—', `${c.laps.length} laps used${c.left_out ? `, ${c.left_out} left out` : ''}`),
      stat('Normal lap', c.median_ms != null ? fmtLap(Math.round(c.median_ms)) : '—', c.best_ms != null ? `best ${fmtLap(c.best_ms)}` : '')),
    line,
  ];
  const top = topCorners(c);
  if (top.length) out.push(el('ol', { class: 'cons-top' }, ...top.map((x) => el('li', {}, cornerWords(x, c.laps, name(x.n))))));
  const max = Math.max(...c.corners.map((x) => x.free_ms), 1);
  const table = el('table', { class: 'cons' }, el('tr', {}, ...['Corner', 'Free time', '', 'Normal', 'Best', 'Spread', 'Each lap', 'Trend'].map((h) => el('th', {}, h))));
  for (const x of c.corners) {
    const bar = el('span', { class: 'cons-bar' });
    bar.style.width = `${Math.round((x.free_ms / max) * 100)}%`;
    const bestLap = c.laps.find((l) => l.id === x.best_lap_id);
    const typ = typicalLap(x, c.laps);
    const lapText = `lap ${bestLap?.no ?? '?'}`;
    table.append(el('tr', {},
      el('td', {}, `T${x.n}`, name(x.n) ? el('span', { class: 'muted' }, ` ${name(x.n)}`) : ''),
      el('td', { class: 'num' }, el('b', {}, sec(x.free_ms))),
      el('td', { class: 'cons-barcell' }, bar),
      el('td', { class: 'num' }, sec(x.median_ms)),
      el('td', { class: 'num' }, `${sec(x.best_ms)} `, typ
        ? el('a', { href: `#/compare/${x.best_lap_id}/${typ.id}`, title: `Compare with a normal lap here (lap ${typ.no})` }, lapText)
        : el('span', { class: 'muted' }, lapText)),
      el('td', { class: 'num' }, `±${sec(x.std_ms)}`),
      el('td', {}, miniChart(x, c.laps)),
      el('td', { class: x.trend === 'faster' ? 'faster' : x.trend === 'slower' ? 'slower' : '' }, TREND[x.trend])));
  }
  out.push(el('div', { class: 'cons-scroll' }, table),
    el('p', { class: 'muted hint' },
      'Free time = your median through the corner minus your best through it this session. Each corner runs from its braking zone to the next corner\'s, so the straight after it counts for it and the corners add up to the lap. ',
      'Chart: one dot per lap, slower is higher; dashed = median, gold = best. Out, partial and invalid laps, and laps more than 10% slower than the median, are left out.'));
  return out;
}

const failed = (e: unknown) => el('p', { class: 'error' }, `Could not load: ${e}`);

/** The session page's card; fills itself in. */
export function consistencyCard(session: number): HTMLElement {
  const title = () => el('div', { class: 'chart-title' }, 'Consistency');
  const box = el('section', { class: 'combo cons-card' }, title(), el('p', { class: 'muted' }, 'Timing every corner…'));
  void getConsistency(session)
    .then(body)
    .then((kids) => box.replaceChildren(title(), ...kids))
    .catch((e) => box.replaceChildren(title(), failed(e)));
  return box;
}

const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' });
const clock = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });

/** The track page's card: the latest sessions here with their figures; pick one for its corners. */
export function trackConsistencyCard(t: { game: string; track: string; layout: string }): HTMLElement {
  const title = () => el('div', { class: 'chart-title' }, 'Consistency');
  const box = el('section', { class: 'combo cons-card' }, title(), el('p', { class: 'muted' }, 'Timing every corner…'));
  const fill = async () => {
    const sessions = trackSessions(await listSessions(), t);
    const all = (await Promise.all(sessions.map(async (s) => ({ s, c: await getConsistency(s.key) })))).filter((x) => x.c.corners.length);
    if (!all.length) return box.replaceChildren(title(), el('p', { class: 'muted' }, 'Needs a session here with at least 3 valid laps.'));
    const detail = el('div', { class: 'cons-detail' });
    const table = el('table', { class: 'cons-sessions' }, el('tr', {}, ...['Session', 'Car', 'Laps used', 'Best', 'Free time', 'Std dev', ''].map((h) => el('th', {}, h))));
    const rows = all.map(({ s, c }) => {
      const tr = el('tr', { class: 'link' },
        el('td', {}, `${day(s.start_ms)} ${clock(s.start_ms)}`),
        el('td', {}, pretty(s.car)),
        el('td', { class: 'num' }, String(c.laps.length)),
        el('td', { class: 'num' }, c.best_ms != null ? fmtLap(c.best_ms) : '—'),
        el('td', { class: 'num' }, c.free_ms != null ? sec(c.free_ms) : '—'),
        el('td', { class: 'num' }, c.std_ms != null ? sec(c.std_ms) : '—'),
        el('td', {}, el('a', { href: `#/sessions/${s.key}` }, 'open')));
      tr.onclick = (ev) => { if (!(ev.target as HTMLElement).closest('a')) void show(c); };
      table.append(tr);
      return { tr, c };
    });
    let want: Consistency | null = null;
    const show = async (c: Consistency) => {
      want = c;
      for (const r of rows) r.tr.classList.toggle('cons-on', r.c === c);
      const kids = await body(c);
      if (want === c) detail.replaceChildren(...kids);
    };
    box.replaceChildren(title(), el('p', { class: 'muted hint' }, 'Your latest sessions here; pick one for its corners.'), table, detail);
    await show(all[0].c);
  };
  void fill().catch((e) => box.replaceChildren(title(), failed(e)));
  return box;
}
