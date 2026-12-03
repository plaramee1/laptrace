// Launch from the phone (#149): #/launch, one thumb. Continue and Favourites
// as tiles, one big Drive button, then how far the launch is. The same three
// calls as Launch EVO (#/evo/launch): prepare, launch, remember; auto-start
// runs on the server if it is on. Reached in one tap from home and from #/phone.

import './phonelaunch.css';
import { changes, hasChanges, step, type LaunchStatus, type LiveLite, type Mode, type Pick } from './evomods';
import { current, mismatches, statusLine, strip, usedLine, type AutoProgress, type AutoView } from './evoauto';
import { comboFromPick, comboLines, loadStars, onStars, pickFromCombo, rememberLaunch, stars, type Combo, type Stars } from './stars';
import { pageHead } from './pagehead';

export const LAUNCH_HASH = '#/launch';

// ------------------------------------------------------------------ logic (tested)

export interface Tile { key: string; label: string; kind: 'cont' | 'fav' | 'now'; combo: Combo }

/** Continue, then the favourites; with neither, what EVO is on now. */
export function tiles(s: LaunchStatus, st: Stars | null): Tile[] {
  const out: Tile[] = [];
  if (st?.last) out.push({ key: 'last', label: 'Continue', kind: 'cont', combo: st.last });
  for (const f of st?.favourites ?? []) out.push({ key: `fav${f.id}`, label: f.name, kind: 'fav', combo: f.combo });
  if (!out.length) out.push({ key: 'now', label: 'As in EVO', kind: 'now', combo: comboFromPick(s, { mode: firstMode(s) }) });
  return out;
}

function firstMode(s: LaunchStatus): Mode {
  return s.last_mode ?? 'practice';
}

export interface Plan {
  /** Body for POST /api/evo/prepare; null: EVO is already on it, or its save is left alone. */
  prepare: Pick | null;
  /** What will be driven, for the summary and for Continue. */
  combo: Combo;
  /** What the tile asked for that EVO cannot take. */
  notes: string[];
}

/** A tile turned into the launch calls, against EVO's saves as they are now. */
export function plan(s: LaunchStatus, c: Combo): Plan {
  const r = pickFromCombo(s, { mode: firstMode(s) }, c);
  const m = s.modes.find((x) => x.mode === r.pick.mode);
  if (m && !m.byte_exact) {
    return {
      prepare: null,
      combo: comboFromPick(s, { mode: firstMode(s) }),
      notes: ["EVO's save can't be changed safely, so EVO opens on its last choice."],
    };
  }
  return { prepare: hasChanges(s, r.pick) ? changes(s, r.pick) : null, combo: comboFromPick(s, r.pick), notes: r.notes };
}

const RECENT_MS = 10 * 60_000;

/** A launch or a session is going on: show its progress. */
export function active(s: LaunchStatus, p: AutoProgress | null, now: number): boolean {
  return s.running || (s.launched_at != null && now - s.launched_at < RECENT_MS) || (!!p && !p.finished);
}

/** The Drive button: its text and whether it can be pressed. */
export function driveButton(s: LaunchStatus, live: LiveLite | null, pressedAt: number | null, now: number): { text: string; ok: boolean } {
  const st = step(null, s.running, live);
  if (st === 'session') return { text: 'In session', ok: false };
  if (s.running || st === 'bridge') return { text: 'EVO is running', ok: false };
  if (pressedAt != null && now - pressedAt < 60_000) return { text: 'Starting EVO…', ok: false };
  if (live?.connected) return { text: `${(live.game ?? 'A game').toUpperCase()} is running`, ok: false };
  return { text: 'Drive', ok: true };
}

export interface Calls {
  status: () => Promise<LaunchStatus>;
  post: <T>(url: string, body?: unknown) => Promise<T>;
  remember: (c: Combo) => unknown;
}

/** Drive: fresh saves, prepare only if something changes, launch, remember for Continue. */
export async function drive(c: Combo, api: Calls): Promise<{ status: LaunchStatus; notes: string[]; combo: Combo }> {
  const s = await api.status(); // the page may have been open since yesterday
  if (s.running) throw new Error('EVO is already running.');
  const p = plan(s, c);
  if (p.prepare) await api.post('/api/evo/prepare', p.prepare);
  const l = await api.post<{ launched_at: number }>('/api/evo/launch');
  void api.remember(p.combo);
  return { status: { ...s, launched_at: l.launched_at }, notes: p.notes, combo: p.combo };
}

