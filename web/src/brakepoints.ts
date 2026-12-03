// Brake points per corner on the compare page: where lap B goes on the brake
// against the best lap (or lap A), in metres before the apex and before
// turn-in, the peak brake, and the time lost or gained from there to the next
// apex. Measured by the server (crates/server/src/brakepoints.rs) to the
// track's shared corner list. Markers on the track map, and a table.

import './brakepoints.css';
import { nameOf } from './corners';
import type { TrackCorner } from './cornernames';

export interface BrakePoint {
  /** Lap fraction and world position. */
  pos: number;
  x: number;
  z: number;
  /** Metres before the apex (negative = after it). */
  to_apex_m: number;
  /** Metres before this lap's turn-in; null when there is none. */
  to_turn_in_m: number | null;
  /** 0..1 */
  peak: number;
}

export interface BrakeRow {
  n: number;
  apex: number;
  /** null = no braking for this corner. */
  ref: BrakePoint | null;
  lap: BrakePoint | null;
  /** Metres before the reference's brake point (negative = later). */
  early_m: number | null;
  /** Seconds lost (+) or gained (−) to the next apex. */
  loss_s: number | null;
}

export interface BrakeReport {
  lap_id: number;
  ref_id: number;
  best_id: number | null;
  rows: BrakeRow[];
}

export async function brakeReport(lapId: number, refId?: number): Promise<BrakeReport | null> {
  const r = await fetch(`/api/laps/${lapId}/brakepoints${refId != null ? `?ref=${refId}` : ''}`);
  return r.ok ? ((await r.json()) as BrakeReport) : null;
}

export const BEST_COLOR = '#f5c542';
export const A_COLOR = '#4c9aff';
export const B_COLOR = '#ff8b3d';

/** Closer than this is the same brake point, metres. */
export const SAME_M = 2;

/** "14 m early", "6 m late", "same point", "no braking" (lap B), "best lap does not brake". */
export function earlyText(r: BrakeRow, refName = 'best lap'): string {
  if (!r.lap) return `no braking (${refName} does)`;
  if (!r.ref || r.early_m == null) return `${refName} does not brake`;
  const m = Math.round(Math.abs(r.early_m));
  return m < SAME_M ? 'same point' : `${m} m ${r.early_m > 0 ? 'early' : 'late'}`;
}

/** "loses 0.12 s", "gains 0.05 s", "even" — signs alone would not say which way. */
export function lossText(r: Pick<BrakeRow, 'loss_s'>): string {
  if (r.loss_s == null) return '';
  const s = Math.abs(r.loss_s).toFixed(2);
  return s === '0.00' ? 'even' : `${r.loss_s > 0 ? 'loses' : 'gains'} ${s} s`;
}

/** "T1: 14 m early, loses 0.12 s" */
export function rowText(r: BrakeRow, refName?: string): string {
  const loss = lossText(r);
  return `T${r.n}: ${earlyText(r, refName)}${loss ? `, ${loss}` : ''}`;
}

/** "102 m · 38 m · 92%" parts of one brake point, dashes when there is none. */
export function pointCells(p: BrakePoint | null): [string, string, string] {
  if (!p) return ['–', '–', '–'];
  return [`${Math.round(p.to_apex_m)} m`, p.to_turn_in_m == null ? '–' : `${Math.round(p.to_turn_in_m)} m`, `${Math.round(p.peak * 100)}%`];
}

/**
 * Laps B can be measured against, the default first: the best lap, then lap A
 * when it is a driven lap of its own. Only B itself when there is nothing else.
 */
export function refChoices(bId: number, aId: number, bestId: number | null): number[] {
  const out: number[] = [];
  if (bestId != null && bestId !== bId) out.push(bestId);
  if (aId > 0 && aId !== bId && !out.includes(aId)) out.push(aId);
  return out;
}

