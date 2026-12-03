// Tyre pressure coach (#51): the cold pressure change per corner, from the hot
// pressures of the last stint (worked out by the server, crates/server/src/pressure.rs).
// Shown as a line per wheel on the pit wall, and as a "Pressures" card with the
// car's target window on the session page.

import './pressure.css';

export interface Window { lo: number; hi: number }
export interface Advice {
  window: Window;
  target: number;
  /** Average hot pressure per wheel over the settled laps. */
  hot: number[];
  /** Cold change per wheel (psi); null = leave it. */
  change: Array<number | null>;
  /** Ids of the laps averaged. */
  laps: number[];
}
export interface StintPressure {
  game: string;
  car: string;
  window: Window;
  stint_laps: number;
  with_psi: number;
  advice: Advice | null;
}

export const WHEELS = ['FL', 'FR', 'RL', 'RR'] as const;

/** "−0.4", "+0.3" (a real minus sign). */
export function fmtChange(d: number): string {
  return `${d < 0 ? '−' : '+'}${Math.abs(d).toFixed(1)}`;
}

/** The pit wall's line under a wheel: "set −0.4" or "ok". */
export function setLabel(d: number | null | undefined): string {
  return d == null ? 'ok' : `set ${fmtChange(d)}`;
}

/** Why there is no advice yet, in a few words. */
export function waitingNote(p: StintPressure): string {
  if (p.with_psi === 0) return 'No tyre pressures stored with this stint.';
  return 'Not enough settled laps yet: the out lap and first push lap are left out.';
}

/** Lap numbers within the session (1-based) of the laps averaged. */
export function lapRange(ids: number[], sessionLapIds: number[]): string {
  const n = ids.map((id) => sessionLapIds.indexOf(id) + 1).filter((x) => x > 0);
  if (!n.length) return '';
  return n.length === 1 ? `lap ${n[0]}` : `laps ${Math.min(...n)}–${Math.max(...n)}`;
}

// ------------------------------------------------------------------ pit wall

let live: StintPressure | null = null;

/** Keep the live car's advice fresh while the pit wall is open; returns the stop function. */
export function watchLivePressure(every_ms = 15_000): () => void {
  let stopped = false;
  const poll = async () => {
    try {
      const r = await fetch('/api/pressure/live');
      if (r.ok && !stopped) live = (await r.json()) as StintPressure | null;
    } catch { /* server away: keep the last answer */ }
  };
  void poll();
  const t = setInterval(() => void poll(), every_ms);
  return () => { stopped = true; clearInterval(t); live = null; };
}

/** HTML for the line under wheel i on the pit wall tyres card ('' without advice). */
export function psiSetLine(i: number): string {
  const a = live?.advice;
  if (!a) return '';
  const d = a.change[i];
  const title = `Hot ${a.hot[i].toFixed(1)} psi over the last ${a.laps.length} settled lap${a.laps.length === 1 ? '' : 's'}; target ${a.target.toFixed(1)} hot (${a.window.lo.toFixed(1)}–${a.window.hi.toFixed(1)})`;
  return `<div class="psi-set ${d == null ? 'ok' : d < 0 ? 'down' : 'up'}" title="${title}">${setLabel(d)}</div>`;
}

// ------------------------------------------------------------------ session page

function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** The "Pressures" card for a session: advice for its last stint and the car's target window. */
export function pressureCard(session: { key: number; laps: Array<{ id: number }> }): HTMLElement {
  const box = h('div', {}, h('p', { class: 'muted' }, 'Loading…'));
  const card = h('section', { class: 'combo psi-card' }, h('div', { class: 'chart-title' }, 'Pressures'), box);
  const load = async () => {
    try {
      const r = await fetch(`/api/pressure/session/${session.key}`);
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      render((await r.json()) as StintPressure);
    } catch (e) {
      box.replaceChildren(h('p', { class: 'error' }, `Could not load pressures: ${e}`));
    }
  };
  const render = (p: StintPressure) => {
    const kids: Node[] = [];
    const a = p.advice;
    if (a) {
      const range = lapRange(a.laps, session.laps.map((l) => l.id));
      kids.push(h('p', { class: 'muted hint' }, `Last stint, hot pressures averaged over ${range || `${a.laps.length} laps`}. Cold change to land on ${a.target.toFixed(1)} hot:`));
      kids.push(h('div', { class: 'psi-grid' }, ...WHEELS.map((w, i) => {
        const d = a.change[i];
        return h('div', { class: `psi-wheel ${d == null ? 'ok' : d < 0 ? 'down' : 'up'}` },
          h('div', { class: 'wl' }, w),
          h('div', { class: 'chg' }, d == null ? 'ok' : `${fmtChange(d)} psi`),
          h('div', { class: 'muted hint' }, `hot ${a.hot[i].toFixed(1)}`));
      })));
    } else {
      kids.push(h('p', { class: 'muted' }, waitingNote(p)));
    }
    kids.push(targetForm(p, () => void load()));
    box.replaceChildren(...kids);
  };
  void load();
  return card;
}

function targetForm(p: StintPressure, saved: () => void): HTMLElement {
  const num = (v: number) => h('input', { type: 'number', step: '0.1', min: '5', max: '80', value: v.toFixed(1) }) as HTMLInputElement;
  const lo = num(p.window.lo), hi = num(p.window.hi);
  const status = h('span', { class: 'muted hint' });
  const save = h('button', {}, 'Save') as HTMLButtonElement;
  save.onclick = async () => {
    const w = { lo: Number(lo.value), hi: Number(hi.value) };
    if (!(w.lo > 0 && w.hi >= w.lo)) { status.textContent = 'Low must be under high.'; return; }
    const r = await fetch('/api/pressure/target', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ game: p.game, car: p.car, ...w }) });
    status.textContent = r.ok ? 'Saved.' : `Not saved (HTTP ${r.status}).`;
    if (r.ok) saved();
  };
  return h('div', { class: 'psi-target' }, h('span', { class: 'muted' }, `Hot target for ${p.car}: `), lo, ' – ', hi, ' psi ', save, ' ', status);
}
