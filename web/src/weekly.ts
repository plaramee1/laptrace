// Weekly summary (#106): one week of driving (Monday to Sunday) — sessions,
// laps, time driven, PBs, progress per car/track, corners that improved and
// those still costing time against the simulated lap, consistency, goals and
// races — and every earlier week. Excluded sessions are left out server-side.

import './weekly.css';
import { fmtDelta, fmtLap, pretty } from './api';
import { pageHead } from './pagehead';
import { kmStat } from './distance';

export interface Totals {
  sessions: number;
  laps: number;
  valid_laps: number;
  driven_ms: number;
  pbs: number;
}

export interface WeekRef extends Totals {
  start_ms: number;
}

export interface CornerRow {
  n: number;
  dir: string;
  vs_before_ms: number | null;
  vs_sim_ms: number | null;
}

export interface ComboWeek extends Totals {
  game: string;
  track: string;
  layout: string;
  car: string;
  best_ms: number | null;
  best_lap_id: number | null;
  pb_before_ms: number | null;
  pb_before_lap_id: number | null;
  avg_ms: number | null;
  std_ms: number | null;
  prev_week_ms: number | null;
  prev_avg_ms: number | null;
  prev_std_ms: number | null;
  sim_ms: number | null;
  corners: CornerRow[];
}

export interface SessionRef {
  key: number;
  game: string;
  track: string;
  layout: string;
  car: string;
  start_ms: number;
  end_ms: number;
  laps: number;
  best_ms: number | null;
}

export interface WeekGoal {
  id: number;
  label: string;
  progress: string;
  met: boolean;
  met_ms: number | null;
  game: string;
  track: string;
  layout: string;
  car: string;
}

export interface Race {
  id: number;
  started_at: number;
  ended_at: number;
  game: string;
  track: string;
  layout: string;
  car: string;
  start_position: number | null;
  finish_position: number | null;
  field_size: number;
  laps: number;
  total_laps: number;
  best_lap_ms: number | null;
  incidents: number;
  penalties: number | null;
  winner: string | null;
  finished: boolean;
  session_key: number | null;
}

export interface WeekDetail extends Totals {
  start_ms: number;
  end_ms: number;
  combos: ComboWeek[];
  session_list: SessionRef[];
  goals: WeekGoal[];
  races: Race[];
}

export interface Weekly {
  weeks: WeekRef[];
  week: WeekDetail | null;
}

type Where = Pick<ComboWeek, 'track' | 'layout' | 'car'>;

// ------------------------------------------------------------------ maths (tested)

/** #/weekly?week=<ms> for the week starting at `ms`. */
export const weekHash = (ms: number) => `#/weekly?week=${ms}`;

/** The week asked for in a #/weekly hash (null: the latest). */
export function parseWeekHash(hash: string): number | null {
  const i = hash.indexOf('?');
  if (i < 0) return null;
  const v = Number(new URLSearchParams(hash.slice(i + 1)).get('week'));
  return Number.isFinite(v) && v > 0 ? v : null;
}

/** "2 h 05 min", "45 min", "0 min". */
export function fmtDriven(ms: number): string {
  const min = Math.round(ms / 60000);
  const h = Math.floor(min / 60);
  return h > 0 ? `${h} h ${String(min % 60).padStart(2, '0')} min` : `${min} min`;
}

/** "Nov 23 – 29" or "Nov 30 – Dec 6" (end is exclusive). */
export function weekLabel(start: number, end = start + 7 * 86_400_000, locale?: string): string {
  const a = new Date(start), b = new Date(end - 1);
  const m = (d: Date) => d.toLocaleDateString(locale, { month: 'short' });
  return m(a) === m(b) ? `${m(a)} ${a.getDate()} – ${b.getDate()}` : `${m(a)} ${a.getDate()} – ${m(b)} ${b.getDate()}`;
}

export interface CornerItem extends Where {
  n: number;
  dir: string;
  ms: number;
}

