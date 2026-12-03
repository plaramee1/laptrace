// Hover card on the compare charts: follows the mouse and shows lap A's and
// lap B's value at the cursor (and B − A), so the lines need not be read
// off the axis.

import type uPlot from 'uplot';
import './chartcard.css';

export interface CardSpec {
  /** Value text for one series, e.g. 123.4 → '123 km/h'. */
  fmt: (v: number) => string;
  /** Series labels in data order (after x); one label = a single line (the delta chart). */
  labels: string[];
  colors: string[];
}

export function fmtKm(m: number): string {
  return `${(m / 1000).toFixed(2)} km`;
}

/** B − A for a two-series chart, signed, in the chart's unit; '' when not two numbers. */
export function diffText(a: number | null | undefined, b: number | null | undefined, fmt: (v: number) => string): string {
  if (a == null || b == null || !Number.isFinite(a) || !Number.isFinite(b)) return '';
  const d = b - a;
  const s = fmt(Math.abs(d));
  return Math.abs(d) < 1e-9 ? `B = A` : `B ${d > 0 ? '+' : '−'}${s}`;
}

/** The card's lines for one cursor position. */
export function cardLines(spec: CardSpec, x: number, values: (number | null | undefined)[]): { head: string; rows: { label: string; color: string; text: string }[]; diff: string } {
  const rows = spec.labels.map((label, i) => {
    const v = values[i];
    return { label, color: spec.colors[i], text: v == null || !Number.isFinite(v) ? '–' : spec.fmt(v) };
  });
  const diff = values.length === 2 ? diffText(values[0], values[1], spec.fmt) : '';
  return { head: fmtKm(x), rows, diff };
}

/** uPlot plugin-ish: attach a hover card to chart `u` (its `over` element). */
export function attachCard(u: uPlot, spec: CardSpec): () => void {
  const card = document.createElement('div');
  card.className = 'chart-card';
  card.hidden = true;
  u.over.append(card);
  let inside = false;
  u.over.addEventListener('mouseenter', () => { inside = true; });
  u.over.addEventListener('mouseleave', () => { inside = false; card.hidden = true; });
  return () => {
    const idx = u.cursor.idx;
    const left = u.cursor.left ?? -1;
    const top = u.cursor.top ?? -1;
    if (!inside || idx == null || left < 0) { card.hidden = true; return; }
    const x = u.data[0][idx] as number;
    const values = spec.labels.map((_, i) => (u.data[i + 1]?.[idx] ?? null) as number | null);
    const l = cardLines(spec, x, values);
    card.replaceChildren();
    const h = document.createElement('div');
    h.className = 'cc-x';
    h.textContent = l.head;
    card.append(h);
    for (const r of l.rows) {
      const row = document.createElement('div');
      row.className = 'cc-row';
      const k = document.createElement('span');
      k.className = 'cc-k';
      k.style.color = r.color;
      k.textContent = r.label;
      const v = document.createElement('span');
      v.className = 'cc-v';
      v.textContent = r.text;
      row.append(k, v);
      card.append(row);
    }
    if (l.diff) {
      const d = document.createElement('div');
      d.className = 'cc-diff';
      d.textContent = l.diff;
      card.append(d);
    }
    card.hidden = false;
    // Beside the cursor, flipped to the left near the right edge, kept inside vertically.
    const w = u.over.clientWidth, hgt = u.over.clientHeight;
    const cw = card.offsetWidth, ch = card.offsetHeight;
    const x0 = left + 14 + cw > w ? left - 14 - cw : left + 14;
    const y0 = Math.min(Math.max(0, top - ch / 2), Math.max(0, hgt - ch));
    card.style.transform = `translate(${Math.round(x0)}px, ${Math.round(y0)}px)`;
  };
}
