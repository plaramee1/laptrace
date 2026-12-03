// Rule-based driving coach: compares your lap (B) with a reference lap (A)
// corner by corner on the common distance grid, and says where the time goes.

import type { Resampled } from './compare';
import type { TrackCorner } from './cornernames';

/** Road edges from the game's AI line (see cornerview.ts / edges.rs). */
export interface EdgeLines {
  center: [number, number][];
  left: [number, number][];
  right: [number, number][];
}

export interface CornerMetrics {
  brakeAt: number | null; // metres where braking starts (null = no brake, lift only)
  peakBrake: number; // 0..1
  minSpeed: number; // km/h
  minSpeedAt: number; // metres
  throttleAt: number | null; // metres where you are back to full throttle
  coastM: number; // metres with neither pedal
  exitSpeed: number; // km/h at the end of the corner's zone
  apexGear: number;
  // Technique (#14). Optional so metrics built by hand stay valid.
  /** Metres where the steering first reaches 30% of this corner's peak, not before braking starts (steerSpan). */
  turnInD?: number | null;
  /** Metres where the brake drops below 10% after the braking peak. */
  brakeOffD?: number | null;
  /** Metres from turn-in with the brake still above 10%: trail braking (trailIndices). */
  trailM?: number;
  /** Metres from the end of full braking (80% of the peak) to the release. */
  releaseM?: number;
  /** Steering corrections between turn-in and exit (direction changes beyond the first unwind). */
  corrections?: number;
  /** Lifts of more than 15% on the throttle between the apex and the exit. */
  throttleLifts?: number;
}

/** Where a lap sits across the road at one point of a corner. */
export interface LinePoint {
  d: number;
  /** Road width there, metres. */
  width: number;
  /** Metres from the left edge, both laps. */
  refFromLeft: number;
  youFromLeft: number;
  /** Metres from the inside edge of the corner, both laps. */
  refInside: number;
  youInside: number;
}

/** Both laps' position across the road at the reference's turn-in, apex and exit. */
export interface CornerLine {
  dir: 'L' | 'R';
  turnIn: LinePoint;
  apex: LinePoint;
  exit: LinePoint;
}

export interface Corner {
  n: number; // 1-based, in lap order
  startD: number;
  apexD: number;
  endD: number;
  /** Seconds B lost (+) or gained (−) over the corner and the straight after it. */
  lossS: number;
  ref: CornerMetrics;
  you: CornerMetrics;
  tips: string[];
  /** Real corner name, when the track is in cornernames.ts. */
  name?: string;
  dir?: 'L' | 'R';
  line?: CornerLine;
}

function smooth(v: number[], half = 3): number[] {
  return v.map((_, i) => {
    let s = 0, c = 0;
    for (let k = Math.max(0, i - half); k <= Math.min(v.length - 1, i + half); k++) { s += v[k]; c++; }
    return s / c;
  });
}

/** Apex indices: speed minima with a real drop before and a real rise after. */
export function findApexes(speed: number[], d: number[], minDrop = 12, minRise = 8, lookM = 400): number[] {
  const s = smooth(speed);
  const step = d.length > 1 ? (d[d.length - 1] - d[0]) / (d.length - 1) : 1;
  const look = Math.max(5, Math.round(lookM / step));
  const out: number[] = [];
  for (let i = 1; i < s.length - 1; i++) {
    if (!(s[i] <= s[i - 1] && s[i] < s[i + 1])) continue;
    let before = 0, after = 0;
    for (let k = Math.max(0, i - look); k < i; k++) before = Math.max(before, s[k]);
    for (let k = i + 1; k <= Math.min(s.length - 1, i + look); k++) after = Math.max(after, s[k]);
    if (before - s[i] < minDrop || after - s[i] < minRise) continue;
    const prev = out[out.length - 1];
    if (prev != null && d[i] - d[prev] < 60) {
      if (s[i] < s[prev]) out[out.length - 1] = i;
      continue;
    }
    out.push(i);
  }
  return out;
}

