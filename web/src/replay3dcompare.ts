// 3D replay on the compare page (#308 step 2): lap B and lap A (the ghost) in
// one scene that follows the page's cursor and its ghost replay. Hovering the
// charts or the map puts both cars at the same place on track; the replay
// runs both on lap A's clock, like the 2D map. Closed by default and
// remembered; three.js is loaded only when it is opened.

import type { Lap } from './api';
import type { Resampled } from './compare';
import type { TrackEdges } from './cornerview';
import { trackCornerList } from './corners';
import { timeAtIndex, type ReplayFrame } from './replay';
import './replay3dscene.css';

const KEY = 'laptrace.compare3d';

export interface Compare3d {
  readonly el: HTMLElement;
  /** Hover: grid index on the compare grid (null = left; the cars stay where they were). */
  at(idx: number | null): void;
  /** Ghost replay frame. */
  frame(f: ReplayFrame): void;
}

interface Opts {
  a: Lap;
  b: Lap;
  ra: Resampled;
  rb: Resampled;
  edges: TrackEdges | null;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** Lap times (each lap's own clock) for a compare grid index: both cars at the same place. */
export function timesAt(ra: Resampled, rb: Resampled, idx: number): [number, number] {
  return [timeAtIndex(rb.t, idx), timeAtIndex(ra.t, idx)];
}

export function compare3d(o: Opts): Compare3d {
  const body = el('div', { class: 'r3-cmp-body' });
  const toggle = el('button', { class: 'btn ghost sm', type: 'button' }) as HTMLButtonElement;
  const full = el('a', { class: 'btn ghost sm', href: `#/replay3d/${o.b.id}${o.a.id > 0 ? `?ghost=${o.a.id}` : ''}`, title: 'Its own page: play, scrub, slow motion' }, 'Full page');
  const box = el('section', { class: 'r3-cmp' }, el('div', { class: 'r3-cmp-head' }, el('h3', {}, '3D'), toggle, full), body);
  let open = false;
  let view: import('./replay3dscene').View3d | null = null;
  let loading: Promise<void> | null = null;
  let pending: [number, number] | null = null; // last cursor before the view existed
  let watch = 0;

  const close = () => {
    clearInterval(watch);
    view?.destroy();
    view = null;
    loading = null;
    body.replaceChildren();
  };
  const load = () => {
    if (loading) return loading;
    body.replaceChildren(el('p', { class: 'muted' }, 'Loading 3D…'));
    loading = (async () => {
      try {
        const [{ createView }, { fetchPose, lapLabel, MAIN_COLOR, GHOST_COLOR }, { poseFromResampled }] = await Promise.all([
          import('./replay3dscene'), import('./replay3d'), import('./replay3dghost'),
        ]);
        const [pb, corners] = await Promise.all([
          fetchPose(o.b.id),
          trackCornerList(o.b.game, o.b.track, o.b.layout),
        ]);
        // Lap A from its own recording; the ideal/simulated lap from the page's resampled line.
        const pa = o.a.id > 0 ? await fetchPose(o.a.id).catch(() => null) : poseFromResampled(o.ra, pb);
        if (!open || !box.isConnected) return;
        const v = createView({
          main: { pose: pb, color: MAIN_COLOR, label: `B ${lapLabel(o.b)}` },
          ghost: pa && pa.n > 1 ? { pose: pa, color: GHOST_COLOR, label: o.a.id > 0 ? `A ${lapLabel(o.a)}` : 'A' } : null,
          edges: o.edges,
          corners,
          compact: true,
        });
        view = v;
        body.replaceChildren(v.stage, v.controls, el('p', { class: 'muted hint' }, 'Follows the charts and the map, and the ghost replay. Orbit: drag to turn, pinch or wheel to zoom.'));
        const [tb, ta] = pending ?? [pb.t[0], pa?.t[0] ?? 0];
        v.set(tb, pa ? ta : null);
        watch = window.setInterval(() => { if (!box.isConnected) close(); }, 1000);
      } catch (e) {
        body.replaceChildren(el('p', { class: 'error' }, `3D: ${e instanceof Error ? e.message : e}`));
        loading = null;
      }
    })();
    return loading;
  };
  const setOpen = (on: boolean) => {
    open = on;
    toggle.textContent = on ? 'Hide' : 'Show';
    try { localStorage.setItem(KEY, on ? '1' : '0'); } catch { /* private mode */ }
    if (on) void load();
    else close();
  };
  toggle.addEventListener('click', () => { toggle.blur(); setOpen(!open); });
  let stored: string | null = null;
  try { stored = localStorage.getItem(KEY); } catch { /* private mode */ }
  setOpen(stored === '1');

  const put = (tb: number, ta: number) => {
    pending = [tb, ta];
    view?.set(tb, ta);
  };
  return {
    el: box,
    at(idx) {
      if (idx == null) return;
      const [tb, ta] = timesAt(o.ra, o.rb, idx);
      put(tb, ta);
    },
    frame(f) {
      put(timeAtIndex(o.rb.t, f.b), timeAtIndex(o.ra.t, f.a));
    },
  };
}
