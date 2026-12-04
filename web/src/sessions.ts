// Sessions (#17) with per-corner consistency (#13): how a run of laps went,
// and in which corners the time varies from lap to lap.

import './sessions.css';
import { tableChips } from './lapsfilter';
import { fmtDelta, fmtLap, getSession, lapSamples, listLaps, listSessions, pretty, type Session, type SessionDetail, type SessionLap, type TyreSummary } from './api';
import { coach } from './coach';
import type { TrackCorner } from './cornernames';
import { trackCornerList } from './corners';
import { delta, grid, resample, type Resampled } from './compare';
import { debriefSection, type DebriefInput } from './debrief';
import { pressureCard } from './pressure';
import { consistencyCard } from './consistency';
import { limitsCard } from './limits';
import { sessionFundamentals } from './fundamentals';
import { progressLink } from './progress';
import { trackLink } from './trackpage';
import { sessionGoals } from './goals';
import { sessionPlan } from './plan';
import { sessionSpokenDebrief } from './spokendebrief';
import { balanceSection } from './handling';
import { simStat } from './simlap';
import { addJunkPrompts } from './junk';
import { previousHash } from './nav';
import { pageHead } from './pagehead';
import { motecSessionLinks } from './motec';
import { clipsLink } from './clips'; // #305
import { excludedBanner, isExcluded, loadShowExcluded, rowAction, sessionActions, showExcludedToggle, visible } from './exclude';

// ------------------------------------------------------------------ maths (tested)

export interface CornerStat {
  n: number;
  startD: number;
  apexD: number;
  endD: number;
  /** Corner time (s) per lap, in the order the laps were given. */
  times: number[];
  /** Fastest of those, its average and sample standard deviation (s). */
  best: number;
  avg: number;
  std: number;
  /** Seconds the average loses to your best time through this corner. */
  spreadCost: number;
  /** Corner time on the reference lap (s), when there is one. */
  ref: number | null;
  /** Seconds your best through here loses to the reference (null without one). */
  slowBy: number | null;
  /** Spread of the braking point (m) and minimum speed (km/h) across laps. */
  brakeSpreadM: number | null;
  minSpeedSpread: number;
  minSpeedAvg: number;
  verdict: 'inconsistent' | 'slow' | 'ok';
}

export function mean(v: number[]): number {
  return v.length ? v.reduce((a, b) => a + b, 0) / v.length : 0;
}

/** Sample standard deviation (0 with fewer than two values). */
export function stdDev(v: number[]): number {
  if (v.length < 2) return 0;
  const m = mean(v);
  return Math.sqrt(v.reduce((a, b) => a + (b - m) ** 2, 0) / (v.length - 1));
}

/**
 * Thresholds for the verdicts. A corner is inconsistent when its spread is at
 * least INCONSISTENT_STD_S and stands out against your other corners
 * (INCONSISTENT_VS_MEDIAN × the median spread), or the braking point moves
 * INCONSISTENT_BRAKE_M or more.
 */
export const INCONSISTENT_STD_S = 0.08;
export const INCONSISTENT_VS_MEDIAN = 1.5;
export const INCONSISTENT_BRAKE_M = 12;
export const SLOW_S = 0.08;

function indexAt(d: number[], x: number): number {
  let i = 0;
  while (i < d.length - 1 && d[i] < x) i++;
  return i;
}

/**
 * Per-corner consistency. Corners are the track's shared list (`shared`), else
 * found on `best` (the session's best lap); every lap in `laps` is timed through each corner.
 * All laps must be resampled on the same grid. `ref` (optional) is the lap to
 * call a corner slow against: your all-time best, or another driver.
 */
export function median(v: number[]): number {
  if (v.length === 0) return 0;
  const s = [...v].sort((a, b) => a - b);
  const h = s.length >> 1;
  return s.length % 2 ? s[h] : (s[h - 1] + s[h]) / 2;
}

