// Night training's progress bar (#357) on the ML driver page: where the cycle
// is (collecting → learning → A/B) and how long until its next result, plus a
// thin bar for the night's hours with now and the learning cycles marked.
// The server builds `night.progress` (crates/server/src/mlprogress.rs); the
// learning numbers are nightlearn.py's own (ml/laptrace_ml/nightprogress.py).

export type Phase = 'collecting' | 'learning' | 'ab';

export interface Progress {
  phase: Phase;
  text: string;
  stage: string | null;
  stages: string[];
  done: number | null;
  total: number | null;
  frac: number | null;
  eta_s: number | null;
  champion_m: number | null;
  candidate_m: number | null;
  gen: number | null;
  champion: number | null;
}

export const PHASES: { key: Phase; label: string }[] = [
  { key: 'collecting', label: 'Collecting' },
  { key: 'learning', label: 'Learning' },
  { key: 'ab', label: 'A/B in AC' },
];

export const STAGE_LABEL: Record<string, string> = {
  wait: 'wait',
  prepare: 'fit the car',
  eval_before: 'test',
  train: 'train',
  eval_after: 'test new',
};

/** "about 12 min left", "45 s left", "almost done"; '' when unknown. */
export function etaText(s: number | null | undefined): string {
  if (s == null || !Number.isFinite(s)) return '';
  if (s < 5) return 'almost done';
  if (s < 60) return `${Math.round(s)} s left`;
  const m = Math.round(s / 60);
  return m < 60 ? `about ${m} min left` : `about ${Math.floor(m / 60)} h ${String(m % 60).padStart(2, '0')} min left`;
}

function dist(m: number | null): string {
  if (m == null) return '–';
  return m >= 1000 ? `${(m / 1000).toFixed(2)} km` : `${Math.round(m)} m`;
}

/** What the bar shows: its text, the fill (0..1, null: no number), "42 %", the time left and a detail line. */
export function progressView(p: Progress): { text: string; frac: number | null; pct: string; eta: string; detail: string } {
  const frac = p.frac == null ? null : Math.min(1, Math.max(0, p.frac));
  let detail = '';
  if (p.phase === 'ab') {
    const champ = `gen ${p.champion ?? '?'} ${dist(p.champion_m)}`;
    detail = p.candidate_m == null ? `${champ} to beat` : `average so far: ${champ} vs gen ${p.gen ?? '?'} ${dist(p.candidate_m)}`;
  }
  return { text: p.text, frac, pct: frac == null ? '' : `${Math.floor(frac * 100)} %`, eta: etaText(p.eta_s), detail };
}

/** Learning's stages in order, the current one marked. */
export function stageSteps(p: Progress): { key: string; label: string; at: 'done' | 'now' | 'next' }[] {
  const i = p.stage ? p.stages.indexOf(p.stage) : -1;
  return p.stages.map((k, j) => ({ key: k, label: STAGE_LABEL[k] ?? k, at: i < 0 ? 'next' : j < i ? 'done' : j === i ? 'now' : 'next' }));
}

const hm = (s: string): number | null => {
  const m = /^(\d{1,2}):(\d{2})$/.exec(s.trim());
  return m ? Number(m[1]) * 60 + Number(m[2]) : null;
};

/** Tonight's training hours around `now` (start → end, over midnight when end ≤ start), or null outside them. */
export function nightWindow(start: string, end: string, now: Date): { start_ms: number; end_ms: number; frac: number } | null {
  const a = hm(start);
  const b = hm(end);
  if (a == null || b == null || a === b) return null;
  const mid = new Date(now);
  mid.setHours(0, 0, 0, 0);
  const at = (day: number, min: number) => {
    const d = new Date(mid);
    d.setDate(d.getDate() + day);
    d.setHours(Math.floor(min / 60), min % 60, 0, 0);
    return d.getTime();
  };
  const t = now.getTime();
  const cands = b > a ? [[at(0, a), at(0, b)]] : [[at(-1, a), at(0, b)], [at(0, a), at(1, b)]];
  for (const [s, e] of cands) {
    if (t >= s && t < e) return { start_ms: s, end_ms: e, frac: (t - s) / (e - s) };
  }
  return null;
}

/** Where tonight's learning cycles started on the night bar (0..1), from the generations' created_ms. */
export function windowMarks(w: { start_ms: number; end_ms: number }, created: number[]): number[] {
  return created.filter((t) => t >= w.start_ms && t <= w.end_ms).map((t) => (t - w.start_ms) / (w.end_ms - w.start_ms)).sort((x, y) => x - y);
}

// ---------------------------------------------------------------- the element

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

const hhmm = (ms: number) => {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
};

/** The phase bar and the night bar; empty when there is no progress to show. */
export function progressBox(p: Progress | null | undefined, start: string, end: string, created: number[], now = new Date()): Node[] {
  if (!p) return [];
  const v = progressView(p);
  const phases = el('div', 'mlp-phases', ...PHASES.map((x) => el('span', `mlp-phase${x.key === p.phase ? ' now' : ''}`, x.label)));
  const fill = el('div', 'mlp-fill');
  if (v.frac != null) fill.style.width = `${(v.frac * 100).toFixed(1)}%`;
  const bar = el('div', `mlp-bar ${p.phase}${v.frac == null ? ' none' : ''}`, fill);
  bar.setAttribute('role', 'progressbar');
  if (v.frac != null) bar.setAttribute('aria-valuenow', String(Math.round(v.frac * 100)));
  const head = el('div', 'mlp-head', el('span', 'mlp-text', v.text), el('span', 'mlp-nums', [v.pct, v.eta].filter(Boolean).join(' · ')));
  const out: Node[] = [phases, head, bar];
  if (p.phase === 'learning' && p.stages.length) {
    out.push(el('div', 'mlp-stages', ...stageSteps(p).map((s) => el('span', `mlp-stage ${s.at}`, s.label))));
  }
  if (v.detail) out.push(el('div', 'mlp-detail', v.detail));
  const w = nightWindow(start, end, now);
  if (w) {
    const night = el('div', 'mlp-night');
    for (const f of windowMarks(w, created)) {
      const m = el('span', 'mlp-learnt');
      m.style.left = `${(f * 100).toFixed(2)}%`;
      night.append(m);
    }
    const done = el('div', 'mlp-night-fill');
    done.style.width = `${(w.frac * 100).toFixed(2)}%`;
    const now_ = el('span', `mlp-now ${p.phase}`);
    now_.style.left = `${(w.frac * 100).toFixed(2)}%`;
    now_.title = `${hhmm(now.getTime())}: ${PHASES.find((x) => x.key === p.phase)?.label ?? p.phase}`;
    night.prepend(done);
    night.append(now_);
    out.push(el('div', 'mlp-night-row', el('span', 'mlp-hour', hhmm(w.start_ms)), night, el('span', 'mlp-hour', hhmm(w.end_ms))));
  }
  return [el('div', 'mlp', ...out)];
}
