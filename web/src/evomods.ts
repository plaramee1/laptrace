// AC EVO (#109, #128): pick car, track, session, weather and start time, write
// them into EVO's own "last choice" saves and launch EVO through Steam; every
// track layout and car EVO ships as cards (from EVO's own content tables, with
// photos from web/public/evo/content.json), car stats from laptrace and EVO's
// results. Below: the read-only content browser (phase 1). Installing, turning
// off and removing mods: evomodmgr.ts.

import './evomods.css';
import { fmtLap } from './api';
import { evoMastery } from './mastery';
import { carRatings } from './ratings';
import { compareLink } from './carcompare';
import { launchRatings } from './launchratings';
import { pageHead } from './pagehead';
import { autoStart } from './evoauto';
import { gameTabs } from './aclaunch';
import { evoGuard, guardSection } from './evoguard';
import { registerSection } from './registercars';
import { carKey, comboFromPick, comboRow, onStars, rememberLaunch, starredCars, starredFilter, starredTracks, starToggle, stars, trackKey } from './stars';
import { focusPanel } from './focus';
import { briefPanel } from './trackbrief'; // #345
import { trainPanel } from './cornercoach';
import { evoOptions } from './evoopts';
import { choosable, currentLivery, liveryCount, liveryRow, liveryTiles, pickGuid, type EvoLivery } from './evolivery'; // #145
import { modManager, shownByManager } from './evomodmgr';
import { FREEROAM, freeRoamChanges, freeRoamFields, type FreeRoamPick } from './evofreeroam';
import { loadWorld, thingsToDo, worldHero, worldMap, worldTips, type MapBounds, type World, type WorldMap } from './evoworld';
import { evoExtraRequest, evoModeOf, evoTypeOf, evoTypePicker, firstEvoType, loadEvoTypes, rememberType, type EvoTypes } from './sessiontypes'; // #143

export type Origin = 'builtin' | 'mod' | 'unknown';

export interface EvoItem {
  id: string | null;
  name: string;
  origin: Origin;
  driven: boolean;
  layouts?: string[];
  source?: string;
}

export interface EvoMod {
  name: string;
  kind: 'workshop' | 'package' | 'folder' | 'livery';
  path: string;
  bytes: number;
  cars: string[];
  tracks: string[];
}

export interface EvoContent {
  install: { dir: string; found: boolean; build_id: string | null; package_bytes: number | null; saved_dir: string; saved_found: boolean };
  launch: { command: string; options: string | null; bridge: boolean };
  cars: EvoItem[];
  tracks: EvoItem[];
  mods: EvoMod[];
  looked_in: [string, boolean][];
}

export type Show = 'all' | 'builtin' | 'mod' | 'driven';

// ------------------------------------------------------------------ logic (tested)

export function filterItems(items: EvoItem[], show: Show, query: string): EvoItem[] {
  const q = query.trim().toLowerCase();
  return items.filter((i) => {
    if (show === 'driven' && !i.driven) return false;
    if (show === 'builtin' && i.origin !== 'builtin') return false;
    if (show === 'mod' && i.origin !== 'mod') return false;
    return !q || i.name.toLowerCase().includes(q) || (i.id ?? '').includes(q);
  });
}

export function originLabel(o: Origin): string {
  return o === 'builtin' ? 'Built-in' : o === 'mod' ? 'Mod' : 'Not in game list (likely a packed mod)';
}

export function fmtBytes(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(1)} GB`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)} MB`;
  if (n >= 1e3) return `${Math.round(n / 1e3)} kB`;
  return `${n} B`;
}

export function counts(items: EvoItem[]): { builtin: number; mod: number; driven: number } {
  return {
    builtin: items.filter((i) => i.origin === 'builtin').length,
    mod: items.filter((i) => i.origin === 'mod').length,
    driven: items.filter((i) => i.driven).length,
  };
}

// ------------------------------------------------------------------ page

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** A "choose" link that scrolls to a section. A plain `#id` href would be read as a route by the hash router. */
function jump(id: string): HTMLElement {
  const b = el('button', { type: 'button', class: 'evo-jump' }, 'choose');
  b.addEventListener('click', () => document.getElementById(id)?.scrollIntoView({ behavior: 'smooth', block: 'start' }));
  return b;
}

function table(title: string, items: EvoItem[], show: Show, query: string, withLayouts: boolean): HTMLElement {
  // #147: a track row stars every layout of it
  const star = (i: EvoItem) => (i.id ? (withLayouts ? starToggle('track', trackKey('evo', i.name, '')) : starToggle('car', carKey('evo', i.id))) : '');
  const shown = filterItems(items, show, query);
  const c = counts(items);
  const body = el('tbody');
  for (const i of shown) {
    body.append(
      el(
        'tr',
        {},
        el('td', {}, star(i), i.name, i.id ? el('span', { class: 'evo-id' }, i.id) : ''),
        el('td', {}, el('span', { class: `evo-badge evo-${i.origin}` }, originLabel(i.origin)), i.source ? el('span', { class: 'evo-id' }, i.source) : ''),
        el('td', {}, i.driven ? 'Driven' : ''),
        ...(withLayouts ? [el('td', {}, (i.layouts ?? []).join(', '))] : []),
      ),
    );
  }
  const head = el('tr', {}, el('th', {}, 'Name'), el('th', {}, 'From'), el('th', {}, ''), ...(withLayouts ? [el('th', {}, 'Layouts driven')] : []));
  return el(
    'section',
    { class: 'evo-list' },
    el('h3', {}, `${title} `, el('span', { class: 'evo-count' }, `${c.builtin} built-in · ${c.mod} mod · ${c.driven} driven`)),
    shown.length ? el('table', {}, el('thead', {}, head), body) : el('p', { class: 'hint' }, 'Nothing matches.'),
  );
}

