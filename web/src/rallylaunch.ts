// Assetto Corsa Rally in the launcher (#76, #151): #/rally/launch.
// Stages and cars come from the game's file manifest (server:
// crates/server/src/rallylaunch.rs). AC Rally keeps its event setup in its
// save, so Drive starts the game to its menu and says what to pick there;
// before that it arms the co-driver (pace notes) and the shakers.
// Same tabs, cards and Drive panel as the EVO, AC and ACC pages.

import './rallylaunch.css';
import { fmtLap } from './api';
import type { LiveLite } from './evomods';
import { gameTabs } from './aclaunch';
import { pageHead } from './pagehead';
import { loadPics, type Pics, type PicSpec } from './launchpics';
import { mountBridgeWarning } from './bridgecheck';
import { briefPanel } from './trackbrief'; // #345 stage brief for a new car/stage
import { surfaceTag } from './rallysurface'; // surface read from the game's road materials (#76)

export interface RallyStage { id: string; location: string; rally: string; name: string; variant: string; surface: string; surface_mix?: string | null; surface_from?: string }
export interface RallyCar { id: string; name: string; group: string }
export interface RallyRecent {
  track: string; layout: string; car: string; runs: number; best_ms: number | null; last: number; length_m: number;
  stage: string | null; location: string | null; car_id: string | null;
}
export interface RallyStatus {
  found: boolean; from_manifest: boolean; running: boolean; busy: string | null; launched_at: number | null;
  stages: RallyStage[]; cars: RallyCar[]; recent: RallyRecent[];
}
/** Catalogue ids, plus the name a run was recorded under when picked from Continue (for its pace notes). */
export interface RallyPick { stage?: string; car?: string; track?: string; layout?: string; carName?: string }
export interface Arm { codriver: boolean; shakers: boolean }

// ------------------------------------------------------------------ logic (tested)

const words = (q: string) => q.trim().toLowerCase().split(/\s+/).filter(Boolean);
const matches = (q: string, ...f: (string | null | undefined)[]) => { const h = f.join(' ').toLowerCase(); return words(q).every((w) => h.includes(w)); };

/** Continue from the newest run; nothing picked before any. */
export function firstPick(s: RallyStatus): RallyPick {
  const r = s.recent[0];
  return r ? fromRecent(r) : {};
}

export function fromRecent(r: RallyRecent): RallyPick {
  const p: RallyPick = { track: r.track, layout: r.layout, carName: r.car };
  if (r.stage) p.stage = r.stage;
  if (r.car_id) p.car = r.car_id;
  return p;
}

/** The recorded run a pick stands for (for its pace notes): the one picked, else one of the same stage. */
export function recordedFor(p: RallyPick, recent: RallyRecent[]): { track: string; layout: string } | null {
  if (p.track != null) return { track: p.track, layout: p.layout ?? '' };
  const r = p.stage ? recent.find((x) => x.stage === p.stage) : undefined;
  return r ? { track: r.track, layout: r.layout } : null;
}

/** Rallies in the catalogue's order, with how many stages each. */
export function rallies(stages: RallyStage[]): [string, number][] {
  const n = new Map<string, number>();
  for (const s of stages) n.set(s.rally, (n.get(s.rally) ?? 0) + 1);
  return [...n];
}

export function groups(cars: RallyCar[]): [string, number][] {
  const n = new Map<string, number>();
  for (const c of cars) n.set(c.group, (n.get(c.group) ?? 0) + 1);
  return [...n];
}

export function filterStages(stages: RallyStage[], rally: string, q: string): RallyStage[] {
  return stages.filter((s) => (!rally || s.rally === rally) && matches(q, s.rally, s.name, s.variant, s.surface));
}

export function filterCars(cars: RallyCar[], group: string, q: string): RallyCar[] {
  return cars.filter((c) => (!group || c.group === group) && matches(q, c.name, c.group));
}

export const stageTitle = (s: RallyStage) => (s.variant ? `${s.name} · ${s.variant}` : s.name);

/** Runs and best per catalogue stage, per location, and runs per car. */
export function driven(recent: RallyRecent[]) {
  const stage = new Map<string, { runs: number; best: number | null }>();
  const location = new Map<string, number>();
  const car = new Map<string, number>();
  for (const r of recent) {
    if (r.stage) {
      const e = stage.get(r.stage) ?? { runs: 0, best: null };
      e.runs += r.runs;
      if (r.best_ms != null && (e.best == null || r.best_ms < e.best)) e.best = r.best_ms;
      stage.set(r.stage, e);
    }
    if (r.location) location.set(r.location, (location.get(r.location) ?? 0) + r.runs);
    if (r.car_id) car.set(r.car_id, (car.get(r.car_id) ?? 0) + r.runs);
  }
  return { stage, location, car };
}

