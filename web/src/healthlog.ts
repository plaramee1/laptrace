// PC health log on the Health page (#202). The server samples every 10 s
// (GPU temperature, power, clocks, load and Xid per card; CPU temperature;
// load; free RAM) into an fsynced file (crates/server/src/healthlog.rs), so
// after a freeze the last samples before it are still there:
//   GET /api/rig/health?hours=N → { boot, now, samples, previous }
//   GET /api/rig/busy           → { busy, game, name, since, in_session }

import uPlot from 'uplot';
import './healthlog.css';

export interface Gpu {
  i: number;
  name: string;
  temp_c: number | null;
  power_w: number | null;
  sm_mhz: number | null;
  mem_mhz: number | null;
  util: number | null;
  vram_mb: number | null;
}

export interface Sample {
  t: number;
  boot: string;
  load: [number, number, number];
  mem_avail_mb: number;
  mem_total_mb: number;
  swap_used_mb: number;
  cpu_c: number | null;
  gpus: Gpu[];
  xid?: string[];
  game?: string | null;
}

export interface Previous { boot: string; last_t: number; samples: Sample[] }
export interface Log { boot: string; now: number; every_s: number; samples: Sample[]; previous: Previous | null }
export interface Busy { busy: boolean; game: string | null; name: string | null; since: number | null; in_session: boolean }

const POLL_MS = 10_000;
const COLORS = ['#4c9aff', '#ff8b3d', '#c86bff', '#3ecf7a'];
const CPU = '#f5c542';
const RANGES = [1, 6, 24];
const GAMES: Record<string, string> = { ac: 'AC', acc: 'ACC', evo: 'AC EVO', rally: 'AC Rally' };

