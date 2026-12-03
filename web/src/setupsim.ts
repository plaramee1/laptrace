// Setup ideas from the simulated car (#248): what ml/laptrace_ml/setupsweep.py
// found by changing the setup parts the sim3 car models (brake bias, balance,
// downforce, tyre grip) and lapping with the trained RL driver. Shows the
// changes worth more than 0.1 s with their confidence and the caveats; never
// writes a setup (that stays with the setup assistant's "Save as a new setup").
// Data: crates/server/src/setupsim.rs.

import './setupsim.css';
import { fmtLap, pretty } from './api';
import { pageHead } from './pagehead';

export type Level = 'high' | 'medium' | 'low' | 'noise';

export interface Variant {
  knob: string;
  step: number;
  label: string;
  delta_s: number | null;
  agree: number;
  n_paired: number;
  finished: number;
  finished_base: number;
  n: number;
  follower_delta_s: number | null;
  simlap_delta_s: number | null;
  confidence: Level;
  why: string[];
}

export interface Suggestion {
  knob: string;
  step: number;
  label: string;
  setting: string;
  change: string;
  delta_s: number;
  confidence: Level;
  why: string[];
}

export interface Knob { key: string; label: string; setting: string; what: string; sensitivity_only: boolean }

export interface Sweep {
  game: string;
  track: string;
  layout: string;
  car: string;
  generated: number;
  base: { lap_s: number | null; finished: number; n: number; simlap_s: number | null; follower_pace: number | null; follower_lap_s: number | null };
  noise_floor_s: number;
  bar_s: number;
  min_gain_s: number;
  knobs: Knob[];
  not_modelled: Array<{ key: string; label: string; why: string }>;
  variants: Variant[];
  suggestions: Suggestion[];
  grip_s_per_pct: number | null;
  caveats: string[];
  minutes?: number;
  device?: string;
}

export interface Summary { game: string; track: string; layout: string; car: string; generated: number; base_lap_s: number | null; suggestions: number }

/** "−0.18 s", "+0.31 s", "±0.00 s"; "—" for none. */
export function secs(x: number | null | undefined): string {
  if (x == null) return '—';
  const sign = x > 0.0005 ? '+' : x < -0.0005 ? '−' : '±';
  return `${sign}${Math.abs(x).toFixed(2)} s`;
}

export function lapS(s: number | null | undefined): string {
  return s == null ? 'DNF' : fmtLap(Math.round(s * 1000));
}

export const LEVEL_TEXT: Record<Level, string> = { high: 'high confidence', medium: 'medium confidence', low: 'low confidence', noise: 'within noise' };

/** "Brake bias −2 % front: −0.18 s a lap (high confidence)". */
export function suggestionLine(s: Suggestion): string {
  return `${s.setting} ${s.change.replace(/^-/, '−')}: ${secs(s.delta_s)} a lap (${LEVEL_TEXT[s.confidence]})`;
}

/** How much a percent of tyre grip is worth, or '' when the sweep could not tell. */
export function gripLine(sw: Sweep): string {
  const g = sw.grip_s_per_pct;
  if (g == null || !isFinite(g)) return '';
  return `Each 1 % of tyre grip is worth about ${Math.abs(g).toFixed(2)} s a lap here: that is what getting the pressures into their window is worth. The model has no pressures, so it cannot say which way to go.`;
}

export function baseLine(sw: Sweep): string {
  const b = sw.base;
  const parts = [`RL driver in the simulated car: ${lapS(b.lap_s)} (${b.finished} of ${b.n} cars finished)`];
  if (b.simlap_s != null) parts.push(`optimal lap ${lapS(b.simlap_s)}`);
  if (b.follower_pace != null) parts.push(`line follower at ${Math.round(b.follower_pace * 100)} % pace ${lapS(b.follower_lap_s)}`);
  return `${parts.join(' · ')}. A change counts from ${sw.bar_s.toFixed(2)} s (noise ${sw.noise_floor_s.toFixed(3)} s).`;
}

