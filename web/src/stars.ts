// Stars and favourite combos (#147). Stars on car and track cards (the EVO
// launcher, the EVO content list, the track page), a Starred filter for the
// launcher grids, and a row above them: Continue (last launch), saved
// Favourites and Suggested (nearest its next mastery level). A tile fills the
// Drive panel; it never launches. Kept on the server (/api/stars) so the phone
// and the desktop agree.

import './stars.css';
import type { EvoCar, EvoTrack, LaunchStatus, Mode, Pick } from './evomods';
import { closest, evoCar, getMastery, LEVEL_NAME, fmtGap, type Combo as MasteryCombo } from './mastery';
import { challenge, launcherCombo, takeFill, tileWhy, watchChallenge } from './challenge';

export type Kind = 'car' | 'track';

/** A launcher pick as saved: everything needed to fill the Drive panel again. */
export interface Combo {
  mode?: Mode;
  /** 'ac' for an Assetto Corsa favourite (#148); absent = EVO. */
  game?: 'ac';
  /** EVO's car id (stable); `car` is the per-profile GUID it had then. */
  car_id?: string;
  car?: string;
  track?: string;
  weather?: number;
  time?: string;
  laps?: number;
  opponents?: number;
}

export interface Favourite { id: number; name: string; combo: Combo; created_ms: number }
/** `favourites` is EVO's; AC's (#148) are apart, so no EVO page can launch one. */
export interface Stars { cars: string[]; tracks: string[]; favourites: Favourite[]; acFavourites?: Favourite[]; last: Combo | null }

/** The server's one list of favourites, by game. */
export function byGame(s: Stars): Stars {
  return { ...s, favourites: s.favourites.filter((f) => f.combo.game !== 'ac'), acFavourites: s.favourites.filter((f) => f.combo.game === 'ac') };
}

// ------------------------------------------------------------------ keys and filters (tested)

export function carKey(game: string, id: string): string {
  return `${game}:${id}`.toLowerCase();
}

/** `layout` '' stars every layout of the track. */
export function trackKey(game: string, track: string, layout: string): string {
  return `${game}:${track}|${layout}`.toLowerCase();
}

export function isStarred(s: Stars | null, kind: Kind, key: string): boolean {
  return !!s && (kind === 'car' ? s.cars : s.tracks).includes(key);
}

/** A layout is starred on its own, or through its whole track. */
export function trackStarred(s: Stars | null, game: string, track: string, layout: string): boolean {
  return isStarred(s, 'track', trackKey(game, track, layout)) || isStarred(s, 'track', trackKey(game, track, ''));
}

export function starredCars(s: Stars | null, cars: EvoCar[]): EvoCar[] {
  return cars.filter((c) => isStarred(s, 'car', carKey('evo', c.id)));
}

export function starredTracks(s: Stars | null, tracks: EvoTrack[]): EvoTrack[] {
  return tracks.filter((t) => trackStarred(s, 'evo', t.name, t.layout));
}

export function withStar(s: Stars | null, kind: Kind, key: string, on: boolean): Stars {
  const base: Stars = s ?? { cars: [], tracks: [], favourites: [], last: null };
  const list = kind === 'car' ? base.cars : base.tracks;
  const next = on ? (list.includes(key) ? list : [...list, key]) : list.filter((k) => k !== key);
  return kind === 'car' ? { ...base, cars: next } : { ...base, tracks: next };
}

// ------------------------------------------------------------------ tiles (tested)

const tod = (t: [number, number] | null | undefined) => (t ? `${String(t[0]).padStart(2, '0')}:${String(t[1]).padStart(2, '0')}` : undefined);

/** The whole pick as it would launch: what was chosen, else what EVO's saves already say. */
export function comboFromPick(s: LaunchStatus, p: Pick): Combo {
  const m = s.modes.find((x) => x.mode === p.mode);
  const cur = m?.current;
  const guid = p.car ?? s.cars.find((c) => c.selected)?.guid ?? undefined;
  const car = s.cars.find((c) => c.guid && c.guid === guid);
  const out: Combo = { mode: p.mode };
  if (car) { out.car_id = car.id; out.car = car.guid!; }
  const track = p.track ?? cur?.track ?? undefined;
  if (track) out.track = track;
  const weather = p.weather ?? s.weather;
  if (weather != null) out.weather = weather;
  const time = p.time ?? tod(cur?.time);
  if (time) out.time = time;
  if (p.mode === 'race') {
    const laps = p.laps ?? cur?.laps;
    if (laps != null) out.laps = laps;
    const ai = p.opponents ?? cur?.opponents;
    if (ai != null) out.opponents = ai;
  }
  return out;
}

