// Assetto Corsa in the launcher (#148): the game tabs (EVO / AC) and the AC
// page (#/ac/launch). Pick car, skin, track, session, AI, weather and time;
// Launch writes them into AC's race.ini the way Content Manager does (server:
// crates/server/src/aclaunch.rs) and starts the race through Steam. Same cards,
// stars and Drive panel as the EVO page.

import './aclaunch.css';
import { fmtLap } from './api';
import type { CarStats, LiveLite } from './evomods';
import { acLengthFields, acLengthRequest, acSummary, acTypePicker, hasAi, isAcMode, rememberedTypes, rememberType, type AcMode } from './sessiontypes'; // #143
import { focusPanel } from './focus';
import { briefPanel } from './trackbrief'; // #345
import { compareLink } from './carcompare';
import { pageHead } from './pagehead';
import { takeDrillFill } from './training'; // #307 Training's "Drive it in AC"
import { challenge, launcherCombo, takeFill, tileWhy, watchChallenge } from './challenge';
import { carKey, deleteFavourite, isStarred, loadStars, onStars, saveFavourite, starredFilter, stars, starToggle, trackKey, trackStarred, type Combo, type Stars } from './stars';

export interface AcCar {
  id: string; name: string; brand: string; class: string; year: number | null; power: string; weight: string;
  skin: string; skins: number; stats: CarStats;
}
export interface AcSkin { id: string; name: string; driver: string; country: string; number: string }
export interface AcTrack {
  key: string; id: string; layout: string; name: string; country: string; length_m: number | null;
  pits: number | null; ai: boolean; preview: boolean; outline: boolean;
}
export interface AcWeather { id: string; name: string; kind: number | null }
export interface AcPick {
  mode: AcMode; car?: string; skin?: string; track?: string; laps?: number; ai?: number; ai_level?: number;
  aggression?: number; start?: number; weather?: string; time?: string; ambient?: number;
  /** #143: race by time (0 = by laps), race weekend practice and qualifying, a lone qualifying. */
  minutes?: number; practice_minutes?: number; qualify_minutes?: number;
}
export interface AcStatus {
  found: boolean; note: string | null; running: boolean; launched_at: number | null;
  cars: AcCar[]; tracks: AcTrack[]; weather: AcWeather[];
  current: { [K in keyof AcPick]: AcPick[K] | null };
  backups: number[];
}

// ------------------------------------------------------------------ logic (tested)

const same = (a: string | null | undefined, b: string | null | undefined) => (a ?? '').toLowerCase() === (b ?? '').toLowerCase();

export const findCar = (s: AcStatus, id: string | null | undefined) => s.cars.find((c) => same(c.id, id));
export const findTrack = (s: AcStatus, key: string | null | undefined) => s.tracks.find((t) => same(t.key, key));

/** AI cars a layout takes: its pit boxes less yours; none without an AI line. */
export function maxAi(t: AcTrack | undefined): number {
  return t?.ai ? Math.max(0, (t.pits ?? 1) - 1) : 0;
}

/** The first pick: the race set up last, in laptrace or Content Manager. */
export function firstPick(s: AcStatus): AcPick {
  const c = s.current;
  const car = findCar(s, c.car);
  const track = findTrack(s, c.track);
  const p: AcPick = { mode: c.mode ?? 'practice' };
  if (car) { p.car = car.id; if (c.skin) p.skin = c.skin; }
  if (track) p.track = track.key;
  for (const k of ['laps', 'ai_level', 'aggression', 'start', 'ambient', 'minutes', 'practice_minutes', 'qualify_minutes'] as const) if (c[k] != null) p[k] = c[k]!;
  // practice leaves no AI cars in the file: not a wish for an empty race
  if (c.ai) p.ai = c.ai;
  const w = s.weather.find((x) => same(x.id, c.weather));
  if (w) p.weather = w.id;
  if (c.time) p.time = c.time;
  return fit(s, p);
}

/** The pick with AI cars and grid place cut to what the track takes. */
export function fit(s: AcStatus, p: AcPick): AcPick {
  const max = maxAi(findTrack(s, p.track));
  const out = { ...p };
  if (out.ai != null) out.ai = Math.max(0, Math.min(out.ai, max));
  if (out.start != null) out.start = Math.max(1, Math.min(out.start, (out.ai ?? Math.min(9, max)) + 1));
  return out;
}

