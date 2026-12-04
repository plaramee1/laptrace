// Driver ratings (#152): race rating (Elo against the AI), pace rating (laps
// against mastery's reference) and a safety grade, from /api/ratings. The
// #/ratings page, a home card, and a line for the track page and EVO's car
// detail. Every number is worked out on the server from stored data.

import './ratings.css';
import { fmtLap, pretty } from './api';
import { pageHead } from './pagehead';
import { trackHash, trackName } from './trackpage';

export interface Point { at: number; value: number; delta: number; session_key: number | null }

export interface RatedRace {
  started_at: number;
  at: number;
  game: string;
  track: string;
  layout: string;
  car: string;
  source: 'evo results' | 'race log';
  laps: number;
  position: number;
  field: number;
  dnf: boolean;
  wins: number;
  losses: number;
  ai_strength: number;
  ai_from: 'save' | 'default';
  session_key: number | null;
  class: string;
  skipped: string | null;
  ai_rating: number;
  before: number;
  after: number;
  delta: number;
  class_before: number;
  class_after: number;
}

export interface ComboPace { game: string; track: string; layout: string; car: string; rating: number; ref_ms: number; ref_label: string; last_best_ms: number; km: number; sessions: number }
export interface Counts { offs: number; locks: number; spins: number; contacts: number; penalties: number }
export type Grade = 'A' | 'B' | 'C' | 'D';

export interface Formula {
  start: number; k: number; provisional: number; provisional_k: number; min_race_laps: number;
  ai_strength: number; ai_from: 'save' | 'default'; ai_at_90: number; ai_per_pct: number;
  pace_max: number; pace_per_pct: number; pace_half_life: number;
  window_km: number; min_km: number; pts: [number, number, number, number, number]; grades: [number, number, number];
}

export interface Ratings {
  race: {
    rating: number; delta: number | null; races: number; provisional: boolean; history: Point[];
    classes: { class: string; rating: number; races: number; history: Point[] }[];
    list: RatedRace[];
  };
  pace: { rating: number | null; delta: number | null; history: Point[]; combos: ComboPace[] };
  safety: {
    km: number; counts: Counts; per10: number; grade: Grade | null; delta: number | null;
    history: { at: number; per10: number; grade: Grade | null; session_key: number | null }[];
  };
  formula: Formula;
}

export async function getRatings(): Promise<Ratings> {
  const r = await fetch('/api/ratings');
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

// ------------------------------------------------------------------ pure (tested)

/** "+12", "−8", "±0": a rating change, whole points. */
export function fmtChange(d: number | null | undefined): string {
  if (d == null) return '';
  const v = Math.round(d);
  return v > 0 ? `+${v}` : v < 0 ? `−${-v}` : '±0';
}

/** Tone of a change: up is good for race and pace, down is good for safety (fewer incidents). */
export function tone(d: number | null | undefined, lowerIsBetter = false): 'gain' | 'loss' | '' {
  if (d == null || Math.abs(d) < (lowerIsBetter ? 0.005 : 0.5)) return '';
  return (d > 0) !== lowerIsBetter ? 'gain' : 'loss';
}

/** "2.47 per 10 km". */
export function per10Text(v: number): string {
  return `${v.toFixed(2)} per 10 km`;
}

/** Same car name in EVO's results and laptrace's laps (one may be longer). */
export function sameCar(a: string, b: string): boolean {
  const n = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, ' ').trim();
  const x = n(a), y = n(b);
  return !!x && !!y && (x === y || x.startsWith(`${y} `) || y.startsWith(`${x} `));
}

export interface Here { pace: number | null; km: number; races: number; change: number }

/** Pace (km-weighted over the matching car/tracks) and the rated races that match. */
export function here(r: Ratings, comboOk: (c: ComboPace) => boolean, raceOk: (x: RatedRace) => boolean): Here {
  const combos = r.pace.combos.filter(comboOk);
  const km = combos.reduce((s, c) => s + c.km, 0);
  const w = combos.reduce((s, c) => s + Math.max(c.km, 0.001), 0);
  const pace = combos.length ? Math.round(combos.reduce((s, c) => s + c.rating * Math.max(c.km, 0.001), 0) / w) : null;
  const rated = r.race.list.filter((x) => !x.skipped && raceOk(x));
  return { pace, km, races: rated.length, change: rated.reduce((s, x) => s + x.delta, 0) };
}

export const atTrack = (r: Ratings, w: { game: string; track: string; layout: string }): Here =>
  here(r, (c) => c.game === w.game && c.track === w.track && c.layout === w.layout, (x) => x.game === w.game && x.track === w.track && x.layout === w.layout);

