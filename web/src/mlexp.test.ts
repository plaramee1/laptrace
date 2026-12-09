import { describe, expect, it } from 'vitest';
import { bestLap, chartData, configText, sortRuns, startLap, statusText, summaryText, type ExpRun } from './mlexp';

const run = (o: Partial<ExpRun>): ExpRun => ({
  experiment: 'e', run: 'r', config: {}, status: 'done', stale: false, started_s: 0, updated_s: 0, update: 0, total: 150,
  points: [], best: null, note: null, ...o,
});
const pt = (update: number, lap_s: number | null) => ({ update, secs: update, lap_s, dist_m: 3000, rand_finished: 3, rand_cars: 6 });

describe('mlexp', () => {
  it('describes the settings', () => {
    expect(configText({})).toBe('defaults');
    expect(configText({ lr: 0.0003, init_std: [-2.5, -1.3, -1.3] })).toBe('lr 0.0003, init std -2.5/-1.3/-1.3');
  });
  it('takes the run verdict as its best lap, else the fastest test so far', () => {
    expect(bestLap(run({ points: [pt(0, 60.92), pt(10, 60.8), pt(20, null)] }))).toBe(60.8);
    expect(bestLap(run({ points: [pt(10, 60.7)], best: { update: 0, lap_s: 60.92 } }))).toBe(60.92);
    expect(bestLap(run({ points: [pt(10, null)] }))).toBeNull();
    expect(startLap(run({ points: [pt(0, null), pt(10, 61)] }))).toBe(61);
  });
  it('says where a run is', () => {
    expect(statusText(run({ status: 'running', update: 40 }))).toBe('update 40 of 150');
    expect(statusText(run({ status: 'running', stale: true }))).toBe('stopped?');
    expect(statusText(run({ status: 'failed' }))).toBe('failed');
  });
  it('lists running runs first, then fastest first', () => {
    const a = run({ run: 'a', best: { update: 1, lap_s: 60.9 } });
    const b = run({ run: 'b', best: { update: 1, lap_s: 60.7 } });
    const c = run({ run: 'c', status: 'running', points: [pt(10, 61.5)] });
    const d = run({ run: 'd' });
    expect(sortRuns([a, d, b, c]).map((r) => r.run)).toEqual(['c', 'b', 'a', 'd']);
    expect(summaryText({ name: 'x', updated_s: 0, runs: [a, b, c, d] })).toBe('3 of 4 done · 1 running');
  });
  it('aligns the runs on the updates any of them was tested at', () => {
    const d = chartData([run({ points: [pt(0, 61), pt(10, 60.9)] }), run({ points: [pt(10, null), pt(20, 60.5)] })]);
    expect(d.x).toEqual([0, 10, 20]);
    expect(d.ys).toEqual([[61, 60.9, null], [null, null, 60.5]]);
  });
});
