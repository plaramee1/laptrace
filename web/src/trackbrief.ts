// New-track brief (#345): before the first laps of a car/track combo, one page
// from what laptrace already has (crates/server/src/trackbrief.rs): corners,
// where to brake and the speed to carry, where time usually goes, and the
// track's character. Shown on the launchers when the picked combo has no laps,
// on the pit wall and the dash before the first lap, and linked from the track
// page (#/brief/<game>/<track>/<layout>/<car>) always.

import './trackbrief.css';
import { fmtLap, pretty } from './api';
import { nameCorners, namesFor } from './cornernames';
import { pageHead } from './pagehead';

export interface Who { game: string; track: string; layout: string; car: string }
export interface BriefCorner {
  n: number; apex: number; dir: 'L' | 'R' | ''; note?: string;
  brake_m: number | null; entry_kmh: number; min_kmh: number; heavy: boolean;
  name?: string;
}
export interface Brief extends Who {
  has_laps: boolean;
  source: 'ai' | 'sim' | 'stage' | '';
  from: string;
  other_car?: string;
  ref_ms: number | null;
  length_m: number; top_kmh: number; flat: number | null; heavy_stops: number;
  corners: BriefCorner[];
  hardest: number[];
  missing?: string;
}

// ------------------------------------------------------------------ pure (tested)

export function briefQuery(w: Who): string {
  return new URLSearchParams({ game: w.game, track: w.track, layout: w.layout, car: w.car }).toString();
}

export function briefHash(w: Who): string {
  return `#/brief/${[w.game, w.track, w.layout, w.car].map(encodeURIComponent).join('/')}`;
}

