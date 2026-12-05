// Assetto Corsa Competizione in the launcher (#148, ACC half): #/acc/launch.
// Cars and tracks come from the install (server: crates/server/src/acclaunch.rs);
// Launch pre-selects the car and track in ACC's seasonEntity.json (backed up
// first) once ACC has written that file, then starts ACC through Steam.
// Same cards and Drive panel as the EVO and AC pages.

import './acclaunch.css';
import { fmtLap } from './api';
import type { CarStats, LiveLite, Mode } from './evomods';
import { gameTabs } from './aclaunch';
import { pageHead } from './pagehead';
import { briefPanel } from './trackbrief'; // #345
import { loadPics, type Pics } from './launchpics';
import { mountBridgeWarning } from './bridgecheck';
import { DEFAULT_SESSION, sessionHint, sessionPicker, type AccMenuNow, type AccSession } from './accsession';

export interface AccCar { model: number; id: string; name: string; class: string; year: number; stats: CarStats }
export interface AccTrack { id: string; name: string; country: string; length_m: number | null; pits: number | null }
export interface AccStatus {
  found: boolean; writable: boolean; note: string | null; running: boolean; launched_at: number | null;
  cars: AccCar[]; tracks: AccTrack[];
  current: { track: string | null; car: number | null; car_note?: string };
  backups: number[];
  /** Session type (#143): the last one picked here, else ACC's menu. */
  session?: AccSession; menu?: AccMenuNow;
}
export interface AccPick { mode: Mode; car?: string; track?: string }

// ------------------------------------------------------------------ logic (tested)

const same = (a: string | null | undefined, b: string | null | undefined) => (a ?? '').toLowerCase() === (b ?? '').toLowerCase();
const words = (q: string) => q.trim().toLowerCase().split(/\s+/).filter(Boolean);
const matches = (q: string, ...f: (string | number | null | undefined)[]) => { const h = f.join(' ').toLowerCase(); return words(q).every((w) => h.includes(w)); };
export const isDriven = (c: AccCar) => c.stats.laps > 0 || c.stats.races > 0;

/** The first pick: what seasonEntity.json holds (ACC's last car and track). */
export function firstPick(s: AccStatus): AccPick {
  const p: AccPick = { mode: 'practice' };
  const car = s.cars.find((c) => c.model === s.current.car);
  const track = s.tracks.find((t) => same(t.id, s.current.track));
  if (car) p.car = car.id;
  if (track) p.track = track.id;
  return p;
}

/** Classes in ACC's own order. */
const ORDER = ['GT3', 'GT4', 'GT2', 'Cup', 'ST', 'CHL', 'TCX'];
export function accClasses(cars: AccCar[]): [string, number][] {
  const n = new Map<string, number>();
  for (const c of cars) n.set(c.class, (n.get(c.class) ?? 0) + 1);
  const rank = (k: string) => (ORDER.indexOf(k) + 1 || 99);
  return [...n].sort((a, b) => rank(a[0]) - rank(b[0]) || a[0].localeCompare(b[0]));
}

export function filterAccCars(cars: AccCar[], cls: string, q: string): AccCar[] {
  return cars.filter((c) => (!cls || c.class === cls) && matches(q, c.name, c.id, c.class, c.year));
}

export function filterAccTracks(tracks: AccTrack[], q: string): AccTrack[] {
  return tracks.filter((t) => matches(q, t.name, t.id, t.country));
}

export const accTrackLine = (t: AccTrack) => [t.country, t.length_m ? `${(t.length_m / 1000).toFixed(2)} km` : '', t.pits ? `${t.pits} pits` : ''].filter(Boolean).join(' · ');

/** Best lap per track over all cars. */
export function trackBest(cars: AccCar[]): Map<string, { laps: number; best: number }> {
  const m = new Map<string, { laps: number; best: number }>();
  for (const c of cars) for (const b of c.stats.best) {
    const k = b.track.toLowerCase();
    const e = m.get(k) ?? { laps: 0, best: 0 };
    e.laps += b.laps;
    if (b.best_ms && (!e.best || b.best_ms < e.best)) e.best = b.best_ms;
    m.set(k, e);
  }
  return m;
}

