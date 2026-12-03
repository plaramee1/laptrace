// EVO setup presets (#167, part of #119): every car's built-in presets from
// the game's content package, grouped like a setup screen, and a diff of two
// presets of one car or of two cars. Read-only. Data: GET /api/evo/presets
// (crates/server/src/evosetups.rs); format notes in docs/evo-setups.md.

import './evosetups.css';
import { pageHead } from './pagehead';
import { CLASS_ORDER } from './evomods';

export interface Limit {
  step: number;
  min: number;
  max: number;
  adjustable: boolean;
  clicks: boolean;
  negative: boolean;
  unit: string;
  digits: number | null;
  lut: Array<[number, number]>;
}

export interface Preset {
  file: string;
  name: string;
  default: boolean;
  saved: boolean;
  track: string;
  limits: string;
  variant: string;
  values: Record<string, number>;
}

export interface CarPresets {
  id: string;
  name: string;
  brand: string;
  class: string;
  presets: Preset[];
  limits: Record<string, Record<string, Limit>>;
}

export interface Presets { cars: CarPresets[]; note: string | null }

/** One side of the page: a preset with the limits it uses. */
export interface Side { values: Record<string, number>; limits: Record<string, Limit> | null }

export const GROUPS = ['Tyres', 'Aero', 'Suspension', 'Dampers', 'Diff', 'Brakes', 'Electronics', 'Fuel', 'Other'] as const;
export type Group = (typeof GROUPS)[number];

type Per = 'wheel' | 'axle' | null;
interface Setting { group: Group; label: string; per: Per; unit?: string; scale?: number }