/** Changes one driver says gain at least the bar but another disputes (confidence low): the best per setting. */
export function leads(sw: Sweep): Variant[] {
  const only = new Set(sw.knobs.filter((k) => k.sensitivity_only).map((k) => k.key));
  const best = new Map<string, { v: Variant; d: number }>();
  for (const v of sw.variants) {
    if (only.has(v.knob) || v.confidence !== 'low') continue;
    const d = Math.min(...[v.delta_s, v.follower_delta_s, v.simlap_delta_s].filter((x): x is number => x != null));
    if (!(d <= -sw.bar_s)) continue;
    const cur = best.get(v.knob);
    if (!cur || d < cur.d) best.set(v.knob, { v, d });
  }
  return [...best.values()].sort((a, b) => a.d - b.d).map((x) => x.v);
}

/** "Rear wing +1 step: RL driver +0.11 s, line follower −0.16 s, optimal lap −0.15 s". */
export function leadLine(sw: Sweep, v: Variant): string {
  const setting = sw.knobs.find((k) => k.key === v.knob)?.setting ?? v.knob;
  const parts = [`RL driver ${secs(v.delta_s)}`];
  if (v.follower_delta_s != null) parts.push(`line follower ${secs(v.follower_delta_s)}`);
  if (v.simlap_delta_s != null) parts.push(`optimal lap ${secs(v.simlap_delta_s)}`);
  return `${setting} ${v.label.replace(/^-/, '−')}: ${parts.join(', ')}`;
}

export const simHash = '#/setupsim';

const when = (ms: number) => new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const chip = (l: Level) => el('span', { class: `ss-chip ss-${l}` }, LEVEL_TEXT[l]);
const dcls = (x: number | null, l: Level = 'high') => (x == null || l === 'noise' ? 'ss-d ss-faint' : x < 0 ? 'ss-d ss-gain' : 'ss-d ss-loss');

/** One knob's steps, low to high, and which driver columns have figures. */
export function knobRows(sw: Sweep, key: string): { rows: Variant[]; fol: boolean; aero: boolean } {
  const rows = sw.variants.filter((v) => v.knob === key).sort((a, b) => a.step - b.step);
  return { rows, fol: rows.some((v) => v.follower_delta_s != null), aero: rows.some((v) => v.simlap_delta_s != null) };
}

function variantTable(sw: Sweep, k: Knob): HTMLElement {
  const { rows, fol, aero } = knobRows(sw, k.key);
  const head = ['Change', 'RL driver', 'Cars agreeing', 'Finished', ...(fol ? ['Line follower'] : []), ...(aero ? ['Optimal lap'] : []), ''];
  const t = el('table', { class: 'ss-table' }, el('tr', {}, ...head.map((h) => el('th', {}, h))));
  for (const v of rows) {
    t.append(el('tr', { class: v.confidence === 'noise' ? 'ss-row-noise' : '' },
      el('td', {}, v.label.replace(/^-/, '−')),
      el('td', { class: dcls(v.delta_s, v.confidence) }, secs(v.delta_s)),
      el('td', { class: 'num' }, v.n_paired ? `${Math.round(v.agree * v.n_paired)} / ${v.n_paired}` : '—'),
      el('td', { class: 'num' }, `${v.finished} / ${v.n}`),
      ...(fol ? [el('td', { class: dcls(v.follower_delta_s) }, secs(v.follower_delta_s))] : []),
      ...(aero ? [el('td', { class: dcls(v.simlap_delta_s) }, secs(v.simlap_delta_s))] : []),
      el('td', { title: v.why.join('; ') }, chip(v.confidence))));
  }
  return el('div', { class: 'ss-knob' },
    el('h4', {}, k.label, el('span', { class: 'muted' }, ` — ${k.setting}`), k.sensitivity_only ? el('span', { class: 'muted' }, ' · what is at stake, not a suggestion') : ''),
    el('p', { class: 'muted hint' }, k.what),
    el('div', { class: 'ss-scroll' }, t));
}

