// Trail braking per corner (#77): the brake release against the steering,
// grip use (g-g), and the release metrics of lap B against lap A, from the
// stored samples only (brake, steer, speed, x/z, time on the distance grid).
// Pure computations first (tested in trail.test.ts), then the card panel.

import type { Resampled } from './compare';
import { steerSpan, trailIndices, type Corner } from './coach';
import './trail.css';

const A = '#4c9aff';
const B = '#ff8b3d';
const G = 9.81;

/** One point of the release chart: metres to the apex (negative before it). */
export interface ReleasePoint {
  x: number;
  /** 0..1 */
  brake: number;
  /** Steering towards the corner, as a share of this lap's peak in the window (0..1). */
  steer: number;
}

export interface TrailMetrics {
  braked: boolean;
  /** Peak brake 0..1, and seconds from first bite (> 10%) to 90% of it. */
  peak: number;
  toPeakS: number;
  /** Brake still on at turn-in (steering at 30% of the corner's peak), 0..1. */
  atTurnIn: number;
  /** Metres off the brake (≤ 10%) before turn-in; negative = still on after it. */
  offBeforeTurnInM: number;
  /** Seconds from the end of full braking (80% of the peak) to off. */
  releaseS: number;
  /** Mean release rate over that time, and the fastest over any 0.1 s (% of pedal per second). */
  releaseRate: number;
  peakRate: number;
  /** RMS change of the release rate (% per second²): 0 for an even ramp. */
  jerk: number;
  /** Metres and seconds from turn-in with the brake still above 10% (coach.ts trailIndices). */
  overlapM: number;
  overlapS: number;
}

export interface GripTrace {
  /** Lateral g (towards the corner, absolute), longitudinal g (+ = accelerating), brake 0..1. */
  lat: number[];
  lon: number[];
  brake: number[];
}

function smooth(v: number[], half: number): number[] {
  return v.map((_, i) => {
    let s = 0, c = 0;
    for (let k = Math.max(0, i - half); k <= Math.min(v.length - 1, i + half); k++) {
      if (Number.isFinite(v[k])) { s += v[k]; c++; }
    }
    return c ? s / c : NaN;
  });
}

const clampI = (r: Resampled, i: number) => Math.min(r.d.length - 1, Math.max(0, i));
const stepOf = (r: Resampled) => (r.d.length > 1 ? r.d[1] - r.d[0] : 2);

/** Brake and steering from index `i0` to `i1`, x relative to `apexD`. */
export function releaseTrace(r: Resampled, i0: number, i1: number, apexD: number, sgn: number): ReleasePoint[] {
  let peak = 0;
  for (let i = i0; i <= i1; i++) peak = Math.max(peak, r.steer[i] * sgn);
  const out: ReleasePoint[] = [];
  for (let i = i0; i <= i1; i++) {
    out.push({ x: r.d[i] - apexD, brake: r.brake[i], steer: peak > 0 ? Math.max(0, (r.steer[i] * sgn) / peak) : 0 });
  }
  return out;
}

/**
 * The braking of one lap through a corner zone [start, end] with its slowest
 * point at `minI`. `span` is the steering phase (coach.ts steerSpan).
 */
