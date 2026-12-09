// App shell (#108, #282): the grouped top bar (Drive, Dashboards, Analyse, …), the
// active page, keyboard shortcuts (g + letter, ? for help), and the quiet way
// back from the full-screen driving pages (#/dash, #/pitwall, #/phone).

import './nav.css';
import { mountStatusDot } from './statusdot'; // one status dot (#225)
import { loadFeatures, realDriverOn } from './realdriver'; // RL Driver only with real driving on (#259)

export interface NavItem {
  label: string;
  href: string;
  /** Shortcut: "g" then this key. */
  key?: string;
  note?: string;
  /** Other hashes that belong to this page (deep pages). */
  also?: string[];
  /** Shown only with this server feature on (GET /api/features). */
  feature?: 'real_driver';
}
/** A group with `direct` is a plain link to its one item, no dropdown. */
export interface NavGroup { label: string; items: NavItem[]; direct?: boolean }

// The top bar as laid out in #282: these groups, these items, this order.
export const NAV: NavGroup[] = [
  { label: 'Drive', direct: true, items: [
    { label: 'Drive', href: '#/evo/launch', note: 'the launcher: EVO, AC, ACC or AC Rally', also: ['#/evo/freeroam', '#/ac/launch', '#/acc/launch', '#/rally/launch', '#/launch'] },
  ] },
  { label: 'Dashboards', items: [
    { label: 'Dashboard', href: '#/dash', key: 'd', note: 'full screen' },
    { label: 'Pit wall', href: '#/pitwall', key: 'p', note: 'full screen' },
    { label: 'Phone', href: '#/phone', note: 'on the wheel' },
    { label: 'Overlay', href: '#/overlay', note: 'OBS browser source' },
  ] },
  { label: 'Analyse', items: [
    { label: 'Laps', href: '#/laps', key: 'l', note: 'pick two to compare', also: ['#/compare'] },
    { label: 'Sessions', href: '#/sessions', key: 's' },
    { label: 'Progress', href: '#/progress', key: 'o' },
    { label: 'Training', href: '#/training', note: 'drills from your weak spots' },
    { label: 'Tracks', href: '#/track', key: 't', note: 'every car\'s best lap', also: ['#/incidents'] },
    { label: 'Cars', href: '#/cars', key: 'c', note: 'your cars, their tracks and bests' },
    { label: 'Week', href: '#/weekly', key: 'w' },
    { label: 'Races', href: '#/races', key: 'r' },
    { label: 'Stages', href: '#/stages', note: 'AC Rally runs' },
  ] },
  { label: 'Achievements', items: [
    { label: 'Achievements', href: '#/achievements', key: 'a', note: 'earned and locked' },
    { label: 'Ratings', href: '#/ratings', key: 'i', note: 'race, pace, safety' },
    { label: 'Mastery', href: '#/mastery', key: 'm', note: 'levels and milestones' },
    { label: 'Weekly challenge', href: '#/challenge', note: 'this week\'s car and track' },
  ] },
  { label: 'Car', items: [
    { label: 'Setup', href: '#/setups', key: 'u', note: 'setups, assistant, changes, ideas', also: ['#/setupfx', '#/setupsim'] },
    { label: 'Compare', href: '#/cars/compare', note: 'two cars side by side' },
    { label: 'Shakers', href: '#/shaker', note: 'bass shakers: outputs, effects, tests' },
    { label: 'Lights', href: '#/lights', note: 'WLED shift lights, flags, ambient' },
    { label: 'Wheel', href: '#/wheel', note: 'force feedback, steering, pedals' },
    { label: 'Livery editor', href: '#/livery', note: 'paint an AC skin' },
  ] },
  { label: 'AI Driver', items: [
    { label: 'RL Shadow', href: '#/rl-shadow', note: 'what it would do while you drive' },
    { label: 'RL Driver', href: '#/ml-driver', note: 'the trained policy: learning and runs', feature: 'real_driver' },
  ] },
  { label: 'Mods', items: [
    { label: 'EVO', href: '#/evo', note: 'content, mods, setups' },
  ] },
  { label: 'System', items: [
    { label: 'Health', href: '#/health' },
    { label: 'Settings', href: '#/settings' },
    { label: 'Video', href: '#/video', note: 'OBS recordings synced to laps' },
    { label: 'Debug', href: '/debug', note: 'raw packets' },
  ] },
];

/**
 * Pages that are not in the top bar, and where each is reached from. The
 * palette (Cmd-K) lists every one with an href; the others need a car, track
 * or lap and are reached from the page named.
 */
