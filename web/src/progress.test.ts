import { describe, expect, it } from 'vitest';
import { chartGeom, gainText, linePath, parseProgressHash, progressHash, signedSecs, type Gain, type ProgressPoint } from './progress';

const gain = (delta: number[], by: Gain['by'] = 'sector', sessions = 3): Gain => ({
  from_key: 1, to_key: 9, from_lap_id: 2, to_lap_id: 10, from_ms: 160_000, to_ms: 160_000 + delta.reduce((a, b) => a + b, 0),
  delta_ms: delta.reduce((a, b) => a + b, 0), sessions, by,
  parts: delta.map((d, i) => ({ label: by === 'sector' ? `sector ${i + 1}` : ['first third', 'middle third', 'last third'][i], first_ms: 50_000, latest_ms: 50_000 + d, delta_ms: d })),
});

describe('gainText', () => {
  it('names where most of the time came from', () => {
    expect(gainText(gain([-300, -900, -400]))).toBe('−1.6 s over 3 sessions, most of it in sector 2 (−0.90)');
  });
  it('says "the biggest part" when no part holds half', () => {
    expect(gainText(gain([-400, -500, -400], 'third'))).toBe('−1.3 s over 3 sessions, the biggest part in middle third (−0.50)');
  });
  it('mentions a part that went the other way', () => {
    expect(gainText(gain([-1200, 300, -100]))).toBe('−1.0 s over 3 sessions, most of it in sector 1 (−1.2); lost 0.30 in sector 2');
  });
  it('reads a slower latest session as time lost', () => {
    expect(gainText(gain([100, 500, -200], 'sector', 2))).toBe('+0.40 s over 2 sessions, most of it lost in sector 2 (+0.50); gained 0.20 in sector 3');
  });
  it('calls a tiny change no change, and works without parts', () => {
    expect(gainText(gain([20, -10, 10]))).toBe('No real change over 3 sessions (+0.02 s)');
    expect(gainText({ ...gain([]), delta_ms: -1700, parts: [], by: 'none' })).toBe('−1.7 s over 3 sessions');
  });
});

describe('signedSecs', () => {
  it('uses two decimals below a second', () => {
    expect(signedSecs(-1600)).toBe('−1.6');
    expect(signedSecs(450)).toBe('+0.45');
    expect(signedSecs(0)).toBe('±0.00');
  });
});

describe('progress hash', () => {
  it('round-trips a car/track, including an empty layout and odd characters', () => {
    const c = { game: 'evo', track: 'Kyalami', layout: 'GP', car: 'Ferrari 296 GT3' };
    expect(parseProgressHash(progressHash(c))).toEqual(c);
    const ac = { game: 'ac', track: 'lilski_road_america', layout: '', car: 'ks_mazda_mx5_cup' };
    expect(parseProgressHash(progressHash(ac))).toEqual(ac);
    expect(parseProgressHash('#/progress')).toEqual({});
  });
});

describe('chart', () => {
  const pt = (best: number | null, avg: number | null, pb: number | null): ProgressPoint =>
    ({ key: 1, start_ms: 0, end_ms: 0, lap_count: 1, valid_laps: 1, best_ms: best, best_lap_id: 1, avg_ms: avg, pb_ms: pb });
  it('puts faster times lower, like the session chart, and spreads sessions evenly', () => {
    const g = chartGeom([pt(100_000, 101_000, 100_000), pt(99_000, 100_000, 99_000)], 760, 260)!;
    expect(g.y(99_000)).toBeGreaterThan(g.y(100_000));
    expect(g.x(0)).toBe(64);
    expect(g.x(1)).toBe(760 - 16);
  });
  it('has nothing to draw without times', () => {
    expect(chartGeom([pt(null, null, null)], 760, 260)).toBeNull();
  });
  it('draws a step line for the PB and skips gaps', () => {
    const g = { x: (i: number) => i * 10, y: (v: number) => v };
    expect(linePath([5, null, 3], g)).toBe('M0.0,5.0L20.0,3.0');
    expect(linePath([5, 3], g, true)).toBe('M0.0,5.0H10.0V3.0');
    expect(linePath([null, null], g)).toBe('');
  });
});
