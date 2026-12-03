// Live coaching on the driving pages (#/dash, #/phone, #/pitwall):
//  - #21 braking marker: countdown to the reference lap's next braking point,
//    flashing at the point;
//  - #12 corner feedback: right after each corner, its gain/loss vs the
//    reference ('T4 −0.12') with one hint when the loss is over 0.1 s;
//  - #105 grip meter: beside it, the share of the car's grip used vs the
//    simulated lap (gripmeter.ts);
// The reference lap is the one the server measures the live delta against
// (snapshot.ref_lap_id). The pure parts are exported for tests.

import './livecoach.css';
import { lapSamples, type LapSamples } from './api';
import { findApexes } from './coach';
import { grid, resample, type Resampled } from './compare';
import { GripMeter } from './gripmeter';

// ---------------------------------------------------------------- model

export interface RefCorner {
  /** 1-based, in lap order. */
  n: number;
  /** Zone: from the speed peak before the corner to the speed peak before the next one (metres). */
  startD: number;
  apexD: number;
  endD: number;
  /** Where the reference starts braking (or lifts, when it does not brake). */
  brakeD: number;
  kind: 'brake' | 'lift';
  minSpeed: number;
}

export interface RefModel {
  lapId: number;
  trackLen: number;
  corners: RefCorner[];
}

/** Length of the driven line, for tracks whose static page gives no length. */
export function pathLength(s: LapSamples): number {
  let len = 0;
  for (let i = 1; i < s.x.length; i++) len += Math.hypot(s.x[i] - s.x[i - 1], s.z[i] - s.z[i - 1]);
  return len;
}

/** Corners and braking points of the reference lap (same zones as coach.ts). */
export function refCorners(r: Resampled): RefCorner[] {
  const apexes = findApexes(r.speed, r.d);
  if (apexes.length === 0) return [];
  const peakBetween = (a: number, b: number) => {
    let best = a;
    for (let i = a; i <= b; i++) if (r.speed[i] > r.speed[best]) best = i;
    return best;
  };
  const starts = apexes.map((apex, k) => peakBetween(k === 0 ? 0 : apexes[k - 1], apex));
  const last = r.d.length - 1;
  return apexes.map((apex, k) => {
    const start = starts[k];
    const end = k + 1 < apexes.length ? starts[k + 1] : last;
    let brakeI = -1;
    for (let i = start; i <= apex; i++) if (r.brake[i] > 0.1) { brakeI = i; break; }
    let kind: RefCorner['kind'] = 'brake';
    if (brakeI < 0) {
      kind = 'lift';
      brakeI = start;
      for (let i = start; i <= apex; i++) if (r.gas[i] < 0.5) { brakeI = i; break; }
    }
    let minS = Infinity;
    for (let i = start; i <= end; i++) minS = Math.min(minS, r.speed[i]);
    return { n: k + 1, startD: r.d[start], apexD: r.d[apex], endD: r.d[end], brakeD: r.d[brakeI], kind, minSpeed: minS };
  });
}

export function buildModel(lapId: number, s: LapSamples, trackLen: number): RefModel {
  const len = trackLen > 0 ? trackLen : pathLength(s);
  const r = resample(s, len, grid(len));
  return { lapId, trackLen: len, corners: refCorners(r) };
}

// ---------------------------------------------------------------- braking marker

export type BrakeCue =
  | { state: 'count'; corner: RefCorner; distM: number }
  | { state: 'flash'; corner: RefCorner }
  | null;

/**
 * What the braking marker shows at distance `d` (metres from the line):
 * 'flash' within `flashM` metres after a braking point, a countdown when the
 * next one is less than `showM` ahead, otherwise nothing. Wraps at the line.
 */
export function brakeCue(corners: RefCorner[], d: number, trackLen: number, showM = 200, flashM = 25): BrakeCue {
  if (corners.length === 0 || !(trackLen > 0)) return null;
  const pos = ((d % trackLen) + trackLen) % trackLen;
  let ahead: { c: RefCorner; dist: number } | null = null;
  let behind: { c: RefCorner; dist: number } | null = null;
  for (const c of corners) {
    const fwd = (c.brakeD - pos + trackLen) % trackLen; // metres until the point
    const back = (pos - c.brakeD + trackLen) % trackLen; // metres since the point
    if (!ahead || fwd < ahead.dist) ahead = { c, dist: fwd };
    if (!behind || back < behind.dist) behind = { c, dist: back };
  }
  if (behind && behind.dist <= flashM) return { state: 'flash', corner: behind.c };
  if (ahead && ahead.dist <= showM) return { state: 'count', corner: ahead.c, distM: ahead.dist };
  return null;
}