export function trailMetrics(r: Resampled, start: number, minI: number, end: number, span: { sgn: number; peak: number; turnIn: number }): TrailMetrics {
  const none: TrailMetrics = { braked: false, peak: 0, toPeakS: 0, atTurnIn: 0, offBeforeTurnInM: 0, releaseS: 0, releaseRate: 0, peakRate: 0, jerk: 0, overlapM: 0, overlapS: 0 };
  const b = r.brake, t = r.t, step = stepOf(r);
  let b0 = -1;
  for (let i = start; i <= minI; i++) if (b[i] > 0.1) { b0 = i; break; }
  if (b0 < 0) return none;
  let bp = b0;
  for (let i = b0; i <= minI; i++) if (b[i] > b[bp]) bp = i;
  const peak = b[bp];
  let p90 = b0;
  while (p90 < bp && b[p90] < 0.9 * peak) p90++;
  let off = end;
  for (let i = bp; i <= end; i++) if (b[i] <= 0.1) { off = i; break; }
  let hard = bp;
  for (let i = bp; i < off; i++) if (b[i] >= 0.8 * peak) hard = i;
  const sec = (i: number, j: number) => (t[j] - t[i]) / 1000;
  const releaseS = Math.max(0, sec(hard, off));
  // Release rates over at least 0.1 s, then how unevenly the rate changes.
  const rates: Array<[number, number]> = []; // [time s, rate %/s]
  let peakRate = 0;
  for (let i = hard; i < off; i++) {
    let j = i + 1;
    while (j < off && sec(i, j) < 0.1) j++;
    const dt = sec(i, j);
    if (dt <= 0) continue;
    const rate = ((b[i] - b[j]) * 100) / dt;
    if (dt >= 0.1) peakRate = Math.max(peakRate, rate);
    rates.push([(t[i] + t[j]) / 2000, rate]);
  }
  if (peakRate === 0 && releaseS > 0) peakRate = ((b[hard] - b[off]) * 100) / releaseS;
  let jerk = 0;
  if (rates.length >= 3) {
    let s2 = 0, n = 0;
    for (let k = 1; k < rates.length - 1; k++) {
      const dt = rates[k + 1][0] - rates[k - 1][0];
      if (dt <= 0) continue;
      s2 += ((rates[k + 1][1] - rates[k - 1][1]) / dt) ** 2;
      n++;
    }
    jerk = n ? Math.sqrt(s2 / n) : 0;
  }
  const ti = span.peak > 0 ? span.turnIn : -1;
  // Same trail as the card's (coach.ts trailIndices), from the same turn-in.
  let overlapM = 0, overlapS = 0;
  for (const i of trailIndices(b, ti, end)) {
    overlapM += step;
    overlapS += i + 1 < r.t.length ? sec(i, i + 1) : 0;
  }
  return {
    braked: true,
    peak,
    toPeakS: Math.max(0, sec(b0, p90)),
    atTurnIn: ti >= 0 ? b[ti] : 0,
    offBeforeTurnInM: ti >= 0 ? r.d[ti] - r.d[off] : 0,
    releaseS,
    releaseRate: releaseS > 0 ? ((b[hard] - b[off]) * 100) / releaseS : 0,
    peakRate,
    jerk,
    overlapM,
    overlapS,
  };
}

/**
 * Grip use from index i0 to i1: longitudinal g from the speed derivative over
 * time, lateral g = v² × curvature of the smoothed x/z path. NaN where the
 * numbers are not believable (a reset, a jump in position).
 */
export function gripTrace(r: Resampled, i0: number, i1: number): GripTrace {
  const pad = 12;
  const a = clampI(r, i0 - pad), z1 = clampI(r, i1 + pad);
  const idx = Array.from({ length: z1 - a + 1 }, (_, k) => a + k);
  const v = smooth(idx.map((i) => r.speed[i] / 3.6), 3);
  const tt = idx.map((i) => r.t[i] / 1000);
  const x = smooth(idx.map((i) => r.x[i]), 4);
  const z = smooth(idx.map((i) => r.z[i]), 4);
  const n = idx.length, h = 2;
  const lon = new Array<number>(n).fill(NaN), lat = new Array<number>(n).fill(NaN);
  const heading = (k: number) => Math.atan2(z[k + 1] - z[k - 1], x[k + 1] - x[k - 1]);
  for (let k = h + 1; k < n - h - 1; k++) {
    const dt = tt[k + h] - tt[k - h];
    if (dt > 0) lon[k] = (v[k + h] - v[k - h]) / dt / G;
    let dth = heading(k + h) - heading(k - h);
    while (dth > Math.PI) dth -= 2 * Math.PI;
    while (dth < -Math.PI) dth += 2 * Math.PI;
    let s = 0;
    for (let j = k - h; j < k + h; j++) s += Math.hypot(x[j + 1] - x[j], z[j + 1] - z[j]);
    if (s > 0.2) lat[k] = (v[k] ** 2 * Math.abs(dth / s)) / G;
  }
  const ok = (g: number) => (Number.isFinite(g) && Math.abs(g) < 5 ? g : NaN);
  const lonS = smooth(lon.map(ok), 2), latS = smooth(lat.map(ok), 2);
  const from = i0 - a, to = i1 - a;
  return {
    lat: latS.slice(from, to + 1),
    lon: lonS.slice(from, to + 1),
    brake: idx.slice(from, to + 1).map((i) => r.brake[i]),
  };
}