/** Every CarSetupData value by its key with the index taken out, in page order. */
export const SETTINGS: Record<string, Setting> = {
  'alignments.pressure': { group: 'Tyres', label: 'Pressure', per: 'wheel' },
  'alignments.compound': { group: 'Tyres', label: 'Compound', per: 'wheel' },
  'alignments.camber': { group: 'Tyres', label: 'Camber', per: 'wheel' },
  'alignments.toe': { group: 'Tyres', label: 'Toe', per: 'wheel' },
  'alignments.caster': { group: 'Tyres', label: 'Caster', per: 'wheel' },
  'alignments.static_camber': { group: 'Tyres', label: 'Static camber', per: 'wheel' },
  'alignments.toe_out_linear': { group: 'Tyres', label: 'Toe out (linear)', per: 'wheel' },
  'aero.front_target_height': { group: 'Aero', label: 'Ride height front', per: null, unit: 'mm' },
  'aero.rear_target_height': { group: 'Aero', label: 'Ride height rear', per: null, unit: 'mm' },
  'aero.front_wing_angle': { group: 'Aero', label: 'Front wing', per: null },
  'aero.rear_wing_angle': { group: 'Aero', label: 'Rear wing', per: null },
  'aero.collar_positions_mm': { group: 'Aero', label: 'Spring collar', per: 'wheel', unit: 'mm' },
  'mechanical_balance.arbs': { group: 'Suspension', label: 'Anti-roll bar', per: 'axle' },
  'suspensions.wheel_rate': { group: 'Suspension', label: 'Wheel rate', per: 'wheel' },
  'suspensions.bump_stop_up.range': { group: 'Suspension', label: 'Bump stop range', per: 'wheel', unit: 'mm', scale: 1000 },
  'suspensions.bump_stop_up.rate': { group: 'Suspension', label: 'Bump stop rate', per: 'wheel' },
  'suspensions.bump_stop_down.range': { group: 'Suspension', label: 'Rebound stop range', per: 'wheel', unit: 'mm', scale: 1000 },
  'suspensions.bump_stop_down.rate': { group: 'Suspension', label: 'Rebound stop rate', per: 'wheel' },
  'suspensions.helper_rate': { group: 'Suspension', label: 'Helper spring rate', per: 'wheel' },
  'suspensions.helper_range': { group: 'Suspension', label: 'Helper spring range', per: 'wheel' },
  'mechanical_balance.steer_ratio': { group: 'Suspension', label: 'Steering ratio', per: null },
  'dampers.slow_bump': { group: 'Dampers', label: 'Bump (slow)', per: 'wheel' },
  'dampers.fast_bump': { group: 'Dampers', label: 'Bump (fast)', per: 'wheel' },
  'dampers.slow_rebound': { group: 'Dampers', label: 'Rebound (slow)', per: 'wheel' },
  'dampers.fast_rebound': { group: 'Dampers', label: 'Rebound (fast)', per: 'wheel' },
  'mechanical_balance.differential.preload': { group: 'Diff', label: 'Preload', per: null },
  'mechanical_balance.differential.power': { group: 'Diff', label: 'Power', per: null },
  'mechanical_balance.differential.coast': { group: 'Diff', label: 'Coast', per: null },
  'mechanical_balance.differential.power_ramp_deg': { group: 'Diff', label: 'Power ramp', per: null, unit: '°' },
  'mechanical_balance.differential.coast_ramp_deg': { group: 'Diff', label: 'Coast ramp', per: null, unit: '°' },
  'mechanical_balance.differential.friction_faces': { group: 'Diff', label: 'Clutch faces', per: null },
  'mechanical_balance.brakes.front_bias': { group: 'Brakes', label: 'Brake bias (front)', per: null, unit: '%' },
  'mechanical_balance.brakes.torque_multiplier': { group: 'Brakes', label: 'Brake torque', per: null, unit: '%' },
  'mechanical_balance.brakes.brake_ducts': { group: 'Brakes', label: 'Brake duct', per: 'axle' },
  'electronics.tc1': { group: 'Electronics', label: 'TC', per: null },
  'electronics.tc2': { group: 'Electronics', label: 'TC2', per: null },
  'electronics.abs': { group: 'Electronics', label: 'ABS', per: null },
  'electronics.esc': { group: 'Electronics', label: 'ESC', per: null },
  'electronics.ebb': { group: 'Electronics', label: 'Engine braking', per: null },
  'electronics.engine_map': { group: 'Electronics', label: 'Engine map', per: null },
  'electronics.turbo_boost_lv': { group: 'Electronics', label: 'Boost', per: null },
  'electronics.ers_deployment_map': { group: 'Electronics', label: 'ERS deploy', per: null },
  'electronics.ers_recharge_lv': { group: 'Electronics', label: 'ERS recharge', per: null },
  'electronics.ers_heat_charging': { group: 'Electronics', label: 'ERS heat charging', per: null },
  'electronics.telemetry_laps_to_record': { group: 'Electronics', label: 'Telemetry laps', per: null },
  'fuel_strategy.fuel': { group: 'Fuel', label: 'Fuel', per: null, unit: 'L' },
};

const ORDER = Object.keys(SETTINGS);
const WHEELS = ['FL', 'FR', 'RL', 'RR'];
const AXLES = ['front', 'rear'];

/** `alignments[2].camber` -> { base: 'alignments.camber', i: 2 }. */
export function splitKey(key: string): { base: string; i: number } {
  const m = key.match(/\[(\d+)\]/);
  return { base: key.replace(/\[\d+\]/, ''), i: m ? Number(m[1]) : 0 };
}

const UNIT: Record<string, string> = { deg: '°', psi: 'psi' };

export function unitOf(base: string, lim?: Limit | null): string {
  const s = SETTINGS[base];
  if (s?.scale) return s.unit ?? '';
  const u = lim?.unit ? (UNIT[lim.unit.toLowerCase()] ?? lim.unit) : '';
  return u || s?.unit || '';
}

/** Decimal places: the limit's own, else what the step needs, else up to 3 trimmed. */
export function digitsFor(v: number, lim?: Limit | null, scale = 1): number {
  if (lim?.digits != null && scale === 1) return Math.max(0, lim.digits);
  const places = (x: number, max: number) => {
    for (let d = 0; d < max; d++) if (Math.abs(Math.round(x * 10 ** d) - x * 10 ** d) < 1e-6) return d;
    return max;
  };
  const step = lim && lim.step > 0 ? lim.step * scale : 0;
  // Enough for the step and for the value itself (14.3 on a step of 1).
  return Math.max(step ? places(step, 4) : 0, Math.abs(v) >= 1000 ? 0 : places(v, 3));
}