/** Countdown text, rounded to 10 m so it does not flicker. */
export function brakeLabel(cue: Exclude<BrakeCue, null>): string {
  const word = cue.corner.kind === 'brake' ? 'BRAKE' : 'LIFT';
  if (cue.state === 'flash') return word;
  return `${word} ${Math.max(10, Math.round(cue.distM / 10) * 10)} m`;
}

// ---------------------------------------------------------------- corner feedback

export interface CornerResult {
  n: number;
  /** Seconds lost (+) or gained (−) across the corner's zone. */
  lossS: number;
  minSpeed: number;
  refMinSpeed: number;
  /** Metres the live brake started after (+) or before (−) the reference's point; null if no brake. */
  brakeDiffM: number | null;
  hint: string | null;
}

/** Index of the zone containing `pos`; the last zone also covers the stretch before the first corner. */
export function zoneAt(corners: RefCorner[], pos: number): number {
  for (let k = corners.length - 1; k >= 0; k--) if (pos >= corners[k].startD) return k;
  return corners.length - 1;
}

/** The single most useful hint for a corner that cost time, or null. */
export function cornerHint(r: Omit<CornerResult, 'hint'>, kind: RefCorner['kind']): string | null {
  if (r.lossS <= 0.1) return null;
  const dMin = r.minSpeed - r.refMinSpeed;
  if (r.brakeDiffM != null && kind === 'brake' && r.brakeDiffM <= -8 && dMin <= 2) return `Brake ${Math.round(-r.brakeDiffM)} m later`;
  if (dMin <= -3) return `Carry more speed: ${Math.round(r.minSpeed)} vs ${Math.round(r.refMinSpeed)} km/h`;
  if (r.brakeDiffM == null && kind === 'brake') return 'Brake harder, later';
  return 'Back on the power earlier';
}

/**
 * Follows the car through the reference corners and reports each corner as
 * its zone ends. The loss is the sum of the live delta's changes while inside
 * the zone, so the reset at the line (last zone) does not count. A zone the
 * car did not enter at its start (page opened mid-corner, a jump) is skipped.
 */
export class CornerTracker {
  private zone = -1;
  private whole = false;
  private loss = 0;
  private minSpeed = Infinity;
  private brakeD: number | null = null;
  private prevPos: number | null = null;
  private prevDelta: number | null = null;

  constructor(private corners: RefCorner[], private trackLen: number) {}

  /** Feed one live update; returns a result when a corner's zone has just ended. */
  feed(pos: number, deltaMs: number | null, speedKmh: number, brake: number): CornerResult | null {
    const c = this.corners;
    if (c.length === 0 || deltaMs == null) { this.reset(); return null; }
    const len = this.trackLen;
    const prev = this.prevPos;
    const wrapped = prev != null && prev - pos > len / 2;
    const jumped = prev != null && !wrapped && Math.abs(pos - prev) > 150;
    const z = zoneAt(c, pos);
    let out: CornerResult | null = null;
    if (prev == null || jumped || (prev - pos > 5 && !wrapped)) {
      // Fresh start, teleport or reversing: start over without reporting.
      this.enter(z, false);
    } else if (z !== this.zone) {
      if (this.whole && this.zone >= 0) out = this.result(this.zone);
      // The zone was entered at its start only if we just came from the zone before it.
      this.enter(z, z === (this.zone + 1) % c.length);
    } else if (!wrapped && this.prevDelta != null) {
      const step = deltaMs - this.prevDelta;
      if (Math.abs(step) < 1000) this.loss += step / 1000;
    }
    this.minSpeed = Math.min(this.minSpeed, speedKmh);
    const cur = c[this.zone];
    if (this.brakeD == null && brake > 0.1 && cur && pos >= cur.startD && pos <= cur.apexD) this.brakeD = pos;
    this.prevPos = pos;
    this.prevDelta = deltaMs;
    return out;
  }

  reset() {
    this.zone = -1; this.whole = false; this.prevPos = null; this.prevDelta = null;
  }

  private enter(z: number, whole: boolean) {
    this.zone = z; this.whole = whole; this.loss = 0; this.minSpeed = Infinity; this.brakeD = null;
  }

  private result(k: number): CornerResult {
    const c = this.corners[k];
    let brakeDiffM: number | null = null;
    if (this.brakeD != null) {
      const len = this.trackLen;
      brakeDiffM = this.brakeD - c.brakeD;
      if (brakeDiffM > len / 2) brakeDiffM -= len;
      if (brakeDiffM < -len / 2) brakeDiffM += len;
    }
    const r = { n: c.n, lossS: this.loss, minSpeed: this.minSpeed, refMinSpeed: c.minSpeed, brakeDiffM };
    return { ...r, hint: cornerHint(r, c.kind) };
  }
}

