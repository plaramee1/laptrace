// Ghost replay on the compare page: both laps' cars driven by one clock (lap
// A's elapsed time), so the distance between them is the real gap. The pure
// stepping functions are unit-tested; createReplay adds the animation loop and
// the controls.

import './replay.css';

export const SPEEDS = [0.25, 0.5, 1, 2, 4] as const;

/**
 * Fractional grid index at which a lap's elapsed time `t` (ms, non-decreasing,
 * one value per grid point) reaches `timeMs`. Clamped to the ends, so a car
 * waits at the line before its lap starts and stays at the finish after it.
 */
export function indexAtTime(t: number[], timeMs: number): number {
  const last = t.length - 1;
  if (last < 0) return 0;
  if (timeMs <= t[0]) return 0;
  if (timeMs >= t[last]) return last;
  let lo = 0;
  let hi = last;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (t[mid] <= timeMs) lo = mid;
    else hi = mid;
  }
  const span = t[hi] - t[lo];
  return span > 0 ? lo + (timeMs - t[lo]) / span : lo;
}

/** Elapsed time of lap `t` at fractional grid index `i`. */
export function timeAtIndex(t: number[], i: number): number {
  const last = t.length - 1;
  if (last < 0) return 0;
  const c = Math.min(last, Math.max(0, i));
  const lo = Math.floor(c);
  const hi = Math.min(last, lo + 1);
  return t[lo] + (t[hi] - t[lo]) * (c - lo);
}

/** Value of `v` at fractional index `i` (linear). */
export function at(v: number[], i: number): number {
  const last = v.length - 1;
  const c = Math.min(last, Math.max(0, i));
  const lo = Math.floor(c);
  const hi = Math.min(last, lo + 1);
  return v[lo] + (v[hi] - v[lo]) * (c - lo);
}

export interface ReplayFrame {
  /** Lap A's elapsed time, the clock both cars run on (ms). */
  timeMs: number;
  /** Fractional grid indices of car A and car B at that time. */
  a: number;
  b: number;
}

export function frameAt(ta: number[], tb: number[], timeMs: number): ReplayFrame {
  return { timeMs, a: indexAtTime(ta, timeMs), b: indexAtTime(tb, timeMs) };
}

/**
 * Advance the clock by `dtMs` of wall time at `speed`. Large gaps (a hidden
 * tab, a stalled frame) are capped so the cars never teleport.
 */
export function advance(timeMs: number, dtMs: number, speed: number): number {
  return timeMs + Math.min(Math.max(0, dtMs), 100) * speed;
}

/** Both cars have reached grid index `endIdx` (or the end of their lap). */
export function finished(f: ReplayFrame, endIdx: number, lastA: number, lastB: number): boolean {
  return f.a >= Math.min(endIdx, lastA) && f.b >= Math.min(endIdx, lastB);
}

export interface ReplayOptions {
  ta: number[];
  tb: number[];
  /** Where to start when Play is pressed and nothing is paused: [from, to] grid indices. */
  range(): [number, number];
  onFrame(f: ReplayFrame): void;
  /** Called when playback stops (end reached or stopped), to restore the hover view. */
  onStop(): void;
  fmtTime(ms: number): string;
}

export interface Replay {
  readonly el: HTMLElement;
  readonly playing: boolean;
  /** Something is on screen from the replay (playing or paused). */
  readonly active: boolean;
  /** Start from grid index `from` (or the range start), or resume if paused. */
  play(from?: number): void;
  pause(): void;
  toggle(from?: number): void;
  stop(): void;
  destroy(): void;
}

export function createReplay(o: ReplayOptions): Replay {
  const lastA = o.ta.length - 1;
  const lastB = o.tb.length - 1;
  let speed = 1;
  let playing = false;
  let active = false;
  let timeMs = 0;
  let endIdx = lastA;
  let raf = 0;
  let prev = 0;

  const el = document.createElement('div');
  el.className = 'replay';
  const playBtn = document.createElement('button');
  playBtn.className = 'replay-play';
  playBtn.title = 'Play both laps together (space)';
  const speeds = document.createElement('div');
  speeds.className = 'replay-speeds';
  const speedBtns = SPEEDS.map((s) => {
    const b = document.createElement('button');
    b.textContent = `${s}×`;
    b.onclick = () => { speed = s; b.blur(); paint(); };
    speeds.append(b);
    return b;
  });
  const stopBtn = document.createElement('button');
  stopBtn.className = 'replay-stop';
  stopBtn.textContent = '■';
  stopBtn.title = 'Stop';
  stopBtn.onclick = () => { stopBtn.blur(); api.stop(); };
  const clock = document.createElement('span');
  clock.className = 'replay-clock';
  el.append(playBtn, stopBtn, speeds, clock);
  // Blur after a click so the space bar goes to the page's toggle, not the button.
  playBtn.onclick = () => { playBtn.blur(); api.toggle(); };

  function paint() {
    playBtn.textContent = playing ? '❚❚ Pause' : active ? '▶ Resume' : '▶ Play';
    stopBtn.disabled = !active;
    speedBtns.forEach((b, i) => b.classList.toggle('on', SPEEDS[i] === speed));
    clock.textContent = active ? o.fmtTime(timeMs) : '';
  }

  function frame(now: number) {
    raf = 0;
    if (!playing) return;
    timeMs = advance(timeMs, now - prev, speed);
    prev = now;
    const f = frameAt(o.ta, o.tb, timeMs);
    o.onFrame(f);
    clock.textContent = o.fmtTime(timeMs);
    if (finished(f, endIdx, lastA, lastB)) {
      playing = false; // keep the final positions on screen, paused at the end
      active = false;
      paint();
      return;
    }
    raf = requestAnimationFrame(frame);
  }

  const api: Replay = {
    el,
    get playing() { return playing; },
    get active() { return active; },
    play(from) {
      if (!active || from != null) {
        const [start, end] = o.range();
        const s = from ?? start;
        endIdx = from != null && from >= end ? lastA : end;
        timeMs = timeAtIndex(o.ta, s);
      }
      playing = true;
      active = true;
      prev = performance.now();
      o.onFrame(frameAt(o.ta, o.tb, timeMs));
      paint();
      if (!raf) raf = requestAnimationFrame(frame);
    },
    pause() {
      playing = false;
      paint();
    },
    toggle(from) {
      if (playing) api.pause();
      else api.play(from);
    },
    stop() {
      playing = false;
      active = false;
      if (raf) cancelAnimationFrame(raf);
      raf = 0;
      paint();
      o.onStop();
    },
    destroy() {
      playing = false;
      if (raf) cancelAnimationFrame(raf);
      raf = 0;
      el.remove();
    },
  };
  paint();
  return api;
}