export function cornerConsistency(best: Resampled, laps: Resampled[], ref: Resampled | null = null, shared: TrackCorner[] = []): CornerStat[] {
  if (laps.length === 0) return [];
  const perLap = laps.map((l) => coach(best, l, delta(best, l), { corners: shared }));
  const corners = perLap[0];
  const timesOf = (k: number, bestTime: number) => perLap.map((cs) => bestTime + cs[k].lossS);
  const zone = (c: { startD: number; endD: number }) => [indexAt(best.d, c.startD), indexAt(best.d, c.endD)] as const;
  const stdLimit = Math.max(INCONSISTENT_STD_S, INCONSISTENT_VS_MEDIAN * median(corners.map((c, k) => {
    const [s, e] = zone(c);
    return stdDev(timesOf(k, (best.t[e] - best.t[s]) / 1000));
  })));
  return corners.map((c, k) => {
    const [s, e] = zone(c);
    const bestTime = (best.t[e] - best.t[s]) / 1000;
    const times = timesOf(k, bestTime);
    const brakes = perLap.map((cs) => cs[k].you.brakeAt).filter((b): b is number => b != null);
    const mins = perLap.map((cs) => cs[k].you.minSpeed);
    const fastest = Math.min(...times);
    const avg = mean(times);
    const std = stdDev(times);
    const refTime = ref ? (ref.t[e] - ref.t[s]) / 1000 : null;
    const slowBy = refTime != null ? fastest - refTime : null;
    const brakeSpreadM = brakes.length >= 2 ? stdDev(brakes) : null;
    const enough = laps.length >= 3;
    const verdict: CornerStat['verdict'] =
      enough && (std >= stdLimit || (brakeSpreadM ?? 0) >= INCONSISTENT_BRAKE_M)
        ? 'inconsistent'
        : slowBy != null && slowBy >= SLOW_S
          ? 'slow'
          : 'ok';
    return {
      n: c.n,
      startD: c.startD,
      apexD: c.apexD,
      endD: c.endD,
      times,
      best: fastest,
      avg,
      std,
      spreadCost: avg - fastest,
      ref: refTime,
      slowBy,
      brakeSpreadM,
      minSpeedSpread: stdDev(mins),
      minSpeedAvg: mean(mins),
      verdict,
    };
  });
}

/** Litres used on each lap from the fuel left at each lap's end (null where unknown or refuelled). */
export function fuelUsed(laps: Array<Pick<SessionLap, 'fuel'>>): Array<number | null> {
  return laps.map((l, i) => {
    const prev = i > 0 ? laps[i - 1].fuel : null;
    if (prev == null || l.fuel == null) return null;
    const used = prev - l.fuel;
    return used > 0 ? used : null;
  });
}

export const WHEELS = ['FL', 'FR', 'RL', 'RR'] as const;

/** One tyre figure per wheel and per lap, in session order (null where the lap has none). */
export function tyreSeries(laps: Array<Pick<SessionLap, 'tyres'>>, pick: (t: TyreSummary) => number[] | null | undefined): Array<Array<number | null>> {
  return WHEELS.map((_, w) => laps.map((l) => {
    const v = l.tyres ? pick(l.tyres)?.[w] : undefined;
    return v != null && Number.isFinite(v) ? v : null;
  }));
}

/** The tyre trends to chart: only figures at least two laps of the session have. */
export function tyreTrends(laps: Array<Pick<SessionLap, 'tyres'>>) {
  const all: Array<{ title: string; unit: string; digits: number; series: Array<Array<number | null>> }> = [
    { title: 'Pressure at the end of each lap', unit: 'psi', digits: 1, series: tyreSeries(laps, (t) => t.psi?.end) },
    { title: 'Highest core temperature', unit: '°C', digits: 0, series: tyreSeries(laps, (t) => t.core_c?.max) },
    { title: 'Wear at the end of each lap (100 = new)', unit: '', digits: 1, series: tyreSeries(laps, (t) => t.wear_end) },
    { title: 'Highest brake temperature', unit: '°C', digits: 0, series: tyreSeries(laps, (t) => t.brake_max_c) },
  ];
  return all.filter((c) => c.series.some((s) => s.filter((v) => v != null).length >= 2));
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const SVG = 'http://www.w3.org/2000/svg';
function svg<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string | number> = {}, ...kids: Node[]) {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  e.append(...kids);
  return e;
}

