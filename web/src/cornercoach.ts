// Corner coach (#160): pick a corner, or a run of corners, to train on. In
// practice the engineer then says one thing just before you brake for it, from
// your last pass against your best one. A row in the launcher's Drive panel, a
// card on the track page and a line on the pit wall, all on /api/cornercoach.
// Push-to-talk works too: "train turn five", "stop training".

import './cornercoach.css';
import { namesFor, nameCorners } from './cornernames';

export interface Track { game: string; track: string; layout: string }
export interface Training { from: number; to: number; source: 'pick' | 'talk' | 'focus' | string }
export interface Said { at_ms: number; kind: 'call' | 'result'; text: string; speech: string; kmh: number | null; before_m?: number | null }
export interface CoachView {
  key: string;
  live: boolean;
  corners: { n: number; dir: string; apex: number }[];
  training: Training | null;
  said: Said[];
}

// ------------------------------------------------------------------ pure (tested)

export function query(t: Track | null): string {
  return t ? new URLSearchParams({ game: t.game, track: t.track, layout: t.layout }).toString() : '';
}

/** "T5" or "T5–7". */
export function sectionLabel(t: { from: number; to: number }): string {
  return t.from === t.to ? `T${t.from}` : `T${t.from}–${t.to}`;
}

/** Each corner as the selects show it: "T5 Big Bend (L)". */
export function cornerOptions(v: CoachView, t: Track | null): { n: number; label: string }[] {
  const names = t ? namesFor(t.track, t.layout) : [];
  return nameCorners(v.corners.map((c) => ({ ...c, name: undefined as string | undefined })), names).map((c) => ({
    n: c.n,
    label: `T${c.n}${c.name ? ` ${c.name}` : ''}${c.dir ? ` (${c.dir})` : ''}`,
  }));
}

const SOURCE: Record<string, string> = { pick: 'picked here', talk: 'asked on the radio', focus: 'from the session focus' };

/** The line under the picker. */
export function hint(v: CoachView): string {
  if (!v.corners.length) return v.key ? 'No corners known here yet: drive a few laps first.' : 'No track yet: start driving, or pick one on its track page.';
  if (!v.training) return 'Pick a corner, or a run of corners. In practice the engineer tells you one thing to change just before you brake for it.';
  const src = SOURCE[v.training.source] ?? v.training.source;
  return `Training ${sectionLabel(v.training)} (${src}). In practice only: one call a lap before the braking zone, from your last pass against your best.`;
}

/** The latest calls, newest first, as the pit wall lists them. */
export function saidLines(v: CoachView, n = 3): string[] {
  return v.said.slice(0, n).map((s) => (s.kind === 'call' && s.kmh != null ? `${s.text} · ${s.before_m != null ? `${Math.round(s.before_m)} m before braking, ` : ''}${Math.round(s.kmh)} km/h` : s.text));
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function ask(method: string, t: Track | null, body?: { from: number; to: number }): Promise<CoachView> {
  const q = query(t);
  const r = await fetch(`/api/cornercoach${method !== 'PUT' && q ? `?${q}` : ''}`, {
    method, ...(body ? { headers: { 'content-type': 'application/json' }, body: JSON.stringify({ ...(t ?? {}), ...body }) } : {}),
  });
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

/** The picker. `show` the track (null with `live`: the track being driven). */
export function trainPanel(opts: { live?: boolean } = {}): { box: HTMLElement; show: (t: Track | null) => void; refresh: () => void } {
  const body = el('div', { class: 'cc-body' });
  const box = el('div', { class: 'cc-row' }, el('span', { class: 'cc-l' }, 'Train'), body);
  let track: Track | null = null;
  let shown = false;
  let lastKey = '';
  const note = (t: string, cls = 'hint') => body.replaceChildren(el('p', { class: cls }, t));

  const run = async (method: string, b?: { from: number; to: number }) => {
    const t = track;
    try {
      const v = await ask(method, t, b);
      if (t === track) draw(v);
    } catch (e) {
      if (t !== track) return;
      if (method === 'GET') note(`Could not read the corner coach (${(e as Error).message}).`, 'error');
      else body.append(el('p', { class: 'error' }, `Could not save (${(e as Error).message}).`));
    }
  };

  const draw = (v: CoachView) => {
    const key = JSON.stringify([v.key, v.corners.length, v.training, v.said[0]?.at_ms]);
    if (key === lastKey) return;
    lastKey = key;
    if (!v.corners.length) return note(hint(v));
    const opts = cornerOptions(v, track);
    const sel = (label: string, n: number) => {
      const s = el('select', { 'aria-label': label }) as HTMLSelectElement;
      for (const o of opts) s.append(el('option', { value: String(o.n) }, o.label));
      s.value = String(n);
      return s;
    };
    const cur = v.training;
    const from = sel('From corner', cur?.from ?? opts[0].n);
    const to = sel('To corner', cur?.to ?? cur?.from ?? opts[0].n);
    from.onchange = () => { if (+to.value < +from.value) to.value = from.value; };
    to.onchange = () => { if (+to.value < +from.value) from.value = to.value; };
    const go = el('button', { type: 'button', class: 'btn cc-go' }, cur ? 'Change' : 'Train') as HTMLButtonElement;
    go.onclick = () => void run('PUT', { from: +from.value, to: +to.value });
    const row = el('div', { class: 'cc-pick' }, from, el('span', { class: 'muted' }, 'to'), to, go);
    if (cur) {
      const stop = el('button', { type: 'button', class: 'btn ghost cc-stop', title: 'No corner coaching' }, `Stop ${sectionLabel(cur)}`) as HTMLButtonElement;
      stop.onclick = () => void run('DELETE');
      row.append(stop);
    }
    const kids: HTMLElement[] = [row, el('p', { class: 'hint' }, hint(v))];
    if (opts.length && v.said.length) kids.push(el('ul', { class: 'cc-said' }, ...saidLines(v).map((s) => el('li', {}, s))));
    body.replaceChildren(...kids);
  };

  return {
    box,
    show: (t) => {
      if (shown && query(t) === query(track)) return;
      shown = true;
      track = t;
      lastKey = '';
      if (!t && !opts.live) return note('Pick a track to train a corner.');
      note('Reading the corners…');
      void run('GET');
    },
    refresh: () => void run('GET'),
  };
}

/** The track page's card. */
export function trackTrain(t: Track): HTMLElement {
  const p = trainPanel();
  p.show(t);
  return el('section', { class: 'combo cc-card' }, el('h2', {}, 'Train a corner'), p.box);
}

/** The pit wall's line, for the track being driven; polled. */
export function mountCornerCoach(board: HTMLElement): () => void {
  const p = trainPanel({ live: true });
  p.box.classList.add('pw-cc');
  const after = board.querySelector('.pw-plan') ?? board.querySelector('.pw-head');
  if (after) after.after(p.box); else board.prepend(p.box);
  p.show(null);
  const timer = window.setInterval(() => {
    // Not while a select is open or being used.
    if (!p.box.contains(document.activeElement)) p.refresh();
  }, 5000);
  return () => { window.clearInterval(timer); p.box.remove(); };
}
