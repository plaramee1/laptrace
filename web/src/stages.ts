// AC Rally stages (#76): every stage driven, its runs with split times, and two
// runs compared on the route map with the time delta by distance.
//
// A stage run is stored as one lap with game "rally" (server rally.rs); splits
// come from /api/stages/runs (server rallystage.rs). The compare is worked out
// here from the two runs' samples: distance along the stage = pos × length.

import './stages.css';
import { fmtDelta, fmtLap, lapSamples, pretty, type Lap, type LapSamples } from './api';
import { pageHead } from './pagehead';
import { mountPaceNotes } from './pacenotes';
import { surfaceTag, type Surface } from './rallysurface'; // gravel / tarmac / snow (#76)
import { mountRallyCoach } from './rallycoach'; // time lost per pace-note corner (#76)

export interface StageSummary {
  track: string;
  layout: string;
  length_m: number;
  surface?: Surface | null;
  runs: number;
  cars: number;
  best: { id: number; ms: number; car: string; driver: string } | null;
  last_driven: number;
}

export interface StageRun {
  id: number;
  car: string;
  driver: string;
  source: string;
  ms: number;
  valid: boolean;
  recorded_at: number;
  /** Stage clock at each split point (cumulative ms); the last is the finish. */
  splits: Array<number | null>;
  best: boolean;
}

export interface StageRuns {
  track: string;
  layout: string;
  length_m: number;
  /** Where the clock starts and stops along the stage (m). */
  start_m?: number;
  finish_m?: number;
  surface?: Surface | null;
  split_m: number[];
  runs: StageRun[];
  best_segments: Array<number | null>;
}

// ------------------------------------------------------------------ helpers used by other pages

/** An AC Rally lap is a stage run: no lap number, no loop-only tools. */
export const isRally = (l: Pick<Lap, 'game'>) => l.game === 'rally';

/** The Stages page of a run's stage. */
export const stageHref = (l: Pick<Lap, 'track' | 'layout'>) => stagesHash({ track: l.track, layout: l.layout });

// ------------------------------------------------------------------ maths (tested)

export interface StagesRoute {
  track?: string;
  layout: string;
  /** Split every this many metres; undefined = every 10%. */
  every?: number;
  a?: number;
  b?: number;
}

