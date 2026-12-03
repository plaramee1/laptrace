// Mastery: a level per car/track (PB against the simulated lap), consistency,
// and milestones, all from /api/mastery. The #/mastery page, two cards for the
// home page, a section for the track page and a line for EVO's car detail.

import './mastery.css';
import { fmtLap, pretty } from './api';
import { pageHead } from './pagehead';
import { trackHash, trackName } from './trackpage';

export type Level = 'rookie' | 'club' | 'pro' | 'alien';
export const LEVEL_NAME: Record<Level, string> = { rookie: 'Rookie', club: 'Club', pro: 'Pro', alien: 'Alien' };

export interface Combo {
  game: string;
  track: string;
  layout: string;
  car: string;
  pb_ms: number;
  pb_lap_id: number;
  valid_laps: number;
  sim_ms: number | null;
  pct: number | null;
  level: Level | null;
  next: { level: Level; target_ms: number; gap_ms: number } | null;
  consistency: { within: number; of: number };
  last_driven: number;
}

export interface Milestone {
  kind: 'track' | 'pb' | 'sub' | 'km' | 'win' | 'podium' | 'clean';
  at: number;
  title: string;
  detail: string;
  game: string;
  track: string;
  layout: string;
  car: string;
  session_key: number | null;
}

export interface Mastery {
  combos: Combo[];
  milestones: Milestone[];
  min_laps: number;
  notify: boolean;
}

export async function getMastery(): Promise<Mastery> {
  const r = await fetch('/api/mastery');
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

// ------------------------------------------------------------------ pure (tested)

/** "0.31 s", rounded up so a gap is never shown as nothing. */
export function fmtGap(ms: number): string {
  return `${(Math.ceil(ms / 10) / 100).toFixed(2)} s`;
}

/** "104.01%": rounded up (down for Alien), so it never reads as the next level. */
export function fmtPct(c: Pick<Combo, 'pct' | 'level'>): string {
  if (c.pct == null) return '—';
  const v = c.level === 'alien' ? Math.floor(c.pct * 100 + 1e-6) : Math.ceil(c.pct * 100 - 1e-6);
  return `${(v / 100).toFixed(2)}%`;
}

/** "0.31 s to Pro", "Top level", or how many valid laps are missing. */
export function nextText(c: Combo, minLaps: number): string {
  if (c.valid_laps < minLaps) {
    const n = minLaps - c.valid_laps;
    return `${n} more valid lap${n === 1 ? '' : 's'} for a level`;
  }
  if (!c.level) return 'No simulated lap';
  return c.next ? `${fmtGap(c.next.gap_ms)} to ${LEVEL_NAME[c.next.level]}` : 'Top level';
}

/** "7 of 9 laps within 1%". */
export function consistencyText(c: Combo): string {
  return c.valid_laps < 2 ? '—' : `${c.consistency.within} of ${c.consistency.of} laps within 1%`;
}

/** The combos nearest their next level, by the share of the lap still to find. */
export function closest(combos: Combo[], k = 4): Combo[] {
  const share = (c: Combo) => c.next!.gap_ms / c.sim_ms!;
  return combos.filter((c) => c.next && c.sim_ms).sort((a, b) => share(a) - share(b)).slice(0, k);
}

/** How far through its level a combo is, 0..1 (Rookie from 115 %; 1 at the top level). */
export function progress(c: Combo): number {
  if (!c.next || c.pct == null || !c.level) return c.level === 'alien' ? 1 : 0;
  const [from, to] = { rookie: [115, 107], club: [107, 104], pro: [104, 102], alien: [102, 102] }[c.level];
  return Math.min(1, Math.max(0, (from - c.pct) / (from - to)));
}

export function at(combos: Combo[], w: { game: string; track: string; layout: string }): Combo[] {
  return combos.filter((c) => c.game === w.game && c.track === w.track && c.layout === w.layout);
}

/** An EVO car's combos: laptrace's car name is EVO's, sometimes longer or shorter. */
export function evoCar(combos: Combo[], name: string): Combo[] {
  const n = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, ' ').trim();
  const a = n(name);
  return a ? combos.filter((c) => c.game === 'evo').filter((c) => { const b = n(c.car); return a === b || a.startsWith(`${b} `) || b.startsWith(`${a} `); }) : [];
}

