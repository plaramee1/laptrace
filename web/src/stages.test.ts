import { describe, expect, it } from 'vitest';
import { defaultPair, deltaByDistance, fitter, isRally, parseStagesHash, pointsAtDistance, segments, splitLabels, stageHref, stagesHash, timeAtDistance, trendClass, type StageRun } from './stages';

describe('stages hash', () => {
  it('round-trips a stage with its options', () => {
    const r = { track: 'Fakeland Forest Gravel', layout: '', every: 1000, a: 3, b: 7 };
    const h = stagesHash(r);
    expect(h).toBe('#/stages/Fakeland%20Forest%20Gravel?every=1000&a=3&b=7');
    expect(parseStagesHash(h)).toEqual(r);
  });
  it('reads the list and ignores junk', () => {
    expect(parseStagesHash('#/stages')).toEqual({ track: undefined, layout: '', every: undefined, a: undefined, b: undefined });
    expect(parseStagesHash('#/stages/x?a=nope&every=-1')?.a).toBeUndefined();
    expect(parseStagesHash('#/laps')).toBeNull();
    expect(stagesHash({ layout: '' })).toBe('#/stages');
  });
  it('links a rally lap to its stage', () => {
    expect(isRally({ game: 'rally' })).toBe(true);
    expect(isRally({ game: 'ac' })).toBe(false);
    expect(stageHref({ track: 'A B', layout: '' })).toBe('#/stages/A%20B');
  });
});

describe('splits', () => {
  it('labels percent or km splits, the finish last', () => {
    expect(splitLabels([480, 960, 4800], 4800)).toEqual(['10%', '20%', 'Finish']);
    expect(splitLabels([1000, 2000, 4800], 4800, 1000)).toEqual(['1.0 km', '2.0 km', 'Finish']);
    // From the start line (lap 108: the clock starts 224 m into the stage).
    expect(splitLabels([1244.8, 2265.6, 10432], 10208, undefined, 224)).toEqual(['10%', '20%', 'Finish']);
    expect(splitLabels([1224, 2224, 10432], 10208, 1000, 224)).toEqual(['1.0 km', '2.0 km', 'Finish']);
  });
  it('turns cumulative splits into segments', () => {
    expect(segments([10_000, 25_000, null, 60_000])).toEqual([10_000, 15_000, null, null]);
  });
});

describe('compare by distance', () => {
  // 1000 m stage; A at a steady 20 m/s, B 10% slower on the second half.
  const n = 51;
  const a = { t_ms: [...Array(n).keys()].map((i) => i * 1000), pos: [...Array(n).keys()].map((i) => i / 50), x: [...Array(n).keys()].map((i) => i * 20), z: Array(n).fill(0) };
  const b = { t_ms: a.pos.map((p) => (p <= 0.5 ? p * 50_000 : 25_000 + (p - 0.5) * 55_000)), pos: a.pos };

  it('gives the time at each distance, interpolated', () => {
    const t = timeAtDistance(a, 1000, 250);
    expect(t).toEqual([0, 12_500, 25_000, 37_500, 50_000]);
    expect(timeAtDistance({ t_ms: [0, 1000], pos: [0, 0.1] }, 1000, 500)).toEqual([0, null, null]);
  });
  it('B minus A, positive when B is behind', () => {
    const d = deltaByDistance(timeAtDistance(a, 1000, 250), timeAtDistance(b, 1000, 250));
    expect(d.map((v) => Math.round(v!))).toEqual([0, 0, 0, 1250, 2500]);
    expect(trendClass(d[1], d[2])).toBe('even');
    expect(trendClass(d[2], d[3])).toBe('loss');
    expect(trendClass(1000, 500)).toBe('gain');
    expect(trendClass(null, 5)).toBe('even');
  });
  it('places the route and fits it in a box', () => {
    const pts = pointsAtDistance(a, 1000, 500);
    expect(pts).toEqual([[0, 0], [500, 0], [1000, 0]]);
    const fit = fitter(pts, 200, 100, 10);
    expect(fit([0, 0])).toEqual([10, 50]);
    expect(fit([1000, 0])).toEqual([190, 50]);
  });
});

describe('defaultPair', () => {
  const run = (id: number, best: boolean, at: number): StageRun => ({ id, car: 'c', driver: '', source: 'player', ms: 1, valid: true, recorded_at: at, splits: [], best });
  it('best against the latest other run', () => {
    expect(defaultPair([run(1, true, 10), run(2, false, 30), run(3, false, 20)])).toEqual({ a: 1, b: 2 });
    expect(defaultPair([run(1, false, 30), run(2, true, 10)])).toEqual({ a: 2, b: 1 });
    expect(defaultPair([run(1, true, 1)])).toEqual({ a: 1, b: undefined });
  });
});
