// Wheel health, step 3 (#309): per-car suggestions with the reason, Apply for
// AC (writes controls.ini / user_ff.ini with a backup first), Restore, and the
// laps before and after a change. Server: crates/server/src/wheelfix.rs.

import './wheelfix.css';
import { pretty } from './api';

export interface Edit { file: string; section: string; key: string; value: string }

export interface Suggestion {
  key: string;
  title: string;
  from: string | null;
  to: string;
  reason: string;
  note: string | null;
  global: boolean;
  edits: Edit[];
}

export interface Change {
  backup: number;
  at_ms: number;
  game: string;
  car: string;
  lap_id: number;
  summary: string[];
  restored_ms: number | null;
}

export interface Side {
  laps: number;
  ffb_laps: number;
  clip: number | null;
  ffb_p95: number | null;
  full_lock: number | null;
  brake_max: number | null;
  gas_floor: number | null;
  brake_drag: number | null;
}

export interface Compare { change: Change; before: Side; after: Side }

export interface FixStatus { ac_running: boolean; docs: boolean; restorable: Change | null }

// ------------------------------------------------------------------ logic (tested)

export type Trend = 'better' | 'worse' | 'same' | '';

export interface Row { label: string; before: string; after: string; trend: Trend }

const pct = (v: number | null) => (v == null ? '—' : v > 0 && v < 0.01 ? `${(v * 100).toFixed(1)} %` : `${Math.round(v * 100)} %`);

function trend(b: number | null, a: number | null, lowerIsBetter: boolean, tol: number): Trend {
  if (b == null || a == null) return '';
  if (Math.abs(a - b) <= tol + 1e-9) return 'same';
  return (a < b) === lowerIsBetter ? 'better' : 'worse';
}

/** The before/after table: only rows with data on both sides. */
export function compareRows(c: Compare): Row[] {
  const { before: b, after: a } = c;
  const rows: [string, keyof Side, boolean | null, number][] = [
    ['FFB at full force', 'clip', true, 0.002],
    ['Typical peak force', 'ffb_p95', null, 0.02],
    ['Steering at full lock', 'full_lock', true, 0.001],
    ['Hardest stop', 'brake_max', false, 0.01],
    ['Throttle at rest', 'gas_floor', true, 0.005],
    ['Brake at full throttle', 'brake_drag', true, 0.005],
  ];
  return rows
    .filter(([, k]) => b[k] != null && a[k] != null)
    .map(([label, k, lower, tol]) => ({
      label,
      before: pct(b[k] as number),
      after: pct(a[k] as number),
      trend: lower == null ? '' : trend(b[k] as number, a[k] as number, lower, tol),
    }));
}

/** Suggestions laptrace can write (AC). */
export function applicable(s: Suggestion[]): Suggestion[] {
  return s.filter((x) => x.edits.length > 0);
}

export function when(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
}

// ------------------------------------------------------------------ page parts

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function post(url: string, body: unknown): Promise<string | null> {
  try {
    const r = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
    return r.ok ? null : (await r.text()) || `HTTP ${r.status}`;
  } catch (e) {
    return String(e);
  }
}

/** The car's suggestions; for AC, checkboxes and Apply. `reload` redraws the page. */
export function fixBlock(game: string, car: string, list: Suggestion[], st: FixStatus | null, reload: () => void): HTMLElement | null {
  if (!list.length) return null;
  const box = el('div', { class: 'wf-box' }, el('div', { class: 'wf-h' }, 'Suggested'));
  const picks: [Suggestion, HTMLInputElement][] = [];
  const ul = el('ul', { class: 'wf-list' });
  for (const s of list) {
    const value = el('span', { class: 'wf-val' }, s.from ? `${s.from} → ${s.to}` : s.to);
    const head = el('div', { class: 'wf-t' });
    if (s.edits.length) {
      const cb = el('input', { type: 'checkbox' });
      cb.checked = true;
      picks.push([s, cb]);
      head.append(el('label', {}, cb, ` ${s.title} `, value));
    } else {
      head.append(`${s.title} `, value);
    }
    if (s.global) head.append(el('span', { class: 'chip wf-all', title: 'Shared by every car' }, 'all cars'));
    ul.append(el('li', {}, head, el('div', { class: 'wf-r muted' }, s.reason), s.note ? el('div', { class: 'wf-n' }, s.note) : ''));
  }
  box.append(ul);
  if (game === 'ac' && picks.length) {
    const btn = el('button', { class: 'btn sm' }, 'Apply to AC');
    const msg = el('span', { class: 'wf-msg muted' });
    const blocked = !st?.docs ? 'AC\'s controls.ini was not found.' : st.ac_running ? 'Close AC first: it reads its controls when it starts.' : '';
    btn.disabled = !!blocked;
    msg.textContent = blocked || 'Backs your files up first; Restore puts them back.';
    btn.addEventListener('click', async () => {
      const keys = picks.filter(([, cb]) => cb.checked).map(([s]) => s.key);
      if (!keys.length) return;
      btn.disabled = true;
      msg.textContent = 'Writing…';
      const err = await post('/api/wheel/apply', { game, car, keys });
      if (err) {
        msg.textContent = err;
        btn.disabled = false;
      } else reload();
    });
    box.append(el('div', { class: 'wf-act' }, btn, msg));
  }
  return box;
}

/** Before/after of the last change applied for this car. */
export function compareBlock(c: Compare): HTMLElement {
  const rows = compareRows(c);
  const t = el('table', { class: 'wf-cmp' }, el('tr', {}, el('th', {}, ''), el('th', {}, `Before (${c.before.laps})`), el('th', {}, `After (${c.after.laps})`)));
  for (const r of rows) t.append(el('tr', {}, el('td', {}, r.label), el('td', { class: 'num' }, r.before), el('td', { class: `num ${r.trend}` }, r.after)));
  return el('div', { class: 'wf-box wf-change' },
    el('div', { class: 'wf-h' }, `Since ${when(c.change.at_ms)}`),
    el('div', { class: 'wf-r muted' }, c.change.summary.join(' · ')),
    rows.length ? t : el('p', { class: 'muted' }, 'Not enough laps on both sides yet.'));
}

/** Restore under AC's settings. */
export function restoreBlock(st: FixStatus, reload: () => void): HTMLElement | null {
  const c = st.restorable;
  if (!c) return null;
  const btn = el('button', { class: 'btn sm ghost' }, 'Restore');
  const msg = el('span', { class: 'wf-msg muted' }, st.ac_running ? 'Close AC first.' : '');
  btn.disabled = st.ac_running;
  btn.addEventListener('click', async () => {
    btn.disabled = true;
    const err = await post('/api/wheel/restore', { backup: c.backup });
    if (err) {
      msg.textContent = err;
      btn.disabled = false;
    } else reload();
  });
  return el('div', { class: 'wf-restore' },
    el('div', {}, `Applied ${when(c.at_ms)} from ${pretty(c.car)}: `, el('span', { class: 'muted' }, c.summary.join(' · '))),
    el('div', { class: 'wf-act' }, btn, msg));
}
