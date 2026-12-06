// RL driver night training (#357, phase 1). The server runs the loop
// (crates/server/src/mlnight.rs): inside the hours, with the PC idle, it
// starts AC, lets the RL driver drive, recovers after each failure and drives
// again. One row per episode.
//   GET /api/mlnight, PUT /api/mlnight/settings, POST /api/mlnight/stop — the Setup card (real-car driving only)
//   GET /api/mlnight/episodes                                            — the Runs tab: table + distance chart

import uPlot from 'uplot';
import './mlnight.css';

export type EndKind = 'real_input' | 'stopped' | 'time' | 'off_track' | 'pit_exit' | 'no_telemetry' | 'no_take_over' | 'start_failed' | 'pad_not_read' | 'other';

export interface Episode {
  id: number;
  night_ms: number;
  model: string;
  combo: string;
  started_ms: number;
  ended_ms: number;
  end: EndKind;
  end_label: string;
  reason: string;
  engaged: boolean;
  distance_m: number | null;
  lap_ms: number | null;
  lap_valid: boolean | null;
}

export interface NightSettings {
  enabled: boolean;
  start: string;
  end: string;
  give_up_after: number;
  model: string | null;
}

export interface NightView {
  state: 'off' | 'waiting' | 'starting' | 'driving' | 'recovering' | 'stopping';
  doing: string;
  night_ms: number | null;
  episodes: number;
  fails: number;
  stopped_until_ms: number | null;
  stopped_reason: string | null;
  last_end: string | null;
  /** The loop has AC's controls on the laptrace RL preset (put back when the night ends). */
  controls_switched: boolean;
}

/** The last finished night (mlnight.rs LastNight). */
export interface LastNight {
  night_ms: number;
  started_ms: number | null;
  ended_ms: number;
  episodes: number;
  why: string;
  text: string;
}

