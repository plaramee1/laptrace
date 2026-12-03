// What each setup change did (#206): per car and track, the setups in the
// order you first used them, what changed from the one before, and what that
// did to the lap time and to each corner (entry, minimum and exit speed, brake
// point). Changes smaller than the lap-to-lap spread are greyed out. Figures
// come from crates/server/src/setupfx.rs.

import './setupfx.css';
import { fmtDelta, fmtLap, pretty } from './api';
import { nameOf, trackCornerList, turnLabel } from './corners';
import type { TrackCorner } from './cornernames';
import { pageHead } from './pagehead';
import { prettySetupKey } from './setup';

export interface Figure { median: number | null; spread: number | null; n: number }
export interface Delta { delta: number; noise: number; within_noise: boolean }
export interface Change { key: string; from: string | null; to: string | null }

export interface CornerFx {
  n: number;
  apex: number;
  dir: string;
  entry_kmh: Figure;
  min_kmh: Figure;
  exit_kmh: Figure;
  brake_m: Figure;
  d_entry: Delta | null;
  d_min: Delta | null;
  d_exit: Delta | null;
  /** Positive = braking earlier than on the setup before. */
  d_brake: Delta | null;
}

export interface Version {
  n: number;
  first_used: number;
  last_used: number;
  laps: number;
  valid_laps: number;
  /** Valid laps slower than 107 % of the best, left out of median, spread and corners. */
  off_laps: number;
  best_ms: number | null;
  best_lap_id: number | null;
  lap: Figure;
  changes: Change[];
  d_best_ms: number | null;
  d_median: Delta | null;
  corner_laps: number[];
  corners: CornerFx[];
}

export interface SetupFx {
  game: string;
  track: string;
  layout: string;
  car: string;
  corner_source: string;
  min_laps: number;
  versions: Version[];
  laps_without_setup: number;
}

export interface Combo { game: string; track: string; layout: string; car: string }

/** The page's hash for a car and track. */
export function fxHash(c: Combo): string {
  const q = new URLSearchParams({ game: c.game, track: c.track, layout: c.layout, car: c.car });
  return `#/setupfx?${q}`;
}

/** The car and track in a #/setupfx hash. */
export function parseFxHash(hash: string): Combo | null {
  const m = hash.match(/^#\/setupfx\?(.*)$/);
  if (!m) return null;
  const q = new URLSearchParams(m[1]);
  const track = q.get('track');
  const car = q.get('car');
  if (!track || !car) return null;
  return { game: q.get('game') ?? '', track, layout: q.get('layout') ?? '', car };
}

const secs = (ms: number) => `${(ms / 1000).toFixed(2)} s`;

/** "Anti-roll bar front 2 → 1". */
export function changeLine(c: Change): string {
  return `${prettySetupKey(c.key)} ${c.from ?? '—'} → ${c.to ?? '—'}`;
}

/** One line on what the change did to the lap time. */
export function verdict(v: Version, prev: Version | null, minLaps: number): string {
  if (!prev) return 'First setup used: the baseline.';
  const d = v.d_median;
  if (!d) return 'No valid laps on one of the two setups to compare.';
  const dir = d.delta < 0 ? 'faster' : 'slower';
  const size = `${secs(Math.abs(d.delta))} ${dir}`;
  if (v.lap.n < minLaps || prev.lap.n < minLaps)
    return `Median lap ${size} than #${prev.n}, but with fewer than ${minLaps} clean laps on one side that is not enough to tell.`;
  if (d.within_noise)
    return `Median lap ${size} than #${prev.n}: within lap-to-lap noise (needs more than ${secs(d.noise)}).`;
  return `Median lap ${size} than #${prev.n}: more than lap-to-lap noise (${secs(d.noise)}).`;
}

/** A speed cell: "92 km/h" and its change, e.g. "+10". */
export function speedDelta(d: Delta | null): string {
  if (!d) return '';
  const r = Math.round(d.delta);
  return r === 0 ? '±0' : r > 0 ? `+${r}` : `−${-r}`;
}

/** A brake point change in words: "12 m later", "8 m earlier". */
export function brakeDelta(d: Delta | null): string {
  if (!d) return '';
  const m = Math.round(Math.abs(d.delta));
  if (m === 0) return 'same';
  return `${m} m ${d.delta > 0 ? 'earlier' : 'later'}`;
}

/** Corners where at least one figure moved beyond noise. */
export function movedCorners(v: Version): CornerFx[] {
  return v.corners.filter((c) => [c.d_entry, c.d_min, c.d_exit, c.d_brake].some((d) => d && !d.within_noise));
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const when = (ms: number) => new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });

