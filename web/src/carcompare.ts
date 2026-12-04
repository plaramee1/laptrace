// Two cars side by side (#162): #/cars/compare?game=evo|ac&a=<car id>&b=<car id>.
// Specs from the game's own data with the better car marked per row, power and
// torque curves on one chart, and your driving in each: km, tracks, pace
// (ratings), mastery levels, incidents per 10 km, and the best laps on the
// tracks both were driven at, with a link to the lap compare page.
// Server: crates/server/src/carcompare.rs.

import './carcompare.css';
import uPlot from 'uplot';
import { fmtDelta, fmtLap } from './api';
import { pageHead } from './pagehead';
import { getMastery, LEVEL_NAME, type Combo, type Level, type Mastery } from './mastery';
import { getRatings, inCar, sameCar, type Ratings } from './ratings';
import { trackHash, trackName } from './trackpage';
import type { CarStats } from './evomods';

export type Game = 'evo' | 'ac';
export type Side = 'a' | 'b';
export type Cell = number | string | null;

export interface Specs {
  power_hp: number | null; power_rpm: number | null; torque_nm: number | null; torque_rpm: number | null;
  mass_kg: number | null; drive: string | null; gearbox: string | null; gears: number | null; tyres: string | null;
  top_speed_kmh: number | null; accel_s: number | null; limiter_rpm: number | null;
}
export interface Row { label: string; unit: string; a: Cell; b: Cell; better: Side | null }
export interface BestLap { track: string; layout: string; id: number; lap_ms: number }
export interface SharedTrack { track: string; layout: string; a: BestLap; b: BestLap; gap_ms: number }
export interface Incidents { km: number; per10: number | null; counts: { offs: number; locks: number; spins: number; contacts: number; penalties: number } }
export interface Driving extends CarStats { lap_car: string; incidents: Incidents }
export interface CarSide {
  id: string; name: string; brand: string; year: number | null; class: string; image: string | null;
  specs: Specs; curve: [number, number, number][]; source: string; driving: Driving;
}
export interface Compare { game: Game; a: CarSide; b: CarSide; rows: Row[]; shared: SharedTrack[] }
export interface CarChoice { id: string; name: string; class: string; driven: boolean }

// ------------------------------------------------------------------ pure (tested)

export interface Query { game: Game; a: string; b: string; driven: boolean }

/** "#/cars/compare?game=ac&a=x&b=y" → its parts (EVO when no game). */
export function parseHash(hash: string): Query {
  const q = new URLSearchParams(hash.split('?')[1] ?? '');
  return { game: q.get('game') === 'ac' ? 'ac' : 'evo', a: q.get('a') ?? '', b: q.get('b') ?? '', driven: q.get('driven') === '1' };
}

export function compareHash(q: Partial<Query> & { game: Game }): string {
  const p = new URLSearchParams({ game: q.game });
  if (q.driven) p.set('driven', '1');
  if (q.a) p.set('a', q.a);
  if (q.b) p.set('b', q.b);
  return `#/cars/compare?${p}`;
}

/** Which of two numbers is better; under 0.5 % apart is a tie (as carcompare.rs). */
export function better(a: number | null | undefined, b: number | null | undefined, higher: boolean): Side | null {
  if (a == null || b == null || Math.abs(a - b) <= Math.max(Math.abs(a), Math.abs(b)) * 0.005) return null;
  return (a > b) === higher ? 'a' : 'b';
}

/** A spec cell as shown: "507 hp", "1355 kg", "3.1 s", text as is, "—" when missing. */
export function fmtCell(v: Cell, unit: string): string {
  if (v == null || v === '') return '—';
  if (typeof v === 'string') return v;
  const n = Number.isInteger(v) ? String(v) : v.toFixed(1);
  return unit ? `${n} ${unit}` : n;
}