/** Where a milestone links to. */
export function milestoneHref(m: Milestone): string {
  if (m.kind === 'win' || m.kind === 'podium' || m.kind === 'clean') return '#/races';
  if (m.session_key != null) return `#/sessions/${m.session_key}`;
  return m.track ? trackHash(m) : '#/mastery';
}

/** "Kyalami · GP, Ferrari 296 GT3", without what the title already says. */
export function milestoneWhere(m: Milestone): string {
  const car = pretty(m.car);
  return [m.track && m.kind !== 'track' ? trackName(m) : '', m.kind !== 'km' && m.kind !== 'track' && !m.title.includes(car) ? car : ''].filter(Boolean).join(', ');
}

const ICON: Record<Milestone['kind'], string> = { track: '📍', pb: '⏱', sub: '⏱', km: '🛣', win: '🏆', podium: '🥉', clean: '✨' };

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

export function levelChip(l: Level | null): HTMLElement {
  return el('span', { class: `chip ms-level ${l ?? 'none'}` }, l ? LEVEL_NAME[l] : 'No level yet');
}

const bar = (c: Combo) => el('div', { class: 'ms-bar', title: c.pct != null ? `PB at ${fmtPct(c)} of the simulated lap` : '' }, el('span', { class: c.level ?? '', style: `width:${Math.round(progress(c) * 100)}%` }));
const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' });

function milestoneList(list: Milestone[]): HTMLElement {
  return el('ul', { class: 'ms-list' }, ...list.map((m) => {
    const where = milestoneWhere(m);
    return el('li', {},
      el('span', { class: 'ms-icon', 'aria-hidden': 'true' }, ICON[m.kind]),
      el('div', {},
        el('a', { href: milestoneHref(m) }, m.title),
        el('div', { class: 'muted ms-sub' }, [where, m.detail].filter(Boolean).join(' · '))),
      el('span', { class: 'muted ms-day' }, day(m.at)));
  }));
}

/** The two home page cards, filled in when the data arrives (the home page does not wait for them). */
export function homeMastery(): HTMLElement {
  const box = el('div', { class: 'ms-home' });
  const card = (title: string, ...kids: (Node | string)[]) =>
    el('section', { class: 'hm-card' }, el('div', { class: 'hm-card-head' }, el('h2', { class: 'label' }, title), el('a', { class: 'hm-more', href: '#/mastery' }, 'Mastery →')), ...kids);
  getMastery().then((m) => {
    const near = closest(m.combos);
    box.append(
      card('Closest to the next level', near.length
        ? el('ul', { class: 'ms-near' }, ...near.map((c) => el('li', {},
          el('div', { class: 'ms-near-head' }, el('a', { href: `#/compare/sim/${c.pb_lap_id}`, title: 'PB against the simulated lap' }, `${pretty(c.track)} ${pretty(c.car)}`), el('b', { class: 'num' }, nextText(c, m.min_laps))),
          el('div', { class: 'ms-near-line' }, levelChip(c.level), bar(c), el('span', { class: 'muted num' }, fmtPct(c))))))
        : el('p', { class: 'muted' }, `A car/track gets a level after ${m.min_laps} valid laps.`)),
      card('Latest milestones', m.milestones.length ? milestoneList(m.milestones.slice(0, 6)) : el('p', { class: 'muted' }, 'None yet.')));
  }).catch(() => {});
  return box;
}

/** Track page: the level of each car driven there. */
export function trackMastery(where: { game: string; track: string; layout: string }): HTMLElement {
  const sec = el('section', { class: 'combo ms-track' });
  sec.hidden = true;
  getMastery().then((m) => {
    const rows = at(m.combos, where).sort((a, b) => a.pb_ms - b.pb_ms);
    if (!rows.length) return;
    sec.append(el('h2', {}, 'Level per car'), comboTable(rows, m.min_laps, false));
    sec.hidden = false;
  }).catch(() => {});
  return sec;
}