export function parseBriefHash(hash: string): Who | null {
  const m = hash.match(/^#\/brief\/([^/]+)\/([^/]+)\/([^/]*)\/([^/]+)$/);
  if (!m) return null;
  const [game, track, layout, car] = m.slice(1).map(decodeURIComponent);
  return { game, track, layout, car };
}

/** The launcher and pit wall show it only for a combo with no laps, and only when there is something to show. */
export function shouldShow(b: Brief | null): b is Brief {
  return !!b && !b.has_laps && b.source !== '' && b.corners.length > 0;
}

/** Real corner names where laptrace knows them (circuits only). */
export function withNames(b: Brief): Brief {
  if (b.source === 'stage') return b;
  return { ...b, corners: nameCorners(b.corners, namesFor(b.track, b.layout)) };
}

export function cornerLabel(b: Pick<Brief, 'source'>, c: BriefCorner): string {
  if (b.source === 'stage') return `#${c.n} ${c.note ?? ''}`.trim();
  return c.name ? `T${c.n} ${c.name}` : `T${c.n}`;
}

/** "3.6 km · 14 corners · 4 heavy stops · top 262 km/h · 58 % flat out". */
export function characterLine(b: Brief): string {
  const parts = [
    `${(b.length_m / 1000).toFixed(1)} km`,
    `${b.corners.length} corner${b.corners.length === 1 ? '' : 's'}`,
    `${b.heavy_stops} heavy stop${b.heavy_stops === 1 ? '' : 's'}`,
  ];
  if (b.top_kmh > 0) parts.push(`top ${Math.round(b.top_kmh)} km/h`);
  if (b.flat != null) parts.push(`${Math.round(b.flat * 100)} % flat out`);
  return parts.join(' · ');
}

/** "brake 120 m before, 80 km/h" for one corner. */
export function cornerTarget(c: BriefCorner): string {
  const brake = c.brake_m != null ? `brake ${Math.round(c.brake_m)} m before, ` : '';
  return `${brake}${Math.round(c.min_kmh)} km/h`;
}

/** The corners where time usually goes, with their targets. */
export function hardestItems(b: Brief): { label: string; target: string; drop: number }[] {
  return b.hardest.flatMap((n) => {
    const c = b.corners.find((x) => x.n === n);
    return c ? [{ label: cornerLabel(b, c), target: cornerTarget(c), drop: Math.round(c.entry_kmh - c.min_kmh) }] : [];
  });
}

/** Where the numbers come from, and a warning for the simulated lap. */
export function sourceLine(b: Brief): { text: string; warn: boolean } {
  return { text: b.from, warn: b.source === 'sim' || !!b.other_car };
}

/** The dash's one line: "New track · 3.6 km · 4 heavy stops · watch T1, T5". */
export function dashLine(b: Brief): string {
  const watch = b.hardest.length ? ` · watch ${b.hardest.map((n) => (b.source === 'stage' ? `#${n}` : `T${n}`)).join(', ')}` : '';
  return `New ${b.source === 'stage' ? 'stage' : 'track'} · ${(b.length_m / 1000).toFixed(1)} km · ${b.heavy_stops} heavy stop${b.heavy_stops === 1 ? '' : 's'}${watch}${b.source === 'sim' ? ' · sim lap' : ''}`;
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json() as Promise<T>;
}

export const fetchBrief = (w: Who) => getJson<Brief>(`/api/trackbrief?${briefQuery(w)}`);
export const fetchLiveBrief = () => getJson<Brief | null>('/api/trackbrief/live');

function cornerTable(b: Brief): HTMLElement {
  const hard = new Set(b.hardest);
  const head = el('tr', {}, el('th', {}, 'Corner'), el('th', {}, 'Brake'), el('th', {}, 'In'), el('th', {}, 'Min'));
  const rows = b.corners.map((c) => el('tr', { class: `${hard.has(c.n) ? 'tb-hard' : ''}${c.heavy ? ' tb-heavy' : ''}` },
    el('td', {}, cornerLabel(b, c), c.dir && b.source !== 'stage' ? el('span', { class: 'tb-dir' }, ` ${c.dir}`) : ''),
    el('td', {}, c.brake_m != null ? `${Math.round(c.brake_m)} m` : '—'),
    el('td', {}, `${Math.round(c.entry_kmh)}`),
    el('td', {}, el('b', {}, `${Math.round(c.min_kmh)}`))));
  return el('table', { class: 'tb-table' }, el('thead', {}, head), el('tbody', {}, ...rows));
}

/** The brief itself. `compact`: the hardest corners only, the full list folded away. */
export function renderBrief(b0: Brief, opts: { compact?: boolean; link?: boolean } = {}): HTMLElement {
  const b = withNames(b0);
  if (!b.source) return el('div', { class: 'tb' }, el('p', { class: 'hint' }, b.missing ?? 'Nothing to build a brief from yet.'));
  const src = sourceLine(b);
  const hard = hardestItems(b);
  const kids: (Node | string)[] = [
    el('p', { class: 'tb-char' }, characterLine(b)),
    el('p', { class: `tb-from${src.warn ? ' tb-warn' : ''}` }, src.text),
  ];
  if (hard.length) {
    kids.push(el('div', { class: 'tb-hardest' },
      el('span', { class: 'tb-l' }, 'Time goes at'),
      ...hard.map((h) => el('span', { class: 'tb-chip', title: `${h.drop} km/h off` }, el('b', {}, h.label), ' ', h.target))));
  }
  const table = cornerTable(b);
  if (opts.compact) kids.push(el('details', { class: 'tb-all' }, el('summary', {}, `All ${b.corners.length} corners`), table));
  else kids.push(table, el('p', { class: 'hint' }, 'Brake: metres before the apex. In: speed when braking starts. Min: the slowest through the corner, km/h.'));
  if (opts.link) kids.push(el('a', { href: briefHash(b), class: 'tb-link' }, 'Full brief'));
  return el('div', { class: 'tb' }, ...kids);
}

/** The launchers' row: shown only for a combo with no laps. */
export function briefPanel(): { box: HTMLElement; show: (w: Who | null) => void } {
  const body = el('div', { class: 'tb-body' });
  const box = el('div', { class: 'focus-row tb-row' }, el('span', { class: 'focus-l' }, 'New track'), body);
  box.hidden = true;
  let key = '';
  return {
    box,
    show: (w) => {
      const k = w ? briefQuery(w) : '';
      if (k === key) return;
      key = k;
      box.hidden = true;
      if (!w) return;
      fetchBrief(w).then((b) => {
        if (key !== k) return;
        box.hidden = !shouldShow(b);
        if (shouldShow(b)) body.replaceChildren(renderBrief(b, { compact: true, link: true }));
      }).catch(() => { if (key === k) box.hidden = true; });
    },
  };
}

const POLL_MS = 15_000;

/** Poll the live combo's brief; `draw(null)` once it has laps or nothing is driven. */
function pollLive(draw: (b: Brief | null) => void): () => void {
  let stopped = false;
  let timer: number | undefined;
  const tick = async () => {
    try { const b = await fetchLiveBrief(); if (!stopped) draw(shouldShow(b) ? b : null); } catch { /* keep the last */ }
    if (!stopped) timer = window.setTimeout(tick, POLL_MS);
  };
  void tick();
  return () => { stopped = true; window.clearTimeout(timer); };
}

/** Pit wall: a card under the header before the first lap of a new combo. */
export function mountTrackBrief(board: HTMLElement): () => void {
  const card = el('section', { class: 'pw-trackbrief' });
  card.hidden = true;
  const after = board.querySelector('.pw-head');
  if (after) after.after(card); else board.prepend(card);
  let last = '';
  const stop = pollLive((b) => {
    const k = b ? JSON.stringify(b) : '';
    if (k === last) return;
    last = k;
    card.hidden = !b;
    if (b) card.replaceChildren(el('div', { class: 'pw-title' }, b.source === 'stage' ? 'New stage brief' : 'New track brief'), renderBrief(b, { compact: true, link: true }));
  });
  return () => { stop(); card.remove(); };
}

/** Dash / phone: one line before the first lap. */
export function mountTrackBriefLine(root: HTMLElement): () => void {
  const line = el('div', { class: 'tb-line' });
  line.hidden = true;
  root.append(line);
  const stop = pollLive((b) => {
    line.hidden = !b;
    line.textContent = b ? dashLine(b) : '';
  });
  return () => { stop(); line.remove(); };
}

/** The track page's card: the brief of any car driven here (kept after laps). */
export function trackBriefCard(t: { game: string; track: string; layout: string; cars: { car: string; last_driven: number }[] }): HTMLElement {
  const cars = [...t.cars].sort((a, b) => b.last_driven - a.last_driven);
  const sel = el('select', { 'aria-label': 'Car' }) as HTMLSelectElement;
  for (const c of cars) sel.append(el('option', { value: c.car }, pretty(c.car)));
  const link = el('a', { class: 'btn ghost tb-open' }, 'New-track brief') as HTMLAnchorElement;
  const set = () => { link.href = briefHash({ game: t.game, track: t.track, layout: t.layout, car: sel.value }); };
  sel.onchange = set;
  set();
  return el('section', { class: 'combo tb-card' }, el('h2', {}, 'Brief ', sel, ' ', link),
    el('p', { class: 'hint' }, 'What a first-time brief says here: corners, brake points and target speeds from the AI lap or the simulated lap.'));
}

/** #/brief/<game>/<track>/<layout>/<car>. */
export async function showTrackBrief(app: HTMLElement): Promise<void> {
  const w = parseBriefHash(location.hash);
  if (!w) return void app.replaceChildren(el('p', { class: 'error' }, 'No car and track in the link.'));
  const title = `${pretty(w.track)}${w.layout ? ' · ' + pretty(w.layout) : ''}`;
  const trackHref = `#/track/${[w.game, w.track, w.layout].map(encodeURIComponent).join('/')}`;
  const head = pageHead({ crumbs: [{ label: 'Tracks', href: '#/track' }, { label: title, href: trackHref }, { label: 'Brief' }], title: `Brief: ${title}`, sub: pretty(w.car) });
  app.replaceChildren(head, el('p', { class: 'muted' }, 'Building the brief…'));
  try {
    const b = await fetchBrief(w);
    const note = b.has_laps ? [el('p', { class: 'hint' }, `You have laps here in this car${b.ref_ms ? `; the brief's lap is ${fmtLap(b.ref_ms)}` : ''}. The launcher and pit wall no longer show it.`)] : [];
    app.replaceChildren(head, el('section', { class: 'combo tb-page' }, renderBrief(b), ...note));
  } catch (e) {
    app.replaceChildren(head, el('p', { class: 'error' }, `Could not build the brief (${(e as Error).message}).`));
  }
}
