// Driving fundamentals: coasting, full throttle, throttle lifts, brake release
// and steering corrections, from the server (crates/server/src/fundamentals.rs).
// A session shows its average beside its best lap; the compare page lap A
// beside lap B. Corners are the track's shared ones (corners.ts).

import './fundamentals.css';
import { nameOf, trackCornerList } from './corners';
import type { TrackCorner } from './cornernames';

export type Phase = 'into' | 'through' | 'out';

export interface Numbers {
  coast_s: number;
  coast_m: number;
  throttle_lifts: number;
  releases: number;
  sharp_releases: number;
  release_s: number | null;
  steer_corrections: number;
}

export interface Totals extends Numbers {
  full_throttle_pct: number;
}

export interface Fix {
  kind: 'coast' | 'throttle' | 'brake' | 'steering';
  corner: number;
  text: string;
  best: string | null;
}

export interface LapFundamentals extends Totals {
  lap_id: number;
  lap_ms: number;
  has_inputs: boolean;
  complete: boolean;
  corners: Array<Numbers & { corner: number; phase: Phase | null }>;
  fixes: Fix[];
}

export interface SessionFundamentals {
  left_out: number;
  best_lap_id: number | null;
  avg: Totals;
  best: Totals;
  laps: Array<Totals & { lap_id: number; lap_index: number; lap_ms: number }>;
  corners: Array<{ corner: number; phase: Phase | null; coast_laps: number; avg: Numbers; best: Numbers }>;
  fixes: Fix[];
}

/** One row of the corner table: the two columns' numbers (null = no data). */
export interface CornerRow {
  corner: number;
  phase: Phase | null;
  one: Numbers | null;
  two: Numbers | null;
}

const PHASE: Record<Phase, string> = { into: 'into', through: 'through', out: 'out of' };

/** A count: whole for one lap, one decimal for an average. */
export function count(v: number): string {
  return Number.isInteger(v) ? String(v) : v.toFixed(1);
}

export function seconds(v: number): string {
  return `${v.toFixed(1)} s`;
}

export function release(n: Numbers): string {
  return n.release_s == null ? '—' : `${n.release_s.toFixed(2)} s`;
}

/** The summary rows: label, what it means, and the value's text. */
export const ROWS: Array<{ label: string; hint: string; text: (t: Totals) => string }> = [
  { label: 'Coasting', hint: 'no throttle, no brake', text: (t) => `${seconds(t.coast_s)} · ${Math.round(t.coast_m)} m` },
  { label: 'Full throttle', hint: 'share of the lap', text: (t) => `${Math.round(t.full_throttle_pct)}%` },
  { label: 'Throttle lifts and stabs', hint: 'back off, then on again', text: (t) => count(t.throttle_lifts) },
  { label: 'Brake release', hint: 'from hard braking to off', text: release },
  { label: 'Sharp brake releases', hint: 'most of it let go at once', text: (t) => `${count(t.sharp_releases)} of ${count(t.releases)}` },
  { label: 'Steering corrections', hint: 'mid-corner', text: (t) => count(t.steer_corrections) },
];

/** Corners where anything happened in either column. */
export function worthShowing(rows: CornerRow[]): CornerRow[] {
  const any = (n: Numbers | null) => !!n && (n.coast_s >= 0.05 || n.throttle_lifts > 0 || n.releases > 0 || n.steer_corrections > 0);
  return rows.filter((r) => any(r.one) || any(r.two));
}

export function sessionRows(s: SessionFundamentals): CornerRow[] {
  return s.corners.map((c) => ({ corner: c.corner, phase: c.phase, one: c.avg, two: c.best }));
}

/** Lap A and lap B by corner number (either may have none). */
export function lapRows(a: LapFundamentals | null, b: LapFundamentals | null): CornerRow[] {
  const by = (l: LapFundamentals | null) => new Map((l?.has_inputs ? l.corners : []).map((c) => [c.corner, c]));
  const ma = by(a), mb = by(b);
  return [...new Set([...ma.keys(), ...mb.keys()])].sort((x, y) => x - y).map((n) => ({
    corner: n,
    phase: mb.get(n)?.phase ?? ma.get(n)?.phase ?? null,
    one: ma.get(n) ?? null,
    two: mb.get(n) ?? null,
  }));
}