/** The menu click a value is on, and how many there are, when the game counts in clicks. */
export function click(v: number, lim?: Limit | null): { n: number; of: number } | null {
  if (!lim) return null;
  if (lim.lut.length) {
    let best = 0;
    lim.lut.forEach(([, y], i) => { if (Math.abs(y - v) < Math.abs(lim.lut[best][1] - v)) best = i; });
    return { n: lim.lut[best][0], of: lim.lut.length };
  }
  if (!lim.clicks || !(lim.step > 0) || lim.max < lim.min) return null;
  return { n: Math.round((v - lim.min) / lim.step) + 1, of: Math.round((lim.max - lim.min) / lim.step) + 1 };
}

export function fmtValue(base: string, v: number, lim?: Limit | null): string {
  const scale = SETTINGS[base]?.scale ?? 1;
  const x = v * scale;
  const d = digitsFor(x, lim, scale);
  const n = Math.abs(x) >= 10000 ? Math.round(x).toLocaleString('en-US') : x.toFixed(d);
  const u = unitOf(base, lim);
  return u ? (u === '°' || u === '%' ? `${n}${u}` : `${n} ${u}`) : n;
}

export function fmtDelta(base: string, a: number, b: number, lim?: Limit | null): string {
  const scale = SETTINGS[base]?.scale ?? 1;
  const d = (b - a) * scale;
  if (Math.abs(d) < 1e-9) return '';
  const digits = Math.max(digitsFor(a * scale, lim, scale), digitsFor(b * scale, lim, scale));
  const n = Math.abs(d) >= 10000 ? Math.round(Math.abs(d)).toLocaleString('en-US') : Math.abs(d).toFixed(digits);
  if (!/[1-9]/.test(n)) return ''; // float noise below what is shown
  return `${d > 0 ? '+' : '−'}${n}`;
}

/** Whether the setup menu lets you change it. Without limits, everything counts. */
export function adjustable(lim: Limit | null | undefined, hasLimits: boolean): boolean {
  if (!hasLimits) return true;
  if (!lim) return false;
  return lim.adjustable && (lim.max > lim.min || lim.lut.length > 1);
}

export interface Cell { text: string; click: string }
export interface Row { label: string; where: string; key: string; a: Cell | null; b: Cell | null; delta: string; differs: boolean }
export interface GroupRows { group: Group; rows: Row[] }

const same = (x: number | undefined, y: number | undefined) => x === y || (x != null && y != null && Math.abs(x - y) < 1e-6);

function cell(base: string, v: number | undefined, lim: Limit | null | undefined): Cell | null {
  if (v == null) return null;
  const c = click(v, lim);
  return { text: fmtValue(base, v, lim), click: c ? `click ${c.n}/${c.of}` : '' };
}

/**
 * The page's rows: one per setting, per axle or per wheel. Wheels that are
 * equal (on both sides when comparing) fold into "front"/"rear" or into one
 * row. Order: LF, RF, LR, RR, as the files list them.
 */
