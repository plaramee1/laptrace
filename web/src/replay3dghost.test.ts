import { describe, expect, it } from 'vitest';
import type { Lap } from './api';
import {
  deltaAlong, distAt, ghostOptions, ghostTimeAt, interp, lineGap, lossColor, lossRateAlong, mapOnto, parseRoute, pedalMarkers,
  poseFromResampled, routeHash, speedColor, spotFor, stations, tracksideSpots, tvFov,
} from './replay3dghost';
import { attitude, type Pose } from './replay3dpose';

/** A pose from per-sample rows [t, x, y, z, speed, gear, gas, brake, steer]. */
function pose(rows: number[][]): Pose {
  const col = (k: number) => Float32Array.from(rows.map((r) => r[k]));
  return { n: rows.length, t: col(0), x: col(1), y: col(2), z: col(3), speed: col(4), gear: col(5), gas: col(6), brake: col(7), steer: col(8) };
}

/** Driving +z along x = `lane` at `v` km/h for `len` metres, a sample every 10 ms. */
function straight(len: number, v: number, lane = 0, pedals: (t: number) => [number, number] = () => [1, 0]): Pose {
  const rows: number[][] = [];
  const ms = v / 3.6 / 100; // metres per sample
  for (let i = 0; i * ms <= len; i++) {
    const t = i * 10, [gas, brake] = pedals(t);
    rows.push([t, lane, 0, i * ms, v, 4, gas, brake, 0]);
  }
  return pose(rows);
}

describe('interp', () => {
  it('is linear between points and clamped at the ends', () => {
    const xs = [0, 10, 20], ys = [0, 100, 300];
    expect(interp(xs, ys, 5)).toBe(50);
    expect(interp(xs, ys, 15)).toBe(200);
    expect(interp(xs, ys, -1)).toBe(0);
    expect(interp(xs, ys, 99)).toBe(300);
  });
  it('copes with flat runs', () => {
    expect(interp([0, 5, 5, 10], [0, 1, 2, 3], 5)).toBeGreaterThanOrEqual(1);
  });
});

describe('ghost on the main lap', () => {
  const main = straight(500, 180);
  const att = attitude(main);
  it('maps a ghost a metre to the side onto the same distances', () => {
    const ghost = straight(500, 180, 1);
    const gd = mapOnto(main, att.dist, ghost);
    for (const g of [0, 100, 500, ghost.n - 1]) expect(gd[g]).toBeCloseTo(ghost.z[g], 1);
    expect(lineGap(main, att, ghost, gd)[200]).toBeCloseTo(1, 2); // heading +z, the driver's left is +x
  });
  it('gives the delta: a ghost at 200 km/h gains on 180', () => {
    const ghost = straight(500, 200);
    const gd = mapOnto(main, att.dist, ghost);
    const d = deltaAlong(main, att, ghost, gd);
    // At 500 m: 10.0 s against 9.0 s → +1.0 s (main behind).
    expect(d[main.n - 1]).toBeCloseTo(1.0, 1);
    expect(d[0]).toBeCloseTo(0, 2);
    const rate = lossRateAlong(d, att.dist);
    expect(rate[Math.floor(main.n / 2)]).toBeCloseTo(0.2, 1); // 0.2 s per 100 m
    // Same place: the ghost reaches 250 m at 4.5 s.
    expect(ghostTimeAt(ghost, gd, 250)).toBeCloseTo(4500, -1);
    expect(distAt(main, att, 5000)).toBeCloseTo(250, 0);
  });
  it('never jumps to a part of the track the lap comes back past', () => {
    // Out 200 m along +z, a U-turn 10 m across, and back along x = 10.
    const rows: number[][] = [];
    let t = 0;
    for (let z = 0; z <= 200; z += 0.5) rows.push([(t += 10), 0, 0, z, 150, 3, 1, 0, 0]);
    for (let x = 0.5; x <= 10; x += 0.5) rows.push([(t += 10), x, 0, 200, 80, 2, 0.5, 0, 0]);
    for (let z = 199.5; z >= 0; z -= 0.5) rows.push([(t += 10), 10, 0, z, 150, 3, 1, 0, 0]);
    const m = pose(rows), a = attitude(m);
    const g = pose(rows.map((r) => [r[0], r[1] + (r[1] < 5 ? 0.5 : -0.5), r[2], r[3], ...r.slice(4)]));
    const gd = mapOnto(m, a.dist, g);
    for (let k = 1; k < g.n; k++) expect(gd[k]).toBeGreaterThanOrEqual(gd[k - 1]);
    expect(gd[g.n - 1]).toBeGreaterThan(400); // on the way back, not snapped onto the outward leg
  });
});

describe('pedal markers', () => {
  it('marks brake-on and back-to-full-throttle once each', () => {
    // Full gas to 3 s, brake 3–4 s, coast, full gas again from 5 s.
    const p = straight(400, 150, 0, (t) => (t < 3000 ? [1, 0] : t < 4000 ? [0, 0.9] : t < 5000 ? [0.4, 0] : [1, 0]));
    const m = pedalMarkers(p);
    expect(m.map((x) => x.kind)).toEqual(['brake', 'throttle']);
    expect(p.t[m[0].i]).toBe(3000);
    expect(p.t[m[1].i]).toBe(5000);
  });
  it('ignores a dab that follows straight after the last one', () => {
    const p = straight(400, 150, 0, (t) => (t < 1000 ? [1, 0] : t < 1500 ? [0, 0.8] : t < 1600 ? [0, 0] : t < 2000 ? [0, 0.8] : [1, 0]));
    expect(pedalMarkers(p).filter((x) => x.kind === 'brake')).toHaveLength(1);
  });
});