const where = (s: { track: string; layout: string; car: string }) =>
  `${pretty(s.track)}${s.layout ? ' · ' + pretty(s.layout) : ''} — ${pretty(s.car)}`;
const secs = (ms: number | null) => (ms == null ? '—' : `${(ms / 1000).toFixed(3)} s`);
const duration = (ms: number) => {
  const m = Math.round(ms / 60000);
  return m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, '0')}`;
};
const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' });
const clock = (ms: number) => new Date(ms).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });

export async function showSessions(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading sessions…'));
  let sessions: Session[];
  try {
    sessions = await listSessions();
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load sessions: ${e}`));
    return;
  }
  if (sessions.length === 0) {
    app.replaceChildren(el('p', { class: 'muted' }, 'No sessions yet. Drive some laps in AC and they appear here.'));
    return;
  }
  const table = el('table', { class: 'sessions' },
    el('tr', {}, ...['When', 'Track — car', 'Laps', 'Best', 'Average', 'Std dev', 'Length', ''].map((h) => el('th', {}, h))));
  const excludedCount = sessions.filter(isExcluded).length;
  for (const s of visible(sessions, loadShowExcluded())) {
    const row = el('tr', { class: isExcluded(s) ? 'link excluded' : 'link', 'data-key': String(s.key) },
      el('td', {}, el('a', { href: `#/sessions/${s.key}` }, `${day(s.start_ms)} ${clock(s.start_ms)}`)),
      el('td', {}, where(s), el('span', { class: 'muted' }, ` · ${s.game.toUpperCase()}`)),
      el('td', { class: 'num' }, `${s.valid_laps}`, el('span', { class: 'muted' }, ` / ${s.lap_count}`)),
      el('td', { class: 'num' }, s.best_ms != null ? fmtLap(s.best_ms) : '—'),
      el('td', { class: 'num' }, s.avg_ms != null ? fmtLap(Math.round(s.avg_ms)) : '—'),
      el('td', { class: 'num' }, s.std_ms != null ? secs(s.std_ms) : '—'),
      el('td', { class: 'muted' }, duration(s.end_ms - s.start_ms)),
      el('td', {}, rowAction(s, () => void showSessions(app))),
    );
    row.onclick = (ev) => { if (!(ev.target as HTMLElement).closest('a')) location.hash = `#/sessions/${s.key}`; };
    table.append(row);
  }
  app.replaceChildren(
    pageHead({ title: 'Sessions', sub: 'Your laps per car and track; a break of more than 15 minutes starts a new session.', actions: [el('a', { href: '#/progress', class: 'btn ghost' }, 'Progress over time')] }),
    el('section', { class: 'combo' },
      el('div', { class: 'excl-head' },
        el('p', { class: 'muted hint' }, 'Laps = valid / all. Best, average and std dev use valid timed laps only.'),
        showExcludedToggle(excludedCount, () => void showSessions(app))),
      table),
  );
  void addJunkPrompts(table as HTMLTableElement, () => void showSessions(app));
}

