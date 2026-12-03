// RL driver: one-button demo lap (#220), on the Drive tab.
// "Watch the RL driver lap <combo>" asks the server (rldemo.rs) to chain:
// EVO launch + auto-start to the pits (skipped when the combo is already live
// in the pits), the RL driver from the pits for N laps, stop, then the replay
// of its lap against the player's best (compare page, playing). Each phase shows
// here with a Cancel; the server refuses (and says why) when the combo has no
// model, no pit-exit path, no lap of the player's, or the game is in the wrong state.

import './rldemo.css';
import { acDemoLabel } from './acrl'; // AC: Hotlap start (#281)

export type Phase = 'launch' | 'drive' | 'stop' | 'replay';
export type Outcome = 'done' | 'cancelled' | 'failed';

export interface DemoView {
  id: number;
  combo: string;
  model: string;
  laps: number;
  started_ms: number;
  phase: Phase;
  launch_skipped: boolean;
  doing: string;
  laps_done: number;
  outcome: Outcome | null;
  reason: string | null;
  best_lap: number | null;
  rl_lap: number | null;
  replay: string | null;
}

export interface DemoPage {
  demo: DemoView | null;
  combo: string | null;
  refused: string | null;
  max_laps: number;
}

const ORDER: Phase[] = ['launch', 'drive', 'stop', 'replay'];
const POLL_MS = 500;

/** The button's words: the combo without its game prefix. */
export function buttonLabel(combo: string | null): string {
  if (!combo) return 'Watch the RL driver lap';
  return `Watch the RL driver lap ${combo.replace(/^(evo|ac|acc)-/, '')}`;
}

export function phaseLabel(p: Phase, v: Pick<DemoView, 'laps' | 'launch_skipped'> & { combo?: string }): string {
  const ac = acDemoLabel(p, v);
  if (ac) return ac;
  switch (p) {
    case 'launch': return v.launch_skipped ? 'Already in the pits' : 'Start EVO, to the pits';
    case 'drive': return `Drive out, ${v.laps} lap${v.laps > 1 ? 's' : ''}`;
    case 'stop': return 'Stop';
    case 'replay': return 'Replay vs your best';
  }
}

export type ChipState = 'done' | 'now' | 'next' | 'skipped' | 'failed';

/** One chip per phase: done, now, to come; where it ended, failed or cancelled. */
export function chips(v: DemoView): { phase: Phase; label: string; state: ChipState }[] {
  const at = ORDER.indexOf(v.phase);
  return ORDER.map((p, i) => {
    let state: ChipState = i < at ? 'done' : i === at ? 'now' : 'next';
    if (p === 'launch' && v.launch_skipped) state = 'skipped';
    else if (i === at && v.outcome === 'done') state = 'done';
    else if (i === at && v.outcome) state = 'failed';
    return { phase: p, label: phaseLabel(p, v), state };
  });
}

/** The line under the chips. */
export function statusLine(v: DemoView): { text: string; tone: 'run' | 'ok' | 'warn' | 'bad' } {
  if (!v.outcome) return { text: v.doing || 'Starting…', tone: 'run' };
  if (v.outcome === 'cancelled') return { text: v.reason ?? 'Cancelled.', tone: 'warn' };
  if (v.outcome === 'failed') return { text: v.reason ?? 'Stopped.', tone: 'bad' };
  const laps = `${v.laps_done} of ${v.laps} lap${v.laps > 1 ? 's' : ''}`;
  return v.reason ? { text: `${v.reason} (${laps}).`, tone: 'warn' } : { text: `Done: ${laps}.`, tone: 'ok' };
}

/** Open the replay by itself only for a run this page watched finish. */
export function shouldOpen(prev: DemoView | null, next: DemoView | null): boolean {
  return !!(prev && next && prev.id === next.id && !prev.outcome && next.outcome === 'done' && next.replay);
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

async function post(url: string, body?: unknown): Promise<string | null> {
  try {
    const r = await fetch(url, {
      method: 'POST',
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    return r.ok ? null : (await r.text()) || `HTTP ${r.status}`;
  } catch (e) {
    return String(e);
  }
}

/** The card. `model()` is the Drive tab's picked model path. */
export function rldemoPanel(model: () => string | null): { el: HTMLElement; stop: () => void } {
  const btn = el('button', 'btn rld-go', buttonLabel(null));
  const laps = el('select', 'mld-sel rld-laps');
  const refused = el('div', 'rld-refused muted');
  const chipRow = el('div', 'rld-chips');
  const status = el('div', 'rld-status');
  const cancel = el('button', 'btn danger rld-cancel', 'Cancel');
  const replay = el('a', 'btn ghost rld-replay', 'Open the replay');
  const err = el('div', 'rld-err');
  const root = el('div', 'mld-card rld',
    el('h2', 'mld-h', 'Demo lap'),
    el('p', 'mld-note muted', 'One button: EVO starts and auto-start puts the car in the pits (or the combo is already live in the pits), the RL driver drives out and laps, stops, then the replay of its lap against your best opens. AC starts by itself in a Hotlap instead, the car on the track. Every stop of the driver still applies; Cancel at any point. The game is never closed.'),
    el('div', 'mld-row', laps, btn),
    refused, chipRow, status,
    el('div', 'mld-row', cancel, replay),
    err);

  let stopped = false;
  let last: DemoView | null = null;
  let lapsMax = 0;

  const render = (p: DemoPage | null) => {
    if (!p) {
      refused.textContent = 'Server not answering.';
      btn.disabled = true;
      return;
    }
    if (p.max_laps !== lapsMax) {
      lapsMax = p.max_laps;
      const keep = laps.value || '1';
      laps.replaceChildren(...Array.from({ length: lapsMax }, (_, i) => {
        const o = el('option', '', `${i + 1} lap${i ? 's' : ''}`);
        o.value = String(i + 1);
        return o;
      }));
      laps.value = keep;
    }
    const d = p.demo;
    const running = !!d && !d.outcome;
    btn.textContent = buttonLabel(running ? d!.combo : p.combo);
    btn.disabled = running || !p.combo;
    laps.disabled = running;
    refused.textContent = running ? '' : p.refused ?? '';
    root.classList.toggle('running', running);
    chipRow.replaceChildren(...(d ? chips(d).map((c) => el('span', `rld-ph ${c.state}`, c.label)) : []));
    const s = d ? statusLine(d) : null;
    status.textContent = s?.text ?? '';
    status.className = `rld-status ${s?.tone ?? ''}`;
    cancel.hidden = !running;
    replay.hidden = !d?.replay;
    if (d?.replay) replay.href = d.replay;
    if (shouldOpen(last, d)) location.hash = d!.replay!;
    last = d;
  };

  const poll = async () => {
    const m = model();
    let page: DemoPage | null = null;
    try {
      const r = await fetch(`/api/rldemo${m ? `?model=${encodeURIComponent(m)}` : ''}`);
      page = r.ok ? ((await r.json()) as DemoPage) : null;
    } catch {
      page = null;
    }
    if (!stopped) render(page);
  };

  btn.addEventListener('click', async () => {
    btn.disabled = true;
    err.textContent = (await post('/api/rldemo/start', { model: model(), laps: Number(laps.value) })) ?? '';
    void poll();
  });
  cancel.addEventListener('click', async () => {
    err.textContent = (await post('/api/rldemo/cancel')) ?? '';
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