export function buildRows(a: Side, b: Side | null, opts: { adjustableOnly: boolean; diffOnly: boolean }): GroupRows[] {
  const keys = new Set([...Object.keys(a.values), ...Object.keys(b?.values ?? {})]);
  const byBase = new Map<string, Map<number, string>>();
  for (const k of keys) {
    const { base, i } = splitKey(k);
    const m = byBase.get(base) ?? new Map<number, string>();
    m.set(i, k);
    byBase.set(base, m);
  }
  const bases = [...byBase.keys()].sort((x, y) => {
    const ix = ORDER.indexOf(x);
    const iy = ORDER.indexOf(y);
    return (ix < 0 ? 1e9 : ix) - (iy < 0 ? 1e9 : iy) || x.localeCompare(y);
  });
  const out = new Map<Group, Row[]>();
  for (const base of bases) {
    const s = SETTINGS[base];
    const full = byBase.get(base) ?? new Map<number, string>();
    const idx = [...full.keys()].sort((p, q) => p - q);
    const key = (i: number) => full.get(i) ?? base;
    const limA = (i: number) => a.limits?.[key(i)];
    const limB = (i: number) => b?.limits?.[key(i)];
    const show = (i: number) => !opts.adjustableOnly || adjustable(limA(i), !!a.limits) || (!!b && adjustable(limB(i), !!b.limits));
    // proto3 leaves zeros out of the file: a value the limits know is 0 when missing.
    const val = (side: Side, i: number) => side.values[key(i)] ?? (side.limits?.[key(i)] ? 0 : undefined);
    const va = (i: number) => val(a, i);
    const vb = (i: number) => (b ? val(b, i) : undefined);
    const eq = (i: number, j: number) => same(va(i), va(j)) && (!b || same(vb(i), vb(j)));
    // Which indices to show, under which label.
    let parts: Array<[number, string]>;
    if (s?.per === 'wheel' && idx.every((i) => i < 4)) {
      const has = (i: number) => idx.includes(i);
      const allEq = idx.every((i) => eq(idx[0], i));
      const axle = (p: number, q: number, name: string): Array<[number, string]> =>
        has(p) && has(q) && eq(p, q) ? [[p, name]] : [p, q].filter(has).map((i) => [i, WHEELS[i]]);
      if (idx.length === 4 && allEq) parts = [[0, '']];
      else parts = [...axle(0, 1, 'front'), ...axle(2, 3, 'rear')];
    } else if (s?.per === 'axle' && idx.length === 2) {
      parts = eq(0, 1) ? [[0, 'both']] : [[0, AXLES[0]], [1, AXLES[1]]];
    } else {
      parts = idx.map((i) => [i, idx.length > 1 ? (s?.per === 'axle' ? AXLES[i] ?? `#${i}` : WHEELS[i] ?? `#${i}`) : '']);
    }
    for (const [i, where] of parts) {
      if (!show(i)) continue;
      const x = va(i);
      const y = vb(i);
      const ca = cell(base, x, limA(i));
      const cb = b ? cell(base, y, limB(i) ?? limA(i)) : null;
      // Differs as shown: float noise in the files is not a difference.
      const differs = !!b && (ca?.text ?? '') !== (cb?.text ?? '');
      if (opts.diffOnly && b && !differs) continue;
      const row: Row = {
        label: s?.label ?? base,
        where,
        key: key(i),
        a: ca,
        b: cb,
        delta: b && x != null && y != null ? fmtDelta(base, x, y, limA(i)) : '',
        differs,
      };
      const g = s?.group ?? 'Other';
      out.set(g, [...(out.get(g) ?? []), row]);
    }
  }
  return GROUPS.filter((g) => out.has(g)).map((g) => ({ group: g, rows: out.get(g) ?? [] }));
}

/** The side a pick shows: values plus the limits that preset uses. */
export function sideOf(car: CarPresets, p: Preset): Side {
  return { values: p.values, limits: car.limits[p.limits] ?? null };
}

export interface Pick { car: string; file: string }

export function parsePick(s: string | null): Pick | null {
  if (!s) return null;
  const at = s.indexOf('/');
  return at > 0 ? { car: s.slice(0, at), file: s.slice(at + 1) } : null;
}

export function pickString(p: Pick | null): string {
  return p ? `${p.car}/${p.file}` : '';
}

export function find(cars: CarPresets[], p: Pick | null): { car: CarPresets; preset: Preset } | null {
  const car = p && cars.find((c) => c.id === p.car);
  const preset = car && (car.presets.find((x) => x.file === p.file) ?? car.presets[0]);
  return car && preset ? { car, preset } : null;
}

/** "mech 1" out of `ks_ferrari_296_gt3_preset_296gt3_mech_1_preset_296gt3_visual_1`. */
export function variantLabel(v: string): string {
  const m = v.match(/_mech_(\d+)/);
  return m ? `mechanical variant ${m[1]}` : '';
}

