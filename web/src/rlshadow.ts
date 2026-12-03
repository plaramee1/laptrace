// RL driver shadow mode (#241): the policy runs on your driving with no pad at
// all and logs its steer/gas/brake next to yours (ml/laptrace_ml/shadow.py).
// The server compares them per corner (crates/server/src/rlshadow.rs):
//   GET  /api/rlshadow              runs, and the shadow process
//   GET  /api/rlshadow/runs/{id}    per corner over the run's laps, per lap, sanity
//   GET  /api/rlshadow/lap/{lapId}  one stored lap's shadow (the compare page)
//   POST /api/rlshadow/start|stop   `shadow live` on the game being driven
// Page: #/rl-shadow[/<run id>]. Panel: rlShadowPanel on the compare page.

import './rlshadow.css';
import { pageHead } from './pagehead';
import { shadowCoachCard } from './shadowcoach';

export interface ShadowCorner {
  n: number;
  dir: string;
  apex_m: number;
  from_m: number;
  to_m: number;
  laps: number;
  you_brake_m: number | null;
  rl_brake_m: number | null;
  brake_m: number | null;
  you_brake_max: number;
  rl_brake_max: number;
  you_full_m: number | null;
  rl_full_m: number | null;
  throttle_m: number | null;
  you_steer: number;
  rl_steer: number;
  items: string[];
  text: string;
}

export interface Sanity {
  frames: number;
  missing: number;
  steer_min: number;
  steer_max: number;
  steer_step_max: number;
  full_lock: number;
  both_pedals: number;
  same_side: number | null;
  steer_corr: number | null;
  brakes_with_you: number | null;
  gas_with_you: number | null;
  problems: string[];
  ok: boolean;
}

export interface ShadowSummary {
  id: string;
  mode: string;
  game: string;
  track: string;
  layout: string;
  car: string;
  combo: string;
  model: string;
  started: number;
  laps: number;
  frames: number;
  reason: string | null;
}

export interface LapView {
  lap: number;
  lap_id: number | null;
  lap_ms: number | null;
  frames: number;
  corners: ShadowCorner[];
}

export interface ShadowReport {
  summary: ShadowSummary;
  sanity: Sanity;
  track_m: number;
  corner_source: string;
  corners: ShadowCorner[];
  laps: LapView[];
}

export interface ShadowList {
  dir: string;
  proc: { running: boolean; pid: number | null; exit: string | null; lines: string[] };
  runs: ShadowSummary[];
}

// ---------------------------------------------------------------- words

/** "+15 m" (RL later / more), "−20 m", or "—". */
export function signed(v: number | null, unit = 'm'): string {
  if (v == null) return '—';
  const r = Math.round(v);
  return `${r > 0 ? '+' : r < 0 ? '−' : '±'}${Math.abs(r)} ${unit}`;
}

/** A brake point or full-throttle point: "112 m" / "none". */
export function at(v: number | null): string {
  return v == null ? 'none' : `${Math.round(v)} m`;
}

const pct = (v: number | null) => (v == null ? '—' : `${Math.round(v * 100)} %`);

/** The sanity verdict in one line. */
export function sanityLine(s: Sanity): { text: string; ok: boolean } {
  if (s.ok) return { text: `Commands look sane over ${s.frames} frames: steers your way ${pct(s.same_side)} of the time, never gas and brake together.`, ok: true };
  return { text: `Not ready for the real car: ${s.problems.join('; ')}.`, ok: false };
}

/** The model's run folder and file: ".../2026-12-02/work/rl/x.rl.pt" → "2026-12-02". */
export function modelLabel(path: string): string {
  const parts = path.split('/');
  const i = parts.findIndex((p) => /^\d{4}-\d{2}-\d{2}/.test(p));
  return i >= 0 ? parts[i] : parts[parts.length - 1] ?? path;
}

export function runTitle(r: ShadowSummary): string {
  const where = [r.track, r.layout].filter(Boolean).join(' ');
  return `${where} · ${r.car}`;
}

export function whenText(unix: number, now = new Date()): string {
  const d = new Date(unix * 1000);
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return d.toDateString() === now.toDateString() ? `today ${time}` : `${d.toLocaleDateString([], { month: 'short', day: 'numeric' })} ${time}`;
}

/** Corners that differ, first; then the ones where it does what you do. */
export function ranked(cs: ShadowCorner[]): ShadowCorner[] {
  return [...cs].sort((a, b) => b.items.length - a.items.length || a.n - b.n);
}

