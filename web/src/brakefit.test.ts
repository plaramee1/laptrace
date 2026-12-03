import { describe, expect, it } from 'vitest';
import { brakeFit } from './brakefit';

// Rough width of a cell's content at a font size, as brakeFit assumes: "888°C",
// or in a compact cell "FL 888" (label, gap, padding and border ~30 px).
const textW = (font: number, compact: boolean) => (compact ? font * 1.9 + 30 : font * 2.4 + 12);

describe('brakeFit (#279)', () => {
  it('fits the squeezed Brakes box at 1440x900: one row, compact, inside the cell', () => {
    const w = 240, h = 34; // the box measured in the README hero screenshot
    const f = brakeFit(w, h);
    expect(f.oneRow).toBe(true);
    expect(f.compact).toBe(true);
    expect(f.fontPx).toBeLessThanOrEqual(h - 4);
    expect(textW(f.fontPx, true)).toBeLessThanOrEqual((w - 15) / 4 + 0.5);
  });
  it('keeps the big 2x2 layout when there is room', () => {
    const f = brakeFit(300, 220);
    expect(f).toMatchObject({ oneRow: false, compact: false });
    expect(f.fontPx).toBeGreaterThanOrEqual(40);
    expect(f.fontPx).toBeLessThanOrEqual(48);
  });
  it('never grows past the cell, whatever the box', () => {
    for (const [w, h] of [[120, 60], [500, 40], [200, 400], [80, 200]]) {
      const f = brakeFit(w, h);
      const cellH = f.oneRow ? h : (h - 5) / 2;
      const cellW = f.oneRow ? (w - 15) / 4 : (w - 5) / 2;
      expect(f.fontPx).toBeLessThanOrEqual(Math.max(9, cellH));
      if (f.fontPx > 9) expect(textW(f.fontPx, f.compact)).toBeLessThanOrEqual(cellW + 0.5);
    }
  });
  it('survives a box that is not laid out yet', () => {
    expect(brakeFit(0, 0).fontPx).toBe(9);
  });
});
