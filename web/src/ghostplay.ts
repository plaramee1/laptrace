// Ghost laps (#98): the RL driver's laps, imported with POST /api/ghosts and
// stored as laps with source 'ghost'. In the lap list they get a "Watch" link
// that opens the compare page against the player's best and starts the replay
// (both dots on the map and in the road-scale view). The compare URL takes
// `?play=<speed>` to start playing and `?at=<metres>` to start from a point
// (`&pause` to hold there).

import './ghostplay.css';
import type { Lap } from './api';
import { SPEEDS, type Replay } from './replay';

export const isGhost = (l: Pick<Lap, 'source'>): boolean => l.source === 'ghost';

export function ghostBadge(l: Lap): HTMLSpanElement {
  const s = document.createElement('span');
  s.className = 'badge ghost';
  s.title = l.valid ? 'Driven by the ML driver in the lap simulator' : `Driven by the ML driver in the lap simulator: ${l.invalid_reason ?? 'did not finish'}`;
  s.textContent = 'sim';
  return s;
}

/** The compare page with the player's best as A and the ghost as B, playing at `speed`. */
export function watchHref(ghost: Pick<Lap, 'id'>, best: Pick<Lap, 'id'> | undefined, speed = 1): string | null {
  return best ? `#/compare/${best.id}/${ghost.id}?play=${speed}` : null;
}

export function watchLink(ghost: Lap, best: Lap | undefined): HTMLAnchorElement | null {
  const href = watchHref(ghost, best);
  if (!href) return null;
  const a = document.createElement('a');
  a.href = href;
  a.className = 'ghost-watch';
  a.title = 'Play the RL driver\'s lap against your best';
  a.textContent = '▶ Watch';
  return a;
}

export interface Autoplay {
  /** Replay speed (one of SPEEDS), or null to leave the page's own. */
  speed: number | null;
  /** Start here (metres from the line), or null for the start of the view. */
  atM: number | null;
  pause: boolean;
}

/** `?play=2&at=1800&pause` on a compare hash; null when it asks for nothing. */
export function parseAutoplay(hash: string): Autoplay | null {
  const q = hash.split('?')[1];
  if (!q) return null;
  const p = new URLSearchParams(q);
  if (!p.has('play') && !p.has('at')) return null;
  const sp = Number(p.get('play'));
  const at = p.has('at') ? Number(p.get('at')) : NaN;
  return {
    speed: (SPEEDS as readonly number[]).includes(sp) ? sp : null,
    atM: Number.isFinite(at) && at >= 0 ? at : null,
    pause: p.has('pause'),
  };
}

/** Start the compare page's replay as the URL asks. */
export function autoplay(r: Replay, idxOf: (metres: number) => number, hash = location.hash): void {
  const a = parseAutoplay(hash);
  if (!a) return;
  if (a.speed != null) {
    for (const b of r.el.querySelectorAll<HTMLButtonElement>('.replay-speeds button')) {
      if (b.textContent === `${a.speed}×`) b.click();
    }
  }
  r.play(a.atM != null ? idxOf(a.atM) : undefined);
  if (a.pause) r.pause();
}

/** A ghost that left the track before finishing (stored invalid, kind 'partial'). */
export const isDnfGhost = (l: Pick<Lap, 'source' | 'valid'>): boolean => isGhost(l) && !l.valid;

/** The compare header for a DNF ghost, in place of a lap delta: "B DNF · off at 4279 m". */
export function dnfText(l: Pick<Lap, 'source' | 'valid' | 'invalid_reason'>): string | null {
  if (!isDnfGhost(l)) return null;
  const off = l.invalid_reason?.match(/off at .*/)?.[0];
  return `B DNF${off ? ' · ' + off : ''}`;
}

type Series = { d: number[]; speed: number[]; gas: number[]; brake: number[]; steer: number[]; gear: number[]; rpm: number[] };

/**
 * A DNF ghost's samples end at the off; resampling holds the last value to the
 * end of the lap. Blank its traces and the time delta past the off (null: a
 * gap in the charts) so nothing is drawn where it never drove. Its time and
 * path are kept, so the replay holds its car at the off. Returns the off (m).
 */
export function cutAtOff(lap: Pick<Lap, 'source' | 'valid'>, pos: number[], trackLen: number, r: Series, deltaS: (number | null)[]): number | null {
  if (!isDnfGhost(lap) || pos.length === 0) return null;
  const offM = pos[pos.length - 1] * trackLen;
  for (let i = 0; i < r.d.length; i++) {
    if (r.d[i] <= offM) continue;
    for (const k of ['speed', 'gas', 'brake', 'steer', 'gear', 'rpm'] as const) (r[k] as (number | null)[])[i] = null;
    deltaS[i] = null;
  }
  return offM;
}