export function sweepCard(sw: Sweep): HTMLElement {
  const where = `${pretty(sw.track)}${sw.layout ? ' · ' + pretty(sw.layout) : ''}`;
  const card = el('section', { class: 'ss-card' },
    el('h2', {}, where, el('span', { class: 'muted' }, ` — ${pretty(sw.car)} · ${sw.game.toUpperCase()}`)),
    el('p', { class: 'muted' }, `Swept ${when(sw.generated)}${sw.minutes != null ? ` in ${sw.minutes} min` : ''}. ${baseLine(sw)}`));
  const sugg = el('div', { class: 'ss-sugg' }, el('h3', {}, 'Worth trying'));
  if (sw.suggestions.length === 0) {
    sugg.append(el('p', {}, `Nothing worth more than ${sw.bar_s.toFixed(2)} s that the drivers agree on.`));
  } else {
    sugg.append(el('ul', {}, ...sw.suggestions.map((s) =>
      el('li', { class: `ss-s ss-s-${s.confidence}` }, el('b', {}, suggestionLine(s)), el('div', { class: 'muted hint' }, s.why.join('; '))))));
  }
  const disputed = leads(sw);
  if (disputed.length)
    sugg.append(el('h4', {}, 'Disputed: one driver gains, another does not'),
      el('ul', {}, ...disputed.map((v) => el('li', { class: 'ss-s ss-s-low' }, leadLine(sw, v), el('div', { class: 'muted hint' }, v.why.join('; '))))));
  const g = gripLine(sw);
  if (g) sugg.append(el('p', { class: 'ss-grip' }, g));
  card.append(sugg);
  const details = el('details', { class: 'ss-details' }, el('summary', {}, 'Every change tried'));
  for (const k of sw.knobs) details.append(variantTable(sw, k));
  if (sw.not_modelled.length)
    details.append(el('h4', {}, 'Not in the model'), el('ul', { class: 'muted' }, ...sw.not_modelled.map((n) => el('li', {}, el('b', {}, n.label), `: ${n.why}`))));
  card.append(details,
    el('div', { class: 'ss-caveats' }, el('h4', {}, 'Before you trust it'), el('ul', {}, ...sw.caveats.map((c) => el('li', {}, c)))));
  return card;
}

async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return (await r.json()) as T;
}

export async function showSetupSim(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading…'));
  const head = pageHead({
    title: 'Setup ideas from the simulated car',
    crumbs: [{ label: 'Setups', href: '#/setups' }, { label: 'Simulated car' }],
    sub: 'The RL driver laps the simulated car with one setup change at a time. Changes worth more than 0.1 s that the drivers agree on are listed first. Nothing here writes a setup: try a change in the game, or with the setup assistant\'s "Save as a new setup".',
  });
  let list: { dir: string; sweeps: Summary[] };
  try {
    list = await getJson(`/api/setupsim`);
  } catch (e) {
    app.replaceChildren(head, el('p', { class: 'error' }, `Could not load the sweeps: ${e}`));
    return;
  }
  if (list.sweeps.length === 0) {
    app.replaceChildren(head, el('p', { class: 'muted' }, `No sweeps yet. Run ml/laptrace_ml/setupsweep.py; it writes to ${list.dir}.`));
    return;
  }
  const cards = await Promise.all(list.sweeps.map(async (s) => {
    const q = new URLSearchParams({ game: s.game, track: s.track, layout: s.layout, car: s.car });
    try {
      return sweepCard(await getJson<Sweep>(`/api/setupsim/one?${q}`));
    } catch (e) {
      return el('p', { class: 'error' }, `${pretty(s.track)} — ${pretty(s.car)}: ${e}`);
    }
  }));
  app.replaceChildren(head, el('div', { class: 'ss-list' }, ...cards));
}
