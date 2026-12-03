// Understeer / oversteer per corner phase (#68). The server compares the car's
// yaw rate with the yaw rate the steering asks for and stores, per lap, each
// corner's entry, mid and exit as pushing, neutral or loose. Shown on the
// compare page's corner cards, the session page and the setup page.

import './handling.css';

export type Phase = 'entry' | 'mid' | 'exit';
export type Balance = 'under' | 'neutral' | 'over';

export interface PhaseBalance {
  corner: number;
  phase: Phase;
  /** Lap positions 0..1. */
  from: number;
  to: number;
  /** Actual / expected yaw rate. */
  ratio: number;
  balance: Balance;
}

export interface LapBalance {
  gain: number;
  phases: PhaseBalance[];
}

export interface Hint {
  phase: Phase;
  balance: Balance;
  corners: number[];
  share: number;
  on_laps: number;
  text: string;
}

export const PHASES: Phase[] = ['entry', 'mid', 'exit'];
const PHASE_LABEL: Record<Phase, string> = { entry: 'on entry', mid: 'mid-corner', exit: 'on exit' };
const WORD: Record<Balance, string> = { under: 'pushing', neutral: 'neutral', over: 'loose' };

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

export async function fetchBalance(ids: number[]): Promise<Record<number, LapBalance>> {
  const real = ids.filter((id) => id >= 0);
  if (!real.length) return {};
  const r = await fetch(`/api/balance?ids=${real.join(',')}`);
  if (!r.ok) throw new Error(`${r.status}`);
  return r.json();
}

/** Phases whose middle lies between `fromD` and `toD` metres into the lap. */
export function phasesIn(b: LapBalance, fromD: number, toD: number, trackLen: number): PhaseBalance[] {
  return b.phases.filter((p) => {
    const d = ((p.from + p.to) / 2) * trackLen;
    return d >= fromD && d < toD;
  });
}

/** "rotates 10 % more than the steering asks" — the ratio in plain words. */
export function ratioWords(ratio: number): string {
  const d = Math.round((ratio - 1) * 100);
  return d === 0 ? 'rotates as the steering asks' : `rotates ${Math.abs(d)} % ${d > 0 ? 'more' : 'less'} than the steering asks`;
}

/** "pushing mid-corner (rotates 28 % less than the steering asks), loose on exit (…)" or "neutral". */
export function lapPhrase(phases: PhaseBalance[]): string {
  const off = phases.filter((p) => p.balance !== 'neutral');
  if (!phases.length) return 'not measured';
  if (!off.length) return 'neutral';
  return off.map((p) => `${WORD[p.balance]} ${p.phase === 'mid' ? 'mid-corner' : p.phase === 'entry' ? 'on entry' : 'on exit'} (${ratioWords(p.ratio)})`).join(', ');
}

/** The corner card's text, or null when neither lap was measured there. */
export function cornerBalanceText(fromD: number, toD: number, trackLen: number, a: LapBalance | undefined, b: LapBalance | undefined): string | null {
  const inA = a && phasesIn(a, fromD, toD, trackLen);
  const inB = b && phasesIn(b, fromD, toD, trackLen);
  if (!inA?.length && !inB?.length) return null;
  const part = (label: string, p: PhaseBalance[] | undefined) => `${label} ${p ? lapPhrase(p) : 'not measured'}`;
  return `Balance: ${part('B', inB)} · ${part('A', inA)}`;
}

const cache = new Map<string, Promise<Record<number, LapBalance>>>();
function balanceOf(ids: number[]): Promise<Record<number, LapBalance>> {
  const key = ids.join(',');
  if (!cache.has(key)) cache.set(key, fetchBalance(ids).catch(() => ({})));
  return cache.get(key)!;
}

/** The compare page's corner card line; filled once the laps' balance has loaded (empty when unmeasured). */
export function cornerBalance(fromD: number, toD: number, trackLen: number, aId: number | string, bId: number | string): HTMLElement {
  const box = el('div', { class: 'facts handling-card', title: 'Pushing: the car turned less than the steering asked for; loose: more. Measured against how this car normally answers its steering at that speed.' });
  const a = typeof aId === 'number' ? aId : -1, b = typeof bId === 'number' ? bId : -1;
  void balanceOf([a, b]).then((m) => {
    const text = cornerBalanceText(fromD, toD, trackLen, m[a], m[b]);
    if (text) box.textContent = text;
    else box.remove();
  });
  return box;
}