/** Lap times in session order: valid filled, invalid hollow; best and average as lines. */
function lapChart(laps: SessionLap[], best: number | null, avg: number | null): SVGSVGElement {
  const order = new Map(laps.map((l, i) => [l.id, i + 1]));
  const pts = laps.filter((l) => l.kind === 'timed');
  const W = 760, H = 240, L = 64, R = 12, T = 12, B = 28;
  const plot = svg('svg', { viewBox: `0 0 ${W} ${H}`, class: 'lapchart' });
  if (pts.length === 0) return plot;
  // Scale to the valid laps so one big moment does not flatten the rest; invalid outliers clip to the top.
  const valid = pts.filter((l) => l.valid).map((l) => l.lap_ms);
  const base = valid.length ? valid : pts.map((l) => l.lap_ms);
  let lo = Math.min(...base), hi = Math.max(...base);
  const pad = Math.max(300, (hi - lo) * 0.15);
  lo -= pad; hi += pad;
  const x = (i: number) => L + (pts.length === 1 ? (W - L - R) / 2 : (i * (W - L - R)) / (pts.length - 1));
  const y = (ms: number) => T + (1 - (Math.min(ms, hi) - lo) / (hi - lo)) * (H - T - B);
  for (let k = 0; k <= 4; k++) {
    const ms = lo + ((hi - lo) * k) / 4;
    plot.append(svg('line', { x1: L, x2: W - R, y1: y(ms), y2: y(ms), class: 'grid' }),
      svg('text', { x: L - 6, y: y(ms) + 4, 'text-anchor': 'end', class: 'axis' }, document.createTextNode(fmtLap(Math.round(ms)))));
  }
  const hline = (ms: number | null, cls: string, label: string) => {
    if (ms == null) return;
    plot.append(svg('line', { x1: L, x2: W - R, y1: y(ms), y2: y(ms), class: cls }),
      svg('text', { x: W - R - 4, y: y(ms) - 4, 'text-anchor': 'end', class: `${cls}-label` }, document.createTextNode(label)));
  };
  hline(best, 'best-line', 'best');
  hline(avg, 'avg-line', 'average');
  const validPts = pts.map((l, i) => [l, i] as const).filter(([l]) => l.valid);
  if (validPts.length > 1)
    plot.append(svg('polyline', { points: validPts.map(([l, i]) => `${x(i)},${y(l.lap_ms)}`).join(' '), class: 'trend' }));
  pts.forEach((l, i) => {
    const c = svg('circle', { cx: x(i), cy: y(l.lap_ms), r: 5, class: l.valid ? 'pt valid' : 'pt invalid' },
      svg('title', {}, document.createTextNode(`Lap ${order.get(l.id)}: ${fmtLap(l.lap_ms)}${l.valid ? '' : ` (${l.invalid_reason ?? 'invalid'})`}`)));
    plot.append(c);
    if (pts.length <= 40 || i % 2 === 0)
      plot.append(svg('text', { x: x(i), y: H - 10, 'text-anchor': 'middle', class: 'axis' }, document.createTextNode(String(order.get(l.id)))));
  });
  return plot;
}

/** Fuel left at each lap's end. */
function fuelChart(laps: SessionLap[]): SVGSVGElement | null {
  const pts = laps.map((l, i) => [l.fuel, i] as const).filter((p): p is readonly [number, number] => p[0] != null);
  if (pts.length < 2) return null;
  const W = 760, H = 140, L = 64, R = 12, T = 10, B = 22;
  const hi = Math.ceil(Math.max(...pts.map(([f]) => f)) + 1);
  const lo = Math.max(0, Math.floor(Math.min(...pts.map(([f]) => f)) - 1));
  const x = (i: number) => L + (i * (W - L - R)) / Math.max(1, laps.length - 1);
  const y = (f: number) => T + (1 - (f - lo) / (hi - lo)) * (H - T - B);
  const plot = svg('svg', { viewBox: `0 0 ${W} ${H}`, class: 'lapchart fuel' });
  for (const f of [lo, (lo + hi) / 2, hi]) {
    plot.append(svg('line', { x1: L, x2: W - R, y1: y(f), y2: y(f), class: 'grid' }),
      svg('text', { x: L - 6, y: y(f) + 4, 'text-anchor': 'end', class: 'axis' }, document.createTextNode(`${f.toFixed(0)} L`)));
  }
  plot.append(svg('polyline', { points: pts.map(([f, i]) => `${x(i)},${y(f)}`).join(' '), class: 'fuel-line' }));
  return plot;
}

