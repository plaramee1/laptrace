// RL driver page, Learning tab: training experiments outside the night loop (#405),
// e.g. a sweep of the fine-tune's settings. Each run writes its own file as it goes
// (ml/laptrace_ml/experiment.py); the server lists them (crates/server/src/mlexp.rs):
//   GET /api/mlexp — the newest experiments, each with its runs
// The newest experiment gets a chart (the sim lap at each evaluation, one line per
// run) and a table; older ones a table under a fold.

import uPlot from 'uplot';
import './mlexp.css';
import { genColor } from './mlnight';

export interface ExpPoint {
  update: number;
  secs: number;
  lap_s: number | null;
  dist_m: number | null;
  rand_finished: number | null;
  rand_cars: number | null;
}

export interface ExpRun {
  experiment: string;
  run: string;
  title?: string;
  config: Record<string, unknown>;
  status: 'running' | 'done' | 'failed' | string;
  stale: boolean;
  started_s: number;
  updated_s: number;
  update: number;
  total: number | null;
  points: ExpPoint[];
  best: { update: number | null; lap_s: number | null } | null;
  note: string | null;
}

export interface Experiment {
  name: string;
  updated_s: number;
  runs: ExpRun[];
}

/** "lr 0.0003, anchor 0.005"; "defaults" for an empty config. */
export function configText(c: Record<string, unknown>): string {
  const parts = Object.entries(c).map(([k, v]) => `${k.replace(/_/g, ' ')} ${Array.isArray(v) ? v.join('/') : String(v)}`);
  return parts.length ? parts.join(', ') : 'defaults';
}

/** The best lap of a run: its own verdict when done, else the fastest evaluated so far. */
export function bestLap(r: ExpRun): number | null {
  if (r.best?.lap_s != null) return r.best.lap_s;
  const laps = r.points.map((p) => p.lap_s).filter((x): x is number => x != null);
  return laps.length ? Math.min(...laps) : null;
}

/** The lap the run started from (its first evaluation: the model before training). */
export function startLap(r: ExpRun): number | null {
  return r.points.find((p) => p.lap_s != null)?.lap_s ?? null;
}

export function statusText(r: ExpRun): string {
  if (r.status === 'running') return r.stale ? 'stopped?' : r.total ? `update ${r.update} of ${r.total}` : `update ${r.update}`;
  return r.status === 'failed' ? 'failed' : 'done';
}

/** Runs ordered: running first, then by best lap (no lap last). */
export function sortRuns(runs: ExpRun[]): ExpRun[] {
  const key = (r: ExpRun) => bestLap(r) ?? Infinity;
  return [...runs].sort((a, b) => Number(b.status === 'running' && !b.stale) - Number(a.status === 'running' && !a.stale) || key(a) - key(b));
}

/** "4 of 18 done · 1 running". */
export function summaryText(e: Experiment): string {
  const done = e.runs.filter((r) => r.status === 'done').length;
  const running = e.runs.filter((r) => r.status === 'running' && !r.stale).length;
  return `${done} of ${e.runs.length} done${running ? ` · ${running} running` : ''}`;
}

/** uPlot data: x = every evaluated update, one series per run (null where it has no lap there). */
export function chartData(runs: ExpRun[]): { x: number[]; ys: (number | null)[][] } {
  const x = [...new Set(runs.flatMap((r) => r.points.map((p) => p.update)))].sort((a, b) => a - b);
  const ys = runs.map((r) => {
    const at = new Map(r.points.map((p) => [p.update, p.lap_s]));
    return x.map((u) => at.get(u) ?? null);
  });
  return { x, ys };
}

