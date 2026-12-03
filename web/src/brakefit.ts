// Fits the pit wall's brake temperatures to the room the Brakes card has (#279).
// The tyre cards above take most of the column, so at 1440x900 the four brake
// cells were ~30 px high while their numbers were sized from the window height
// and drew over the tyres. Here the text size comes from the measured box.
import './pitwallfit.css'; // also the Car column's fuel and strategy rows

export interface BrakeFit {
  /** One row of four cells instead of a 2x2 grid. */
  oneRow: boolean;
  /** Small cells: number and wheel label on one line, no state word or gauge. */
  compact: boolean;
  /** Font size of the temperature, px. */
  fontPx: number;
}

const GAP = 5;
/** Below this the 2x2 grid's cells are too short for a number + label + gauge. */
const GRID_MIN_CELL_H = 52;
const MAX_FONT = 48;
const MIN_FONT = 9;

/** Layout and font size for a Brakes box of `w` x `h` px. */
export function brakeFit(w: number, h: number): BrakeFit {
  if (!(w > 0) || !(h > 0)) return { oneRow: false, compact: true, fontPx: MIN_FONT };
  const gridCellH = (h - GAP) / 2;
  const oneRow = gridCellH < GRID_MIN_CELL_H;
  const cellW = oneRow ? (w - 3 * GAP) / 4 : (w - GAP) / 2;
  const cellH = oneRow ? h : gridCellH;
  const compact = cellH < GRID_MIN_CELL_H;
  // "888°C" is about 2.4 em wide plus padding. Compact cells drop the unit and hold
  // the wheel label instead: "888" ~1.9 em, plus ~30 px of label, gap, padding and border.
  const byW = compact ? (cellW - 30) / 1.9 : (cellW - 12) / 2.4;
  // Full cells: label, number, state word and gauge stack; ~0.45 of the height is the number.
  const byH = compact ? (cellH - 4) * 0.8 : cellH * 0.45;
  const fontPx = Math.max(MIN_FONT, Math.min(MAX_FONT, Math.floor(Math.min(byW, byH))));
  return { oneRow, compact, fontPx };
}

/** Applies brakeFit to the rendered #pw-brakes box. */
export function fitBrakes(box: HTMLElement): void {
  const r = box.getBoundingClientRect();
  const f = brakeFit(r.width, r.height);
  box.classList.toggle('one-row', f.oneRow);
  for (const cell of Array.from(box.querySelectorAll<HTMLElement>('.brake-cell'))) {
    cell.classList.toggle('compact', f.compact);
    const bt = cell.querySelector<HTMLElement>('.bt');
    if (bt) bt.style.fontSize = `${f.fontPx}px`;
  }
}