/** AI cars shown and sent for a race: the pick's, else up to 9. */
export const aiOf = (s: AcStatus, p: AcPick) => p.ai ?? Math.min(9, maxAi(findTrack(s, p.track)));

/**
 * What Launch sends. Weather, time and air temperature only when they differ
 * from race.ini, so CM's own numbers stay as they are.
 */
export function request(s: AcStatus, p: AcPick): AcPick {
  const c = s.current;
  const out: AcPick = { mode: p.mode, car: p.car, skin: p.skin, track: p.track };
  if (hasAi(p.mode)) {
    out.ai = aiOf(s, p);
    out.laps = p.laps ?? 5;
    out.ai_level = p.ai_level ?? 90;
    out.aggression = p.aggression ?? 0;
    if (p.mode === 'race') out.start = p.start ?? out.ai + 1;
  }
  Object.assign(out, acLengthRequest(p.mode, p));
  if (p.weather && !same(p.weather, c.weather)) out.weather = p.weather;
  if (p.time && p.time !== c.time) out.time = p.time;
  if (p.ambient != null && p.ambient !== c.ambient) out.ambient = p.ambient;
  return out;
}

export interface AcCarFilter { cls: string; driven: 'all' | 'driven' | 'new'; q: string }

const isDriven = (c: AcCar) => c.stats.laps > 0 || c.stats.races > 0;
const words = (q: string) => q.trim().toLowerCase().split(/\s+/).filter(Boolean);
const matches = (q: string, ...fields: (string | null | undefined)[]) => {
  const hay = fields.join(' ').toLowerCase();
  return words(q).every((w) => hay.includes(w));
};

export function filterAcCars(cars: AcCar[], f: AcCarFilter): AcCar[] {
  return cars.filter((c) => (!f.cls || c.class === f.cls)
    && (f.driven === 'all' || isDriven(c) === (f.driven === 'driven'))
    && matches(f.q, c.name, c.brand, c.id));
}

export function filterAcTracks(tracks: AcTrack[], q: string): AcTrack[] {
  // "spa" is Spa before every track in Spain
  const rank = (t: AcTrack) => (same(t.id, q.trim()) ? 0 : matches(q, t.name, t.id, t.layout) ? 1 : 2);
  const list = tracks.filter((t) => matches(q, t.name, t.id, t.layout, t.country));
  return q.trim() ? list.sort((a, b) => rank(a) - rank(b)) : list;
}

/** Car classes, the biggest first. */
export function acClasses(cars: AcCar[]): [string, number][] {
  const n = new Map<string, number>();
  for (const c of cars) if (c.class) n.set(c.class, (n.get(c.class) ?? 0) + 1);
  return [...n].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
}

export function acCarLine(c: AcCar): string {
  return [c.brand, c.class, c.power, c.weight].filter(Boolean).join(' · ');
}

export function acTrackLine(t: AcTrack): string {
  return [t.country, t.length_m ? `${(t.length_m / 1000).toFixed(2)} km` : '', t.pits ? `${t.pits} pits` : ''].filter(Boolean).join(' · ');
}

/** Laps driven and the best one, per layout key (lower case), over all cars. */
export function trackLaps(cars: AcCar[]): Map<string, { laps: number; best: number }> {
  const m = new Map<string, { laps: number; best: number }>();
  for (const c of cars) {
    for (const b of c.stats.best) {
      const k = `${b.track}|${b.layout}`.toLowerCase();
      const e = m.get(k) ?? { laps: 0, best: 0 };
      e.laps += b.laps;
      if (b.best_ms && (!e.best || b.best_ms < e.best)) e.best = b.best_ms;
      m.set(k, e);
    }
  }
  return m;
}

export const starredAcCars = (s: Stars | null, cars: AcCar[]) => cars.filter((c) => isStarred(s, 'car', carKey('ac', c.id)));
export const starredAcTracks = (s: Stars | null, ts: AcTrack[]) => ts.filter((t) => trackStarred(s, 'ac', t.id, t.layout));

export const carImage = (car: string, skin: string) => `/api/ac/image/car/${encodeURIComponent(car)}/${encodeURIComponent(skin)}`;
export const trackImage = (t: AcTrack, what: 'preview' | 'outline') => `/api/ac/image/track/${encodeURIComponent(t.id)}/${encodeURIComponent(t.layout || '-')}/${what}`;