function lap(s: number | null): string {
  return s == null ? '–' : `${s.toFixed(2)} s`;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

function table(runs: ExpRun[], colorOf: (r: ExpRun) => string | null): HTMLElement {
  const t = el('table', 'mlr-table mlx-table');
  t.append(el('tr', '', ...['', 'Run', 'Settings', 'Status', 'Start', 'Best lap', 'At update', 'Random cars'].map((h) => el('th', '', h))));
  for (const r of sortRuns(runs)) {
    const dot = el('span', 'mlx-dot');
    const c = colorOf(r);
    if (c) dot.style.setProperty('--c', `var(${c})`);
    const last = r.points[r.points.length - 1];
    const rand = last?.rand_cars ? `${last.rand_finished ?? 0}/${last.rand_cars}` : '–';
    const b = bestLap(r);
    const s0 = startLap(r);
    const gain = b != null && s0 != null && b < s0 ? ` (−${(s0 - b).toFixed(2)})` : '';
    const st = el('td', `mlx-status ${r.stale ? 'warn' : r.status}`, statusText(r));
    if (r.note) st.title = r.note;
    t.append(el('tr', '',
      el('td', '', c ? dot : ''),
      el('td', 'mono', r.title || r.run),
      el('td', 'mlx-cfg', configText(r.config)),
      st,
      el('td', 'mono', lap(s0)),
      el('td', 'mono', lap(b) + gain),
      el('td', 'mono', r.best?.update != null ? String(r.best.update) : '–'),
      el('td', 'mono', rand)));
  }
  return t;
}

/** The Experiments card; polls every 15 s. */
export function mlexpCard(): { el: HTMLElement; stop(): void } {
  const body = el('div', 'mlx-body');
  const card = el('div', 'mld-card mlx-card',
    el('h2', 'mld-h', 'Experiments'),
    el('p', 'mld-note muted', 'Training runs outside the night loop: each line is one run in the sim from the same model, with different settings. The chart is its lap at each test (lower is faster; gaps: it went off). Nothing here changes the night loop.'),
    body);
  let plot: uPlot | null = null;
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | null = null;

  const render = (exps: Experiment[]) => {
    plot?.destroy();
    plot = null;
    if (!exps.length) {
      body.replaceChildren(el('p', 'muted mlrun-small', 'No experiments yet.'));
      return;
    }
    const [cur, ...old] = exps;
    const runs = sortRuns(cur.runs);
    const colors = new Map(runs.map((r, i) => [r.run, genColor(i)]));
    const chartBox = el('div', 'mln-chart mlx-chart');
    const kids: HTMLElement[] = [el('div', 'mlx-head', el('strong', '', cur.name), el('span', 'muted', ` · ${summaryText(cur)}`)), chartBox, table(cur.runs, (r) => colors.get(r.run) ?? null)];
    for (const e of old) {
      const d = el('details', 'mlx-old', el('summary', '', `${e.name} · ${summaryText(e)}`), table(e.runs, () => null));
      kids.push(d);
    }
    body.replaceChildren(...kids);
    const d = chartData(runs);
    if (!d.x.length) return;
    const css = getComputedStyle(document.documentElement);
    const c = (v: string, f: string) => css.getPropertyValue(v).trim() || f;
    plot = new uPlot({
      width: Math.max(320, chartBox.clientWidth || 760),
      height: 220,
      legend: { show: false },
      scales: { x: { time: false } },
      axes: [
        { stroke: c('--muted', '#8b93a3'), grid: { stroke: c('--line', '#232a35') }, label: 'update', labelSize: 18, size: 36 },
        { stroke: c('--muted', '#8b93a3'), grid: { stroke: c('--line', '#232a35') }, size: 64, values: (_u, v) => v.map((s) => `${s.toFixed(2)} s`) },
      ],
      series: [{}, ...runs.map((r) => ({ label: r.run, stroke: c(colors.get(r.run) ?? '--muted', '#8b93a3'), width: 1.5, points: { show: true, size: 4 } }))],
    }, [d.x, ...d.ys] as uPlot.AlignedData, chartBox);
  };

  const poll = async () => {
    try {
      const r = await fetch('/api/mlexp');
      if (r.ok && !stopped) render((await r.json()) as Experiment[]);
    } catch {
      /* the server is restarting: keep what is shown */
    }
    if (!stopped) timer = setTimeout(poll, 15000);
  };
  void poll();
  return {
    el: card,
    stop() {
      stopped = true;
      if (timer) clearTimeout(timer);
      plot?.destroy();
    },
  };
}
