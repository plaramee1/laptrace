// Health page (#102): is every part of laptrace working, and the one-line fix
// for anything that isn't. The checks run on the server (/api/health); this
// page and the header dot poll it every 5 s.

import './health.css';
import { pageHead } from './pagehead';
import { backupPanel } from './backup';
import { mountHealthLog } from './healthlog';

export type Level = 'off' | 'ok' | 'warn' | 'down';

export interface Check {
  id: string;
  name: string;
  state: Level;
  detail: string;
  fix?: string;
  link?: string;
}

export interface Health {
  state: Level;
  checks: Check[];
}

const POLL_MS = 5000;
const RANK: Record<Level, number> = { off: 0, ok: 1, warn: 2, down: 3 };
const WORD: Record<Level, string> = { off: 'Off', ok: 'OK', warn: 'Check', down: 'Down' };

/** The body of /api/health, or null when it is not one. */
export function parseHealth(body: unknown): Health | null {
  const b = body as Partial<Health> | null;
  if (!b || !Array.isArray(b.checks)) return null;
  const checks = b.checks.filter((c): c is Check => !!c && typeof c.name === 'string' && (c.state as string) in RANK);
  return { state: worst(checks), checks };
}

/** The worst state among the checks; "off" alone counts as fine. */
export function worst(checks: Check[]): Level {
  let w: Level = 'ok';
  for (const c of checks) if (RANK[c.state] > RANK[w]) w = c.state;
  return w;
}

/** Checks that need something done, worst first. */
export function problems(checks: Check[]): Check[] {
  return checks.filter((c) => c.state === 'warn' || c.state === 'down').sort((a, b) => RANK[b.state] - RANK[a.state]);
}

/** The header dot's tone and tooltip; `null` health = the server is not answering. */
export function dotFor(h: Health | null): { cls: string; title: string } {
  if (!h) return { cls: 'down', title: 'laptrace server not answering' };
  const p = problems(h.checks);
  if (p.length === 0) return { cls: 'ok', title: 'Everything is working' };
  return { cls: worst(p), title: p.map((c) => `${c.name}: ${c.detail}`).join('\n') };
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

async function fetchHealth(): Promise<Health | null> {
  try {
    const r = await fetch('/api/health');
    return r.ok ? parseHealth(await r.json()) : null;
  } catch {
    return null;
  }
}

/** A coloured dot in the header, linking to the health page. */
export function mountHealthDot(host: Element | null = document.querySelector('header.top nav')): void {
  if (!host) return;
  const a = el('a', 'health-dot ok');
  a.setAttribute('href', '#/health');
  a.setAttribute('aria-label', 'Health');
  a.append(el('span', 'hd-dot'), el('span', 'hd-text', 'Health'));
  host.append(a);
  const poll = async () => {
    const d = dotFor(await fetchHealth());
    a.className = `health-dot ${d.cls}`;
    a.title = d.title;
  };
  void poll();
  setInterval(poll, POLL_MS);
}

function row(c: Check): HTMLElement {
  const name = el('div', 'hc-name', c.name);
  if (c.link) {
    const l = el('a', 'hc-link', 'open');
    l.setAttribute('href', c.link);
    name.append(' ', l);
  }
  const body = el('div', 'hc-body', el('div', 'hc-detail', c.detail));
  if (c.fix) {
    const code = el('code', '', c.fix);
    const copy = el('button', 'hc-copy', 'Copy');
    copy.title = 'Copy the fix';
    copy.addEventListener('click', () => {
      void navigator.clipboard?.writeText(c.fix ?? '').then(() => { copy.textContent = 'Copied'; });
    });
    body.append(el('div', 'hc-fix', el('span', 'hc-fixlbl', 'Fix'), code, copy));
  }
  return el('div', `hc-row ${c.state}`, el('span', `hc-state ${c.state}`, WORD[c.state]), name, body);
}

export function showHealth(app: HTMLElement): () => void {
  const head = pageHead({ title: 'Health', sub: el('span', 'muted hc-sum', 'Checking…'), actions: [el('a', 'btn ghost', 'Debug page')] });
  head.querySelector('.btn')!.setAttribute('href', '/debug');
  const list = el('div', 'hc-list');
  let stopped = false;
  app.replaceChildren(el('section', 'health', head, list, backupPanel(() => void poll()))); // remote backup (#203)
  const stopLog = mountHealthLog(app.querySelector('section.health')!); // PC health log (#202)
  const poll = async () => {
    const h = await fetchHealth();
    if (stopped) return;
    const sum = head.querySelector('.hc-sum')!;
    if (!h) {
      sum.textContent = 'The laptrace server is not answering.';
      sum.className = 'hc-sum down';
      return;
    }
    const p = problems(h.checks);
    sum.textContent = p.length === 0 ? 'Everything is working.' : `${p.length} ${p.length === 1 ? 'part needs' : 'parts need'} attention.`;
    sum.className = `hc-sum ${p.length ? worst(p) : 'ok'}`;
    list.replaceChildren(...h.checks.map(row));
  };
  void poll();
  const t = setInterval(poll, POLL_MS);
  return () => {
    stopped = true;
    clearInterval(t);
    stopLog();
  };
}