/** One line per wheel across the session's laps. */
function wheelChart(c: ReturnType<typeof tyreTrends>[number], laps: SessionLap[]): HTMLElement {
  const W = 760, H = 150, L = 64, R = 12, T = 10, B = 22;
  const vals = c.series.flat().filter((v): v is number => v != null);
  let lo = Math.min(...vals), hi = Math.max(...vals);
  const pad = Math.max((hi - lo) * 0.15, c.digits ? 0.2 : 2);
  lo -= pad; hi += pad;
  const x = (i: number) => L + (i * (W - L - R)) / Math.max(1, laps.length - 1);
  const y = (v: number) => T + (1 - (v - lo) / (hi - lo)) * (H - T - B);
  const plot = svg('svg', { viewBox: `0 0 ${W} ${H}`, class: 'lapchart tyres' });
  for (const v of [lo + pad, (lo + hi) / 2, hi - pad]) {
    plot.append(svg('line', { x1: L, x2: W - R, y1: y(v), y2: y(v), class: 'grid' }),
      svg('text', { x: L - 6, y: y(v) + 4, 'text-anchor': 'end', class: 'axis' }, document.createTextNode(`${v.toFixed(c.digits)}${c.unit ? ' ' + c.unit : ''}`)));
  }
  laps.forEach((_, i) => {
    if (laps.length <= 40 || i % 2 === 0)
      plot.append(svg('text', { x: x(i), y: H - 6, 'text-anchor': 'middle', class: 'axis' }, document.createTextNode(String(i + 1))));
  });
  c.series.forEach((s, w) => {
    const pts = s.map((v, i) => [v, i] as const).filter((p): p is readonly [number, number] => p[0] != null);
    plot.append(svg('polyline', { points: pts.map(([v, i]) => `${x(i)},${y(v)}`).join(' '), class: `wheel w${w}` }));
    for (const [v, i] of pts)
      plot.append(svg('circle', { cx: x(i), cy: y(v), r: 3, class: `wheel-pt w${w}` },
        svg('title', {}, document.createTextNode(`Lap ${i + 1} ${WHEELS[w]}: ${v.toFixed(c.digits)}${c.unit ? ' ' + c.unit : ''}`))));
  });
  return el('div', { class: 'tyre-chart' }, el('div', { class: 'muted' }, c.title), plot);
}

const VERDICT: Record<CornerStat['verdict'], string> = { inconsistent: 'Inconsistent', slow: 'Slow', ok: 'OK' };