/** Below this a corner's change is noise. */
export const CORNER_MIN_MS = 30;

/** Per car/track (in the order given: most driven first), the `n` corners
 *  that improved most against the best lap before the week and the `n` losing
 *  most to the simulated lap. */
export function topCorners(combos: ComboWeek[], n = 3): { improved: CornerItem[]; costing: CornerItem[] } {
  const pick = (key: 'vs_before_ms' | 'vs_sim_ms', sign: 1 | -1) =>
    combos.flatMap((c) => c.corners
      .filter((r) => r[key] != null && sign * r[key]! >= CORNER_MIN_MS)
      .sort((a, b) => sign * (b[key]! - a[key]!))
      .slice(0, n)
      .map((r) => ({ track: c.track, layout: c.layout, car: c.car, n: r.n, dir: r.dir, ms: r[key]! })));
  return { improved: pick('vs_before_ms', -1), costing: pick('vs_sim_ms', 1) };
}

/** Spread this week against the last week this car/track was driven. */
export function consistencyText(c: ComboWeek): string {
  if (c.std_ms == null) return c.valid_laps === 1 ? 'one valid lap' : 'no valid laps';
  const now = `±${(c.std_ms / 1000).toFixed(2)} s`;
  if (c.prev_std_ms == null) return now;
  const d = c.std_ms - c.prev_std_ms;
  if (Math.abs(d) < 50) return `${now}, about the same`;
  return `${now}, ${d < 0 ? 'steadier' : 'less steady'} than ±${(c.prev_std_ms / 1000).toFixed(2)} s`;
}

/** "P5 → P2 of 8", "P3 of 8", "—". */
export function raceResult(r: Race): string {
  const of = r.field_size > 0 ? ` of ${r.field_size}` : '';
  if (r.finish_position == null) return '—';
  if (r.start_position != null && r.start_position !== r.finish_position) return `P${r.start_position} → P${r.finish_position}${of}`;
  return `P${r.finish_position}${of}`;
}