// ---------------------------------------------------------------- DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function cornerTable(cs: ShadowCorner[], onPick?: (c: ShadowCorner) => void): HTMLElement {
  const head = el('tr', {}, ...['Corner', 'Brake: you', 'RL', 'Δ', 'Full gas: you', 'RL', 'Δ', 'Steer: you', 'RL', 'What it does differently'].map((h) => el('th', {}, h)));
  const rows = cs.map((c) => {
    const tr = el('tr', { class: c.items.length ? 'rs-diff' : 'rs-same' },
      el('td', {}, `T${c.n}${c.dir ? ` ${c.dir}` : ''}`),
      el('td', { class: 'num' }, at(c.you_brake_m)),
      el('td', { class: 'num' }, at(c.rl_brake_m)),
      el('td', { class: 'num' }, signed(c.brake_m)),
      el('td', { class: 'num' }, at(c.you_full_m)),
      el('td', { class: 'num' }, at(c.rl_full_m)),
      el('td', { class: 'num' }, signed(c.throttle_m)),
      el('td', { class: 'num' }, c.you_steer.toFixed(2)),
      el('td', { class: 'num' }, c.rl_steer.toFixed(2)),
      el('td', {}, c.items.length ? c.items.join(', ') : 'same as you'),
    );
    if (onPick) {
      tr.onclick = () => onPick(c);
      tr.title = 'Zoom the charts to this corner';
    }
    return tr;
  });
  return el('table', { class: 'rs-table' }, el('thead', {}, head), el('tbody', {}, ...rows));
}

function sanityCard(s: Sanity): HTMLElement {
  const l = sanityLine(s);
  return el('div', { class: `rs-sanity ${l.ok ? 'ok' : 'bad'}` },
    el('strong', {}, l.ok ? 'Sane' : 'Not sane'), ' ', l.text,
    el('div', { class: 'muted rs-stats' },
      `steer ${s.steer_min.toFixed(2)} to ${s.steer_max.toFixed(2)} · biggest step ${s.steer_step_max.toFixed(2)} per frame · `
      + `brakes when you brake ${pct(s.brakes_with_you)} · on the gas when you are flat ${pct(s.gas_with_you)} · steer correlation ${s.steer_corr == null ? '—' : s.steer_corr.toFixed(2)}`),
  );
}

const NOTE = 'Brake and full-gas points are metres into the corner\'s zone and after its apex; Δ is the RL minus you (+ = later). Steer is the mean wheel from turn-in to the apex (more = a tighter line). The RL never drives here: no pad exists, it only says what it would do from where you are.';

function reportView(r: ShadowReport): HTMLElement {
  const box = el('div', { class: 'rs-report' });
  const s = r.summary;
  box.append(
    el('h2', {}, `${runTitle(s)} — ${s.mode === 'live' ? 'live' : 'replayed laps'}`),
    el('p', { class: 'muted' }, `${whenText(s.started)} · model ${modelLabel(s.model)} · ${s.laps} laps · ${s.frames} frames${s.reason ? ` · ${s.reason}` : ' · running'}`),
    sanityCard(r.sanity),
  );
  if (!r.corners.length) {
    box.append(el('p', { class: 'muted' }, r.laps.length ? 'No corner was covered by a whole lap (or no corner list for this track yet).' : 'No finished lap yet.'));
    return box;
  }
  box.append(el('h3', {}, `Per corner, over ${r.laps.length} laps (median)`), cornerTable(ranked(r.corners)), el('p', { class: 'muted hint' }, NOTE));
  for (const l of r.laps) {
    const label = l.lap_id != null ? `Lap ${l.lap_id}` : `Lap ${l.lap + 1}`;
    const d = el('details', { class: 'rs-lap' },
      el('summary', {}, `${label} · ${l.corners.filter((c) => c.items.length).length} of ${l.corners.length} corners differ`),
      cornerTable(l.corners));
    if (l.lap_id != null) d.append(el('a', { href: `#/compare/${l.lap_id}/${l.lap_id}` }, 'Open this lap →'));
    box.append(d);
  }
  return box;
}

async function getJson<T>(url: string): Promise<T | null> {
  const r = await fetch(url).catch(() => null);
  return r && r.ok ? ((await r.json()) as T) : null;
}