async function consistencySection(d: SessionDetail, refChoice: 'pb' | 'fastest', box: HTMLElement, onReady: (i: DebriefInput | null) => void = () => {}) {
  onReady(null);
  box.replaceChildren(el('p', { class: 'muted' }, 'Timing every corner…'));
  const counted = d.laps.filter((l) => l.valid && l.kind === 'timed');
  if (counted.length < 2 || d.best_lap_id == null || !(d.track_length_m > 0)) {
    box.replaceChildren(el('p', { class: 'muted' }, 'Corner consistency needs at least two valid laps in the session.'));
    return;
  }
  let refId: number | null = null;
  let refName = '';
  if (refChoice === 'pb' && d.personal_best_id != null && d.personal_best_id !== d.best_lap_id) {
    refId = d.personal_best_id;
    refName = `your best ever (${fmtLap(d.personal_best_ms ?? 0)})`;
  }
  if (refChoice === 'fastest') {
    const all = await listLaps(1000).catch(() => []);
    const other = all
      .filter((l) => l.source !== 'player' && !isExcluded(l) && l.valid && l.kind === 'timed' && l.game === d.game && l.track === d.track && l.layout === d.layout && l.car === d.car)
      .sort((a, b) => a.lap_ms - b.lap_ms)[0];
    if (other) { refId = other.id; refName = `${other.driver || 'fastest driver'} (${fmtLap(other.lap_ms)})`; }
  }
  const g = grid(d.track_length_m);
  let best: Resampled, laps: Resampled[], ref: Resampled | null;
  try {
    const raw = await Promise.all(counted.map((l) => lapSamples(l.id)));
    laps = raw.map((s) => resample(s, d.track_length_m, g));
    best = laps[counted.findIndex((l) => l.id === d.best_lap_id)] ?? laps[0];
    ref = refId != null ? resample(await lapSamples(refId), d.track_length_m, g) : null;
  } catch (e) {
    box.replaceChildren(el('p', { class: 'error' }, `Could not load lap samples: ${e}`));
    return;
  }
  const stats = cornerConsistency(best, laps, ref, await trackCornerList(d.game, d.track, d.layout));
  if (stats.length === 0) {
    box.replaceChildren(el('p', { class: 'muted' }, 'No corners found on the best lap.'));
    return;
  }
  onReady({ d, stats, best, laps, lapMs: counted.map((l) => l.lap_ms), ref, refName });
  const worst = [...stats].sort((a, b) => b.std - a.std);
  const inconsistent = stats.filter((s) => s.verdict === 'inconsistent');
  const slow = stats.filter((s) => s.verdict === 'slow');
  const summary = el('p', { class: 'cc-summary' });
  const totalSpread = stats.reduce((a, s) => a + s.spreadCost, 0);
  summary.append(
    `Added up over the corners, an average lap loses ${totalSpread.toFixed(2)} s to your best time through each one. `,
    inconsistent.length
      ? `Least consistent: ${inconsistent.sort((a, b) => b.std - a.std).slice(0, 3).map((s) => `T${s.n}`).join(', ')}. `
      : laps.length < 3 ? 'Needs three or more valid laps to call a corner inconsistent. ' : 'No corner stands out as inconsistent. ',
    ref
      ? slow.length
        ? `Consistent but slower than ${refName}: ${slow.map((s) => `T${s.n}`).join(', ')}.`
        : `No consistent corner is slower than ${refName}.`
      : refChoice === 'pb' ? 'This session holds your best lap, so there is nothing faster to call a corner slow against.' : 'No other driver\'s lap stored for this car and track.',
  );
  const maxStd = Math.max(...worst.map((s) => s.std), 0.001);
  const head = ['Corner', 'At', 'Your best', 'Average', 'Spread (std)', '', 'Brake point ±', 'Min speed', ref ? 'vs ref' : '', 'Verdict'];
  const table = el('table', { class: 'cc' }, el('tr', {}, ...head.map((h) => el('th', {}, h))));
  for (const s of stats) {
    const bar = el('span', { class: 'spread-bar' });
    bar.style.width = `${Math.round((s.std / maxStd) * 100)}%`;
    table.append(el('tr', { class: `v-${s.verdict}` },
      el('td', {}, `T${s.n}`),
      el('td', { class: 'num muted' }, `${Math.round(s.apexD)} m`),
      el('td', { class: 'num' }, `${s.best.toFixed(2)} s`),
      el('td', { class: 'num' }, `${s.avg.toFixed(2)} s`, el('span', { class: 'muted' }, ` (+${s.spreadCost.toFixed(2)})`)),
      el('td', { class: 'num' }, `±${s.std.toFixed(2)} s`),
      el('td', { class: 'bar-cell' }, bar),
      el('td', { class: 'num' }, s.brakeSpreadM != null ? `±${Math.round(s.brakeSpreadM)} m` : 'lift'),
      el('td', { class: 'num' }, `${Math.round(s.minSpeedAvg)} ±${s.minSpeedSpread.toFixed(1)} km/h`),
      el('td', { class: 'num' }, s.slowBy != null ? fmtDelta(Math.round(s.slowBy * 1000)) : ''),
      el('td', {}, el('span', { class: `verdict ${s.verdict}` }, VERDICT[s.verdict])),
    ));
  }
  box.replaceChildren(
    summary,
    table,
    el('p', { class: 'muted hint' },
      `Each of the ${laps.length} valid laps timed from the speed peak before a corner to the one before the next. `,
      `Inconsistent = spread at least ${INCONSISTENT_STD_S.toFixed(2)} s and ${INCONSISTENT_VS_MEDIAN}× your typical corner's, or braking point moving ±${INCONSISTENT_BRAKE_M} m or more (3+ laps). `,
      `Slow = consistent, but your best through it is ${SLOW_S.toFixed(2)} s or more behind the reference.`),
  );
}

