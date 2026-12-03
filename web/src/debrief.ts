// Session debrief (#16): the findings this page already computed go to the
// server, which asks the local model on the game PC for three things to work on.
// The numbers the model was given are shown beside what it wrote.

import './debrief.css';
import { pretty, type SessionDetail } from './api';
import { coach, type Corner } from './coach';
import { delta, type Resampled } from './compare';
import type { CornerStat } from './sessions';

export interface CornerFinding {
  n: number;
  name: string | null;
  best_s: number;
  avg_s: number;
  std_s: number;
  spread_cost_s: number;
  brake_spread_m: number | null;
  min_speed_avg: number;
  min_speed_spread: number;
  slow_by_s: number | null;
  verdict: CornerStat['verdict'];
}

export interface TipFinding {
  n: number;
  name: string | null;
  loss_s: number;
  text: string;
}

export interface Findings {
  track: string;
  car: string;
  valid_laps: number;
  lap_count: number;
  best_ms: number | null;
  avg_ms: number | null;
  std_ms: number | null;
  personal_best_ms: number | null;
  reference: string;
  corners: CornerFinding[];
  tips: TipFinding[];
}

export interface Fact { id: string; text: string }

export interface Debrief {
  model: string;
  /** When it was saved with its session (unix ms). */
  saved_ms?: number | null;
  facts: Fact[];
  text: string | null;
  unverified: string[];
  elapsed_ms: number;
  error: 'not_running' | 'timeout' | 'ollama' | null;
  message: string | null;
}

/** What the debrief panel needs from the corner-by-corner section. */
export interface DebriefInput {
  d: SessionDetail;
  stats: CornerStat[];
  /** Session's best lap and the other valid laps, resampled on one grid. */
  best: Resampled;
  laps: Resampled[];
  lapMs: number[];
  /** What "slow" was called against, or null when the session holds the PB. */
  ref: Resampled | null;
  refName: string;
}

/**
 * The laps the coach compares: against the reference when there is one,
 * otherwise the session's most typical lap (closest to the median time)
 * against the session's best.
 */
export function tipPair(input: Pick<DebriefInput, 'best' | 'laps' | 'lapMs' | 'ref' | 'refName'>): { ref: Resampled; you: Resampled; refName: string } | null {
  if (input.ref) return { ref: input.ref, you: input.best, refName: input.refName };
  const others = input.laps.map((l, i) => [l, input.lapMs[i]] as const).filter(([l]) => l !== input.best);
  if (others.length === 0) return null;
  const times = others.map(([, ms]) => ms).sort((a, b) => a - b);
  const med = times[(times.length - 1) >> 1];
  const typical = others.reduce((a, b) => (Math.abs(b[1] - med) < Math.abs(a[1] - med) ? b : a))[0];
  return { ref: input.best, you: typical, refName: 'your best lap of this session' };
}

/** Top tip of each corner that loses time, costliest first. */
export function tipsFrom(corners: Corner[], limit = 8): TipFinding[] {
  return corners
    .filter((c) => c.lossS > 0 && c.tips.length > 0)
    .sort((a, b) => b.lossS - a.lossS)
    .slice(0, limit)
    .map((c) => ({ n: c.n, name: c.name ?? null, loss_s: round(c.lossS, 3), text: c.tips[0] }));
}

const round = (v: number, k: number) => Math.round(v * 10 ** k) / 10 ** k;

export function buildFindings(d: SessionDetail, stats: CornerStat[], tips: TipFinding[], reference: string): Findings {
  return {
    track: pretty(d.track) + (d.layout ? ` ${pretty(d.layout)}` : ''),
    car: pretty(d.car),
    valid_laps: d.valid_laps,
    lap_count: d.lap_count,
    best_ms: d.best_ms,
    avg_ms: d.avg_ms,
    std_ms: d.std_ms,
    personal_best_ms: d.personal_best_ms != null && d.personal_best_id !== d.best_lap_id ? d.personal_best_ms : null,
    reference,
    corners: stats.map((s) => ({
      n: s.n,
      name: null,
      best_s: round(s.best, 3),
      avg_s: round(s.avg, 3),
      std_s: round(s.std, 3),
      spread_cost_s: round(s.spreadCost, 3),
      brake_spread_m: s.brakeSpreadM != null ? round(s.brakeSpreadM, 1) : null,
      min_speed_avg: round(s.minSpeedAvg, 1),
      min_speed_spread: round(s.minSpeedSpread, 2),
      slow_by_s: s.slowBy != null ? round(s.slowBy, 3) : null,
      verdict: s.verdict,
    })),
    tips,
  };
}

