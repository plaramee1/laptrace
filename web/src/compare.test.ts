import { describe, expect, it } from 'vitest';
import type { LapSamples } from './api';
import { delta, deriveSectors, distanceAxis, grid, lossRate, resample, smoothLine, type Resampled } from './compare';
import { coach, findApexes, tipsFor, type CornerMetrics } from './coach';

function lap(points: Array<[t: number, pos: number, speed: number]>): LapSamples {
  const col = (i: number) => points.map((p) => p[i]);
  const zeros = points.map(() => 0);
  return {
    t_ms: col(0), pos: col(1), speed_kmh: col(2),
    gas: zeros, brake: zeros, steer: zeros, gear: points.map(() => 3), rpm: zeros,
    x: zeros, y: zeros, z: zeros, tyres_out: zeros,
  };
}

describe('distanceAxis', () => {
  it('unwraps a lap that starts just before the line', () => {
    const d = distanceAxis([0.999, 0.0005, 0.5, 0.998], 1000);
    expect(d[0]).toBeCloseTo(-1);
    expect(d[1]).toBeCloseTo(0.5);
    expect(d[3]).toBeCloseTo(998);
  });

  it('never goes backwards', () => {
    const d = distanceAxis([0.1, 0.2, 0.19, 0.3], 100);
    expect(d).toEqual([10, 20, 20, 30]);
  });
});

describe('resample + delta', () => {
  it('B one second slower over the second half gives +1 s at the end', () => {
    const a = lap([[0, 0, 100], [50_000, 0.5, 100], [100_000, 0.999, 100]]);
    const b = lap([[0, 0, 100], [50_000, 0.5, 100], [101_000, 0.999, 100]]);
    const g = grid(999, 1);
    const ra = resample(a, 1000, g);
    const rb = resample(b, 1000, g);
    const dl = delta(ra, rb);
    expect(dl[0]).toBeCloseTo(0);
    expect(dl[Math.round(g.length / 2)]).toBeCloseTo(0, 1);
    expect(dl[dl.length - 1]).toBeCloseTo(1, 2);
  });

  it('interpolates speed between samples', () => {
    const a = lap([[0, 0, 100], [10_000, 0.1, 200]]);
    const r = resample(a, 1000, [0, 50, 100]);
    expect(r.speed).toEqual([100, 150, 200]);
    expect(r.t).toEqual([0, 5000, 10000]);
  });
});

describe('deriveSectors', () => {
  it('splits a lap at the reference lap\'s sector lines', () => {
    // Reference: 3 sectors of 30 s at a constant pace over 900 m.
    const ref = lap([[0, 0, 100], [90_000, 0.9, 100]]);
    // Other lap: 10 % slower everywhere.
    const other = lap([[0, 0, 100], [99_000, 0.9, 100]]);
    const g = grid(900, 1);
    const s = deriveSectors(resample(ref, 1000, g), [30_000, 30_000, 30_000], resample(other, 1000, g), 99_000);
    expect(s).toEqual([33_000, 33_000, 33_000]);
  });
});

describe('lossRate', () => {
  it('is the delta slope in s per 100 m', () => {
    const d = Array.from({ length: 101 }, (_, i) => i * 2); // 0..200 m
    // B loses 0.2 s over the first 100 m, then nothing.
    const dl = d.map((m) => (m <= 100 ? m * 0.002 : 0.2));
    const r = lossRate(dl, d, 20);
    expect(r[25]).toBeCloseTo(0.2); // 50 m: losing 0.2 s per 100 m
    expect(r[90]).toBeCloseTo(0); // 180 m: steady
  });
});

/** A synthetic 1 km lap with one corner at 500 m (speed dips from 200 to `minSpeed`). */
function cornerLap(brakeAt: number, minSpeed: number, throttleAt: number): Resampled {
  const d = Array.from({ length: 501 }, (_, i) => i * 2);
  const speed = d.map((x) => (x < brakeAt ? 200 : x < 500 ? 200 - (200 - minSpeed) * ((x - brakeAt) / (500 - brakeAt)) : Math.min(200, minSpeed + (x - 500) * 0.4)));
  const t: number[] = [0];
  for (let i = 1; i < d.length; i++) t.push(t[i - 1] + (2 / (Math.max(10, speed[i]) / 3.6)) * 1000);
  return {
    d, t, speed,
    gas: d.map((x) => (x < brakeAt || x >= throttleAt ? 1 : 0)),
    brake: d.map((x) => (x >= brakeAt && x < 500 ? 0.9 : 0)),
    steer: d.map(() => 0), gear: d.map((x) => (x > 450 && x < 560 ? 2 : 4)), rpm: d.map(() => 0),
    x: d.map(() => 0), z: d.map(() => 0),
  };
}

describe('coach', () => {
  it('finds the corner and blames the early brake and late throttle', () => {
    const ref = cornerLap(400, 90, 520);
    const you = cornerLap(360, 90, 560);
    const dl = delta(ref, you);
    expect(findApexes(ref.speed, ref.d)).toHaveLength(1);
    const corners = coach(ref, you, dl);
    expect(corners).toHaveLength(1);
    expect(corners[0].apexD).toBeCloseTo(500, -1);
    expect(corners[0].lossS).toBeGreaterThan(0);
    const tips = corners[0].tips.join(' ');
    expect(tips).toContain('40 m earlier');
    expect(tips).toContain('full throttle 40 m later');
  });

  it('calls out over-slowing when you brake later but lose apex speed', () => {
    const ref: CornerMetrics = { brakeAt: 400, peakBrake: 0.9, minSpeed: 95, minSpeedAt: 500, throttleAt: 520, coastM: 0, exitSpeed: 180, apexGear: 2 };
    const you: CornerMetrics = { ...ref, brakeAt: 420, minSpeed: 86 };
    expect(tipsFor(ref, you)[0]).toContain('over-slowing');
  });

  it('says nothing when the laps match', () => {
    const ref = cornerLap(400, 90, 520);
    expect(coach(ref, ref, delta(ref, ref))[0].tips).toEqual([]);
  });
});

describe('smoothLine', () => {
  it('blends a 2 m step in the line', () => {
    const r = cornerLap(400, 90, 520);
    const x = r.d.map((d) => (d < 500 ? 0 : 2));
    const s = smoothLine({ ...r, x }, 8);
    const i = 250; // d = 500
    expect(s.x[i]).toBeGreaterThan(0.5);
    expect(s.x[i]).toBeLessThan(1.5);
    expect(s.x[0]).toBe(0);
    expect(s.x[s.x.length - 1]).toBe(2);
  });
});