export interface NightPage {
  settings: NightSettings;
  night: NightView;
  models: [string, string][];
  plan: string | null;
  runs_here: boolean;
  last_night: LastNight | null;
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

async function send<T>(url: string, body?: unknown, method = 'POST'): Promise<{ err: string | null; json: T | null }> {
  try {
    const r = await fetch(url, {
      method,
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (!r.ok) return { err: (await r.text()) || `HTTP ${r.status}`, json: null };
    return { err: null, json: (await r.json().catch(() => null)) as T | null };
  } catch (e) {
    return { err: String(e), json: null };
  }
}

// ---------------------------------------------------------------- pure helpers (tested)

/** 92_345 -> "1:32.345". */
export function fmtLap(ms: number | null): string {
  if (ms == null || ms <= 0) return '–';
  const m = Math.floor(ms / 60000);
  const s = (ms % 60000) / 1000;
  return `${m}:${s.toFixed(3).padStart(6, '0')}`;
}

export function fmtDist(m: number | null): string {
  if (m == null) return '–';
  return m >= 1000 ? `${(m / 1000).toFixed(2)} km` : `${Math.round(m)} m`;
}

/** Local "Dec 5 01:23" (date only when not today). */
export function fmtWhen(ms: number, now = new Date()): string {
  const d = new Date(ms);
  const hm = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
  if (d.toDateString() === now.toDateString()) return hm;
  return `${d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })} ${hm}`;
}

export function fmtSecs(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} s` : `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** The end kinds that are failures of the driving (they drive the chart's colours). */
export function endTone(e: EndKind): 'bad' | 'ok' | 'stop' | 'muted' {
  if (e === 'time') return 'ok';
  if (e === 'real_input' || e === 'stopped') return 'stop';
  if (e === 'start_failed' || e === 'no_take_over') return 'muted';
  return 'bad';
}

/** The model file's folder and name, short: "2026-12-04 · ac-road_america-…". */
export function modelLabel(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  const file = (parts.pop() ?? path).replace(/\.rl\.pt$/, '');
  // The training folder (models/<date…>/work/rl/<combo>.rl.pt): the first dated one, else the parent.
  const dir = parts.find((p) => /^\d{4}-\d{2}-\d{2}/.test(p)) ?? parts.pop();
  return dir ? `${dir} · ${file}` : file;
}

/** "off track: 1.2 m past the left edge" — the reason, with the kind in front when it does not say it. */
export function endText(e: Episode): string {
  const r = e.reason.replace(/^driver: /, '');
  if (!r) return e.end_label;
  return r.toLowerCase().startsWith(e.end_label) ? r : `${e.end_label}: ${r}`;
}

export function episodeRow(e: Episode, now = new Date()): { when: string; model: string; end: string; dist: string; lap: string; len: string } {
  return {
    when: fmtWhen(e.started_ms, now),
    model: modelLabel(e.model),
    end: endText(e),
    dist: e.engaged ? fmtDist(e.distance_m) : 'did not drive',
    lap: e.lap_ms ? `${fmtLap(e.lap_ms)}${e.lap_valid === false ? ' (invalid)' : ''}` : '–',
    len: fmtSecs(e.ended_ms - e.started_ms),
  };
}

/** Totals for the card's line. */
export function summary(eps: Episode[]): { episodes: number; drove: number; best_m: number | null; laps: number; best_lap: number | null } {
  const drove = eps.filter((e) => e.engaged);
  const dists = drove.map((e) => e.distance_m).filter((d): d is number => d != null);
  const laps = eps.map((e) => e.lap_ms).filter((l): l is number => l != null && l > 0);
  return {
    episodes: eps.length,
    drove: drove.length,
    best_m: dists.length ? Math.max(...dists) : null,
    laps: laps.length,
    best_lap: laps.length ? Math.min(...laps) : null,
  };
}

export function summaryLine(eps: Episode[]): string {
  if (!eps.length) return 'No episodes yet.';
  const s = summary(eps);
  const parts = [`${s.episodes} episode${s.episodes === 1 ? '' : 's'}`, `${s.drove} drove`];
  if (s.best_m != null) parts.push(`furthest ${fmtDist(s.best_m)}`);
  parts.push(s.laps ? `${s.laps} lap${s.laps === 1 ? '' : 's'}, best ${fmtLap(s.best_lap)}` : 'no lap yet');
  return parts.join(' · ');
}

/** Chart data: episode number on x, distance (0 when it never drove), split by tone. */
export function chartData(eps: Episode[]): { x: number[]; bad: (number | null)[]; ok: (number | null)[]; other: (number | null)[] } {
  const x: number[] = [];
  const bad: (number | null)[] = [];
  const ok: (number | null)[] = [];
  const other: (number | null)[] = [];
  eps.forEach((e, i) => {
    const d = e.engaged ? e.distance_m ?? 0 : 0;
    const t = endTone(e.end);
    x.push(i + 1);
    bad.push(t === 'bad' ? d : null);
    ok.push(t === 'ok' ? d : null);
    other.push(t === 'stop' || t === 'muted' ? d : null);
  });
  return { x, bad, ok, other };
}

export function stateLine(v: NightView, s: NightSettings): { text: string; tone: 'off' | 'wait' | 'on' | 'warn' } {
  if (!s.enabled) return { text: 'Off', tone: 'off' };
  if (v.state === 'off') return { text: 'On · not started yet', tone: 'wait' };
  const head = { off: 'Off', waiting: 'Waiting', starting: 'Starting', driving: 'Driving', recovering: 'Recovering', stopping: 'Stopping' }[v.state] ?? v.state;
  const tone = v.state === 'driving' || v.state === 'starting' ? 'on' : v.state === 'recovering' || v.state === 'stopping' ? 'warn' : 'wait';
  return { text: v.doing ? `${head} · ${v.doing}` : head, tone };
}

/** "Last night: never started — …", with the date when it was not last night. */
export function lastNightLine(l: LastNight | null, now = new Date()): string {
  if (!l) return '';
  const ageH = (now.getTime() - l.ended_ms) / 3_600_000;
  const head = ageH < 24 ? 'Last night' : `Night of ${new Date(l.night_ms).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}`;
  return `${head}: ${l.text}`;
}

// ---------------------------------------------------------------- the Setup card

/** Night training settings and state (real-car driving only). */
export function mlnightCard(): { el: HTMLElement; stop(): void } {
  const enabled = el('input') as HTMLInputElement;
  enabled.type = 'checkbox';
  const start = el('input', 'mln-time') as HTMLInputElement;
  start.type = 'time';
  const end = el('input', 'mln-time') as HTMLInputElement;
  end.type = 'time';
  const giveUp = el('input', 'mln-num') as HTMLInputElement;
  giveUp.type = 'number';
  giveUp.min = '1';
  giveUp.max = '20';
  const model = el('select', 'mld-sel mln-model');
  const state = el('div', 'mln-state off');
  const stats = el('div', 'mln-stats muted');
  const last = el('div', 'mln-last');
  const stopBtn = el('button', 'btn danger', 'Stop for tonight');
  const err = el('div', 'mln-err');
  const note = el('p', 'mld-note muted mln-here');
  const card = el('div', 'mld-card mln-card',
    el('h2', 'mld-h', 'Night training'),
    el('p', 'mld-note muted', 'While nobody uses the PC, laptrace starts AC by itself, lets the RL driver drive, and after every off-track, missed launch or lost telemetry restarts the session and drives again. AC models only (Hotlap start).'),
    el('label', 'mln-on', enabled, ' Train at night'),
    el('div', 'mld-row mln-row',
      el('label', 'mln-lab', 'From ', start), el('label', 'mln-lab', 'to ', end),
      el('label', 'mln-lab', 'give up after ', giveUp, ' failed restarts')),
    el('div', 'mld-row mln-row', el('label', 'mln-lab', 'Model ', model)),
    state, stats, last,
    el('div', 'mld-row', stopBtn),
    el('p', 'mld-note muted', 'It starts only inside the hours, with no game running that it did not start. It switches AC to the laptrace RL controls itself and puts yours back when the night ends. Any wheel or pedal input, Stop, or the game losing focus ends the night and quits its AC.'),
    note, err);

  let page: NightPage | null = null;
  let editing = false;
  let stopped = false;

  const render = () => {
    if (!page) return;
    const s = page.settings;
    if (!editing) {
      enabled.checked = s.enabled;
      start.value = s.start;
      end.value = s.end;
      giveUp.value = String(s.give_up_after);
      const opts = [['', `Newest AC model${page.plan && !s.model ? ` (${modelLabel(page.plan)})` : ''}`], ...page.models];
      model.replaceChildren(...opts.map(([v, l]) => {
        const o = el('option', '', l);
        o.value = v;
        return o;
      }));
      model.value = s.model ?? '';
    }
    const st = stateLine(page.night, s);
    state.textContent = st.text;
    state.className = `mln-state ${st.tone}`;
    const n = page.night;
    const bits: string[] = [];
    if (n.night_ms) bits.push(`tonight: ${n.episodes} episode${n.episodes === 1 ? '' : 's'}`);
    if (n.fails) bits.push(`${n.fails} failed restart${n.fails === 1 ? '' : 's'} in a row`);
    if (n.last_end) bits.push(`last: ${n.last_end}`);
    if (n.controls_switched) bits.push('AC controls: laptrace RL (yours come back when the night ends)');
    stats.textContent = bits.join(' · ');
    last.textContent = lastNightLine(page.last_night);
    last.className = `mln-last${page.last_night && page.last_night.started_ms == null ? ' warn' : ''}`;
    stopBtn.disabled = !s.enabled || (n.state === 'off' || (n.stopped_until_ms != null && n.state === 'waiting'));
    note.textContent = page.runs_here ? '' : 'This server does not run the loop (only the main laptrace server on port 8420 does).';
    if (!page.plan) note.textContent = 'No AC model yet: train one first.';
  };

  const load = async () => {
    const p = await getJson<NightPage>('/api/mlnight');
    if (stopped || !p) return;
    page = p;
    render();
  };

  const save = async () => {
    if (!page) return;
    const body: NightSettings = {
      enabled: enabled.checked,
      start: start.value || page.settings.start,
      end: end.value || page.settings.end,
      give_up_after: Number(giveUp.value) || page.settings.give_up_after,
      model: model.value || null,
    };
    const r = await send<NightPage>('/api/mlnight/settings', body, 'PUT');
    err.textContent = r.err ?? '';
    editing = false;
    if (r.json) {
      page = r.json;
      render();
    } else void load();
  };
  for (const i of [enabled, start, end, giveUp, model]) {
    i.addEventListener('focus', () => { editing = true; });
    i.addEventListener('change', () => void save());
  }
  stopBtn.addEventListener('click', async () => {
    const r = await send<NightPage>('/api/mlnight/stop');
    err.textContent = r.err ?? '';
    if (r.json) {
      page = r.json;
      render();
    }
  });

  void load();
  const t = setInterval(load, 3000);
  return {
    el: card,
    stop() {
      stopped = true;
      clearInterval(t);
    },
  };
}

// ---------------------------------------------------------------- the Runs tab

/** Episodes of the night loop: a distance-per-episode chart and a table. */
export function episodesCard(): { el: HTMLElement; stop(): void } {
  const line = el('div', 'mln-sum');
  const chartBox = el('div', 'mln-chart');
  const table = el('div', 'mln-table-wrap');
  const card = el('div', 'mld-card mln-card mln-episodes',
    el('h2', 'mld-h', 'Night training episodes'),
    el('p', 'mld-note muted', 'One row per episode: how far the policy drove before it ended, and why.'),
    line, chartBox, table);
  let eps: Episode[] = [];
  let key = '';
  let plot: uPlot | null = null;
  let stopped = false;

  const draw = () => {
    plot?.destroy();
    plot = null;
    chartBox.replaceChildren();
    if (eps.length < 1) return;
    const d = chartData(eps);
    const legend = el('div', 'mlrun-legend', el('span', 'mlrun-ct', 'Distance before the end, per episode'),
      ...[['failed', 'var(--loss)'], ['time up', 'var(--gain)'], ['stopped / no start', 'var(--muted)']].map(([l, c]) => {
        const k = el('span', 'mlrun-key', l);
        k.style.setProperty('--c', c);
        return k;
      }));
    const host = el('div', '');
    chartBox.append(legend, host);
    const css = getComputedStyle(document.documentElement);
    const c = (v: string, f: string) => css.getPropertyValue(v).trim() || f;
    const pts = (color: string) => ({ show: true, size: 8, fill: color, stroke: color });
    plot = new uPlot({
      width: Math.max(320, chartBox.clientWidth || 760),
      height: 200,
      legend: { show: false },
      scales: { x: { time: false, range: [0.5, Math.max(2, d.x.length) + 0.5] }, y: { range: (_u, _min, max) => [0, Math.max(100, max * 1.1)] } },
      axes: [
        { stroke: c('--muted', '#8b93a3'), grid: { stroke: c('--line', '#232a35') }, label: 'episode', labelSize: 18, size: 36, incrs: [1, 2, 5, 10, 20, 50, 100] },
        { stroke: c('--muted', '#8b93a3'), grid: { stroke: c('--line', '#232a35') }, size: 64, values: (_u, v) => v.map((m) => (m >= 1000 ? `${+(m / 1000).toFixed(1)} km` : `${Math.round(m)} m`)) },
      ],
      series: [
        {},
        { label: 'failed', stroke: 'transparent', points: pts(c('--loss', '#ff5c5c')), paths: () => null },
        { label: 'time up', stroke: 'transparent', points: pts(c('--gain', '#3ecf7a')), paths: () => null },
        { label: 'other', stroke: 'transparent', points: pts(c('--muted', '#8b93a3')), paths: () => null },
      ],
    }, [d.x, d.bad, d.ok, d.other] as uPlot.AlignedData, host);
  };

  const render = () => {
    line.textContent = summaryLine(eps);
    table.replaceChildren();
    if (!eps.length) {
      table.append(el('p', 'muted mlrun-small', 'Turn on Night training (Setup tab): each episode shows here.'));
    } else {
      const t = el('table', 'mlr-table mln-table');
      t.append(el('tr', '', ...['#', 'Started', 'Model', 'Length', 'Distance', 'Lap', 'Ended'].map((h) => el('th', '', h))));
      const now = new Date();
      eps.map((e, i) => [e, i] as const).reverse().slice(0, 100).forEach(([e, i]) => {
        const r = episodeRow(e, now);
        t.append(el('tr', `mln-row ${endTone(e.end)}`,
          el('td', 'mono', String(i + 1)), el('td', 'mono', r.when), el('td', 'mln-model-cell', r.model), el('td', 'mono', r.len),
          el('td', 'mono', r.dist), el('td', 'mono', r.lap), el('td', 'mln-end', r.end)));
      });
      table.append(t);
    }
    draw();
  };

  const load = async () => {
    const r = await getJson<{ episodes: Episode[] }>('/api/mlnight/episodes');
    if (stopped || !r) return;
    const k = JSON.stringify(r.episodes.map((e) => [e.id, e.ended_ms]));
    if (k === key) return;
    key = k;
    eps = r.episodes;
    render();
  };
  void load();
  const t = setInterval(load, 10_000);
  return {
    el: card,
    stop() {
      stopped = true;
      clearInterval(t);
      plot?.destroy();
    },
  };
}
