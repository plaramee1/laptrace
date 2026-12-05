import { describe, expect, it } from 'vitest';
import { drawStageEnds, isRally, rallyDamageHtml, stageLine, type Pt } from './rallymap';

// First samples of lap 108 (Loutraki), in AC's frame after the map fix: the
// game writes (0, 0, 0) before the car is placed.
const LAP108_HEAD: Pt[] = [[0, 0], [-2580.4, 283.6], [-2580.4, 283.6], [-2586.1, 285.1]];

function fakeCtx() {
  const calls: string[] = [];
  const ctx = new Proxy({} as Record<string, unknown>, {
    get: (_t, k: string) => (k in _t ? _t[k] : (...a: unknown[]) => { calls.push(`${k}(${a.map((v) => (typeof v === 'number' ? v.toFixed(0) : v)).join(',')})`); }),
    set: (_t, k: string, v) => { _t[k] = v; return true; },
  });
  return { ctx: ctx as unknown as CanvasRenderingContext2D, calls };
}

describe('rally map', () => {
  it('knows the game', () => {
    expect(isRally({ game: 'rally' })).toBe(true);
    expect(isRally({ game: 'ac' })).toBe(false);
    expect(isRally(null)).toBe(false);
  });

  it('drops the (0, 0) placeholder so the line has no spike to the origin', () => {
    expect(stageLine(LAP108_HEAD)).toEqual(LAP108_HEAD.slice(1));
  });

  it('marks the start with S and the finish with a chequered square', () => {
    const { ctx, calls } = fakeCtx();
    drawStageEnds(ctx, [[0, 0], [10, 0], [10, 20]], (x, z) => [x * 2, z * 2], 6);
    expect(calls).toContain('arc(0,0,6,0,6)');
    expect(calls).toContain('fillText(S,0,1)');
    expect(calls).toContain('strokeRect(14,34,12,12)');
    expect(calls.filter((c) => c.startsWith('fillRect('))).toHaveLength(4);
  });

  it('draws nothing for a line of one point', () => {
    const { ctx, calls } = fakeCtx();
    drawStageEnds(ctx, [[1, 1]], (x, z) => [x, z]);
    expect(calls).toEqual([]);
  });

  it('says the game does not publish damage', () => {
    expect(rallyDamageHtml()).toContain('Not published by AC Rally');
  });
});