/** 'T4 −0.12' / 'T4 +0.30'. */
export function cornerLabel(r: CornerResult): string {
  const v = Math.abs(r.lossS).toFixed(2);
  return `T${r.n} ${r.lossS < -0.005 ? '−' : r.lossS > 0.005 ? '+' : '±'}${v}`;
}

// ---------------------------------------------------------------- overlay

/** The parts of the live snapshot this module reads. */
export interface LiveCoachInput {
  physics: { speed_kmh: number; brake: number; rpm: number } | null;
  graphics: { status: number; norm_pos: number; sector_index?: number; current_ms: number } | null;
  statics: { max_rpm: number; track_length_m?: number } | null;
  delta_ms: number | null;
  ref_lap_id: number | null;
}

export class LiveCoach {
  readonly el: HTMLElement;
  private brakeEl: HTMLElement;
  private flashEl: HTMLElement;
  private model: RefModel | null = null;
  private loadingId: number | null = null;
  private tracker: CornerTracker | null = null;
  private flashTimer = 0;
  private grip = new GripMeter();

  /** `variant` picks the layout: 'dash', 'phone' or 'pitwall'. */
  constructor(host: HTMLElement, variant: 'dash' | 'phone' | 'pitwall') {
    this.el = document.createElement('div');
    this.el.className = `lc lc-${variant}`;
    this.el.innerHTML = `
      <div class="lc-brake" hidden></div>
      <div class="lc-flash" hidden></div>`;
    host.append(this.el);
    this.brakeEl = this.el.querySelector('.lc-brake')!;
    this.flashEl = this.el.querySelector('.lc-flash')!;
  }

  private async load(id: number, trackLen: number) {
    this.loadingId = id;
    try {
      const s = await lapSamples(id);
      if (this.loadingId !== id) return;
      this.model = buildModel(id, s, trackLen);
      this.tracker = new CornerTracker(this.model.corners, this.model.trackLen);
    } catch {
      this.model = null;
      this.tracker = null;
    }
  }

  /** Call with every live snapshot. */
  update(s: LiveCoachInput) {
    const p = s.physics, g = s.graphics;
    if (s.ref_lap_id != null && s.ref_lap_id !== this.loadingId) void this.load(s.ref_lap_id, s.statics?.track_length_m ?? 0);
    if (s.ref_lap_id == null && this.loadingId != null) { this.loadingId = null; this.model = null; this.tracker = null; }
    this.grip.setRef(s.ref_lap_id);

    const m = this.model;
    const driving = !!p && !!g && g.status === 2;
    if (!driving || !m) {
      this.brakeEl.hidden = true;
      this.tracker?.reset();
      return;
    }
    const pos = g.norm_pos * m.trackLen;

    const cue = brakeCue(m.corners, pos, m.trackLen);
    this.brakeEl.hidden = !cue;
    if (cue) {
      this.brakeEl.textContent = brakeLabel(cue);
      this.brakeEl.classList.toggle('now', cue.state === 'flash');
      // Bar shrinks as the point comes closer.
      this.brakeEl.style.setProperty('--lc-left', cue.state === 'count' ? String(cue.distM / 200) : '0');
    }

    const r = this.tracker!.feed(pos, s.delta_ms, p.speed_kmh, p.brake);
    if (r) this.showCorner(r);
  }

  private showCorner(r: CornerResult) {
    const el = this.flashEl;
    el.innerHTML = '';
    const head = document.createElement('div');
    head.className = 'lc-t';
    head.textContent = cornerLabel(r);
    const m = this.model;
    const u = m ? this.grip.rate(m.corners, r.n - 1, m.trackLen, r.minSpeed) : null;
    if (u != null) {
      const row = document.createElement('div');
      row.className = 'lc-row';
      row.append(head, GripMeter.chip(u));
      el.append(row);
    } else el.append(head);
    if (r.hint) {
      const h = document.createElement('div');
      h.className = 'lc-hint';
      h.textContent = r.hint;
      el.append(h);
    }
    el.className = 'lc-flash ' + (r.lossS < -0.005 ? 'gain' : r.lossS > 0.005 ? 'loss' : 'even');
    el.hidden = false;
    clearTimeout(this.flashTimer);
    this.flashTimer = window.setTimeout(() => { el.hidden = true; }, r.hint ? 4000 : 3000);
  }

  destroy() {
    clearTimeout(this.flashTimer);
    this.el.remove();
  }
}