/** Class for a delta cell: faster/slower colour, grey when within noise. */
function tone(d: Delta | null, goodIfUp: boolean): string {
  if (!d) return 'fx-none';
  if (d.within_noise) return 'fx-noise';
  return (d.delta > 0) === goodIfUp ? 'fx-good' : 'fx-bad';
}

function figureCell(f: Figure, d: Delta | null, unit: string, deltaText: string, goodIfUp: boolean | null): HTMLElement {
  const td = el('td', { class: 'num' });
  if (f.median == null) return (td.append(el('span', { class: 'muted' }, '—')), td);
  td.append(`${Math.round(f.median)}${unit}`);
  if (deltaText) {
    const cls = goodIfUp == null ? (d?.within_noise ? 'fx-noise' : 'fx-neutral') : tone(d, goodIfUp);
    const title = d ? `change ${d.delta.toFixed(1)}; noise band ±${d.noise.toFixed(1)}` : '';
    td.append(' ', el('span', { class: `fx-d ${cls}`, title }, deltaText));
  }
  return td;
}

function cornerTable(v: Version, names: TrackCorner[], onlyMoved: boolean): HTMLElement {
  const rows = onlyMoved ? movedCorners(v) : v.corners;
  const t = el('table', { class: 'fx-corners' },
    el('tr', {}, ...['Corner', 'Entry', 'Min', 'Exit', 'Brakes before apex'].map((h) => el('th', {}, h))));
  for (const c of rows) {
    t.append(el('tr', {},
      el('td', {}, turnLabel(c.n, nameOf(names, c.n)), c.dir ? el('span', { class: 'muted' }, ` ${c.dir}`) : ''),
      figureCell(c.entry_kmh, c.d_entry, ' km/h', speedDelta(c.d_entry), true),
      figureCell(c.min_kmh, c.d_min, ' km/h', speedDelta(c.d_min), true),
      figureCell(c.exit_kmh, c.d_exit, ' km/h', speedDelta(c.d_exit), true),
      figureCell(c.brake_m, c.d_brake, ' m', brakeDelta(c.d_brake), null),
    ));
  }
  return t;
}