export const inCar = (r: Ratings, name: string, game = 'evo'): Here =>
  here(r, (c) => c.game === game && sameCar(c.car, name), (x) => x.game === game && sameCar(x.car, name));

/** "Pace 1830 · 2 races, +97": empty when there is nothing to say. */
export function hereText(h: Here): string {
  const parts: string[] = [];
  if (h.pace != null) parts.push(`Pace ${h.pace}`);
  if (h.races) parts.push(`${h.races} rated race${h.races === 1 ? '' : 's'}, ${fmtChange(h.change)} race rating`);
  return parts.join(' · ');
}

/** "P1 of 10", "DNF (P4 of 10)". */
export function resultText(x: Pick<RatedRace, 'position' | 'field' | 'dnf'>): string {
  const p = x.position > 0 ? `P${x.position}${x.field ? ` of ${x.field}` : ''}` : 'position unknown';
  return x.dnf ? `DNF (${p})` : p;
}

/** Scales for a rating history chart: evenly spaced points, values padded. */
export function scale(values: number[], W: number, H: number, pad = { L: 48, R: 12, T: 10, B: 24 }, floor?: number) {
  if (!values.length) return null;
  let lo = Math.min(...values), hi = Math.max(...values);
  const span = Math.max(hi - lo, Math.abs(hi) * 0.02, 1);
  lo -= span * 0.15; hi += span * 0.15;
  if (floor != null) lo = Math.max(lo, floor);
  const n = values.length;
  return {
    lo, hi,
    x: (i: number) => (n === 1 ? (pad.L + W - pad.R) / 2 : pad.L + (i * (W - pad.L - pad.R)) / (n - 1)),
    y: (v: number) => pad.T + ((hi - v) * (H - pad.T - pad.B)) / (hi - lo),
  };
}

