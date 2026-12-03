// Achievements (#165): earned and locked, with how far along, from
// /api/achievements (worked out from stored data on the server). The
// #/achievements page and a home card with the latest ones.

import './achievements.css';
import { pageHead } from './pagehead';

export interface Achievement {
  id: string;
  category: string;
  title: string;
  how: string;
  goal: number;
  unit: string;
  value: number;
  earned_at: number | null;
  what: string;
  session_key: number | null;
}

export interface Achievements {
  list: Achievement[];
  earned: number;
  total: number;
  notify: boolean;
}

export async function getAchievements(): Promise<Achievements> {
  const r = await fetch('/api/achievements');
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

// ------------------------------------------------------------------ pure (tested)

export const ICON: Record<string, string> = {
  Distance: '🛣', Explorer: '🧭', Pace: '⏱', Mastery: '🎯', Racing: '🏆', Clean: '✨', Ratings: '📈', Habits: '📅', Focus: '🔍',
};

const GRADE = ['', 'D', 'C', 'B', 'A'];

/** A value as its unit reads: "191.1 km", "3 laps", "B", "1,577". */
export function fmtValue(v: number, unit: string): string {
  if (unit === 'grade') return GRADE[Math.round(v)] || '—';
  const n = unit === 'km' ? (v >= 100 ? Math.floor(v) : Math.floor(v * 10) / 10) : Math.floor(v);
  const s = n.toLocaleString('en-GB');
  return unit ? `${s} ${unit}` : s;
}

/** "29 / 50 laps", "1,577 / 1,600", "B / A". */
export function progressText(a: Achievement): string {
  if (a.unit === 'grade') return `${fmtValue(a.value, a.unit)} now, ${fmtValue(a.goal, a.unit)} to earn`;
  const goal = fmtValue(a.goal, a.unit);
  return `${fmtValue(a.value, '')} / ${goal}`;
}

/** 0..1 towards the goal. */
export function share(a: Achievement): number {
  if (a.earned_at != null) return 1;
  return Math.min(1, Math.max(0, a.value / a.goal));
}

/** Earned ones, newest first. */
export function latest(list: Achievement[], k = 4): Achievement[] {
  return list.filter((a) => a.earned_at != null).sort((a, b) => b.earned_at! - a.earned_at!).slice(0, k);
}

/** Locked ones nearest their goal (rated by share; nothing started is left out). */
export function nearest(list: Achievement[], k = 3): Achievement[] {
  return list.filter((a) => a.earned_at == null && a.value > 0).sort((a, b) => share(b) - share(a)).slice(0, k);
}

/** Categories in list order, each with its achievements. */
export function byCategory(list: Achievement[]): Array<[string, Achievement[]]> {
  const m = new Map<string, Achievement[]>();
  for (const a of list) m.set(a.category, [...(m.get(a.category) ?? []), a]);
  return [...m];
}

/** Where an achievement links to: the session it was earned in. */
export function hrefOf(a: Achievement): string | null {
  if (a.earned_at == null) return null;
  if (a.session_key != null) return `#/sessions/${a.session_key}`;
  if (a.category === 'Racing' || a.category === 'Clean') return '#/races';
  if (a.category === 'Ratings') return '#/ratings';
  return null;
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' });
const bar = (a: Achievement) => el('div', { class: 'ach-bar' }, el('span', { style: `width:${Math.round(share(a) * 100)}%` }));

function tile(a: Achievement): HTMLElement {
  const earned = a.earned_at != null;
  const href = hrefOf(a);
  const title = href ? el('a', { href }, a.title) : el('span', {}, a.title);
  return el('li', { class: `ach-tile ${earned ? 'earned' : 'locked'}`, 'data-id': a.id },
    el('span', { class: 'ach-icon', 'aria-hidden': 'true' }, earned ? ICON[a.category] ?? '★' : '🔒'),
    el('div', { class: 'ach-body' },
      el('div', { class: 'ach-title' }, title),
      el('div', { class: 'muted ach-how' }, a.how),
      earned
        ? el('div', { class: 'ach-when' }, day(a.earned_at!), a.what ? el('span', { class: 'muted' }, ` · ${a.what}`) : '')
        : el('div', { class: 'ach-prog' }, bar(a), el('span', { class: 'muted num' }, progressText(a)))));
}

/** Home page card: the latest earned, and the nearest to earn. Filled in when the data arrives. */
export function homeAchievements(): HTMLElement {
  const box = el('section', { class: 'hm-card ach-home' });
  box.hidden = true;
  getAchievements().then((d) => {
    const got = latest(d.list, 3);
    const near = nearest(d.list, 2);
    box.append(
      el('div', { class: 'hm-card-head' }, el('h2', { class: 'label' }, `Achievements · ${d.earned} of ${d.total}`), el('a', { class: 'hm-more', href: '#/achievements' }, 'All →')),
      got.length || near.length
        ? el('ul', { class: 'ach-grid ach-home-grid' }, ...got.map(tile), ...near.map(tile))
        : el('p', { class: 'muted' }, 'Drive some laps to earn the first.'));
    box.hidden = false;
  }).catch(() => {});
  return box;
}

export async function showAchievements(app: HTMLElement): Promise<void> {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading…'));
  let d: Achievements;
  try {
    d = await getAchievements();
  } catch (e) {
    if (location.hash.startsWith('#/achievements')) app.replaceChildren(el('p', { class: 'error' }, `Could not load achievements: ${e}`));
    return;
  }
  if (!location.hash.startsWith('#/achievements')) return;
  const push = el('input', { type: 'checkbox' }) as HTMLInputElement;
  push.checked = d.notify;
  push.onchange = async () => {
    push.disabled = true;
    const r = await fetch('/api/achievements/notify', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ enabled: push.checked }) }).catch(() => null);
    if (!r?.ok) push.checked = !push.checked;
    push.disabled = false;
  };
  const sections = byCategory(d.list).map(([cat, list]) => {
    const got = list.filter((a) => a.earned_at != null).length;
    return el('section', { class: 'combo ach-cat' },
      el('h2', {}, `${ICON[cat] ?? ''} ${cat}`, el('span', { class: 'muted ach-count' }, ` ${got} of ${list.length}`)),
      el('ul', { class: 'ach-grid' }, ...list.map(tile)));
  });
  app.replaceChildren(
    pageHead({ title: 'Achievements', sub: `${d.earned} of ${d.total} earned. Worked out from your laps, races and ratings; excluded sessions are left out.` }),
    ...sections,
    el('section', { class: 'combo' },
      el('label', { class: 'ach-push' }, push, ' Push new achievements to the phone'),
      el('p', { class: 'muted hint' }, 'Sent with the session summaries (ntfy), so only when they are on in ', el('a', { href: '#/settings' }, 'Settings'), '. On Chatty the engineer says a new one too.')));
}