export function presetLabel(p: Preset): string {
  const bits = [p.name];
  if (p.default) bits.push('(default)');
  if (p.saved) bits.push(p.track ? `(saved, ${p.track})` : '(saved)');
  return bits.join(' ');
}

// ---------------------------------------------------------------- page

const STORE = 'laptrace.evosetups';

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function carSelect(cars: CarPresets[], value: string, none: string | null): HTMLSelectElement {
  const sel = el('select', { class: 'es-car' });
  if (none != null) sel.append(el('option', { value: '' }, none));
  const classes = [...new Set(cars.map((c) => c.class))].sort((x, y) => CLASS_ORDER.indexOf(x) - CLASS_ORDER.indexOf(y));
  for (const cls of classes) {
    const g = el('optgroup', { label: cls || 'Other' });
    for (const c of cars.filter((x) => x.class === cls)) g.append(el('option', { value: c.id }, `${c.name} (${c.presets.length})`));
    sel.append(g);
  }
  sel.value = value;
  return sel;
}

function presetSelect(car: CarPresets | undefined, value: string): HTMLSelectElement {
  const sel = el('select', { class: 'es-preset' });
  for (const p of car?.presets ?? []) sel.append(el('option', { value: p.file }, presetLabel(p)));
  if (value) sel.value = value;
  sel.disabled = !car;
  return sel;
}

function readState(cars: CarPresets[]): { a: Pick | null; b: Pick | null; all: boolean; diff: boolean } {
  const q = new URLSearchParams(location.hash.split('?')[1] ?? '');
  let saved: { a?: string; b?: string } = {};
  try { saved = JSON.parse(localStorage.getItem(STORE) ?? '{}'); } catch { /* fresh */ }
  const a = parsePick(q.get('a') ?? saved.a ?? null);
  const b = q.has('a') ? parsePick(q.get('b')) : parsePick(saved.b ?? null);
  const fallback = cars.find((c) => c.id === 'ks_ferrari_296_gt3') ?? cars[0];
  return {
    a: find(cars, a) ? a : fallback ? { car: fallback.id, file: fallback.presets[0].file } : null,
    b: find(cars, b) ? b : null,
    all: q.get('all') === '1',
    diff: q.get('diff') === '1',
  };
}