/** The "How is this computed?" text, from the server's constants. */
export function formulaLines(f: Formula): { title: string; lines: string[] }[] {
  const ai = (s: number) => Math.round(f.ai_at_90 + (s - 90) * f.ai_per_pct);
  return [
    { title: 'Race rating', lines: [
      `Starts at ${f.start}. Each race against the AI is scored as one-on-one results against every other car: a win if you finished ahead, a loss if not. A DNF loses to everyone still running.`,
      `Each AI car is rated from the AI strength: 80% = ${ai(80)}, 90% = ${ai(90)}, 100% = ${ai(100)} (${f.ai_per_pct} points per %). ${f.ai_from === 'save' ? `EVO's race save says ${f.ai_strength}% (${ai(f.ai_strength)}); its results files do not record it, so that value is used for every EVO race.` : `The game does not say, so ${f.ai_strength}% (${ai(f.ai_strength)}) is assumed.`} AC and ACC races assume ${90}%.`,
      `Change = K × (wins − expected wins) ÷ opponents, with K = ${f.k} (${f.k * f.provisional_k} for the first ${f.provisional} races). Expected score against one car = 1 ÷ (1 + 10^((AI − you) ÷ 400)). Dividing by the opponents means a 20-car race moves it no more than a 1-against-1. Finishing mid-field against AI rated like you changes nothing.`,
      `Races under ${f.min_race_laps} laps (quit on lap 1 included) do not count. Sources: EVO's results files (every driver), else laptrace's race log (your position only). One rating overall and one per class.`,
    ] },
    { title: 'Pace rating', lines: [
      `Per car and track: each session's best valid lap against the same reference as the Mastery page (Kunos times, the AI at 100%, your target, else your simulated lap). Its Alien time scores ${f.pace_max - 2 * f.pace_per_pct}, its Pro time ${f.pace_max - 4 * f.pace_per_pct}, its Club time ${f.pace_max - 7 * f.pace_per_pct}, in straight lines between; beyond them ${f.pace_per_pct} points per % of the reference lap, up to ${f.pace_max}.`,
      `Sessions are averaged with the newest weighing most (a session ${f.pace_half_life} sessions older weighs half), so a slow session pulls it down. Today's reference is used for every session. Overall: weighted by km driven per car and track. A car/track counts once it has a mastery level. A session whose best lap is ${Math.round(100 + f.pace_max / f.pace_per_pct)}% or slower on that scale (the Club time being 107%) scores 0 and is left out.`,
    ] },
    { title: 'Safety', lines: [
      `Incident points per 10 km over your last ${f.window_km} km: track limits ${f.pts[0]}, lock-up ${f.pts[1]}, spin or big moment ${f.pts[2]}, contact in a race ${f.pts[3]}, penalty ${f.pts[4]}.`,
      `A spin or big moment: speed down 40% or more within 2 s from over 60 km/h with the brake off. Lock-ups count only on laps recorded since lock-up detection; several wheels at one spot are one.`,
      `Grade: A under ${f.grades[0]}, B under ${f.grades[1]}, C under ${f.grades[2]}, D above. No grade until ${f.min_km} km.`,
    ] },
    { title: 'All three', lines: ['Recomputed from stored laps and races every time something changes. Excluded sessions count for none of them.'] },
  ];
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const NS = 'http://www.w3.org/2000/svg';
function svg(tag: string, attrs: Record<string, string | number> = {}, ...kids: Node[]): SVGElement {
  const e = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  e.append(...kids);
  return e;
}

const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
const when = (ms: number) => new Date(ms).toLocaleString(undefined, { weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });

export function change(d: number | null | undefined, lowerIsBetter = false, fmt: (d: number) => string = fmtChange): HTMLElement | string {
  if (d == null) return '';
  return el('span', { class: `rt-change ${tone(d, lowerIsBetter)}` }, fmt(d));
}

/** A rating history as a line: one point per race or session, a tooltip on each. */
function chart(points: { at: number; value: number; label: string; href?: string }[], cls: string, opts: { bands?: number[]; floor?: number; fmt?: (v: number) => string } = {}): SVGSVGElement {
  const W = 640, H = 190;
  const plot = svg('svg', { viewBox: `0 0 ${W} ${H}`, class: `rt-chart ${cls}`, role: 'img' }) as SVGSVGElement;
  const values = points.map((p) => p.value);
  const own = scale(values, W, H);
  if (!own) return plot;
  // The bounds stretch the values' range only; they are not points along the line.
  const s = { ...scale(values.concat(opts.bands ?? []), W, H, undefined, opts.floor)!, x: own.x };
  const fmt = opts.fmt ?? ((v: number) => String(Math.round(v)));
  if (opts.bands) {
    // Grade bounds instead of a plain grid (safety: lower is better).
    const letters = ['A', 'B', 'C', 'D'];
    opts.bands.forEach((b, i) => {
      plot.append(svg('line', { x1: 48, x2: W - 12, y1: s.y(b), y2: s.y(b), class: 'band' }),
        svg('text', { x: 44, y: s.y(b) + 4, 'text-anchor': 'end', class: 'axis' }, document.createTextNode(fmt(b))),
        svg('text', { x: W - 14, y: s.y(b) + 13, 'text-anchor': 'end', class: 'axis grade' }, document.createTextNode(letters[i])));
    });
    plot.append(svg('text', { x: W - 14, y: s.y(opts.bands[opts.bands.length - 1]) - 5, 'text-anchor': 'end', class: 'axis grade' }, document.createTextNode('D')));
  } else {
    for (let k = 0; k <= 3; k++) {
      const v = s.lo + ((s.hi - s.lo) * k) / 3;
      plot.append(svg('line', { x1: 48, x2: W - 12, y1: s.y(v), y2: s.y(v), class: 'grid' }),
        svg('text', { x: 44, y: s.y(v) + 4, 'text-anchor': 'end', class: 'axis' }, document.createTextNode(fmt(v))));
    }
  }
  // A date under the first point of each day only, and not closer than 60 px to the last one.
  let lastX = -Infinity, lastDay = '';
  points.forEach((p, i) => {
    const d = day(p.at);
    if (d === lastDay || s.x(i) - lastX < 60) return;
    lastDay = d; lastX = s.x(i);
    const anchor = points.length > 1 && i === points.length - 1 ? 'end' : i === 0 && points.length > 1 ? 'start' : 'middle';
    plot.append(svg('text', { x: s.x(i), y: H - 6, 'text-anchor': anchor, class: 'axis' }, document.createTextNode(d)));
  });
  if (points.length > 1) plot.append(svg('path', { d: points.map((p, i) => `${i ? 'L' : 'M'}${s.x(i).toFixed(1)},${s.y(p.value).toFixed(1)}`).join(''), class: 'line' }));
  points.forEach((p, i) => {
    const dot = svg('circle', { cx: s.x(i), cy: s.y(p.value), r: 4.5, class: 'pt' }, svg('title', {}, document.createTextNode(`${when(p.at)}: ${p.label}`)));
    plot.append(p.href ? svg('a', { href: p.href }, dot) : dot);
  });
  return plot;
}

function figure(label: string, value: string, sub: Node | string, extra: Node | string = '', cls = ''): HTMLElement {
  return el('div', { class: `rt-fig ${cls}` }, el('div', { class: 'rt-fig-l' }, label), el('div', { class: 'rt-fig-v' }, value, ' ', extra), el('div', { class: 'rt-fig-s' }, sub));
}

function figures(r: Ratings): HTMLElement {
  const race = r.race, pace = r.pace, sf = r.safety;
  return el('div', { class: 'rt-figs' },
    figure('Race rating', race.races ? String(Math.round(race.rating)) : '—',
      race.races ? `${race.races} rated race${race.races === 1 ? '' : 's'}${race.provisional ? ', provisional' : ''}` : 'no rated race yet',
      race.races ? change(race.delta) : ''),
    figure('Pace', pace.rating != null ? String(Math.round(pace.rating)) : '—', pace.rating != null ? 'of 3000' : 'needs a mastery level', change(pace.delta)),
    figure('Safety', sf.grade ?? '—', sf.grade ? per10Text(sf.per10) : `${sf.km} of ${r.formula.min_km} km`, sf.grade ? change(sf.delta, true, (d) => `${d > 0 ? '+' : d < 0 ? '−' : '±'}${Math.abs(d).toFixed(2)}`) : '', sf.grade ? `grade-${sf.grade}` : ''));
}

/** Home page card: the three numbers and their change since the last race or session (fills in when the data arrives). */
export function homeRatings(): HTMLElement {
  const box = el('section', { class: 'hm-card rt-home' });
  box.hidden = true;
  getRatings().then((r) => {
    box.append(el('div', { class: 'hm-card-head' }, el('h2', { class: 'label' }, 'Ratings'), el('a', { class: 'hm-more', href: '#/ratings' }, 'Ratings →')), figures(r),
      el('p', { class: 'muted rt-note' }, 'Change since the last race (race rating) or session (pace, safety: incidents per 10 km, lower is better).'));
    box.hidden = false;
  }).catch(() => {});
  return box;
}

function lineBox(get: (r: Ratings) => Here): HTMLElement {
  const box = el('div', { class: 'rt-line' });
  box.hidden = true;
  getRatings().then((r) => {
    const text = hereText(get(r));
    if (!text) return;
    box.append(el('a', { href: '#/ratings' }, 'Ratings'), ' ', el('span', { class: 'muted' }, text));
    box.hidden = false;
  }).catch(() => {});
  return box;
}

/** Track page: pace here and the rated races here. */
export const trackRatings = (w: { game: string; track: string; layout: string }): HTMLElement => lineBox((r) => atTrack(r, w));
/** EVO car detail: pace in this car and its rated races. */
export const carRatings = (name: string): HTMLElement => lineBox((r) => inCar(r, name));

function raceTable(list: RatedRace[]): HTMLElement {
  const t = el('table', { class: 'laps rt-table' }, el('tr', {}, ...['When', 'Track', 'Car', 'Class', 'Result', 'Laps', 'AI', 'Change', 'Rating'].map((h) => el('th', {}, h))));
  for (const x of list) {
    const track = x.session_key != null ? el('a', { href: `#/sessions/${x.session_key}` }, trackName(x)) : trackName(x);
    t.append(el('tr', { class: x.skipped ? 'rt-skipped' : '' },
      el('td', { class: 'muted' }, when(x.at)),
      el('td', {}, track, el('span', { class: 'muted' }, ` ${x.game.toUpperCase()}`)),
      el('td', {}, pretty(x.car)),
      el('td', {}, x.class),
      el('td', {}, resultText(x)),
      el('td', { class: 'num' }, String(x.laps)),
      el('td', { class: 'num muted', title: x.ai_from === 'save' ? 'From EVO\'s race save' : 'Assumed' }, `${x.ai_strength}% · ${Math.round(x.ai_rating)}`),
      el('td', { class: 'num' }, x.skipped ? el('span', { class: 'muted' }, `not rated: ${x.skipped}`) : change(x.delta)),
      el('td', { class: 'num' }, x.skipped ? '' : String(Math.round(x.after)))));
  }
  return t;
}

function paceTable(list: ComboPace[]): HTMLElement {
  const t = el('table', { class: 'laps rt-table' }, el('tr', {}, ...['Track', 'Car', 'Pace', 'Latest best', 'Measured against', 'Sessions', 'km'].map((h) => el('th', {}, h))));
  for (const c of list) {
    t.append(el('tr', {},
      el('td', {}, el('a', { href: trackHash(c) }, trackName(c)), el('span', { class: 'muted' }, ` ${c.game.toUpperCase()}`)),
      el('td', {}, pretty(c.car)),
      el('td', { class: 'num' }, el('b', {}, String(Math.round(c.rating)))),
      el('td', { class: 'num' }, fmtLap(c.last_best_ms)),
      el('td', { class: 'num' }, el('span', { class: 'muted' }, `${c.ref_label} `), fmtLap(c.ref_ms)),
      el('td', { class: 'num' }, String(c.sessions)),
      el('td', { class: 'num' }, c.km.toFixed(1))));
  }
  return t;
}

function howBox(f: Formula): HTMLElement {
  return el('details', { class: 'rt-how' }, el('summary', {}, 'How is this computed?'),
    ...formulaLines(f).map((s) => el('div', {}, el('h3', {}, s.title), ...s.lines.map((l) => el('p', {}, l)))));
}

export async function showRatings(app: HTMLElement): Promise<void> {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading…'));
  let r: Ratings;
  try {
    r = await getRatings();
  } catch (e) {
    if (location.hash.startsWith('#/ratings')) app.replaceChildren(el('p', { class: 'error' }, `Could not load ratings: ${e}`));
    return;
  }
  if (!location.hash.startsWith('#/ratings')) return;
  const sess = (k: number | null) => (k != null ? `#/sessions/${k}` : undefined);
  const raceSec = el('section', { class: 'combo' }, el('h2', {}, 'Race rating'));
  if (r.race.history.length) {
    raceSec.append(chart(r.race.history.map((p) => ({ at: p.at, value: p.value, label: `${Math.round(p.value)} (${fmtChange(p.delta)})`, href: sess(p.session_key) })), 'race'));
    if (r.race.classes.length > 1) {
      raceSec.append(el('div', { class: 'rt-classes' }, ...r.race.classes.map((c) => el('div', {},
        el('h3', {}, `${c.class} `, el('span', { class: 'muted' }, `${Math.round(c.rating)} · ${c.races} race${c.races === 1 ? '' : 's'}`)),
        chart(c.history.map((p) => ({ at: p.at, value: p.value, label: `${c.class} ${Math.round(p.value)} (${fmtChange(p.delta)})`, href: sess(p.session_key) })), 'race small')))));
    } else if (r.race.classes.length === 1) {
      raceSec.append(el('p', { class: 'muted hint' }, `All rated races so far are ${r.race.classes[0].class}, so the ${r.race.classes[0].class} rating is the overall one.`));
    }
  } else raceSec.append(el('p', { class: 'muted' }, `No rated race yet: a race against the AI of at least ${r.formula.min_race_laps} laps.`));
  if (r.race.list.length) raceSec.append(el('h3', {}, 'Races'), raceTable(r.race.list));

  const paceSec = el('section', { class: 'combo' }, el('h2', {}, 'Pace rating'));
  if (r.pace.history.length) {
    paceSec.append(chart(r.pace.history.map((p) => ({ at: p.at, value: p.value, label: `${Math.round(p.value)} (${fmtChange(p.delta)})`, href: sess(p.session_key) })), 'pace', { floor: 0 }), paceTable(r.pace.combos));
  } else paceSec.append(el('p', { class: 'muted' }, 'No pace rating yet: a car/track needs a mastery level (Kunos times, the AI lap or your target, or enough valid laps for your simulated lap).'));

  const sf = r.safety;
  const c = sf.counts;
  const safeSec = el('section', { class: 'combo' }, el('h2', {}, 'Safety'),
    el('p', {}, `Last ${sf.km} km: ${c.offs} track limits, ${c.locks} lock-ups, ${c.spins} spins or big moments, ${c.contacts} contacts, ${c.penalties} penalties → ${per10Text(sf.per10)}${sf.grade ? `, grade ${sf.grade}` : ''}.`));
  const sh = sf.history.filter((h) => h.grade != null);
  if (sh.length) safeSec.append(chart(sh.map((h) => ({ at: h.at, value: h.per10, label: `${h.grade} · ${per10Text(h.per10)}`, href: sess(h.session_key) })), 'safety', { bands: r.formula.grades, floor: 0, fmt: (v) => v.toFixed(1) }),
    el('p', { class: 'muted hint' }, 'Incident points per 10 km after each session; lower is better.'));

  app.replaceChildren(
    pageHead({ title: 'Ratings', sub: 'Race rating against the AI, pace against the mastery references, and safety per 10 km.' }),
    el('section', { class: 'combo' }, figures(r), howBox(r.formula)),
    raceSec, paceSec, safeSec);
}