export function parseStagesHash(hash: string): StagesRoute | null {
  const m = hash.match(/^#\/stages(?:\/([^?]*))?(?:\?(.*))?$/);
  if (!m) return null;
  const q = new URLSearchParams(m[2] ?? '');
  const num = (k: string) => { const v = Number(q.get(k)); return q.has(k) && Number.isFinite(v) && v > 0 ? v : undefined; };
  return { track: m[1] ? decodeURIComponent(m[1]) : undefined, layout: q.get('layout') ?? '', every: num('every'), a: num('a'), b: num('b') };
}

export function stagesHash(r: StagesRoute): string {
  if (!r.track) return '#/stages';
  const q = new URLSearchParams();
  if (r.layout) q.set('layout', r.layout);
  if (r.every) q.set('every', String(r.every));
  if (r.a) q.set('a', String(r.a));
  if (r.b) q.set('b', String(r.b));
  const qs = q.toString();
  return `#/stages/${encodeURIComponent(r.track)}${qs ? '?' + qs : ''}`;
}

export const fmtKm = (m: number) => `${(m / 1000).toFixed(m < 10_000 ? 2 : 1)} km`;

/** Column labels: "1.0 km" for km splits, "10%" otherwise; the last is "Finish". Distances count from `start_m` (the start line), over a timed stage of `length_m`. */
export function splitLabels(split_m: number[], length_m: number, every?: number, start_m = 0): string[] {
  return split_m.map((d, i) => (i === split_m.length - 1 ? 'Finish' : every ? `${((d - start_m) / 1000).toFixed(1)} km` : `${Math.round(((d - start_m) / length_m) * 100)}%`));
}

/** Start line and timed length of a stage (the spline's ends for old servers). */
export const timedSpan = (st: StageRuns): [number, number] => [st.start_m ?? 0, (st.finish_m ?? st.length_m) - (st.start_m ?? 0)];

/** Segment times from cumulative splits. */
export function segments(splits: Array<number | null>): Array<number | null> {
  return splits.map((s, i) => {
    const prev = i === 0 ? 0 : splits[i - 1];
    return s == null || prev == null ? null : s - prev;
  });
}

/**
 * Stage clock (ms) at every `step` metres from 0 to `length`, where the run
 * first reaches that distance: interpolated between samples, null past the
 * run's last sample.
 */
export function timeAtDistance(s: Pick<LapSamples, 't_ms' | 'pos'>, length: number, step: number): Array<number | null> {
  const out: Array<number | null> = [];
  let i = 0;
  const n = Math.min(s.t_ms.length, s.pos.length);
  for (let d = 0; d <= length + 1e-6; d += step) {
    while (i < n && s.pos[i] * length < d) i++;
    if (i >= n) { out.push(null); continue; }
    if (i === 0) { out.push(s.t_ms[0]); continue; }
    const d0 = s.pos[i - 1] * length, d1 = s.pos[i] * length;
    const f = d1 > d0 ? (d - d0) / (d1 - d0) : 1;
    out.push(s.t_ms[i - 1] + f * (s.t_ms[i] - s.t_ms[i - 1]));
  }
  return out;
}

/** B's time minus A's at each grid distance (positive = B behind). */
export function deltaByDistance(a: Array<number | null>, b: Array<number | null>): Array<number | null> {
  return a.map((ta, i) => (ta == null || b[i] == null ? null : (b[i] as number) - ta));
}

/** Position of a run at each grid distance (nearest sample at or past it). */
export function pointsAtDistance(s: Pick<LapSamples, 'pos' | 'x' | 'z'>, length: number, step: number): Array<[number, number] | null> {
  const out: Array<[number, number] | null> = [];
  let i = 0;
  for (let d = 0; d <= length + 1e-6; d += step) {
    while (i < s.pos.length && s.pos[i] * length < d) i++;
    out.push(i < s.pos.length ? [s.x[i], s.z[i]] : null);
  }
  return out;
}

/** Fit points into a w×h box with a margin, keeping the aspect (AC: x right, z down). */
export function fitter(pts: Array<[number, number] | null>, w: number, h: number, pad = 16): (p: [number, number]) => [number, number] {
  const ok = pts.filter((p): p is [number, number] => !!p);
  if (!ok.length) return () => [w / 2, h / 2];
  const xs = ok.map((p) => p[0]), zs = ok.map((p) => p[1]);
  const [x0, x1, z0, z1] = [Math.min(...xs), Math.max(...xs), Math.min(...zs), Math.max(...zs)];
  const k = Math.min((w - 2 * pad) / Math.max(x1 - x0, 1), (h - 2 * pad) / Math.max(z1 - z0, 1));
  const ox = (w - (x1 - x0) * k) / 2, oz = (h - (z1 - z0) * k) / 2;
  return ([x, z]) => [ox + (x - x0) * k, oz + (z - z0) * k];
}

/** Where B gains or loses between two points: the delta's change, as a class. */
export function trendClass(d0: number | null | undefined, d1: number | null | undefined, deadband = 30): 'gain' | 'loss' | 'even' {
  if (d0 == null || d1 == null) return 'even';
  return d1 - d0 < -deadband ? 'gain' : d1 - d0 > deadband ? 'loss' : 'even';
}

/** The default pair: A = the best run, B = the latest other run. */
export function defaultPair(runs: StageRun[]): { a?: number; b?: number } {
  const best = runs.find((r) => r.best) ?? runs[0];
  const latest = [...runs].sort((x, y) => y.recorded_at - x.recorded_at).find((r) => r.id !== best?.id);
  return { a: best?.id, b: latest?.id };
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const SVG = 'http://www.w3.org/2000/svg';
function svg<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string | number> = {}, ...kids: (Node | string)[]): SVGElementTagNameMap[K] {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  e.append(...kids);
  return e;
}

async function json<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return r.json() as Promise<T>;
}

