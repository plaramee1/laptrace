// Real-car RL driving off by default (#259). GET /api/features says whether
// this server was built with the real-driver feature (and not turned off with
// LAPTRACE_REAL_DRIVER=off). When off, the RL driver page shows only what
// never touches the car — Learning, Runs, and links to shadow mode and its
// ghost laps — and the palette and What's new leave out the driving actions.

import './mldrive.css'; // the cards and tabs the full page uses
import './realdriver.css';
import { pageHead } from './pagehead';
import { mlrealPanel } from './mlreal';
import { mlrunsPanel } from './mlruns';
import { tabHref, type Tab } from './mlsetup';

export interface Features { real_driver: boolean; built?: boolean }

/** Unknown, or the server is older than #259: off (the safe side). */
export const OFF: Features = { real_driver: false };

let cached: Features | null = null;
let pending: Promise<Features> | null = null;

export function parseFeatures(raw: unknown): Features {
  const r = raw as { real_driver?: unknown; built?: unknown } | null;
  return { real_driver: r?.real_driver === true, built: r?.built === true };
}

/** Fetched once per page load. */
export function loadFeatures(fetcher: typeof fetch = fetch): Promise<Features> {
  if (cached) return Promise.resolve(cached);
  pending ??= fetcher('/api/features')
    .then(async (r) => (r.ok ? parseFeatures(await r.json()) : OFF))
    .catch(() => OFF)
    .then((f) => (cached = f));
  return pending;
}

/** The last answer, OFF before the first one. */
export const realDriverOn = (): boolean => cached?.real_driver === true;

/** For tests. */
export function resetFeatures(f: Features | null = null): void {
  cached = f;
  pending = null;
}

/** The RL page's tabs without real-car driving. */
export const LITE_TABS: ReadonlyArray<{ id: Tab; label: string }> = [
  { id: 'learning', label: 'Learning' },
  { id: 'runs', label: 'Runs' },
];

/** The tab in a hash, Learning when the hash names a hidden one. */
export function liteTabOf(hash: string): Tab {
  const m = hash.match(/^#\/ml-driver\/([a-z]+)/);
  return LITE_TABS.find((t) => t.id === m?.[1])?.id ?? 'learning';
}

/** What's new entries about the RL driver driving the car (pad, takeover, pit start, calibration, real-car learning). */
export const DRIVING_PRS: ReadonlySet<number> = new Set([191, 197, 198, 200, 209, 210, 219, 220, 221]);

export function withoutDriving<T extends { pr?: number }>(list: T[], on: boolean = realDriverOn()): T[] {
  return on ? list : list.filter((e) => e.pr == null || !DRIVING_PRS.has(e.pr));
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

function link(text: string, href: string): HTMLAnchorElement {
  const a = el('a', '', text);
  a.href = href;
  return a;
}

/** The RL driver page without real-car driving. */
export function showMlDriveLite(app: HTMLElement): () => void {
  const head = pageHead({
    title: 'RL driver',
    sub: 'The policy trained in the lap simulator. Its laps show up as ghost laps; shadow mode runs it beside your driving.',
  });
  const note = el('p', 'rd-note muted',
    'Driving the car in the game is off in this build. See ', link('RL shadow', '#/rl-shadow'),
    ' for what it would do while you drive, and ', link('Laps', '#/laps'), ' for its ghost laps.');
  const learn = mlrealPanel();
  const runs = mlrunsPanel({ calib: false });
  const panes: Partial<Record<Tab, HTMLElement>> = {
    learning: el('div', 'mls-pane', learn.el),
    runs: el('div', 'mls-pane', runs.runsEl),
  };
  let tab = liteTabOf(location.hash);
  const tabLinks = LITE_TABS.map((t) => {
    const a = link(t.label, tabHref(t.id));
    a.className = 'mls-tab';
    a.dataset.tab = t.id;
    a.addEventListener('click', (e) => {
      e.preventDefault();
      if (t.id !== tab) history.pushState(null, '', tabHref(t.id));
      show(t.id);
    });
    return a;
  });
  const show = (t: Tab) => {
    tab = t;
    for (const a of tabLinks) a.classList.toggle('on', a.dataset.tab === t);
    for (const [id, p] of Object.entries(panes)) p.hidden = id !== t;
  };
  show(tab);
  app.replaceChildren(el('section', 'mldrive rd-lite', head, note, el('nav', 'mls-tabs', ...tabLinks), ...Object.values(panes)));
  return () => {
    learn.stop();
    runs.stop();
  };
}