/**
 * The Drive panel's pick for a saved combo, on top of the current one. Only
 * what EVO can still take is kept: a car without a GUID or a track laptrace
 * cannot write leaves the current choice, with a note why.
 */
export function pickFromCombo(s: LaunchStatus, cur: Pick, c: Combo): { pick: Pick; notes: string[] } {
  const notes: string[] = [];
  const modeOk = c.mode && s.modes.find((m) => m.mode === c.mode)?.found;
  const mode: Mode = modeOk ? c.mode! : cur.mode;
  const pick: Pick = mode === cur.mode ? { ...cur } : { mode, car: cur.car, weather: cur.weather };
  pick.mode = mode;
  if (c.car_id || c.car) {
    const car = s.cars.find((x) => (c.car_id ? x.id === c.car_id : x.guid === c.car));
    if (!car) notes.push('That car is not in EVO any more.');
    else if (!car.guid || s.car_note) notes.push(`${car.name} can't be pre-selected yet: pick it once in EVO.`);
    else pick.car = car.guid;
  }
  const ms = s.modes.find((m) => m.mode === mode);
  if (c.track) {
    const t = ms?.tracks.find((x) => x.key === c.track);
    if (!t) notes.push(`That track is not in EVO's ${mode} list.`);
    else if (!t.writable) notes.push(`${t.name} ${t.layout}: pick it once in EVO first.`);
    else pick.track = t.key;
  }
  if (c.weather != null && c.weather >= 0 && c.weather < s.weather_names.length && (c.weather !== 7 || s.weather === 7)) pick.weather = c.weather;
  if (c.time && /^\d{2}:\d{2}$/.test(c.time)) pick.time = c.time;
  if (mode === 'race') {
    if (c.laps != null && c.laps >= 1 && c.laps <= 200) pick.laps = c.laps;
    if (c.opponents != null) {
      const t = ms?.tracks.find((x) => x.key === pick.track) ;
      const max = (t?.max_drivers ?? ms?.max_drivers ?? 20) - 1;
      pick.opponents = Math.max(0, Math.min(c.opponents, max));
    }
  }
  return { pick, notes };
}

/** "BMW M4 GT3 Evo", "Kyalami GP", "Race · 5 laps · 9 AI · 15:00". */
export function comboLines(s: LaunchStatus, c: Combo): { car: string; track: string; rest: string } {
  const car = s.cars.find((x) => (c.car_id ? x.id === c.car_id : x.guid === c.car));
  const t = s.modes.flatMap((m) => m.tracks).find((x) => x.key === c.track);
  const rest = [
    c.mode === 'race' ? 'Race' : c.mode === 'practice' ? 'Practice' : '',
    c.mode === 'race' && c.laps != null ? `${c.laps} laps` : '',
    c.mode === 'race' && c.opponents != null ? `${c.opponents} AI` : '',
    c.weather != null ? s.weather_names[c.weather] ?? '' : '',
    c.time ?? '',
  ].filter(Boolean).join(' · ');
  return {
    car: car?.name ?? (c.car_id || c.car ? 'Car not found' : 'Car as in EVO'),
    track: t ? `${t.name} ${t.layout}`.trim() : c.track ? c.track.replace('|', ' ') : 'Track as in EVO',
    rest,
  };
}

/** Default name for a new favourite. */
export function favouriteName(s: LaunchStatus, c: Combo): string {
  const l = comboLines(s, c);
  return `${l.car} · ${l.track}`.slice(0, 60);
}

export interface Suggestion { combo: Combo; why: string }

/**
 * EVO combos nearest their next level that the launcher can fill: the car has
 * a GUID and the track is writable for practice.
 */
