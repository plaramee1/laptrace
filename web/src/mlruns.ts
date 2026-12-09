// RL driver page, run logs and calibration (#98). Every Preview, drive and
// calibration writes a per-frame log (ml/laptrace_ml/calib.py RunLog); the
// server lists and reads them (crates/server/src/mlruns.rs):
//   GET /api/mldrive/runs, GET /api/mldrive/runs/{id}  — the Runs card, charts
//   GET|POST|DELETE /api/mldrive/calib                  — the calibration in use
//   POST /api/mldrive/calibrate[/stop]                  — the pad sweeps each axis
// drive.py applies the stored calibration for the game+car by itself.

import uPlot from 'uplot';
import './mlruns.css';
import type { ArmView, ProcView } from './mldrive';
import { episodesCard, modelLabel } from './mlnight';

export interface AxisFit {
  axis: string;
  n: number;
  lag_s: number;
  gain: number;
  deadzone: number;
  cover: number;
  curve: [number, number][];
  rms: number;
  ok: boolean;
  note: string | null;
}

export type Fit = Partial<Record<'steer' | 'gas' | 'brake', AxisFit>>;

export interface RunSummary {
  id: string;
  mode: 'preview' | 'drive' | 'calibrate' | string;
  started: number | null;
  game: string;
  track: string;
  layout: string;
  car: string;
  combo: string | null;
  model: string | null;
  calib: Calib | null;
  ended: boolean;
  reason: string | null;
  frames: number | null;
  seconds: number | null;
  fit: Fit | null;
}

export interface RunDetail extends RunSummary {
  line_m: number | null;
  stride: number;
  cols: Record<string, (number | null)[]>;
  phase: (string | null)[];
  ghost: { lap_id: number; label: string; lap_ms: number; dnf: boolean } | null;
  ghost_v: (number | null)[];
}

export interface Calib extends Fit {
  game: string;
  car: string;
  run?: string;
  label?: string;
  saved?: number;
}

export const AXES: Array<{ axis: 'steer' | 'gas' | 'brake'; label: string }> = [
  { axis: 'steer', label: 'Steering' },
  { axis: 'gas', label: 'Throttle' },
  { axis: 'brake', label: 'Brake' },
];

const MODE: Record<string, string> = { preview: 'Preview', drive: 'Drive', calibrate: 'Calibrate' };
const C = { cmd: '#4c9aff', pad: '#8b93a3', game: '#ff8b3d', edge: '#5d6574', off: '#4c9aff', ghost: '#f5c542', you: '#3ecf7a', brake: '#ff5c5c' };

export function fmtWhen(unix: number | null, now = new Date()): string {
  if (unix == null) return '–';
  const d = new Date(unix * 1000);
  const hm = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  if (d.toDateString() === now.toDateString()) return `today ${hm}`;
  return `${d.toLocaleDateString([], { day: 'numeric', month: 'short' })} ${hm}`;
}

export function fmtLen(s: number | null): string {
  if (s == null) return '–';
  const t = Math.round(s);
  return t >= 60 ? `${Math.floor(t / 60)}:${String(t % 60).padStart(2, '0')}` : `${t} s`;
}

export function carLabel(game: string, car: string): string {
  return car ? `${game.toUpperCase()} · ${car}` : game.toUpperCase();
}

/** Axes of a fit good enough to use. */
export function goodAxes(fit: Fit | null | undefined): string[] {
  return AXES.filter((a) => fit?.[a.axis]?.ok).map((a) => a.axis);
}

export function canUse(r: RunSummary): boolean {
  return !!r.game && !!r.car && goodAxes(r.fit).length > 0;
}

/** One row of the runs list. */
export function runRow(r: RunSummary, now = new Date()): { when: string; mode: string; car: string; model: string; len: string; end: string; fit: string } {
  const end = !r.ended ? 'running, or ended without a stop line' : r.reason ?? 'stopped';
  const g = goodAxes(r.fit);
  return {
    when: fmtWhen(r.started, now),
    mode: MODE[r.mode] ?? r.mode,
    car: carLabel(r.game, r.car),
    model: r.model ? modelLabel(r.model) : '',
    len: fmtLen(r.seconds),
    end,
    fit: r.fit ? (g.length ? `fit: ${g.join(', ')}` : 'fit not usable') : '',
  };
}

/** A fit axis as table cells. */
export function fitCells(a: AxisFit): { gain: string; dz: string; lag: string; err: string; status: string } {
  return {
    gain: a.gain.toFixed(2),
    dz: `${Math.round(a.deadzone * 100)} %`,
    lag: `${Math.round(a.lag_s * 1000)} ms`,
    err: a.rms.toFixed(3),
    status: a.ok ? 'good' : `not used: ${a.note ?? 'poor fit'}`,
  };
}

