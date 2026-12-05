// AC Rally live stage strip (#76, #177): distance to the finish and the split
// times as each split is passed (purple = fastest that segment has been driven,
// green = faster than your best run, yellow = slower), on the pit wall, the
// dash, the phone dash and the overlay. The server sends it as `rally` in
// /ws/live (crates/server/src/rallylive.rs), with the delta to the stage's best
// run by distance.

import './rallylive.css';
import { fmtDelta, fmtLap } from './api';

export interface RallySplit { at_m: number; ms: number | null; delta_ms: number | null; tone: '' | 'purple' | 'green' | 'yellow' }
export interface RallyLive {
  dist_m: number; to_go_m: number; stage_m: number; finish_estimated: boolean;
  delta_ms: number | null; ref_ms: number | null; ref_id: number | null; ref_car: string | null; other_car: boolean;
  splits: RallySplit[]; next: number;
}

type WithDelta = { delta_ms: number | null; ref_lap_ms: number | null; predicted_ms: number | null; rally?: RallyLive | null };

/** For rally, the delta, best and predicted time are the stage's best run's. */
export function withRallyDelta<T extends WithDelta>(s: T): T {
  const r = s.rally;
  if (!r || r.ref_ms == null) return s;
  return { ...s, delta_ms: r.delta_ms, ref_lap_ms: r.ref_ms, predicted_ms: r.delta_ms != null ? r.ref_ms + r.delta_ms : null };
}

/** "2.31 km", "850 m". */
export function fmtDist(m: number): string {
  return m >= 1000 ? `${(m / 1000).toFixed(2)} km` : `${Math.round(m)} m`;
}

/** "3.1 km" for a split, "Finish" for the last. */
export function splitLabel(r: RallyLive, i: number): string {
  return i === r.splits.length - 1 ? 'Finish' : `${(r.splits[i].at_m / 1000).toFixed(1)} km`;
}

/** Which splits a strip of `max` cells shows: all, or the last passed ones and the next. */
export function shownSplits(r: RallyLive, max: number): number[] {
  const n = r.splits.length;
  if (n <= max) return [...Array(n).keys()];
  const end = Math.min(n, Math.max(r.next + 1, max));
  return [...Array(max).keys()].map((k) => end - max + k);
}

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

/** The strip's HTML: distance to go, then one cell per split shown. */
export function stripHtml(r: RallyLive, max = 10): string {
  const go = `<div class="rl-go"><b>${r.finish_estimated ? '~' : ''}${fmtDist(r.to_go_m)}</b><span>to finish</span></div>`;
  const cells = shownSplits(r, max).map((i) => {
    const s = r.splits[i];
    const cls = ['rl-split', s.tone, i === r.next ? 'rl-next' : '', s.ms == null && i !== r.next ? 'rl-ahead' : ''].filter(Boolean).join(' ');
    const d = s.delta_ms != null ? `<em>${fmtDelta(s.delta_ms)}</em>` : '';
    return `<div class="${cls}"><span>${splitLabel(r, i)}</span><b>${s.ms != null ? fmtLap(s.ms) : '–'}</b>${d}</div>`;
  });
  const vs = r.ref_ms == null ? 'no run of this stage yet' : `vs best ${fmtLap(r.ref_ms)}${r.other_car && r.ref_car ? ` (${esc(r.ref_car)})` : ''}`;
  return `${go}<div class="rl-splits">${cells.join('')}</div><div class="rl-vs">${vs}</div>`;
}

/**
 * A strip under `parent`, hidden unless the game is AC Rally. `variant` sizes it
 * (dash, phone, pitwall, overlay); `max` is how many split cells fit.
 */
export function mountRallyStrip(parent: HTMLElement, variant: string, max = 10): { update(s: { game?: string | null; rally?: RallyLive | null }): void; destroy(): void } {
  const el = document.createElement('div');
  el.className = `rl-strip rl-${variant}`;
  el.hidden = true;
  parent.append(el);
  let last = '';
  return {
    update(s) {
      const r = s.game === 'rally' ? s.rally : null;
      el.hidden = !r;
      if (!r) return;
      const html = stripHtml(r, max);
      if (html !== last) { el.innerHTML = html; last = html; }
    },
    destroy() { el.remove(); },
  };
}
