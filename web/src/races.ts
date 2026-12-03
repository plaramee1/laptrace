// Race log (#75): every race you drove — where you started and finished, laps,
// best lap, contacts, penalties and the winner — with wins and podiums per
// track and per car. Each race links to the session its laps belong to.

import './races.css';
import { fmtLap, pretty } from './api';
import { pageHead } from './pagehead';

export interface Race {
  id: number;
  started_at: number;
  ended_at: number;
  game: string;
  track: string;
  layout: string;
  car: string;
  driver: string;
  start_position: number | null;
  finish_position: number | null;
  field_size: number;
  laps: number;
  /** 0 = timed race. */
  total_laps: number;
  best_lap_ms: number | null;
  incidents: number;
  /** null when the game does not say (ACC, EVO). */
  penalties: number | null;
  winner: string | null;
  finished: boolean;
  session_key: number | null;
}

export interface RaceFilter {
  game: string;
  track: string;
  car: string;
  /** '' all, 'win', 'podium', 'dnf' (left early). */
  result: string;
}

export const NO_FILTER: RaceFilter = { game: '', track: '', car: '', result: '' };

export interface Tally {
  key: string;
  label: string;
  races: number;
  wins: number;
  podiums: number;
  /** Average finish over finished races with a position. */
  avg_finish: number | null;
}

// ------------------------------------------------------------------ maths (tested)

export const trackKey = (r: Pick<Race, 'track' | 'layout'>) => `${r.track}|${r.layout}`;
export const trackLabel = (r: Pick<Race, 'track' | 'layout'>) => `${pretty(r.track)}${r.layout ? ' · ' + pretty(r.layout) : ''}`;

export const isWin = (r: Race) => r.finished && r.finish_position === 1;
export const isPodium = (r: Race) => r.finished && r.finish_position != null && r.finish_position <= 3;

export function filterRaces(races: Race[], f: RaceFilter): Race[] {
  return races.filter((r) =>
    (!f.game || r.game === f.game) &&
    (!f.track || trackKey(r) === f.track) &&
    (!f.car || r.car === f.car) &&
    (f.result === 'win' ? isWin(r) : f.result === 'podium' ? isPodium(r) : f.result === 'dnf' ? !r.finished : true));
}

/** Races, wins and podiums grouped by `key`, most races first. */
export function tally(races: Race[], key: (r: Race) => string, label: (r: Race) => string): Tally[] {
  const m = new Map<string, Tally & { sum: number; n: number }>();
  for (const r of races) {
    const k = key(r);
    let t = m.get(k);
    if (!t) m.set(k, (t = { key: k, label: label(r), races: 0, wins: 0, podiums: 0, avg_finish: null, sum: 0, n: 0 }));
    t.races++;
    if (isWin(r)) t.wins++;
    if (isPodium(r)) t.podiums++;
    if (r.finished && r.finish_position != null) {
      t.sum += r.finish_position;
      t.n++;
    }
  }
  return [...m.values()]
    .map(({ sum, n, ...t }) => ({ ...t, avg_finish: n ? sum / n : null }))
    .sort((a, b) => b.races - a.races || b.wins - a.wins || a.label.localeCompare(b.label));
}

/** "P5 → P2 (+3)", "P2 → P4 (−2)", "P3", "—". */
export function positions(r: Pick<Race, 'start_position' | 'finish_position'>): string {
  const s = r.start_position, f = r.finish_position;
  if (f == null) return s != null ? `P${s} → —` : '—';
  if (s == null) return `P${f}`;
  const d = s - f;
  return `P${s} → P${f}${d > 0 ? ` (+${d})` : d < 0 ? ` (−${-d})` : ''}`;
}

/** "3 / 3", "12" for a timed race. */
export function lapsText(r: Pick<Race, 'laps' | 'total_laps'>): string {
  return r.total_laps > 0 ? `${r.laps} / ${r.total_laps}` : `${r.laps}`;
}

/** Options for a filter select: distinct values, most used first. */
export function options(races: Race[], key: (r: Race) => string, label: (r: Race) => string): Array<[string, string]> {
  return tally(races, key, label).map((t) => [t.key, t.label]);
}

// ------------------------------------------------------------------ page

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const when = (ms: number) => new Date(ms).toLocaleString(undefined, { weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });

function select(name: string, opts: Array<[string, string]>, value: string, onchange: (v: string) => void): HTMLSelectElement {
  const s = el('select', { class: 'race-filter', 'aria-label': name });
  s.append(el('option', { value: '' }, name));
  for (const [v, label] of opts) {
    const o = el('option', { value: v }, label);
    if (v === value) o.selected = true;
    s.append(o);
  }
  s.onchange = () => onchange(s.value);
  return s;
}

