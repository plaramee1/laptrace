import { describe, expect, it, vi } from 'vitest';
import { drawBrakeMarkers, earlyText, lossText, pointCells, refChoices, rowText, type BrakePoint, type BrakeReport, type BrakeRow } from './brakepoints';

const pt = (x: number): BrakePoint => ({ pos: x / 1000, x, z: 0, to_apex_m: 101.6, to_turn_in_m: 38.2, peak: 0.915 });
const row = (over: Partial<BrakeRow> = {}): BrakeRow => ({ n: 1, apex: 0.2, ref: pt(100), lap: pt(86), early_m: 14.2, loss_s: 0.124, ...over });

describe('brake points', () => {
  it('says how early or late and what it cost', () => {
    expect(rowText(row())).toBe('T1: 14 m early, loses 0.12 s');
    expect(rowText(row({ n: 4, early_m: -6, loss_s: -0.05 }))).toBe('T4: 6 m late, gains 0.05 s');
    expect(rowText(row({ early_m: 1.2, loss_s: 0.004 }))).toBe('T1: same point, even');
    expect(rowText(row({ loss_s: null }))).toBe('T1: 14 m early');
    expect(lossText({ loss_s: -0.004 })).toBe('even');
  });

  it('says when one lap does not brake', () => {
    expect(earlyText(row({ lap: null, early_m: null }))).toBe('no braking (best lap does)');
    expect(earlyText(row({ ref: null, early_m: null }), 'lap A')).toBe('lap A does not brake');
  });

  it('shows a brake point', () => {
    expect(pointCells(pt(1))).toEqual(['102 m', '38 m', '92%']);
    expect(pointCells({ ...pt(1), to_turn_in_m: null })[1]).toBe('–');
    expect(pointCells(null)).toEqual(['–', '–', '–']);
  });

  it('measures against the best lap, else lap A, never itself or a virtual lap', () => {
    expect(refChoices(5, 3, 9)).toEqual([9, 3]);
    expect(refChoices(5, 9, 9)).toEqual([9]);
    expect(refChoices(9, 3, 9)).toEqual([3]); // B is the best lap
    expect(refChoices(9, -1, 9)).toEqual([]); // and A is the ideal lap
    expect(refChoices(5, -1, null)).toEqual([]);
  });

  it('draws the reference filled and lap B hollow', () => {
    const fills: unknown[] = [];
    const ctx = { beginPath: vi.fn(), moveTo: vi.fn(), lineTo: vi.fn(), closePath: vi.fn(), stroke: vi.fn(), fillStyle: '', fill(this: { fillStyle: string }) { fills.push(this.fillStyle); } } as unknown as CanvasRenderingContext2D;
    const rep: BrakeReport = { lap_id: 5, ref_id: 9, best_id: 9, rows: [row(), row({ n: 2, lap: null })] };
    expect(drawBrakeMarkers(ctx, (x, z) => [x * 2, z], rep, 'gold')).toBe(3);
    expect(fills).toEqual(['gold', 'gold']);
    expect((ctx.moveTo as ReturnType<typeof vi.fn>).mock.calls.at(-1)).toEqual([172, -7]); // B's diamond, at its own point
    expect(drawBrakeMarkers(ctx, (x, z) => [x, z], { ...rep, ref_id: 5 }, 'gold')).toBe(1); // only itself
    expect(drawBrakeMarkers(ctx, (x, z) => [x, z], null, 'gold')).toBe(0);
  });
});