export function suggestions(s: LaunchStatus, combos: MasteryCombo[], k = 2): Suggestion[] {
  const practice = s.modes.find((m) => m.mode === 'practice');
  if (!practice?.found) return [];
  const out: Suggestion[] = [];
  for (const mc of closest(combos.filter((c) => c.game === 'evo'), Infinity)) {
    const car = s.cars.find((c) => c.guid && evoCar([mc], c.name).length);
    const t = practice.tracks.find((x) => x.writable && x.name.toLowerCase() === mc.track.toLowerCase()
      && (x.layout.toLowerCase() === mc.layout.toLowerCase() || !mc.layout));
    if (!car || !t) continue;
    out.push({ combo: { mode: 'practice', car_id: car.id, car: car.guid!, track: t.key }, why: `${fmtGap(mc.next!.gap_ms)} to ${LEVEL_NAME[mc.next!.level]}` });
    if (out.length >= k) break;
  }
  return out;
}

// ------------------------------------------------------------------ store

let cache: Stars | null = null;
let loading: Promise<Stars | null> | null = null;
const listeners = new Set<() => void>();

function notify() {
  document.querySelectorAll<HTMLElement>('.star[data-kind]').forEach(paint);
  for (const f of listeners) f();
}

export function stars(): Stars | null {
  return cache;
}

export function loadStars(force = false): Promise<Stars | null> {
  if (!loading || force) {
    loading = fetch('/api/stars').then((r) => (r.ok ? r.json() as Promise<Stars> : null)).catch(() => null).then((s) => {
      if (s) { cache = byGame(s); notify(); }
      return cache;
    });
  }
  return loading;
}

