import { describe, expect, it } from 'vitest';
import type { Resampled } from './compare';
import { cornerConsistency, fuelUsed, mean, median, stdDev, tyreSeries, tyreTrends } from './sessions';
import { applyFilter } from './filters';
import type { Lap, TyreSummary } from './api';
import { setupSteps } from './setups';
import type { SetupGroup } from './api';

/** A 1 km lap on a 2 m grid: 200 km/h with a V-shaped dip at each corner, braking on the way in. */
function lap(dips: Array<{ at: number; min: number }>): Resampled {
  const d = Array.from({ length: 501 }, (_, i) => i * 2);
  const speed = d.map((x) => 200 - dips.reduce((s, c) => s + Math.max(0, (200 - c.min) * (1 - Math.abs(x - c.at) / 100)), 0));
  const brake = d.map((x) => (dips.some((c) => x >= c.at - 100 && x < c.at) ? 1 : 0));
  const t: number[] = [0];
  for (let i = 1; i < d.length; i++) t.push(t[i - 1] + (2 / (((speed[i] + speed[i - 1]) / 2) / 3.6)) * 1000);
  const zero = d.map(() => 0);
  return { d, t, speed, brake, gas: brake.map((b) => 1 - b), steer: zero, gear: d.map(() => 3), rpm: zero, x: zero, z: zero };
}

describe('mean / stdDev', () => {
  it('uses the sample standard deviation', () => {
    expect(mean([1, 2, 3])).toBe(2);
    expect(stdDev([1, 2, 3])).toBeCloseTo(1);
    expect(stdDev([5])).toBe(0);
    expect(median([3, 1, 2])).toBe(2);
    expect(median([4, 1, 3, 2])).toBe(2.5);
  });
});

describe('cornerConsistency', () => {
  // T1 varies lap to lap; T2 is the same every lap but slower than the reference.
  const laps = [lap([{ at: 300, min: 90 }, { at: 700, min: 80 }]), lap([{ at: 300, min: 70 }, { at: 700, min: 80 }]), lap([{ at: 300, min: 80 }, { at: 700, min: 80 }])];
  const ref = lap([{ at: 300, min: 90 }, { at: 700, min: 95 }]);

  it('finds the corners of the best lap and times each lap through them', () => {
    const s = cornerConsistency(laps[0], laps, ref);
    expect(s.map((c) => c.n)).toEqual([1, 2]);
    expect(s[0].apexD).toBeCloseTo(300, -1);
    expect(s[0].times).toHaveLength(3);
    // The best lap's own time is the fastest through T1.
    expect(s[0].best).toBeCloseTo(s[0].times[0], 6);
    expect(s[0].times[1]).toBeGreaterThan(s[0].times[2]);
    expect(s[0].spreadCost).toBeGreaterThan(0.05);
    expect(s[1].std).toBeLessThan(0.001);
  });

  it('uses the shared corner list and its numbers when there is one', () => {
    const c = (n: number, apex: number) => ({ n, apex, start: apex - 0.05, end: apex + 0.05, dir: 'L' as const, minRadius: 50 });
    const s = cornerConsistency(laps[0], laps, ref, [c(4, 0.3), c(6, 0.7)]);
    expect(s.map((x) => x.n)).toEqual([4, 6]);
    expect(s[0].apexD).toBeCloseTo(300, -1);
  });

  it('calls a varying corner inconsistent and a steady but slower one slow', () => {
    const s = cornerConsistency(laps[0], laps, ref);
    expect(s[0].verdict).toBe('inconsistent');
    expect(s[1].verdict).toBe('slow');
    expect(s[1].slowBy!).toBeGreaterThan(0.08);
    expect(s[1].minSpeedAvg).toBeCloseTo(80, 0);
    expect(s[1].brakeSpreadM).toBeCloseTo(0);
  });

  it('without a reference nothing is slow, and two laps are too few to call inconsistent', () => {
    const s = cornerConsistency(laps[0], laps.slice(0, 2), null);
    expect(s.every((c) => c.verdict === 'ok')).toBe(true);
    expect(s[1].slowBy).toBeNull();
  });
});