/** Filled diamonds: the reference's brake points; hollow ones: lap B's. */
export function drawBrakeMarkers(
  ctx: CanvasRenderingContext2D,
  project: (x: number, z: number) => [number, number],
  rep: BrakeReport | null,
  refColor: string,
): number {
  if (!rep) return 0;
  let n = 0;
  const diamond = (p: BrakePoint, filled: boolean, color: string) => {
    const [x, y] = project(p.x, p.z);
    if (!Number.isFinite(x) || !Number.isFinite(y)) return;
    // Hollow ones a size up, so both show where the laps brake at the same place.
    const size = filled ? 4.5 : 7;
    ctx.beginPath();
    ctx.moveTo(x, y - size);
    ctx.lineTo(x + size, y);
    ctx.lineTo(x, y + size);
    ctx.lineTo(x - size, y);
    ctx.closePath();
    ctx.strokeStyle = '#0e1116';
    ctx.lineWidth = filled ? 2 : 4.5;
    ctx.stroke();
    if (filled) {
      ctx.fillStyle = color;
      ctx.fill();
    } else {
      ctx.strokeStyle = color;
      ctx.lineWidth = 2;
      ctx.stroke();
    }
    n++;
  };
  // With nothing to compare with, the reference is the lap itself: one set of markers.
  const own = rep.ref_id === rep.lap_id;
  if (!own) for (const r of rep.rows) if (r.ref) diamond(r.ref, true, refColor);
  for (const r of rep.rows) if (r.lap) diamond(r.lap, own, own ? BEST_COLOR : B_COLOR);
  return n;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

export interface BrakePanel {
  /** The table, and the line for under the map. */
  section: HTMLElement;
  legend: HTMLElement;
  draw(ctx: CanvasRenderingContext2D, project: (x: number, z: number) => [number, number]): void;
}

/**
 * The compare page's brake points. `lapName` labels a lap id, `redraw` is
 * called when the markers change, `zoomTo` zooms the charts (metres).
 */
export function brakePanel(o: {
  a: { id: number };
  b: { id: number };
  len: number;
  corners: TrackCorner[];
  lapName: (id: number) => string;
  zoomTo: (from: number, to: number) => void;
  redraw: () => void;
}): BrakePanel {
  const section = el('section', { class: 'setup brakepoints' });
  const legend = el('div', { class: 'muted hint' });
  let rep: BrakeReport | null = null;
  let choices: number[] = [];
  const isBest = () => rep != null && rep.ref_id === rep.best_id;
  const refColor = () => (isBest() ? BEST_COLOR : A_COLOR);
  const label = (id: number) => (id === rep?.best_id ? `Best lap (${o.lapName(id)})` : `Lap A (${o.lapName(id)})`);

  const load = async (refId?: number) => {
    let got = await brakeReport(o.b.id, refId).catch(() => null);
    if (got && refId == null) {
      choices = refChoices(o.b.id, o.a.id, got.best_id);
      // Lap B is the best lap: measure it against lap A instead.
      if (choices.length && got.ref_id !== choices[0]) got = (await brakeReport(o.b.id, choices[0]).catch(() => null)) ?? got;
    }
    if (got || refId == null) rep = got;
    show();
    o.redraw();
  };

  const show = () => {
    section.replaceChildren();
    legend.replaceChildren();
    if (!rep) return; // no corner list, or no samples: no panel
    const own = rep.ref_id === rep.lap_id;
    const refName = isBest() ? 'best lap' : 'lap A';
    const head = el('div', { class: 'bp-head' }, el('h3', {}, 'Brake points'));
    if (!own) {
      const pick = el('select', { 'aria-label': 'Measure lap B against' }, ...choices.map((id) => el('option', { value: String(id) }, label(id))));
      pick.value = String(rep.ref_id);
      pick.onchange = () => void load(Number(pick.value));
      head.append(el('label', { class: 'muted' }, `Lap B (${o.lapName(o.b.id)}) against `, pick));
    }
    section.append(head);
    if (rep.rows.length === 0) {
      section.append(el('p', { class: 'muted' }, 'No braking found on these laps.'));
      return;
    }
    const groups = el('tr', { class: 'bp-groups' }, el('th', {}, ''));
    const cols = el('tr', {}, el('th', {}, 'Corner'));
    const group = (name: string, cls: string) => {
      groups.append(el('th', { colspan: '3', class: cls }, name));
      for (const h of ['Before apex', 'Before turn-in', 'Peak brake']) cols.append(el('th', { class: 'num' }, h));
    };
    if (!own) {
      group(isBest() ? 'Best lap' : 'Lap A', isBest() ? 'bp-best' : 'bp-a');
      group('Lap B', 'bp-b');
      groups.append(el('th', { colspan: '2' }, `Lap B vs ${refName}`));
      cols.append(el('th', {}, 'Braked'), el('th', { title: 'From the first of the two brake points to the next apex' }, 'To next apex'));
    } else group('This lap', 'bp-best');
    const t = el('table', { class: 'sectors bp-table' }, groups, cols);
    for (const r of rep.rows) {
      const name = nameOf(o.corners, r.n);
      const tr = el('tr', {}, el('td', {}, `T${r.n}`, name ? el('span', { class: 'muted' }, ` ${name}`) : ''));
      for (const p of own ? [r.lap] : [r.ref, r.lap]) for (const c of pointCells(p)) tr.append(el('td', { class: 'num' }, c));
      if (!own) {
        const cls = r.loss_s == null || Math.abs(r.loss_s) < 0.02 ? '' : r.loss_s > 0 ? 'slower' : 'faster';
        tr.append(el('td', {}, earlyText(r, refName)), el('td', { class: cls }, lossText(r)));
        tr.title = rowText(r, refName);
      }
      tr.onclick = () => o.zoomTo(Math.max(0, r.apex * o.len - 250), Math.min(o.len, r.apex * o.len + 100));
      t.append(tr);
    }
    section.append(t, el('p', { class: 'muted hint' },
      `Brake point = where the brake first passes 10%.${own ? '' : ' Time lost or gained runs from the first of the two brake points to the next apex (the line after the last corner).'} Click a corner to zoom the charts to it.`));
    const mark = (text: string, color: string) => el('span', { style: `color:${color}` }, text);
    legend.append('Brake points: ', ...(own ? [mark('◆ this lap', BEST_COLOR)] : [mark(`◆ ${refName}`, refColor()), '  ', mark('◇ lap B', B_COLOR)]));
  };

  void load();
  return { section, legend, draw: (ctx, project) => void drawBrakeMarkers(ctx, project, rep, refColor()) };
}
