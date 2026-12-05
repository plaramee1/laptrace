// Cars page (#284): the Track page turned around. #/cars lists every car you
// drove (picture, game, laps, km, tracks, best level); #/car/<game>/<car> shows
// one car across every track it ran: its best lap there and how it ranks
// against your other cars, km and time driven, sessions, progress over time,
// consistency and incidents per track, setups used and changed, mastery and
// milestones, and the game's own data on the car (EVO content, AC ui_car.json).
// Server: crates/server/src/carpage.rs. Excluded sessions are left out.

import './carpage.css';
import { fmtDelta, fmtLap, pretty } from './api';
import { pageHead } from './pagehead';
import { trackHash, trackName, carColor } from './trackpage';
import { fmtKm } from './distance';
import { getMastery, levelChip, nextText, consistencyText, fmtPct, milestoneHref, refCell, type Combo, type Level, type Mastery, type Milestone } from './mastery';
import { getRatings, inCar, hereText } from './ratings';
import { progressHash } from './progress';
import { fxHash } from './setupfx';
import { compareHash, type Game, type Specs } from './carcompare';
import { incidentsHash } from './offtrack';
import { picsPanel, withPhoto } from './carpics';

export interface Info {
  id: string;
  name: string;
  brand: string;
  year: number | null;
  class: string;
  image: string | null;
  specs: Specs | null;
  source: string;
}

export interface CarRef {
  game: string;
  car: string;
  info: Info | null;
  laps: number;
  valid_laps: number;
  tracks: number;
  sessions: number;
  km: number;
  driven_ms: number;
  last_driven: number;
}

export interface Counts { offs: number; locks: number; spins: number; contacts: number; penalties: number }

export interface TrackRow {
  track: string;
  layout: string;
  laps: number;
  valid_laps: number;
  sessions: number;
  km: number;
  last_driven: number;
  best: { lap_id: number; lap_ms: number; recorded_at: number } | null;
  rank: number | null;
  ranked: number;
  fastest_other: { car: string; lap_id: number; lap_ms: number } | null;
  first_best_ms: number | null;
  history: Array<[number, number]>;
  std_ms: number | null;
  setups: number;
  laps_without_setup: number;
  incidents: Counts;
  per10: number | null;
}

export interface SessionRow {
  key: number;
  track: string;
  layout: string;
  start_ms: number;
  end_ms: number;
  lap_count: number;
  valid_laps: number;
  best_ms: number | null;
  best_lap_id: number | null;
}

export interface CarPage {
  game: string;
  car: string;
  info: Info | null;
  laps: number;
  valid_laps: number;
  km: number;
  driven_ms: number;
  sessions: number;
  first_driven: number;
  last_driven: number;
  races: { races: number; wins: number; podiums: number; dnfs: number };
  incidents: Counts;
  per10: number | null;
  tracks: TrackRow[];
  recent: SessionRow[];
}

type CarId = { game: string; car: string };

// ------------------------------------------------------------------ pure (tested)

/** Link to a car's page. */
export function carHash(c: CarId): string {
  return `#/car/${encodeURIComponent(c.game)}/${encodeURIComponent(c.car)}`;
}