async function getJson<T>(url: string): Promise<T | null> {
  try {
    const r = await fetch(url);
    return r.ok ? ((await r.json()) as T) : null;
  } catch {
    return null;
  }
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

export function clock(t: number, secs = true): string {
  const d = new Date(t * 1000);
  const p = (n: number) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}${secs ? `:${p(d.getSeconds())}` : ''}`;
}

export function span(secs: number): string {
  if (secs < 90) return `${Math.round(secs)} s`;
  if (secs < 5400) return `${Math.round(secs / 60)} min`;
  return `${(secs / 3600).toFixed(1)} h`;
}

const f0 = (v: number | null | undefined, unit = '') => (v == null ? '–' : `${Math.round(v)}${unit}`);

/** GPU indexes seen in the samples, and each one's name. */
export function gpuNames(samples: Sample[]): Map<number, string> {
  const m = new Map<number, string>();
  for (const s of samples) for (const g of s.gpus) if (!m.has(g.i)) m.set(g.i, g.name);
  return new Map([...m].sort((a, b) => a[0] - b[0]));
}

export type Line = { label: string; color: string; data: (number | null)[] };

/** One chart's lines: a value per GPU, plus extra lines. */
export function perGpu(samples: Sample[], pick: (g: Gpu) => number | null): Line[] {
  return [...gpuNames(samples)].map(([i, name], k) => ({
    label: name,
    color: COLORS[k % COLORS.length],
    data: samples.map((s) => pick(s.gpus.find((g) => g.i === i) ?? ({} as Gpu)) ?? null),
  }));
}

/** Chart x values with a null-gap wherever samples stop for more than 3 periods (a restart). */
export function withGaps(samples: Sample[], every: number): Sample[] {
  const out: Sample[] = [];
  samples.forEach((s, k) => {
    const prev = samples[k - 1];
    if (prev && s.t - prev.t > every * 3) out.push({ ...prev, t: prev.t + every, gpus: [], cpu_c: null, load: [NaN, NaN, NaN], mem_avail_mb: NaN });
    out.push(s);
  });
  return out;
}

const nn = (v: number) => (Number.isFinite(v) ? v : null);

/** Every chart of the log: [title, unit, lines]. */
export function charts(samples: Sample[]): [string, Line[]][] {
  return [
    ['Temperature (°C)', [...perGpu(samples, (g) => g.temp_c), { label: 'CPU', color: CPU, data: samples.map((s) => s.cpu_c) }]],
    ['GPU power (W)', perGpu(samples, (g) => g.power_w)],
    ['GPU clock (MHz)', perGpu(samples, (g) => g.sm_mhz)],
    ['GPU load (%)', perGpu(samples, (g) => g.util)],
    ['Load average · free RAM (GB)', [
      { label: 'load 1 min', color: '#9ecbff', data: samples.map((s) => nn(s.load[0])) },
      { label: 'free RAM', color: '#3ecf7a', data: samples.map((s) => (Number.isFinite(s.mem_avail_mb) ? s.mem_avail_mb / 1024 : null)) },
    ]],
  ];
}

/** The line about the boot before this one. */
export function previousLine(p: Previous, log: Log): string {
  const firstNow = log.samples[0]?.t;
  const gap = firstNow != null ? ` · nothing for ${span(firstNow - p.last_t)}, then this boot` : '';
  const game = p.samples.at(-1)?.game;
  return `Last sample ${new Date(p.last_t * 1000).toLocaleString()}${game ? ` (${GAMES[game] ?? game} running)` : ''}${gap}`;
}

/** The busy line: which game, since when, driving or in the menus. */
export function busyLine(b: Busy | null): { cls: string; text: string } {
  if (!b) return { cls: 'muted', text: 'Game lock: no answer' };
  if (!b.busy) return { cls: 'ok', text: 'No game running: training, builds and deploys may run.' };
  const since = b.since ? ` since ${clock(b.since, false)}` : '';
  return { cls: 'busy', text: `${b.name ?? b.game} running${since}${b.in_session ? ', on track' : ', in the menus'}: training, builds and deploys wait.` };
}

function chart(host: HTMLElement, title: string, x: number[], lines: Line[]): uPlot | null {
  if (x.length < 2 || !lines.length) return null;
  const wrap = el('div', 'hl-chart');
  const legend = el('div', 'hl-legend', el('span', 'hl-ct', title), ...lines.map((l) => {
    const k = el('span', 'hl-key', l.label);
    k.style.setProperty('--c', l.color);
    return k;
  }));
  const plot = el('div');
  wrap.append(legend, plot);
  host.append(wrap);
  return new uPlot({
    width: Math.max(320, host.clientWidth || 900),
    height: 140,
    legend: { show: false },
    scales: { x: { time: true } },
    axes: [
      { stroke: '#8b93a3', grid: { stroke: '#1d232c' }, size: 30 },
      { stroke: '#8b93a3', grid: { stroke: '#1d232c' }, size: 48 },
    ],
    series: [{}, ...lines.map((l) => ({ label: l.label, stroke: l.color, width: 1.5, points: { show: false } }))],
  }, [x, ...lines.map((l) => l.data)] as uPlot.AlignedData, plot);
}

function drawCharts(host: HTMLElement, samples: Sample[], every: number): uPlot[] {
  const s = withGaps(samples, every);
  const x = s.map((v) => v.t);
  return charts(s).map(([title, lines]) => chart(host, title, x, lines)).filter((c): c is uPlot => !!c);
}

/** The newest values, one chip each. */
function now(s: Sample): HTMLElement {
  const chips = s.gpus.map((g) => el('span', 'hl-chip', el('b', '', g.name), ` ${f0(g.temp_c, '°C')} · ${f0(g.power_w, ' W')} · ${f0(g.sm_mhz, ' MHz')} · ${f0(g.util, ' %')}`));
  chips.push(el('span', 'hl-chip', el('b', '', 'CPU'), ` ${f0(s.cpu_c, '°C')} · load ${s.load[0].toFixed(1)}`));
  chips.push(el('span', 'hl-chip', el('b', '', 'RAM'), ` ${(s.mem_avail_mb / 1024).toFixed(1)} of ${(s.mem_total_mb / 1024).toFixed(0)} GB free${s.swap_used_mb ? ` · swap ${(s.swap_used_mb / 1024).toFixed(1)} GB` : ''}`));
  return el('div', 'hl-now', ...chips);
}

/** The last samples as a table, newest first. */
export function lastRows(samples: Sample[], n = 12): string[][] {
  const names = gpuNames(samples);
  return samples.slice(-n).reverse().map((s) => [
    clock(s.t),
    ...[...names.keys()].map((i) => {
      const g = s.gpus.find((v) => v.i === i);
      return g ? `${f0(g.temp_c, '°')} ${f0(g.power_w, ' W')} ${f0(g.sm_mhz, ' MHz')} ${f0(g.util, '%')}` : '–';
    }),
    f0(s.cpu_c, '°'),
    s.load[0].toFixed(1),
    `${(s.mem_avail_mb / 1024).toFixed(1)} GB`,
    s.game ? GAMES[s.game] ?? s.game : '',
    (s.xid ?? []).join(' '),
  ]);
}

function table(samples: Sample[]): HTMLElement {
  const head = ['Time', ...[...gpuNames(samples).values()], 'CPU', 'Load', 'Free RAM', 'Game', 'Xid'];
  const t = el('table', 'hl-table');
  t.append(el('tr', '', ...head.map((h) => el('th', '', h))));
  for (const r of lastRows(samples)) t.append(el('tr', '', ...r.map((c) => el('td', '', c))));
  return t;
}

/** The PC section of the Health page; returns its stop. */
export function mountHealthLog(host: HTMLElement): () => void {
  let hours = 1;
  let plots: uPlot[] = [];
  let stopped = false;
  const busy = el('div', 'hl-busy muted', 'Game lock: checking…');
  const btns = RANGES.map((h) => {
    const b = el('button', `btn ghost${h === hours ? ' on' : ''}`, `${h} h`);
    b.addEventListener('click', () => {
      hours = h;
      btns.forEach((x) => x.classList.toggle('on', x === b));
      void poll();
    });
    return b;
  });
  const nowBox = el('div');
  const xid = el('div', 'hl-xid');
  const box = el('div', 'hl-charts');
  const prev = el('div', 'hl-prev');
  host.append(el('section', 'healthlog',
    el('div', 'hl-head', el('h2', '', 'PC'), el('span', 'muted', 'Every 10 s, kept 24 h, written to disk at once so a freeze leaves the last minute behind.'), el('span', 'hl-range', ...btns)),
    busy, nowBox, xid, box, prev));

  const poll = async () => {
    const [log, b] = await Promise.all([
      getJson<Log>(`/api/rig/health?hours=${hours}`),
      getJson<Busy>('/api/rig/busy'),
    ]);
    if (stopped) return;
    const bl = busyLine(b);
    busy.className = `hl-busy ${bl.cls}`;
    busy.textContent = bl.text;
    plots.forEach((p) => p.destroy());
    plots = [];
    box.replaceChildren();
    if (!log) {
      nowBox.replaceChildren(el('p', 'muted', 'No health log: the server is not answering.'));
      return;
    }
    const last = log.samples.at(-1);
    nowBox.replaceChildren(last ? now(last) : el('p', 'muted', 'No samples yet in this boot (one every 10 s).'));
    const xids = log.samples.flatMap((s) => (s.xid ?? []));
    xid.replaceChildren(...(xids.length ? [el('b', '', 'GPU driver errors (Xid)'), ...xids.map((x) => el('code', '', x))] : []));
    plots.push(...drawCharts(box, log.samples, log.every_s));
    if (log.previous) {
      const pbox = el('div', 'hl-charts');
      prev.replaceChildren(
        el('h3', '', 'Before the last reboot'),
        el('p', 'muted', previousLine(log.previous, log)),
        table(log.previous.samples),
        pbox);
      plots.push(...drawCharts(pbox, log.previous.samples, log.every_s));
    } else prev.replaceChildren();
  };
  void poll();
  const t = setInterval(poll, POLL_MS);
  return () => {
    stopped = true;
    clearInterval(t);
    plots.forEach((p) => p.destroy());
  };
}

/** The game-lock line for other pages (the RL driver page); returns its element and stop. */
export function mountBusyLine(): { el: HTMLElement; stop: () => void } {
  const line = el('div', 'hl-busy muted', 'Game lock: checking…');
  const poll = async () => {
    const b = await getJson<Busy>('/api/rig/busy');
    const bl = busyLine(b);
    line.className = `hl-busy ${bl.cls}`;
    line.textContent = b?.busy ? `${bl.text.replace(/: training.*$/, '')}: GPU training waits until it closes (realtrain train, ml/run_*.sh).` : bl.text;
  };
  void poll();
  const t = setInterval(poll, POLL_MS);
  return { el: line, stop: () => clearInterval(t) };
}