function tallyTable(title: string, rows: Tally[]): HTMLElement {
  const t = el('table', { class: 'race-tally' },
    el('tr', {}, el('th', {}, title), el('th', { class: 'num' }, 'Races'), el('th', { class: 'num' }, 'Wins'), el('th', { class: 'num' }, 'Podiums'), el('th', { class: 'num' }, 'Avg finish')));
  for (const r of rows) {
    t.append(el('tr', {},
      el('td', {}, r.label),
      el('td', { class: 'num' }, String(r.races)),
      el('td', { class: `num${r.wins ? ' win' : ''}` }, String(r.wins)),
      el('td', { class: `num${r.podiums ? ' podium' : ''}` }, String(r.podiums)),
      el('td', { class: 'num muted' }, r.avg_finish != null ? `P${r.avg_finish.toFixed(1)}` : '—')));
  }
  return el('div', { class: 'race-tally-box' }, t);
}

function resultChip(r: Race): HTMLElement {
  if (!r.finished) return el('span', { class: 'race-chip dnf' }, 'left early');
  if (isWin(r)) return el('span', { class: 'race-chip win' }, 'win');
  if (isPodium(r)) return el('span', { class: 'race-chip podium' }, 'podium');
  return el('span', {});
}

function raceTable(races: Race[]): HTMLElement {
  const t = el('table', { class: 'races' },
    el('tr', {}, ...['When', 'Track — car', 'Start → finish', '', 'Laps', 'Best', 'Contacts', 'Penalties', 'Winner'].map((h) => el('th', {}, h))));
  for (const r of races) {
    const whenText = when(r.started_at);
    const field = r.field_size > 0 ? el('span', { class: 'muted' }, ` of ${r.field_size}`) : '';
    const row = el('tr', { class: r.session_key != null ? 'link' : '' },
      el('td', {}, r.session_key != null ? el('a', { href: `#/sessions/${r.session_key}` }, whenText) : whenText),
      el('td', {}, `${trackLabel(r)} — ${pretty(r.car)}`, el('span', { class: 'muted' }, ` · ${r.game.toUpperCase()}`)),
      el('td', { class: 'num' }, positions(r), field),
      el('td', {}, resultChip(r)),
      el('td', { class: 'num' }, lapsText(r)),
      el('td', { class: 'num' }, r.best_lap_ms != null ? fmtLap(r.best_lap_ms) : '—'),
      el('td', { class: `num${r.incidents ? ' warn' : ''}` }, String(r.incidents)),
      el('td', { class: `num${r.penalties ? ' warn' : ''}` }, r.penalties != null ? String(r.penalties) : '—'),
      el('td', {}, r.winner ?? '—'),
    );
    if (r.session_key != null) row.onclick = (ev) => { if (!(ev.target as HTMLElement).closest('a')) location.hash = `#/sessions/${r.session_key}`; };
    t.append(row);
  }
  return t;
}

export async function showRaces(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading races…'));
  let all: Race[];
  try {
    const r = await fetch('/api/races');
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    all = await r.json();
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load races: ${e}`));
    return;
  }
  if (all.length === 0) {
    app.replaceChildren(el('p', { class: 'muted' }, 'No races yet. Finish at least a lap of a race and it shows here.'));
    return;
  }
  let f: RaceFilter = { ...NO_FILTER };
  const body = el('div', {});
  const render = () => {
    const set = (k: keyof RaceFilter) => (v: string) => { f = { ...f, [k]: v }; render(); };
    const games = [...new Set(all.map((r) => r.game))].map((g): [string, string] => [g, g.toUpperCase()]);
    const filters = el('div', { class: 'race-filters' },
      games.length > 1 ? select('All games', games, f.game, set('game')) : '',
      select('All tracks', options(all, trackKey, trackLabel), f.track, set('track')),
      select('All cars', options(all, (r) => r.car, (r) => pretty(r.car)), f.car, set('car')),
      select('All results', [['win', 'Wins'], ['podium', 'Podiums'], ['dnf', 'Left early']], f.result, set('result')));
    const shown = filterRaces(all, f);
    const wins = shown.filter(isWin).length, podiums = shown.filter(isPodium).length;
    body.replaceChildren(
      filters,
      el('p', { class: 'race-summary' }, `${shown.length} race${shown.length === 1 ? '' : 's'} · `, el('span', { class: 'win' }, `${wins} win${wins === 1 ? '' : 's'}`), ' · ', el('span', { class: 'podium' }, `${podiums} podium${podiums === 1 ? '' : 's'}`)),
      shown.length ? raceTable(shown) : el('p', { class: 'muted' }, 'No race matches these filters.'),
      el('div', { class: 'race-tallies' },
        tallyTable('Track', tally(shown, trackKey, trackLabel)),
        tallyTable('Car', tally(shown, (r) => r.car, (r) => pretty(r.car)))),
    );
  };
  render();
  app.replaceChildren(
    pageHead({ title: 'Races', sub: 'Every race you drove; click one for its session.' }),
    el('section', { class: 'combo' },
      el('p', { class: 'muted hint' }, 'Contacts = damage the engineer called. Penalties: AC only. Winner: AC needs the laptrace CSP app; ACC/EVO only know when it was you.'),
      body),
  );
}
