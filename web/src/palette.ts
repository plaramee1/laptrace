// Quick-jump search (#223): Cmd/Ctrl-K or the header button opens a palette
// that fuzzy-searches pages, tracks, cars, car/track combos, recent sessions
// and laps, and a few actions (arm the RL driver, launch EVO, pause or resume
// recording). Keyboard first: type, arrows, Enter, Esc. What you picked
// before comes first (kept in localStorage).
//
// Actions call the same endpoints as their pages and ask first where skipping
// the page would skip a choice (arming, launching):
//   POST /api/mldrive/arm, /api/mldrive/stop   (mldrive.ts)
//   GET/POST /api/evo/launch                    (evomods.ts; refused while EVO runs)
//   GET/PUT /api/recording                      (recording.ts, the pit wall REC chip)

import './palette.css';
import { fmtLap, pretty, type Lap } from './api';
import { FILTER_KEY } from './filters';
import { NAV } from './nav';
import { progressHash } from './progress';
import { trackHash, trackName, type TrackRef } from './trackpage';
import { inPits } from './mlpitout';
import { loadFeatures } from './realdriver'; // RL driver actions only with real-car driving on (#259)

export type Kind = 'page' | 'action' | 'track' | 'combo' | 'car' | 'session' | 'lap';

export interface Item {
  /** Stable across loads: what "recent" remembers. */
  id: string;
  kind: Kind;
  label: string;
  /** Second line, also searched. */
  note?: string;
  /** Extra words that match but are not shown. */
  keywords?: string;
  /** A hash or path to go to, or an action to run. */
  href?: string;
  run?: () => Promise<string | void>;
}

export const KIND_LABEL: Record<Kind, string> = {
  page: 'Page', action: 'Action', track: 'Track', combo: 'Car + track', car: 'Car', session: 'Session', lap: 'Lap',
};
const KIND_ORDER: Kind[] = ['page', 'action', 'track', 'combo', 'car', 'session', 'lap'];
/** With nothing typed, the few actions come before the long list of pages. */
const EMPTY_ORDER: Kind[] = ['action', 'page', 'track', 'combo', 'car', 'session', 'lap'];

// ------------------------------------------------------------------ fuzzy (tested)

const isBoundary = (s: string, i: number) => i === 0 || /[\s·_\-/:@(]/.test(s[i - 1]);

/** Score one query word against text: null when its letters are not all there in order. */
export function scoreWord(word: string, text: string): number | null {
  const w = word.toLowerCase(), t = text.toLowerCase();
  if (!w) return 0;
  // A plain substring beats any scattered match; at a word start, more so.
  const at = t.indexOf(w);
  if (at >= 0) {
    let best = at;
    for (let i = at; i >= 0; i = t.indexOf(w, i + 1)) if (isBoundary(t, i)) { best = i; break; }
    return 100 + w.length * 4 + (isBoundary(t, best) ? 40 : 0) + (best === 0 ? 20 : 0) - Math.min(best, 20);
  }
  let score = 0, ti = 0, prev = -2;
  for (const ch of w) {
    const i = t.indexOf(ch, ti);
    if (i < 0) return null;
    score += 1 + (i === prev + 1 ? 5 : 0) + (isBoundary(t, i) ? 8 : 0) - Math.min(i - ti, 5) * 0.5;
    prev = i;
    ti = i + 1;
  }
  return score;
}

/** Score a whole query (space-separated words, each must match somewhere): null = no match. */
export function score(query: string, item: Pick<Item, 'label' | 'note' | 'keywords'>): number | null {
  const words = query.trim().split(/\s+/).filter(Boolean);
  if (!words.length) return 0;
  const hay = [item.label, item.note ?? '', item.keywords ?? ''];
  let total = 0;
  for (const w of words) {
    let best: number | null = null;
    hay.forEach((h, k) => {
      const s = scoreWord(w, h);
      // The label counts most, the note and keywords a bit less.
      if (s != null) best = Math.max(best ?? -Infinity, k === 0 ? s * 1.3 : s);
    });
    if (best == null) return null;
    total += best;
  }
  return total;
}

/** The list to show: with no query, recent picks then actions, pages and the rest; else by score, recent ones lifted. */
export function rank(items: Item[], query: string, recent: string[], limit = 60): Item[] {
  const recentAt = new Map(recent.map((id, i) => [id, i]));
  const kindAt = (k: Kind) => KIND_ORDER.indexOf(k);
  if (!query.trim()) {
    const rec = recent.map((id) => items.find((i) => i.id === id)).filter((i): i is Item => !!i);
    const seen = new Set(rec.map((i) => i.id));
    const rest = items.filter((i) => !seen.has(i.id)).map((it, n) => ({ it, n })).sort((a, b) => EMPTY_ORDER.indexOf(a.it.kind) - EMPTY_ORDER.indexOf(b.it.kind) || a.n - b.n).map((x) => x.it);
    return [...rec, ...rest].slice(0, limit);
  }
  const scored: { it: Item; s: number; n: number }[] = [];
  items.forEach((it, n) => {
    const s = score(query, it);
    if (s == null) return;
    const r = recentAt.get(it.id);
    scored.push({ it, s: s + (r == null ? 0 : 60 - r * 4), n });
  });
  scored.sort((a, b) => b.s - a.s || kindAt(a.it.kind) - kindAt(b.it.kind) || a.n - b.n);
  return scored.slice(0, limit).map((x) => x.it);
}

// ------------------------------------------------------------------ recent picks (tested)

export const RECENT_KEY = 'laptrace.palette.recent';
const RECENT_MAX = 8;

export function pushRecent(list: string[], id: string, max = RECENT_MAX): string[] {
  return [id, ...list.filter((x) => x !== id)].slice(0, max);
}

function loadRecent(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(RECENT_KEY) ?? '[]');
    return Array.isArray(v) ? v.filter((x) => typeof x === 'string') : [];
  } catch {
    return [];
  }
}

