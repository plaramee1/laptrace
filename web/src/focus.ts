// Session focus (#146): one thing to work on, picked before driving. A row in
// the launcher's Drive panel and a card on the track page, both on /api/focus.
// The engineer says it at pit exit and the spoken debrief scores it.

import './focus.css';
import { fmtLap, pretty } from './api';
import { parseLapTime } from './goals';

export interface Who { game: string; track: string; layout: string; car: string }
export interface Suggestion { key: string; label: string; why: string }
export interface FocusView {
  who: Who;
  laps: number;
  pb_ms: number | null;
  current: { key: string; label: string; why: string; briefing: string; created_ms: number } | null;
  suggestions: Suggestion[];
}

// ------------------------------------------------------------------ pure (tested)

export function query(w: Who): string {
  return new URLSearchParams({ game: w.game, track: w.track, layout: w.layout, car: w.car }).toString();
}

export function sameWho(a: Who | null, b: Who | null): boolean {
  return a === b || (!!a && !!b && query(a) === query(b));
}

export interface Chip extends Suggestion { on: boolean }

/** The suggestions, with the pick marked; a pick that is not one of them (a typed lap, an older finding) comes first. */
export function chips(v: FocusView): Chip[] {
  const cur = v.current;
  const same = (s: Suggestion) => !!cur && s.key === cur.key && s.label === cur.label;
  const list = v.suggestions.map((s) => ({ ...s, on: same(s) }));
  return cur && !list.some((c) => c.on) ? [{ key: cur.key, label: cur.label, why: cur.why, on: true }, ...list] : list;
}

/** The line under the chips. */
export function hint(v: FocusView): string {
  if (v.current) return `${v.current.why}. The engineer says it at pit exit, and the debrief says if you met it.`;
  if (!v.laps) return 'No laps here yet. Set a target lap, or drive 3 valid laps to get suggestions.';
  if (!v.suggestions.some((s) => s.key.includes(':'))) return 'Corners to work on need a session here with 3 valid laps.';
  return 'Pick one and the engineer says it at pit exit, and the debrief says if you met it.';
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function ask(method: string, w: Who, body?: { key?: string; lap_ms?: number }): Promise<FocusView> {
  const r = await fetch(method === 'PUT' ? '/api/focus' : `/api/focus?${query(w)}`, {
    method, ...(body ? { headers: { 'content-type': 'application/json' }, body: JSON.stringify({ ...w, ...body }) } : {}),
  });
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

/** The picker. `show` the car and track it is for; nothing is fetched again while they stay the same. */
export function focusPanel(): { box: HTMLElement; show: (w: Who | null) => void } {
  const body = el('div', { class: 'focus-body' });
  const box = el('div', { class: 'focus-row' }, el('span', { class: 'focus-l' }, 'Focus'), body);
  let who: Who | null = null;
  let drawn = false;
  const note = (t: string, cls = 'hint') => body.replaceChildren(el('p', { class: cls }, t));

  const run = async (method: string, b?: { key?: string; lap_ms?: number }) => {
    const w = who;
    if (!w) return;
    try {
      const v = await ask(method, w, b);
      if (sameWho(w, who)) draw(v);
    } catch (e) {
      if (!sameWho(w, who)) return;
      if (method === 'GET') note(`Could not read the focus (${(e as Error).message}).`, 'error');
      else body.append(el('p', { class: 'error' }, `Could not save the focus (${(e as Error).message}).`));
    }
  };

  const draw = (v: FocusView) => {
    const row = el('div', { class: 'focus-chips' });
    for (const c of chips(v)) {
      const b = el('button', { type: 'button', class: `btn ghost focus-chip${c.on ? ' on' : ''}`, 'aria-pressed': String(c.on), title: c.on ? `${c.why}. Click for no focus` : c.why }, c.label);
      b.onclick = () => void (c.on ? run('DELETE') : run('PUT', { key: c.key }));
      row.append(b);
    }
    const own = el('input', { type: 'text', class: 'focus-own', placeholder: v.pb_ms ? `Own lap, PB ${fmtLap(v.pb_ms)}` : 'Target lap, 1:52.5', 'aria-label': 'Target lap time' }) as HTMLInputElement;
    const set = () => {
      const ms = parseLapTime(own.value);
      own.classList.toggle('bad', ms == null && !!own.value.trim());
      if (ms != null) void run('PUT', { lap_ms: ms });
    };
    own.onchange = set;
    row.append(own);
    body.replaceChildren(row, el('p', { class: 'hint' }, hint(v)));
  };

  return {
    box,
    show: (w) => {
      if (drawn && sameWho(w, who)) return;
      drawn = true;
      who = w;
      if (!w) return note('Pick a car and a track to choose a focus.');
      note('Looking for things to work on…');
      void run('GET');
    },
  };
}

/** The track page's card, for a session not started from the launcher. */
export function trackFocus(t: { game: string; track: string; layout: string; cars: { car: string; last_driven: number }[] }): HTMLElement {
  const p = focusPanel();
  const cars = [...t.cars].sort((a, b) => b.last_driven - a.last_driven);
  const sel = el('select', { 'aria-label': 'Car' }) as HTMLSelectElement;
  for (const c of cars) sel.append(el('option', { value: c.car }, pretty(c.car)));
  const show = () => p.show(sel.value ? { game: t.game, track: t.track, layout: t.layout, car: sel.value } : null);
  sel.onchange = show;
  show();
  return el('section', { class: 'combo focus-card' }, el('h2', {}, 'Focus for the next session ', sel), p.box);
}
