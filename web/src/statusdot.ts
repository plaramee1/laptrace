// One status dot in the header (#225): game lock, PC health, backups, voice
// and the bridge, summed up from /api/status as green, amber or red. A click
// opens a popover with each item, its fix and the page to fix it on.
// Replaces the Health dot (health.ts keeps the Health page itself).

import './statusdot.css';

export type SState = 'unknown' | 'off' | 'ok' | 'warn' | 'down';

export interface SItem {
  id: string;
  name: string;
  state: SState;
  detail: string;
  fix?: string;
  link: string;
}

export interface Status {
  state: SState;
  items: SItem[];
}

const POLL_MS = 5000;
const RANK: Record<SState, number> = { unknown: 0, off: 0, ok: 1, warn: 2, down: 3 };
const WORD: Record<SState, string> = { unknown: '?', off: 'Off', ok: 'OK', warn: 'Check', down: 'Down' };

/** The body of /api/status, or null when it is not one. The dot is recomputed here. */
export function parseStatus(body: unknown): Status | null {
  const b = body as Partial<Status> | null;
  if (!b || !Array.isArray(b.items)) return null;
  const items = b.items
    .filter((i): i is SItem => !!i && typeof i.name === 'string' && typeof i.state === 'string' && i.state in RANK)
    .map((i) => ({ ...i, detail: typeof i.detail === 'string' ? i.detail : '', link: typeof i.link === 'string' ? i.link : '#/health' }));
  return { state: worst(items), items };
}

/** Worst of ok / warn / down; unknown and off never colour the dot. */
export function worst(items: SItem[]): SState {
  let w: SState = 'ok';
  for (const i of items) if (RANK[i.state] > RANK[w]) w = i.state;
  return w;
}

/** The dot's tone and tooltip; `null` = the server is not answering. */
export function dotFor(s: Status | null): { cls: SState; title: string } {
  if (!s) return { cls: 'down', title: 'laptrace server not answering' };
  const bad = s.items.filter((i) => i.state === 'warn' || i.state === 'down');
  if (bad.length === 0) return { cls: 'ok', title: 'Everything is working' };
  const sorted = [...bad].sort((a, b) => RANK[b.state] - RANK[a.state]);
  return { cls: worst(bad), title: sorted.map((i) => `${i.name}: ${i.detail}`).join('\n') };
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

/** What a popover row shows: the chip word, the fix command (problems only), the link text. */
export function rowParts(i: SItem): { chip: string; fix: string | null; link: string } {
  const bad = i.state === 'warn' || i.state === 'down';
  return { chip: WORD[i.state], fix: bad && i.fix ? i.fix : null, link: bad ? 'Fix ›' : 'Open ›' };
}

/** One popover row: state chip, name + detail, the fix command and the page link. */
function itemRow(i: SItem, close: () => void): HTMLElement {
  const p = rowParts(i);
  const body = el('div', 'sd-body', el('div', 'sd-name', i.name), el('div', 'sd-detail', i.detail));
  if (p.fix) {
    const copy = el('button', 'sd-copy', 'Copy');
    copy.type = 'button';
    copy.title = 'Copy the fix';
    copy.addEventListener('click', (e) => {
      e.stopPropagation();
      void navigator.clipboard?.writeText(i.fix ?? '').then(() => { copy.textContent = 'Copied'; });
    });
    body.append(el('div', 'sd-fix', el('code', '', p.fix), copy));
  }
  const link = el('a', 'sd-link', p.link);
  link.setAttribute('href', i.link);
  link.addEventListener('click', close);
  return el('div', `sd-row ${i.state}`, el('span', `sd-chip ${i.state}`, p.chip), body, link);
}

async function fetchStatus(): Promise<Status | null> {
  try {
    const r = await fetch('/api/status');
    return r.ok ? parseStatus(await r.json()) : null;
  } catch {
    return null;
  }
}

/** The header dot with its popover. Returns a stop function (tests). */
export function mountStatusDot(host: Element | null = document.querySelector('header.top nav')): () => void {
  if (!host) return () => {};
  const wrap = el('div', 'status-dot');
  const btn = el('button', 'sd-btn ok', el('span', 'sd-dot'), el('span', 'sd-text', 'Status'));
  btn.type = 'button';
  btn.setAttribute('aria-haspopup', 'true');
  btn.setAttribute('aria-expanded', 'false');
  btn.setAttribute('aria-label', 'Status');
  const pop = el('div', 'sd-pop');
  pop.hidden = true;
  wrap.append(btn, pop);
  host.append(wrap);

  let last: Status | null = null;
  let answered = false;
  const close = () => { pop.hidden = true; btn.setAttribute('aria-expanded', 'false'); };
  const render = () => {
    const d = dotFor(answered ? last : null);
    btn.className = `sd-btn ${d.cls}`;
    btn.title = d.title;
    const head = el('div', 'sd-head', el('span', `sd-sum ${d.cls}`, last ? (d.cls === 'ok' ? 'Everything is working' : 'Needs attention') : 'laptrace server not answering'));
    const all = el('a', 'sd-all', 'Health page');
    all.setAttribute('href', '#/health');
    all.addEventListener('click', close);
    head.append(all);
    pop.replaceChildren(head, ...(last ? last.items.map((i) => itemRow(i, close)) : []));
  };
  render();
  btn.addEventListener('click', (e) => {
    e.stopPropagation();
    pop.hidden = !pop.hidden;
    btn.setAttribute('aria-expanded', String(!pop.hidden));
  });
  pop.addEventListener('click', (e) => e.stopPropagation());
  const outside = () => close();
  const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') close(); };
  document.addEventListener('click', outside);
  document.addEventListener('keydown', esc);

  const poll = async () => {
    last = await fetchStatus();
    answered = true;
    render();
  };
  void poll();
  const t = setInterval(poll, POLL_MS);
  return () => {
    clearInterval(t);
    document.removeEventListener('click', outside);
    document.removeEventListener('keydown', esc);
  };
}