describe('trackside cameras', () => {
  const p = straight(1000, 150);
  const att = attitude(p);
  it('stands every 140 m beside the road and cuts once the car has passed', () => {
    const s = tracksideSpots(p, att);
    expect(s.length).toBeGreaterThanOrEqual(7);
    expect(Math.abs(s[1].x)).toBeCloseTo(14, 0);
    expect(s[1].y).toBeCloseTo(4.5, 1);
    expect(spotFor(s, 0)).toBe(0);
    expect(spotFor(s, 150)).toBe(1); // 140 m camera: the car is just past it
    expect(spotFor(s, 190)).toBe(2);
    expect(spotFor(s, 99999)).toBe(s.length - 1);
  });
  it('zooms in for a far car', () => {
    expect(tvFov(200)).toBeLessThan(tvFov(20));
    expect(tvFov(1)).toBe(55);
  });
});

describe('colours', () => {
  it('runs slow blue to fast red', () => {
    expect(speedColor(50, 50, 250)[2]).toBeGreaterThan(0.9);
    expect(speedColor(250, 50, 250)[0]).toBe(1);
  });
  it('greens a gain and reds a loss', () => {
    const g = lossColor(-0.3), r = lossColor(0.3);
    expect(g[1]).toBeGreaterThan(g[0]);
    expect(r[0]).toBeGreaterThan(r[1]);
  });
});

describe('stations', () => {
  it('keeps one sample per step plus the ends', () => {
    const d = Float32Array.from({ length: 101 }, (_, i) => i * 0.5);
    const s = stations(d, 5);
    expect(s[0]).toBe(0);
    expect(s[s.length - 1]).toBe(100);
    expect(s.length).toBe(11);
  });
});

describe('routes', () => {
  it('round-trips the ghost and alignment', () => {
    expect(parseRoute('#/replay3d/12')).toEqual({ id: 12, ghost: null, align: 'time' });
    expect(parseRoute('#/replay3d/12?ghost=7&align=dist')).toEqual({ id: 12, ghost: 7, align: 'dist' });
    expect(routeHash({ id: 12, ghost: 7, align: 'dist' })).toBe('#/replay3d/12?ghost=7&align=dist');
    expect(routeHash({ id: 12, ghost: null, align: 'time' })).toBe('#/replay3d/12');
    expect(parseRoute('#/laps')).toBeNull();
  });
});

describe('poseFromResampled', () => {
  it('takes heights from the main lap', () => {
    const main = pose([[0, 0, 5, 0, 100, 3, 1, 0, 0], [10, 0, 7, 100, 100, 3, 1, 0, 0]]);
    const r = { d: [0, 100], t: [0, 9000], speed: [100, 120], gas: [1, 1], brake: [0, 0], steer: [0, 0], gear: [3, 4], rpm: [0, 0], x: [0, 0], z: [0, 100] };
    const p = poseFromResampled(r, main);
    expect(p.n).toBe(2);
    expect(Array.from(p.y)).toEqual([5, 7]);
    expect(p.t[1]).toBe(9000);
  });
});

describe('ghostOptions', () => {
  const lap = (o: Partial<Lap>): Lap => ({
    id: 0, game: 'ac', track: 'monza', layout: '', car: 'bmw', lap_number: 1, lap_ms: 100000, sector_ms: [], valid: true, kind: 'timed',
    invalid_reason: null, track_length_m: 5000, sample_count: 100, recorded_at: 0, personal_best: false, has_setup: false,
    driver: 'me', source: 'player', tag: null, ...o,
  });
  it('offers the compared lap, your best, the RL ghost and the quickest AI drivers', () => {
    const main = lap({ id: 1, lap_ms: 105000 });
    const laps = [
      main,
      lap({ id: 2, lap_ms: 103000, lap_number: 2 }),
      lap({ id: 3, lap_ms: 104000, lap_number: 3 }),
      lap({ id: 4, lap_ms: 99000, source: 'ghost', driver: 'rl' }),
      lap({ id: 5, lap_ms: 98000, source: 'ai', driver: 'Bot A', car: 'ferrari' }),
      lap({ id: 6, lap_ms: 97000, source: 'ai', driver: 'Bot A' }),
      lap({ id: 7, lap_ms: 90000, track: 'spa' }),
      lap({ id: 8, lap_ms: 80000, valid: false }),
    ];
    const o = ghostOptions(main, laps, 3);
    expect(o.map((x) => x.id)).toEqual([3, 2, 4, 6]);
    expect(o[0].label).toMatch(/^Compared lap #3/);
    expect(o[1].label).toMatch(/^Your best · 1:43\.000/);
    expect(o[2].label).toMatch(/^RL ghost/);
  });
});
