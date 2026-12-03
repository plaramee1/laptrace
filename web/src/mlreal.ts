// RL driver page, learning panel (#98): what ml/laptrace_ml/realtrain.py is
// doing between and during runs — runs so far, each policy version's real lap
// times, the last stop, and the "keep training" switch. Polls GET /api/mlreal
// (crates/server/src/mlreal.rs); realtrain posts its state there.

import './mlreal.css';

export interface VersionRow {
  v: string;
  parent: string | null;
  made: 'base' | 'trained' | string;
  status: 'best' | 'candidate' | 'rejected' | 'retired' | 'new' | string;
  sim_lap_s: number | null;
  verdict: string | null;
  lap_s: number | null;
  laps: number[];
  pace: number | null;
  runs: number;
  incidents: number;
  metres: number;
}

export interface RunRow {
  n: number;
  v: string;
  at: string;
  reason: string;
  incident: boolean;
  seconds: number;
  metres: number;
  laps: number[];
  pace: number | null;
}

export interface RealStatus {
  combo: string;
  dir: string;
  state: 'starting' | 'ready' | 'driving' | 'training' | 'stopped' | string;
  detail: string;
  driving: string | null;
  run_count: number;
  best: string | null;
  candidate: string | null;
  last_stop: { reason: string; run: number; v: string; at: string } | null;
  versions: VersionRow[];
  runs: RunRow[];
  updated_at: string;
}

export interface RlLap {
  id: number;
  track: string;
  car: string;
  lap_ms: number;
  valid: boolean;
  kind: string;
  recorded_at: number;
  version: string | null;
}

export interface RealView {
  status: RealStatus | null;
  status_age_ms: number | null;
  keep_training: boolean;
  laps: RlLap[];
}

/** realtrain posts every 2 s while it runs. */
export const STALE_MS = 10_000;
const POLL_MS = 1000;

export function fmtLap(s: number | null | undefined): string {
  if (s == null || !isFinite(s)) return '–';
  const m = Math.floor(s / 60);
  const r = s - m * 60;
  return m > 0 ? `${m}:${r.toFixed(3).padStart(6, '0')}` : r.toFixed(3);
}

/** The panel's top line: what realtrain is doing, or that it is not running. */
export function stateLine(v: RealView): { text: string; tone: 'idle' | 'ready' | 'driving' | 'training' } {
  const s = v.status;
  if (!s) return { text: 'Learning loop not running. Start realtrain on the game PC (docs/ml-driver-realtrain.md).', tone: 'idle' };
  if (s.state !== 'stopped' && (v.status_age_ms ?? 0) > STALE_MS) return { text: 'Learning loop not answering (realtrain stopped?).', tone: 'idle' };
  if (s.state === 'training') return { text: s.detail || 'Training a new policy…', tone: 'training' };
  if (s.state === 'driving') return { text: s.detail || 'Driving', tone: 'driving' };
  if (s.state === 'ready') return { text: s.detail || 'Ready: put the car on track, then Arm.', tone: 'ready' };
  return { text: s.detail || s.state, tone: 'idle' };
}

export const STATUS_TEXT: Record<string, string> = {
  best: 'best',
  candidate: 'on trial',
  rejected: 'drove worse',
  retired: 'replaced',
  new: '',
};

/** Real lap times of a version from the server's own records (its laps tagged with the version), then realtrain's line laps. */
export function realLaps(ver: VersionRow, laps: RlLap[]): string {
  const recorded = laps.filter((l) => l.version === ver.v && l.valid && l.kind === 'timed').map((l) => l.lap_ms / 1000);
  const all = recorded.length ? recorded : ver.laps;
  if (!all.length) return '–';
  const sorted = [...all].sort((a, b) => a - b);
  return sorted.slice(0, 3).map(fmtLap).join(', ') + (sorted.length > 3 ? ` (+${sorted.length - 3})` : '');
}