// ------------------------------------------------------------------ items (tested)

export interface SessionRef { key: number; game: string; track: string; layout: string; car: string; start_ms: number; lap_count: number; excluded?: boolean }

const when = (ms: number) => new Date(ms).toLocaleString(undefined, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
const gameTag = (g: string) => g.toUpperCase();

/** Every page in the top bar, and Home. */
export function pageItems(): Item[] {
  const out: Item[] = [{ id: 'page:#/', kind: 'page', label: 'Home', href: '#/' }];
  for (const g of NAV) for (const i of g.items) out.push({ id: `page:${i.href}`, kind: 'page', label: i.label, note: i.note ? `${g.label} · ${i.note}` : g.label, href: i.href });
  return out;
}

/** Tracks (from /api/tracks), newest driven first. */
export function trackItems(tracks: TrackRef[]): Item[] {
  return [...tracks].sort((a, b) => b.last_driven - a.last_driven).map((t) => ({
    id: `track:${t.game}|${t.track}|${t.layout}`, kind: 'track', label: trackName(t),
    note: `${gameTag(t.game)} · ${t.laps} lap${t.laps === 1 ? '' : 's'} · ${t.cars} car${t.cars === 1 ? '' : 's'}`,
    keywords: `${t.track} ${t.layout}`, href: trackHash(t),
  }));
}

/** The laps link for one car: the laps page filtered to it. */
export const CAR_HREF = '#/laps';

/** Cars, car/track combos, and the most recent laps, from your own laps (newest first). */
export function lapItems(laps: Lap[], recentLaps = 25): Item[] {
  const mine = laps.filter((l) => l.source === 'player').sort((a, b) => b.recorded_at - a.recorded_at);
  const cars = new Map<string, Lap>(), combos = new Map<string, { l: Lap; n: number }>(), best = new Map<string, Lap>();
  for (const l of mine) {
    if (!cars.has(l.car)) cars.set(l.car, l);
    const k = `${l.game}|${l.track}|${l.layout}|${l.car}`;
    const c = combos.get(k);
    if (c) c.n++; else combos.set(k, { l, n: 1 });
    const b = best.get(k);
    if (l.valid && l.kind === 'timed' && (!b || l.lap_ms < b.lap_ms)) best.set(k, l);
  }
  const out: Item[] = [];
  for (const [car, l] of cars) out.push({ id: `car:${car}`, kind: 'car', label: pretty(car), note: `${gameTag(l.game)} · your laps in it`, keywords: car, href: CAR_HREF });
  for (const [k, { l, n }] of combos) {
    out.push({
      id: `combo:${k}`, kind: 'combo', label: `${pretty(l.car)} @ ${trackName(l)}`,
      note: `${gameTag(l.game)} · ${n} lap${n === 1 ? '' : 's'} · progress`, keywords: `${l.car} ${l.track} ${l.layout}`,
      href: progressHash(l),
    });
  }
  for (const l of mine.filter((x) => x.kind === 'timed').slice(0, recentLaps)) {
    const k = `${l.game}|${l.track}|${l.layout}|${l.car}`;
    const b = best.get(k);
    const href = b && b.id !== l.id ? `#/compare/${b.id}/${l.id}` : `#/compare/ideal/${l.id}`;
    out.push({
      id: `lap:${l.id}`, kind: 'lap', label: `${fmtLap(l.lap_ms)} · ${pretty(l.car)} @ ${trackName(l)}`,
      note: `${when(l.recorded_at)} · lap ${l.lap_number}${l.valid ? '' : ' · invalid'} · ${b && b.id !== l.id ? 'vs your best' : 'vs ideal'}`,
      keywords: `${l.car} ${l.track}`, href,
    });
  }
  return out;
}

/** The most recent sessions. */
export function sessionItems(sessions: SessionRef[], max = 25): Item[] {
  return [...sessions].filter((s) => !s.excluded).sort((a, b) => b.start_ms - a.start_ms).slice(0, max).map((s) => ({
    id: `session:${s.key}`, kind: 'session', label: `${when(s.start_ms)} · ${pretty(s.car)} @ ${trackName(s)}`,
    note: `${gameTag(s.game)} · ${s.lap_count} lap${s.lap_count === 1 ? '' : 's'}`, keywords: `${s.car} ${s.track}`,
    href: `#/sessions/${s.key}`,
  }));
}

// ------------------------------------------------------------------ actions

async function getJson<T>(url: string): Promise<T | null> {
  try {
    const r = await fetch(url);
    return r.ok ? ((await r.json()) as T) : null;
  } catch {
    return null;
  }
}

/** POST/PUT; throws the server's text on failure. */
async function send(url: string, body?: unknown, method = 'POST'): Promise<Response> {
  const r = await fetch(url, {
    method,
    headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
  return r;
}

interface ActionState { recording: { paused: boolean } | null; ml: { phase: 'off' | 'arming' | 'armed' } | null; realDriver: boolean }

/** The actions, worded for the current state. */
export function actionItems(st: ActionState): Item[] {
  const out: Item[] = [];
  if (!st.realDriver) {
    // no RL driver actions: real-car driving is off (#259)
  } else if (st.ml && st.ml.phase !== 'off') {
    out.push({ id: 'action:ml-stop', kind: 'action', label: 'Stop RL driver', note: 'The switch off now', keywords: 'ml ai disarm', run: async () => { await send('/api/mldrive/stop'); return 'RL driver stopped.'; } });
  } else {
    out.push({
      id: 'action:ml-arm', kind: 'action', label: 'Arm RL driver', note: '2 min, default model · asks first', keywords: 'ml ai drive policy',
      run: async () => {
        const live = await getJson<Parameters<typeof inPits>[0]>('/api/live');
        const pits = inPits(live);
        if (!confirm(`Arm the RL driver for 2 min with the default model${pits ? ', starting from the pits' : ''}?\n\nClick into the game within 5 s after this.`)) return;
        await send('/api/mldrive/arm', { max_s: 120, model: null, pit_start: pits });
        location.hash = '#/ml-driver';
        return 'Arming… click into the game.';
      },
    });
  }
  out.push({
    id: 'action:evo-launch', kind: 'action', label: 'Launch EVO', note: 'With its last choices · asks first', keywords: 'start game steam assetto corsa evo',
    run: async () => {
      const s = await getJson<{ running: boolean }>('/api/evo/launch');
      if (s?.running) return 'EVO is already running.';
      const busy = await getJson<{ busy: boolean; name: string | null }>('/api/rig/busy');
      if (busy?.busy) return `${busy.name ?? 'Another game'} is running. Close it first.`;
      if (!confirm('Start AC EVO through Steam with the car, track and session it had last time?\n\nTo change them, use the Launch page.')) return;
      await send('/api/evo/launch');
      location.hash = '#/evo/launch';
      return 'Steam asked to start EVO.';
    },
  });
  if (st.recording) {
    const paused = st.recording.paused;
    out.push({
      id: 'action:recording', kind: 'action', label: paused ? 'Resume recording' : 'Pause recording',
      note: paused ? 'Laps are not being saved' : 'Laps are being saved; live data keeps flowing', keywords: 'rec start stop record laps',
      run: async () => {
        const r = (await (await send('/api/recording', { paused: !paused }, 'PUT')).json()) as { paused: boolean };
        return r.paused ? 'Recording paused.' : 'Recording resumed.';
      },
    });
  }
  return out;
}

async function loadItems(): Promise<Item[]> {
  const realDriver = (await loadFeatures()).real_driver;
  const [tracks, laps, sessions, recording, ml] = await Promise.all([
    getJson<TrackRef[]>('/api/tracks'),
    getJson<Lap[]>('/api/laps?limit=1000'),
    getJson<SessionRef[]>('/api/sessions'),
    getJson<{ paused: boolean }>('/api/recording'),
    realDriver ? getJson<{ phase: 'off' | 'arming' | 'armed' }>('/api/mldrive') : null,
  ]);
  return [
    ...pageItems(),
    ...actionItems({ recording, ml, realDriver }),
    ...trackItems(tracks ?? []),
    ...lapItems(laps ?? []),
    ...sessionItems(sessions ?? []),
  ];
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const isMac = () => typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

/** True for Cmd-K or Ctrl-K (either works anywhere). */
export function isPaletteKey(e: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>): boolean {
  return e.key.toLowerCase() === 'k' && (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey;
}

/** The header button, the overlay and the Cmd/Ctrl-K key. */
export function mountPalette(host: HTMLElement | null): void {
  if (!host) return;
  const btn = el('button', { class: 'pal-btn', type: 'button', title: `Search pages, tracks, cars, laps and actions (${isMac() ? '⌘' : 'Ctrl-'}K)`, 'aria-label': 'Search' },
    el('span', { class: 'pal-btn-icon', 'aria-hidden': 'true' }, '⌕'), el('span', { class: 'pal-btn-text' }, 'Search'), el('kbd', {}, isMac() ? '⌘K' : 'Ctrl K'));
  host.prepend(btn);

  const input = el('input', { class: 'pal-input', type: 'text', placeholder: 'Jump to a page, track, car, lap… or run an action', 'aria-label': 'Search', autocomplete: 'off', spellcheck: 'false', role: 'combobox', 'aria-controls': 'pal-list', 'aria-expanded': 'true' });
  const list = el('ul', { class: 'pal-list', id: 'pal-list', role: 'listbox' });
  const foot = el('div', { class: 'pal-foot' }, el('span', {}, el('kbd', {}, '↑'), el('kbd', {}, '↓'), ' move'), el('span', {}, el('kbd', {}, '↵'), ' open'), el('span', {}, el('kbd', {}, 'Esc'), ' close'));
  const box = el('div', { class: 'pal-box', role: 'dialog', 'aria-label': 'Quick jump' }, input, list, foot);
  const ov = el('div', { class: 'pal-overlay', hidden: '' }, box);
  const toast = el('div', { class: 'pal-toast', role: 'status', hidden: '' });
  document.body.append(ov, toast);

  let items: Item[] = [];
  let shown: Item[] = [];
  let sel = 0;
  let recent = loadRecent();
  let toastTimer = 0;
  let back: HTMLElement | null = null;

  const say = (t: string, bad = false) => {
    toast.textContent = t;
    toast.className = bad ? 'pal-toast bad' : 'pal-toast';
    toast.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => { toast.hidden = true; }, bad ? 6000 : 3000);
  };

  const draw = () => {
    shown = rank(items, input.value, recent);
    sel = Math.min(sel, Math.max(0, shown.length - 1));
    const recentSet = new Set(recent);
    const noQuery = !input.value.trim();
    list.replaceChildren(...shown.map((it, i) => {
      const li = el('li', { class: `pal-item${i === sel ? ' sel' : ''}`, role: 'option', id: `pal-o${i}`, 'aria-selected': String(i === sel) },
        el('span', { class: 'pal-label' }, it.label),
        it.note ? el('span', { class: 'pal-note' }, it.note) : '',
        el('span', { class: `pal-kind k-${it.kind}` }, noQuery && recentSet.has(it.id) ? 'Recent' : KIND_LABEL[it.kind]));
      li.addEventListener('mousemove', () => { if (sel !== i) { sel = i; mark(); } });
      li.addEventListener('click', () => void pick(it));
      return li;
    }));
    if (!shown.length) list.append(el('li', { class: 'pal-empty' }, items.length ? 'Nothing matches.' : 'Loading…'));
    input.setAttribute('aria-activedescendant', shown.length ? `pal-o${sel}` : '');
  };
  const mark = () => {
    list.querySelectorAll('.pal-item').forEach((li, i) => { li.classList.toggle('sel', i === sel); li.setAttribute('aria-selected', String(i === sel)); });
    input.setAttribute('aria-activedescendant', `pal-o${sel}`);
    list.querySelector('.pal-item.sel')?.scrollIntoView({ block: 'nearest' });
  };

  const close = () => {
    if (ov.hidden) return;
    ov.hidden = true;
    back?.focus?.();
  };
  const open = () => {
    if (!ov.hidden) { input.select(); return; }
    back = document.activeElement as HTMLElement | null;
    ov.hidden = false;
    input.value = '';
    sel = 0;
    recent = loadRecent();
    draw();
    input.focus();
    void loadItems().then((x) => { items = x; if (!ov.hidden) draw(); });
  };

  const pick = async (it: Item) => {
    recent = pushRecent(recent, it.id);
    try { localStorage.setItem(RECENT_KEY, JSON.stringify(recent)); } catch { /* private mode */ }
    close();
    if (it.kind === 'car') {
      // The laps page, filtered to this car (keeps the rest of the filter).
      try {
        const f = JSON.parse(localStorage.getItem(FILTER_KEY) ?? '{}');
        localStorage.setItem(FILTER_KEY, JSON.stringify({ ...f, car: it.id.slice(4), track: '' }));
      } catch { /* ignore */ }
      if (location.hash.startsWith('#/laps')) window.dispatchEvent(new HashChangeEvent('hashchange'));
    }
    if (it.href) {
      if (!it.href.startsWith('#')) location.href = it.href;
      else location.hash = it.href;
      return;
    }
    if (it.run) {
      try {
        const msg = await it.run();
        if (msg) say(msg);
      } catch (e) {
        say(String((e as Error).message ?? e), true);
      }
    }
  };

  btn.addEventListener('click', open);
  ov.addEventListener('mousedown', (e) => { if (e.target === ov) close(); });
  input.addEventListener('input', () => { sel = 0; draw(); list.scrollTop = 0; });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || (e.ctrlKey && (e.key === 'n' || e.key === 'p'))) {
      e.preventDefault();
      if (!shown.length) return;
      const down = e.key === 'ArrowDown' || e.key === 'n';
      sel = (sel + (down ? 1 : shown.length - 1)) % shown.length;
      mark();
    } else if (e.key === 'PageDown' || e.key === 'PageUp') {
      e.preventDefault();
      sel = Math.max(0, Math.min(shown.length - 1, sel + (e.key === 'PageDown' ? 8 : -8)));
      mark();
    } else if (e.key === 'Enter') {
      e.preventDefault();
      if (shown[sel]) void pick(shown[sel]);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      close();
    } else if (e.key === 'Tab') {
      e.preventDefault(); // keep focus in the palette
    }
  });
  // Capture phase, so pages with their own key handlers do not see Cmd-K first.
  window.addEventListener('keydown', (e) => {
    if (!isPaletteKey(e)) return;
    e.preventDefault();
    e.stopPropagation();
    if (ov.hidden) open(); else close();
  }, true);
}