describe('fuelUsed', () => {
  it('is the drop from one lap end to the next, unknown after a refuel or a gap', () => {
    const u = fuelUsed([{ fuel: 30 }, { fuel: 27.5 }, { fuel: null }, { fuel: 25 }, { fuel: 40 }, { fuel: 37.6 }]);
    expect(u[0]).toBeNull();
    expect(u[1]).toBeCloseTo(2.5);
    expect(u[2]).toBeNull();
    expect(u[3]).toBeNull();
    expect(u[4]).toBeNull();
    expect(u[5]).toBeCloseTo(2.4);
  });
});

describe('setupSteps', () => {
  const g = (n: number, values: Record<string, string>): SetupGroup =>
    ({ n, values, laps: 1, valid_laps: 1, first_used: n, last_used: n, best_ms: null, best_lap_id: null, avg_ms: null, std_ms: null });
  it('diffs each setup against the one before it', () => {
    const steps = setupSteps([g(1, { PRESSURE_LF: '26', WING_1: '3' }), g(2, { PRESSURE_LF: '27', WING_1: '3' }), g(3, { PRESSURE_LF: '27', WING_1: '5' })]);
    expect(steps[0].diff).toBeNull();
    expect(steps[1].diff!.changed.map((c) => [c.name, c.a, c.b])).toEqual([['Tyre pressure FL', '26', '27']]);
    expect(steps[2].diff!.changed.map((c) => c.key)).toEqual(['WING_1']);
  });
});

describe('tyre trends (#36)', () => {
  const t = (psi: number, core: number): TyreSummary => ({
    psi: { start: [26, 26, 25, 25], end: [psi, psi + 0.5, psi - 1, psi - 0.5], max: [psi, psi, psi, psi] },
    core_c: { start: [60, 60, 60, 60], end: [core, core, core, core], max: [core + 2, core, core, core] },
    wear_end: null,
    brake_max_c: [500, 480, 300, 290],
  });
  const laps = [{ tyres: null }, { tyres: t(27, 80) }, { tyres: t(27.4, 84) }, { tyres: t(27.6, 85) }];

  it('takes one value per wheel per lap, null where a lap has none', () => {
    const s = tyreSeries(laps, (x) => x.psi?.end);
    expect(s).toHaveLength(4);
    expect(s[0]).toEqual([null, 27, 27.4, 27.6]);
    expect(s[2]).toEqual([null, 26, 26.4, 26.6]);
    expect(tyreSeries(laps, (x) => x.core_c?.max)[0]).toEqual([null, 82, 86, 87]);
  });

  it('charts only figures that at least two laps have', () => {
    const titles = tyreTrends(laps).map((c) => c.title);
    expect(titles).toHaveLength(3);
    expect(titles.some((x) => x.startsWith('Wear'))).toBe(false);
    expect(tyreTrends([{ tyres: null }, { tyres: t(27, 80) }])).toEqual([]);
    expect(tyreTrends([{}, {}] as Array<{ tyres?: TyreSummary | null }>)).toEqual([]);
  });
});

describe('partial laps (#35)', () => {
  it('are hidden with out laps in the laps list', () => {
    const base: Lap = { id: 1, game: 'ac', track: 't', layout: '', car: 'c', lap_number: 1, lap_ms: 1, sector_ms: [], valid: false, kind: 'timed',
      invalid_reason: null, track_length_m: 1, sample_count: 1, recorded_at: 0, personal_best: false, has_setup: false, driver: '', source: 'player', tag: null };
    const laps: Lap[] = [{ ...base, id: 1, kind: 'timed', valid: true }, { ...base, id: 2, kind: 'outlap' }, { ...base, id: 3, kind: 'partial' }];
    const f = { track: '', car: '', validOnly: false, hideOutLaps: true, when: 'all' as const, others: true };
    expect(applyFilter(laps, f).map((l) => l.id)).toEqual([1]);
    expect(applyFilter(laps, { ...f, hideOutLaps: false })).toHaveLength(3);
  });
});
