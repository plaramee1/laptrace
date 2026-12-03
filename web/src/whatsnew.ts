// What's new (#222): a dated list of what landed, from web/whatsnew.json (one
// entry per merged PR, appended by tools/whatsnew-add.sh), each with a "Try it"
// link. A header link carries a count of entries not yet seen (localStorage)
// until the page is opened.

import './whatsnew.css';
import data from '../whatsnew.json';
import { pageHead } from './pagehead';
import { loadFeatures, withoutDriving } from './realdriver'; // no real-car driving entries when it is off (#259)

export interface Entry {
  date: string;
  pr?: number;
  title: string;
  line?: string;
  /** Hash route of the page to try it on. */
  try?: string;
}

export const SEEN_KEY = 'laptrace.whatsnew.seen';
const REPO = 'https://github.com/plaramee1/laptrace';

/** Link to an entry's PR, or null. The PRs are the dev repo's: the public
 *  export (tools/export-public.sh, #275) sets "prLinks": false in whatsnew.json,
 *  keeping the numbers (they key "seen" and the driving filter) but no link. */
export function prUrl(pr: number | undefined, raw: unknown = data): string | null {
  if (pr == null || (raw as { prLinks?: unknown })?.prLinks === false) return null;
  return `${REPO}/pull/${pr}`;
}

/** Entries newest first (by date, then PR number), malformed ones dropped. */
export function entries(raw: unknown = data): Entry[] {
  const list = (raw as { entries?: unknown })?.entries;
  if (!Array.isArray(list)) return [];
  return list
    .filter((e): e is Entry => !!e && typeof e.title === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(e.date))
    .sort((a, b) => b.date.localeCompare(a.date) || (b.pr ?? 0) - (a.pr ?? 0));
}

/** Stable id of an entry: the PR number, else date + title. */
export const entryKey = (e: Entry) => (e.pr != null ? `pr${e.pr}` : `${e.date}:${e.title}`);

/** Keys not in `seen`. */
export function unseen(list: Entry[], seen: Set<string>): Entry[] {
  return list.filter((e) => !seen.has(entryKey(e)));
}

/** Entries grouped by date, newest date first (input already sorted). */
export function byDate(list: Entry[]): Array<{ date: string; items: Entry[] }> {
  const out: Array<{ date: string; items: Entry[] }> = [];
  for (const e of list) {
    const last = out[out.length - 1];
    if (last?.date === e.date) last.items.push(e); else out.push({ date: e.date, items: [e] });
  }
  return out;
}

/** "Wed 2 Dec 2026"; "Today" / "Yesterday" relative to `now`. */
export function dayLabel(date: string, now: Date = new Date()): string {
  const [y, m, d] = date.split('-').map(Number);
  const day = new Date(y, m - 1, d);
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const diff = Math.round((today.getTime() - day.getTime()) / 86400000);
  if (diff === 0) return 'Today';
  if (diff === 1) return 'Yesterday';
  return day.toLocaleDateString('en-GB', { weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' });
}

/** Badge text: "" when nothing is new, "9+" past nine. */
export const badgeText = (n: number) => (n <= 0 ? '' : n > 9 ? '9+' : String(n));

// ---------------------------------------------------------------- storage

function loadSeen(): Set<string> {
  try {
    const v = JSON.parse(localStorage.getItem(SEEN_KEY) ?? '[]');
    return new Set(Array.isArray(v) ? v.map(String) : []);
  } catch {
    return new Set();
  }
}

function markSeen(list: Entry[]): void {
  try { localStorage.setItem(SEEN_KEY, JSON.stringify(list.map(entryKey))); } catch { /* private mode */ }
}

// ---------------------------------------------------------------- DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

let link: HTMLAnchorElement | null = null;

function refreshBadge(): void {
  if (!link) return;
  const n = unseen(withoutDriving(entries()), loadSeen()).length;
  const badge = link.querySelector('.wn-badge')!;
  badge.textContent = badgeText(n);
  link.classList.toggle('has-new', n > 0);
  link.title = n ? `What's new: ${n} not seen yet` : "What's new";
}

/** The header link with its badge, put first in the top bar's right side. */
export function mountWhatsNew(host: Element | null = document.querySelector('header.top .nav-right')): void {
  if (!host) return;
  link = el('a', { class: 'wn-link', href: '#/whatsnew', 'aria-label': "What's new" },
    el('span', { class: 'wn-text' }, "What's new"), el('span', { class: 'wn-badge', 'aria-hidden': 'true' }));
  host.prepend(link);
  refreshBadge();
  void loadFeatures().then(refreshBadge);
  window.addEventListener('hashchange', () => link!.classList.toggle('active', location.hash.startsWith('#/whatsnew')));
  link.classList.toggle('active', location.hash.startsWith('#/whatsnew'));
}

/** The page: entries by day; the ones new since the last visit are marked, then all count as seen. */
export function showWhatsNew(app: HTMLElement): void {
  void loadFeatures().then(() => renderWhatsNew(app));
}

function renderWhatsNew(app: HTMLElement): void {
  const list = withoutDriving(entries());
  const fresh = new Set(unseen(list, loadSeen()).map(entryKey));
  markSeen(list);
  refreshBadge();

  const sub = list.length
    ? fresh.size ? `${fresh.size} new since your last visit` : 'Nothing new since your last visit'
    : 'Nothing here yet';
  const body = el('div', { class: 'wn-page' });
  for (const day of byDate(list)) {
    const ul = el('ul', { class: 'wn-list' });
    for (const e of day.items) {
      const head = el('div', { class: 'wn-head' }, el('span', { class: 'wn-title' }, e.title));
      if (fresh.has(entryKey(e))) head.append(el('span', { class: 'chip a wn-new' }, 'new'));
      const foot = el('div', { class: 'wn-foot' });
      if (e.try) foot.append(el('a', { class: 'btn ghost sm', href: e.try }, 'Try it ›'));
      const pr = prUrl(e.pr);
      if (pr) foot.append(el('a', { class: 'wn-pr', href: pr, target: '_blank', rel: 'noopener' }, `PR #${e.pr}`));
      ul.append(el('li', { class: 'wn-item' }, head, e.line ? el('p', { class: 'wn-line' }, e.line) : '', foot));
    }
    body.append(el('section', { class: 'wn-day' }, el('h2', { class: 'wn-date' }, dayLabel(day.date)), ul));
  }
  app.replaceChildren(pageHead({ title: "What's new", sub }), body);
}