/** A favourite of AC's: the pick, marked as AC's (EVO's row leaves it out). */
export function toCombo(p: AcPick): Combo {
  return { ...p, game: 'ac' } as unknown as Combo;
}

/** A favourite back as a pick, with a note for what AC no longer has. */
export function fromCombo(s: AcStatus, c: Combo): { pick: AcPick; notes: string[] } {
  const { game: _, ...rest } = c as unknown as AcPick & { game?: string };
  const p: AcPick = { ...rest, mode: isAcMode(rest.mode) ? rest.mode : 'practice' };
  const notes: string[] = [];
  if (p.car && !findCar(s, p.car)) { notes.push(`The car ${p.car} is not in AC any more.`); delete p.car; delete p.skin; }
  if (p.track && !findTrack(s, p.track)) { notes.push(`The track ${p.track.replace('|', ' ').trim()} is not in AC any more.`); delete p.track; }
  if (p.weather && !s.weather.some((w) => same(w.id, p.weather))) delete p.weather;
  return { pick: fit(s, p), notes };
}

export function pickLines(s: AcStatus, p: AcPick): { car: string; track: string; rest: string } {
  const t = findTrack(s, p.track);
  const w = s.weather.find((x) => same(x.id, p.weather));
  return {
    car: findCar(s, p.car)?.name ?? 'No car',
    track: t?.name ?? 'No track',
    rest: [...acSummary(p.mode, p), hasAi(p.mode) ? `${aiOf(s, p)} AI` : '', w?.name ?? '', p.time ?? ''].filter(Boolean).join(' · '),
  };
}

/** Launched → Connected → On track. */
export function acSteps(launchedAt: number | null, running: boolean, live: LiveLite | null): [string, boolean][] {
  const conn = !!live?.connected && live.game === 'ac';
  return [['Launched', launchedAt != null || running || conn], ['Connected', conn], ['On track', conn && live?.graphics?.status === 2]];
}

// ------------------------------------------------------------------ elements

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** EVO / AC / ACC, on top of the launcher pages. */
/** The Drive page's tabs: one per game, and EVO's free roam (#/evo/freeroam). */
export function gameTabs(here: 'evo' | 'freeroam' | 'ac' | 'acc' | 'rally'): HTMLElement {
  const nav = el('nav', { class: 'game-tabs', 'aria-label': 'Game' });
  for (const [id, label, href] of [['evo', 'EVO', '#/evo/launch'], ['freeroam', 'EVO Free roam', '#/evo/freeroam'], ['ac', 'AC', '#/ac/launch'], ['acc', 'ACC', '#/acc/launch'], ['rally', 'AC Rally', '#/rally/launch']]) {
    const a = el('a', { href, class: `game-tab${id === here ? ' on' : ''}` }, label);
    if (id === here) a.setAttribute('aria-current', 'page');
    nav.append(a);
  }
  return nav;
}

async function post<T>(url: string, body?: unknown): Promise<T> {
  const r = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
  return r.json();
}

const fmtTime = (ms: number) => new Date(ms).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });

/** An image that gives way to initials when there is no file. */
function img(src: string | null, alt: string, cls = ''): HTMLElement {
  const none = () => el('span', { class: 'evo-pic-none' }, alt.split(/\s+/).map((w) => w[0]).join('').slice(0, 3));
  if (!src) return none();
  const i = el('img', { src, alt, loading: 'lazy', ...(cls ? { class: cls } : {}) });
  i.onerror = () => (cls ? i.remove() : i.replaceWith(none()));
  return i;
}

function jump(id: string): HTMLElement {
  const b = el('button', { type: 'button', class: 'evo-jump' }, 'choose');
  b.onclick = () => document.getElementById(id)?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  return b;
}

/** Cards shown at first; the rest on request, so 334 pictures do not load at once. */
const PAGE = 60;