function modsSection(r: EvoContent): HTMLElement {
  const box = el('section', { class: 'evo-mods' });
  const mods = r.mods.filter((m) => !shownByManager(m.path, r.install.saved_dir));
  if (mods.length) box.append(el('h3', {}, 'Mods found elsewhere'));
  for (const m of mods) {
    const what = [...m.cars.map((c) => `car ${c}`), ...m.tracks.map((t) => `track ${t}`)].join(', ') || 'contents unknown';
    box.append(el('div', { class: 'evo-mod' }, el('b', {}, m.name), ` ${m.kind} · ${fmtBytes(m.bytes)} · ${what}`, el('span', { class: 'evo-id' }, m.path)));
  }
  const looked = el('details', {}, el('summary', {}, 'Where laptrace looks'));
  for (const [p, exists] of r.looked_in) looked.append(el('div', { class: 'evo-id' }, `${exists ? '✓' : '–'} ${p}`));
  box.append(looked);
  return box;
}

// ------------------------------------------------------------------ launcher (phase 2, v0.2 #128)

export type Mode = 'practice' | 'race';

export interface TrackBest { track: string; layout: string; best_ms: number; laps: number }
export interface CarStats {
  km: number; laps: number; sessions: number; best: TrackBest[];
  races: number; wins: number; podiums: number; dnfs: number; last_driven: number | null;
}
export interface EvoCar {
  id: string; name: string; brand: string; year: number; class: string; mass_kg: number | null;
  /** Its id on the livery EVO has or last had (else its first); null: not known, so laptrace cannot pre-select it. */
  guid: string | null;
  selected: boolean;
  stats: CarStats;
  /** The game's own thumbnail (default livery), decoded from content.kspkg into the server's cache. */
  image?: string | null;
  /** Its liveries (#145). */
  liveries?: EvoLivery[];
}
export interface EvoTrack {
  key: string; name: string; layout: string; event: string; nation: string; continent: string;
  max_drivers: number; length_m: number; seen: boolean;
  source: 'save' | 'pattern' | 'content'; writable: boolean; map: string | null;
  /** The game's own photo of the layout, when extracted. */
  image?: string | null;
}
export interface ModeState {
  mode: Mode;
  found: boolean;
  byte_exact: boolean;
  tracks: EvoTrack[];
  current: { track: string | null; laps: number | null; opponents: number | null; time: [number, number] | null } | null;
  max_drivers: number | null;
}
export interface LaunchStatus {
  running: boolean;
  launched_at: number | null;
  saved_dir: string;
  content: { found: boolean; trusted: boolean; build_id: string | null; note: string | null };
  cars: EvoCar[];
  car_note: string | null;
  modes: ModeState[];
  last_mode: Mode | null;
  weather: number | null;
  weather_names: string[];
  /** The game's picture per weather type (same index as weather_names), when extracted. */
  weather_images?: (string | null)[];
  backups: number[];
}
export interface Pick { mode: Mode; /** #143: a GameModeType other than Practice and Race (sessiontypes.ts). */ game_mode?: string; track?: string; car?: string; /** A livery's id (#145). */ livery?: string; /** Free roam's own options (evofreeroam.ts). */ free_roam?: FreeRoamPick; laps?: number; opponents?: number; weather?: number; time?: string }

/** web/public/evo/content.json (tools/evo-content-fetch.py): pictures and a few numbers, for display only. */
export interface Credit { image: string; page: string; file: string; author: string; licence: string; licence_url?: string }
export interface Online {
  tracks: Record<string, Credit & { turns?: number | null }>;
  cars: Record<string, Credit & { power_hp?: number | null }>;
}

export const CLASS_ORDER = ['Formula', 'Prototype', 'GT2', 'GT3', 'GT4', 'Cup', 'TCX', 'Race', 'Track', 'Road'];

export function fmtTod(t: [number, number] | null | undefined): string {
  return t ? `${String(t[0]).padStart(2, '0')}:${String(t[1]).padStart(2, '0')}` : '';
}

export function fmtKm(km: number): string {
  return km >= 100 ? `${Math.round(km)} km` : `${km.toFixed(1)} km`;
}

export function trackLabel(t: EvoTrack): string {
  return `${t.name} ${t.layout}${t.writable ? '' : ' (pick once in EVO)'}`;
}

/** Classes present, in page order. */
export function classes(cars: EvoCar[]): string[] {
  const have = new Set(cars.map((c) => c.class).filter(Boolean));
  return [...CLASS_ORDER.filter((c) => have.has(c)), ...[...have].filter((c) => !CLASS_ORDER.includes(c)).sort()];
}

export type Driven = 'all' | 'driven' | 'new';
export interface CarFilter { cls: string; driven: Driven; q: string }

export function driven(c: EvoCar): boolean {
  return c.stats.laps > 0 || c.stats.races > 0;
}

export function filterCars(cars: EvoCar[], f: CarFilter): EvoCar[] {
  const q = f.q.trim().toLowerCase();
  return cars.filter((c) =>
    (!f.cls || c.class === f.cls)
    && (f.driven === 'all' || (f.driven === 'driven') === driven(c))
    && (!q || `${c.name} ${c.brand} ${c.id} ${c.year}`.toLowerCase().includes(q)));
}

export function filterTracks(tracks: EvoTrack[], q: string): EvoTrack[] {
  const s = q.trim().toLowerCase();
  return tracks.filter((t) => !s || `${t.name} ${t.layout} ${t.nation} ${t.continent}`.toLowerCase().includes(s));
}

/** Tracks the player has laps on (names as laptrace recorded them), lower case. */
export function drivenTracks(cars: EvoCar[]): Set<string> {
  return new Set(cars.flatMap((c) => c.stats.best.map((b) => `${b.track}|${b.layout}`.toLowerCase())));
}

/** Driven on this layout, or on this track when laptrace did not record a layout. */
export function isDriven(t: EvoTrack, set: Set<string>): boolean {
  const name = t.name.toLowerCase();
  return set.has(`${name}|${t.layout.toLowerCase()}`) || set.has(`${name}|`);
}