/** `lo`/`hi` bound the steering search (the neighbouring apexes): a zone can start after turn-in when corners run together. */
function metrics(r: Resampled, start: number, apex: number, end: number, lo = start, hi = end): CornerMetrics {
  let brakeAt: number | null = null;
  let peakBrake = 0;
  for (let i = start; i <= apex; i++) {
    if (brakeAt == null && r.brake[i] > 0.1) brakeAt = r.d[i];
    peakBrake = Math.max(peakBrake, r.brake[i]);
  }
  // Minimum speed near the reference apex (the driver's own apex can shift a little).
  let minI = apex;
  const win = Math.max(1, Math.round((end - start) * 0.25));
  for (let i = Math.max(start, apex - win); i <= Math.min(end, apex + win); i++) if (r.speed[i] < r.speed[minI]) minI = i;
  let throttleAt: number | null = null;
  for (let i = minI; i <= end; i++) {
    if (r.gas[i] > 0.9) { throttleAt = r.d[i]; break; }
  }
  let coast = 0;
  const step = r.d.length > 1 ? r.d[1] - r.d[0] : 1;
  for (let i = start; i <= end; i++) if (r.gas[i] < 0.05 && r.brake[i] < 0.05) coast += step;
  const t = technique(r, start, minI, end, lo, hi);
  return {
    ...t,
    brakeAt,
    peakBrake,
    minSpeed: r.speed[minI],
    minSpeedAt: r.d[minI],
    throttleAt,
    coastM: coast,
    exitSpeed: r.speed[end],
    apexGear: r.gear[minI],
  };
}

/**
 * The steering phase of a corner around `apex`: the steering direction there,
 * the block around the apex where the wheel stays turned that way (so the
 * other half of an S, or the next corner, does not count), its peak, and the
 * first and last points in the block above 30% of that peak (turn-in, exit).
 * Turn-in is searched from the start of braking (> 10%) when the lap brakes.
 */
export function steerSpan(r: Resampled, start: number, apex: number, end: number, lo0 = start, hi0 = end): { sgn: number; peak: number; turnIn: number; exit: number } {
  const step = r.d.length > 1 ? r.d[1] - r.d[0] : 1;
  const h = Math.max(1, Math.round(4 / step));
  const st = (i: number) => {
    let s = 0, n = 0;
    for (let k = Math.max(lo0, i - h); k <= Math.min(hi0, i + h); k++) { s += r.steer[k]; n++; }
    return n ? s / n : 0;
  };
  // The corner's direction is the way the wheel is turned most over the zone
  // (a moment of opposite lock near the apex is a correction, not the corner).
  let sum = 0;
  for (let i = start; i <= end; i++) sum += r.steer[i];
  const sgn = sum >= 0 ? 1 : -1;
  // Grow the block from the apex; it ends after 20 m without steering that way.
  const gap = Math.max(1, Math.round(20 / step));
  let lo = apex, hi = apex;
  for (let i = apex, last = apex; i >= lo0 && last - i <= gap; i--) if (st(i) * sgn > 0) { last = i; lo = i; }
  for (let i = apex, last = apex; i <= hi0 && i - last <= gap; i++) if (st(i) * sgn > 0) { last = i; hi = i; }
  let peak = 0, peakI = apex;
  for (let i = lo; i <= hi; i++) if (st(i) * sgn > peak) { peak = st(i) * sgn; peakI = i; }
  if (peak <= 0) return { sgn, peak: 0, turnIn: apex, exit: apex };
  // Turn-in is not before the braking for this corner starts: steering before
  // that is the previous bend turning the same way, not this turn-in (#77).
  let b0 = -1;
  for (let i = start; i <= apex && b0 < 0; i++) if (r.brake[i] > 0.1) b0 = i;
  let turnIn = Math.max(lo, Math.min(b0, peakI)), exit = hi;
  while (turnIn < hi && st(turnIn) * sgn < 0.3 * peak) turnIn++;
  while (exit > turnIn && st(exit) * sgn < 0.3 * peak) exit--;
  return { sgn, peak, turnIn, exit };
}

/**
 * Direction changes of a signal beyond `h` (a zigzag with hysteresis): a ramp
 * up then down is 1; every extra wiggle adds 2.
 */
export function reversals(v: number[], h: number): number {
  if (v.length < 2) return 0;
  let n = 0, dir = 0, hi = v[0], lo = v[0];
  for (const x of v) {
    if (dir === 0) {
      hi = Math.max(hi, x); lo = Math.min(lo, x);
      if (x >= lo + h) { dir = 1; hi = x; } else if (x <= hi - h) { dir = -1; lo = x; }
    } else if (dir > 0) {
      if (x > hi) hi = x;
      else if (x < hi - h) { n++; dir = -1; lo = x; }
    } else {
      if (x < lo) lo = x;
      else if (x > lo + h) { n++; dir = 1; hi = x; }
    }
  }
  return n;
}

