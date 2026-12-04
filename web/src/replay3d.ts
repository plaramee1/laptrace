// 3D replay (#308): any recorded lap rebuilt in 3D from its samples, with an
// optional ghost lap (the compared lap, your best, the RL ghost, an AI driver)
// raced on the same clock or kept at the same place on track. The scene,
// cameras and overlays are replay3dscene.ts; the maths replay3dpose.ts and
// replay3dghost.ts.
//
// Loaded lazily from main.ts (`#/replay3d/<lap id>[?ghost=<id>&align=dist]`),
// so three.js is its own chunk and the main bundle does not grow.

import { fmtLap, listLaps, pretty, type Lap } from './api';
import { previousHash } from './nav';
import { pageHead } from './pagehead';
import { trackCornerList } from './corners';
import type { TrackEdges } from './cornerview';
import { distAt, ghostOptions, ghostTimeAt, parseRoute, routeHash, type Align } from './replay3dghost';
import { parsePose, type Pose } from './replay3dpose';
import { CAMS, createView } from './replay3dscene';

const SPEEDS = [0.1, 0.25, 0.5, 1, 2] as const;
export const MAIN_COLOR = '#ff8b3d'; // the compare page's lap B
export const GHOST_COLOR = '#4c9aff'; // its lap A

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

export async function fetchPose(id: number): Promise<Pose> {
  const r = await fetch(`/api/laps/${id}/pose`);
  if (!r.ok) throw new Error(r.status === 404 ? 'That lap no longer exists.' : `pose: HTTP ${r.status}`);
  return parsePose(await r.arrayBuffer());
}

export async function fetchEdges(l: Pick<Lap, 'game' | 'track' | 'layout'>): Promise<TrackEdges | null> {
  const q = `game=${encodeURIComponent(l.game)}&track=${encodeURIComponent(l.track)}&layout=${encodeURIComponent(l.layout)}`;
  try {
    const r = await fetch(`/api/track-edges?${q}`);
    return r.ok ? ((await r.json()) as TrackEdges) : null;
  } catch {
    return null;
  }
}

export const lapLabel = (l: Lap) => `${l.source === 'player' ? `#${l.lap_number}` : l.source === 'ghost' ? 'RL ghost' : l.driver} ${fmtLap(l.lap_ms)}`;