/** The car in a #/car/<game>/<car> hash; null otherwise (the list is #/cars). */
export function parseCarHash(hash: string): CarId | null {
  const m = hash.match(/^#\/car\/([^/?]+)\/([^/?]+)/);
  return m ? { game: decodeURIComponent(m[1]), car: decodeURIComponent(m[2]) } : null;
}

/** The car's name: the game's, else the laps' id made readable. */
export function carName(c: { car: string; info: Info | null }): string {
  return c.info?.name || pretty(c.car);
}

/** "3 h 12 min", "42 min". */
export function fmtDuration(ms: number): string {
  const min = Math.round(ms / 60_000);
  if (min < 60) return `${min} min`;
  return `${Math.floor(min / 60)} h ${String(min % 60).padStart(2, '0')} min`;
}

/** "1st of 3", "only car". */
export function rankText(t: Pick<TrackRow, 'rank' | 'ranked'>): string {
  if (t.rank == null) return '—';
  if (t.ranked <= 1) return 'only car';
  const n = t.rank;
  const sfx = n % 100 >= 11 && n % 100 <= 13 ? 'th' : ['th', 'st', 'nd', 'rd'][n % 10] ?? 'th';
  return `${n}${sfx} of ${t.ranked}`;
}

/** Incident counts as words, "2 offs · 1 lock-up"; '' when clean. */
export function incidentText(c: Counts): string {
  const parts: Array<[number, string, string]> = [[c.offs, 'off', 'offs'], [c.locks, 'lock-up', 'lock-ups'], [c.spins, 'spin', 'spins'], [c.contacts, 'contact', 'contacts'], [c.penalties, 'penalty', 'penalties']];
  return parts.filter(([n]) => n > 0).map(([n, one, many]) => `${n} ${n === 1 ? one : many}`).join(' · ');
}

const LEVELS: Level[] = ['rookie', 'club', 'pro', 'alien'];

/** The car's combos (exact game and car string) and its best level among them. */
export function carCombos(combos: Combo[], c: CarId): Combo[] {
  return combos.filter((x) => x.game === c.game && x.car === c.car);
}
export function bestLevel(combos: Combo[]): Level | null {
  let best = -1;
  for (const c of combos) if (c.level) best = Math.max(best, LEVELS.indexOf(c.level));
  return best >= 0 ? LEVELS[best] : null;
}

/** Milestones for this car (km milestones without a car are left out). */
export function carMilestones(list: Milestone[], c: CarId): Milestone[] {
  return list.filter((m) => m.game === c.game && m.car === c.car);
}

/** Session-best history as % slower than the track's PB, for the progress chart. */
export function progressSeries(tracks: TrackRow[]): Array<{ track: TrackRow; pts: Array<[number, number]> }> {
  return tracks
    .filter((t) => t.best && t.history.length)
    .map((t) => ({ track: t, pts: t.history.map(([at, ms]) => [at, ((ms - t.best!.lap_ms) / t.best!.lap_ms) * 100] as [number, number]) }));
}

/** Spec lines for the car's card. */
export function specLines(s: Specs | null): string[] {
  if (!s) return [];
  const r = (v: number) => String(Math.round(v));
  const out: string[] = [];
  if (s.power_hp != null) out.push(`${r(s.power_hp)} hp${s.power_rpm ? ` @ ${r(s.power_rpm)} rpm` : ''}`);
  if (s.torque_nm != null) out.push(`${r(s.torque_nm)} Nm${s.torque_rpm ? ` @ ${r(s.torque_rpm)} rpm` : ''}`);
  if (s.mass_kg != null) out.push(`${r(s.mass_kg)} kg`);
  if (s.power_hp != null && s.mass_kg) out.push(`${r((s.power_hp / s.mass_kg) * 1000)} hp/t`);
  const drive = [s.drive, s.gears ? `${s.gears}-speed${s.gearbox ? ' ' + s.gearbox : ''}` : s.gearbox].filter(Boolean).join(' · ');
  if (drive) out.push(drive);
  if (s.tyres) out.push(s.tyres);
  if (s.top_speed_kmh != null) out.push(`${r(s.top_speed_kmh)} km/h top`);
  if (s.accel_s != null) out.push(`0–100 ${s.accel_s.toFixed(1)} s`);
  return out;
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** A link to a car's page, for other pages' car names. */
export function carLink(c: CarId, text = pretty(c.car)): HTMLAnchorElement {
  return el('a', { href: carHash(c), class: 'cp-link', title: 'This car on every track' }, text);
}

const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' });
const clock = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });

function picture(info: Info | null, cls: string, game = ''): HTMLElement {
  // AC Rally / ACC with no picture of the game's or yours: the Commons photo (carpics.ts).
  const plain = () => withPhoto(game, info?.id, cls, el('div', { class: `${cls} cp-noimg` }, '🏎'));
  if (info?.image) {
    const img = el('img', { src: info.image, alt: '', loading: 'lazy', class: cls });
    img.onerror = () => img.replaceWith(plain());
    return img;
  }
  return plain();
}

async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw Object.assign(new Error(`HTTP ${r.status}`), { status: r.status });
  return r.json();
}

export async function showCars(app: HTMLElement): Promise<void> {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading cars…'));
  let list: CarRef[];
  try {
    list = await getJson<CarRef[]>('/api/cars');
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load cars: ${e}`));
    return;
  }
  const head = pageHead({ title: 'Cars', sub: 'Every car you drove. Open one to see it on every track.', actions: [el('a', { class: 'button', href: '#/cars/compare' }, 'Compare two cars')] });
  if (!list.length) return void app.replaceChildren(head, el('p', { class: 'muted' }, 'No laps yet.'));
  const grid = el('div', { class: 'cp-grid' });
  const levels = new Map<string, HTMLElement>();
  for (const c of list) {
    const lv = el('span', { class: 'cp-level' });
    levels.set(`${c.game}|${c.car}`, lv);
    grid.append(el('a', { class: 'cp-tile', href: carHash(c) },
      picture(c.info, 'cp-tile-img', c.game),
      el('div', { class: 'cp-tile-body' },
        el('div', { class: 'cp-tile-head' }, el('b', {}, carName(c)), el('span', { class: 'chip' }, c.game.toUpperCase())),
        el('div', { class: 'muted cp-tile-sub' }, [c.info?.class, c.info?.brand && !carName(c).startsWith(c.info.brand) ? c.info.brand : ''].filter(Boolean).join(' · ') || ' '),
        el('div', { class: 'cp-tile-figs' },
          el('span', {}, el('b', {}, String(c.laps)), ' laps'),
          el('span', {}, el('b', {}, fmtKm(c.km)), ''),
          el('span', {}, el('b', {}, String(c.tracks)), c.tracks === 1 ? ' track' : ' tracks'),
          el('span', {}, el('b', {}, fmtDuration(c.driven_ms)))),
        el('div', { class: 'cp-tile-foot' }, lv, el('span', { class: 'muted' }, `last ${day(c.last_driven)}`)))));
  }
  app.replaceChildren(head, grid);
  getMastery().then((m) => {
    for (const c of list) {
      const lv = bestLevel(carCombos(m.combos, c));
      if (lv) levels.get(`${c.game}|${c.car}`)?.replaceChildren(levelChip(lv));
    }
  }).catch(() => {});
}

export async function showCar(app: HTMLElement, id: CarId): Promise<void> {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading car…'));
  const crumbs = [{ label: 'Cars', href: '#/cars' }, { label: pretty(id.car) }];
  let d: CarPage;
  try {
    d = await getJson<CarPage>(`/api/car?${new URLSearchParams({ game: id.game, car: id.car })}`);
  } catch (e) {
    if ((e as { status?: number }).status === 404) return void app.replaceChildren(pageHead({ crumbs, title: pretty(id.car) }), el('p', { class: 'muted' }, 'No laps of yours in this car.'));
    app.replaceChildren(el('p', { class: 'error' }, `Could not load the car: ${e}`));
    return;
  }
  const name = carName(d);
  const compare = (d.game === 'evo' || d.game === 'ac') && d.info
    ? el('a', { class: 'button', href: compareHash({ game: d.game as Game, a: d.info.id }), title: 'Side by side with another car' }, 'Compare')
    : '';
  const head = pageHead({
    crumbs: [{ label: 'Cars', href: '#/cars' }, { label: name }],
    title: name,
    actions: [compare],
    sub: [d.game.toUpperCase(), d.info?.class ? ` · ${d.info.class}` : '', d.info?.year ? ` · ${d.info.year}` : '', ` · first driven ${day(d.first_driven)}, last ${day(d.last_driven)}`],
  });

  // ---- hero: picture, the game's data, the figures
  const specs = specLines(d.info?.specs ?? null);
  const ratingLine = el('div', { class: 'cp-rating muted' });
  const hero = el('section', { class: 'combo cp-hero' },
    picture(d.info, 'cp-hero-img', d.game),
    el('div', { class: 'cp-hero-body' },
      el('div', { class: 'cp-figs' },
        fig('Laps', String(d.laps), `${d.valid_laps} valid`),
        fig('Distance', fmtKm(d.km), `${fmtDuration(d.driven_ms)} driving`),
        fig('Tracks', String(d.tracks.length), `${d.sessions} session${d.sessions === 1 ? '' : 's'}`),
        fig('Races', String(d.races.races), d.races.races ? `${d.races.wins} won · ${d.races.podiums} podium${d.races.podiums === 1 ? '' : 's'}${d.races.dnfs ? ` · ${d.races.dnfs} DNF` : ''}` : 'none logged'),
        fig('Incidents', d.per10 != null ? d.per10.toFixed(2) : '—', d.per10 != null ? 'points per 10 km' : 'under 1 km of timed laps')),
      ratingLine,
      specs.length
        ? el('div', { class: 'cp-specs' }, ...specs.map((s) => el('span', { class: 'chip' }, s)), el('span', { class: 'cc-note' }, ` ${d.info!.source}`))
        : el('p', { class: 'muted cp-nospecs' }, d.game === 'acc' ? 'No car data from ACC.' : 'No car data found in the game.')));
  getRatings().then((r) => {
    const t = hereText(inCar(r, d.car, d.game));
    if (t) ratingLine.append(el('a', { href: '#/ratings' }, 'Ratings'), ` ${t}`);
  }).catch(() => {});

  // ---- per track
  const bestTable = el('table', { class: 'laps cp-table' },
    el('tr', {}, ...['Track', 'Best', 'Rank of your cars', 'Fastest other car', 'First session → PB', 'Spread', 'Sessions', 'Laps', 'Distance', 'Setups', 'Incidents', 'Last driven'].map((h) => el('th', {}, h))));
  for (const t of d.tracks) {
    const w = { game: d.game, track: t.track, layout: t.layout };
    const b = t.best;
    const other = t.fastest_other;
    const gain = b && t.first_best_ms != null && t.first_best_ms !== b.lap_ms ? b.lap_ms - t.first_best_ms : null;
    const inc = incidentText(t.incidents);
    bestTable.append(el('tr', { class: b ? '' : 'cp-nobest' },
      el('td', {}, el('a', { href: trackHash(w), class: 'cp-link' }, trackName(w))),
      el('td', { class: 'num' }, b ? el('a', { href: `#/compare/ideal/${b.lap_id}`, title: 'This lap against its ideal' }, el('b', {}, fmtLap(b.lap_ms))) : el('span', { class: 'muted' }, 'no valid lap')),
      el('td', { class: `num${t.rank === 1 && t.ranked > 1 ? ' cp-first' : ''}` }, rankText(t)),
      el('td', {}, other
        ? el('span', {}, `${pretty(other.car)} `, b
          ? el('a', { class: `num ${other.lap_ms < b.lap_ms ? 'slower' : 'faster'}`, href: `#/compare/${other.lap_id}/${b.lap_id}`, title: 'Compare the two best laps' }, fmtDelta(b.lap_ms - other.lap_ms))
          : el('span', { class: 'num muted' }, fmtLap(other.lap_ms)))
        : el('span', { class: 'muted' }, '—')),
      el('td', { class: 'num' }, t.first_best_ms != null && b ? el('a', { href: progressHash({ ...w, car: d.car }), title: 'Progress over time' },
        gain != null ? `${fmtLap(t.first_best_ms)} → ${fmtLap(b.lap_ms)} ` : 'first session', gain != null ? el('span', { class: 'faster' }, fmtDelta(gain)) : '') : '—'),
      el('td', { class: 'num muted' }, t.std_ms != null ? `±${(t.std_ms / 1000).toFixed(2)} s` : '—'),
      el('td', { class: 'num' }, String(t.sessions)),
      el('td', { class: 'num' }, `${t.valid_laps} / ${t.laps}`),
      el('td', { class: 'num' }, fmtKm(t.km)),
      el('td', {}, t.setups ? el('a', { href: fxHash({ ...w, car: d.car }), title: 'What each setup change did' }, t.setups === 1 ? '1 setup' : `${t.setups} setups, ${t.setups - 1} change${t.setups === 2 ? '' : 's'}`) : el('span', { class: 'muted' }, 'none recorded')),
      el('td', { class: inc ? '' : 'muted' }, inc ? el('a', { href: incidentsHash(w, d.car), title: t.per10 != null ? `${t.per10.toFixed(2)} points per 10 km` : '' }, inc) : 'clean'),
      el('td', { class: 'muted' }, day(t.last_driven))));
  }
  const tracksSec = el('section', { class: 'combo' }, el('h2', {}, 'Tracks'), bestTable,
    el('p', { class: 'muted hint' }, 'Best = your fastest valid lap in this car there; rank against the other cars you drove there. First session → PB: the best of your first session there and your best since. Spread = standard deviation of the valid laps.'));

  // ---- progress over time
  const prog = progressChart(d.tracks);

  // ---- mastery and milestones
  const mast = el('section', { class: 'combo cp-mastery' });
  mast.hidden = true;
  getMastery().then((m: Mastery) => {
    const rows = carCombos(m.combos, d).sort((a, b) => b.last_driven - a.last_driven);
    const ms = carMilestones(m.milestones, d).slice(0, 8);
    if (!rows.length && !ms.length) return;
    if (rows.length) {
      const t = el('table', { class: 'laps' }, el('tr', {}, ...['Track', 'Level', 'To next level', 'Measured against', 'PB / ref', 'Consistency'].map((h) => el('th', {}, h))));
      for (const c of rows) t.append(el('tr', {},
        el('td', {}, el('a', { href: trackHash(c), class: 'cp-link' }, trackName(c))),
        el('td', {}, levelChip(c.level)),
        el('td', { class: 'num' }, nextText(c, m.min_laps)),
        el('td', { class: 'num' }, refCell(c, m.min_laps)),
        el('td', { class: 'num' }, fmtPct(c)),
        el('td', { class: 'num muted' }, consistencyText(c))));
      mast.append(el('h2', {}, 'Mastery'), t);
    }
    if (ms.length) mast.append(el('h3', {}, 'Milestones'), el('ul', { class: 'cp-ms' }, ...ms.map((x) => el('li', {}, el('a', { href: milestoneHref(x) }, x.title), el('span', { class: 'muted' }, ` ${[x.track ? trackName(x) : '', x.detail].filter(Boolean).join(' · ')} · ${day(x.at)}`)))));
    mast.hidden = false;
  }).catch(() => {});

  // ---- sessions
  const st = el('table', { class: 'laps cp-table' }, el('tr', {}, ...['When', 'Track', 'Laps', 'Best', ''].map((h) => el('th', {}, h))));
  for (const s of d.recent) st.append(el('tr', {},
    el('td', { class: 'muted' }, `${day(s.start_ms)} ${clock(s.start_ms)}`),
    el('td', {}, trackName(s)),
    el('td', { class: 'num' }, `${s.valid_laps} / ${s.lap_count}`),
    el('td', { class: 'num' }, s.best_ms != null ? fmtLap(s.best_ms) : '—'),
    el('td', {}, el('a', { href: `#/sessions/${s.key}` }, 'open'))));
  const sessSec = el('section', { class: 'combo' }, el('h2', {}, 'Recent sessions'), st,
    d.sessions > d.recent.length ? el('p', { class: 'muted hint' }, `${d.recent.length} of ${d.sessions}; `, el('a', { href: '#/sessions' }, 'all sessions')) : '');

  app.replaceChildren(head, hero, picsPanel(d.game, d.car, () => void showCar(app, id)), tracksSec, prog, mast, sessSec);
}