/** Throttle lifts of more than `h` once the driver is back on it (> 20%), stopping at the next brake. */
export function throttleLifts(gas: number[], brake: number[], h = 0.15): number {
  let on = false, max = 0, low = 0, lifts = 0, inLift = false;
  for (let i = 0; i < gas.length; i++) {
    if (brake[i] > 0.1 && on) break;
    const g = gas[i];
    if (!on) { if (g > 0.2) { on = true; max = g; } continue; }
    if (inLift) {
      low = Math.min(low, g);
      if (g >= low + h || g >= 0.98) { inLift = false; max = g; }
      continue;
    }
    max = Math.max(max, g);
    if (g < max - h) { lifts++; inLift = true; low = g; }
  }
  return lifts;
}

/**
 * Trail braking, one definition for the card and the trail panel (#77): the
 * grid points from turn-in `ti` (steerSpan) for as long as the brake stays
 * above 10%, up to `end`. So it is non-zero exactly when the brake is still on
 * at turn-in. Empty without a turn-in (ti < 0).
 */
export function trailIndices(brake: number[], ti: number, end: number): number[] {
  const out: number[] = [];
  if (ti < 0) return out;
  for (let i = ti; i <= end && brake[i] > 0.1; i++) out.push(i);
  return out;
}

function technique(r: Resampled, start: number, minI: number, end: number, lo: number, hi: number): Required<Pick<CornerMetrics, 'turnInD' | 'brakeOffD' | 'trailM' | 'releaseM' | 'corrections' | 'throttleLifts'>> {
  const step = r.d.length > 1 ? r.d[1] - r.d[0] : 1;
  const span = steerSpan(r, start, minI, end, lo, hi);
  const peak = span.peak, ti = peak > 0 ? span.turnIn : -1;
  // Braking: from the first > 10% before the apex to the release after the peak.
  let b0 = -1, bPeak = -1;
  for (let i = start; i <= minI; i++) {
    if (b0 < 0 && r.brake[i] > 0.1) b0 = i;
    if (b0 >= 0 && (bPeak < 0 || r.brake[i] > r.brake[bPeak])) bPeak = i;
  }
  let off = -1, hard = -1, trail = 0;
  if (b0 >= 0) {
    off = end;
    for (let i = bPeak; i <= end; i++) if (r.brake[i] <= 0.1) { off = i; break; }
    hard = bPeak;
    for (let i = bPeak; i < off; i++) if (r.brake[i] >= 0.8 * r.brake[bPeak]) hard = i;
    trail = trailIndices(r.brake, ti, end).length * step;
  }
  const from = ti >= 0 ? ti : start, ex = ti >= 0 ? span.exit : end;
  // Steering over ±4 m (sample jitter is not a correction), in the corner's direction.
  const h4 = Math.max(1, Math.round(4 / step));
  const steerSeg: number[] = [];
  for (let i = from; i <= ex; i++) {
    let sum = 0, n = 0;
    for (let k = Math.max(0, i - h4); k <= Math.min(r.d.length - 1, i + h4); k++) { sum += r.steer[k]; n++; }
    steerSeg.push((sum / n) * span.sgn);
  }
  const corrections = Math.max(0, reversals(steerSeg, Math.max(0.005, 0.15 * peak)) - 1);
  return {
    turnInD: ti >= 0 ? r.d[ti] : null,
    brakeOffD: off >= 0 ? r.d[off] : null,
    trailM: trail,
    releaseM: off >= 0 ? r.d[off] - r.d[hard] : 0,
    corrections,
    throttleLifts: throttleLifts(r.gas.slice(minI, end + 1), r.brake.slice(minI, end + 1)),
  };
}

/**
 * Each grid point's position across the road: metres from the left edge and
 * the road width there, from the nearest AI-line point. NaN where the lap is
 * more than 30 m from the line (no edges near).
 */