export async function showEvoSetups(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Reading EVO setups…'));
  let r: Presets;
  try {
    const res = await fetch('/api/evo/presets');
    if (!res.ok) throw new Error(String(res.status));
    r = await res.json();
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not read EVO setups: ${e}`));
    return;
  }
  const head = pageHead({
    title: 'EVO setups',
    crumbs: [{ label: 'EVO', href: '#/evo' }, { label: 'Setups' }],
    sub: 'The presets each car ships with, read from the game. Read-only: nothing here changes a setup.',
    actions: [el('a', { class: 'btn ghost', href: '#/evo/launch' }, 'Launch EVO')],
  });
  if (!r.cars.length) {
    app.replaceChildren(el('div', { class: 'evosetups' }, head, el('p', { class: 'muted' }, r.note ?? 'No presets found in the game.')));
    return;
  }
  const st = readState(r.cars);
  const body = el('div', { class: 'es-body' });
  const bar = el('div', { class: 'es-bar' });

  const go = () => {
    const q = new URLSearchParams();
    if (st.a) q.set('a', pickString(st.a));
    if (st.b) q.set('b', pickString(st.b));
    if (st.all) q.set('all', '1');
    if (st.diff) q.set('diff', '1');
    history.replaceState(null, '', `#/evo/setups?${q}`);
    localStorage.setItem(STORE, JSON.stringify({ a: pickString(st.a), b: pickString(st.b) }));
    draw();
  };

  const draw = () => {
    const A = find(r.cars, st.a);
    const B = find(r.cars, st.b);
    // Controls.
    const carA = carSelect(r.cars, A?.car.id ?? '', null);
    const preA = presetSelect(A?.car, A?.preset.file ?? '');
    const carB = carSelect(r.cars, B?.car.id ?? '', 'Compare with…');
    const preB = presetSelect(B?.car, B?.preset.file ?? '');
    carA.onchange = () => { const c = r.cars.find((x) => x.id === carA.value); st.a = c ? { car: c.id, file: c.presets[0].file } : null; go(); };
    preA.onchange = () => { if (st.a) st.a = { ...st.a, file: preA.value }; go(); };
    carB.onchange = () => { const c = r.cars.find((x) => x.id === carB.value); st.b = c ? { car: c.id, file: c.presets[0].file } : null; go(); };
    preB.onchange = () => { if (st.b) st.b = { ...st.b, file: preB.value }; go(); };
    const allBox = el('input', { type: 'checkbox' });
    allBox.checked = st.all;
    allBox.onchange = () => { st.all = allBox.checked; go(); };
    const diffBox = el('input', { type: 'checkbox' });
    diffBox.checked = st.diff;
    diffBox.onchange = () => { st.diff = diffBox.checked; go(); };
    bar.replaceChildren(
      el('div', { class: 'es-pick a' }, el('span', { class: 'chip a' }, 'A'), carA, preA),
      el('div', { class: 'es-pick b' }, el('span', { class: 'chip b' }, 'B'), carB, preB),
      el('label', { class: 'es-opt' }, allBox, 'Fixed values too'),
      ...(B ? [el('label', { class: 'es-opt' }, diffBox, 'Only differences')] : []),
    );
    if (!A) { body.replaceChildren(el('p', { class: 'muted' }, 'Pick a car.')); return; }
    const groups = buildRows(sideOf(A.car, A.preset), B ? sideOf(B.car, B.preset) : null, { adjustableOnly: !st.all, diffOnly: st.diff && !!B });
    const meta = (x: { car: CarPresets; preset: Preset }, cls: string) =>
      el('div', { class: `es-meta ${cls}` }, el('b', {}, `${x.car.name} · ${x.preset.name}`), ` ${[x.preset.default ? 'the car\'s default' : '', variantLabel(x.preset.variant), x.preset.file].filter(Boolean).join(' · ')}`);
    const diffs = groups.reduce((n, g) => n + g.rows.filter((row) => row.differs).length, 0);
    const cards = groups.map((g) => {
      const t = el('table', { class: 'es-table' });
      t.append(el('thead', {}, el('tr', {}, el('th', {}, 'Setting'), el('th', { class: 'num' }, B ? 'A' : 'Value'), ...(B ? [el('th', { class: 'num' }, 'B'), el('th', { class: 'num' }, 'B − A')] : []))));
      const tb = el('tbody');
      for (const row of g.rows) {
        const val = (c: Cell | null) => el('td', { class: 'num' }, c ? c.text : '—', ...(c?.click ? [el('span', { class: 'es-click' }, c.click)] : []));
        const tr = el('tr', row.differs ? { class: 'differs' } : {}, el('td', {}, row.label, ...(row.where ? [el('span', { class: 'es-where' }, row.where)] : [])), val(row.a));
        if (B) tr.append(val(row.b), el('td', { class: 'num es-delta' }, row.delta || (row.differs ? '≠' : '')));
        tb.append(tr);
      }
      t.append(tb);
      return el('section', { class: 'panel es-group' }, el('h3', {}, g.group), t);
    });
    body.replaceChildren(
      el('div', { class: 'es-metas' }, meta(A, 'a'), ...(B ? [meta(B, 'b'), el('div', { class: 'es-meta' }, diffs ? `${diffs} setting${diffs === 1 ? '' : 's'} differ.` : 'Same values.')] : [])),
      cards.length ? el('div', { class: 'es-grid' }, ...cards) : el('p', { class: 'muted' }, st.all ? 'No values.' : 'Nothing in this preset can be changed in the setup menu. Tick "Fixed values too" to see it all.'),
      el('p', { class: 'hint muted' }, 'Wheels are listed FL, FR, RL, RR in the file order; equal wheels fold into one row. Clicks count from the lowest setting.'),
    );
  };

  app.replaceChildren(el('div', { class: 'evosetups' }, head, bar, body));
  draw();
}
