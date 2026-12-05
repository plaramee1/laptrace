// AC Rally coaching (#76): where a stage's time goes, pace-note corner by corner.
//
// The server (rallycoach.rs, /api/stages/coach) cuts the stage into one segment
// per pace-note corner and times every run over each. Here: a table of the
// corners for run B (sortable by time lost), the route map with a marker per
// corner coloured by B's loss, and a zoom of A's and B's speed and brake over the
// corner clicked. Losses are vs the stage's best run and vs the best time anyone
// did that corner in (their sum is the theoretical best).

import './rallycoach.css';
import { fmtDelta, fmtLap, lapSamples, type LapSamples } from './api';

export interface CoachCorner {
  n: number;
  text: string;
  dir?: string | null;
  severity?: number | null;
  at_m: number;
  end_m: number;
  from_m: number;
  to_m: number;
  best_ms: number | null;
  best_run: number | null;
}

export interface RunCorner { ms: number | null; brake_m: number | null; min_kmh: number | null; exit_kmh: number | null }

export interface CoachRun { id: number; ms: number; valid: boolean; car: string; recorded_at: number; corners: RunCorner[] }

export interface Tip { corner: number; mean_loss_ms: number; loss_ms: number; text: string; speech: string }

export interface StageCoach {
  track: string;
  layout: string;
  length_m: number;
  start_m: number;
  finish_m: number;
  best_id: number | null;
  theoretical_ms: number | null;
  corners: CoachCorner[];
  runs: CoachRun[];
  tips: Tip[];
  route: Array<[number, number]>;
}

// ------------------------------------------------------------------ maths (tested)

export interface CornerRow {
  i: number;
  n: number;
  text: string;
  /** From the start line, metres. */
  at: number;
  ms: number | null;
  /** vs the best run's segment and vs the best segment (positive = slower). */
  vsBest: number | null;
  vsEver: number | null;
  /** Metres before the corner the brake went on (negative = in it); null = not braked. */
  brakeBefore: number | null;
  min: number | null;
  exit: number | null;
}

export type SortKey = 'n' | 'vsBest' | 'vsEver';

/** The run the table shows: B if given, else the latest run. */
export function pickRuns(sc: StageCoach, a?: number, b?: number): { ra?: CoachRun; rb?: CoachRun } {
  const latest = [...sc.runs].sort((x, y) => y.recorded_at - x.recorded_at || y.id - x.id)[0];
  const rb = sc.runs.find((r) => r.id === b) ?? latest;
  const ra = sc.runs.find((r) => r.id === a) ?? sc.runs.find((r) => r.id === sc.best_id);
  return { ra, rb };
}

export function cornerRows(sc: StageCoach, run: CoachRun): CornerRow[] {
  const best = sc.runs.find((r) => r.id === sc.best_id);
  return sc.corners.map((c, i) => {
    const m = run.corners[i] ?? { ms: null, brake_m: null, min_kmh: null, exit_kmh: null };
    const bm = best?.corners[i]?.ms ?? null;
    return {
      i,
      n: c.n,
      text: c.text,
      at: c.at_m - sc.start_m,
      ms: m.ms,
      vsBest: m.ms != null && bm != null && best && best.id !== run.id ? m.ms - bm : null,
      vsEver: m.ms != null && c.best_ms != null ? m.ms - c.best_ms : null,
      brakeBefore: m.brake_m != null ? Math.round(c.at_m - m.brake_m) : null,
      min: m.min_kmh,
      exit: m.exit_kmh,
    };
  });
}

/** Stage order, or biggest loss first (nulls last). */
export function sortRows(rows: CornerRow[], key: SortKey): CornerRow[] {
  if (key === 'n') return [...rows].sort((a, b) => a.n - b.n);
  return [...rows].sort((a, b) => (b[key] ?? -Infinity) - (a[key] ?? -Infinity) || a.n - b.n);
}

/** Colour of a loss: gain (faster), even (within a tenth), small, big (from 0.3 s). */
export function lossClass(ms: number | null | undefined): 'gain' | 'even' | 'small' | 'big' | 'none' {
  if (ms == null) return 'none';
  if (ms <= -100) return 'gain';
  if (ms < 100) return 'even';
  return ms < 300 ? 'small' : 'big';
}