export function lateral(r: Resampled, edges: EdgeLines): { fromLeft: number[]; width: number[] } {
  const n = r.d.length, m = edges.center.length;
  const fromLeft = new Array<number>(n).fill(NaN), width = new Array<number>(n).fill(NaN);
  if (m === 0) return { fromLeft, width };
  const d2 = (j: number, x: number, z: number) => (edges.center[j][0] - x) ** 2 + (edges.center[j][1] - z) ** 2;
  let hint = -1;
  for (let i = 0; i < n; i++) {
    const x = r.x[i], z = r.z[i];
    let best = -1, bd = Infinity;
    const scan = (j: number) => { const dd = d2(j, x, z); if (dd < bd) { bd = dd; best = j; } };
    if (hint >= 0) for (let k = -40; k <= 40; k++) scan(((hint + k) % m + m) % m);
    if (best < 0 || bd > 25 * 25) { best = -1; bd = Infinity; for (let j = 0; j < m; j++) scan(j); }
    hint = best;
    if (bd > 30 * 30) continue;
    const [lx, lz] = edges.left[best], [rx, rz] = edges.right[best];
    const w = Math.hypot(lx - rx, lz - rz);
    if (w < 1e-3) continue;
    const ux = (lx - rx) / w, uz = (lz - rz) / w;
    fromLeft[i] = (lx - x) * ux + (lz - z) * uz;
    width[i] = w;
  }
  return { fromLeft, width };
}

/** Which way the reference turns around index `apex`: L or R (driver's left = (fz, -fx)). */
export function turnDir(r: Resampled, apex: number, spanM = 20): 'L' | 'R' {
  const step = r.d.length > 1 ? r.d[1] - r.d[0] : 1;
  const k = Math.max(1, Math.round(spanM / step));
  const a = Math.max(0, apex - k), c = Math.min(r.d.length - 1, apex + k);
  const fx = r.x[apex] - r.x[a], fz = r.z[apex] - r.z[a];
  const gx = r.x[c] - r.x[apex], gz = r.z[c] - r.z[apex];
  return gx * fz - gz * fx >= 0 ? 'L' : 'R';
}

/**
 * Both laps across the road at the reference's turn-in (steering onset), apex
 * (closest to the inside edge) and exit (steering unwound), or undefined
 * without edges there.
 */
export function cornerLine(ref: Resampled, latRef: ReturnType<typeof lateral>, latYou: ReturnType<typeof lateral>, start: number, apex: number, end: number, dir: 'L' | 'R', lo = start, hi = end): CornerLine | undefined {
  const span = steerSpan(ref, start, apex, end, lo, hi);
  const ti = span.turnIn, ex = span.exit;
  const inside = (fl: number, w: number) => (dir === 'L' ? fl : w - fl);
  let ap = -1;
  for (let i = ti; i <= ex; i++) {
    const v = inside(latRef.fromLeft[i], latRef.width[i]);
    if (Number.isFinite(v) && (ap < 0 || v < inside(latRef.fromLeft[ap], latRef.width[ap]))) ap = i;
  }
  if (ap < 0) return undefined;
  const pt = (i: number): LinePoint | null => {
    const w = latRef.width[i], rf = latRef.fromLeft[i], yf = latYou.fromLeft[i];
    if (![w, rf, yf].every(Number.isFinite)) return null;
    // A lap well off the road here (a spin, a cut) says nothing about its line.
    if (rf < -1.5 || yf < -1.5 || rf > w + 1.5 || yf > w + 1.5) return null;
    return { d: ref.d[i], width: w, refFromLeft: rf, youFromLeft: yf, refInside: inside(rf, w), youInside: inside(yf, w) };
  };
  const a = pt(ti), b = pt(ap), c = pt(ex);
  if (!a || !b || !c) return undefined;
  return { dir, turnIn: a, apex: b, exit: c };
}

const m = (v: number) => `${Math.round(Math.abs(v))} m`;
const m1 = (v: number) => `${Math.abs(v).toFixed(1)} m`;
const kmh = (v: number) => `${Math.round(Math.abs(v))} km/h`;