/** Called on every change of the stars; returns the unsubscribe. */
export function onStars(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

async function send(method: string, url: string, body?: unknown): Promise<void> {
  const r = await fetch(url, { method, headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
  cache = byGame(await r.json());
  notify();
}

export async function setStar(kind: Kind, key: string, on: boolean): Promise<void> {
  const before = cache;
  cache = withStar(cache, kind, key, on);
  notify();
  try {
    await send('PUT', '/api/stars', { kind, key, on });
  } catch {
    cache = before;
    notify();
  }
}

export const saveFavourite = (name: string, combo: Combo) => send('POST', '/api/stars/favourites', { name, combo });
export const deleteFavourite = (id: number) => send('DELETE', `/api/stars/favourites/${id}`);
/** The pick as launched, for Continue. Best effort. */
export const rememberLaunch = (combo: Combo) => send('PUT', '/api/stars/last', { combo }).catch(() => {});

// ------------------------------------------------------------------ elements

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function paint(b: HTMLElement) {
  const kind = b.dataset.kind as Kind;
  const key = b.dataset.key!;
  const on = kind === 'track' && b.dataset.track
    ? trackStarred(cache, b.dataset.game!, b.dataset.track, b.dataset.layout ?? '')
    : isStarred(cache, kind, key);
  b.classList.toggle('on', on);
  b.textContent = on ? '★' : '☆';
  b.title = on ? 'Starred. Click to unstar' : 'Star';
  b.setAttribute('aria-pressed', String(on));
}

/**
 * A star toggle. On a card (itself a button) it is a span with role=button, so
 * a click stars without picking the card. For a track layout pass `layout`
 * info so a whole-track star shows on it too.
 */
export function starToggle(kind: Kind, key: string, opts: { track?: { game: string; track: string; layout: string }; big?: boolean } = {}): HTMLElement {
  const b = el('span', { class: `star${opts.big ? ' big' : ''}`, role: 'button', tabindex: '0', 'data-kind': kind, 'data-key': key });
  if (opts.track) { b.dataset.game = opts.track.game; b.dataset.track = opts.track.track; b.dataset.layout = opts.track.layout; }
  const flip = (e: Event) => {
    e.preventDefault();
    e.stopPropagation();
    // unstarring a layout starred through its whole track unstars the track
    const own = isStarred(cache, kind, key);
    if (!own && opts.track && trackStarred(cache, opts.track.game, opts.track.track, opts.track.layout)) {
      void setStar('track', trackKey(opts.track.game, opts.track.track, ''), false);
    } else void setStar(kind, key, !own);
  };
  b.addEventListener('click', flip);
  b.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') flip(e); });
  paint(b);
  if (!cache) void loadStars();
  return b;
}

/** "★ Starred" filter chip. */
export function starredFilter(on: boolean, change: (on: boolean) => void): HTMLElement {
  const b = el('button', { type: 'button', class: `btn ghost star-filter${on ? ' on' : ''}`, 'aria-pressed': String(on), title: 'Only starred' }, on ? '★ Starred' : '☆ Starred');
  b.onclick = () => change(!on);
  return b;
}

export interface RowHooks {
  status: () => LaunchStatus;
  pick: () => Pick;
  /** Fill the Drive panel; `notes` say what could not be taken. */
  apply: (p: Pick, notes: string[]) => void;
}

/** Continue · Favourites · Suggested, above the launcher grids. Call draw() when the pick changes. */
export function comboRow(h: RowHooks): { box: HTMLElement; draw: () => void } {
  const box = el('section', { class: 'combo-row' });
  let suggested: Suggestion[] = [];
  let off = () => {};

  const tile = (label: string, c: Combo, cls: string, extra?: HTMLElement, why?: string) => {
    const s = h.status();
    const l = comboLines(s, c);
    const t = el('button', { type: 'button', class: `combo-tile ${cls}` },
      el('span', { class: 'combo-k' }, label),
      el('span', { class: 'combo-car' }, l.car),
      el('span', { class: 'combo-track' }, l.track),
      ...(why ? [el('span', { class: 'combo-why' }, why)] : []),
      ...(l.rest ? [el('span', { class: 'combo-rest' }, l.rest)] : []),
      ...(extra ? [extra] : []));
    t.onclick = () => { const r = pickFromCombo(s, h.pick(), c); h.apply(r.pick, r.notes); };
    return t;
  };

  const draw = () => {
    if (!box.isConnected && box.childElementCount) { off(); return; }
    const s = h.status();
    const st = cache;
    const tiles: HTMLElement[] = [];
    const ch = challenge()?.current ?? null, cc = launcherCombo(ch, 'evo', s); // #166
    if (ch && cc) tiles.push(tile('Weekly challenge', cc, `chal${ch.met_at != null ? ' met' : ''}`, undefined, tileWhy(ch)));
    if (st?.last) tiles.push(tile('Continue', st.last, 'cont'));
    for (const f of st?.favourites ?? []) {
      const del = el('span', { class: 'combo-del', role: 'button', tabindex: '0', title: `Delete "${f.name}"` }, '×');
      const kill = (e: Event) => {
        e.preventDefault();
        e.stopPropagation();
        if (confirm(`Delete the favourite "${f.name}"?`)) void deleteFavourite(f.id).catch((x) => alert(String(x)));
      };
      del.addEventListener('click', kill);
      del.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') kill(e); });
      tiles.push(tile(f.name, f.combo, 'fav', del));
    }
    for (const g of suggested) tiles.push(tile('Suggested', g.combo, 'sug', undefined, g.why));
    const save = el('button', { type: 'button', class: 'combo-tile combo-save', title: 'Save the current pick as a favourite' }, el('span', { class: 'combo-plus' }, '+'), el('span', { class: 'combo-k' }, 'Save this pick'));
    save.onclick = async () => {
      const c = comboFromPick(s, h.pick());
      const name = prompt('Name this favourite', favouriteName(s, c))?.trim();
      if (!name) return;
      try { await saveFavourite(name.slice(0, 60), c); } catch (e) { alert(`Could not save: ${(e as Error).message}`); }
    };
    tiles.push(save);
    box.replaceChildren(el('div', { class: 'combo-tiles' }, ...tiles));
  };

  off = onStars(draw);
  watchChallenge(box, () => { // #166: home's "Fill in the launcher"
    const cc = launcherCombo(challenge()?.current ?? null, 'evo', h.status());
    if (!takeFill('evo')) return draw();
    if (cc) { const r = pickFromCombo(h.status(), h.pick(), cc); h.apply(r.pick, r.notes); } else h.apply(h.pick(), ['The weekly challenge\'s car or track cannot be pre-selected: pick it once in EVO.']);
  }, true);
  void loadStars();
  getMastery().then((m) => { suggested = suggestions(h.status(), m.combos); draw(); }).catch(() => {});
  return { box, draw };
}