export function paceText(p: number | null): string {
  if (p == null) return '–';
  const pct = (p - 1) * 100;
  return `${pct >= 0 ? '+' : ''}${pct.toFixed(1)} %`;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

async function getView(): Promise<RealView | null> {
  try {
    const r = await fetch('/api/mlreal');
    return r.ok ? ((await r.json()) as RealView) : null;
  } catch {
    return null;
  }
}

function versionsTable(v: RealView): HTMLElement {
  const s = v.status!;
  const head = el('tr', '', ...['Policy', '', 'Real laps', 'Pace vs your best', 'Runs', 'Sim lap', 'Verdict'].map((h) => el('th', '', h)));
  const rows = [...s.versions].reverse().map((x) => {
    const tag = STATUS_TEXT[x.status] ?? x.status;
    return el('tr', `mlr-v ${x.status}`,
      el('td', 'mono', x.v + (x.parent ? ` ← ${x.parent}` : '')),
      el('td', '', tag ? el('span', `mlr-chip ${x.status}`, tag) : ''),
      el('td', 'mono', realLaps(x, v.laps)),
      el('td', 'mono', paceText(x.pace)),
      el('td', 'mono', `${x.runs}${x.incidents ? ` (${x.incidents} off)` : ''}`),
      el('td', 'mono', fmtLap(x.sim_lap_s)),
      el('td', 'mlr-verdict', x.verdict ?? ''),
    );
  });
  return el('table', 'mlr-table', el('thead', '', head), el('tbody', '', ...rows));
}

function runsList(s: RealStatus): HTMLElement {
  const rows = [...s.runs].reverse().slice(0, 8).map((r) =>
    el('tr', r.incident ? 'mlr-run incident' : 'mlr-run',
      el('td', 'mono', `#${r.n}`),
      el('td', 'mono', r.v),
      el('td', 'mono', `${Math.round(r.seconds)} s · ${Math.round(r.metres)} m`),
      el('td', 'mono', r.laps.length ? r.laps.map(fmtLap).join(', ') : '–'),
      el('td', '', r.reason),
    ));
  return el('table', 'mlr-table mlr-runs', el('tbody', '', ...rows));
}

/** The learning panel, appended under the arm switch on the RL driver page. */
export function mlrealPanel(): { el: HTMLElement; stop: () => void } {
  const big = el('div', 'mlr-state idle', '…');
  const keep = el('input', 'mlr-keep') as HTMLInputElement;
  keep.type = 'checkbox';
  const keepLabel = el('label', 'mlr-keep-label', keep, ' Keep training between runs');
  const facts = el('div', 'mlr-facts');
  const body = el('div', 'mlr-body');
  const root = el('section', 'mlr-panel', el('div', 'mlr-head', el('h2', '', 'Learning from real laps'), keepLabel), big, facts, body);

  let stopped = false;
  let sending = false;
  const render = (v: RealView | null) => {
    if (!v) {
      big.textContent = 'Server not answering';
      big.className = 'mlr-state idle';
      return;
    }
    if (!sending) keep.checked = v.keep_training;
    const st = stateLine(v);
    big.textContent = st.text;
    big.className = `mlr-state ${st.tone}`;
    const s = v.status;
    if (!s) {
      facts.replaceChildren();
      body.replaceChildren();
      return;
    }
    const best = s.versions.find((x) => x.v === s.best);
    facts.replaceChildren(
      el('span', '', 'Runs ', el('b', '', String(s.run_count))),
      el('span', '', 'Best ', el('b', '', s.best ?? '–'), best?.lap_s != null ? ` · ${fmtLap(best.lap_s)}` : ''),
      el('span', '', 'Last stop ', el('b', '', s.last_stop ? `#${s.last_stop.run} ${s.last_stop.v}: ${s.last_stop.reason}` : '–')),
    );
    body.replaceChildren(versionsTable(v), el('h3', '', 'Recent runs'), runsList(s));
  };
  const poll = async () => {
    const v = await getView();
    if (!stopped) render(v);
  };
  keep.addEventListener('change', async () => {
    sending = true;
    await fetch('/api/mlreal/keep', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ on: keep.checked }) }).catch(() => null);
    sending = false;
    void poll();
  });
  void poll();
  const t = setInterval(poll, POLL_MS);
  return {
    el: root,
    stop: () => {
      stopped = true;
      clearInterval(t);
    },
  };
}