export async function showReplay3d(app: HTMLElement, id: number) {
  const route = parseRoute(location.hash) ?? { id, ghost: null, align: 'time' as Align };
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading lap…'));
  let laps: Lap[], pose: Pose, gPose: Pose | null = null;
  try {
    [laps, pose, gPose] = await Promise.all([
      listLaps(2000),
      fetchPose(id),
      route.ghost != null ? fetchPose(route.ghost).catch(() => null) : Promise.resolve(null),
    ]);
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `${e instanceof Error ? e.message : e}`), el('a', { href: '#/laps' }, 'Back to laps'));
    return;
  }
  const lap = laps.find((l) => l.id === id);
  if (!lap || pose.n < 2) {
    app.replaceChildren(el('p', { class: 'error' }, lap ? 'This lap has no position samples.' : 'That lap no longer exists.'), el('a', { href: '#/laps' }, 'Back to laps'));
    return;
  }
  const hash = location.hash;
  const [edges, corners] = await Promise.all([fetchEdges(lap), trackCornerList(lap.game, lap.track, lap.layout)]);
  if (location.hash !== hash) return;
  const gLap = route.ghost != null ? laps.find((l) => l.id === route.ghost) : undefined;
  if (!gLap || !gPose || gPose.n < 2) gPose = null;

  // ---- page
  const prev = previousHash();
  const cmp = prev.match(/^#\/compare\/(\d+)\/(\d+)/);
  const head = pageHead({
    crumbs: prev.startsWith('#/compare/')
      ? [{ label: 'Laps', href: '#/laps' }, { label: 'Compare', href: prev }, { label: '3D replay' }]
      : [{ label: 'Laps', href: '#/laps' }, { label: '3D replay' }],
    title: `${pretty(lap.track)}${lap.layout ? ' · ' + pretty(lap.layout) : ''}`,
    sub: `${pretty(lap.car)} · ${fmtLap(lap.lap_ms)}${lap.source === 'player' ? '' : ' · ' + lap.driver}${lap.valid ? '' : ' (invalid)'}`,
  });
  const view = createView({
    main: { pose, color: MAIN_COLOR, label: lapLabel(lap) },
    ghost: gPose && gLap ? { pose: gPose, color: GHOST_COLOR, label: lapLabel(gLap) } : null,
    edges,
    corners,
  });

  const t0 = pose.t[0], t1 = pose.t[pose.n - 1];
  const play = el('button', { class: 'btn', type: 'button' }, 'Play') as HTMLButtonElement;
  const scrub = el('input', { type: 'range', min: String(t0), max: String(t1), step: '10', value: String(t0), class: 'r3-scrub', 'aria-label': 'Lap time' }) as HTMLInputElement;
  const rate = el('select', { 'aria-label': 'Speed' }) as HTMLSelectElement;
  for (const s of SPEEDS) rate.append(el('option', { value: String(s), ...(s === 1 ? { selected: '' } : {}) }, `${s}×`));

  // Ghost picker and alignment.
  const opts = ghostOptions(lap, laps, cmp ? Number(cmp[1]) : null);
  const ghostSel = el('select', { 'aria-label': 'Ghost', title: 'A second lap in the same scene' }) as HTMLSelectElement;
  ghostSel.append(el('option', { value: '' }, 'No ghost'));
  for (const g of opts) ghostSel.append(el('option', { value: String(g.id) }, `Ghost: ${g.label}`));
  if (gLap && !opts.some((g) => g.id === gLap.id)) ghostSel.append(el('option', { value: String(gLap.id) }, `Ghost: ${lapLabel(gLap)}`));
  ghostSel.value = gPose && gLap ? String(gLap.id) : '';
  const alignSel = el('select', { 'aria-label': 'Ghost timing', title: 'Same time: both laps on one clock, so the gap is real. Same place: the ghost kept beside you, to compare lines.' }) as HTMLSelectElement;
  alignSel.append(el('option', { value: 'time' }, 'Same time'), el('option', { value: 'dist' }, 'Same place'));
  alignSel.value = route.align;
  const go = (r: typeof route) => { location.hash = routeHash(r); };
  ghostSel.addEventListener('change', () => go({ id, ghost: ghostSel.value ? Number(ghostSel.value) : null, align: alignSel.value as Align }));
  let align: Align = route.align;
  alignSel.addEventListener('change', () => {
    align = alignSel.value as Align;
    history.replaceState(null, '', routeHash({ id, ghost: gPose ? Number(ghostSel.value) : null, align }));
    place();
  });

  const note = edges?.center.length
    ? edges.approx ? 'Road from your driven laps.' : 'Road from the AI line.'
    : 'No track edges: road drawn around this lap.';
  const bar = el('div', { class: 'r3-bar-row' }, play, scrub, rate);
  const ghostRow = el('div', { class: 'r3-tools' }, ghostSel, ...(gPose ? [alignSel] : []), view.controls);
  app.replaceChildren(head, view.stage, bar, ghostRow,
    el('p', { class: 'muted hint' }, `${note} Space play/pause · ←/→ 2 s · C camera · wheel zoom; Orbit: drag to turn, pinch or wheel to zoom. Roll and dive are estimated from the g-forces.${gPose ? ' The amber band marks where the two lines are more than a metre apart.' : ''}`));

  // ---- clock
  let t = t0, playing = false, last = 0, raf = 0;
  const place = () => {
    let tg: number | null = null;
    if (gPose) tg = align === 'dist' && view.ghostDist ? ghostTimeAt(gPose, view.ghostDist, distAt(pose, view.mainAtt, t)) : gPose.t[0] + (t - t0);
    view.set(t, tg);
  };
  const setPlaying = (on: boolean) => {
    playing = on;
    if (on && t >= t1) t = t0;
    play.textContent = on ? 'Pause' : 'Play';
    last = 0;
    if (on && !raf) raf = requestAnimationFrame(tick);
  };
  const tick = (now: number) => {
    raf = 0;
    if (!view.stage.isConnected || location.hash.split('?')[0] !== hash.split('?')[0]) return cleanup();
    if (!playing) return;
    const dt = last ? Math.min(0.1, (now - last) / 1000) : 0;
    last = now;
    t += dt * 1000 * Number(rate.value);
    if (t >= t1) { t = t1; setPlaying(false); }
    scrub.value = String(t);
    place();
    if (playing) raf = requestAnimationFrame(tick);
  };
  play.addEventListener('click', () => { play.blur(); setPlaying(!playing); });
  scrub.addEventListener('input', () => { t = Number(scrub.value); place(); });
  const onKey = (ev: KeyboardEvent) => {
    if (!view.stage.isConnected) return cleanup();
    const tg = ev.target as HTMLElement | null;
    if (tg && (tg.tagName === 'INPUT' && tg !== scrub || tg.tagName === 'TEXTAREA' || tg.tagName === 'SELECT')) return;
    if (ev.code === 'Space') { ev.preventDefault(); setPlaying(!playing); }
    else if (ev.code === 'ArrowLeft' || ev.code === 'ArrowRight') {
      ev.preventDefault();
      t = Math.max(t0, Math.min(t1, t + (ev.code === 'ArrowLeft' ? -2000 : 2000)));
      scrub.value = String(t);
      place();
    } else if (ev.code === 'KeyC') {
      const i = CAMS.findIndex(([c]) => c === view.cam);
      view.setCam(CAMS[(i + 1) % CAMS.length][0]);
    }
  };
  window.addEventListener('keydown', onKey);
  // Leaving the page (any hash change but our own replaceState): stop and free the GPU.
  const watch = setInterval(() => { if (!view.stage.isConnected) cleanup(); }, 1000);
  const cleanup = () => {
    clearInterval(watch);
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
    window.removeEventListener('keydown', onKey);
    view.destroy();
  };
  place();
}