const pct = (v: number) => `${Math.round(v * 100)}%`;
const s1 = (v: number) => `${v.toFixed(2)} s`;
const m = (v: number) => `${Math.round(Math.abs(v))} m`;

/** One plain line: what lap B's braking does differently from lap A's here. */
export function verdict(you: TrailMetrics, ref: TrailMetrics): string {
  if (!you.braked && !ref.braked) return 'Lift only on both laps: no braking here.';
  if (!you.braked) return 'You only lift here; the reference brakes.';
  if (!ref.braked) return 'The reference only lifts here; you brake.';
  if (you.atTurnIn < 0.05 && ref.atTurnIn >= 0.1 && you.offBeforeTurnInM >= 5)
    return `Off the brake ${m(you.offBeforeTurnInM)} before turn-in; the reference still has ${pct(ref.atTurnIn)} on as it turns. Carry some brake into the turn.`;
  if (ref.releaseS > 0 && you.releaseS < 0.7 * ref.releaseS && you.peakRate > 1.4 * ref.peakRate)
    return `Release is too sudden: ${s1(you.releaseS)} against ${s1(ref.releaseS)}. Ease off as you turn.`;
  if (you.overlapM - ref.overlapM >= 15)
    return `You stay on the brake ${m(you.overlapM - ref.overlapM)} further into the turn than the reference. Release earlier.`;
  if (ref.peak - you.peak >= 0.15)
    return `Soft initial bite: ${pct(you.peak)} peak against ${pct(ref.peak)}. Hit the brake harder at the start.`;
  if (you.toPeakS - ref.toPeakS >= 0.15)
    return `Slow initial bite: ${s1(you.toPeakS)} to peak pressure against ${s1(ref.toPeakS)}. Get to full pressure sooner.`;
  if (ref.overlapM - you.overlapM >= 10)
    return `You trail the brake ${m(you.overlapM)} into the turn, the reference ${m(ref.overlapM)}. Ease off more gradually as you turn.`;
  return 'Braking and release close to the reference.';
}

export interface CornerTrail {
  ref: TrailMetrics;
  you: TrailMetrics;
  /** Chart window, grid indices. */
  i0: number;
  i1: number;
  sgn: number;
  verdict: string;
}

/** Both laps' trail braking for one coach corner (lap A = ra = ref, lap B = rb = you). */
export function cornerTrail(c: Corner, ra: Resampled, rb: Resampled): CornerTrail {
  const step = stepOf(ra);
  const idx = (d: number) => clampI(ra, Math.round(d / step));
  const start = idx(c.startD), end = idx(c.endD);
  const one = (r: Resampled, minAt: number, turnInD: number | null | undefined) => {
    const minI = Math.min(end, Math.max(start, idx(minAt)));
    const span = steerSpan(r, start, minI, end);
    // The turn-in the card's line facts use (coach.ts), when it has one.
    if (turnInD != null && span.peak > 0) span.turnIn = idx(turnInD);
    return { m: trailMetrics(r, start, minI, end, span), sgn: span.sgn };
  };
  const ref = one(ra, c.ref.minSpeedAt, c.ref.turnInD), you = one(rb, c.you.minSpeedAt, c.you.turnInD);
  // From 20 m before the first lap to brake to 60 m past the apex, inside the zone.
  let first = idx(c.apexD) - Math.round(80 / step);
  for (const r of [ra, rb]) for (let i = start; i <= idx(c.apexD); i++) if (r.brake[i] > 0.1) { first = Math.min(first, i); break; }
  const i0 = Math.max(start, first - Math.round(20 / step));
  const i1 = Math.min(end, idx(c.apexD) + Math.round(60 / step));
  return { ref: ref.m, you: you.m, i0, i1, sgn: ref.sgn, verdict: verdict(you.m, ref.m) };
}

// ---------------------------------------------------------------- panel

function canvas(w: number, h: number): [HTMLCanvasElement, CanvasRenderingContext2D] {
  const cv = document.createElement('canvas');
  cv.width = w * 2;
  cv.height = h * 2;
  cv.style.width = `${w}px`;
  cv.style.height = `${h}px`;
  const ctx = cv.getContext('2d')!;
  ctx.scale(2, 2);
  return [cv, ctx];
}