// ------------------------------------------------------------------ page

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url, { cache: 'no-store' });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
  return r.json();
}

async function post<T>(url: string, body?: unknown): Promise<T> {
  const r = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
  return r.json();
}

const api: Calls = { status: () => getJson<LaunchStatus>('/api/evo/launch'), post, remember: rememberLaunch };

/** The way in: a big button on home (shown on a phone), a pill on #/phone (shown until the game runs). */
export function launchLink(cls: 'home' | 'phone'): HTMLElement {
  return el('a', { class: `pl-link ${cls}`, href: LAUNCH_HASH }, el('b', {}, 'Launch EVO'), el('span', {}, 'Continue or a favourite'));
}

export function showPhoneLaunch(app: HTMLElement): () => void {
  let s: LaunchStatus | null = null;
  let auto: AutoView | null = null;
  let live: LiveLite | null = null;
  let picked: string | null = null;
  let pressedAt: number | null = null;
  /** What this page launched. */
  let sent: Combo | null = null;
  let busy = false;
  let error = '';
  let notes: string[] = [];
  let gone = false;
  let timer = 0;
  let ticks = 0;

  app.replaceChildren(el('p', { class: 'muted' }, "Reading EVO's saves…"));

  const autoLine = el('div', { class: 'pl-auto' });
  const head = pageHead({ title: 'Drive', sub: [autoLine], actions: [el('a', { class: 'btn ghost', href: '#/evo/launch' }, 'All cars')] });
  const list = el('div', { class: 'pl-tiles' });
  const summary = el('div', { class: 'pl-sum' });
  const warn = el('div', { class: 'pl-warn' });
  const msg = el('p', { class: 'pl-error', role: 'alert' });
  const button = el('button', { class: 'pl-drive', type: 'button' });
  // made once, so a redraw between touch and click never loses the tap
  const steps = el('ol', { class: 'pl-steps' });
  const facts = el('div', { class: 'pl-facts', 'aria-live': 'polite' });
  const stop = el('button', { class: 'btn ghost', type: 'button' }, 'Stop auto-start');
  const dash = el('a', { class: 'btn', href: '#/phone' }, 'Phone dash');
  const progress = el('section', { class: 'pl-progress' }, steps, facts, el('div', { class: 'pl-actions' }, stop, dash));
  const page = el('div', { class: 'pl' }, head, progress, list, el('div', { class: 'pl-bar' }, warn, summary, msg, button));

  const chosen = (): Tile | null => {
    if (!s) return null;
    const t = tiles(s, stars());
    return t.find((x) => x.key === picked) ?? t[0];
  };

  const drawTiles = () => {
    if (!s) return;
    const st = s, on = chosen()!.key;
    const car = (c: Combo) => st.cars.find((x) => (c.car_id ? x.id === c.car_id : x.guid === c.car));
    list.replaceChildren(...tiles(st, stars()).map((t) => {
      const l = comboLines(st, t.combo);
      const img = car(t.combo)?.image;
      const b = el('button', { type: 'button', class: `pl-tile ${t.kind}${t.key === on ? ' on' : ''}`, 'aria-pressed': String(t.key === on) },
        img ? el('img', { src: img, alt: '' }) : el('span', { class: 'pl-noimg' }),
        el('span', { class: 'pl-text' },
          el('span', { class: 'pl-k' }, t.label),
          el('span', { class: 'pl-car' }, l.car),
          el('span', { class: 'pl-track' }, l.track),
          l.rest ? el('span', { class: 'pl-rest' }, l.rest) : ''));
      b.onclick = () => { picked = t.key; error = ''; notes = []; draw(); };
      return b;
    }));
  };

  const drawLive = () => {
    if (!s) return;
    const now = Date.now();
    const p = auto ? current(auto.progress, s.launched_at) : null;
    const on = active(s, p, now);
    const going = !!p && !p.finished;
    autoLine.textContent = auto ? (auto.config.enabled ? 'Auto-start is on.' : 'Auto-start is off: press Drive, then Start in EVO.') : '';
    progress.hidden = !on;
    if (on) {
      steps.replaceChildren(...strip(p, !!auto?.config.enabled, s.launched_at, s.running, live).map((c) => el('li', { class: c.state }, c.label)));
      const kids: HTMLElement[] = [];
      const line = statusLine(p);
      if (line) kids.push(el('p', { class: p?.stopped ? 'stopped' : '' }, line));
      if (p?.used) kids.push(el('p', { class: 'used' }, el('span', { class: 'muted' }, 'EVO used: '), usedLine(p.used)));
      for (const m of p?.used ? mismatches(p.checks) : []) kids.push(el('p', { class: 'stopped' }, m));
      for (const n of [...notes, ...(p?.notes ?? [])]) kids.push(el('p', { class: 'muted' }, n));
      facts.replaceChildren(...kids);
      stop.hidden = !(going && p!.auto);
    }
    const pl = plan(s, chosen()!.combo);
    const d = driveButton(s, live, pressedAt ?? s.launched_at, now);
    page.classList.toggle('launching', on && !d.ok);
    // once launched, what was launched; started elsewhere, the tile picked here says nothing about it
    const l = comboLines(s, !d.ok && sent ? sent : pl.combo);
    summary.hidden = !d.ok && !sent;
    summary.replaceChildren(el('b', {}, `${l.car} · ${l.track}`), el('span', {}, l.rest));
    warn.replaceChildren(...(d.ok ? [...pl.notes, ...(s.car_note ? [s.car_note] : [])] : []).map((n) => el('p', {}, n)));
    msg.textContent = error;
    button.textContent = busy ? 'Starting EVO…' : d.text;
    button.disabled = busy || !d.ok;
  };

  const draw = () => { drawTiles(); drawLive(); };

  const readStatus = async () => { s = await api.status(); };
  const readLive = async () => {
    const [l, a] = await Promise.all([
      getJson<LiveLite>('/api/live').catch(() => null),
      getJson<AutoView>('/api/evo/autostart').catch(() => auto),
    ]);
    live = l;
    auto = a;
  };

  const watch = () => {
    clearTimeout(timer);
    if (gone || !s || document.hidden) return;
    if (!active(s, auto?.progress ?? null, Date.now()) && !live?.connected) return;
    timer = window.setTimeout(async () => {
      await readLive();
      // is EVO still open? Not asked while driving
      if (s && ++ticks % 5 === 0 && step(s.launched_at, s.running, live) !== 'session') await readStatus().catch(() => {});
      if (gone) return;
      drawLive();
      watch();
    }, 2000);
  };

  const refresh = async () => {
    try {
      await Promise.all([readStatus(), readLive(), loadStars(true)]);
      if (gone) return;
      if (!page.isConnected) app.replaceChildren(page);
      draw();
      watch();
    } catch (e) {
      if (!gone && !page.isConnected) app.replaceChildren(el('p', { class: 'error' }, `Could not read EVO's saves (${(e as Error).message}).`));
    }
  };

  button.onclick = async () => {
    const t = chosen();
    if (!t || busy) return;
    busy = true;
    error = '';
    notes = [];
    drawLive();
    try {
      const r = await drive(t.combo, api);
      s = r.status;
      notes = r.notes;
      sent = r.combo;
      pressedAt = Date.now();
      picked = null; // it is Continue now
      await readLive();
    } catch (e) {
      error = (e as Error).message;
      await readStatus().catch(() => {});
    }
    busy = false;
    if (gone) return;
    draw();
    if (!error) window.scrollTo(0, 0);
    watch();
  };
  stop.onclick = async () => {
    try { auto = await post<AutoView>('/api/evo/autostart/stop'); } catch { /* the next poll shows it */ }
    if (!gone) drawLive();
  };

  const offStars = onStars(() => { if (!gone && page.isConnected) draw(); });
  // the phone sleeps in a pocket: catch up at once when it wakes
  const onVisible = () => { if (document.hidden) clearTimeout(timer); else void refresh(); };
  document.addEventListener('visibilitychange', onVisible);
  void refresh();
  return () => {
    gone = true;
    clearTimeout(timer);
    offStars();
    document.removeEventListener('visibilitychange', onVisible);
  };
}