/** Per corner and phase over a session's laps: how many laps pushed or were loose. */
export function sessionTable(laps: LapBalance[]): Array<{ corner: number; cells: Record<Phase, { under: number; over: number; n: number }> }> {
  const rows = new Map<number, Record<Phase, { under: number; over: number; n: number }>>();
  for (const l of laps)
    for (const p of l.phases) {
      if (!rows.has(p.corner)) rows.set(p.corner, { entry: { under: 0, over: 0, n: 0 }, mid: { under: 0, over: 0, n: 0 }, exit: { under: 0, over: 0, n: 0 } });
      const c = rows.get(p.corner)![p.phase];
      c.n++;
      if (p.balance === 'under') c.under++;
      if (p.balance === 'over') c.over++;
    }
  return [...rows.entries()].sort((x, y) => x[0] - y[0]).map(([corner, cells]) => ({ corner, cells }));
}

export function cellText(c: { under: number; over: number; n: number }): string {
  if (!c.n) return '';
  const parts = [];
  if (c.under) parts.push(`pushing ${c.under}/${c.n}`);
  if (c.over) parts.push(`loose ${c.over}/${c.n}`);
  return parts.length ? parts.join(', ') : 'neutral';
}

/** The session page's section: corner × phase, how often each pushed or went loose. */
export function balanceSection(laps: Array<{ id: number }>): HTMLElement {
  const box = el('section', { class: 'combo handling' }, el('div', { class: 'chart-title' }, 'Balance'), el('p', { class: 'muted' }, 'Loading…'));
  void balanceOf(laps.map((l) => l.id)).then((m) => {
    const measured = laps.map((l) => m[l.id]).filter((b): b is LapBalance => !!b);
    const rows = sessionTable(measured);
    box.lastChild?.remove();
    if (!rows.length) {
      box.append(el('p', { class: 'muted' }, 'No yaw-rate readings stored with these laps (laps recorded before this version have none).'));
      return;
    }
    const table = el('table', { class: 'handling-table' }, el('tr', {}, ...['Turn', 'Entry', 'Mid-corner', 'Exit'].map((h) => el('th', {}, h))));
    for (const r of rows)
      table.append(el('tr', {}, el('td', {}, String(r.corner)),
        ...PHASES.map((ph) => {
          const c = r.cells[ph];
          const lean = c.under * 2 >= c.n && c.under ? 'under' : c.over * 2 >= c.n && c.over ? 'over' : '';
          return el('td', { class: lean ? `lean-${lean}` : 'muted' }, cellText(c));
        })));
    box.append(el('p', { class: 'muted hint' }, `${measured.length} of ${laps.length} laps measured. Pushing = the car turned less than the steering asked; loose = more.`), table);
  });
  return box;
}

/** One hint's line: "Pushing mid-corner — turns 2, 5, on 6 of 10 laps. Try …". */
export function hintLine(h: Hint, laps: number): string {
  const turns = h.corners.slice(0, 4);
  return `${WORD[h.balance][0].toUpperCase()}${WORD[h.balance].slice(1)} ${PHASE_LABEL[h.phase]} — turn${turns.length === 1 ? '' : 's'} ${turns.join(', ')}${h.corners.length > 4 ? '…' : ''}, on ${h.on_laps} of ${laps} laps. ${h.text}`;
}

/** The setup page's hints for one car and track; empty when there is nothing to suggest. */
export function balanceHints(c: { game: string; track: string; layout: string; car: string }): HTMLElement {
  const box = el('div', { class: 'handling-hints' });
  const q = new URLSearchParams({ game: c.game, track: c.track, layout: c.layout, car: c.car });
  void fetch(`/api/balance/hints?${q}`)
    .then((r) => (r.ok ? r.json() : null))
    .then((h: { laps: number; hints: Hint[] } | null) => {
      if (!h || !h.hints.length) return;
      box.append(el('div', { class: 'chart-title' }, `Handling over your last ${h.laps} lap${h.laps === 1 ? '' : 's'}`),
        el('ul', {}, ...h.hints.map((x) => el('li', {}, hintLine(x, h.laps)))));
    })
    .catch(() => {});
  return box;
}