function releaseChart(ta: ReleasePoint[], tb: ReleasePoint[]): HTMLCanvasElement {
  const W = 300, H = 150, L = 30, R = 28, T = 8, Bm = 20;
  const [cv, ctx] = canvas(W, H);
  const all = [...ta, ...tb];
  const x0 = Math.min(...all.map((p) => p.x)), x1 = Math.max(...all.map((p) => p.x));
  const X = (x: number) => L + ((x - x0) / (x1 - x0 || 1)) * (W - L - R);
  const Y = (v: number) => T + (1 - v) * (H - T - Bm);
  ctx.font = '10px system-ui, sans-serif';
  ctx.strokeStyle = '#2c3440';
  ctx.fillStyle = '#8b96a5';
  ctx.lineWidth = 1;
  for (const v of [0, 0.5, 1]) {
    ctx.beginPath(); ctx.moveTo(L, Y(v)); ctx.lineTo(W - R, Y(v)); ctx.stroke();
    ctx.textAlign = 'right'; ctx.fillText(`${v * 100}`, L - 4, Y(v) + 3);
  }
  ctx.textAlign = 'left';
  ctx.fillText('steer', W - R + 3, Y(1) + 3);
  // Apex line and distance ticks.
  ctx.strokeStyle = '#5a6575';
  ctx.setLineDash([3, 3]);
  ctx.beginPath(); ctx.moveTo(X(0), T); ctx.lineTo(X(0), H - Bm); ctx.stroke();
  ctx.setLineDash([]);
  ctx.textAlign = 'center';
  for (let d = Math.ceil(x0 / 50) * 50; d <= x1; d += 50) ctx.fillText(d === 0 ? 'apex' : `${d}`, X(d), H - 6);
  const line = (pts: ReleasePoint[], key: 'brake' | 'steer', color: string, dash: number[], width: number) => {
    ctx.strokeStyle = color; ctx.lineWidth = width; ctx.setLineDash(dash);
    ctx.beginPath();
    pts.forEach((p, i) => (i ? ctx.lineTo(X(p.x), Y(p[key])) : ctx.moveTo(X(p.x), Y(p[key]))));
    ctx.stroke();
  };
  line(ta, 'steer', A, [4, 3], 1);
  line(tb, 'steer', B, [4, 3], 1);
  line(ta, 'brake', A, [], 1.8);
  line(tb, 'brake', B, [], 1.8);
  ctx.setLineDash([]);
  return cv;
}

/** Brake colour: the lap's colour off the brake, red at full brake. */
function brakeColor(base: string, brake: number): string {
  const hex = (s: string, k: number) => parseInt(s.slice(1 + 2 * k, 3 + 2 * k), 16);
  const f = Math.min(1, Math.max(0, brake));
  const mix = (k: number) => Math.round(hex(base, k) + ([255, 59, 59][k] - hex(base, k)) * f);
  return `rgb(${mix(0)},${mix(1)},${mix(2)})`;
}

function ggPlot(g: GripTrace, base: string, label: string, maxG: number): HTMLCanvasElement {
  const rad = 66, W = rad + 30, H = 2 * rad + 18, c = H / 2;
  const [cv, ctx] = canvas(W, H);
  const P = (lat: number, lon: number): [number, number] => [12 + (lat / maxG) * rad, c - (lon / maxG) * rad];
  ctx.strokeStyle = '#2c3440';
  ctx.lineWidth = 1;
  ctx.beginPath(); ctx.arc(12, c, rad, -Math.PI / 2, Math.PI / 2); ctx.stroke();
  ctx.beginPath(); ctx.moveTo(12, c - rad); ctx.lineTo(12, c + rad); ctx.moveTo(12, c); ctx.lineTo(12 + rad, c); ctx.stroke();
  ctx.font = '10px system-ui, sans-serif';
  ctx.fillStyle = '#8b96a5';
  ctx.fillText(`${maxG.toFixed(1)} g`, 12 + rad * 0.72, c - rad * 0.72 - 2);
  ctx.fillText('brake', 15, c + rad - 2);
  ctx.fillText('turn', 12 + rad - 22, c + 12);
  ctx.fillStyle = base;
  ctx.font = 'bold 11px system-ui, sans-serif';
  ctx.fillText(label, W - 12, 12);
  ctx.lineWidth = 2;
  for (let i = 1; i < g.lat.length; i++) {
    const a = [g.lat[i - 1], g.lon[i - 1]], b = [g.lat[i], g.lon[i]];
    if (![...a, ...b].every(Number.isFinite)) continue;
    ctx.strokeStyle = brakeColor(base, g.brake[i]);
    ctx.beginPath(); ctx.moveTo(...P(a[0], a[1])); ctx.lineTo(...P(b[0], b[1])); ctx.stroke();
  }
  return cv;
}

