import { describe, expect, it, vi } from 'vitest';
import { cornerLine, drawOffMarkers, fitProjector, labelAt, offLegendText, offText, withoutOffs, type OffEvent } from './limits';

const off = (pos: number, wheel = 3): OffEvent => ({ pos, wheel, kind: 'off', speed_kmh: 121.4, duration_ms: 400, x: pos * 100, z: 0 });

describe('track limits', () => {
  it('keeps excursions away from the lock-up markers', () => {
    const lock = { pos: 0.2, wheel: 0, kind: 'lock' as const, speed_kmh: 180, duration_ms: 200, x: 0, z: 0 };
    expect(withoutOffs([lock, off(0.5)] as Array<{ kind: string }>)).toEqual([lock]);
    expect(withoutOffs(undefined)).toBeUndefined();
  });

  it('says what happened', () => {
    expect(offText(off(0.5, 4))).toBe('4 wheels off, 0.40 s at 121 km/h');
    expect(offText(off(0.5, 0))).toBe('Lap invalidated by the game at 121 km/h');
    expect(cornerLine({ corner: 7, laps: [1, 2, 3, 4] }, 9)).toBe('Turn 7: 4 of 9 laps');
    expect(cornerLine({ corner: 2, laps: [1] }, 1)).toBe('Turn 2: 1 of 1 lap');
  });

  it('legend only when a lap went off', () => {
    expect(offLegendText([], undefined)).toBe('');
    expect(offLegendText([off(0.1), off(0.2)], [])).toBe('✕ track limits  ·  A: 2  ·  B: 0');
  });

  it('draws a cross per excursion, skipping unplaceable ones', () => {
    const ctx = { beginPath: vi.fn(), moveTo: vi.fn(), lineTo: vi.fn(), stroke: vi.fn() } as unknown as CanvasRenderingContext2D;
    const n = drawOffMarkers(ctx, (x) => (x > 50 ? [NaN, 0] : [x, 0]), [off(0.1), off(0.9)], [off(0.2)]);
    expect(n).toBe(2);
  });

  it('labels a corner beside its cuts', () => {
    const c = { corner: 3, x: 0, z: 0 };
    expect(labelAt(c, [{ corner: 3, x: 10, z: 4 }, { corner: 3, x: 20, z: 8 }, { corner: 2, x: 99, z: 99 }])).toEqual([15, 6]);
    expect(labelAt(c, [])).toEqual([0, 0]);
  });

  it('fits the track in the box, +z down the screen', () => {
    const p = fitProjector([0, 100], [0, 50], 220, 120, 10);
    expect(p(0, 0)).toEqual([10, 10]);
    expect(p(100, 50)).toEqual([210, 110]);
    expect(p(0, 50)[1]).toBeGreaterThan(p(0, 0)[1]);
  });
});
