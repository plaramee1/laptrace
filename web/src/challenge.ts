// Weekly challenge (#166). Each Monday the server picks one car/track (near its
// next level, not driven lately, starred weighs more) with a target time
// (challenge.rs). Shown as a tile in the EVO and AC launcher rows and as a card
// on home, with the time left, the week's best against the target, one reroll
// a week and the past weeks met or missed. "Fill in the launcher" opens the
// launcher with the pick filled; it never launches.

import './challenge.css';
import { fmtDelta, fmtLap, pretty } from './api';
import type { LaunchStatus } from './evomods';
import { evoCar, type Combo as MasteryCombo } from './mastery';
import type { Combo } from './stars';
import { weekLabel } from './weekly';
import { trainingHash } from './training'; // #307

export interface ChallengeWeek {
  week_start: number;
  week_end: number;
  game: string;
  track: string;
  layout: string;
  car: string;
  target_ms: number;
  pb_ms: number;
  goal: string;
  reason: string;
  rerolls: number;
  can_reroll: boolean;
  best_ms: number | null;
  best_lap_id: number | null;
  laps: number;
  met_at: number | null;
  met_lap_id: number | null;
}

export interface Challenge { current: ChallengeWeek | null; history: ChallengeWeek[]; min_laps: number }

// ------------------------------------------------------------------ maths (tested)

/** "4 days left", "1 day left", "5 h left", "20 min left", "ended". */
export function timeLeft(end: number, now = Date.now()): string {
  const ms = end - now;
  if (ms <= 0) return 'ended';
  const h = Math.floor(ms / 3_600_000);
  if (h >= 48) return `${Math.floor(h / 24)} days left`;
  if (h >= 24) return '1 day left';
  if (h >= 1) return `${h} h left`;
  return `${Math.max(1, Math.floor(ms / 60_000))} min left`;
}

/** How far the week's best has come from the PB it started at to the target, 0..1. */
export function share(w: Pick<ChallengeWeek, 'pb_ms' | 'target_ms' | 'best_ms' | 'met_at'>): number {
  if (w.met_at != null) return 1;
  if (w.best_ms == null || w.pb_ms <= w.target_ms) return 0;
  return Math.min(1, Math.max(0, (w.pb_ms - w.best_ms) / (w.pb_ms - w.target_ms)));
}

/** "Kyalami GP", "Lime Rock Park No Chicane". */
export function placeName(w: Pick<ChallengeWeek, 'track' | 'layout'>): string {
  return `${pretty(w.track)}${w.layout ? ` ${pretty(w.layout)}` : ''}`;
}

/** "3 of 5 met". */
export function tally(h: ChallengeWeek[]): string {
  return `${h.filter((w) => w.met_at != null).length} of ${h.length} met`;
}

/**
 * The launcher pick for the challenge. EVO: the car needs a GUID and the
 * track must be writable for practice (as Suggested). AC: car id and track key
 * as laps store them. Null when this game's launcher cannot fill it.
 */
export function launcherCombo(w: ChallengeWeek | null, game: 'evo' | 'ac', s?: LaunchStatus): Combo | null {
  if (!w || w.game !== game) return null;
  if (game === 'ac') return { game: 'ac', mode: 'practice', car: w.car, track: `${w.track}|${w.layout}` };
  const practice = s?.modes.find((m) => m.mode === 'practice');
  if (!s || !practice?.found) return null;
  const mc = { game: 'evo', car: w.car } as MasteryCombo;
  const car = s.cars.find((c) => c.guid && evoCar([mc], c.name).length);
  const t = practice.tracks.find((x) => x.writable && x.name.toLowerCase() === w.track.toLowerCase()
    && (x.layout.toLowerCase() === w.layout.toLowerCase() || !w.layout));
  if (!car || !t) return null;
  return { mode: 'practice', car_id: car.id, car: car.guid!, track: t.key };
}

/** The tile's second line: "Target 1:44.100 · 3 days left", or met. */
export function tileWhy(w: ChallengeWeek, now = Date.now()): string {
  return w.met_at != null ? `Met · target ${fmtLap(w.target_ms)}` : `Target ${fmtLap(w.target_ms)} · ${timeLeft(w.week_end, now)}`;
}

// ------------------------------------------------------------------ store

let cache: Challenge | null = null;
let loading: Promise<Challenge | null> | null = null;
const listeners = new Set<() => void>();
const tz = () => -new Date().getTimezoneOffset();

export function challenge(): Challenge | null {
  return cache;
}

function set(c: Challenge) {
  cache = c;
  for (const f of [...listeners]) f();
}

export function loadChallenge(force = false): Promise<Challenge | null> {
  if (!loading || force) {
    loading = fetch(`/api/challenge?tz=${tz()}`).then((r) => (r.ok ? (r.json() as Promise<Challenge>) : null)).catch(() => null).then((c) => {
      if (c) set(c);
      return cache;
    });
  }
  return loading;
}

/** Call `f` on every change while `node` is on the page (it is dropped once `node` has left). */
export function watchChallenge(node: Node, f: () => void, fresh = false): void {
  let seen = false;
  const g = () => {
    if (node.isConnected) seen = true;
    else if (seen) { listeners.delete(g); return; }
    f();
  };
  listeners.add(g);
  if (cache) g();
  void loadChallenge(fresh);
}