function versionCard(v: Version, prev: Version | null, r: SetupFx, names: TrackCorner[]): HTMLElement {
  const used = `${when(v.first_used)}${v.last_used !== v.first_used ? ` – ${when(v.last_used)}` : ''}`;
  const stats = el('div', { class: 'fx-stats' },
    el('span', {}, el('span', { class: 'muted' }, 'Best '), v.best_ms != null ? fmtLap(v.best_ms) : '—',
      v.d_best_ms != null ? el('span', { class: `fx-d ${v.d_best_ms < 0 ? 'fx-good' : v.d_best_ms > 0 ? 'fx-bad' : 'fx-noise'}` }, ` ${fmtDelta(v.d_best_ms)}`) : ''),
    el('span', {}, el('span', { class: 'muted' }, 'Median '), v.lap.median != null ? fmtLap(Math.round(v.lap.median)) : '—',
      v.d_median ? el('span', { class: `fx-d ${tone(v.d_median, false)}` }, ` ${fmtDelta(Math.round(v.d_median.delta))}`) : ''),
    el('span', {}, el('span', { class: 'muted' }, 'Spread '), v.lap.spread != null && v.lap.n > 1 ? `±${secs(v.lap.spread)}` : '—'),
    el('span', { class: 'muted' }, `${v.valid_laps} valid / ${v.laps} laps${v.off_laps ? ` · ${v.off_laps} off lap${v.off_laps === 1 ? '' : 's'} left out (over 107 % of best)` : ''}`),
  );
  const changes = el('div', { class: 'fx-changes' });
  if (!prev) changes.append(el('span', { class: 'muted' }, 'first setup used'));
  else if (v.changes.length === 0) changes.append(el('span', { class: 'muted' }, 'no difference in parsed values'));
  else for (const c of v.changes) changes.append(el('span', { class: 'fx-change' }, prettySetupKey(c.key), ' ', el('span', { class: 'muted' }, c.from ?? '—'), ' → ', el('b', {}, c.to ?? '—')));

  const card = el('section', { class: 'fx-card' },
    el('h3', {}, `Setup #${v.n}`, el('span', { class: 'muted' }, ` · ${used}`)),
    changes,
    stats,
    el('p', { class: `fx-verdict ${v.d_median && !v.d_median.within_noise && prev ? (v.d_median.delta < 0 ? 'fx-good' : 'fx-bad') : ''}` }, verdict(v, prev, r.min_laps)));

  if (prev?.best_lap_id != null && v.best_lap_id != null)
    card.append(el('p', { class: 'fx-links' }, el('a', { href: `#/compare/${prev.best_lap_id}/${v.best_lap_id}` }, `Compare best laps #${prev.n} vs #${v.n}`)));

  if (v.corners.length && v.corner_laps.length) {
    const moved = prev ? movedCorners(v) : [];
    const head = el('p', { class: 'muted hint' },
      `Corner figures: medians of the ${v.corner_laps.length} fastest valid lap${v.corner_laps.length === 1 ? '' : 's'}.`,
      !prev ? '' : Math.min(v.corner_laps.length, prev.corner_laps.length) < r.min_laps
        ? ` Fewer than ${r.min_laps} clean laps on one side, so every corner change is greyed out as too few laps to tell.`
        : ` ${moved.length ? `${moved.length} corner${moved.length === 1 ? '' : 's'} changed beyond noise` : 'No corner changed beyond noise'}; grey = within noise.`);
    const box = el('div', { class: 'fx-scroll' }, cornerTable(v, names, false));
    card.append(head, box);
    if (prev && moved.length && moved.length < v.corners.length) {
      const toggle = el('button', { type: 'button', class: 'fx-toggle' }, 'Only corners that changed');
      let only = false;
      toggle.addEventListener('click', () => {
        only = !only;
        toggle.textContent = only ? 'All corners' : 'Only corners that changed';
        box.replaceChildren(cornerTable(v, names, only));
      });
      head.append(' ', toggle);
    }
  } else if (v.valid_laps === 0) {
    card.append(el('p', { class: 'muted hint' }, 'No valid laps on this setup, so no corner figures.'));
  }
  return card;
}

export async function showSetupFx(app: HTMLElement, c: Combo) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading…'));
  let r: SetupFx;
  try {
    const q = new URLSearchParams({ game: c.game, track: c.track, layout: c.layout, car: c.car });
    const res = await fetch(`/api/setupfx?${q}`);
    if (!res.ok) throw new Error(res.status === 404 ? 'no laps for this car and track' : `HTTP ${res.status}`);
    r = await res.json() as SetupFx;
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load setup changes: ${e}`));
    return;
  }
  const names = await trackCornerList(r.game, r.track, r.layout).catch(() => [] as TrackCorner[]);
  const where = `${pretty(r.track)}${r.layout ? ' · ' + pretty(r.layout) : ''}`;
  const head = pageHead({
    title: 'What each setup change did',
    crumbs: [{ label: 'Setups', href: '#/setups' }, { label: `${where} — ${pretty(r.car)}` }],
    sub: `${where} · ${pretty(r.car)} · ${r.game.toUpperCase()}. Each setup against the one before it. Median lap and corner figures use valid timed laps; a change smaller than the lap-to-lap spread is greyed out as noise.`,
  });
  const body = el('div', { class: 'fx-timeline' });
  if (r.versions.length === 0) body.append(el('p', { class: 'muted' }, 'No setups recorded for this car and track yet.'));
  r.versions.forEach((v, i) => body.append(versionCard(v, i > 0 ? r.versions[i - 1] : null, r, names)));
  const foot = r.laps_without_setup ? el('p', { class: 'muted hint' }, `${r.laps_without_setup} more lap${r.laps_without_setup === 1 ? '' : 's'} with no setup recorded.`) : '';
  const noCorners = r.corner_source === '' ? el('p', { class: 'muted hint' }, 'No corner list for this track yet, so lap times only.') : '';
  app.replaceChildren(head, noCorners, body, foot);
}