/** The two curves on one rpm axis for uPlot: [rpm, A Nm, A hp, B Nm, B hp], null where a car has no point. */
export function mergeCurves(a: [number, number, number][], b: [number, number, number][]): (number | null)[][] {
  const rpm = [...new Set([...a, ...b].map((p) => p[0]))].sort((x, y) => x - y);
  const at = (c: [number, number, number][], i: 1 | 2) => {
    const m = new Map(c.map((p) => [p[0], p[i]]));
    return rpm.map((r) => m.get(r) ?? null);
  };
  return [rpm, at(a, 1), at(a, 2), at(b, 1), at(b, 2)];
}

/** Pace in this car (km-weighted over its tracks), from /api/ratings. */
export function paceOf(r: Ratings | null, game: Game, lapCar: string): number | null {
  return r && lapCar ? inCar(r, lapCar, game).pace : null;
}

/** This car's mastery combos, best level first. */
export function masteryOf(m: Mastery | null, game: Game, lapCar: string): Combo[] {
  if (!m || !lapCar) return [];
  const rank: Record<Level, number> = { alien: 4, pro: 3, club: 2, rookie: 1 };
  return m.combos.filter((c) => c.game === game && sameCar(c.car, lapCar)).sort((x, y) => (y.level ? rank[y.level] : 0) - (x.level ? rank[x.level] : 0));
}

/** Tracks each car was driven at, and how many both share. */
export function trackCounts(c: Compare): { a: number; b: number; shared: number } {
  return { a: c.a.driving.best.length, b: c.b.driving.best.length, shared: c.shared.length };
}

/** B's gap to A: "B +0.354 s" (B slower). */
export function gapText(gapMs: number): string {
  if (gapMs === 0) return 'Same time';
  return `B ${fmtDelta(gapMs)} s`;
}

/** By class, then name. */
export function sortChoices(list: CarChoice[]): CarChoice[] {
  return [...list].sort((x, y) => x.class.localeCompare(y.class) || x.name.localeCompare(y.name));
}