function launcher(s0: AcStatus): HTMLElement {
  let s = s0;
  let pick = firstPick(s);
  let tq = '';
  let cf: AcCarFilter = { cls: '', driven: 'all', q: '' };
  let starOnly = { cars: false, tracks: false };
  let shown = { cars: PAGE, tracks: PAGE };
  let skins: { car: string; list: AcSkin[] } | null = null;
  let live: LiveLite | null = null;
  let poll: number | undefined;

  const row = el('section', { class: 'combo-row' });
  const drive = el('section', { class: 'evo-drive' });
  const focus = focusPanel(); // #146
  const brief = briefPanel(); // #345
  const tracksBox = el('section', { class: 'evo-grid-sec', id: 'ac-tracks' });
  const carsBox = el('section', { class: 'evo-grid-sec', id: 'ac-cars' });
  const box = el('div', { class: 'evo-drive-wrap' }, row, drive, tracksBox, carsBox);
  const msg = el('p', { class: 'evo-msg' });
  const say = (t: string, bad = false) => { msg.textContent = t; msg.className = bad ? 'evo-msg error' : 'evo-msg'; };
  const strip = el('div', { class: 'evo-steps' });
  const drawStrip = () => strip.replaceChildren(...acSteps(s.launched_at, s.running, live).map(([t, on]) => el('span', { class: `evo-step${on ? ' done' : ''}` }, t)));

  const offStars = onStars(() => {
    if (!box.isConnected) { offStars(); return; }
    drawRow();
    if (starOnly.cars) drawCars();
    if (starOnly.tracks) drawTracks();
  });

  const set = (p: Partial<AcPick>) => { pick = fit(s, { ...pick, ...p }); draw(); };
  const toDrive = () => drive.scrollIntoView({ behavior: 'smooth', block: 'start' });

  const drawRow = () => {
    const tiles: HTMLElement[] = [];
    const ch = challenge()?.current ?? null, cc = launcherCombo(ch, 'ac'); // #166
    if (ch && cc) {
      const { pick: p, notes } = fromCombo(s, cc);
      const l = pickLines(s, p);
      const t = el('button', { type: 'button', class: `combo-tile chal${ch.met_at != null ? ' met' : ''}` }, el('span', { class: 'combo-k' }, 'Weekly challenge'), el('span', { class: 'combo-car' }, l.car), el('span', { class: 'combo-track' }, l.track), el('span', { class: 'combo-why' }, tileWhy(ch)));
      t.onclick = () => { pick = { ...p }; say(notes.join(' '), notes.length > 0); draw(); };
      tiles.push(t);
    }
    for (const f of stars()?.acFavourites ?? []) {
      const { pick: p, notes } = fromCombo(s, f.combo);
      const l = pickLines(s, p);
      const del = el('span', { class: 'combo-del', role: 'button', tabindex: '0', title: `Delete "${f.name}"` }, '×');
      const kill = (e: Event) => {
        e.preventDefault();
        e.stopPropagation();
        if (confirm(`Delete the favourite "${f.name}"?`)) void deleteFavourite(f.id).catch((x) => alert(String(x)));
      };
      del.onclick = kill;
      del.onkeydown = (e) => { if (e.key === 'Enter' || e.key === ' ') kill(e); };
      const t = el('button', { type: 'button', class: 'combo-tile fav' }, el('span', { class: 'combo-k' }, f.name), el('span', { class: 'combo-car' }, l.car), el('span', { class: 'combo-track' }, l.track), el('span', { class: 'combo-rest' }, l.rest), del);
      t.onclick = () => { pick = { ...p }; say(notes.join(' '), notes.length > 0); draw(); };
      tiles.push(t);
    }
    const save = el('button', { type: 'button', class: 'combo-tile combo-save', title: 'Save the current pick as a favourite' }, el('span', { class: 'combo-plus' }, '+'), el('span', { class: 'combo-k' }, 'Save this pick'));
    save.onclick = async () => {
      const l = pickLines(s, pick);
      const name = prompt('Name this favourite', `${l.car} · ${l.track}`.slice(0, 60))?.trim();
      if (!name) return;
      try { await saveFavourite(name.slice(0, 60), toCombo(pick)); } catch (e) { alert(`Could not save: ${(e as Error).message}`); }
    };
    row.replaceChildren(el('div', { class: 'combo-tiles' }, ...tiles, save));
  };

  const more = (kind: 'cars' | 'tracks', total: number, redraw: () => void) => {
    if (total <= shown[kind]) return [];
    const b = el('button', { type: 'button', class: 'btn ghost ac-more' }, `Show all ${total}`);
    b.onclick = () => { shown[kind] = Infinity; redraw(); };
    return [b];
  };

  const search = (value: string, placeholder: string, change: (v: string) => void) => {
    const i = el('input', { type: 'search', placeholder, value, 'aria-label': placeholder }) as HTMLInputElement;
    i.oninput = () => change(i.value);
    return i;
  };
  const refocus = (host: HTMLElement) => {
    const i = host.querySelector<HTMLInputElement>('input[type=search]')!;
    i.focus();
    i.setSelectionRange(i.value.length, i.value.length);
  };

  const drawTracks = () => {
    const laps = trackLaps(s.cars);
    const list = filterAcTracks(starOnly.tracks ? starredAcTracks(stars(), s.tracks) : s.tracks, tq);
    // driven layouts first, then by name as the server sent them
    const lapsOf = (t: AcTrack) => laps.get(t.key.toLowerCase());
    const order = tq.trim() ? list : [...list].sort((a, b) => (lapsOf(b)?.laps ?? 0) - (lapsOf(a)?.laps ?? 0));
    const grid = el('div', { class: 'evo-grid' });
    for (const t of order.slice(0, shown.tracks)) {
      const pic = el('div', { class: 'evo-pic' }, img(t.preview ? trackImage(t, 'preview') : null, t.name));
      if (t.outline) pic.append(img(trackImage(t, 'outline'), `${t.name} outline`, 'evo-map-badge'));
      const badges = el('div', { class: 'evo-badges' });
      if (same(t.key, s.current.track)) badges.append(el('span', { class: 'evo-tag cur' }, 'Last race'));
      const l = lapsOf(t);
      if (l) badges.append(el('span', { class: 'evo-tag drv' }, `${l.laps} laps${l.best ? ` · ${fmtLap(l.best)}` : ''}`));
      if (!t.ai) badges.append(el('span', { class: 'evo-tag once' }, 'No AI line'));
      const card = el('button', { type: 'button', class: `evo-card${same(t.key, pick.track) ? ' on' : ''}`, title: t.name }, pic,
        el('div', { class: 'evo-card-body' }, el('div', { class: 'evo-card-t' }, t.name), el('div', { class: 'evo-card-s' }, t.layout ? `${t.id} · ${t.layout}` : t.id), el('div', { class: 'evo-card-f' }, acTrackLine(t)), badges));
      card.onclick = () => { set({ track: t.key }); toDrive(); };
      card.append(starToggle('track', trackKey('ac', t.id, t.layout), { track: { game: 'ac', track: t.id, layout: t.layout } }));
      grid.append(card);
    }
    const places = new Set(s.tracks.map((t) => t.id)).size;
    tracksBox.replaceChildren(
      el('div', { class: 'evo-sec-head' }, el('h3', {}, 'Tracks ', el('span', { class: 'evo-count' }, `${places} · ${s.tracks.length} layouts`)),
        el('div', { class: 'evo-bar' }, search(tq, 'Track, layout or country', (v) => { tq = v; drawTracks(); refocus(tracksBox); }), starredFilter(starOnly.tracks, (on) => { starOnly = { ...starOnly, tracks: on }; drawTracks(); }))),
      list.length ? grid : el('p', { class: 'hint' }, 'Nothing matches.'), ...more('tracks', list.length, drawTracks));
  };

  const drawCars = () => {
    const list = filterAcCars(starOnly.cars ? starredAcCars(stars(), s.cars) : s.cars, cf);
    const cls = el('select', { 'aria-label': 'Class' }) as HTMLSelectElement;
    cls.append(el('option', { value: '' }, 'All classes'));
    for (const [c, n] of acClasses(s.cars)) cls.append(el('option', { value: c }, `${c} (${n})`));
    cls.value = cf.cls;
    cls.onchange = () => { cf = { ...cf, cls: cls.value }; drawCars(); };
    const dr = el('select', { 'aria-label': 'Driven' }) as HTMLSelectElement;
    for (const [v, t] of [['all', 'Driven or not'], ['driven', 'Driven'], ['new', 'Not driven']]) dr.append(el('option', { value: v }, t));
    dr.value = cf.driven;
    dr.onchange = () => { cf = { ...cf, driven: dr.value as AcCarFilter['driven'] }; drawCars(); };
    const grid = el('div', { class: 'evo-grid' });
    for (const c of list.slice(0, shown.cars)) {
      const badges = el('div', { class: 'evo-badges' });
      if (same(c.id, s.current.car)) badges.append(el('span', { class: 'evo-tag cur' }, 'Last race'));
      if (isDriven(c)) badges.append(el('span', { class: 'evo-tag drv' }, `${c.stats.laps} laps${c.stats.km ? ` · ${Math.round(c.stats.km)} km` : ''}${c.stats.races ? ` · ${c.stats.races} races` : ''}`));
      const card = el('button', { type: 'button', class: `evo-card${same(c.id, pick.car) ? ' on' : ''}`, title: c.name },
        el('div', { class: 'evo-pic' }, img(carImage(c.id, c.skin), c.name)),
        el('div', { class: 'evo-card-body' }, el('div', { class: 'evo-card-t' }, c.name), el('div', { class: 'evo-card-s' }, acCarLine(c)), el('div', { class: 'evo-card-f' }, `${c.skins} skin${c.skins === 1 ? '' : 's'}`), badges));
      card.onclick = () => { set({ car: c.id, skin: same(c.id, pick.car) ? pick.skin : undefined }); toDrive(); };
      card.append(starToggle('car', carKey('ac', c.id)));
      grid.append(card);
    }
    carsBox.replaceChildren(
      el('div', { class: 'evo-sec-head' }, el('h3', {}, 'Cars ', el('span', { class: 'evo-count' }, `${s.cars.length} · ${s.cars.filter(isDriven).length} driven`)),
        el('div', { class: 'evo-bar' }, search(cf.q, 'Car or brand', (v) => { cf = { ...cf, q: v }; drawCars(); refocus(carsBox); }), cls, dr, starredFilter(starOnly.cars, (on) => { starOnly = { ...starOnly, cars: on }; drawCars(); }))),
      list.length ? grid : el('p', { class: 'hint' }, 'Nothing matches.'), ...more('cars', list.length, drawCars));
  };

  /** The skins of the picked car, as pictures. */
  const skinStrip = (car: AcCar): HTMLElement => {
    const host = el('div', { class: 'ac-skins' });
    const paint = (list: AcSkin[]) => {
      const now = list.find((k) => same(k.id, pick.skin)) ?? list.find((k) => k.id === car.skin);
      for (const k of list) {
        const label = [k.number && k.number !== '0' ? `#${k.number}` : '', k.name].filter(Boolean).join(' ');
        const b = el('button', { type: 'button', class: `ac-skin${k === now ? ' on' : ''}`, title: label }, img(carImage(car.id, k.id), label));
        b.onclick = () => {
          pick = { ...pick, skin: k.id };
          host.querySelectorAll('.ac-skin').forEach((x) => x.classList.toggle('on', x === b));
          const big = drive.querySelector<HTMLImageElement>('.ac-car img');
          if (big) big.src = carImage(car.id, k.id);
        };
        host.append(b);
      }
      host.querySelector('.on')?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
    };
    if (skins?.car === car.id) paint(skins.list);
    else {
      fetch(`/api/ac/skins/${encodeURIComponent(car.id)}`).then((r) => r.json()).then((list: AcSkin[]) => {
        skins = { car: car.id, list };
        if (host.isConnected) paint(list);
      }).catch(() => host.replaceChildren(el('span', { class: 'hint' }, 'Could not read the skins.')));
    }
    return host;
  };

  const number = (label: string, value: number, min: number, max: number, change: (n: number) => void, hint = '') => {
    const i = el('input', { type: 'number', min: String(min), max: String(max), value: String(value) }) as HTMLInputElement;
    i.onchange = () => {
      const n = Math.round(Number(i.value));
      change(Number.isFinite(n) ? Math.max(min, Math.min(max, n)) : value);
    };
    return el('label', {}, el('span', {}, label), i, ...(hint ? [el('span', { class: 'hint' }, hint)] : []));
  };

  const draw = () => {
    const car = findCar(s, pick.car);
    const track = findTrack(s, pick.track);
    const max = maxAi(track);

    const mode = acTypePicker(pick.mode, (k) => { rememberType('ac', k); set({ mode: k }); }); // #143
    const weather = el('select') as HTMLSelectElement;
    if (!pick.weather) weather.append(el('option', { value: '' }, 'As set up last'));
    for (const w of s.weather) weather.append(el('option', { value: w.id }, w.name));
    weather.value = pick.weather ?? '';
    weather.onchange = () => { pick = { ...pick, weather: weather.value || undefined }; };
    const time = el('input', { type: 'time', value: pick.time ?? '' }) as HTMLInputElement;
    time.onchange = () => { pick = { ...pick, time: time.value || undefined }; };

    const pics = el('div', { class: 'ac-pics' });
    if (car) pics.append(el('div', { class: 'evo-pic ac-car' }, img(carImage(car.id, pick.skin ?? car.skin), car.name)));
    if (track) {
      const p = el('div', { class: 'evo-pic' }, img(track.preview ? trackImage(track, 'preview') : null, track.name));
      if (track.outline) p.append(img(trackImage(track, 'outline'), `${track.name} outline`, 'evo-map-badge'));
      pics.append(p);
    }

    const fields = el('div', { class: 'evo-fields' },
      el('label', {}, el('span', {}, 'Car'), el('b', {}, car?.name ?? 'None yet'), jump('ac-cars'), ...(car ? [compareLink('ac', car.id, 'compare')] : [])),
      ...(car && car.skins > 1 ? [el('div', { class: 'evo-wrow' }, el('span', {}, 'Skin'), skinStrip(car))] : []),
      ...(car ? [el('div', { class: 'evo-wrow' }, el('span', {}, ''), el('a', { class: 'btn ghost sm', href: `#/livery/${encodeURIComponent(car.id)}` }, 'Paint a livery'))] : []),
      el('label', {}, el('span', {}, 'Track'), el('b', {}, track?.name ?? 'None yet'), jump('ac-tracks')),
      el('div', { class: 'evo-wrow' }, el('span', {}, 'Session'), mode));
    fields.append(...acLengthFields(pick.mode, pick, set, number)); // #143
    if (hasAi(pick.mode)) {
      const ai = aiOf(s, pick);
      fields.append(
        number('AI cars', ai, 0, max, (n) => set({ ai: n }), track && !track.ai ? ' This layout has no AI line: you race alone.' : ` up to ${max}, same car, every skin`));
      if (ai > 0) {
        fields.append(
          number('AI level', pick.ai_level ?? 90, 0, 100, (n) => set({ ai_level: n }), ' %'),
          number('Aggression', pick.aggression ?? 0, 0, 100, (n) => set({ aggression: n }), ' %'),
          ...(pick.mode === 'race' ? [number('Start from', pick.start ?? ai + 1, 1, ai + 1, (n) => set({ start: n }), ` of ${ai + 1}`)] : []));
      }
    }
    fields.append(
      el('label', {}, el('span', {}, 'Weather'), weather),
      el('label', {}, el('span', {}, 'Start time'), time),
      number('Air', pick.ambient ?? s.current.ambient ?? 20, -20, 50, (n) => set({ ambient: n }), ' °C, road worked out from it'));

    const launch = el('button', { class: 'btn', type: 'button' }, 'Launch AC') as HTMLButtonElement;
    const restore = el('button', { class: 'btn ghost', type: 'button' }, 'Restore last backup') as HTMLButtonElement;
    launch.disabled = s.running || !car || !track || !!s.note;
    restore.disabled = s.running || !s.backups.length;
    launch.onclick = async () => {
      launch.disabled = true;
      try {
        // what race.ini holds now: CM may have written it since this page was opened
        s = await getStatus();
        const r = await post<{ launched_at: number; backup: number | null; changed: string[] }>('/api/ac/launch', request(s, pick));
        s.launched_at = r.launched_at;
        say(`${r.changed.length ? `race.ini written${r.backup ? ` (backup ${fmtTime(r.backup)})` : ''}.` : 'race.ini already had that.'} Steam asked to start AC.`);
        watch();
      } catch (e) {
        say((e as Error).message, true);
        launch.disabled = false;
      }
    };
    restore.onclick = async () => {
      if (!confirm(`Put back race.ini from ${fmtTime(s.backups[0])}?`)) return;
      try {
        const r = await post<{ changed: string[] }>('/api/ac/restore');
        await reload();
        say(r.changed.length ? 'race.ini is back.' : 'Nothing to put back: it already matches.');
      } catch (e) { say((e as Error).message, true); }
    };
    // what Launch would write, without writing
    const out = el('pre', { class: 'evo-opts' });
    const changes = el('details', { class: 'ac-changes' }, el('summary', {}, 'What changes in race.ini'), out) as HTMLDetailsElement;
    changes.ontoggle = async () => {
      if (!changes.open) return;
      try {
        s = await getStatus();
        const d = await post<string[]>('/api/ac/preview', request(s, pick));
        out.textContent = d.length ? d.join('\n') : 'Nothing.';
      } catch (e) { out.textContent = (e as Error).message; }
    };

    drawStrip();
    focus.show(car && track ? { game: 'ac', track: track.id, layout: track.layout, car: car.id } : null);
    brief.show(car && track ? { game: 'ac', track: track.id, layout: track.layout, car: car.id } : null);
    drive.replaceChildren(
      el('h3', {}, 'Drive'), pics, fields, brief.box, focus.box,
      el('div', { class: 'evo-actions ac-actions' }, launch, restore, strip),
      s.running ? el('p', { class: 'evo-warn' }, 'AC or Content Manager is running. Close it to launch from here.')
        : el('p', { class: 'hint' }, 'Writes race.ini (backed up first), then starts the race through Steam and Content Manager, with your own assists and controls.'),
      ...(s.note ? [el('p', { class: 'evo-warn' }, s.note)] : []),
      msg, changes,
      el('p', { class: 'hint' }, `Backups: ${s.backups.length}${s.backups.length ? `, last ${fmtTime(s.backups[0])}` : ''}.`));
    drawRow();
    drawTracks();
    drawCars();
  };

  const watch = () => {
    if (poll !== undefined) clearInterval(poll);
    const t0 = Date.now();
    const tick = async () => {
      if (!box.isConnected) { clearInterval(poll); return; }
      try { live = await (await fetch('/api/live')).json(); } catch { /* keep polling */ }
      drawStrip();
      if (acSteps(s.launched_at, s.running, live)[2][1] || Date.now() - t0 > 10 * 60_000) clearInterval(poll);
    };
    poll = window.setInterval(tick, 2000);
    void tick();
  };

  const reload = async () => {
    s = await getStatus();
    pick = firstPick(s);
    draw();
  };

  draw();
  void rememberedTypes().then((r) => { if (isAcMode(r.ac) && r.ac !== pick.mode) { pick = { ...pick, mode: r.ac }; draw(); } }); // #143
  const dc = takeDrillFill('ac'); // #307: Training's "Drive it in AC" fills car and track
  if (dc) { const r = fromCombo(s, dc as unknown as Combo); pick = r.pick; say(r.notes.join(' ') || 'Car and track from your training plan.', r.notes.length > 0); draw(); }
  void loadStars();
  watchChallenge(box, () => { // #166: home's "Fill in the launcher"
    const cc = launcherCombo(challenge()?.current ?? null, 'ac');
    if (cc && takeFill('ac')) { const r = fromCombo(s, cc); pick = r.pick; say(r.notes.join(' '), r.notes.length > 0); draw(); } else drawRow();
  }, true);
  if (s.launched_at != null && Date.now() - s.launched_at < 10 * 60_000) watch();
  return box;
}

async function getStatus(): Promise<AcStatus> {
  const r = await fetch('/api/ac/launch');
  if (!r.ok) throw new Error((await r.text()) || String(r.status));
  return r.json();
}

/** #/ac/launch */
export async function showAcLaunch(app: HTMLElement) {
  const body = el('div', {}, el('p', { class: 'hint' }, 'Reading AC…'));
  app.replaceChildren(el('div', { class: 'evo' }, pageHead({ title: 'Launch AC', sub: 'Pick car, track, session, weather and start time, then start Assetto Corsa.' }), gameTabs('ac'), body));
  try {
    const s = await getStatus();
    body.replaceChildren(s.found ? launcher(s) : el('p', { class: 'error' }, 'Assetto Corsa was not found on this machine (set LAPTRACE_AC_ROOT).'));
  } catch (e) {
    body.replaceChildren(el('p', { class: 'error' }, `Could not read AC (${(e as Error).message}).`));
  }
}
