// ACC session types in the launcher (#143): Practice, Hotlap, Qualify, Race
// (by time) and Race weekend, with opponents, AI strength and aggression.
// The server writes them into ACC's menuSettings.json
// (crates/server/src/accsession.rs); Qualify, Race and Race weekend are
// ACC's Custom Race with the session lengths set.

import './accsession.css';

export type AccSessionKind = 'practice' | 'hotlap' | 'qualify' | 'race' | 'weekend';
export interface AccSession {
  kind: AccSessionKind; practice_min: number; qualify_min: number; race_min: number;
  opponents: number; skill: number; aggro: number;
}
export interface AccMenuNow { season: string | null; mode: string | null; session: AccSession | null; note?: string }

export const SESSION_KINDS: [AccSessionKind, string][] = [
  ['practice', 'Practice'], ['hotlap', 'Hotlap'], ['qualify', 'Qualify'], ['race', 'Race'], ['weekend', 'Race weekend'],
];
export const kindLabel = (k: AccSessionKind) => SESSION_KINDS.find((x) => x[0] === k)?.[1] ?? k;

export const DEFAULT_SESSION: AccSession = { kind: 'practice', practice_min: 20, qualify_min: 10, race_min: 20, opponents: 20, skill: 90, aggro: 50 };
export const MIN_SKILL = 80;
const MAX_MIN = 24 * 60;
const MAX_OPP = 49;

type Len = 'practice_min' | 'qualify_min' | 'race_min';
/** The session lengths a type has. */
export function lengthsOf(k: AccSessionKind): [Len, string][] {
  const p: [Len, string] = ['practice_min', 'Practice'];
  const q: [Len, string] = ['qualify_min', 'Qualify'];
  const r: [Len, string] = ['race_min', 'Race'];
  return { practice: [p], hotlap: [], qualify: [q], race: [r], weekend: [p, q, r] }[k];
}
export const hasAi = (k: AccSessionKind) => k !== 'hotlap';

/** The grid ACC allows on a track: its pit boxes less yours, at most 49. */
export const maxOpponents = (pits: number | null | undefined) => (pits ? Math.min(MAX_OPP, Math.max(0, pits - 1)) : MAX_OPP);

/** Same limits as the server. */
export function clampSession(s: AccSession, pits?: number | null): AccSession {
  const n = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, Math.round(Number.isFinite(v) ? v : lo)));
  return {
    kind: s.kind,
    practice_min: n(s.practice_min, 1, MAX_MIN), qualify_min: n(s.qualify_min, 1, MAX_MIN), race_min: n(s.race_min, 1, MAX_MIN),
    opponents: n(s.opponents, 0, maxOpponents(pits)), skill: n(s.skill, MIN_SKILL, 100), aggro: n(s.aggro, 0, 100),
  };
}

/** "Race weekend · P 20 + Q 10 + R 20 min · 20 AI, strength 90, aggression 50" */
export function sessionLine(s: AccSession): string {
  const lens = lengthsOf(s.kind);
  const time = lens.length === 1 ? `${s[lens[0][0]]} min` : lens.length ? `${lens.map(([k, l]) => `${l[0]} ${s[k]}`).join(' + ')} min` : '';
  const ai = hasAi(s.kind) ? (s.opponents ? `${s.opponents} AI, strength ${s.skill}, aggression ${s.aggro}` : 'no AI') : '';
  return [kindLabel(s.kind), time, ai].filter(Boolean).join(' · ');
}

/** Where the session is in ACC's menu. */
export const menuWhere = (k: AccSessionKind) => `Single Player → ${k === 'practice' ? 'Practice' : k === 'hotlap' ? 'Hotlap' : 'Custom Race'}`;

/** What to do in ACC after it starts. */
export function sessionHint(s: AccSession, writable: boolean): string {
  return writable
    ? `In ACC: ${menuWhere(s.kind)}. Car, track and ${sessionLine(s)} should already be set; check them, then Drive.`
    : `In ACC: ${menuWhere(s.kind)}, then set the car, track and session there.`;
}

// ------------------------------------------------------------------ element

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** Session type buttons plus the numbers that type has. */
export function sessionPicker(s: AccSession, pits: number | null | undefined, change: (s: AccSession) => void): HTMLElement {
  const seg = el('div', { class: 'evo-seg', role: 'group', 'aria-label': 'Session type' });
  for (const [k, label] of SESSION_KINDS) {
    const b = el('button', { class: `btn ghost${s.kind === k ? ' on' : ''}`, type: 'button' }, label);
    b.onclick = () => change({ ...s, kind: k });
    seg.append(b);
  }
  const num = (label: string, key: keyof Omit<AccSession, 'kind'>, min: number, max: number, unit = '') => {
    const i = el('input', { type: 'number', min: String(min), max: String(max), step: '1', value: String(s[key]), 'aria-label': label }) as HTMLInputElement;
    i.onchange = () => change(clampSession({ ...s, [key]: Number(i.value) }, pits));
    return el('label', {}, el('span', {}, label), i, ...(unit ? [el('span', {}, unit)] : []));
  };
  const nums = el('div', { class: 'acc-sess-nums' },
    ...lengthsOf(s.kind).map(([k, l]) => num(l, k, 1, MAX_MIN, 'min')),
    ...(hasAi(s.kind) ? [num('Opponents', 'opponents', 0, maxOpponents(pits)), num('AI strength', 'skill', MIN_SKILL, 100), num('Aggression', 'aggro', 0, 100)] : []));
  return el('div', { class: 'acc-sess' }, seg, ...(nums.childElementCount ? [nums] : []));
}
