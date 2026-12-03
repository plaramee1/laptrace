// EVO launcher session options (#163): session length, AI strength and
// aggressiveness, and the on/off assists, in the Drive panel of #/evo/launch.
// Server side: crates/server/src/evoopts.rs (GET /api/evo/options; the picks go
// to POST /api/evo/prepare with the rest of the launcher's pick).

import './evoopts.css';

export type Mode = 'practice' | 'race';

export interface SessionOpts {
  mode: Mode;
  /** Length in seconds, when the session is set in time. */
  seconds: number | null;
  ai: { min: number; max: number; aggression: number } | null;
}
export interface Assist { key: string; label: string; value: number }
export interface OptsView {
  sessions: SessionOpts[];
  assists: { found: boolean; writable: boolean; note: string | null; values: Assist[] };
  strength: [number, number];
  aggression: [number, string][];
  minutes_max: number;
  missing: { what: string; why: string }[];
}
export interface OptsPick {
  minutes?: number;
  ai_min?: number;
  ai_max?: number;
  ai_aggression?: number;
  assists?: Record<string, number>;
}

/** Only what differs from what EVO's saves say, for this session type. */
export function optChanges(v: OptsView | null, mode: Mode, p: OptsPick): OptsPick {
  if (!v) return {};
  const s = v.sessions.find((x) => x.mode === mode);
  const out: OptsPick = {};
  if (p.minutes != null && s?.seconds != null && p.minutes * 60 !== s.seconds) out.minutes = p.minutes;
  if (mode === 'race' && s?.ai) {
    const lo = p.ai_min ?? s.ai.min;
    const hi = p.ai_max ?? s.ai.max;
    // the server writes both ends together, so send both when either moved
    if (lo !== s.ai.min || hi !== s.ai.max) { out.ai_min = lo; out.ai_max = hi; }
    if (p.ai_aggression != null && p.ai_aggression !== s.ai.aggression) out.ai_aggression = p.ai_aggression;
  }
  if (v.assists.writable && p.assists) {
    const a: Record<string, number> = {};
    for (const [k, val] of Object.entries(p.assists)) {
      if (v.assists.values.find((x) => x.key === k)?.value !== val) a[k] = val;
    }
    if (Object.keys(a).length) out.assists = a;
  }
  return out;
}

export function fmtMinutes(seconds: number): string {
  return String(Math.round(seconds / 6) / 10);
}

/** Is a strength range one the server takes? */
export function strengthOk(v: OptsView, lo: number, hi: number): boolean {
  return Number.isInteger(lo) && Number.isInteger(hi) && lo >= v.strength[0] && hi <= v.strength[1] && lo <= hi;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function num(min: number, max: number, value: number, set: (n: number) => void): HTMLInputElement {
  const i = el('input', { type: 'number', min: String(min), max: String(max), value: String(value) }) as HTMLInputElement;
  i.onchange = () => set(Number(i.value));
  return i;
}

/** The options' rows for the Drive panel; keeps its own picks until the next refresh. */
export function evoOptions() {
  let v: OptsView | null = null;
  let err = '';
  const picks: Record<Mode, OptsPick> = { practice: {}, race: {} };
  let assists: Record<string, number> = {};

  const refresh = async () => {
    try {
      const r = await fetch('/api/evo/options');
      if (!r.ok) throw new Error(String(r.status));
      v = await r.json();
      err = '';
    } catch (e) {
      v = null;
      err = `Could not read EVO's session options (${e}).`;
    }
    picks.practice = {};
    picks.race = {};
    assists = {};
  };

  /** Rows for the fields grid: length, then AI strength and aggressiveness for a race. */
  const fields = (mode: Mode): HTMLElement[] => {
    if (!v) return err ? [el('p', { class: 'evo-warn' }, err)] : [];
    const view = v;
    const s = view.sessions.find((x) => x.mode === mode);
    if (!s) return [];
    const p = picks[mode];
    const out: HTMLElement[] = [];
    if (s.seconds != null) {
      const now = p.minutes ?? Number(fmtMinutes(s.seconds));
      out.push(el('label', {}, el('span', {}, 'Length'), num(1, view.minutes_max, now, (n) => { p.minutes = n; }), el('span', { class: 'hint' }, ' min')));
    }
    if (mode === 'race' && s.ai) {
      const [lo, hi] = view.strength;
      const bad = el('span', { class: 'evo-opt-bad' });
      const check = () => { bad.textContent = strengthOk(view, p.ai_min ?? s.ai!.min, p.ai_max ?? s.ai!.max) ? '' : ` ${lo}–${hi}, lowest first`; };
      const min = num(lo, hi, p.ai_min ?? s.ai.min, (n) => { p.ai_min = n; check(); });
      const max = num(lo, hi, p.ai_max ?? s.ai.max, (n) => { p.ai_max = n; check(); });
      out.push(el('label', { class: 'evo-opt-range' }, el('span', {}, 'AI strength'), min, el('span', { class: 'hint' }, 'to'), max, bad));
      const agg = el('select') as HTMLSelectElement;
      for (const [val, name] of view.aggression) agg.append(el('option', { value: String(val) }, name));
      const cur = p.ai_aggression ?? s.ai.aggression;
      if (!view.aggression.some(([x]) => x === cur)) agg.prepend(el('option', { value: String(cur) }, 'As in EVO'));
      agg.value = String(cur);
      agg.onchange = () => { p.ai_aggression = Number(agg.value); };
      out.push(el('label', {}, el('span', {}, 'AI driving'), agg));
    }
    return out;
  };

  /** The assists, and what is not offered yet. */
  const panel = (): HTMLElement => {
    const box = el('div', { class: 'evo-opts' });
    if (!v) return box;
    const a = v.assists;
    if (a.found) {
      const grid = el('div', { class: 'evo-assists' });
      for (const x of a.values) {
        const cb = el('input', { type: 'checkbox' }) as HTMLInputElement;
        const val = assists[x.key] ?? x.value;
        cb.checked = val === 1;
        cb.indeterminate = val === 2;
        cb.disabled = !a.writable;
        cb.onchange = () => { assists[x.key] = cb.checked ? 1 : 0; };
        grid.append(el('label', {}, cb, ` ${x.label}${x.value === 2 ? ' (free)' : ''}`));
      }
      const on = a.values.filter((x) => (assists[x.key] ?? x.value) === 1).length;
      box.append(el('details', { class: 'evo-opt-sec' },
        el('summary', {}, 'Assists ', el('span', { class: 'hint' }, `${on} of ${a.values.length} on · EVO's Custom preset`)),
        ...(a.note ? [el('p', { class: 'evo-warn' }, a.note)] : []),
        grid));
    } else if (a.note) {
      box.append(el('p', { class: 'hint' }, a.note));
    }
    if (v.missing.length) {
      const ul = el('ul');
      for (const m of v.missing) ul.append(el('li', {}, el('b', {}, m.what), `: ${m.why}`));
      box.append(el('details', { class: 'evo-opt-sec' }, el('summary', { class: 'hint' }, `Not offered yet: ${v.missing.map((m) => m.what.toLowerCase()).join(', ')}`), ul));
    }
    return box;
  };

  return {
    refresh,
    fields,
    panel,
    /** What to add to the prepare request for this session type. */
    changes: (mode: Mode): OptsPick => optChanges(v, mode, { ...picks[mode], assists }),
    dirty: (mode: Mode): boolean => Object.keys(optChanges(v, mode, { ...picks[mode], assists })).length > 0,
  };
}