/** One axis of a calibration in words: what the driver does to it. */
export function axisWords(label: string, a: AxisFit): string {
  const parts = [`game reads ${a.gain.toFixed(2)}× the pad`];
  if (a.deadzone >= 0.01) parts.push(`${Math.round(a.deadzone * 100)} % dead zone`);
  parts.push(`${Math.round(a.lag_s * 1000)} ms lag`);
  return `${label}: ${parts.join(', ')}`;
}

/** The calibration line: what the driver applies for this game+car. */
export function calibLine(c: Calib | null, gc: { game: string; car: string } | null): { text: string; tone: 'on' | 'off' } {
  if (!gc) return { text: 'No game live: the driver uses the calibration stored for the car the game is on.', tone: 'off' };
  if (!c) return { text: `${carLabel(gc.game, gc.car)}: no calibration. Commands go to the pad unchanged.`, tone: 'off' };
  const axes = AXES.filter((a) => c[a.axis]).map((a) => axisWords(a.label, c[a.axis]!));
  return { text: `${carLabel(gc.game, gc.car)}: ${axes.join(' · ')}${c.label ? ` (from the ${c.label})` : ''}. The driver pre-compensates.`, tone: 'on' };
}

/** What the Calibrate process says. */
export function calibrateLine(live: ProcView | undefined): string {
  if (!live || live.label !== 'calibrate') return '';
  const last = [...live.lines].reverse().find((l) => l.trim() && !l.startsWith('$') && !l.startsWith('args:'));
  if (live.running) return `Calibrating… ${last ?? ''}`.trim();
  return last ?? `Calibration ${live.exit ?? 'ended'}`;
}

export function liveGameCar(snap: { game?: string | null; connected?: boolean; statics?: { car?: string } | null } | null): { game: string; car: string } | null {
  if (!snap?.connected || !snap.statics?.car) return null;
  return { game: snap.game || 'ac', car: snap.statics.car };
}

/** Points of x where every listed column and x are present. */
export function rows(x: (number | null)[], ...cols: (number | null)[][]): number[] {
  const out: number[] = [];
  x.forEach((v, i) => {
    if (v != null && Number.isFinite(v)) out.push(i);
  });
  return cols.length ? out.filter((i) => cols.some((c) => c[i] != null)) : out;
}