export async function showSession(app: HTMLElement, key: number) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading session…'));
  let d: SessionDetail;
  try {
    d = await getSession(key);
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load session: ${e}`), el('a', { href: '#/sessions' }, '← Sessions'));
    return;
  }
  const stat = (label: string, value: string, sub = '') =>
    el('div', { class: 'stat' }, el('div', { class: 'muted' }, label), el('div', { class: 'big' }, value), sub ? el('div', { class: 'muted hint' }, sub) : '');
  const pbNote = d.personal_best_ms != null && d.best_ms != null
    ? d.personal_best_id === d.best_lap_id ? '🏁 your best ever' : `best ever ${fmtLap(d.personal_best_ms)} (${fmtDelta(d.best_ms - d.personal_best_ms)})`
    : '';
  const fromRaces = previousHash().startsWith('#/races');
  const top = pageHead({
    crumbs: [fromRaces ? { label: 'Races', href: '#/races' } : { label: 'Sessions', href: '#/sessions' }, { label: day(d.start_ms) }],
    title: where(d),
    sub: `${day(d.start_ms)}, ${clock(d.start_ms)}–${clock(d.end_ms)} · ${d.game.toUpperCase()}`,
    actions: [trackLink(d, 'Track'), progressLink(d, 'Progress'), motecSessionLinks(d.key), clipsLink(d.key)],
  });
  const head = el('section', { class: 'combo' },
    isExcluded(d) ? excludedBanner() : '',
    sessionActions(d, () => void showSession(app, key)),
    el('div', { class: 'stats' },
      stat('Laps', `${d.valid_laps} / ${d.lap_count}`, 'valid / all'),
      stat('Best', d.best_ms != null ? fmtLap(d.best_ms) : '—', pbNote),
      simStat(d.best_lap_id, d.best_ms),
      stat('Average', d.avg_ms != null ? fmtLap(Math.round(d.avg_ms)) : '—', d.avg_ms != null && d.best_ms != null ? `${fmtDelta(Math.round(d.avg_ms - d.best_ms))} vs best` : ''),
      stat('Std dev', d.std_ms != null ? secs(d.std_ms) : '—', 'valid laps'),
      stat('Setups', String(d.setups || '—'), d.setups > 1 ? 'changed during the session' : d.setups ? '' : 'none recorded'),
    ),
  );
  const chart = el('section', { class: 'combo' },
    el('div', { class: 'chart-title' }, 'Lap times'),
    el('div', { class: 'legend' }, el('span', { class: 'dot valid' }), 'valid', el('span', { class: 'dot invalid' }), 'invalid', el('span', { class: 'muted hint' }, 'out laps and partial laps left out')),
    lapChart(d.laps, d.best_ms, d.avg_ms));

  const used = fuelUsed(d.laps);
  const fuel = fuelChart(d.laps);
  const usedVals = used.filter((u): u is number => u != null);
  const trends = el('section', { class: 'combo' }, el('div', { class: 'chart-title' }, 'Fuel and tyres'));
  if (fuel) trends.append(fuel, el('p', { class: 'muted hint' }, usedVals.length ? `About ${mean(usedVals).toFixed(2)} L per lap.` : ''));
  else trends.append(el('p', { class: 'muted' }, 'No fuel readings stored with these laps (they come from the laptrace CSP app).'));
  const tyres = tyreTrends(d.laps);
  if (tyres.length) {
    trends.append(el('div', { class: 'legend wheels' }, ...WHEELS.flatMap((w, i) => [el('span', { class: `swatch w${i}` }), w])));
    for (const c of tyres) trends.append(wheelChart(c, d.laps));
    if (d.laps.some((l) => !l.tyres)) trends.append(el('p', { class: 'muted hint' }, 'Laps recorded before tyre data was stored have no points.'));
  } else {
    trends.append(el('p', { class: 'muted' }, 'No tyre data stored with these laps (laps recorded before this version have none) — the dashboard shows tyres live.'));
  }

  const refPick = el('select', {}, el('option', { value: 'pb' }, 'your best ever'), el('option', { value: 'fastest' }, 'fastest other driver')) as HTMLSelectElement;
  const ccBox = el('div', {});
  const db = debriefSection(d.key);
  refPick.onchange = () => void consistencySection(d, refPick.value as 'pb' | 'fastest', ccBox, db.update);
  const cc = el('section', { class: 'combo' },
    el('div', { class: 'cc-head' }, el('h2', {}, 'Corner by corner'),
      el('label', { class: 'filter' }, el('span', { class: 'muted' }, 'slow vs '), refPick)),
    ccBox);

  const lapTable = el('table', {}, el('tr', {}, ...['Lap', 'Time', 'vs best', 'Sectors', 'Status', 'Fuel left', 'Used', 'Setup', ''].map((h) => el('th', {}, h))));
  d.laps.forEach((l, i) => {
    const links = el('span', { class: 'links' });
    if (d.best_lap_id != null && d.best_lap_id !== l.id) links.append(el('a', { href: `#/compare/${d.best_lap_id}/${l.id}` }, 'vs best'));
    if (l.id === d.best_lap_id) links.append(el('a', { href: `#/compare/ideal/${l.id}`, title: 'Against your theoretical best: the best mini-sectors of all your laps here, stitched together' }, 'vs ideal'), el('a', { href: `#/compare/sim/${l.id}`, title: 'Against a lap simulated from this car\'s limits' }, 'vs sim'));
    const prevSetup = i > 0 ? d.laps[i - 1].setup_no : null;
    lapTable.append(el('tr', { class: l.valid && l.kind === 'timed' ? '' : 'invalid' },
      el('td', { title: `Game lap ${l.lap_number}` }, String(i + 1)),
      el('td', { class: 'num' }, fmtLap(l.lap_ms), l.id === d.best_lap_id ? el('span', { class: 'pb' }, ' best') : ''),
      el('td', { class: 'num muted' }, d.best_ms != null && l.valid && l.kind === 'timed' ? fmtDelta(l.lap_ms - d.best_ms) : ''),
      el('td', { class: 'num muted' }, l.sector_ms.length > 1 ? l.sector_ms.map(fmtLap).join(' · ') : ''),
      el('td', {}, l.kind === 'outlap' ? 'out lap' : l.kind === 'partial' ? 'partial (recording started mid-lap)' : l.valid ? 'valid' : (l.invalid_reason ?? 'invalid')),
      el('td', { class: 'num' }, l.fuel != null ? `${l.fuel.toFixed(1)} L` : ''),
      el('td', { class: 'num muted' }, used[i] != null ? `${used[i]!.toFixed(2)} L` : ''),
      el('td', {}, l.setup_no != null ? `#${l.setup_no}${prevSetup != null && prevSetup !== l.setup_no ? ' (changed)' : ''}` : ''),
      el('td', {}, links),
    ));
  });
  // An excluded session's laps are out of the goal, consistency, track-limit and pressure stats, so those cards are left out.
  const counted = !isExcluded(d);
  app.replaceChildren(top, head, sessionSpokenDebrief(d.key), counted ? sessionGoals(d.key) : '', counted ? sessionPlan(d.key) : '', chart, counted ? consistencyCard(key) : '', cc, counted ? sessionFundamentals(d) : '', balanceSection(d.laps), db.section, counted ? limitsCard(key, (id) => { const i = d.laps.findIndex((l) => l.id === id); return i < 0 ? undefined : i + 1; }) : '', trends, counted ? pressureCard(d) : '', el('section', { class: 'combo' }, el('div', { class: 'chart-title' }, 'Laps'), tableChips(d.laps, lapTable), lapTable));
  void consistencySection(d, 'pb', ccBox, db.update);
}
