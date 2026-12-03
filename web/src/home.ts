// Home (#108): the landing page. The last session (best lap against the PB and
// the simulated lap), the session plan or what to work on next, this week in
// one strip, health, recent sessions and quick links. Everything is read from
// the existing APIs; nothing is computed here that a page does not already show.

import './home.css';
import { fmtDelta, fmtLap, getSession, listSessions, pretty, type Session, type SessionDetail } from './api';
import { isExcluded } from './exclude';
import { parseHealth, problems, worst, type Health } from './health';
import { comboName, KIND_NAME, type Candidates, type Item, type LivePlan } from './plan';
import { progressHash } from './progress';
import { trackLink } from './trackpage';
import { kmText } from './distance';
import { homeMastery } from './mastery';
import { homeAchievements } from './achievements';
import { homeChallenge } from './challenge';
import { homeRatings } from './ratings';
import { isHome } from './nav';
import { pageHead } from './pagehead';
import { launchLink } from './phonelaunch';
import { simSummary, type SimSummary } from './simlap';
import { fmtDriven, weekLabel, type Weekly } from './weekly';

// ------------------------------------------------------------------ maths (tested)

/** The session the home page leads with: the newest counted one with a valid lap, else the newest counted one. */
export function pickLastSession(sessions: Session[]): Session | null {
  const counted = sessions.filter((s) => !isExcluded(s)).sort((a, b) => b.start_ms - a.start_ms);
  return counted.find((s) => s.valid_laps > 0 && s.best_ms != null) ?? counted[0] ?? null;
}

/** "−0.412 s" style gap of `ms` against `ref`, with its tone; null when either is missing. */
export function gap(ms: number | null | undefined, ref: number | null | undefined): { text: string; cls: 'faster' | 'slower' | 'even' } | null {
  if (ms == null || ref == null) return null;
  const d = ms - ref;
  return { text: `${fmtDelta(d)} s`, cls: Math.abs(d) < 1 ? 'even' : d < 0 ? 'faster' : 'slower' };
}

/** How long ago, in words a glance can read: "12 min ago", "3 h ago", "yesterday", "Mon 24 Nov". */
export function ago(ms: number, now = Date.now()): string {
  const m = Math.round((now - ms) / 60000);
  if (m < 1) return 'just now';
  if (m < 60) return `${m} min ago`;
  const h = Math.round(m / 60);
  if (h < 20) return `${h} h ago`;
  const d0 = new Date(now); d0.setHours(0, 0, 0, 0);
  if (ms >= d0.getTime() - 86_400_000) return 'yesterday';
  return new Date(ms).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' });
}