/** Sample a curve [[pad, game], …] on a grid. */
export function curveAt(curve: [number, number][], xs: number[]): number[] {
  return xs.map((x) => {
    if (!curve.length) return x;
    if (x <= curve[0][0]) return curve[0][1];
    for (let i = 1; i < curve.length; i++) {
      const [x0, y0] = curve[i - 1];
      const [x1, y1] = curve[i];
      if (x <= x1) return x1 === x0 ? y1 : y0 + ((y1 - y0) * (x - x0)) / (x1 - x0);
    }
    return curve[curve.length - 1][1];
  });
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

async function getJson<T>(url: string): Promise<T | null> {
  try {
    const r = await fetch(url);
    return r.ok ? ((await r.json()) as T) : null;
  } catch {
    return null;
  }
}

async function send(url: string, body?: unknown, method = 'POST'): Promise<{ err: string | null; json: unknown }> {
  try {
    const r = await fetch(url, {
      method,
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (!r.ok) return { err: (await r.text()) || `HTTP ${r.status}`, json: null };
    return { err: null, json: await r.json().catch(() => null) };
  } catch (e) {
    return { err: String(e), json: null };
  }
}

type Series = { label: string; color: string; data: (number | null)[]; dash?: number[]; width?: number };

function chart(box: HTMLElement, title: string, xLabel: string, x: number[], series: Series[], height = 170, yRange?: [number, number]): uPlot | null {
  if (x.length < 2 || !series.length) return null;
  const wrap = el('div', 'mlrun-chart');
  const legend = el('div', 'mlrun-legend', el('span', 'mlrun-ct', title),
    ...series.map((s) => {
      const k = el('span', 'mlrun-key', s.label);
      k.style.setProperty('--c', s.color);
      return k;
    }));
  const plot = el('div', '');
  wrap.append(legend, plot);
  box.append(wrap);
  return new uPlot({
    width: Math.max(320, box.clientWidth || 760),
    height,
    legend: { show: false },
    cursor: { drag: { x: true, y: false } },
    scales: { x: { time: false }, y: yRange ? { range: yRange } : {} },
    axes: [
      { stroke: '#8b93a3', grid: { stroke: '#1d232c' }, label: xLabel, labelSize: 18, size: 36 },
      { stroke: '#8b93a3', grid: { stroke: '#1d232c' }, size: 48 },
    ],
    series: [{}, ...series.map((s) => ({ label: s.label, stroke: s.color, width: s.width ?? 1.5, dash: s.dash, points: { show: false } }))],
  }, [x, ...series.map((s) => s.data)] as uPlot.AlignedData, plot);
}

/** Every chart of one run. */
export function drawRun(box: HTMLElement, d: RunDetail): uPlot[] {
  const out: (uPlot | null)[] = [];
  const c = d.cols;
  const pick = (idx: number[], col: (number | null)[] | undefined) => idx.map((i) => col?.[i] ?? null);
  const has = (col: (number | null)[] | undefined) => !!col?.some((v) => v != null);
  const neg = (col: (number | null)[]) => col.map((v) => (v == null ? null : -v));
  // Along the line: offset against the edges, speed against the ghost.
  const di = rows(c.dist ?? [], c.off ?? []);
  if (di.length > 1) {
    const x = pick(di, c.dist) as number[];
    out.push(chart(box, 'Offset from the line (m, + = left) against the edges', 'distance (m)', x, [
      { label: 'left edge', color: C.edge, data: pick(di, c.wl), dash: [4, 4] },
      { label: 'right edge', color: C.edge, data: neg(pick(di, c.wr)), dash: [4, 4] },
      { label: 'car', color: C.off, data: pick(di, c.off), width: 2 },
    ]));
    const sp: Series[] = [{ label: 'speed', color: C.cmd, data: pick(di, c.v), width: 2 }];
    if (d.ghost && d.ghost_v.some((v) => v != null)) {
      sp.push({ label: `ghost (${d.ghost.label}${d.ghost.dnf ? ', DNF' : ''})`, color: C.ghost, data: pick(di, d.ghost_v) });
    }
    out.push(chart(box, d.ghost ? 'Speed (km/h) against the phase-3 ghost at the same place' : 'Speed (km/h) · no ghost lap for this combo', 'distance (m)', x, sp));
  }
  // Inputs over time: what was asked, what went to the pad, what the game read.
  const ti = rows(c.t ?? []);
  const x = pick(ti, c.t) as number[];
  const inputs = (label: string, cmd: string, pad: string, game: string, range: [number, number]) => {
    const s: Series[] = [];
    if (has(c[cmd])) s.push({ label: d.mode === 'calibrate' ? 'pad' : 'commanded', color: C.cmd, data: pick(ti, c[cmd]), width: 2 });
    const padDiffers = has(c[pad]) && c[pad].some((v, i) => v != null && c[cmd]?.[i] != null && Math.abs(v - (c[cmd][i] as number)) > 1e-3);
    if (padDiffers) s.push({ label: 'to the pad (calibrated)', color: C.pad, data: pick(ti, c[pad]), dash: [3, 3] });
    if (has(c[game])) s.push({ label: d.mode === 'preview' ? 'you (game)' : 'game reads', color: C.game, data: pick(ti, c[game]) });
    if (s.length) out.push(chart(box, label, 'time (s)', x, s, 150, range));
  };
  inputs('Steering', 'cs', 'ps', 'gs', [-1, 1]);
  inputs('Throttle', 'cg', 'pg', 'gg', [0, 1]);
  inputs('Brake', 'cb', 'pb', 'gb', [0, 1]);
  // The fitted response, pad -> game, per axis.
  if (d.fit && Object.keys(d.fit).length) {
    const xs = Array.from({ length: 51 }, (_, i) => i / 50);
    const colors: Record<string, string> = { steer: C.cmd, gas: C.you, brake: C.brake };
    const s: Series[] = [{ label: 'one to one', color: C.edge, data: xs, dash: [4, 4] }];
    for (const a of AXES) {
      const f = d.fit[a.axis];
      if (f) s.push({ label: `${a.label}${f.ok ? '' : ' (not used)'}`, color: colors[a.axis], data: curveAt(f.curve, xs), dash: f.ok ? undefined : [2, 3] });
    }
    out.push(chart(box, 'Fitted response: game reading for each pad value', 'pad', xs, s, 190, [0, 1.05]));
  }
  return out.filter((u): u is uPlot => u != null);
}

export interface RunsPanel {
  el: HTMLElement;
  /** The calibration card (with the error line) and the runs card, for the page's tabs (#221). */
  calEl: HTMLElement;
  runsEl: HTMLElement;
  update(v: ArmView | null): void;
  stop(): void;
}

/** `calib: false` (real-car driving off, #259): no calibration card, its routes are absent. */
export function mlrunsPanel(opts: { calib?: boolean } = {}): RunsPanel {
  const withCalib = opts.calib !== false;
  const err = el('div', 'mlrun-err');
  // Calibration card.
  const inUse = el('div', 'mlrun-inuse off');
  const driverCal = el('div', 'mlrun-drivercal muted');
  const calBtn = el('button', 'btn', 'Calibrate');
  const calStop = el('button', 'btn danger', 'Stop');
  const forget = el('button', 'btn ghost', 'Forget this calibration');
  const calState = el('div', 'mlrun-calstate');
  const calCard = el('div', 'mld-card mlrun-card',
    el('h2', 'mld-h', 'Calibration'),
    el('p', 'mld-note muted', 'The policy assumes the game reads the pad one to one. Calibrate measures what the game really does with each axis (gain, dead zone, lag, curve); the driver then pre-compensates for this car.'),
    inUse, driverCal,
    el('ol', 'mld-steps',
      el('li', '', 'Pad on and bound, practice session, the car stopped in the pit lane.'),
      el('li', '', 'Press Calibrate and click into the game within 5 s. It holds the brake and moves the steering, then the throttle, then the brake: about a minute. It stops if the car moves or leaves the pits.'),
      el('li', '', 'Open the run below and press Use this calibration. A drive\'s own run can be used the same way.')),
    el('div', 'mld-row', calBtn, calStop, forget),
    calState);

  // Runs card.
  const list = el('div', 'mlrun-list');
  const detail = el('div', 'mlrun-detail');
  const dirNote = el('p', 'mld-paths muted');
  const runsCard = el('div', 'mld-card mlrun-card', el('h2', 'mld-h', 'Runs'),
    el('p', 'mld-note muted', 'Every Preview, drive and calibration, frame by frame (the last 50).'), list, detail, dirNote);

  const calEl = el('div', 'mlruns', err, calCard);
  const night = episodesCard(); // night training episodes (#357)
  const runsEl = el('div', 'mlruns', night.el, runsCard);
  const root = el('div', 'mlruns', calEl, runsEl);
  let stopped = false;
  let runs: RunSummary[] = [];
  let selected: string | null = null;
  let shownKey = '';
  let charts: uPlot[] = [];
  let gc: { game: string; car: string } | null = null;
  let calib: Calib | null = null;
  let last: ArmView | null = null;

  const flash = (e: string | null) => {
    err.textContent = e ?? '';
  };

  const renderCalib = () => {
    const l = calibLine(calib, gc);
    inUse.textContent = `In use · ${l.text}`;
    inUse.className = `mlrun-inuse ${l.tone}`;
    forget.style.display = calib ? '' : 'none';
    const d = last?.driver;
    driverCal.textContent = d?.calib ? `The running driver applies: ${d.calib}` : '';
  };

  const loadCalib = async () => {
    const live = await getJson<Parameters<typeof liveGameCar>[0]>('/api/live');
    gc = liveGameCar(live);
    const q = gc ? `?game=${encodeURIComponent(gc.game)}&car=${encodeURIComponent(gc.car)}` : '';
    const r = await getJson<{ calib: Calib | null; calibs: Calib[] }>(`/api/mldrive/calib${q}`);
    if (stopped) return;
    calib = r?.calib ?? null;
    renderCalib();
  };

  const showDetail = async (id: string, force = false) => {
    const d = await getJson<RunDetail>(`/api/mldrive/runs/${encodeURIComponent(id)}`);
    if (stopped || selected !== id || !d) return;
    const key = `${id}:${d.cols.t?.length ?? 0}:${d.ended}`;
    if (key === shownKey && !force) return;
    shownKey = key;
    for (const u of charts) u.destroy();
    detail.replaceChildren();
    const r = runRow(d);
    const head = el('div', 'mlrun-dhead',
      el('b', '', `${r.mode} · ${r.when} · ${r.car}`),
      el('span', 'muted', ` · ${r.len}${d.frames != null ? ` · ${d.frames} frames` : ''}${d.stride > 1 ? ` (every ${d.stride}th shown)` : ''}`));
    const why = el('div', `mlrun-end ${d.ended ? '' : 'open'}`, `Ended: ${r.end}`);
    detail.append(head, why);
    if (d.calib) detail.append(el('div', 'muted mlrun-small', `Drove with the calibration ${d.calib.label ?? ''}`.trim()));
    if (d.model) detail.append(el('div', 'muted mlrun-small mono', d.model));
    if (d.fit && Object.keys(d.fit).length) {
      const t = el('table', 'mlr-table mlrun-fit');
      t.append(el('tr', '', ...['', 'Gain', 'Dead zone', 'Lag', 'Error', ''].map((h) => el('th', '', h))));
      for (const a of AXES) {
        const f = d.fit[a.axis];
        if (!f) continue;
        const cells = fitCells(f);
        t.append(el('tr', f.ok ? 'ok' : 'bad', el('td', '', a.label), el('td', 'mono', cells.gain), el('td', 'mono', cells.dz),
          el('td', 'mono', cells.lag), el('td', 'mono', cells.err), el('td', 'mlrun-status', cells.status)));
      }
      const use = el('button', 'btn', 'Use this calibration');
      use.disabled = !canUse(d);
      use.addEventListener('click', async () => {
        const res = await send('/api/mldrive/calib', { run: d.id });
        flash(res.err);
        if (!res.err) void loadCalib();
      });
      detail.append(t, el('div', 'mld-row', use, el('span', 'muted mlrun-small', canUse(d) ? `Stores the good axes for ${carLabel(d.game, d.car)}.` : 'No axis is good enough to use.')));
    }
    const box = el('div', 'mlrun-charts');
    detail.append(box);
    charts = drawRun(box, d);
    if (!charts.length) box.append(el('p', 'muted mlrun-small', 'Not enough frames to chart.'));
  };

  const renderList = () => {
    list.replaceChildren();
    if (!runs.length) {
      list.append(el('p', 'muted mlrun-small', 'No runs yet: a Preview, a drive or Calibrate writes one.'));
      return;
    }
    const t = el('table', 'mlr-table mlrun-table');
    t.append(el('tr', '', ...['When', 'What', 'Car', 'Model', 'Length', 'Ended', ''].map((h) => el('th', '', h))));
    for (const r of runs) {
      const c = runRow(r);
      const tr = el('tr', `mlrun-row ${r.id === selected ? 'sel' : ''} ${r.ended ? '' : 'open'}`,
        el('td', 'mono', c.when), el('td', '', c.mode), el('td', '', c.car), el('td', 'mono', c.model), el('td', 'mono', c.len), el('td', 'mlrun-reason', c.end), el('td', 'mlrun-fitchip', c.fit));
      tr.addEventListener('click', () => {
        selected = r.id;
        shownKey = '';
        renderList();
        void showDetail(r.id, true);
      });
      t.append(tr);
    }
    list.append(t);
  };

  const loadRuns = async () => {
    const r = await getJson<{ dir: string; runs: RunSummary[] }>('/api/mldrive/runs');
    if (stopped || !r) return;
    const changed = JSON.stringify(r.runs) !== JSON.stringify(runs);
    runs = r.runs;
    dirNote.textContent = `Logs: ${r.dir}`;
    if (changed) renderList();
    const sel = runs.find((x) => x.id === selected);
    if (sel && (!sel.ended || changed)) void showDetail(sel.id);
  };

  calBtn.addEventListener('click', async () => {
    calBtn.disabled = true;
    const r = await send('/api/mldrive/calibrate');
    flash(r.err);
    void loadRuns();
  });
  calStop.addEventListener('click', async () => {
    flash((await send('/api/mldrive/calibrate/stop')).err);
  });
  forget.addEventListener('click', async () => {
    if (!gc) return;
    const r = await send(`/api/mldrive/calib?game=${encodeURIComponent(gc.game)}&car=${encodeURIComponent(gc.car)}`, undefined, 'DELETE');
    flash(r.err);
    void loadCalib();
  });

  void loadRuns();
  if (withCalib) void loadCalib();
  const tRuns = setInterval(loadRuns, 3000);
  const tCal = withCalib ? setInterval(loadCalib, 10_000) : undefined;
  let wasCal = false;

  return {
    el: root,
    calEl,
    runsEl,
    update(v: ArmView | null) {
      last = v;
      const live = v?.procs?.live;
      const calibrating = !!live?.running && live.label === 'calibrate';
      calBtn.disabled = calibrating || !!live?.running || v?.phase !== 'off' || !v?.procs?.pad.device;
      calStop.disabled = !calibrating;
      calState.textContent = calibrateLine(live);
      calState.className = `mlrun-calstate ${calibrating ? 'on' : ''}`;
      if (wasCal && !calibrating) void loadRuns();
      wasCal = calibrating;
      renderCalib();
    },
    stop() {
      stopped = true;
      clearInterval(tRuns);
      night.stop();
      clearInterval(tCal);
      for (const u of charts) u.destroy();
    },
  };
}