const stageName = (s: { track: string; layout: string }) => `${pretty(s.track)}${s.layout ? ' · ' + pretty(s.layout) : ''}`;

export function showStages(app: HTMLElement): void {
  const r = parseStagesHash(location.hash) ?? { layout: '' };
  if (r.track) void showStage(app, r as StagesRoute & { track: string });
  else void showList(app);
}

async function showList(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading stages…'));
  let list: StageSummary[];
  try {
    list = await json<StageSummary[]>('/api/stages');
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load stages: ${e}`));
    return;
  }
  const head = pageHead({ title: 'Stages', sub: 'AC Rally: every stage you have finished, with your best run.' });
  if (!list.length) {
    app.replaceChildren(head, el('p', { class: 'muted empty' }, 'No stage runs yet. Finish a stage in AC Rally and it appears here.'));
    return;
  }
  const table = el('table', { class: 'stg-list' },
    el('tr', {}, ...['Stage', 'Surface', 'Length', 'Runs', 'Best', 'Car', 'Last driven'].map((h) => el('th', {}, h))));
  for (const s of list) {
    const href = stagesHash({ track: s.track, layout: s.layout });
    const tr = el('tr', { class: 'link' },
      el('td', {}, el('a', { href }, stageName(s))),
      el('td', {}, s.surface ? surfaceTag(s.surface) : ''),
      el('td', { class: 'num' }, fmtKm(s.length_m)),
      el('td', { class: 'num' }, String(s.runs)),
      el('td', { class: 'num' }, s.best ? fmtLap(s.best.ms) : '–'),
      el('td', { class: 'muted' }, s.best ? pretty(s.best.car) : ''),
      el('td', { class: 'muted' }, new Date(s.last_driven).toLocaleString()));
    tr.onclick = (e) => { if (!(e.target as HTMLElement).closest('a')) location.hash = href; };
    table.append(tr);
  }
  app.replaceChildren(head, el('section', { class: 'panel' }, table));
}

async function showStage(app: HTMLElement, r: StagesRoute & { track: string }) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading runs…'));
  const q = new URLSearchParams({ track: r.track, layout: r.layout });
  if (r.every) q.set('every', String(r.every));
  let st: StageRuns;
  try {
    st = await json<StageRuns>(`/api/stages/runs?${q}`);
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load the stage: ${e}`));
    return;
  }
  const pair = { ...defaultPair(st.runs), ...(r.a ? { a: r.a } : {}), ...(r.b ? { b: r.b } : {}) };
  const go = (patch: Partial<StagesRoute>) => { location.hash = stagesHash({ ...r, ...pair, ...patch }); };

  const every = el('div', { class: 'stg-every' }, el('span', { class: 'muted' }, 'Splits'));
  for (const [label, v] of [['Every 10%', undefined], ['Every 1 km', 1000]] as const) {
    const b = el('button', { class: `btn sm ${r.every === v ? '' : 'ghost'}`, type: 'button' }, label);
    b.onclick = () => go({ every: v });
    every.append(b);
  }
  const best = st.runs.find((x) => x.best);
  const head = pageHead({
    crumbs: [{ label: 'Stages', href: '#/stages' }, { label: stageName(st) }],
    title: stageName(st),
    sub: [`${fmtKm(st.length_m)} · ${st.runs.length} run${st.runs.length === 1 ? '' : 's'}`, best ? ` · best ${fmtLap(best.ms)} (${pretty(best.car)})` : ''],
    actions: [...(st.surface ? [surfaceTag(st.surface)] : []), every],
  });

  // Runs table: cumulative time at every split, segment best in purple, gap to the best run.
  const [start0, timed0] = timedSpan(st);
  const labels = splitLabels(st.split_m, timed0, r.every, start0);
  const table = el('table', { class: 'stg-runs' },
    el('tr', {}, el('th', {}, ''), el('th', {}, '#'), el('th', {}, 'Car'), el('th', {}, 'Time'), el('th', {}, 'Gap'),
      ...labels.map((l) => el('th', { class: 'num' }, l)), el('th', {}, 'When')));
  st.runs.forEach((run, k) => {
    const pickA = el('button', { class: `mini a${pair.a === run.id ? ' on' : ''}`, title: 'Compare as A', type: 'button' }, 'A');
    const pickB = el('button', { class: `mini b${pair.b === run.id ? ' on' : ''}`, title: 'Compare as B', type: 'button' }, 'B');
    pickA.onclick = () => go({ a: run.id });
    pickB.onclick = () => go({ b: run.id });
    const segs = segments(run.splits);
    const cells = run.splits.map((s, i) => {
      const seg = segs[i];
      const purple = run.valid && seg != null && seg === st.best_segments[i];
      return el('td', { class: `num${purple ? ' stg-seg-best' : ''}`, title: seg != null ? `This part: ${fmtLap(seg)}` : '' }, s != null ? fmtLap(s) : '–');
    });
    table.append(el('tr', { class: run.valid ? '' : 'invalid' },
      el('td', { class: 'stg-pick' }, pickA, pickB),
      el('td', { class: 'num muted' }, String(k + 1)),
      el('td', {}, pretty(run.car), run.source !== 'player' ? el('span', { class: 'muted' }, ` · ${run.driver}`) : ''),
      el('td', { class: 'num' }, fmtLap(run.ms), run.best ? el('span', { class: 'pb' }, ' best') : ''),
      el('td', { class: 'num muted' }, best && run.id !== best.id ? fmtDelta(run.ms - best.ms) : ''),
      ...cells,
      el('td', { class: 'muted' }, new Date(run.recorded_at).toLocaleString())));
  });
  const sumBest = st.best_segments.every((s) => s != null) ? st.best_segments.reduce((a, b) => (a as number) + (b as number), 0) as number : null;
  const runsBox = el('section', { class: 'panel stg-runs-box' },
    el('div', { class: 'label' }, 'Runs'), el('div', { class: 'stg-scroll' }, table),
    el('p', { class: 'muted hint' }, 'Times are the stage clock at each split. Purple: the fastest time between two splits. ',
      sumBest != null && best ? `Best splits together: ${fmtLap(sumBest)} (${fmtDelta(sumBest - best.ms)} on the best run).` : ''));

  const cmp = el('section', { class: 'panel stg-cmp' });
  const notesBox = el('section', { class: 'panel' }); // pace notes and the co-driver (#76)
  mountPaceNotes(notesBox, st.track, st.layout);
  const coachBox = el('section', { class: 'panel' });
  mountRallyCoach(coachBox, st.track, st.layout, pair);
  app.replaceChildren(head, runsBox, coachBox, notesBox, cmp);
  const ra = st.runs.find((x) => x.id === pair.a), rb = st.runs.find((x) => x.id === pair.b);
  if (!ra || !rb || ra.id === rb.id) {
    cmp.append(el('p', { class: 'muted' }, st.runs.length < 2 ? 'Drive the stage again to compare two runs.' : 'Pick a run A and a run B to compare them.'));
    return;
  }
  cmp.append(el('p', { class: 'muted' }, 'Loading the two runs…'));
  try {
    const [sa, sb] = await Promise.all([lapSamples(ra.id), lapSamples(rb.id)]);
    cmp.replaceChildren(...compareView(st, r.every, ra, rb, sa, sb));
  } catch (e) {
    cmp.replaceChildren(el('p', { class: 'error' }, `Could not load the runs: ${e}`));
  }
}