/** What to work on next: the active plan's items, else the server's suggested picks. */
export function nextItems(live: LivePlan | null, cands: Candidates | null): { items: Item[]; planned: boolean; combo: string | null } {
  if (live?.plan?.items.length) return { items: live.plan.items, planned: true, combo: live.plan.combo ?? live.combo };
  if (!cands) return { items: [], planned: false, combo: null };
  const picked = cands.suggested.map((k) => cands.items.find((i) => i.key === k)).filter((i): i is Item => !!i);
  return { items: (picked.length ? picked : cands.items).slice(0, 3), planned: false, combo: cands.combo };
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

const where = (s: Pick<Session, 'track' | 'layout'>) => `${pretty(s.track)}${s.layout ? ' · ' + pretty(s.layout) : ''}`;
const card = (cls: string, title: string, link: HTMLElement | '', ...kids: (Node | string)[]) =>
  el('section', { class: `hm-card ${cls}` }, el('div', { class: 'hm-card-head' }, el('h2', { class: 'label' }, title), link), ...kids);
const more = (href: string, text: string) => el('a', { class: 'hm-more', href }, `${text} →`);

function figure(label: string, value: string | Node, sub: string | Node = '', cls = ''): HTMLElement {
  return el('div', { class: `hm-fig ${cls}` }, el('div', { class: 'hm-fig-l' }, label), el('div', { class: 'hm-fig-v' }, value), sub ? el('div', { class: 'hm-fig-s' }, sub) : '');
}

function gapNode(g: ReturnType<typeof gap>, label: string): HTMLElement | string {
  return g ? el('span', { class: `hm-gap ${g.cls}` }, `${g.text} ${label}`) : '';
}

function lastSessionCard(s: Session | null, d: SessionDetail | null, sim: SimSummary | null): HTMLElement {
  if (!s) return card('hm-last', 'Last session', '', el('p', { class: 'muted' }, 'No sessions yet. Drive some laps and the last one shows here.'));
  const best = d?.best_ms ?? s.best_ms;
  const pb = d?.personal_best_ms ?? null;
  const isPb = d != null && d.personal_best_id != null && d.personal_best_id === d.best_lap_id;
  const vsPb = isPb ? el('span', { class: 'hm-gap pb' }, '🏁 personal best') : gapNode(gap(best, pb), 'vs PB');
  const vsSim = gapNode(gap(best, sim?.lap_ms), 'vs sim');
  const links = el('div', { class: 'hm-links' }, el('a', { class: 'btn', href: `#/sessions/${s.key}` }, 'Open session'));
  if (s.best_lap_id != null) {
    links.append(
      el('a', { class: 'btn ghost', href: `#/compare/sim/${s.best_lap_id}` }, 'Best vs sim'),
      el('a', { class: 'btn ghost', href: `#/compare/ideal/${s.best_lap_id}` }, 'Best vs ideal'));
  }
  links.append(el('a', { class: 'btn ghost', href: progressHash(s) }, 'Progress'));
  return card('hm-last', 'Last session', el('span', { class: 'muted hm-when' }, ago(s.end_ms)),
    el('div', { class: 'hm-where' }, trackLink(s, where(s))),
    el('div', { class: 'hm-car' }, pretty(s.car), el('span', { class: 'muted' }, ` · ${s.game.toUpperCase()}`)),
    el('div', { class: 'hm-figs' },
      figure('Best', best != null ? fmtLap(best) : '—', el('span', { class: 'hm-gaps' }, vsPb, vsSim), best != null ? 'hm-best' : ''),
      figure('Laps', `${s.valid_laps}`, `valid of ${s.lap_count}`),
      figure('Average', s.avg_ms != null ? fmtLap(Math.round(s.avg_ms)) : '—', s.std_ms != null ? `± ${(s.std_ms / 1000).toFixed(2)} s` : ''),
      figure('Sim lap', sim ? fmtLap(sim.lap_ms) : '—', sim ? 'what the car can do' : 'needs valid laps')),
    links);
}

function planCard(next: ReturnType<typeof nextItems>): HTMLElement {
  const title = next.planned ? 'Session plan' : 'What to work on next';
  const link = more('#/pitwall', next.planned ? 'Change on the pit wall' : 'Pick a plan on the pit wall');
  if (!next.items.length) return card('hm-plan', title, link, el('p', { class: 'muted' }, 'Nothing stands out from the last session yet.'));
  return card('hm-plan', title, link,
    next.combo ? el('div', { class: 'muted hm-combo' }, next.planned ? `For ${comboName(next.combo)}` : `Suggested from your last session on ${comboName(next.combo)}`) : '',
    el('ol', { class: 'hm-items' }, ...next.items.map((i) =>
      el('li', {},
        el('div', { class: 'hm-item-head' }, el('b', {}, i.label), el('span', { class: 'chip' }, KIND_NAME[i.kind] ?? i.kind)),
        el('div', { class: 'hm-todo' }, i.todo),
        el('div', { class: 'muted hm-why' }, i.why)))));
}

function weekStrip(w: Weekly | null): HTMLElement {
  const d = w?.week;
  if (!d) return card('hm-week', 'This week', more('#/weekly', 'Week'), el('p', { class: 'muted' }, 'No laps yet.'));
  const pbCombos = d.combos.filter((c) => c.pbs > 0).length;
  return card('hm-week', `Week of ${weekLabel(d.start_ms, d.end_ms)}`, more('#/weekly', 'Week summary'),
    d.sessions === 0
      ? el('p', { class: 'muted' }, 'No driving this week yet.')
      : el('div', { class: 'hm-figs' },
        figure('Sessions', String(d.sessions)),
        figure('Laps', String(d.laps), `${d.valid_laps} valid`),
        figure('Driven', fmtDriven(d.driven_ms), kmText(d.start_ms, d.end_ms)),
        figure('PBs', String(d.pbs), d.pbs ? `on ${pbCombos} car/track${pbCombos === 1 ? '' : 's'}` : '', d.pbs ? 'hm-pbs' : '')));
}

function healthCard(h: Health | null): HTMLElement {
  const link = more('#/health', 'Health');
  if (!h) return card('hm-health down', 'Health', link, el('p', { class: 'hm-hstate down' }, 'The laptrace server is not answering.'));
  const p = problems(h.checks);
  const tone = p.length ? worst(p) : 'ok';
  return card(`hm-health ${tone}`, 'Health', link,
    el('p', { class: `hm-hstate ${tone}` }, el('span', { class: 'hm-dot' }), p.length ? `${p.length} ${p.length === 1 ? 'part needs' : 'parts need'} attention` : 'Everything is working'),
    p.length ? el('ul', { class: 'hm-problems' }, ...p.slice(0, 4).map((c) => el('li', { class: c.state }, el('b', {}, c.name), ' ', el('span', { class: 'muted' }, c.detail)))) : '');
}

function recentCard(sessions: Session[]): HTMLElement {
  const rows = sessions.filter((s) => !isExcluded(s)).sort((a, b) => b.start_ms - a.start_ms).slice(0, 6);
  if (!rows.length) return card('hm-recent', 'Recent sessions', more('#/sessions', 'All sessions'), el('p', { class: 'muted' }, 'None yet.'));
  const t = el('table', { class: 'hm-table' });
  for (const s of rows) {
    const tr = el('tr', { class: 'link' },
      el('td', { class: 'muted' }, ago(s.end_ms)),
      el('td', {}, el('a', { href: `#/sessions/${s.key}` }, where(s)), el('div', { class: 'muted hm-sub' }, pretty(s.car))),
      el('td', { class: 'num' }, s.best_ms != null ? fmtLap(s.best_ms) : '—'),
      el('td', { class: 'num muted' }, `${s.valid_laps}/${s.lap_count}`));
    tr.onclick = (e) => { if (!(e.target as HTMLElement).closest('a')) location.hash = `#/sessions/${s.key}`; };
    t.append(tr);
  }
  return card('hm-recent', 'Recent sessions', more('#/sessions', 'All sessions'), t);
}

function quickLinks(): HTMLElement {
  const q = (href: string, label: string, sub: string, key = '') =>
    el('a', { class: 'hm-quick', href }, el('b', {}, label), el('span', { class: 'muted' }, sub), key ? el('span', { class: 'hm-k' }, el('kbd', {}, 'g'), el('kbd', {}, key)) : '');
  return el('nav', { class: 'hm-quicks', 'aria-label': 'Quick links' },
    q('#/dash', 'Dashboard', 'full-screen dash', 'd'),
    q('#/pitwall', 'Pit wall', 'timing, engineer, plan', 'p'),
    q('#/phone', 'Phone', 'on the wheel'),
    q('#/laps', 'Laps', 'pick two to compare', 'l'),
    q('#/sessions', 'Sessions', 'debriefs and corners', 's'),
    q('#/progress', 'Progress', 'PB over time', 'o'));
}

export async function showHome(app: HTMLElement): Promise<void> {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading…'));
  const tz = -new Date().getTimezoneOffset();
  const [sessions, live, cands, weekly, health] = await Promise.all([
    listSessions().catch(() => null),
    getJson<LivePlan>('/api/plan').catch(() => null),
    getJson<Candidates>('/api/plan/candidates').catch(() => null),
    getJson<Weekly>(`/api/weekly?tz=${tz}`).catch(() => null),
    fetch('/api/health').then((r) => (r.ok ? r.json() : null)).then(parseHealth).catch(() => null),
  ]);
  if (!isHome(location.hash)) return; // left while loading
  if (sessions == null) {
    app.replaceChildren(el('p', { class: 'error' }, 'Could not reach the laptrace server.'));
    return;
  }
  const last = pickLastSession(sessions);
  const [detail, sim] = await Promise.all([
    last ? getSession(last.key).catch(() => null) : null,
    last?.best_lap_id != null ? simSummary(last.best_lap_id).catch(() => null) : null,
  ]);
  if (!isHome(location.hash)) return;
  const greeting = new Date().getHours() < 12 ? 'Good morning' : new Date().getHours() < 18 ? 'Good afternoon' : 'Good evening';
  app.replaceChildren(
    launchLink('home'),
    pageHead({ title: greeting, sub: last ? `Last drove ${where(last)}, ${ago(last.end_ms)}.` : 'Nothing driven yet.', actions: [el('a', { class: 'btn ghost', href: '#/laps' }, 'All laps')] }),
    homeChallenge(), // #166
    el('div', { class: 'hm-grid' },
      lastSessionCard(last, detail, sim),
      planCard(nextItems(live, cands)),
      weekStrip(weekly),
      healthCard(health),
      recentCard(sessions)),
    homeRatings(),
    homeMastery(),
    homeAchievements(),
    quickLinks(),
  );
}