function metricsTable(you: TrailMetrics, ref: TrailMetrics): HTMLElement {
  const t = document.createElement('table');
  t.className = 'trail-metrics';
  const row = (name: string, b: string, a: string, worse = false) => {
    const tr = document.createElement('tr');
    for (const [v, cls] of [[name, ''], [b, 'num' + (worse ? ' worse' : '')], [a, 'num']] as const) {
      const td = document.createElement('td');
      td.textContent = v;
      if (cls) td.className = cls;
      tr.append(td);
    }
    t.append(tr);
  };
  row('', 'B', 'A');
  if (!you.braked || !ref.braked) return t;
  row('Peak brake', pct(you.peak), pct(ref.peak), ref.peak - you.peak >= 0.15);
  row('Time to peak', s1(you.toPeakS), s1(ref.toPeakS), you.toPeakS - ref.toPeakS >= 0.15);
  row('Brake at turn-in', pct(you.atTurnIn), pct(ref.atTurnIn), you.atTurnIn < 0.05 && ref.atTurnIn >= 0.1);
  row('Release', s1(you.releaseS), s1(ref.releaseS), ref.releaseS > 0 && you.releaseS < 0.7 * ref.releaseS);
  row('Release rate (max)', `${Math.round(you.peakRate)} %/s`, `${Math.round(ref.peakRate)} %/s`, you.peakRate > 1.4 * ref.peakRate);
  const jk = (v: number) => (v > 0 ? `${(v / 1000).toFixed(1)}k %/s²` : '–');
  row('Release jerk', jk(you.jerk), jk(ref.jerk));
  row('Brake + steer', `${m(you.overlapM)} · ${s1(you.overlapS)}`, `${m(ref.overlapM)} · ${s1(ref.overlapS)}`);
  return t;
}

/** The trail-braking panel appended to a coach corner card. */
export function trailPanel(c: Corner, ra: Resampled, rb: Resampled): HTMLElement {
  const box = document.createElement('div');
  box.className = 'trail';
  const tr = cornerTrail(c, ra, rb);
  const v = document.createElement('div');
  v.className = 'trail-verdict';
  v.textContent = tr.verdict;
  if (!tr.you.braked && !tr.ref.braked) {
    box.append(v);
    return box;
  }
  const charts = document.createElement('div');
  charts.className = 'trail-charts';
  const ta = releaseTrace(ra, tr.i0, tr.i1, c.apexD, tr.sgn);
  const tb = releaseTrace(rb, tr.i0, tr.i1, c.apexD, tr.sgn);
  const ga = gripTrace(ra, tr.i0, tr.i1), gb = gripTrace(rb, tr.i0, tr.i1);
  let maxG = 1;
  for (const g of [ga, gb]) for (let i = 0; i < g.lat.length; i++) {
    const h = Math.hypot(g.lat[i], g.lon[i]);
    if (Number.isFinite(h)) maxG = Math.max(maxG, h);
  }
  maxG = Math.ceil(maxG * 2) / 2;
  const gg = document.createElement('div');
  gg.className = 'trail-gg';
  gg.append(ggPlot(ga, A, 'A', maxG), ggPlot(gb, B, 'B', maxG));
  charts.append(releaseChart(ta, tb), gg);
  const hint = document.createElement('div');
  hint.className = 'muted trail-hint';
  hint.textContent = 'Brake % to the apex (solid) with steering (dashed); grip use: braking down, turning right, redder = more brake.';
  box.append(v, charts, metricsTable(tr.you, tr.ref), hint);
  return box;
}