const STEP_M = 10;

function compareView(st: StageRuns, every: number | undefined, ra: StageRun, rb: StageRun, sa: LapSamples, sb: LapSamples): Node[] {
  const L = st.length_m;
  const ta = timeAtDistance(sa, L, STEP_M), tb = timeAtDistance(sb, L, STEP_M);
  const delta = deltaByDistance(ta, tb);
  // Finish: the recorded times, not the last sample.
  delta[delta.length - 1] = rb.ms - ra.ms;
  const route = pointsAtDistance(sa, L, STEP_M);
  const total = rb.ms - ra.ms;

  const title = el('div', { class: 'stg-cmp-title' },
    el('span', { class: 'chip a' }, `A ${fmtLap(ra.ms)} · ${pretty(ra.car)}`),
    el('span', { class: 'chip b' }, `B ${fmtLap(rb.ms)} · ${pretty(rb.car)}`),
    el('span', { class: `chip ${total < 0 ? 'gain' : total > 0 ? 'loss' : ''}` }, `B ${fmtDelta(total)}`),
    el('span', { class: 'muted stg-readout' }, ''));
  const readout = title.querySelector('.stg-readout') as HTMLElement;

  // Route map, coloured where B gains (green) or loses (red) on A.
  const W = 560, H = 420;
  const fit = fitter(route, W, H);
  const map = svg('svg', { class: 'stg-map', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': 'Route map' });
  const SEG = 5; // grid steps per coloured piece (50 m)
  for (let i = 0; i + 1 < route.length; i += SEG) {
    const pts: string[] = [];
    for (let k = i; k <= Math.min(i + SEG, route.length - 1); k++) { const p = route[k]; if (p) pts.push(fit(p).map((v) => v.toFixed(1)).join(',')); }
    const cls = trendClass(delta[i], delta[Math.min(i + SEG, delta.length - 1)]);
    if (pts.length > 1) map.append(svg('polyline', { class: `stg-route ${cls}`, points: pts.join(' ') }));
  }
  const at = (d: number) => route[Math.min(route.length - 1, Math.round(d / STEP_M))];
  st.split_m.slice(0, -1).forEach((d, i) => {
    const p = at(d);
    if (!p) return;
    const [x, y] = fit(p);
    map.append(svg('circle', { class: 'stg-split', cx: x, cy: y, r: 3.5 }), svg('text', { class: 'stg-split-lbl', x: x + 6, y: y - 6 }, String(i + 1)));
  });
  const flag = (p: [number, number] | null, label: string, cls: string) => {
    if (!p) return;
    const [x, y] = fit(p);
    map.append(svg('circle', { class: `stg-flag ${cls}`, cx: x, cy: y, r: 6 }), svg('text', { class: 'stg-flag-lbl', x: x + 9, y: y + 4 }, label));
  };
  flag(route[0], 'Start', 'start');
  flag([...route].reverse().find((p) => p) ?? null, 'Finish', 'finish');
  const dot = svg('circle', { class: 'stg-dot', r: 6, cx: -20, cy: -20 });
  map.append(dot);

  // Delta by distance.
  const CW = 760, CH = 260, padL = 52, padR = 12, padT = 12, padB = 28;
  const vals = delta.filter((d): d is number => d != null);
  const lim = Math.max(500, ...vals.map(Math.abs)) * 1.1;
  const X = (d: number) => padL + (d / L) * (CW - padL - padR);
  const Y = (ms: number) => padT + (1 - (ms + lim) / (2 * lim)) * (CH - padT - padB);
  const chart = svg('svg', { class: 'stg-delta', viewBox: `0 0 ${CW} ${CH}`, role: 'img', 'aria-label': 'Time delta by distance' });
  const stepS = lim > 8000 ? 5000 : lim > 4000 ? 2000 : lim > 2000 ? 1000 : 500;
  for (let v = -Math.floor(lim / stepS) * stepS; v <= lim; v += stepS) {
    chart.append(svg('line', { class: v === 0 ? 'stg-zero' : 'stg-grid', x1: padL, x2: CW - padR, y1: Y(v), y2: Y(v) }),
      svg('text', { class: 'stg-axis', x: padL - 6, y: Y(v) + 4, 'text-anchor': 'end' }, v === 0 ? '0' : fmtDelta(v).replace(/0+$/, '').replace(/\.$/, '')));
  }
  const kmStep = L > 12_000 ? 2000 : 1000;
  for (let d = 0; d <= L; d += kmStep) chart.append(svg('text', { class: 'stg-axis', x: X(d), y: CH - 8, 'text-anchor': 'middle' }, `${d / 1000} km`));
  st.split_m.slice(0, -1).forEach((d) => chart.append(svg('line', { class: 'stg-splitline', x1: X(d), x2: X(d), y1: padT, y2: CH - padB })));
  chart.append(svg('text', { class: 'stg-axis stg-ahead', x: CW - padR, y: padT + 10, 'text-anchor': 'end' }, 'B behind ↑'),
    svg('text', { class: 'stg-axis stg-ahead', x: CW - padR, y: CH - padB - 4, 'text-anchor': 'end' }, 'B ahead ↓'));
  let path = '';
  delta.forEach((v, i) => { if (v != null) path += `${path && delta[i - 1] != null ? 'L' : 'M'}${X(i * STEP_M).toFixed(1)},${Y(v).toFixed(1)}`; });
  chart.append(svg('path', { class: 'stg-line', d: path }));
  const cursor = svg('line', { class: 'stg-cursor', x1: -10, x2: -10, y1: padT, y2: CH - padB });
  chart.append(cursor);
  chart.addEventListener('mousemove', (e) => {
    const box = chart.getBoundingClientRect();
    const sx = ((e.clientX - box.left) / box.width) * CW;
    const d = Math.max(0, Math.min(L, ((sx - padL) / (CW - padL - padR)) * L));
    const i = Math.round(d / STEP_M);
    cursor.setAttribute('x1', String(X(d)));
    cursor.setAttribute('x2', String(X(d)));
    const p = route[i];
    if (p) { const [x, y] = fit(p); dot.setAttribute('cx', String(x)); dot.setAttribute('cy', String(y)); }
    const dv = delta[i];
    readout.textContent = `${fmtKm(d)}: B ${dv != null ? fmtDelta(dv) : '–'}`;
  });
  chart.addEventListener('mouseleave', () => { cursor.setAttribute('x1', '-10'); cursor.setAttribute('x2', '-10'); dot.setAttribute('cx', '-20'); readout.textContent = ''; });

  // Per split: what B gained or lost on A in that part.
  const sa_ = segments(ra.splits), sb_ = segments(rb.splits);
  const [start1, timed1] = timedSpan(st);
  const labels = splitLabels(st.split_m, timed1, every, start1);
  const parts = el('table', { class: 'stg-parts' },
    el('tr', {}, el('th', {}, 'To'), el('th', { class: 'num' }, 'A'), el('th', { class: 'num' }, 'B'), el('th', { class: 'num' }, 'B vs A')));
  labels.forEach((l, i) => {
    const a = sa_[i], b = sb_[i];
    const d = a != null && b != null ? b - a : null;
    parts.append(el('tr', {}, el('td', {}, l), el('td', { class: 'num' }, a != null ? fmtLap(a) : '–'), el('td', { class: 'num' }, b != null ? fmtLap(b) : '–'),
      el('td', { class: `num ${d == null ? '' : d < 0 ? 'faster' : d > 0 ? 'slower' : ''}` }, d != null ? fmtDelta(d) : '–')));
  });

  return [
    el('div', { class: 'label' }, 'Compare'),
    title,
    el('div', { class: 'stg-cmp-grid' },
      el('div', {}, map, el('p', { class: 'muted hint' }, 'Run A\'s line. Green: B gains, red: B loses. Numbers are the splits.')),
      el('div', {}, parts)),
    el('div', { class: 'label' }, 'B vs A by distance'),
    chart,
  ];
}