/** Plain-language findings, most important first. Exported for tests. */
export function tipsFor(ref: CornerMetrics, you: CornerMetrics, line?: CornerLine): string[] {
  const tips: Array<[weight: number, text: string]> = [];
  const dMin = you.minSpeed - ref.minSpeed;
  if (ref.brakeAt != null && you.brakeAt != null) {
    const dBrake = you.brakeAt - ref.brakeAt; // negative = you brake earlier
    if (dBrake <= -8 && dMin <= 2)
      tips.push([Math.abs(dBrake) * 0.6, `You start braking ${m(dBrake)} earlier than the reference. Brake later.`]);
    if (dBrake >= 8 && dMin <= -3)
      tips.push([Math.abs(dMin) * 3, `You brake ${m(dBrake)} later but end up ${kmh(dMin)} slower at the apex: you're over-slowing. Brake a touch earlier and release the brake more gradually into the corner.`]);
  } else if (ref.brakeAt == null && you.brakeAt != null) {
    tips.push([10, 'The reference takes this corner with only a lift. You use the brakes; try lifting instead.']);
  }
  if (dMin <= -3 && !tips.some(([, t]) => t.includes('over-slowing')))
    tips.push([Math.abs(dMin) * 3, `Minimum speed is ${kmh(dMin)} lower (${Math.round(you.minSpeed)} vs ${Math.round(ref.minSpeed)}). Carry more speed through the apex.`]);
  if (ref.peakBrake - you.peakBrake >= 0.15 && you.brakeAt != null)
    tips.push([(ref.peakBrake - you.peakBrake) * 40, `Peak brake pressure is ${Math.round(you.peakBrake * 100)}% vs ${Math.round(ref.peakBrake * 100)}%. Hit the brake harder at the start, then ease off.`]);
  if (ref.throttleAt != null && you.throttleAt != null && you.throttleAt - ref.throttleAt >= 10)
    tips.push([(you.throttleAt - ref.throttleAt) * 0.5, `You're back to full throttle ${m(you.throttleAt - ref.throttleAt)} later. Get on the power earlier on exit.`]);
  if (you.coastM - ref.coastM >= 15)
    tips.push([(you.coastM - ref.coastM) * 0.4, `About ${m(you.coastM - ref.coastM)} more coasting (no pedal). Go from the brake straight to the throttle.`]);
  if (ref.exitSpeed - you.exitSpeed >= 4)
    tips.push([(ref.exitSpeed - you.exitSpeed) * 1.5, `You reach the next braking zone ${kmh(ref.exitSpeed - you.exitSpeed)} slower, so the straight after this corner costs time too.`]);
  if (Math.round(ref.apexGear) !== Math.round(you.apexGear) && ref.apexGear > 0 && you.apexGear > 0)
    tips.push([5, `The reference is in gear ${Math.round(ref.apexGear)} at the apex; you're in ${Math.round(you.apexGear)}.`]);
  // Line (#14): where each lap sits across the road.
  if (line) {
    const wide = line.apex.youInside - line.apex.refInside;
    if (wide >= 1)
      tips.push([wide * 6, `You're ${m1(wide)} wide of the apex (${line.apex.youInside.toFixed(1)} m from the inside edge, reference ${line.apex.refInside.toFixed(1)} m). Get closer to the inside.`]);
    else if (wide <= -1 && dMin <= -3)
      tips.push([Math.abs(wide) * 4, `You're ${m1(wide)} tighter at the apex than the reference and slower through it. Turn in a little later so the corner opens up.`]);
    const entry = (line.turnIn.width - line.turnIn.youInside) - (line.turnIn.width - line.turnIn.refInside);
    if (entry >= 1.2)
      tips.push([entry * 4, `You turn in ${m1(entry)} further from the outside edge than the reference. Use the full width on entry.`]);
    const exit = (line.exit.width - line.exit.youInside) - (line.exit.width - line.exit.refInside);
    if (exit >= 1.2)
      tips.push([exit * 3, `On exit you stay ${m1(exit)} further from the outside edge than the reference. Let the car run out to the edge and get on the power sooner.`]);
  }
  // Trail braking: brake still on while turning in.
  if (you.brakeAt != null && ref.brakeAt != null && ref.trailM != null && you.trailM != null) {
    const less = ref.trailM - you.trailM;
    const rel = you.brakeOffD != null && you.turnInD != null ? you.brakeOffD - you.turnInD : null;
    if (less >= 8) {
      if (rel != null && rel <= -3)
        tips.push([less * 0.8, `You release the brake ${m(rel)} before turn-in; the reference trails it ${m(ref.trailM)} into the corner. Keep a little brake on as you turn in.`]);
      else
        tips.push([less * 0.6, `You trail the brake ${m(you.trailM)} into the corner, the reference ${m(ref.trailM)}. Ease off it more gradually as you turn in.`]);
    } else if (you.trailM - ref.trailM >= 15 && dMin <= -3) {
      tips.push([(you.trailM - ref.trailM) * 0.5, `You stay on the brake ${m(you.trailM - ref.trailM)} further into the corner than the reference and lose apex speed. Release earlier.`]);
    }
    if (less < 8 && ref.releaseM != null && you.releaseM != null && ref.releaseM - you.releaseM >= 12)
      tips.push([(ref.releaseM - you.releaseM) * 0.5, `You come off the brake in ${m(you.releaseM)}; the reference eases off over ${m(ref.releaseM)}.`]);
  }
  if (you.corrections != null && ref.corrections != null && you.corrections - ref.corrections >= 2)
    tips.push([(you.corrections - ref.corrections) * 4, `${you.corrections} steering corrections mid-corner (reference ${ref.corrections}). One smooth input is faster; corrections scrub speed.`]);
  if (you.throttleLifts != null && ref.throttleLifts != null && you.throttleLifts > ref.throttleLifts)
    tips.push([(you.throttleLifts - ref.throttleLifts) * 6, `You lift off the throttle ${you.throttleLifts === 1 ? 'once' : `${you.throttleLifts} times`} on exit (reference ${ref.throttleLifts === 0 ? 'none' : ref.throttleLifts}). Squeeze it on once and keep it there.`]);
  return tips.sort((a, b) => b[0] - a[0]).map(([, t]) => t);
}