function fig(label: string, value: string, sub: string): HTMLElement {
  return el('div', { class: 'cp-fig' }, el('div', { class: 'cp-fig-l' }, label), el('div', { class: 'cp-fig-v' }, value), el('div', { class: 'cp-fig-s' }, sub));
}

/** Each session's best, as % slower than the PB at that track, over time: one line per track. */
function progressChart(tracks: TrackRow[]): HTMLElement {
  const series = progressSeries(tracks);
  const sec = el('section', { class: 'combo cp-prog' }, el('h2', {}, 'Progress over time'));
  if (!series.some((s) => s.pts.length > 1)) {
    sec.append(el('p', { class: 'muted' }, 'Needs two sessions with a valid lap at the same track.'));
    return sec;
  }
  const W = 760, H = 220, L = 52, R = 12, T = 12, B = 28;
  const xs = series.flatMap((s) => s.pts.map((p) => p[0]));
  const x0 = Math.min(...xs), x1 = Math.max(...xs);
  const yMax = Math.max(0.5, Math.min(10, Math.max(...series.flatMap((s) => s.pts.map((p) => p[1])))));
  const X = (t: number) => L + (x1 === x0 ? (W - L - R) / 2 : ((t - x0) / (x1 - x0)) * (W - L - R));
  const Y = (v: number) => T + (Math.min(v, yMax) / yMax) * (H - T - B);
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', `0 0 ${W} ${H}`);
  svg.setAttribute('class', 'cp-prog-svg');
  const add = (tag: string, a: Record<string, string>, text?: string) => {
    const e = document.createElementNS(ns, tag);
    for (const [k, v] of Object.entries(a)) e.setAttribute(k, v);
    if (text != null) e.textContent = text;
    svg.append(e);
    return e;
  };
  for (const v of [0, yMax / 2, yMax]) {
    add('line', { x1: String(L), x2: String(W - R), y1: String(Y(v)), y2: String(Y(v)), class: 'cp-grid' });
    add('text', { x: String(L - 6), y: String(Y(v) + 4), 'text-anchor': 'end', class: 'cp-axis' }, v === 0 ? 'PB' : `+${v.toFixed(1)}%`);
  }
  add('text', { x: String(L), y: String(H - 8), class: 'cp-axis' }, day(x0));
  add('text', { x: String(W - R), y: String(H - 8), 'text-anchor': 'end', class: 'cp-axis' }, day(x1));
  const legend = el('div', { class: 'cp-legend' });
  series.forEach((s, i) => {
    const c = carColor(i);
    add('polyline', { points: s.pts.map(([t, v]) => `${X(t).toFixed(1)},${Y(v).toFixed(1)}`).join(' '), fill: 'none', stroke: c, 'stroke-width': '2' });
    for (const [t, v] of s.pts) add('circle', { cx: X(t).toFixed(1), cy: Y(v).toFixed(1), r: '3', fill: c }).appendChild(document.createElementNS(ns, 'title')).textContent = `${trackName(s.track)} ${day(t)}: +${v.toFixed(2)}%`;
    legend.append(el('span', {}, el('span', { class: 'tp-swatch', style: `background:${c}` }), ` ${trackName(s.track)}`));
  });
  sec.append(svg, legend, el('p', { class: 'muted hint' }, 'Each session\'s best lap, as % slower than your best at that track in this car. The top line is the PB: the closer to it, the better.'));
  return sec;
}