/** A run's speed and brake between two distances along the stage. */
export function trace(s: Pick<LapSamples, 'pos' | 'speed_kmh' | 'brake'>, length: number, from: number, to: number): Array<{ d: number; v: number; brake: number }> {
  const out: Array<{ d: number; v: number; brake: number }> = [];
  let last = -Infinity;
  for (let i = 0; i < s.pos.length; i++) {
    const d = s.pos[i] * length;
    if (d < from || d > to || d <= last) continue; // forward only: a reverse or a reset is not drawn back over
    last = d;
    out.push({ d, v: s.speed_kmh[i], brake: s.brake[i] });
  }
  return out;
}

/** Where the brake went on: "30 m" before the corner, "20 m in", or "lift" (not braked). */
export const fmtBrake = (before: number | null) => (before == null ? 'lift' : before >= 0 ? `${before} m` : `${-before} m in`);

export const fmtLoss = (ms: number | null) => (ms == null ? '–' : fmtDelta(ms));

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

function fit(pts: Array<[number, number]>, w: number, h: number, pad = 18): (p: [number, number]) => [number, number] {
  if (!pts.length) return () => [w / 2, h / 2];
  const xs = pts.map((p) => p[0]), zs = pts.map((p) => p[1]);
  const [x0, x1, z0, z1] = [Math.min(...xs), Math.max(...xs), Math.min(...zs), Math.max(...zs)];
  const k = Math.min((w - 2 * pad) / Math.max(x1 - x0, 1), (h - 2 * pad) / Math.max(z1 - z0, 1));
  const ox = (w - (x1 - x0) * k) / 2, oz = (h - (z1 - z0) * k) / 2;
  return ([x, z]) => [ox + (x - x0) * k, oz + (z - z0) * k]; // AC: x right, +z down the screen
}

const ROUTE_STEP_M = 10;

/** The coach panel of a stage page. `a` / `b`: the runs picked for the compare. */
export function mountRallyCoach(host: HTMLElement, track: string, layout: string, pair: { a?: number; b?: number }): void {
  host.classList.add('rc');
  host.replaceChildren(el('div', { class: 'label' }, 'Corners'), el('p', { class: 'muted' }, 'Loading corners…'));
  const q = new URLSearchParams({ track, layout });
  fetch(`/api/stages/coach?${q}`)
    .then((r) => { if (!r.ok) throw new Error(`HTTP ${r.status}`); return r.json() as Promise<StageCoach>; })
    .then((sc) => render(host, sc, pair))
    .catch((e) => host.replaceChildren(el('div', { class: 'label' }, 'Corners'), el('p', { class: 'error' }, `Could not load the corners: ${e}`)));
}