/** EVO car detail: this car's level at each track (empty when it has none). */
export function evoMastery(name: string): HTMLElement {
  const box = el('div', { class: 'ms-evo' });
  getMastery().then((m) => {
    for (const c of evoCar(m.combos, name)) box.append(el('div', {}, levelChip(c.level), ' ', el('a', { href: trackHash(c) }, trackName(c)), el('span', { class: 'muted' }, ` ${nextText(c, m.min_laps)}`)));
  }).catch(() => {});
  return box;
}

function comboTable(rows: Combo[], minLaps: number, tracks: boolean): HTMLElement {
  const t = el('table', { class: 'laps ms-table' }, el('tr', {}, ...[...(tracks ? ['Track'] : []), 'Car', 'Level', '', 'To next level', 'PB', 'Sim lap', 'PB / sim', 'Consistency'].map((h) => el('th', {}, h))));
  for (const c of rows) {
    t.append(el('tr', {},
      ...(tracks ? [el('td', {}, el('a', { href: trackHash(c) }, trackName(c)), el('span', { class: 'muted' }, ` ${c.game.toUpperCase()}`))] : []),
      el('td', {}, pretty(c.car)),
      el('td', {}, levelChip(c.level)),
      el('td', {}, c.level ? bar(c) : ''),
      el('td', { class: 'num' }, nextText(c, minLaps)),
      el('td', { class: 'num' }, fmtLap(c.pb_ms)),
      el('td', { class: 'num' }, c.sim_ms != null ? el('a', { href: `#/compare/sim/${c.pb_lap_id}`, title: 'PB against the simulated lap' }, fmtLap(c.sim_ms)) : '—'),
      el('td', { class: 'num' }, fmtPct(c)),
      el('td', { class: 'num muted' }, consistencyText(c))));
  }
  return t;
}

export async function showMastery(app: HTMLElement): Promise<void> {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading…'));
  let m: Mastery;
  try {
    m = await getMastery();
  } catch (e) {
    if (location.hash.startsWith('#/mastery')) app.replaceChildren(el('p', { class: 'error' }, `Could not load mastery: ${e}`));
    return;
  }
  if (!location.hash.startsWith('#/mastery')) return;
  const head = pageHead({ title: 'Mastery', sub: 'Your PB in each car against its simulated lap, and what you reached so far.' });
  const push = el('input', { type: 'checkbox' }) as HTMLInputElement;
  push.checked = m.notify;
  push.onchange = async () => {
    push.disabled = true;
    const r = await fetch('/api/mastery/notify', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ enabled: push.checked }) }).catch(() => null);
    if (!r?.ok) push.checked = !push.checked;
    push.disabled = false;
  };
  app.replaceChildren(head,
    el('section', { class: 'combo' }, el('h2', {}, 'Levels'),
      m.combos.length ? comboTable(m.combos, m.min_laps, true) : el('p', { class: 'muted' }, 'No valid laps yet.'),
      el('p', { class: 'muted hint' }, `PB / sim: above 107% Rookie, up to 107% Club, up to 104% Pro, under 102% Alien. The simulated lap is learned from your own laps, so as you get faster it does too, and a level can drop. Levels start after ${m.min_laps} valid laps. Consistency: your latest 20 valid laps within 1% of the PB. Excluded sessions are left out.`)),
    el('section', { class: 'combo' }, el('h2', {}, 'Milestones'),
      m.milestones.length ? milestoneList(m.milestones) : el('p', { class: 'muted' }, 'None yet.'),
      el('label', { class: 'ms-push' }, push, ' Add milestones to the iPhone session summary'),
      el('p', { class: 'muted hint' }, 'Only when session summaries are on in ', el('a', { href: '#/settings' }, 'Settings'), '.')));
}