/** What Drive changes before starting: [what, on] for each setting not already as wanted. */
export function armPlan(now: Arm, want: Arm): [keyof Arm, boolean][] {
  return (['codriver', 'shakers'] as const).filter((k) => now[k] !== want[k]).map((k) => [k, want[k]]);
}

/** The pace-notes line under the co-driver box. */
export function notesLine(rec: { track: string } | null, notes: number | null): string {
  if (!rec) return 'No notes for this stage yet: laptrace writes them from your first finished run.';
  if (notes == null) return `No notes for ${rec.track} yet: laptrace writes them from your first finished run.`;
  return notes ? `${notes} pace notes for ${rec.track}, from your best run.` : `Your runs of ${rec.track} gave no notes.`;
}

/** What to pick in AC Rally's menu (the server says the same after Drive). */
export function menuHint(stage: RallyStage | undefined, car: RallyCar | undefined, p: RallyPick): string {
  const s = stage ? `${stage.rally} · ${stage.name}${stage.variant ? `, ${stage.variant}` : ''}` : p.track;
  const c = car?.name ?? p.carName;
  if (s && c) return `AC Rally opens at its menu: pick Single Stage, ${s}, and the ${c}.`;
  if (s) return `AC Rally opens at its menu: pick Single Stage, ${s}, and a car.`;
  if (c) return `AC Rally opens at its menu: pick a stage and the ${c}.`;
  return 'AC Rally opens at its menu: pick a stage and a car there.';
}

/** Launched → Connected → On stage. */
export function rallySteps(launchedAt: number | null, running: boolean, live: LiveLite | null): [string, boolean][] {
  const conn = !!live?.connected && live.game === 'rally';
  return [['Launched', launchedAt != null || running || conn], ['Connected', conn], ['On stage', conn && live?.graphics?.status === 2]];
}

/** Two letters for a picture-less card. */
export const initials = (name: string) => name.split(/[\s·,-]+/).filter((w) => /^[A-Z0-9À-Þ]/.test(w)).map((w) => w[0]).join('').slice(0, 3);