/** What to do in ACC after it starts, for the session picked. */
export function menuHint(p: AccPick, writable: boolean): string {
  const where = p.mode === 'race' ? 'Single Player → Quick Race' : 'Single Player → Practice';
  return writable ? `In ACC: ${where}. The car and track should already be picked; check them, then Drive.` : `In ACC: ${where}, then pick the car and track there.`;
}

/** Launched → Connected → On track. */
export function accSteps(launchedAt: number | null, running: boolean, live: LiveLite | null): [string, boolean][] {
  const conn = !!live?.connected && live.game === 'acc';
  return [['Launched', launchedAt != null || running || conn], ['Connected', conn], ['On track', conn && live?.graphics?.status === 2]];
}

// ------------------------------------------------------------------ elements

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function post<T>(url: string, body?: unknown): Promise<T> {
  const r = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
  return r.json();
}

const fmtTime = (ms: number) => new Date(ms).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
/** ACC's own pictures are in its encrypted pak: launchpics.ts draws the cards' pictures. */
const trackPic = (t: AccTrack) => ({ key: `track:${t.id.toLowerCase()}`, label: t.name });
const carPic = (c: AccCar) => ({ key: `car:${c.id.toLowerCase()}`, label: c.name });

function launcher(s0: AccStatus, pics: Pics): HTMLElement {
  let s = s0;
  let pick = firstPick(s);
  let session: AccSession = s.session ?? DEFAULT_SESSION;
  let cls = '';
  let cq = '';
  let tq = '';
  let live: LiveLite | null = null;
  let poll: number | undefined;

  const drive = el('section', { class: 'evo-drive' });
  const brief = briefPanel(); // #345
  const tracksBox = el('section', { class: 'evo-grid-sec', id: 'acc-tracks' });
  const carsBox = el('section', { class: 'evo-grid-sec', id: 'acc-cars' });
  const creditsBox = el('div', {});
  const box = el('div', { class: 'evo-drive-wrap' }, drive, tracksBox, carsBox, creditsBox);
  const msg = el('p', { class: 'evo-msg' });
  const say = (t: string, bad = false) => { msg.textContent = t; msg.className = bad ? 'evo-msg error' : 'evo-msg'; };
  const strip = el('div', { class: 'evo-steps' });
  const drawStrip = () => strip.replaceChildren(...accSteps(s.launched_at, s.running, live).map(([t, on]) => el('span', { class: `evo-step${on ? ' done' : ''}` }, t)));
  const set = (p: Partial<AccPick>) => { pick = { ...pick, ...p }; draw(); };
  const toDrive = () => drive.scrollIntoView({ behavior: 'smooth', block: 'start' });
  const jump = (id: string) => { const b = el('button', { type: 'button', class: 'evo-jump' }, 'choose'); b.onclick = () => document.getElementById(id)?.scrollIntoView({ behavior: 'smooth', block: 'start' }); return b; };
  const search = (value: string, placeholder: string, host: () => HTMLElement, change: (v: string) => void) => {
    const i = el('input', { type: 'search', placeholder, value, 'aria-label': placeholder }) as HTMLInputElement;
    i.oninput = () => {
      change(i.value);
      const again = host().querySelector<HTMLInputElement>('input[type=search]');
      again?.focus();
      again?.setSelectionRange(again.value.length, again.value.length);
    };
    return i;
  };

  const drawTracks = () => {
    const best = trackBest(s.cars);
    const list = filterAccTracks(s.tracks, tq);
    const grid = el('div', { class: 'evo-grid' });
    for (const t of list) {
      const badges = el('div', { class: 'evo-badges' });
      if (same(t.id, s.current.track)) badges.append(el('span', { class: 'evo-tag cur' }, 'Last in ACC'));
      const b = best.get(t.id.toLowerCase());
      if (b) badges.append(el('span', { class: 'evo-tag drv' }, `${b.laps} laps${b.best ? ` · ${fmtLap(b.best)}` : ''}`));
      const card = el('button', { type: 'button', class: `evo-card acc-card${same(t.id, pick.track) ? ' on' : ''}`, title: t.name },
        pics.picture(trackPic(t)),
        el('div', { class: 'evo-card-body' }, el('div', { class: 'evo-card-t' }, t.name), el('div', { class: 'evo-card-s' }, t.id), el('div', { class: 'evo-card-f' }, accTrackLine(t)), badges));
      card.onclick = () => { set({ track: t.id }); toDrive(); };
      grid.append(card);
    }
    tracksBox.replaceChildren(
      el('div', { class: 'evo-sec-head' }, el('h3', {}, 'Tracks ', el('span', { class: 'evo-count' }, String(s.tracks.length))),
        el('div', { class: 'evo-bar' }, search(tq, 'Track or country', () => tracksBox, (v) => { tq = v; drawTracks(); }))),
      list.length ? grid : el('p', { class: 'hint' }, 'Nothing matches.'));
  };

  const drawCars = () => {
    const list = filterAccCars(s.cars, cls, cq);
    const sel = el('select', { 'aria-label': 'Class' }) as HTMLSelectElement;
    sel.append(el('option', { value: '' }, 'All classes'));
    for (const [c, n] of accClasses(s.cars)) sel.append(el('option', { value: c }, `${c} (${n})`));
    sel.value = cls;
    sel.onchange = () => { cls = sel.value; drawCars(); };
    const grid = el('div', { class: 'evo-grid' });
    for (const c of list) {
      const badges = el('div', { class: 'evo-badges' });
      if (c.model === s.current.car) badges.append(el('span', { class: 'evo-tag cur' }, 'Last in ACC'));
      if (isDriven(c)) badges.append(el('span', { class: 'evo-tag drv' }, `${c.stats.laps} laps${c.stats.km ? ` · ${Math.round(c.stats.km)} km` : ''}`));
      const card = el('button', { type: 'button', class: `evo-card acc-card${same(c.id, pick.car) ? ' on' : ''}`, title: c.name },
        pics.picture(carPic(c)),
        el('div', { class: 'evo-card-body' }, el('div', { class: 'evo-card-t' }, c.name), el('div', { class: 'evo-card-s' }, `${c.class} · ${c.year}`), badges));
      card.onclick = () => { set({ car: c.id }); toDrive(); };
      grid.append(card);
    }
    carsBox.replaceChildren(
      el('div', { class: 'evo-sec-head' }, el('h3', {}, 'Cars ', el('span', { class: 'evo-count' }, `${s.cars.length} · ${s.cars.filter(isDriven).length} driven`)),
        el('div', { class: 'evo-bar' }, search(cq, 'Car', () => carsBox, (v) => { cq = v; drawCars(); }), sel)),
      list.length ? grid : el('p', { class: 'hint' }, 'Nothing matches.'));
  };

  const draw = () => {
    const car = s.cars.find((c) => same(c.id, pick.car));
    const track = s.tracks.find((t) => same(t.id, pick.track));
    pick.mode = session.kind === 'practice' || session.kind === 'hotlap' ? 'practice' : 'race';
    const mode = sessionPicker(session, track?.pits, (v) => { session = v; draw(); });
    const fields = el('div', { class: 'evo-fields' },
      el('label', {}, el('span', {}, 'Car'), el('b', {}, car?.name ?? 'None yet'), jump('acc-cars')),
      el('label', {}, el('span', {}, 'Track'), el('b', {}, track?.name ?? 'None yet'), jump('acc-tracks')),
      el('div', { class: 'evo-wrow' }, el('span', {}, 'Session'), mode));

    const launch = el('button', { class: 'btn', type: 'button' }, 'Launch ACC') as HTMLButtonElement;
    const restore = el('button', { class: 'btn ghost', type: 'button' }, 'Restore last backup') as HTMLButtonElement;
    launch.disabled = s.running || (s.writable && (!car || !track));
    restore.disabled = s.running || !s.backups.length;
    launch.onclick = async () => {
      launch.disabled = true;
      try {
        s = await getStatus();
        const r = await post<{ launched_at: number; preselected: boolean; backup: number | null; changed: string[] }>('/api/acc/launch', { car: car?.id, track: track?.id, mode: pick.mode, session });
        s.launched_at = r.launched_at;
        const wrote = !r.preselected ? 'Not pre-selected (start ACC once first).' : r.changed.length ? `${r.changed.map((f) => f.replace('Config/', '')).join(' and ')} written${r.backup ? ` (backup ${fmtTime(r.backup)})` : ''}.` : 'ACC\'s config already had that.';
        say(`${wrote} Steam asked to start ACC. ${sessionHint(session, r.preselected)}`);
        watch();
      } catch (e) {
        say((e as Error).message, true);
        launch.disabled = false;
      }
    };
    restore.onclick = async () => {
      if (!confirm(`Put back ACC's config from ${fmtTime(s.backups[0])}?`)) return;
      try {
        const r = await post<{ changed: string[] }>('/api/acc/restore');
        s = await getStatus();
        pick = firstPick(s);
        draw();
        say(r.changed.length ? 'ACC\'s config is back.' : 'Nothing to put back: it already matches.');
      } catch (e) { say((e as Error).message, true); }
    };
    const out = el('pre', { class: 'evo-opts' });
    const changes = el('details', { class: 'ac-changes' }, el('summary', {}, 'What changes in ACC\'s config'), out) as HTMLDetailsElement;
    changes.ontoggle = async () => {
      if (!changes.open) return;
      try {
        const d = await post<string[]>('/api/acc/preview', { car: car?.id, track: track?.id, mode: pick.mode, session });
        out.textContent = d.length ? d.join('\n') : 'Nothing.';
      } catch (e) { out.textContent = (e as Error).message; }
    };

    drawStrip();
    brief.show(car && track ? { game: 'acc', track: track.id, layout: '', car: car.id } : null);
    drive.replaceChildren(
      el('h3', {}, 'Drive'), fields, brief.box,
      el('div', { class: 'evo-actions ac-actions' }, launch, restore, strip),
      s.running ? el('p', { class: 'evo-warn' }, 'ACC is running. Close it to launch from here.')
        : el('p', { class: 'hint' }, s.writable ? 'Writes the car and track into ACC\'s seasonEntity.json and the session into its menuSettings.json (both backed up first), then starts ACC through Steam.' : 'Starts ACC through Steam.'),
      ...(s.note ? [el('p', { class: 'evo-warn acc-once' }, s.note)] : []),
      ...(s.writable && s.current.car_note ? [el('p', { class: 'evo-warn' }, `Car: ${s.current.car_note}. Only the track will be pre-selected.`)] : []),
      el('p', { class: 'hint' }, sessionHint(session, s.writable)),
      msg,
      ...(s.writable ? [changes] : []),
      el('p', { class: 'hint' }, `Backups: ${s.backups.length}${s.backups.length ? `, last ${fmtTime(s.backups[0])}` : ''}.`),
      pics.toolbox([...(car ? [carPic(car)] : []), ...(track ? [trackPic(track)] : [])], draw));
    drawTracks();
    drawCars();
    creditsBox.replaceChildren(pics.credits());
  };

  const watch = () => {
    if (poll !== undefined) clearInterval(poll);
    const t0 = Date.now();
    const tick = async () => {
      if (!box.isConnected) { clearInterval(poll); return; }
      try { live = await (await fetch('/api/live')).json(); } catch { /* keep polling */ }
      drawStrip();
      if (accSteps(s.launched_at, s.running, live)[2][1] || Date.now() - t0 > 10 * 60_000) clearInterval(poll);
    };
    poll = window.setInterval(tick, 2000);
    void tick();
  };

  draw();
  if (s.launched_at != null && Date.now() - s.launched_at < 10 * 60_000) watch();
  return box;
}

async function getStatus(): Promise<AccStatus> {
  const r = await fetch('/api/acc/launch');
  if (!r.ok) throw new Error((await r.text()) || String(r.status));
  return r.json();
}

/** #/acc/launch */
export async function showAccLaunch(app: HTMLElement) {
  const body = el('div', {}, el('p', { class: 'hint' }, 'Reading ACC…'));
  app.replaceChildren(el('div', { class: 'evo' }, pageHead({ title: 'Launch ACC', sub: 'Pick car, track and session, then start Assetto Corsa Competizione.' }), gameTabs('acc'), body));
  try {
    const [s, pics] = await Promise.all([getStatus(), loadPics('acc')]);
    body.replaceChildren(s.found ? launcher(s, pics) : el('p', { class: 'error' }, 'ACC was not found on this machine (set LAPTRACE_ACC_ROOT).'));
    mountBridgeWarning(body, 'acc');
  } catch (e) {
    body.replaceChildren(el('p', { class: 'error' }, `Could not read ACC (${(e as Error).message}).`));
  }
}