export interface CoachOptions {
  /** Road edges: enables the line metrics. */
  edges?: EdgeLines | null;
  /** The track's shared corner list (corners.ts: fractions of the lap, with
   * their turn numbers); replaces the speed-trace apexes and their numbering. */
  corners?: TrackCorner[];
}

/** Grid index of each AI corner's apex, dropping any that land on the same point. */
function aiApexes(ref: Resampled, corners: TrackCorner[]): Array<{ i: number; c: TrackCorner }> {
  const last = ref.d.length - 1, len = ref.d[last] || 1;
  const step = ref.d.length > 1 ? ref.d[1] - ref.d[0] : 1;
  const out: Array<{ i: number; c: TrackCorner }> = [];
  for (const c of corners) {
    const i = Math.min(last, Math.max(1, Math.round((c.apex * len) / step)));
    if (out.length && i <= out[out.length - 1].i) continue;
    out.push({ i, c });
  }
  return out;
}

/** Corners of the reference lap (or of the track's AI line) with what B did differently. */
export function coach(ref: Resampled, you: Resampled, deltaS: number[], opts: CoachOptions = {}): Corner[] {
  const ai = opts.corners?.length ? aiApexes(ref, opts.corners) : [];
  const apexes = ai.length ? ai.map((a) => a.i) : findApexes(ref.speed, ref.d);
  if (apexes.length === 0) return [];
  const latRef = opts.edges?.center.length ? lateral(ref, opts.edges) : null;
  const latYou = opts.edges?.center.length ? lateral(you, opts.edges) : null;
  // Each corner's zone runs from the speed peak before it to the speed peak before the next one.
  const peakBetween = (a: number, b: number) => {
    let best = a;
    for (let i = a; i <= b; i++) if (ref.speed[i] > ref.speed[best]) best = i;
    return best;
  };
  const starts = apexes.map((apex, k) => peakBetween(k === 0 ? 0 : apexes[k - 1], apex));
  const last = ref.d.length - 1;
  return apexes.map((apex, k) => {
    const start = starts[k];
    const end = k + 1 < apexes.length ? starts[k + 1] : last;
    const lo = k > 0 ? apexes[k - 1] : 0, hi = k + 1 < apexes.length ? apexes[k + 1] : last;
    const r = metrics(ref, start, apex, end, Math.min(lo, start), Math.max(hi, end));
    const y = metrics(you, start, apex, end, Math.min(lo, start), Math.max(hi, end));
    const dir = (ai.length ? ai[k].c.dir : undefined) ?? turnDir(ref, apex);
    const line = latRef && latYou ? cornerLine(ref, latRef, latYou, start, apex, end, dir, Math.min(lo, start), Math.max(hi, end)) : undefined;
    return {
      n: (ai.length ? ai[k].c.n : undefined) ?? k + 1,
      name: ai.length ? ai[k].c.name : undefined,
      dir,
      line,
      startD: ref.d[start],
      apexD: ref.d[apex],
      endD: ref.d[end],
      lossS: deltaS[end] - deltaS[start],
      ref: r,
      you: y,
      tips: tipsFor(r, y, line),
    };
  });
}