// ------------------------------------------------------------------ elements

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function send<T>(method: string, url: string, body?: unknown): Promise<T> {
  const r = await fetch(url, { method, headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
  return r.json();
}

const getJson = async <T>(url: string): Promise<T | null> => { try { const r = await fetch(url); return r.ok ? r.json() : null; } catch { return null; } };
const ago = (ms: number) => new Date(ms).toLocaleDateString([], { day: 'numeric', month: 'short' });

/** No art of AC Rally's stages or cars is readable outside its paks: launchpics.ts draws the pictures. */
const stagePic = (st: RallyStage): PicSpec => ({ key: `stage:${st.id}`, also: [`location:${st.location}`], label: `${st.name} ${st.variant}`, cls: surfCls(st.surface) });
const carPic = (c: RallyCar): PicSpec => ({ key: `car:${c.id}`, label: c.name });
/** A recorded stage whose cut is not known: its location's photo and line. */
const recentPic = (label: string, location: string | null | undefined): PicSpec => ({ key: `location:${location ?? ''}`, label });
const surfCls = (s: string) => `rl-surf-${s.replace(/[^a-z]/g, '')}`;

function launcher(s0: RallyStatus, pics: Pics): HTMLElement {
  let s = s0;
  let pick = firstPick(s);
  let rally = '';
  let sq = '';
  let group = '';
  let cq = '';
  let live: LiveLite | null = null;
  let poll: number | undefined;
  let arm: Arm = { codriver: true, shakers: false };
  let armNow: Arm | null = null;
  let notes: { key: string; n: number | null } | null = null;

  const hero = el('section', { class: 'evo-drive rl-hero' });
  const brief = briefPanel(); // #345
  const cont = el('section', { class: 'evo-grid-sec rl-cont' });
  const stagesBox = el('section', { class: 'evo-grid-sec', id: 'rl-stages' });
  const carsBox = el('section', { class: 'evo-grid-sec', id: 'rl-cars' });
  const creditsBox = el('div', {});
  const box = el('div', { class: 'evo-drive-wrap' }, hero, cont, stagesBox, carsBox, creditsBox);
  const msg = el('p', { class: 'evo-msg' });
  const say = (t: string, bad = false) => { msg.textContent = t; msg.className = bad ? 'evo-msg error' : 'evo-msg'; };
  const strip = el('div', { class: 'evo-steps' });
  const drawStrip = () => strip.replaceChildren(...rallySteps(s.launched_at, s.running, live).map(([t, on]) => el('span', { class: `evo-step${on ? ' done' : ''}` }, t)));
  const set = (p: RallyPick) => { pick = p; draw(); hero.scrollIntoView({ behavior: 'smooth', block: 'start' }); };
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
  const select = (all: string, opts: [string, number][], value: string, label: string, change: (v: string) => void) => {
    const sel = el('select', { 'aria-label': label }) as HTMLSelectElement;
    sel.append(el('option', { value: '' }, all));
    for (const [k, n] of opts) sel.append(el('option', { value: k }, `${k} (${n})`));
    sel.value = value;
    sel.onchange = () => change(sel.value);
    return sel;
  };

  const loadNotes = async () => {
    const rec = recordedFor(pick, s.recent);
    const key = rec ? `${rec.track}|${rec.layout}` : '';
    if (notes?.key === key) return;
    notes = { key, n: null };
    if (rec) {
      const r = await getJson<{ notes: unknown[] }>(`/api/pacenotes?track=${encodeURIComponent(rec.track)}&layout=${encodeURIComponent(rec.layout)}`);
      if (notes.key === key) notes.n = r ? r.notes.length : null;
    }
    drawHero();
  };

  const drawHero = () => {
    const stage = s.stages.find((x) => x.id === pick.stage);
    const car = s.cars.find((x) => x.id === pick.car);
    const stageName = stage ? stageTitle(stage) : pick.track ?? 'No stage yet';
    const carName = car?.name ?? pick.carName ?? 'No car yet';
    const chips = el('div', { class: 'evo-badges rl-chips' },
      ...(stage ? [el('span', { class: 'evo-tag' }, stage.rally), surfaceTag({ surface: stage.surface, mix: stage.surface_mix, from: stage.surface_from })] : []),
      ...(car ? [el('span', { class: 'evo-tag' }, car.group)] : []));
    const heroPics = el('div', { class: 'rl-hero-pics' },
      el('figure', {}, pics.picture(stage ? stagePic(stage) : recentPic(stageName, s.recent.find((r) => r.track === pick.track && r.layout === pick.layout)?.location)), el('figcaption', {}, el('b', {}, stageName), ' ', jump('rl-stages'))),
      el('figure', {}, pics.picture(car ? carPic(car) : { key: 'car:', label: carName }), el('figcaption', {}, el('b', {}, carName), ' ', jump('rl-cars'))));

    const rec = recordedFor(pick, s.recent);
    brief.show(rec && (car?.name ?? pick.carName) ? { game: 'rally', track: rec.track, layout: rec.layout, car: car?.name ?? pick.carName ?? '' } : null);
    const check = (k: keyof Arm, label: string, sub: string) => {
      const i = el('input', { type: 'checkbox' }) as HTMLInputElement;
      i.checked = arm[k];
      i.onchange = () => { arm = { ...arm, [k]: i.checked }; };
      return el('label', { class: 'rl-arm' }, i, el('span', {}, el('b', {}, label), el('small', {}, sub)));
    };
    const focus = el('div', { class: 'rl-focus' },
      el('h4', {}, 'For this stage'),
      check('codriver', 'Co-driver reads pace notes', notesLine(rec, notes?.key === (rec ? `${rec.track}|${rec.layout}` : '') ? notes.n : null)),
      check('shakers', 'Shakers on', armNow ? (armNow.shakers ? 'On now.' : 'Off now.') : ''));

    const drive = el('button', { class: 'btn rl-drive', type: 'button' }, 'DRIVE') as HTMLButtonElement;
    drive.disabled = s.running || !!s.busy;
    drive.onclick = async () => {
      drive.disabled = true;
      try {
        const r = await send<{ launched_at: number; hint: string }>('POST', '/api/rally/launch', { stage: pick.stage ?? pick.track, car: pick.car ?? pick.carName });
        s.launched_at = r.launched_at;
        const done = await applyArm();
        say(`Steam asked to start AC Rally.${done ? ` ${done}` : ''} ${r.hint}`);
        watch();
      } catch (e) {
        say((e as Error).message, true);
        drive.disabled = s.running || !!s.busy;
      }
    };
    drawStrip();
    hero.replaceChildren(
      el('div', { class: 'rl-hero-top' }, heroPics, el('div', { class: 'rl-hero-side' }, chips, focus)),
      brief.box,
      el('div', { class: 'evo-actions rl-actions' }, drive, strip),
      s.running ? el('p', { class: 'evo-warn' }, 'AC Rally is running. Pick the stage in the game.')
        : s.busy ? el('p', { class: 'evo-warn' }, `${s.busy} is running. Close it to start AC Rally.`)
          : el('p', { class: 'hint' }, menuHint(stage, car, pick)),
      msg,
      el('p', { class: 'hint rl-why' }, 'laptrace cannot pick the stage or car for you: AC Rally keeps them in its save, not in a file laptrace can write. Nothing in the game folder is changed.'),
      pics.toolbox([...(stage ? [stagePic(stage)] : []), ...(car ? [carPic(car)] : [])], draw));
  };

  /** Turn the co-driver and shakers to what the boxes say. */
  const applyArm = async (): Promise<string> => {
    const plan = armPlan(armNow ?? { codriver: !arm.codriver, shakers: !arm.shakers }, arm);
    const said: string[] = [];
    for (const [k, on] of plan) {
      try {
        if (k === 'codriver') {
          const c = await send<Record<string, unknown>>('GET', '/api/codriver/settings');
          await send('PUT', '/api/codriver/settings', { ...c, enabled: on });
          said.push(`Co-driver ${on ? 'on' : 'off'}.`);
        } else {
          const sh = await send<{ config: Record<string, unknown> }>('GET', '/api/shaker');
          await send('PUT', '/api/shaker/config', { ...sh.config, enabled: on });
          said.push(`Shakers ${on ? 'on' : 'off'}.`);
        }
      } catch (e) { said.push(`${k === 'codriver' ? 'Co-driver' : 'Shakers'}: ${(e as Error).message}`); }
    }
    armNow = { ...arm };
    return said.join(' ');
  };

  const drawCont = () => {
    if (!s.recent.length) {
      cont.replaceChildren(el('h3', {}, 'Continue'), el('p', { class: 'hint' }, 'Stages you finish show here, with your best time.'));
      return;
    }
    const row = el('div', { class: 'rl-row' });
    for (const r of s.recent.slice(0, 8)) {
      const on = pick.track === r.track && pick.layout === r.layout && pick.carName === r.car;
      const t = el('button', { type: 'button', class: `evo-card rl-tile${on ? ' on' : ''}`, title: `${r.track} · ${r.car}` },
        el('div', { class: 'evo-card-body' },
          el('div', { class: 'evo-card-t' }, r.track),
          el('div', { class: 'evo-card-s' }, r.car),
          el('div', { class: 'evo-card-f drv' }, `${r.runs} run${r.runs === 1 ? '' : 's'}${r.best_ms ? ` · best ${fmtLap(r.best_ms)}` : ''} · ${ago(r.last)}`)));
      t.onclick = () => set(fromRecent(r));
      row.append(t);
    }
    cont.replaceChildren(el('div', { class: 'evo-sec-head' }, el('h3', {}, 'Continue'), el('a', { href: '#/stages', class: 'evo-jump' }, 'all stage runs')), row);
  };

  const drawStages = () => {
    const d = driven(s.recent);
    const list = filterStages(s.stages, rally, sq);
    const grid = el('div', { class: 'evo-grid' });
    for (const st of list) {
      const badges = el('div', { class: 'evo-badges' }, surfaceTag({ surface: st.surface, mix: st.surface_mix, from: st.surface_from }));
      const b = d.stage.get(st.id);
      if (b) badges.append(el('span', { class: 'evo-tag drv' }, `${b.runs} runs${b.best ? ` · ${fmtLap(b.best)}` : ''}`));
      else if (d.location.get(st.location)) badges.append(el('span', { class: 'evo-tag' }, 'driven here'));
      const card = el('button', { type: 'button', class: `evo-card rl-card${st.id === pick.stage ? ' on' : ''}`, title: stageTitle(st) },
        pics.picture(stagePic(st)),
        el('div', { class: 'evo-card-body' }, el('div', { class: 'evo-card-t' }, st.variant || st.name), el('div', { class: 'evo-card-s' }, `${st.rally} · ${st.name}`), badges));
      card.onclick = () => set({ stage: st.id, car: pick.car, carName: pick.carName });
      grid.append(card);
    }
    stagesBox.replaceChildren(
      el('div', { class: 'evo-sec-head' }, el('h3', {}, 'Stages ', el('span', { class: 'evo-count' }, String(s.stages.length))),
        el('div', { class: 'evo-bar' }, search(sq, 'Stage', () => stagesBox, (v) => { sq = v; drawStages(); }), select('All rallies', rallies(s.stages), rally, 'Rally', (v) => { rally = v; drawStages(); }))),
      list.length ? grid : el('p', { class: 'hint' }, 'Nothing matches.'));
  };

  const drawCars = () => {
    const d = driven(s.recent);
    const list = filterCars(s.cars, group, cq);
    const grid = el('div', { class: 'evo-grid' });
    for (const c of list) {
      const badges = el('div', { class: 'evo-badges' });
      const n = d.car.get(c.id);
      if (n) badges.append(el('span', { class: 'evo-tag drv' }, `${n} runs`));
      const card = el('button', { type: 'button', class: `evo-card rl-card${c.id === pick.car ? ' on' : ''}`, title: c.name },
        pics.picture(carPic(c)),
        el('div', { class: 'evo-card-body' }, el('div', { class: 'evo-card-t' }, c.name), el('div', { class: 'evo-card-s' }, c.group), badges));
      card.onclick = () => set({ stage: pick.stage, track: pick.stage ? undefined : pick.track, layout: pick.stage ? undefined : pick.layout, car: c.id });
      grid.append(card);
    }
    carsBox.replaceChildren(
      el('div', { class: 'evo-sec-head' }, el('h3', {}, 'Cars ', el('span', { class: 'evo-count' }, `${s.cars.length} · ${d.car.size} driven`)),
        el('div', { class: 'evo-bar' }, search(cq, 'Car', () => carsBox, (v) => { cq = v; drawCars(); }), select('All groups', groups(s.cars), group, 'Group', (v) => { group = v; drawCars(); }))),
      list.length ? grid : el('p', { class: 'hint' }, 'Nothing matches.'));
  };

  const draw = () => { drawHero(); drawCont(); drawStages(); drawCars(); creditsBox.replaceChildren(pics.credits()); void loadNotes(); };

  const watch = () => {
    if (poll !== undefined) clearInterval(poll);
    const t0 = Date.now();
    const tick = async () => {
      if (!box.isConnected) { clearInterval(poll); return; }
      try { live = await (await fetch('/api/live')).json(); } catch { /* keep polling */ }
      drawStrip();
      if (rallySteps(s.launched_at, s.running, live)[2][1] || Date.now() - t0 > 10 * 60_000) clearInterval(poll);
    };
    poll = window.setInterval(tick, 2000);
    void tick();
  };

  // What the co-driver and shakers are now: the boxes start from it (co-driver on: it is the point of a rally run).
  void Promise.all([getJson<{ enabled: boolean }>('/api/codriver/settings'), getJson<{ config: { enabled: boolean } }>('/api/shaker')]).then(([c, sh]) => {
    armNow = { codriver: !!c?.enabled, shakers: !!sh?.config?.enabled };
    arm = { codriver: true, shakers: armNow.shakers };
    drawHero();
  });

  draw();
  if (s.launched_at != null && Date.now() - s.launched_at < 10 * 60_000) watch();
  return box;
}

/** #/rally/launch */
export async function showRallyLaunch(app: HTMLElement) {
  const body = el('div', {}, el('p', { class: 'hint' }, 'Reading AC Rally…'));
  app.replaceChildren(el('div', { class: 'evo' }, pageHead({ title: 'Launch AC Rally', sub: 'Pick a stage and a car, then start Assetto Corsa Rally.' }), gameTabs('rally'), body));
  try {
    const r = await fetch('/api/rally/launch');
    if (!r.ok) throw new Error((await r.text()) || String(r.status));
    const [s, pics]: [RallyStatus, Pics] = await Promise.all([r.json(), loadPics('rally')]);
    body.replaceChildren(
      ...(s.found ? [] : [el('p', { class: 'evo-warn' }, 'AC Rally was not found on this machine (set LAPTRACE_RALLY_ROOT). The list below is laptrace\'s own.')]),
      ...(s.found && !s.from_manifest ? [el('p', { class: 'evo-warn' }, 'AC Rally\'s file list could not be read: the list below is laptrace\'s own.')] : []),
      launcher(s, pics));
    mountBridgeWarning(body, 'rally');
  } catch (e) {
    body.replaceChildren(el('p', { class: 'error' }, `Could not read AC Rally (${(e as Error).message}).`));
  }
}