export async function rerollChallenge(): Promise<void> {
  const r = await fetch(`/api/challenge/reroll?tz=${tz()}`, { method: 'POST' });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
  set(await r.json());
}

const FILL = 'laptrace-challenge-fill';

/** Ask the launcher of `game` to fill the challenge when it opens. */
export function askFill(game: string): void {
  try { sessionStorage.setItem(FILL, game); } catch { /* private mode */ }
}

/** True once, when the launcher of `game` was asked to fill the challenge. */
export function takeFill(game: string): boolean {
  try {
    if (sessionStorage.getItem(FILL) !== game) return false;
    sessionStorage.removeItem(FILL);
    return true;
  } catch { return false; }
}

// ------------------------------------------------------------------ home card

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const launchHash = (game: string) => (game === 'ac' ? '#/ac/launch' : '#/evo/launch');

function fig(label: string, value: string | Node, sub: string | Node = '', cls = ''): HTMLElement {
  return el('div', { class: `ch-fig ${cls}` }, el('div', { class: 'ch-fig-l' }, label), el('div', { class: 'ch-fig-v' }, value), sub ? el('div', { class: 'ch-fig-s' }, sub) : '');
}

function historyList(h: ChallengeWeek[]): HTMLElement {
  const t = el('table', { class: 'ch-hist' });
  for (const w of h) {
    const met = w.met_at != null;
    t.append(el('tr', {},
      el('td', { class: 'muted' }, weekLabel(w.week_start, w.week_end)),
      el('td', {}, placeName(w), el('div', { class: 'muted ch-sub' }, `${pretty(w.car)} · ${w.game.toUpperCase()}`)),
      el('td', { class: 'num' }, fmtLap(w.target_ms), el('div', { class: 'muted ch-sub' }, 'target')),
      el('td', { class: 'num' }, w.best_ms != null ? fmtLap(w.best_ms) : '—', el('div', { class: 'muted ch-sub' }, `${w.laps} lap${w.laps === 1 ? '' : 's'}`)),
      el('td', {}, el('span', { class: `chip ${met ? 'gain' : 'loss'}` }, met ? 'Met' : 'Missed'))));
  }
  return t;
}

function card(c: Challenge): HTMLElement {
  const w = c.current;
  const head = (...right: (Node | string)[]) => el('div', { class: 'hm-card-head' }, el('h2', { class: 'label' }, 'Weekly challenge'), ...right);
  const past = c.history.length
    ? el('details', { class: 'ch-past' }, el('summary', {}, `Past weeks · ${tally(c.history)}`), historyList(c.history))
    : '';
  if (!w) {
    return el('section', { class: 'hm-card ch-card' }, head(),
      el('p', { class: 'muted' }, `A car/track can be picked once it has ${c.min_laps} valid laps.`), past);
  }
  const met = w.met_at != null;
  const left = el('span', { class: `chip ${met ? 'gain' : 'a'}` }, met ? '✓ Met' : timeLeft(w.week_end));
  const gap = w.best_ms != null ? `${fmtDelta(w.best_ms - w.target_ms)} s vs target` : 'no lap yet';
  const bar = el('div', { class: 'ch-bar', title: 'From your PB when it was picked to the target' }, el('div', { class: 'ch-bar-in' }));
  (bar.firstChild as HTMLElement).style.width = `${Math.round(share(w) * 100)}%`;

  const fill = el('a', { class: 'btn', href: launchHash(w.game) }, 'Fill in the launcher');
  fill.onclick = () => askFill(w.game);
  const actions = el('div', { class: 'ch-actions' }, fill, el('a', { class: 'btn ghost', href: trainingHash(w) }, 'Training plan')); // #307
  if (w.can_reroll) {
    const r = el('button', { type: 'button', class: 'btn ghost' }, 'Reroll') as HTMLButtonElement;
    r.title = 'Pick another car/track for this week (once a week)';
    r.onclick = async () => {
      if (!confirm('Swap this week\'s challenge for another? Once a week.')) return;
      r.disabled = true;
      try { await rerollChallenge(); } catch (e) { alert((e as Error).message); r.disabled = false; }
    };
    actions.append(r);
  } else if (!met && w.rerolls > 0) actions.append(el('span', { class: 'muted ch-note' }, 'Rerolled this week'));

  return el('section', { class: `hm-card ch-card${met ? ' met' : ''}` }, head(left),
    el('div', { class: 'ch-main' },
      el('div', { class: 'ch-what' },
        el('div', { class: 'ch-where' }, placeName(w)),
        el('div', { class: 'ch-car' }, pretty(w.car), el('span', { class: 'muted' }, ` · ${w.game.toUpperCase()}`)),
        w.reason ? el('div', { class: 'muted ch-why' }, w.reason) : ''),
      el('div', { class: 'ch-figs' },
        fig('Target', fmtLap(w.target_ms), w.goal, 'ch-target'),
        fig('Best this week', w.best_ms != null ? fmtLap(w.best_ms) : '—', met ? `met ${new Date(w.met_at!).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' })}` : gap, met ? 'ch-met' : ''),
        fig('Laps this week', String(w.laps), `PB was ${fmtLap(w.pb_ms)}`))),
    bar, actions, past);
}

/** Home: this week's challenge, filled in once it loads. */
export function homeChallenge(): HTMLElement {
  const box = el('div', { class: 'ch-home' });
  watchChallenge(box, () => { const c = challenge(); if (c) box.replaceChildren(card(c)); }, true);
  return box;
}