/** The reply split into lines, each with its text and the fact ids it cites. */
export function citeLines(text: string): Array<{ text: string; cites: string[] }> {
  return text
    .split('\n')
    .map((l) => l.trim())
    .filter((l) => l.length > 0)
    .map((l) => {
      const cites: string[] = [];
      const clean = l.replace(/\s*\[((?:F\d+\s*,?\s*)+)\]/g, (_, ids: string) => {
        for (const id of ids.split(/[\s,]+/).filter(Boolean)) if (!cites.includes(id)) cites.push(id);
        return '';
      });
      return { text: clean.replace(/\*\*/g, '').trim(), cites };
    });
}

export async function requestDebrief(f: Findings, session?: number): Promise<Debrief> {
  const r = await fetch(session != null ? `/api/debrief?session=${session}` : '/api/debrief', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(f) });
  try {
    return (await r.json()) as Debrief;
  } catch {
    throw new Error(`HTTP ${r.status}`);
  }
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function render(box: HTMLElement, r: Debrief) {
  const factList = el('ol', { class: 'db-facts' });
  const items = new Map<string, HTMLElement>();
  for (const f of r.facts) {
    const li = el('li', {}, el('span', { class: 'db-id' }, f.id), ' ', f.text);
    items.set(f.id, li);
    factList.append(li);
  }
  const highlight = (ids: string[], on: boolean) => ids.forEach((id) => items.get(id)?.classList.toggle('hl', on));
  const left = el('div', { class: 'db-text' });
  if (r.text) {
    const lines = el('div', { class: 'db-lines' });
    for (const l of citeLines(r.text)) {
      const p = el('p', {}, l.text, ...l.cites.map((id) => el('span', { class: 'db-id' }, id)));
      p.onmouseenter = () => highlight(l.cites, true);
      p.onmouseleave = () => highlight(l.cites, false);
      lines.append(p);
    }
    left.append(lines);
    if (r.unverified.length)
      left.append(el('p', { class: 'db-warn' }, `Numbers not in the list it was given: ${r.unverified.join(', ')}. Treat them as made up.`));
    const when = r.saved_ms ? `saved ${new Date(r.saved_ms).toLocaleString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })} · ` : '';
    left.append(el('p', { class: 'muted hint' }, `${when}${r.model} · ${(r.elapsed_ms / 1000).toFixed(1)} s · on the game PC, nothing leaves the house. Hover a point to see the numbers it rests on.`));
  } else {
    left.append(el('p', { class: 'error' }, r.message ?? 'No answer.'));
  }
  box.replaceChildren(el('div', { class: 'db-grid' }, left,
    el('div', { class: 'db-side' }, el('div', { class: 'muted' }, 'Numbers it was given'), factList)));
}

/** The Debrief section; `update` hands it the latest corner-by-corner results. */
export function debriefSection(session?: number): { section: HTMLElement; update: (input: DebriefInput | null) => void } {
  let input: DebriefInput | null = null;
  const button = el('button', { disabled: '' }, 'Debrief') as HTMLButtonElement;
  const box = el('div', {}, el('p', { class: 'muted' }, 'Three things to work on, written by the local model on the game PC from the numbers above.'));
  // A debrief written before is saved with the session: show it, and offer a redo.
  if (session != null) {
    void fetch(`/api/debrief/${session}`).then((r) => (r.ok ? (r.json() as Promise<Debrief>) : null)).then((saved) => {
      if (!saved) return;
      render(box, saved);
      button.textContent = 'Redo';
    }).catch(() => {});
  }
  button.onclick = async () => {
    if (!input) return;
    button.disabled = true;
    box.replaceChildren(el('p', { class: 'muted' }, 'Asking the local model… (the first time it loads, this can take a minute)'));
    try {
      const pair = tipPair(input);
      const tips = pair ? tipsFrom(coach(pair.ref, pair.you, delta(pair.ref, pair.you))) : [];
      const r = await requestDebrief(buildFindings(input.d, input.stats, tips, pair?.refName ?? input.refName), session);
      render(box, r);
      if (r.text && session != null) button.textContent = 'Redo';
    } catch (e) {
      box.replaceChildren(el('p', { class: 'error' }, `Could not reach the laptrace server: ${e}`));
    } finally {
      button.disabled = false;
    }
  };
  const section = el('section', { class: 'combo debrief' }, el('div', { class: 'cc-head' }, el('h2', {}, 'Debrief'), button), box);
  return {
    section,
    update: (i) => {
      input = i;
      button.disabled = i == null;
    },
  };
}
