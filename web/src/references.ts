// The reference a car/track's mastery level is measured against (server
// references.rs): Kunos special event times (AC), the AI at 100 % (measured
// on request by starting AC), your own target time, else your simulated lap.
// An editor opened from a Mastery row: shows what exists, sets or clears the
// target, starts an AI measurement.

import './references.css';
import { fmtLap } from './api';
import { parseLapTime } from './goals';
import type { Combo, Reference } from './mastery';

export interface KunosEvent { id: string; name: string; track: string; layout: string; car: string; bronze_ms: number; silver_ms: number; gold_ms: number }
export interface Stored { lap_ms: number; note: string | null; set_at: number }
export interface ComboRefs {
  kunos: KunosEvent | null;
  ai: Stored | null;
  target: Stored | null;
  /** [started_at, best lap so far, laps] of an open AI measurement. */
  measuring: [number, number | null, number] | null;
  used: Reference | null;
  can_measure: boolean;
}

type Where = Pick<Combo, 'game' | 'track' | 'layout' | 'car'>;

export function refQuery(c: Where): string {
  return new URLSearchParams({ game: c.game, track: c.track, layout: c.layout, car: c.car }).toString();
}

/** Which of the three is used, said plainly. */
export function usedText(r: ComboRefs): string {
  if (!r.used) return 'None of these yet, so your own simulated lap is used (after enough valid laps).';
  if (r.used.kind === 'kunos') return `Kunos' times are used here${r.ai || r.target ? '; the AI lap and your target count only where Kunos has none' : ''}.`;
  if (r.used.kind === 'ai') return `The AI lap is used here${r.target ? '; your target counts only without it' : ''}.`;
  return 'Your target is used here.';
}

/** "Measuring: 2 AI laps, best 1:32.400" or "Waiting for the AI's first lap". */
export function measuringText(m: ComboRefs['measuring']): string {
  if (!m) return '';
  const [, best, laps] = m;
  return best != null ? `Measuring: ${laps} AI lap${laps === 1 ? '' : 's'}, best ${fmtLap(best)}. Its fastest valid lap is kept.` : 'Measuring: waiting for the AI\'s first full lap.';
}

async function send(method: string, url: string, body?: unknown): Promise<ComboRefs> {
  const r = await fetch(url, { method, headers: body ? { 'content-type': 'application/json' } : {}, body: body ? JSON.stringify(body) : undefined });
  if (!r.ok) throw new Error((await r.text().catch(() => '')) || `HTTP ${r.status}`);
  return r.json();
}

export const getRefs = (c: Where) => send('GET', `/api/references?${refQuery(c)}`);

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** The editor for one car/track. `changed`: after a save, so the page can show the new level. */
export function referenceEditor(c: Where, changed: () => void): HTMLElement {
  const box = el('div', { class: 'rf-box' }, el('p', { class: 'muted' }, 'Loading…'));
  const msg = el('p', { class: 'rf-msg', role: 'status' });
  const act = async (f: () => Promise<ComboRefs>, after?: () => void) => {
    msg.textContent = '';
    try {
      draw(await f());
      after?.();
    } catch (e) {
      msg.textContent = String(e instanceof Error ? e.message : e);
    }
  };
  const draw = (r: ComboRefs) => {
    const rows: HTMLElement[] = [];
    rows.push(el('div', { class: 'rf-line' }, el('b', {}, 'Kunos'),
      r.kunos
        ? el('span', {}, `${r.kunos.name}: bronze ${fmtLap(r.kunos.bronze_ms)} · silver ${fmtLap(r.kunos.silver_ms)} · gold ${fmtLap(r.kunos.gold_ms)}`)
        : el('span', { class: 'muted' }, c.game === 'ac' ? 'No special event for this car here.' : 'AC only.')));

    const ai = el('div', { class: 'rf-line' }, el('b', {}, 'AI 100%'),
      r.ai ? el('span', {}, fmtLap(r.ai.lap_ms)) : el('span', { class: 'muted' }, r.can_measure ? 'Not measured.' : 'AC only.'));
    if (r.can_measure) {
      const go = el('button', { class: 'btn ghost sm', type: 'button', title: 'Starts AC: a short race against one AI car of this model at 100% strength' }, r.ai ? 'Measure again' : 'Measure AI reference');
      go.onclick = () => {
        if (!confirm('Start AC for an AI reference lap?\n\nA 4-lap race against one AI car of this model at 100% strength; you start behind it. Do not drive: let it run its laps, then quit. Its fastest valid lap is kept, and a race where you drove under 2 laps does not count for your race rating.')) return;
        go.setAttribute('disabled', '');
        void act(() => send('POST', '/api/references/ai/measure', c)).finally(() => go.removeAttribute('disabled'));
      };
      ai.append(go);
      if (r.ai) {
        const clear = el('button', { class: 'btn ghost sm', type: 'button' }, 'Clear');
        clear.onclick = () => void act(() => send('DELETE', `/api/references/ai?${refQuery(c)}`), changed);
        ai.append(clear);
      }
    }
    rows.push(ai);
    if (r.measuring) rows.push(el('p', { class: 'muted rf-sub' }, measuringText(r.measuring)));

    const time = el('input', { type: 'text', class: 'rf-time', placeholder: '1:32.400', 'aria-label': 'Target lap time', value: r.target ? fmtLap(r.target.lap_ms) : '' }) as HTMLInputElement;
    const note = el('input', { type: 'text', class: 'rf-note', placeholder: 'Whose lap (optional)', 'aria-label': 'Note', value: r.target?.note ?? '' }) as HTMLInputElement;
    const save = el('button', { class: 'btn sm', type: 'button' }, 'Save');
    save.onclick = () => {
      const ms = parseLapTime(time.value);
      if (ms == null) { msg.textContent = 'A lap time like 1:32.4 or 92.4.'; return; }
      void act(() => send('PUT', '/api/references/target', { ...c, lap_ms: ms, note: note.value }), changed);
    };
    const target = el('div', { class: 'rf-line' }, el('b', {}, 'Your target'), time, note, save);
    if (r.target) {
      const clear = el('button', { class: 'btn ghost sm', type: 'button' }, 'Clear');
      clear.onclick = () => void act(() => send('DELETE', `/api/references/target?${refQuery(c)}`), changed);
      target.append(clear);
    }
    rows.push(target);
    box.replaceChildren(...rows, el('p', { class: 'muted rf-sub' }, usedText(r)), msg);
  };
  getRefs(c).then(draw).catch((e) => { box.replaceChildren(el('p', { class: 'error' }, `Could not load: ${e}`)); });
  return box;
}