// ------------------------------------------------------------------ page

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const where = (c: Where) => `${pretty(c.track)}${c.layout ? ' · ' + pretty(c.layout) : ''} — ${pretty(c.car)}`;
const when = (ms: number) => new Date(ms).toLocaleString(undefined, { weekday: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
const turn = (x: { n: number; dir: string }) => `Turn ${x.n}${x.dir ? ` (${x.dir})` : ''}`;

function section(title: string, ...kids: (Node | string)[]) {
  return el('section', { class: 'combo wk-sec' }, el('div', { class: 'chart-title' }, title), ...kids);
}

function stat(label: string, value: string, sub = '') {
  return el('div', { class: 'stat' }, el('div', { class: 'muted' }, label), el('div', { class: 'big' }, value), sub ? el('div', { class: 'muted hint' }, sub) : '');
}

function combosTable(combos: ComboWeek[]): HTMLElement {
  const t = el('table', { class: 'sessions wk-table' },
    el('tr', {}, ...['Car / track', 'Sessions', 'Laps', 'Time', 'Best', 'Against PB before', 'Sim lap', 'Consistency'].map((h) => el('th', {}, h))));
  for (const c of combos) {
    let pb: Node | string = '—';
    if (c.best_ms != null && c.pb_before_ms == null) pb = el('span', { class: 'muted' }, 'first time');
    else if (c.best_ms != null && c.pb_before_ms != null) {
      const d = c.best_ms - c.pb_before_ms;
      pb = el('span', { class: d < 0 ? 'wk-gain' : 'wk-loss' }, d < 0 ? `new PB ${fmtDelta(d)}` : fmtDelta(d));
    }
    const sim = c.sim_ms != null && c.best_ms != null ? `${fmtLap(c.sim_ms)} (${fmtDelta(c.best_ms - c.sim_ms)})` : '—';
    t.append(el('tr', {},
      el('td', {}, where(c)),
      el('td', { class: 'num' }, String(c.sessions)),
      el('td', { class: 'num' }, `${c.valid_laps}`, el('span', { class: 'muted' }, ` / ${c.laps}`)),
      el('td', { class: 'num' }, fmtDriven(c.driven_ms)),
      el('td', { class: 'num' }, c.best_ms != null && c.best_lap_id != null ? el('a', { href: `#/compare/sim/${c.best_lap_id}`, title: 'Against the simulated lap' }, fmtLap(c.best_ms)) : '—'),
      el('td', { class: 'num' }, pb),
      el('td', { class: 'num' }, sim),
      el('td', {}, consistencyText(c)),
    ));
  }
  return t;
}

function cornerList(items: CornerItem[], empty: string, cls: string): HTMLElement {
  if (!items.length) return el('p', { class: 'muted hint' }, empty);
  const max = Math.max(...items.map((x) => Math.abs(x.ms)), 1);
  return el('table', { class: 'wk-corners' }, ...items.map((x) =>
    el('tr', {},
      el('td', {}, turn(x)),
      el('td', { class: 'muted' }, where(x)),
      el('td', { class: `num ${cls}` }, fmtDelta(x.ms)),
      el('td', { class: 'wk-bar-cell' }, el('span', { class: `wk-bar ${cls}`, style: `width:${Math.round((Math.abs(x.ms) / max) * 100)}%` })))));
}

function goalsList(goals: WeekGoal[]): HTMLElement {
  if (!goals.length) return el('p', { class: 'muted hint' }, 'No goals met or set this week.');
  return el('ul', { class: 'wk-goals' }, ...goals.map((g) =>
    el('li', { class: g.met ? 'met' : '' }, el('span', { class: 'wk-mark' }, g.met ? '✓' : '○'), `${g.label} `, el('span', { class: 'muted' }, `— ${where(g)} · ${g.progress}`))));
}

function racesTable(races: Race[]): HTMLElement {
  if (!races.length) return el('p', { class: 'muted hint' }, 'No races this week.');
  const t = el('table', { class: 'sessions wk-table' }, el('tr', {}, ...['When', 'Car / track', 'Result', 'Laps', 'Best', 'Contacts'].map((h) => el('th', {}, h))));
  for (const r of races) {
    const w = when(r.started_at);
    t.append(el('tr', {},
      el('td', {}, r.session_key != null ? el('a', { href: `#/sessions/${r.session_key}` }, w) : w),
      el('td', {}, where(r)),
      el('td', {}, raceResult(r), r.finished ? '' : el('span', { class: 'muted' }, ' (left early)')),
      el('td', { class: 'num' }, r.total_laps > 0 ? `${r.laps} / ${r.total_laps}` : String(r.laps)),
      el('td', { class: 'num' }, r.best_lap_ms != null ? fmtLap(r.best_lap_ms) : '—'),
      el('td', { class: 'num' }, String(r.incidents)),
    ));
  }
  return t;
}

function weeksTable(weeks: WeekRef[], shown: number): HTMLElement {
  const t = el('table', { class: 'sessions wk-table' }, el('tr', {}, ...['Week', 'Sessions', 'Laps', 'Time', 'PBs'].map((h) => el('th', {}, h))));
  for (const w of weeks) {
    t.append(el('tr', { class: w.start_ms === shown ? 'wk-shown' : '' },
      el('td', {}, el('a', { href: weekHash(w.start_ms) }, weekLabel(w.start_ms))),
      el('td', { class: 'num' }, String(w.sessions)),
      el('td', { class: 'num' }, `${w.valid_laps}`, el('span', { class: 'muted' }, ` / ${w.laps}`)),
      el('td', { class: 'num' }, fmtDriven(w.driven_ms)),
      el('td', { class: 'num' }, w.pbs ? String(w.pbs) : '—'),
    ));
  }
  return t;
}

export async function showWeekly(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading the week…'));
  const want = parseWeekHash(location.hash);
  const tz = -new Date().getTimezoneOffset();
  let w: Weekly;
  try {
    const r = await fetch(`/api/weekly?tz=${tz}${want != null ? `&week=${want}` : ''}`);
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    w = await r.json();
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load the weekly summary: ${e}`));
    return;
  }
  const d = w.week;
  if (!d) {
    app.replaceChildren(el('p', { class: 'muted' }, 'No laps yet. Drive some laps and your week shows here.'));
    return;
  }
  const i = w.weeks.findIndex((x) => x.start_ms === d.start_ms);
  // Weeks are newest first: "earlier" is further down the list.
  const older = i >= 0 ? w.weeks[i + 1] : w.weeks.find((x) => x.start_ms < d.start_ms);
  const newer = i > 0 ? w.weeks[i - 1] : i < 0 ? [...w.weeks].reverse().find((x) => x.start_ms > d.start_ms) : undefined;
  const nav = el('div', { class: 'wk-nav' },
    older ? el('a', { href: weekHash(older.start_ms) }, `← ${weekLabel(older.start_ms)}`) : el('span', {}),
    newer ? el('a', { href: weekHash(newer.start_ms) }, `${weekLabel(newer.start_ms)} →`) : el('span', {}));

  const top = pageHead({ title: `Week of ${weekLabel(d.start_ms, d.end_ms)}`, sub: 'Monday to Sunday, excluded sessions left out.', actions: [nav] });
  const head = el('section', { class: 'combo wk-sec' },
    d.sessions === 0
      ? el('p', { class: 'muted' }, 'No driving this week.')
      : el('div', { class: 'stats' },
        stat('Sessions', String(d.sessions)),
        stat('Laps', String(d.laps), `${d.valid_laps} valid`),
        stat('Time driven', fmtDriven(d.driven_ms)),
        kmStat(d.start_ms, d.end_ms),
        stat('PBs set', String(d.pbs), d.pbs ? `on ${d.combos.filter((c) => c.pbs > 0).length} car/track${d.combos.filter((c) => c.pbs > 0).length === 1 ? '' : 's'}` : ''),
      ));
  if (d.sessions === 0) {
    app.replaceChildren(top, head, section('Earlier weeks', weeksTable(w.weeks, d.start_ms)));
    return;
  }
  const { improved, costing } = topCorners(d.combos);
  const sessions = el('ul', { class: 'wk-sessions' }, ...d.session_list.map((s) =>
    el('li', {}, el('a', { href: `#/sessions/${s.key}` }, when(s.start_ms)), ` ${where(s)} · ${s.laps} lap${s.laps === 1 ? '' : 's'}`, s.best_ms != null ? el('span', { class: 'muted' }, ` · best ${fmtLap(s.best_ms)}`) : '')));
  app.replaceChildren(
    top,
    head,
    section('Progress per car and track', combosTable(d.combos),
      el('p', { class: 'muted hint' }, 'Laps = valid / all. Consistency is the spread of valid lap times, against the last week you drove that car and track.')),
    el('div', { class: 'wk-two' },
      section('Corners that improved most', cornerList(improved, 'No corner faster than your best lap before this week.', 'wk-gain'),
        el('p', { class: 'muted hint' }, 'Best lap of the week against your best lap before it, top 3 per car and track.')),
      section('Corners still costing the most', cornerList(costing, 'No simulated lap to compare with yet.', 'wk-loss'),
        el('p', { class: 'muted hint' }, 'Best lap of the week against the lap simulated from the car\'s limits, top 3 per car and track.'))),
    el('div', { class: 'wk-two' },
      section('Goals', goalsList(d.goals)),
      section('Races', racesTable(d.races))),
    section('Sessions', sessions),
    section('Earlier weeks', weeksTable(w.weeks, d.start_ms)),
  );
}