/** With the filter on, only driven cars, but a car already picked stays in the list. */
export function visibleChoices(list: CarChoice[], onlyDriven: boolean, keep: string[] = []): CarChoice[] {
  return onlyDriven ? list.filter((c) => c.driven || keep.includes(c.id)) : list;
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** A "Compare" link for a car panel: opens the compare page with this car as A. */
export function compareLink(game: Game, id: string, label = 'Compare with…'): HTMLAnchorElement {
  return el('a', { class: 'btn ghost cc-link', href: compareHash({ game, a: id }), title: 'Compare this car with another, side by side' }, label);
}

async function choices(game: Game): Promise<CarChoice[]> {
  const r = await fetch(game === 'evo' ? '/api/evo/launch' : '/api/ac/launch');
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  const s: { cars: { id: string; name: string; class: string; stats: CarStats }[] } = await r.json();
  return sortChoices(s.cars.map((c) => ({ id: c.id, name: c.name, class: c.class, driven: c.stats.laps > 0 || c.stats.races > 0 })));
}

function picker(side: Side, list: CarChoice[], q: Query): HTMLElement {
  const s = el('select', { 'aria-label': `Car ${side.toUpperCase()}` }) as HTMLSelectElement;
  s.append(el('option', { value: '' }, 'Pick a car'));
  const groups = new Map<string, HTMLOptGroupElement>();
  for (const c of visibleChoices(list, q.driven, [q.a, q.b])) {
    const g = c.class || 'Other';
    if (!groups.has(g)) groups.set(g, el('optgroup', { label: g }));
    groups.get(g)!.append(el('option', { value: c.id }, c.name));
  }
  s.append(...groups.values());
  s.value = q[side];
  s.onchange = () => { location.hash = compareHash({ ...q, [side]: s.value }); };
  return el('label', { class: `cc-pick ${side}` }, el('span', { class: 'cc-tag' }, side.toUpperCase()), s);
}

function carHead(c: CarSide, side: Side): HTMLElement {
  const line = [c.brand, c.year ? String(c.year) : '', c.class].filter(Boolean).join(' · ');
  return el('div', { class: `cc-car ${side}` },
    c.image ? el('img', { src: c.image, alt: c.name, loading: 'lazy' }) : el('div', { class: 'cc-noimg' }, c.name.slice(0, 2)),
    el('div', {}, el('div', { class: 'cc-tag' }, side.toUpperCase()), el('h3', {}, c.name), el('div', { class: 'muted' }, line)));
}

function table(title: string, rows: { label: string; a: Node | string; b: Node | string; better: Side | null; note?: string }[]): HTMLElement {
  const t = el('table', { class: 'laps cc-table' }, el('tr', {}, el('th', {}, ''), el('th', { class: 'a' }, 'A'), el('th', { class: 'b' }, 'B')));
  for (const r of rows) {
    t.append(el('tr', {},
      el('td', { class: 'muted' }, r.label, ...(r.note ? [el('span', { class: 'cc-note' }, ` ${r.note}`)] : [])),
      el('td', { class: `num${r.better === 'a' ? ' cc-better' : ''}` }, r.a),
      el('td', { class: `num${r.better === 'b' ? ' cc-better' : ''}` }, r.b)));
  }
  return el('section', { class: 'panel cc-sec' }, el('h3', {}, title), t);
}

function rpmNote(s: Specs, which: 'power' | 'torque'): string {
  const r = which === 'power' ? s.power_rpm : s.torque_rpm;
  return r ? ` @ ${Math.round(r)}` : '';
}

function specTable(c: Compare): HTMLElement {
  const rows = c.rows.map((r) => {
    const extra = (s: Specs) => (r.label === 'Power' ? rpmNote(s, 'power') : r.label === 'Torque' ? rpmNote(s, 'torque') : '');
    return { label: r.label, a: fmtCell(r.a, r.unit) + (r.a != null ? extra(c.a.specs) : ''), b: fmtCell(r.b, r.unit) + (r.b != null ? extra(c.b.specs) : ''), better: r.better };
  });
  const box = table('Specs', rows);
  const src = c.a.source === c.b.source ? c.a.source : `A: ${c.a.source}; B: ${c.b.source}`;
  box.append(el('p', { class: 'hint muted' }, `From the game: ${src}.${c.game === 'evo' ? ' EVO has no spec sheet: power and torque are its engine curve with the turbo boost, so treat them as close, not exact.' : ''} Green: better.`));
  return box;
}

function curveChart(c: Compare, host: HTMLElement): (() => void) | null {
  if (!c.a.curve.length && !c.b.curve.length) {
    host.append(el('p', { class: 'muted' }, 'No power or torque curve in the game data for these cars.'));
    return null;
  }
  const css = getComputedStyle(document.documentElement);
  const color = (v: string, d: string) => css.getPropertyValue(v).trim() || d;
  const A = color('--a', '#4c9aff'), B = color('--b', '#ff8b3d');
  const data = mergeCurves(c.a.curve, c.b.curve);
  const line = (label: string, stroke: string, scale: string, dash?: number[]) => ({ label, stroke, scale, width: 2, spanGaps: true, dash, points: { show: false }, value: (_u: uPlot, v: number | null) => (v == null ? '—' : `${Math.round(v)} ${scale}`) });
  const u = new uPlot({
    width: host.clientWidth || 800,
    height: 300,
    scales: { x: { time: false }, Nm: {}, hp: {} },
    axes: [
      { stroke: '#8b93a3', grid: { stroke: '#1d232c' }, values: (_u, v) => v.map((r) => `${r}`), label: 'rpm' },
      { scale: 'Nm', stroke: '#8b93a3', grid: { stroke: '#1d232c' }, size: 56, label: 'Nm' },
      { scale: 'hp', side: 1, stroke: '#8b93a3', grid: { show: false }, size: 56, label: 'hp' },
    ],
    series: [
      { label: 'rpm', value: (_u, v) => (v == null ? '' : `${Math.round(v)} rpm`) },
      line(`A torque`, A, 'Nm'), line(`A power`, A, 'hp', [6, 4]),
      line(`B torque`, B, 'Nm'), line(`B power`, B, 'hp', [6, 4]),
    ],
  }, data as uPlot.AlignedData, host);
  host.append(el('p', { class: 'hint muted' }, 'Solid: torque (left axis). Dashed: power (right axis).'));
  const onResize = () => {
    if (!host.isConnected) { window.removeEventListener('resize', onResize); u.destroy(); return; }
    u.setSize({ width: host.clientWidth, height: 300 });
  };
  window.addEventListener('resize', onResize);
  return () => { window.removeEventListener('resize', onResize); u.destroy(); };
}

function levels(list: Combo[]): Node {
  if (!list.length) return el('span', { class: 'muted' }, '—');
  const box = el('div', { class: 'cc-levels' });
  for (const x of list.slice(0, 4)) box.append(el('div', {}, el('span', { class: `chip ms-level ${x.level ?? 'none'}` }, x.level ? LEVEL_NAME[x.level] : 'No level yet'), ' ', el('a', { href: trackHash(x) }, trackName(x))));
  if (list.length > 4) box.append(el('div', { class: 'muted' }, `+${list.length - 4} more`));
  return box;
}

function drivingTable(c: Compare, r: Ratings | null, m: Mastery | null): HTMLElement {
  const da = c.a.driving, db = c.b.driving;
  const pa = paceOf(r, c.game, da.lap_car), pb = paceOf(r, c.game, db.lap_car);
  const ia = da.incidents.per10, ib = db.incidents.per10;
  const n = (v: number | null | undefined, f: (x: number) => string = String) => (v == null ? '—' : f(v));
  const t = trackCounts(c);
  const races = (d: Driving) => (d.races ? `${d.races} (${d.wins} win${d.wins === 1 ? '' : 's'}, ${d.podiums} podium${d.podiums === 1 ? '' : 's'})` : '0');
  const box = table('Your driving', [
    { label: 'Driven', a: `${da.km.toFixed(1)} km`, b: `${db.km.toFixed(1)} km`, better: null },
    { label: 'Laps', a: String(da.laps), b: String(db.laps), better: null },
    { label: 'Tracks', a: String(t.a), b: String(t.b), better: null, note: t.shared ? `${t.shared} in both` : '' },
    { label: 'Races', a: races(da), b: races(db), better: null },
    { label: 'Pace rating', a: n(pa), b: n(pb), better: better(pa, pb, true) },
    { label: 'Incidents per 10 km', a: n(ia, (x) => x.toFixed(2)), b: n(ib, (x) => x.toFixed(2)), better: better(ia, ib, false), note: 'timed laps and races' },
    { label: 'Mastery', a: levels(masteryOf(m, c.game, da.lap_car)), b: levels(masteryOf(m, c.game, db.lap_car)), better: null },
  ]);
  if (!r) box.append(el('p', { class: 'hint muted' }, 'Ratings could not be read; pace is left out.'));
  return box;
}

function sharedTable(c: Compare): HTMLElement {
  const sec = el('section', { class: 'panel cc-sec' }, el('h3', {}, 'Same track'));
  if (!c.shared.length) {
    sec.append(el('p', { class: 'muted' }, 'No track has a valid timed lap in both cars yet.'));
  } else {
    const t = el('table', { class: 'laps cc-table' }, el('tr', {}, ...['Track', 'A best', 'B best', 'Gap', ''].map((h, i) => el('th', { class: i === 1 ? 'a' : i === 2 ? 'b' : '' }, h))));
    for (const s of c.shared) {
      t.append(el('tr', {},
        el('td', {}, el('a', { href: trackHash({ game: c.game, track: s.track, layout: s.layout }) }, trackName(s))),
        el('td', { class: `num${s.gap_ms > 0 ? ' cc-better' : ''}` }, fmtLap(s.a.lap_ms)),
        el('td', { class: `num${s.gap_ms < 0 ? ' cc-better' : ''}` }, fmtLap(s.b.lap_ms)),
        el('td', { class: `num ${s.gap_ms > 0 ? 'slower' : s.gap_ms < 0 ? 'faster' : ''}` }, gapText(s.gap_ms)),
        el('td', {}, el('a', { href: `#/compare/${s.a.id}/${s.b.id}`, title: 'Both laps on the lap compare page' }, 'Compare laps →'))));
    }
    sec.append(t);
  }
  const only = (mine: CarStats['best'], other: CarStats['best']) => mine.filter((x) => !other.some((y) => y.track === x.track && y.layout === x.layout));
  const oa = only(c.a.driving.best, c.b.driving.best), ob = only(c.b.driving.best, c.a.driving.best);
  const list = (side: Side, l: CarStats['best']) => el('p', { class: 'hint' }, el('span', { class: `cc-tag ${side}` }, side.toUpperCase()), ' only: ',
    ...l.flatMap((x, i) => [i ? ', ' : '', el('a', { href: trackHash({ game: c.game, track: x.track, layout: x.layout }) }, trackName(x)), x.best_ms ? ` ${fmtLap(x.best_ms)}` : ''] as (Node | string)[]));
  if (oa.length) sec.append(list('a', oa));
  if (ob.length) sec.append(list('b', ob));
  return sec;
}

let leave: (() => void) | null = null;

export async function showCarCompare(app: HTMLElement): Promise<void> {
  leave?.();
  leave = null;
  const here = location.hash;
  const q = parseHash(here);
  const tabs = el('div', { class: 'evo-seg cc-games' }, ...(['evo', 'ac'] as Game[]).map((g) => el('a', { class: `btn ghost${q.game === g ? ' on' : ''}`, href: compareHash({ game: g, driven: q.driven }) }, g === 'evo' ? 'EVO' : 'AC')));
  const head = pageHead({ title: 'Compare cars', sub: 'Two cars side by side: specs from the game, and your driving in each.', actions: [tabs] });
  const pick = el('div', { class: 'cc-picks' }, el('span', { class: 'muted' }, 'Reading the car list…'));
  const body = el('div', { class: 'cc-body' });
  app.replaceChildren(head, pick, body);

  choices(q.game).then((list) => {
    if (location.hash !== here) return;
    const swap = el('button', { type: 'button', class: 'btn ghost', title: 'Swap A and B' }, '⇄');
    swap.onclick = () => { location.hash = compareHash({ ...q, a: q.b, b: q.a }); };
    const only = el('input', { type: 'checkbox' }) as HTMLInputElement;
    only.checked = q.driven;
    only.onchange = () => { location.hash = compareHash({ ...q, driven: only.checked }); };
    const onlyLabel = el('label', { class: 'cc-driven muted' }, only, ' Show only driven cars');
    pick.replaceChildren(picker('a', list, q), swap, picker('b', list, q), onlyLabel);
  }).catch(() => pick.replaceChildren(el('p', { class: 'error' }, `Could not read the ${q.game.toUpperCase()} car list.`)));

  if (!q.a || !q.b) {
    body.append(el('p', { class: 'muted' }, q.a || q.b ? 'Pick the second car.' : 'Pick two cars.'));
    return;
  }
  body.append(el('p', { class: 'muted' }, 'Loading…'));
  const url = `/api/cars/compare?${new URLSearchParams({ game: q.game, a: q.a, b: q.b })}`;
  const [res, ratings, mastery] = await Promise.all([
    fetch(url).then(async (r) => (r.ok ? ((await r.json()) as Compare) : Promise.reject(new Error(await r.text())))).catch((e: Error) => e),
    getRatings().catch(() => null),
    getMastery().catch(() => null),
  ]);
  if (location.hash !== here) return;
  if (res instanceof Error) {
    body.replaceChildren(el('p', { class: 'error' }, res.message || 'Could not compare these cars.'));
    return;
  }
  const chart = el('div', { class: 'cc-chart' });
  body.replaceChildren(
    el('div', { class: 'cc-cars' }, carHead(res.a, 'a'), carHead(res.b, 'b')),
    el('div', { class: 'cc-cols' }, specTable(res), el('section', { class: 'panel cc-sec' }, el('h3', {}, 'Power and torque'), chart)),
    el('div', { class: 'cc-cols' }, drivingTable(res, ratings, mastery), sharedTable(res)));
  leave = curveChart(res, chart);
}