/** "8 laps averaged; 2 left out (…)" */
export function usedLine(s: SessionFundamentals): string {
  const n = s.laps.length;
  const used = n === 1 ? 'One lap counted' : `Average of ${n} laps`;
  return `${used}${s.left_out ? `; ${s.left_out} left out (not a full timed lap, or more than 7% slower than the best)` : ''}.`;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

function fixList(fixes: Fix[]): HTMLElement {
  if (!fixes.length) return el('p', 'muted', 'Nothing stands out to fix.');
  return el('ol', 'fund-fixes', ...fixes.map((f) => el('li', '', el('span', 'fund-what', f.text), el('span', 'muted hint', f.best ?? ''))));
}

function summaryTable(heads: [string, string], one: Totals | null, two: Totals | null): HTMLElement {
  const t = el('table', 'fund-summary', el('tr', '', el('th', '', ''), ...heads.map((h) => el('th', 'num', h))));
  for (const r of ROWS)
    t.append(el('tr', '', el('td', '', r.label, el('span', 'fund-sub', r.hint)), ...[one, two].map((v) => el('td', 'num', v ? r.text(v) : '—'))));
  return t;
}

function cornerTable(heads: [string, string], rows: CornerRow[], names: TrackCorner[]): HTMLElement {
  const pair = (r: CornerRow, text: (n: Numbers) => string, level: (n: Numbers) => 'high' | 'zero' | '') => {
    const part = (n: Numbers | null, cls: string) => el('span', n ? `${cls} ${level(n) ? `fund-${level(n)}` : ''}` : 'fund-zero', n ? text(n) : '—');
    return el('td', 'num', part(r.one, ''), el('span', 'fund-zero', ' / '), part(r.two, 'fund-second'));
  };
  const at = (v: number, high: number) => (v >= high ? 'high' : v < 0.05 ? 'zero' : '');
  const t = el('table', 'fund-corners', el('tr', '', el('th', '', 'Corner'),
    ...['Coasting', 'Throttle lifts', 'Brake release', 'Sharp', 'Steering corrections'].map((h) => el('th', 'num', h))));
  for (const r of worthShowing(rows)) {
    const name = nameOf(names, r.corner);
    const coast = pair(r, (n) => seconds(n.coast_s), (n) => at(n.coast_s, 0.6));
    if (r.phase) coast.title = `Coasting mostly ${PHASE[r.phase]} T${r.corner}`;
    t.append(el('tr', '',
      el('td', 'fund-corner', `T${r.corner}`, name ? el('span', 'muted', ` ${name}`) : '', r.phase ? el('span', 'fund-sub', `coasting ${PHASE[r.phase]} it`) : ''),
      coast,
      pair(r, (n) => count(n.throttle_lifts), (n) => at(n.throttle_lifts, 2)),
      pair(r, release, (n) => (n.release_s == null ? 'zero' : '')),
      pair(r, (n) => (n.releases ? count(n.sharp_releases) : '—'), (n) => at(n.sharp_releases, 0.5)),
      pair(r, (n) => count(n.steer_corrections), (n) => at(n.steer_corrections, 2)),
    ));
  }
  return el('div', 'fund-scroll', t, el('p', 'muted hint', `Each cell: ${heads[0]} / ${heads[1]}. Orange stands out.`));
}

const EXPLAIN = 'Coasting leaves out gear changes and the foot moving across (under 0.1 s). A throttle lift: back by 15% or more and on again within 1.5 s, not braking. '
  + 'Sharp release: 60% or more of the braking let go within 0.1 s. Steering correction: the wheel unwound and wound on again inside the corner. Turn numbers are the engineer\'s.';

async function get<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json() as Promise<T>;
}

type Combo = { game: string; track: string; layout: string };

function card(fill: () => Promise<(Node | string)[]>): HTMLElement {
  const box = el('section', 'combo fund-card');
  const title = () => el('h2', '', 'Fundamentals');
  box.append(title(), el('p', 'muted', 'Reading the laps…'));
  fill().then((kids) => box.replaceChildren(title(), ...kids), (e) => box.replaceChildren(title(), el('p', 'error', `Could not load: ${e}`)));
  return box;
}

/** The session page's card. */
export function sessionFundamentals(d: Combo & { key: number }): HTMLElement {
  return card(async () => {
    const [s, names] = await Promise.all([get<SessionFundamentals>(`/api/fundamentals/session/${d.key}`), trackCornerList(d.game, d.track, d.layout)]);
    if (!s.laps.length) return [el('p', 'muted', 'Needs a full timed lap with pedal data.')];
    const heads: [string, string] = ['Average', 'Best lap'];
    return [
      el('div', 'chart-title', 'Fix this first'), fixList(s.fixes),
      el('div', 'fund-body', summaryTable(heads, s.avg, s.best), cornerTable(['average', 'best lap'], sessionRows(s), names)),
      el('p', 'muted hint', `${usedLine(s)} ${EXPLAIN}`),
    ];
  });
}

/** The compare page's card: lap A beside lap B, and what to fix on lap B. A made-up lap A (ideal, simulated) has no card of its own. */
export function lapFundamentals(a: { id: number }, b: Combo & { id: number }): HTMLElement {
  return card(async () => {
    const lap = (id: number) => get<LapFundamentals>(`/api/fundamentals/lap/${id}`);
    const [fa, fb, names] = await Promise.all([a.id > 0 ? lap(a.id) : null, lap(b.id), trackCornerList(b.game, b.track, b.layout)]);
    const one = fa?.has_inputs ? fa : null, two = fb.has_inputs ? fb : null;
    if (!one && !two) return [el('p', 'muted', 'No pedal data stored with these laps.')];
    return [
      ...(two ? [el('div', 'chart-title', 'Fix this first on lap B'), fixList(two.fixes)] : [el('p', 'muted', 'No pedal data stored with lap B.')]),
      el('div', 'fund-body', summaryTable(['Lap A', 'Lap B'], one, two), cornerTable(['lap A', 'lap B'], lapRows(one, two), names)),
      el('p', 'muted hint', EXPLAIN),
    ];
  });
}