/** #/rl-shadow[/<id>] */
export function showRlShadow(app: HTMLElement): () => void {
  const m = location.hash.match(/^#\/rl-shadow\/([A-Za-z0-9_-]+)/);
  let picked = m?.[1] ?? null;
  const btn = el('button', { class: 'btn' }, 'Start shadow') as HTMLButtonElement;
  const status = el('div', { class: 'rs-proc muted' });
  const list = el('ul', { class: 'rs-runs' });
  const detail = el('div', {});
  const head = pageHead({
    title: 'RL shadow',
    crumbs: [{ label: 'RL driver', href: '#/ml-driver' }, { label: 'Shadow' }],
    sub: 'What the RL driver would have done while you drive. Nothing is sent to the game.',
    actions: [btn],
  });
  app.replaceChildren(el('section', { class: 'rlshadow' }, head, status, shadowCoachCard(), el('div', { class: 'rs-grid' }, el('div', {}, el('h3', {}, 'Runs'), list), detail)));
  let running = false;
  let shown = '';
  btn.onclick = async () => {
    btn.disabled = true;
    const r = await fetch(`/api/rlshadow/${running ? 'stop' : 'start'}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{}' }).catch(() => null);
    if (r && !r.ok) status.textContent = await r.text();
    btn.disabled = false;
    void refresh();
  };
  const load = async (id: string) => {
    const r = await getJson<ShadowReport>(`/api/rlshadow/runs/${id}`);
    detail.replaceChildren(r ? reportView(r) : el('p', { class: 'muted' }, 'Run not found.'));
  };
  const refresh = async () => {
    const v = await getJson<ShadowList>('/api/rlshadow');
    if (!v) return;
    running = v.proc.running;
    btn.textContent = running ? 'Stop shadow' : 'Start shadow';
    status.textContent = running
      ? `Shadow running (pid ${v.proc.pid}): ${v.proc.lines[v.proc.lines.length - 1] ?? ''}`
      : v.proc.exit ? `Last shadow ${v.proc.exit}: ${v.proc.lines[v.proc.lines.length - 1] ?? ''}` : 'Start it with a session running: it uses the newest finished model for the game, track and car.';
    list.replaceChildren(...(v.runs.length ? v.runs.map((r) => {
      const a = el('a', { href: `#/rl-shadow/${r.id}`, class: r.id === picked ? 'on' : '' },
        el('span', {}, runTitle(r)), el('span', { class: 'muted' }, ` ${whenText(r.started)} · ${r.mode} · ${r.laps} laps`));
      a.onclick = (e) => { e.preventDefault(); picked = r.id; history.replaceState(null, '', `#/rl-shadow/${r.id}`); shown = ''; void refresh(); };
      return el('li', {}, a);
    }) : [el('li', { class: 'muted' }, 'No shadow runs yet.')]));
    picked ??= v.runs[0]?.id ?? null;
    const live = v.runs.find((r) => r.id === picked && r.reason == null);
    if (picked && (picked !== shown || live)) {
      shown = picked;
      await load(picked);
    }
  };
  void refresh();
  const timer = window.setInterval(() => void refresh(), 3000);
  return () => window.clearInterval(timer);
}

/** The compare page: what the RL would have done on this lap, if a shadow ran on it. */
export function rlShadowPanel(lapId: number, zoomTo: (from: number, to: number) => void): HTMLElement {
  const section = el('section', { class: 'setup rlshadow-panel' });
  void getJson<{ run: ShadowSummary; lap: LapView; sanity: Sanity } | null>(`/api/rlshadow/lap/${lapId}`).then((v) => {
    if (!v || !v.lap.corners.length) return;
    const diff = ranked(v.lap.corners).filter((c) => c.items.length);
    section.append(
      el('div', { class: 'rl-head' },
        el('h3', {}, 'RL shadow on this lap'),
        el('span', { class: 'muted' }, `model ${modelLabel(v.run.model)} · ${sanityLine(v.sanity).ok ? 'commands sane' : 'commands not sane'}`),
        el('a', { href: `#/rl-shadow/${v.run.id}` }, 'Whole run →')),
      diff.length
        ? el('ol', { class: 'rs-tips' }, ...diff.map((c) => { const li = el('li', { title: 'Zoom the charts to this corner' }, c.text); li.onclick = () => zoomTo(c.from_m, c.to_m); return li; }))
        : el('p', { class: 'muted' }, 'It would have done what you did in every corner.'),
    );
  });
  return section;
}