export const OFF_MENU: Array<{ label: string; href: string; from: string; note?: string; palette?: boolean }> = [
  { label: 'Home', href: '#/', from: 'the laptrace logo', palette: true },
  { label: 'Phone launcher', href: '#/launch', from: 'Home (on a phone) and the Phone page', note: 'Continue, favourites', palette: true },
  { label: 'Launch AC', href: '#/ac/launch', from: 'the game tabs on Drive', palette: true },
  { label: 'Launch ACC', href: '#/acc/launch', from: 'the game tabs on Drive', palette: true },
  { label: 'Launch AC Rally', href: '#/rally/launch', from: 'the game tabs on Drive', palette: true },
  { label: 'Setup ideas', href: '#/setupsim', from: 'Setup', note: 'from the simulated car', palette: true },
  { label: 'Setup changes', href: '#/setupfx', from: 'Setup (per car and track)', note: 'what each setup change did' },
  { label: 'EVO setups', href: '#/evo/setups', from: 'EVO and Drive', palette: true },
  { label: 'RL Driver', href: '#/ml-driver', from: 'RL Shadow (breadcrumb) when real driving is off', note: 'learning and runs', palette: true },
  { label: 'Incidents', href: '#/incidents', from: 'a Track page' },
  { label: 'Compare laps', href: '#/compare', from: 'Laps, Sessions, Progress' },
  { label: 'Session', href: '#/sessions/', from: 'Sessions' },
  { label: 'Clips', href: '#/clips', from: 'a Session page and the compare page', note: 'highlights cut from the recordings', palette: true }, // #305
  { label: 'Track', href: '#/track/', from: 'Tracks' },
  { label: "What's new", href: '#/whatsnew', from: 'the header', palette: true },
  { label: 'First run', href: '#/firstrun', from: 'a fresh install', note: 'connect the game', palette: true },
];

/** The menu as shown: items behind a feature that is off are left out. */
export function visibleNav(features: { real_driver: boolean }, nav: NavGroup[] = NAV): NavGroup[] {
  return nav.map((g) => ({ ...g, items: g.items.filter((i) => !i.feature || features[i.feature]) })).filter((g) => g.items.length);
}

/** Shortcuts: "g" then key → hash. Home is "g h". */
export function shortcuts(nav: NavGroup[] = NAV): Map<string, { href: string; label: string }> {
  const m = new Map<string, { href: string; label: string }>([['h', { href: '#/', label: 'Home' }]]);
  for (const g of nav) for (const i of g.items) if (i.key) m.set(i.key, { href: i.href, label: i.label });
  return m;
}

/** The path part of a hash: "#/sessions/53?x" → "#/sessions/53". */
const pathOf = (hash: string) => (hash || '#/').split('?')[0];

/** True on the full-screen driving pages. */
export function isDriving(hash: string): boolean {
  return /^#\/(dash|pitwall|phone)(\/|$)/.test(pathOf(hash));
}

/** True on the home page (#/ or no hash). */
export function isHome(hash: string): boolean {
  const p = pathOf(hash);
  return p === '#/' || p === '#' || p === '';
}

/** The nav entry a hash belongs to, or null (home, unknown). */
export function activeItem(hash: string, nav: NavGroup[] = NAV): { group: NavGroup; item: NavItem } | null {
  const p = pathOf(hash);
  // The longest match wins: #/cars/compare is Compare, not Cars; #/evo/launch is Drive, not EVO.
  let best: { group: NavGroup; item: NavItem } | null = null, len = 0;
  for (const group of nav) {
    for (const item of group.items) {
      for (const h of [item.href, ...(item.also ?? [])]) {
        if (h.startsWith('#') && (p === h || p.startsWith(h + '/')) && h.length > len) { best = { group, item }; len = h.length; }
      }
    }
  }
  return best;
}

// ---------------------------------------------------------------- where we came from

const browser = typeof window !== 'undefined';
let current = browser ? location.hash : '';
let previous = '';
let lastPage = '#/';
if (browser) {
  window.addEventListener('hashchange', () => {
    previous = current;
    current = location.hash;
    if (!isDriving(previous) && previous) lastPage = previous;
  });
}

/** The hash before this one (for breadcrumbs that depend on how you got here). */
export const previousHash = () => previous;

// ---------------------------------------------------------------- DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const isTyping = (t: EventTarget | null) => {
  const e = t as HTMLElement | null;
  return !!e && (e.tagName === 'INPUT' || e.tagName === 'TEXTAREA' || e.tagName === 'SELECT' || e.isContentEditable);
};