export function carLine(c: EvoCar, o?: { power_hp?: number | null }): string {
  return [c.brand, c.year || '', c.class, o?.power_hp ? `${o.power_hp} hp` : '', c.mass_kg ? `${Math.round(c.mass_kg)} kg` : ''].filter(Boolean).join(' · ');
}

export function statLine(c: EvoCar): string {
  const s = c.stats;
  if (!driven(c)) return 'Not driven yet';
  return `${fmtKm(s.km)} · ${s.laps} ${s.laps === 1 ? 'lap' : 'laps'}`;
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** "3 races · 2 wins · 2 podiums", or '' with no race. */
export function raceLine(c: EvoCar): string {
  const s = c.stats;
  if (!s.races) return '';
  return [plural(s.races, 'race', 'races'), s.wins ? plural(s.wins, 'win', 'wins') : '', plural(s.podiums, 'podium', 'podiums'), s.dnfs ? `${s.dnfs} DNF` : ''].filter(Boolean).join(' · ');
}

/** Only what differs from what EVO's saves already say. */
export function changes(s: LaunchStatus, p: Pick): Pick {
  const m = s.modes.find((x) => x.mode === p.mode);
  const cur = m?.current;
  const out: Pick = { mode: p.mode };
  if (p.track && p.track !== cur?.track) out.track = p.track;
  const sel = s.cars.find((c) => c.selected)?.guid;
  const car = pickGuid(s, p);
  if (car && car !== sel) out.car = car;
  if (p.mode === 'race') {
    if (p.laps != null && cur?.laps != null && p.laps !== cur.laps) out.laps = p.laps;
    if (p.opponents != null && p.opponents !== cur?.opponents) out.opponents = p.opponents;
  }
  if (p.weather != null && p.weather !== (s.weather ?? 0)) out.weather = p.weather;
  if (p.time && cur?.time && p.time !== fmtTod(cur.time)) out.time = p.time;
  return out;
}

export function hasChanges(s: LaunchStatus, p: Pick): boolean {
  const c = changes(s, p);
  return Object.keys(c).length > 1 || s.last_mode !== p.mode;
}

export interface LiveLite { connected: boolean; game: string | null; graphics: { status: number } | null }

export type Step = 'idle' | 'launched' | 'bridge' | 'session';

/** Where the launch is: Steam asked → bridge sending EVO data → on track. */
export function step(launchedAt: number | null, running: boolean, live: LiveLite | null): Step {
  const evo = !!live && live.connected && live.game === 'evo';
  if (evo && live!.graphics?.status === 2) return 'session';
  if (evo) return 'bridge';
  if (launchedAt != null || running) return 'launched';
  return 'idle';
}

export const STEPS: [Step, string][] = [['launched', 'Launched'], ['bridge', 'Bridge connected'], ['session', 'In session']];

function fmtTime(ms: number): string {
  return new Date(ms).toLocaleString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

function fmtDay(ms: number): string {
  return new Date(ms).toLocaleDateString([], { year: 'numeric', month: 'short', day: 'numeric' });
}

async function post<T>(url: string, body?: unknown): Promise<T> {
  const res = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!res.ok) throw new Error((await res.text()) || String(res.status));
  return res.json();
}

/** The game's own picture first; the Wikimedia photo only when the game has none. */
export function pictureSource(game: string | null | undefined, photo: Credit | undefined): { src: string; credit: Credit | undefined } | null {
  if (game) return { src: game, credit: undefined };
  return photo ? { src: photo.image, credit: photo } : null;
}

/** Weather choices for the picker: Custom only when EVO already has it; with the game's picture when there is one. */
export function weatherChoices(s: { weather: number | null; weather_names: string[]; weather_images?: (string | null)[] }): { value: number; name: string; image: string | null }[] {
  return s.weather_names
    .map((name, value) => ({ value, name: value === 7 ? 'Custom (as set in EVO)' : name, image: s.weather_images?.[value] ?? null }))
    .filter((w) => w.value !== 7 || s.weather === 7);
}

function credit(c: Credit | undefined): string {
  return c ? `Photo: ${c.author || 'unknown'}, ${c.licence} (Wikimedia Commons)` : '';
}

function picture(game: string | null | undefined, photo: Credit | undefined, map: string | null, alt: string): HTMLElement {
  const box = el('div', { class: 'evo-pic' });
  const pic = pictureSource(game, photo);
  if (pic) box.append(el('img', { src: pic.src, alt, loading: 'lazy', title: pic.credit ? credit(pic.credit) : '' }));
  if (map) box.append(el('img', { class: pic ? 'evo-map-badge' : 'evo-map', src: `/api/evo/trackmap/${map}`, alt: `${alt} map`, loading: 'lazy' }));
  if (!pic && !map) box.append(el('span', { class: 'evo-pic-none' }, alt.split(' ').map((w) => w[0]).join('').slice(0, 3)));
  return box;
}

function trackCard(t: EvoTrack, o: Online, on: boolean, current: boolean, wasDriven: boolean, single: boolean, pick: () => void): HTMLElement {
  const photo = o.tracks[t.name];
  const badges = el('div', { class: 'evo-badges' });
  if (current) badges.append(el('span', { class: 'evo-tag cur' }, 'In EVO now'));
  if (wasDriven) badges.append(el('span', { class: 'evo-tag drv' }, 'Driven'));
  if (!t.writable) badges.append(el('span', { class: 'evo-tag once' }, 'Pick once in EVO'));
  const facts = [t.nation, `${(t.length_m / 1000).toFixed(2)} km`, single && photo?.turns ? `${photo.turns} turns` : '', `${t.max_drivers} cars`].filter(Boolean).join(' · ');
  const card = el('button', { type: 'button', class: `evo-card${on ? ' on' : ''}${t.writable ? '' : ' locked'}`, title: t.writable ? t.event : `${t.event}: laptrace cannot write this one yet. Pick it once in EVO.` },
    picture(t.image, photo, t.map, t.name),
    el('div', { class: 'evo-card-body' }, el('div', { class: 'evo-card-t' }, t.name), el('div', { class: 'evo-card-s' }, t.layout || t.event), el('div', { class: 'evo-card-f' }, facts), badges));
  card.onclick = pick;
  return card;
}

function carCard(c: EvoCar, o: Online, on: boolean, pick: () => void): HTMLElement {
  const photo = o.cars[c.id];
  const badges = el('div', { class: 'evo-badges' });
  if (c.selected) badges.append(el('span', { class: 'evo-tag cur' }, 'In EVO now'));
  if (!c.guid) badges.append(el('span', { class: 'evo-tag once' }, 'Pick once in EVO'));
  const card = el('button', { type: 'button', class: `evo-card${on ? ' on' : ''}${c.guid ? '' : ' locked'}` },
    picture(c.image, photo, null, c.name),
    el('div', { class: 'evo-card-body' },
      el('div', { class: 'evo-card-t' }, c.name),
      el('div', { class: 'evo-card-s' }, carLine(c, photo)),
      el('div', { class: `evo-card-f${driven(c) ? ' drv' : ''}` }, statLine(c)),
      ...(raceLine(c) ? [el('div', { class: 'evo-card-f drv' }, raceLine(c))] : []),
      badges));
  card.onclick = pick;
  return card;
}

function carDetail(c: EvoCar, o: Online, livery: string | undefined, onLivery: (guid: string) => void): HTMLElement {
  const s = c.stats;
  const photo = o.cars[c.id];
  // #145: every livery; a click shows it large and, when EVO's ids are known, picks it
  const liveries = c.liveries ?? [];
  const now = currentLivery(c, livery);
  const head = picture((now !== liveries[0] && now?.image) || c.image, photo, null, c.name);
  const strip = liveryTiles(c, now, (l) => {
    if (l.image) head.querySelector('img')?.setAttribute('src', l.image);
    if (l.guid && choosable(c)) onLivery(l.guid);
  });
  const fig = (l: string, v: string) => el('div', { class: 'evo-fig' }, el('div', { class: 'evo-fig-l' }, l), el('div', { class: 'evo-fig-v' }, v));
  const best = el('table', { class: 'evo-best' }, el('thead', {}, el('tr', {}, el('th', {}, 'Track'), el('th', {}, 'Best lap'), el('th', {}, 'Laps'))));
  const tb = el('tbody');
  for (const b of [...s.best].sort((x, y) => y.laps - x.laps)) {
    tb.append(el('tr', {}, el('td', {}, `${b.track}${b.layout ? ` ${b.layout}` : ''}`), el('td', {}, b.best_ms ? fmtLap(b.best_ms) : '—'), el('td', {}, String(b.laps))));
  }
  best.append(tb);
  return el('section', { class: 'evo-detail' },
    el('div', { class: 'evo-detail-head' },
      head,
      el('div', {},
        el('h3', {}, c.name),
        el('p', { class: 'hint' }, carLine(c, photo)),
        el('p', { class: 'hint' }, c.guid ? (c.selected ? 'Current car in EVO.' : 'Can be pre-selected.') : 'EVO gives a car its id the first time you pick it there; pick it once in EVO, then laptrace can select it.'),
        compareLink('evo', c.id),
        !c.image && photo ? el('p', { class: 'evo-credit' }, credit(photo), ' · ', el('a', { href: photo.file, target: '_blank', rel: 'noopener' }, 'source')) : '')),
    ...(liveries.length > 1 ? [el('div', { class: 'evo-liv-head' }, liveryCount(liveries), ...(choosable(c) ? [] : [el('span', { class: 'hint' }, ' · pick the livery in EVO itself')])), strip] : []),
    el('div', { class: 'evo-figs' },
      fig('Driven', fmtKm(s.km)), fig('Laps', String(s.laps)), fig('Sessions', String(s.sessions)),
      fig('Races', String(s.races)), fig('Wins', String(s.wins)), fig('Podiums', String(s.podiums)), fig('DNF', String(s.dnfs)),
      fig('Last driven', s.last_driven ? fmtDay(s.last_driven) : '—')),
    s.best.length ? best : el('p', { class: 'hint' }, 'No laps in this car yet.'),
    evoMastery(c.name),
    carRatings(c.name));
}

/** The launcher; `page` = the free roam page (#/evo/freeroam): free roam only, around EVO's map. */
function launcherSection(online: Online, page = false): HTMLElement {
  const box = el('div', { class: page ? 'evo-drive-wrap fw-page' : 'evo-drive-wrap' }, el('section', { class: 'evo-drive' }, el('h3', {}, 'Drive'), el('p', { class: 'hint' }, 'Reading EVO\'s saves…')));
  let s: LaunchStatus;
  let pick: Pick = { mode: 'practice' };
  let types: EvoTypes | null = null; // #143: every session type EVO has a template for
  let poll: number | undefined;
  let first = true;
  let tq = '';
  let cf: CarFilter = { cls: '', driven: 'all', q: '' };
  let detail: string | null = null;
  let starOnly = { cars: false, tracks: false };
  /** Why the last car clicked could not be selected, shown under the Car row. */
  let carNote = '';
  let world: World | null = null; // free roam map, routes, tips (evoworld.ts)
  let bigMap: WorldMap | null = null;
  const msg = el('p', { class: 'evo-msg' });
  const say = (t: string, bad = false) => { msg.textContent = t; msg.className = bad ? 'evo-msg error' : 'evo-msg'; };

  // #146: what to work on this session
  const focus = focusPanel();
  const brief = briefPanel(); // #345 new-track brief
  // #160: a corner to train, coached before its braking zone
  const train = trainPanel();
  // #163: session length, AI strength and aggressiveness, assists
  const opts = evoOptions();
  // #134: Launched → Menu → Auto-start → In session, and the auto-start controls
  const auto = autoStart(() => watch());
  const progress = auto.strip;
  // #150: no save writes on an EVO build the checks did not pass on
  const guard = evoGuard(async () => {
    s.launched_at = (await post<{ launched_at: number }>('/api/evo/launch')).launched_at;
    say('Steam asked to start EVO, with nothing changed.');
    watch();
  }, () => draw());

  const tracksBox = el('section', { class: 'evo-grid-sec' });
  const carsBox = el('section', { class: 'evo-grid-sec' });
  const drive = el('section', { class: 'evo-drive' });
  let row: ReturnType<typeof comboRow> | undefined;
  const ratings = launchRatings(); // #152
  const offStars = onStars(() => { if (!box.isConnected) offStars(); else if (s && (starOnly.cars || starOnly.tracks)) { drawTracks(); drawCars(); } });

  const drawTracks = () => {
    const m = evoModeOf(s.modes, types, pick);
    const sel = pick.track ?? m.current?.track ?? '';
    const dset = drivenTracks(s.cars);
    const shown = filterTracks(starOnly.tracks ? starredTracks(stars(), m.tracks) : m.tracks, tq);
    const search = el('input', { type: 'search', placeholder: 'Track, layout or country', value: tq }) as HTMLInputElement;
    search.oninput = () => { tq = search.value; drawTracks(); search.focus(); search.setSelectionRange(tq.length, tq.length); };
    const grid = el('div', { class: 'evo-grid' });
    const perTrack = new Map<string, number>();
    for (const t of m.tracks) perTrack.set(t.name, (perTrack.get(t.name) ?? 0) + 1);
    for (const t of shown) {
      // turns come from the web for the main layout only: shown when there is one layout
      grid.append(trackCard(t, online, t.key === sel, t.key === m.current?.track, isDriven(t, dset), perTrack.get(t.name) === 1, () => {
        if (!t.writable) { say(`${t.name} ${t.layout}: laptrace cannot write this track yet. Pick it once in EVO for ${pick.mode === 'race' ? 'a race' : 'practice'}.`, true); return; }
        pick.track = t.key; draw();
      }));
      grid.lastElementChild!.append(starToggle('track', trackKey('evo', t.name, t.layout), { track: { game: 'evo', track: t.name, layout: t.layout } }));
    }
    const locked = m.tracks.filter((t) => !t.writable).length;
    tracksBox.replaceChildren(
      el('div', { class: 'evo-sec-head' }, el('h3', {}, `Tracks `, el('span', { class: 'evo-count' }, `${m.tracks.length} layouts for ${types?.types.find((t) => t.name === evoTypeOf(pick))?.label ?? (pick.mode === 'race' ? 'Race' : 'Practice')}`)), el('div', { class: 'evo-bar' }, search, starredFilter(starOnly.tracks, (on) => { starOnly = { ...starOnly, tracks: on }; drawTracks(); }))),
      ...(locked ? [el('p', { class: 'hint' }, s.content.found
        ? `${locked} layouts are listed from EVO's own tables but cannot be written until the tables are checked against a save: pick any one of them once in EVO.`
        : 'Only tracks already in EVO\'s saves can be written.')] : []),
      shown.length ? grid : el('p', { class: 'hint' }, 'Nothing matches.'));
  };

  const drawCars = () => {
    const shown = filterCars(starOnly.cars ? starredCars(stars(), s.cars) : s.cars, cf);
    const cls = el('select') as HTMLSelectElement;
    cls.append(el('option', { value: '' }, 'All classes'));
    for (const c of classes(s.cars)) cls.append(el('option', { value: c }, c));
    cls.value = cf.cls;
    cls.onchange = () => { cf = { ...cf, cls: cls.value }; drawCars(); };
    const dr = el('select') as HTMLSelectElement;
    for (const [v, t] of [['all', 'Driven or not'], ['driven', 'Driven'], ['new', 'Not driven']]) dr.append(el('option', { value: v }, t));
    dr.value = cf.driven;
    dr.onchange = () => { cf = { ...cf, driven: dr.value as Driven }; drawCars(); };
    const search = el('input', { type: 'search', placeholder: 'Car or brand', value: cf.q }) as HTMLInputElement;
    search.oninput = () => { cf = { ...cf, q: search.value }; drawCars(); search.focus(); search.setSelectionRange(cf.q.length, cf.q.length); };
    const sel = pick.car ?? s.cars.find((c) => c.selected)?.guid ?? '';
    const grid = el('div', { class: 'evo-grid' });
    for (const c of shown) {
      grid.append(carCard(c, online, detail === c.id || (!!c.guid && c.guid === sel), () => {
        detail = c.id;
        if (c.guid && !s.car_note) {
          if (c.guid !== (pick.car ?? s.cars.find((x) => x.selected)?.guid)) pick.livery = undefined;
          pick.car = c.guid;
          carNote = '';
          draw();
          document.querySelector('.evo-fields')?.scrollIntoView({ behavior: 'smooth', block: 'center' });
          return;
        }
        carNote = s.car_note
          ? s.car_note
          : `${c.name} can't be pre-selected yet: EVO gives a car its ID the first time you pick it in its own garage. Pick it once in EVO, close EVO, reload this page, and it becomes selectable.`;
        draw();
      }));
      grid.lastElementChild!.append(starToggle('car', carKey('evo', c.id)));
    }
    const open = s.cars.find((c) => c.id === detail);
    carsBox.replaceChildren(
      el('div', { class: 'evo-sec-head' }, el('h3', {}, 'Cars ', el('span', { class: 'evo-count' }, `${s.cars.length} · ${s.cars.filter(driven).length} driven · ${s.cars.filter((c) => c.guid).length} selectable`)), el('div', { class: 'evo-bar' }, search, cls, dr, starredFilter(starOnly.cars, (on) => { starOnly = { ...starOnly, cars: on }; drawCars(); }))),
      ...(open ? [carDetail(open, online, pick.livery, (g) => { if (s.car_note) { carNote = s.car_note; } else { pick.car = open.guid!; pick.livery = g; carNote = ''; } draw(); })] : []),
      shown.length ? grid : el('p', { class: 'hint' }, 'Nothing matches.'));
  };

  const draw = () => {
    if (poll !== undefined) clearInterval(poll);
    const m = evoModeOf(s.modes, types, pick);
    const lock = s.running;
    const car = s.cars.find((c) => c.guid && c.guid === (pick.car ?? s.cars.find((x) => x.selected)?.guid));
    const track = m.tracks.find((t) => t.key === (pick.track ?? m.current?.track));
    const freeRoam = pick.game_mode === FREEROAM ? types?.types.find((t) => t.name === FREEROAM)?.free_roam ?? null : null;

    const mode = evoTypePicker(types, [['practice', 'Practice'], ['race', 'Race']], evoTypeOf(pick), (t, name) => { // #143
      rememberType('evo', name);
      pick = { ...t, car: pick.car, livery: pick.livery, weather: pick.weather };
      draw();
    });
    const choices = weatherChoices(s);
    const wNow = pick.weather ?? (freeRoam ? freeRoam.options.weather : s.weather) ?? 0; // free roam has its own weather
    let weather: HTMLElement;
    if (choices.some((w) => w.image)) {
      // the game's own weather pictures as tiles
      weather = el('div', { class: 'evo-weather' });
      for (const w of choices) {
        const b = el('button', { type: 'button', class: `evo-wx${w.value === wNow ? ' on' : ''}`, title: w.name },
          w.image ? el('img', { src: w.image, alt: '', loading: 'lazy' }) : el('span', { class: 'evo-wx-none' }),
          el('span', { class: 'evo-wx-l' }, w.name));
        b.onclick = () => {
          pick.weather = w.value;
          weather.querySelectorAll('.evo-wx').forEach((x) => x.classList.toggle('on', x === b));
        };
        weather.append(b);
      }
    } else {
      const sel = el('select') as HTMLSelectElement;
      for (const w of choices) sel.append(el('option', { value: String(w.value) }, w.name));
      sel.value = String(wNow);
      sel.onchange = () => { pick.weather = Number(sel.value); };
      weather = sel;
    }

    const fields = el('div', { class: 'evo-fields' },
      el('label', {}, el('span', {}, 'Car'), el('b', {}, car ? car.name : 'as in EVO'), jump('evo-cars')),
      ...(carNote ? [el('p', { class: 'evo-car-note' }, carNote)] : []),
      ...[s.car_note ? null : liveryRow(car, pick.livery, (g) => { pick.livery = g; drawCars(); })].filter((x) => x !== null),
      freeRoam
        ? el('label', {}, el('span', {}, 'Track'), el('b', {}, 'Eifel'), el('span', { class: 'hint' }, ' free roam map'))
        : el('label', {}, el('span', {}, 'Track'), el('b', {}, track ? `${track.name} ${track.layout}` : 'as in EVO'), jump('evo-tracks')),
      page ? el('label', {}, el('span', {}, 'Session'), el('b', {}, 'Free roam'), el('a', { class: 'hint', href: '#/evo/launch' }, ' other sessions')) : el('label', {}, el('span', {}, 'Session'), mode),
      // a div, not a label: a click on the label text would press the first tile
      weather.tagName === 'SELECT' ? el('label', {}, el('span', {}, 'Weather'), weather) : el('div', { class: 'evo-wrow' }, el('span', {}, 'Weather'), weather));
    if (m.current?.time) {
      const tod = el('input', { type: 'time', value: pick.time ?? fmtTod(m.current.time) }) as HTMLInputElement;
      tod.onchange = () => { pick.time = tod.value; };
      fields.append(el('label', {}, el('span', {}, 'Start time'), tod));
    }
    if (pick.mode === 'race' && !pick.game_mode && m.current) {
      const maxDrivers = track?.max_drivers ?? m.max_drivers ?? 20;
      if (m.current.laps != null) {
        const laps = el('input', { type: 'number', min: '1', max: '200', value: String(pick.laps ?? m.current.laps) }) as HTMLInputElement;
        laps.onchange = () => { pick.laps = Number(laps.value); };
        fields.append(el('label', {}, el('span', {}, 'Laps'), laps));
      }
      const ai = el('input', { type: 'number', min: '0', max: String(maxDrivers - 1), value: String(Math.min(pick.opponents ?? m.current.opponents ?? 0, maxDrivers - 1)) }) as HTMLInputElement;
      ai.onchange = () => { pick.opponents = Number(ai.value); };
      fields.append(el('label', {}, el('span', {}, 'AI cars'), ai, el('span', { class: 'hint' }, ` up to ${maxDrivers - 1}`)));
    }
    if (!pick.game_mode) fields.append(...opts.fields(pick.mode));
    if (freeRoam) fields.append(...freeRoamFields(freeRoam, (pick.free_roam ??= {}), world, page));

    const preset = el('input', { type: 'checkbox', checked: '' }) as HTMLInputElement;
    const launch = el('button', { class: 'btn', type: 'button' }, 'Launch EVO') as HTMLButtonElement;
    const restore = el('button', { class: 'btn ghost', type: 'button' }, 'Restore last backup') as HTMLButtonElement;
    const writable = freeRoam ? guard.freeRoamOk() : guard.ok();
    launch.disabled = lock || !writable;
    restore.disabled = lock || !guard.ok() || !s.backups.length;
    guard.draw(lock);
    if (!m.byte_exact || !writable) { preset.checked = false; preset.disabled = true; }

    launch.onclick = async () => {
      launch.disabled = true;
      try {
        if (preset.checked && pick.game_mode) { // #143: any other session type
          const fr = freeRoam && pick.free_roam ? freeRoamChanges(freeRoam.options, pick.free_roam) : undefined;
          const w = await post<{ backup: number | null; changed: string[] }>('/api/evo/session-prepare', evoExtraRequest({ ...pick, free_roam: fr }, pickGuid(s, pick) ?? undefined, opts.changes(pick.mode).assists));
          await opts.refresh();
          types = await loadEvoTypes();
          say(w.changed.length ? `Saved to EVO: ${w.changed.join(', ')} (backup ${w.backup ? fmtTime(w.backup) : '—'}).` : 'EVO already had that.');
        } else if (preset.checked && (hasChanges(s, pick) || opts.dirty(pick.mode))) {
          const w = await post<{ backup: number | null; changed: string[] }>('/api/evo/prepare', { ...changes(s, pick), ...opts.changes(pick.mode) });
          await opts.refresh();
          say(w.changed.length ? `Saved to EVO: ${w.changed.join(', ')} (backup ${w.backup ? fmtTime(w.backup) : '—'}).` : 'EVO already had that.');
        }
        // auto-start's keys are for Practice and Race: free roam is only watched
        const l = await post<{ launched_at: number }>('/api/evo/launch', freeRoam ? { auto_keys: false } : undefined);
        void rememberLaunch(comboFromPick(s, pick));
        s.launched_at = l.launched_at;
        say(msg.textContent ? `${msg.textContent} Steam asked to start EVO.` : 'Steam asked to start EVO.');
        watch();
      } catch (e) {
        say(String((e as Error).message ?? e), true);
        launch.disabled = false;
      }
    };
    restore.onclick = async () => {
      if (!confirm(`Put back EVO's saves from ${fmtTime(s.backups[0])}?`)) return;
      try {
        const w = await post<{ changed: string[] }>('/api/evo/restore');
        say(w.changed.length ? `Restored: ${w.changed.join(', ')}.` : 'Nothing to restore: the files already match.');
        await reload();
      } catch (e) {
        say(String((e as Error).message ?? e), true);
      }
    };

    const note = lock
      ? el('p', { class: 'evo-warn' }, 'EVO is running. Choices can only be written while it is closed.')
      : el('p', { class: 'hint' }, 'Writes your choice into EVO\'s last-used settings, so its menus open on them; then press Drive and Start in EVO, or let auto-start do it.');
    drive.replaceChildren(
      el('h3', {}, 'Drive'),
      guard.panel,
      fields,
      opts.panel(),
      brief.box,
      focus.box,
      train.box,
      el('label', { class: 'evo-check' }, preset, ' Pre-select in EVO (backs up its saves first)'),
      freeRoam ? el('p', { class: 'hint' }, 'Free roam: pick Free roam in EVO\'s menu yourself; auto-start only presses keys for Practice and Race.') : auto.checkbox,
      el('div', { class: 'evo-actions' }, launch, restore, progress),
      auto.panel,
      note,
      ...(s.car_note ? [el('p', { class: 'evo-warn' }, s.car_note)] : []),
      ...(s.content.note ? [el('p', { class: 'evo-warn' }, s.content.note)] : []),
      ...(!m.byte_exact && m.found ? [el('p', { class: 'evo-warn' }, 'This save is not in a form laptrace can rewrite exactly, so it is left alone.')] : []),
      msg,
      el('p', { class: 'hint' }, `Backups: ${s.backups.length}${s.backups.length ? `, last ${fmtTime(s.backups[0])}` : ''}.`),
    );
    focus.show(car && track ? { game: 'evo', track: track.name, layout: track.layout, car: car.name } : null);
    brief.show(car && track ? { game: 'evo', track: track.name, layout: track.layout, car: car.name } : null);
    train.show(track ? { game: 'evo', track: track.name, layout: track.layout } : null);
    ratings.update(car, track);
    drawTracks();
    drawCars();
    row?.draw();
    auto.draw(s.launched_at, s.running, null);
    if ((s.launched_at != null && Date.now() - s.launched_at < 10 * 60_000) || auto.busy()) watch();
  };

  const watch = () => {
    if (poll !== undefined) clearInterval(poll);
    const t0 = Date.now();
    const tick = async () => {
      try {
        const live: LiveLite = await (await fetch('/api/live')).json();
        await auto.refresh();
        auto.draw(s.launched_at, s.running, live);
        const st = step(s.launched_at, s.running, live);
        if ((st === 'session' && !auto.busy()) || Date.now() - t0 > 10 * 60_000 || !box.isConnected) clearInterval(poll);
      } catch { /* keep polling */ }
    };
    poll = window.setInterval(tick, 2000);
    void tick();
  };

  const reload = async () => {
    try {
      const res = await fetch('/api/evo/launch');
      if (!res.ok) throw new Error(String(res.status));
      s = await res.json();
      [types, , , , world] = await Promise.all([loadEvoTypes(), auto.refresh(), guard.refresh(), opts.refresh(), loadWorld()]);
      const fr = types?.types.find((t) => t.name === FREEROAM);
      if (first) pick = page && fr?.ready ? { mode: 'practice', game_mode: FREEROAM } : firstEvoType(types, s.last_mode); // #143: the type picked last
      first = false;
      tracksBox.id = 'evo-tracks';
      carsBox.id = 'evo-cars';
      if (page) {
        const f = fr?.ready ? fr.free_roam ?? null : null;
        const startAt = (g: string) => { (pick.free_roam ??= {}).spawn = g; bigMap?.redraw(); draw(); };
        bigMap = f && world?.map && world.map_url
          ? worldMap(f, world as World & { map: MapBounds; map_url: string }, { now: () => pick.free_roam?.spawn ?? f.options.spawn ?? '', choose: startAt, size: 'big' })
          : null;
        const todo = f && world ? thingsToDo(f, world, bigMap, startAt) : null;
        const missing = !f
          ? el('p', { class: 'evo-warn' }, fr?.note ?? 'No free roam found: it came with AC EVO 0.10. Start EVO once after updating, then reload this page.')
          : !bigMap ? el('p', { class: 'hint' }, 'EVO\'s map is not in laptrace\'s content cache yet; it is read from content.kspkg on the next refresh.') : null;
        const tips = worldTips(world);
        box.replaceChildren(
          worldHero(f, world),
          el('div', { class: 'fw-main' }, el('div', { class: 'fw-mapcol' }, ...[bigMap?.box, missing, todo].filter((x): x is HTMLElement => !!x)), drive),
          carsBox,
          ...(tips ? [tips] : []));
        draw();
        return;
      }
      // #147: Continue · Favourites · Suggested; a tile fills the Drive panel
      row ??= comboRow({ status: () => s, pick: () => pick, apply: (p, notes) => { pick = p; carNote = notes.join(' '); draw(); } });
      box.replaceChildren(row.box, ratings.box, drive, tracksBox, carsBox);
      draw();
    } catch (e) {
      box.replaceChildren(el('section', { class: 'evo-drive' }, el('h3', {}, 'Drive'), el('p', { class: 'error' }, `Could not read EVO's saves (${e}).`)));
    }
  };
  void reload();
  return box;
}

async function loadOnline(): Promise<Online> {
  try {
    const r = await fetch('/evo/content.json');
    if (r.ok) {
      const j = await r.json();
      return { tracks: j.tracks ?? {}, cars: j.cars ?? {} };
    }
  } catch { /* display data is optional */ }
  return { tracks: {}, cars: {} };
}

function launchOptions(r: EvoContent): HTMLElement {
  const l = r.launch;
  return el(
    'details',
    { class: 'evo-launch' },
    el('summary', {}, `Steam launch options ${l.bridge ? '· start the laptrace bridge ✓' : '· do not start the laptrace bridge'}`),
    el('p', {}, 'Launch runs ', el('code', {}, l.command), '; Steam applies these:'),
    l.options ? el('pre', { class: 'evo-opts' }, l.options) : el('p', { class: 'hint' }, 'No launch options found in Steam.'),
  );
}

/** #/evo/freeroam: free roam (EVO 0.10) on its own page, around EVO's map of the Eifel. */
export async function showEvoFreeRoam(app: HTMLElement) {
  app.replaceChildren(el('p', {}, 'Reading EVO…'));
  const online = await loadOnline();
  app.replaceChildren(
    el('div', { class: 'evo' },
      gameTabs('freeroam'),
      el('p', { class: 'hint fw-crumbs' }, el('a', { href: '#/evo/launch' }, 'Launch EVO'), ' · ', el('a', { href: '#/evo' }, 'EVO content and mods'), ' · ', el('a', { href: '#/evo/setups' }, 'Setups')),
      launcherSection(online, true)));
}

/** #/evo/launch: the launcher, on its own page (#128). */
export async function showEvoLaunch(app: HTMLElement) {
  app.replaceChildren(el('p', {}, 'Reading EVO…'));
  const [online, r] = await Promise.all([
    loadOnline(),
    fetch('/api/evo/content').then((x) => (x.ok ? (x.json() as Promise<EvoContent>) : null)).catch(() => null),
  ]);
  app.replaceChildren(
    el(
      'div',
      { class: 'evo' },
      pageHead({ title: 'Launch EVO', sub: ['Pick car, track, session, weather and start time, then start AC EVO. ', el('a', { href: '#/evo/freeroam' }, 'Free roam'), ' · ', el('a', { href: '#/evo' }, 'EVO content and mods'), ' · ', el('a', { href: '#/evo/setups' }, 'Setups')] }),
      gameTabs('evo'),
      launcherSection(online),
      ...(r ? [launchOptions(r)] : []),
    ),
  );
}

export async function showEvo(app: HTMLElement) {
  app.replaceChildren(el('p', {}, 'Reading EVO content…'));
  let r: EvoContent;
  try {
    const res = await fetch('/api/evo/content');
    if (!res.ok) throw new Error(String(res.status));
    r = await res.json();
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not read EVO content (${e}).`));
    return;
  }
  const inst = r.install;
  const status = inst.found
    ? `Build ${inst.build_id ?? '?'} · content.kspkg ${inst.package_bytes != null ? fmtBytes(inst.package_bytes) : 'missing'}`
    : 'EVO not found';
  let show: Show = 'all';
  let query = '';
  const lists = el('div', { class: 'evo-lists' });
  const draw = () => lists.replaceChildren(table('Cars', r.cars, show, query, false), table('Tracks', r.tracks, show, query, true));
  const search = el('input', { type: 'search', placeholder: 'Filter' }) as HTMLInputElement;
  search.oninput = () => { query = search.value; draw(); };
  const pick = el('select') as HTMLSelectElement;
  for (const [v, t] of [['all', 'All'], ['builtin', 'Built-in'], ['mod', 'Mods'], ['driven', 'Driven']]) pick.append(el('option', { value: v }, t));
  pick.onchange = () => { show = pick.value as Show; draw(); };
  draw();
  app.replaceChildren(
    el(
      'div',
      { class: 'evo' },
      pageHead({ title: 'EVO content', sub: [`${status} · ${inst.dir}`], actions: [el('a', { class: 'btn ghost', href: '#/evo/setups' }, 'Setups'), el('a', { class: 'btn', href: '#/evo/launch' }, 'Launch EVO')] }),
      guardSection(),
      registerSection(),
      modManager(),
      el('p', { class: 'hint' }, 'Built-in list is the game\'s own table; it can name content not yet released.'),
      el('div', { class: 'evo-bar' }, search, pick),
      lists,
      modsSection(r),
    ),
  );
}