function render(host: HTMLElement, sc: StageCoach, pair: { a?: number; b?: number }) {
  const { ra, rb } = pickRuns(sc, pair.a, pair.b);
  if (!rb || !sc.corners.length) {
    host.replaceChildren(el('div', { class: 'label' }, 'Corners'), el('p', { class: 'muted' }, 'No corners found on this stage.'));
    return;
  }
  const several = sc.runs.length >= 2;
  const rows = cornerRows(sc, rb);
  let sort: SortKey = several ? 'vsEver' : 'n';
  let selected: number | null = null;
  const best = sc.runs.find((r) => r.id === sc.best_id);

  const sum = el('p', { class: 'rc-sum' });
  if (sc.theoretical_ms != null) {
    sum.append(el('span', { class: 'muted' }, 'Theoretical best '), el('b', {}, fmtLap(sc.theoretical_ms)),
      best ? el('span', { class: 'muted' }, ` (${fmtDelta(sc.theoretical_ms - best.ms)} on the best run, best of every corner)`) : '');
  }
  sum.append(el('span', { class: 'muted' }, ` · showing run ${fmtLap(rb.ms)}${rb.id === sc.best_id ? ' (best)' : ''} · pick another with B above`));

  const tips = sc.tips.length && rb.id === [...sc.runs].sort((x, y) => y.recorded_at - x.recorded_at || y.id - x.id)[0]?.id
    ? el('div', { class: 'rc-tips' }, el('span', { class: 'rc-tips-h' }, 'Engineer'), ...sc.tips.map((t) => el('div', { class: 'rc-tip' }, t.text)))
    : null;

  // Route map with a marker per corner.
  const W = 520, H = 400;
  const P = fit(sc.route, W, H);
  const map = svg('svg', { class: 'rc-map', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': 'Corners on the route' });
  map.append(svg('polyline', { class: 'rc-route', points: sc.route.map((p) => P(p).map((v) => v.toFixed(1)).join(',')).join(' ') }));
  const at = (d: number) => sc.route[Math.max(0, Math.min(sc.route.length - 1, Math.round(d / ROUTE_STEP_M)))];
  const markers = new Map<number, SVGGElement>();
  for (const r of rows) {
    const p = at(sc.corners[r.i].at_m);
    if (!p) continue;
    const [x, y] = P(p);
    const loss = several ? r.vsEver : null;
    const g = svg('g', { class: `rc-mark rc-${lossClass(loss)}`, transform: `translate(${x.toFixed(1)},${y.toFixed(1)})` },
      svg('circle', { r: 7 }), svg('text', { y: 3.5, 'text-anchor': 'middle' }, String(r.n)),
      svg('title', {}, `${r.n} ${r.text}: ${fmtLoss(loss)}`));
    g.addEventListener('click', () => select(r.i));
    markers.set(r.i, g);
    map.append(g);
  }

  const table = el('table', { class: 'rc-table' });
  const tableBox = el('div', { class: 'rc-scroll' }, table);
  const zoom = el('div', { class: 'rc-zoom' }, el('p', { class: 'muted' }, 'Click a corner to see run A and B through it.'));

  const head = () => {
    const th = (label: string, key?: SortKey, title = '') => {
      const h = el('th', { class: `num${key ? ' sortable' : ''}${key && sort === key ? ' on' : ''}`, title }, label);
      if (key) h.onclick = () => { sort = key; draw(); };
      return h;
    };
    return el('tr', {}, th('#', 'n', 'Stage order'), el('th', {}, 'Corner'), th('At'), th('Time'),
      th('vs best run', several ? 'vsBest' : undefined, 'Time lost on the best run there, biggest first'),
      th('vs best ever', several ? 'vsEver' : undefined, 'Time lost on the fastest anyone did this corner, biggest first'),
      th('Brake', undefined, 'Where the brake went on: metres before the corner, or into it'), th('Min', undefined, 'Slowest speed in the corner, km/h'), th('Exit', undefined, 'Speed out of the corner, km/h'));
  };
  const draw = () => {
    table.replaceChildren(head());
    for (const r of sortRows(rows, sort)) {
      const tr = el('tr', { class: `link${selected === r.i ? ' on' : ''}` },
        el('td', { class: 'num muted' }, String(r.n)),
        el('td', {}, r.text),
        el('td', { class: 'num muted' }, `${(r.at / 1000).toFixed(2)} km`),
        el('td', { class: 'num' }, r.ms != null ? fmtLap(r.ms) : '–'),
        el('td', { class: `num rc-loss rc-${lossClass(r.vsBest)}` }, fmtLoss(r.vsBest)),
        el('td', { class: `num rc-loss rc-${lossClass(r.vsEver)}` }, fmtLoss(r.vsEver)),
        el('td', { class: 'num' }, fmtBrake(r.brakeBefore)),
        el('td', { class: 'num' }, r.min != null ? r.min.toFixed(0) : '–'),
        el('td', { class: 'num' }, r.exit != null ? r.exit.toFixed(0) : '–'));
      tr.onclick = () => select(r.i);
      table.append(tr);
    }
  };

  const samples = new Map<number, Promise<LapSamples>>();
  const load = (id: number) => { if (!samples.has(id)) samples.set(id, lapSamples(id)); return samples.get(id)!; };
  const select = (i: number) => {
    selected = i;
    for (const [k, g] of markers) g.classList.toggle('on', k === i);
    draw();
    const c = sc.corners[i];
    const runs = [ra && ra.id !== rb.id ? { r: ra, cls: 'a', label: 'A' } : null, { r: rb, cls: 'b', label: 'B' }].filter((x): x is { r: CoachRun; cls: string; label: string } => !!x);
    zoom.replaceChildren(el('p', { class: 'muted' }, 'Loading…'));
    Promise.all(runs.map((x) => load(x.r.id)))
      .then((ss) => zoom.replaceChildren(...zoomView(sc, c, i, runs.map((x, k) => ({ ...x, s: ss[k] })))))
      .catch((e) => zoom.replaceChildren(el('p', { class: 'error' }, `Could not load the runs: ${e}`)));
  };

  draw();
  host.replaceChildren(
    el('div', { class: 'label' }, 'Corners'),
    sum,
    ...(tips ? [tips] : []),
    ...(several ? [] : [el('p', { class: 'muted hint' }, 'One run so far: drive the stage again to see where you lose time.')]),
    el('div', { class: 'rc-grid' },
      el('div', {}, map, el('p', { class: 'muted hint' }, several ? 'Corners by time lost on the best ever: green faster, grey within a tenth, amber up to 0.3 s, red more.' : 'The pace-note corners.')),
      tableBox),
    zoom);
}

function zoomView(sc: StageCoach, c: CoachCorner, i: number, runs: Array<{ r: CoachRun; cls: string; label: string; s: LapSamples }>): Node[] {
  const from = c.from_m, to = c.to_m;
  const traces = runs.map((x) => ({ ...x, t: trace(x.s, sc.length_m, from, to) }));
  const W = 760, H = 240, padL = 44, padR = 12, padT = 10, padB = 26, BR = 36; // BR: brake band height
  const vs = traces.flatMap((t) => t.t.map((p) => p.v));
  const vmax = Math.max(40, ...vs) * 1.05, vmin = Math.max(0, Math.min(...vs, vmax) - 10);
  const X = (d: number) => padL + ((d - from) / Math.max(to - from, 1)) * (W - padL - padR);
  const Y = (v: number) => padT + (1 - (v - vmin) / Math.max(vmax - vmin, 1)) * (H - padT - padB - BR - 6);
  const B = (b: number) => H - padB - b * BR;
  const chart = svg('svg', { class: 'rc-trace', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': 'Speed and brake through the corner' });
  chart.append(svg('rect', { class: 'rc-corner', x: X(c.at_m), y: padT, width: Math.max(2, X(c.end_m) - X(c.at_m)), height: H - padT - padB }));
  const step = vmax - vmin > 120 ? 40 : 20;
  for (let v = Math.ceil(vmin / step) * step; v <= vmax; v += step) {
    chart.append(svg('line', { class: 'rc-grid-l', x1: padL, x2: W - padR, y1: Y(v), y2: Y(v) }), svg('text', { class: 'rc-axis', x: padL - 6, y: Y(v) + 4, 'text-anchor': 'end' }, String(v)));
  }
  chart.append(svg('text', { class: 'rc-axis', x: padL - 6, y: B(0.5) + 4, 'text-anchor': 'end' }, 'brake'));
  const dStep = to - from > 600 ? 200 : to - from > 250 ? 100 : 50;
  for (let d = Math.ceil(from / dStep) * dStep; d <= to; d += dStep) chart.append(svg('text', { class: 'rc-axis', x: X(d), y: H - 8, 'text-anchor': 'middle' }, `${((d - sc.start_m) / 1000).toFixed(2)} km`));
  for (const t of traces) {
    const line = t.t.map((p, k) => `${k ? 'L' : 'M'}${X(p.d).toFixed(1)},${Y(p.v).toFixed(1)}`).join('');
    const brake = t.t.map((p, k) => `${k ? 'L' : 'M'}${X(p.d).toFixed(1)},${B(p.brake).toFixed(1)}`).join('');
    chart.append(svg('path', { class: `rc-v ${t.cls}`, d: line }), svg('path', { class: `rc-br ${t.cls}`, d: brake }));
    const bp = t.r.corners[i]?.brake_m;
    if (bp != null) chart.append(svg('line', { class: `rc-bp ${t.cls}`, x1: X(bp), x2: X(bp), y1: padT, y2: H - padB }));
  }
  const legend = el('div', { class: 'rc-legend' },
    el('b', {}, `${c.n} · ${c.text}`),
    ...traces.map((t) => {
      const m = t.r.corners[i];
      return el('span', { class: `chip ${t.cls}` }, `${t.label} ${m?.ms != null ? fmtLap(m.ms) : '–'} · brake ${fmtBrake(m?.brake_m != null ? Math.round(c.at_m - m.brake_m) : null)} · min ${m?.min_kmh?.toFixed(0) ?? '–'} · exit ${m?.exit_kmh?.toFixed(0) ?? '–'} km/h`);
    }),
    c.best_ms != null ? el('span', { class: 'muted' }, `best ever ${fmtLap(c.best_ms)}`) : '');
  return [legend, chart, el('p', { class: 'muted hint' }, 'Speed (km/h) and brake by distance over this corner\'s part of the stage. Shaded: the corner. Dashed: where the brake went on.')];
}