function helpOverlay(): HTMLElement {
  const keys = el('table', { class: 'kb-table' });
  for (const [k, s] of shortcuts()) keys.append(el('tr', {}, el('td', {}, el('kbd', {}, 'g'), ' ', el('kbd', {}, k)), el('td', {}, s.label)));
  keys.append(
    el('tr', {}, el('td', {}, el('kbd', {}, '?')), el('td', {}, 'This help')),
    el('tr', {}, el('td', {}, el('kbd', {}, 'Esc')), el('td', {}, 'Close a menu or this help; leave a driving page')),
    el('tr', {}, el('td', {}, el('kbd', {}, 'Space')), el('td', {}, 'Compare page: play / pause the replay')),
  );
  const close = el('button', { class: 'btn ghost sm', type: 'button' }, 'Close');
  const box = el('div', { class: 'kb-box', role: 'dialog', 'aria-label': 'Keyboard shortcuts' }, el('h3', {}, 'Keyboard shortcuts'), keys, el('div', { class: 'kb-foot' }, close));
  const ov = el('div', { class: 'kb-overlay', hidden: '' }, box);
  ov.addEventListener('click', (e) => { if (e.target === ov || e.target === close) ov.hidden = true; });
  return ov;
}

/** Build the top bar into `header`, the driving-page exit, and the keyboard shortcuts. */
export function mountNav(header: HTMLElement = document.querySelector('header.top')!): void {
  const groups: Array<{ group: NavGroup; btn: HTMLButtonElement; menu: HTMLElement; wrap: HTMLElement; cur: HTMLElement }> = [];
  let closeTimer = 0;
  let hoverOpenedAt = 0;
  const closeAll = (except?: HTMLElement) => {
    for (const g of groups) if (g.wrap !== except) { g.wrap.classList.remove('open'); g.btn.setAttribute('aria-expanded', 'false'); }
  };
  const open = (g: (typeof groups)[number], focusFirst = false) => {
    closeAll(g.wrap);
    g.wrap.classList.add('open');
    g.btn.setAttribute('aria-expanded', 'true');
    if (focusFirst) (g.menu.querySelector('a:not([hidden])') as HTMLElement | null)?.focus();
  };
  const anyOpen = () => groups.some((g) => g.wrap.classList.contains('open'));

  const bar = el('nav', { class: 'nav-groups', 'aria-label': 'Pages' });
  const direct: Array<{ group: NavGroup; a: HTMLAnchorElement }> = [];
  const gated: Array<{ a: HTMLElement; feature: 'real_driver' }> = [];
  const shown = (menu: HTMLElement) => [...menu.querySelectorAll('a:not([hidden])')] as HTMLElement[];
  for (const group of NAV) {
    if (group.direct) {
      // A plain link (Drive): no dropdown, highlighted like a group.
      const item = group.items[0];
      const a = el('a', { class: 'nav-btn nav-direct', href: item.href, title: item.note ?? item.label }, el('span', { class: 'nav-glabel' }, group.label));
      a.addEventListener('click', () => { closeAll(); document.body.classList.remove('nav-open'); });
      bar.append(el('div', { class: 'nav-group' }, a));
      direct.push({ group, a });
      continue;
    }
    const cur = el('span', { class: 'nav-cur' });
    const btn = el('button', { class: 'nav-btn', type: 'button', 'aria-haspopup': 'true', 'aria-expanded': 'false' }, el('span', { class: 'nav-glabel' }, group.label), cur, el('span', { class: 'nav-caret', 'aria-hidden': 'true' }, '▾'));
    const menu = el('div', { class: 'nav-menu', role: 'menu' });
    for (const item of group.items) {
      const a = el('a', { href: item.href, role: 'menuitem', 'data-href': item.href },
        el('span', { class: 'nav-ilabel' }, item.label),
        item.note ? el('span', { class: 'nav-note' }, item.note) : '',
        item.key ? el('span', { class: 'nav-key' }, el('kbd', {}, 'g'), el('kbd', {}, item.key)) : '');
      if (item.feature) { a.hidden = !realDriverOn(); gated.push({ a, feature: item.feature }); }
      a.addEventListener('click', () => { closeAll(); document.body.classList.remove('nav-open'); });
      menu.append(a);
    }
    const wrap = el('div', { class: 'nav-group' }, btn, menu);
    const g = { group, btn, menu, wrap, cur };
    groups.push(g);
    // A click right after the hover opened the menu keeps it open rather than closing it again.
    btn.addEventListener('click', () => (wrap.classList.contains('open') && Date.now() - hoverOpenedAt > 600 ? closeAll() : open(g)));
    btn.addEventListener('keydown', (e) => { if (e.key === 'ArrowDown') { e.preventDefault(); open(g, true); } });
    wrap.addEventListener('mouseenter', () => { clearTimeout(closeTimer); if (matchMedia('(hover: hover)').matches && !document.body.classList.contains('nav-open') && !wrap.classList.contains('open')) { hoverOpenedAt = Date.now(); open(g); } });
    wrap.addEventListener('mouseleave', () => { closeTimer = window.setTimeout(() => wrap.classList.contains('open') && !document.body.classList.contains('nav-open') && closeAll(), 220); });
    menu.addEventListener('keydown', (e) => {
      const links = shown(menu);
      const i = links.indexOf(document.activeElement as HTMLElement);
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        links[(i + (e.key === 'ArrowDown' ? 1 : links.length - 1)) % links.length]?.focus();
      } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
        e.preventDefault();
        const k = groups.indexOf(g), next = groups[(k + (e.key === 'ArrowRight' ? 1 : groups.length - 1)) % groups.length];
        open(next, true);
      }
    });
    bar.append(wrap);
  }
  // RL Driver shows once the server says real driving is on.
  void loadFeatures().then((f) => { for (const x of gated) x.a.hidden = !f[x.feature]; });
  document.addEventListener('click', (e) => {
    const t = e.target as HTMLElement;
    if (t.closest?.('.nav-group, .nav-burger')) return;
    closeAll();
    document.body.classList.remove('nav-open');
  });

  const help = helpOverlay();
  const helpBtn = el('button', { class: 'nav-help', type: 'button', title: 'Keyboard shortcuts (?)', 'aria-label': 'Keyboard shortcuts' }, '?');
  helpBtn.addEventListener('click', () => { help.hidden = !help.hidden; });
  const right = el('div', { class: 'nav-right' });
  const brand = el('a', { class: 'brand', href: '#/', title: 'Home (g h)' }, el('span', { class: 'brand-mark', 'aria-hidden': 'true' }), el('span', { class: 'brand-text' }, 'laptrace'));
  // Narrow screens (a phone): one Menu button opens every group as a list.
  const burger = el('button', { class: 'nav-burger', type: 'button', 'aria-label': 'Menu', 'aria-expanded': 'false' }, '☰');
  burger.addEventListener('click', () => {
    const on = document.body.classList.toggle('nav-open');
    burger.setAttribute('aria-expanded', String(on));
    if (!on) closeAll();
  });
  header.replaceChildren(brand, burger, bar, right);
  mountStatusDot(right);
  right.append(helpBtn);
  document.body.append(help);

  // The way back from a driving page: faint until the mouse moves, Esc works too.
  const exit = el('a', { class: 'drive-exit', href: '#/', title: 'Back (Esc)' }, '‹ laptrace');
  exit.addEventListener('click', (e) => { e.preventDefault(); location.hash = lastPage; });
  document.body.append(exit);
  let idle = 0;
  window.addEventListener('mousemove', () => {
    if (!document.body.classList.contains('dash-mode')) return;
    document.body.classList.add('drive-mouse');
    clearTimeout(idle);
    idle = window.setTimeout(() => document.body.classList.remove('drive-mouse'), 2500);
  });

  const mark = () => {
    const hash = location.hash;
    const act = activeItem(hash);
    for (const g of groups) {
      const on = act?.group === g.group;
      g.wrap.classList.toggle('active', on);
      g.cur.textContent = on && act!.item.label !== g.group.label ? act!.item.label : '';
      for (const a of g.menu.querySelectorAll('a')) {
        const here = on && a.getAttribute('data-href') === act!.item.href;
        a.classList.toggle('active', here);
        if (here) a.setAttribute('aria-current', 'page'); else a.removeAttribute('aria-current');
      }
    }
    for (const d of direct) {
      const on = act?.group === d.group;
      d.a.parentElement!.classList.toggle('active', on);
      if (on) d.a.setAttribute('aria-current', 'page'); else d.a.removeAttribute('aria-current');
    }
    brand.classList.toggle('active', isHome(hash));
    document.body.classList.remove('nav-open');
    burger.setAttribute('aria-expanded', 'false');
    document.title = act ? `${act.item.label} · laptrace` : 'laptrace';
    closeAll();
  };
  window.addEventListener('hashchange', mark);
  mark();

  let gAt = 0;
  // Deferred a tick, so a page's own key handler (push-to-talk key, its picker) can claim the key first.
  window.addEventListener('keydown', (e) => setTimeout(() => onKey(e)));
  const onKey = (e: KeyboardEvent) => {
    if (e.defaultPrevented || e.repeat || e.metaKey || e.ctrlKey || e.altKey || isTyping(e.target)) return;
    if (e.key === 'Escape') {
      if (!help.hidden) { help.hidden = true; return; }
      if (anyOpen()) { closeAll(); return; }
      if (document.body.classList.contains('nav-open')) { document.body.classList.remove('nav-open'); return; }
      if (isDriving(location.hash)) location.hash = lastPage;
      return;
    }
    if (e.key === '?') { help.hidden = !help.hidden; return; }
    if (gAt && Date.now() - gAt < 1500) {
      gAt = 0;
      const s = shortcuts().get(e.key.toLowerCase());
      if (s) { help.hidden = true; if (s.href.startsWith('#')) location.hash = s.href; else location.href = s.href; }
      return;
    }
    if (e.key === 'g') gAt = Date.now();
  };
}
