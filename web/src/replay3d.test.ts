import { describe, expect, it } from 'vitest';
import { attitude, edgesFromPath, gearLabel, heightsFrom, indexAt, parsePose, ribbon, shownGears, stateAt, type Pose } from './replay3dpose';

/** A pose payload as crates/server/src/replay3d.rs writes it. */
function payload(cols: number[][]): ArrayBuffer {
  const n = cols[0].length;
  const buf = new ArrayBuffer(12 + n * cols.length * 4);
  const dv = new DataView(buf);
  [0x4c, 0x54, 0x50, 0x31].forEach((b, i) => dv.setUint8(i, b));
  dv.setUint32(4, n, true);
  dv.setUint32(8, cols.length, true);
  cols.forEach((c, i) => c.forEach((v, j) => dv.setFloat32(12 + (i * n + j) * 4, v, true)));
  return buf;
}

/**
 * A circle of radius r driven at v km/h, sampled every 10 ms. dir +1 = increasing angle in (x, z):
 * at a = 0 the car is at (r, 0) heading +z, whose left (fz, −fx) = +x points away from the centre — a right-hander.
 */
function circle(r: number, v: number, secs: number, y = (_a: number) => 0, dir = 1): Pose {
  const n = Math.round(secs * 100);
  const cols: number[][] = Array.from({ length: 9 }, () => []);
  for (let i = 0; i < n; i++) {
    const a = (dir * ((v / 3.6) * (i / 100))) / r;
    const vals = [i * 10, r * Math.cos(a), y(a), r * Math.sin(a), v, 3, 1, 0, 0];
    vals.forEach((x, k) => cols[k].push(x));
  }
  return parsePose(payload(cols));
}

function straight(n: number, dx: number, dz: number, dy = 0): Pose {
  const cols: number[][] = Array.from({ length: 9 }, () => []);
  for (let i = 0; i < n; i++) [i * 10, i * dx, i * dy, i * dz, 100, 4, 1, 0, 0].forEach((x, k) => cols[k].push(x));
  return parsePose(payload(cols));
}

describe('parsePose', () => {
  it('reads the columns in order', () => {
    const p = parsePose(payload([[1, 2], [3, 4], [5, 6], [7, 8], [9, 10], [11, 12], [13, 14], [15, 16], [17, 18]]));
    expect(p.n).toBe(2);
    expect([...p.t]).toEqual([1, 2]);
    expect([...p.z]).toEqual([7, 8]);
    expect([...p.steer]).toEqual([17, 18]);
  });
  it('refuses something else', () => {
    expect(() => parsePose(new ArrayBuffer(4))).toThrow();
    expect(() => parsePose(new TextEncoder().encode('{"t_ms":[1]}    ').buffer as ArrayBuffer)).toThrow();
  });
});

describe('attitude', () => {
  it('heading along +z is yaw 0, along +x is +90°', () => {
    expect(attitude(straight(200, 0, 0.3)).yaw[100]).toBeCloseTo(0, 5);
    expect(attitude(straight(200, 0.3, 0)).yaw[100]).toBeCloseTo(Math.PI / 2, 5);
  });
  it('climbing is positive pitch', () => {
    const a = attitude(straight(200, 0, 0.3, 0.03));
    expect(a.pitch[100]).toBeCloseTo(Math.atan2(0.03, 0.3), 3);
  });
  it('a left-hander rolls the body to the right (+), a right-hander the other way', () => {
    const left = attitude(circle(50, 100, 5, () => 0, -1));
    const right = attitude(circle(50, 100, 5));
    const i = 250;
    expect(left.roll[i]).toBeGreaterThan(0);
    expect(right.roll[i]).toBeCloseTo(-left.roll[i], 5);
    // 100 km/h on a 50 m radius is ~1.57 g → ~2.5° of roll.
    expect((left.roll[i] * 180) / Math.PI).toBeCloseTo(1.6 * (100 / 3.6) ** 2 / 50 / 9.81, 1);
  });
  it('keeps the last heading while standing still', () => {
    const cols: number[][] = Array.from({ length: 9 }, () => []);
    for (let i = 0; i < 300; i++) {
      const x = i < 150 ? i * 0.2 : 30;
      [i * 10, x, 0, 0, i < 150 ? 72 : 0, 1, 0, 0, 0].forEach((v, k) => cols[k].push(v));
    }
    const a = attitude(parsePose(payload(cols)));
    expect(a.yaw[299]).toBeCloseTo(Math.PI / 2, 5);
  });
});

describe('stateAt', () => {
  it('interpolates position and clamps to the lap', () => {
    const p = straight(100, 1, 0);
    const a = attitude(p);
    expect(stateAt(p, a, 55).x).toBeCloseTo(5.5, 5);
    expect(stateAt(p, a, -100).x).toBe(0);
    expect(stateAt(p, a, 1e9).x).toBe(99);
  });
  it('turns the short way across ±180°', () => {
    const p = straight(3, 0, 0);
    const a = { yaw: new Float32Array([Math.PI - 0.1, -Math.PI + 0.1, 0]), pitch: new Float32Array(3), roll: new Float32Array(3), dist: new Float32Array(3), gear: new Float32Array(3) };
    expect(Math.abs(stateAt(p, a, 5).yaw)).toBeCloseTo(Math.PI, 3);
  });
  it('indexAt is fractional', () => {
    expect(indexAt(new Float32Array([0, 10, 20]), 15)).toBe(1.5);
  });
});

describe('ribbon', () => {
  it('closes a loop and takes height from the nearest sample', () => {
    const p = circle(100, 120, 18.8, (a) => 5 * Math.sin(a));
    const e = edgesFromPath(p, 6);
    const r = ribbon(e.left, e.right, e.center, p);
    expect(r.closed).toBe(true);
    const n = r.positions.length / 6;
    expect(r.index.length).toBe(n * 6);
    // Width is 12 m between the pair.
    expect(Math.hypot(r.positions[0] - r.positions[3], r.positions[2] - r.positions[5])).toBeCloseTo(12, 1);
    // The quarter point (a = π/2) is ~5 m up.
    const q = e.center.findIndex(([x, z]) => z > 99 && Math.abs(x) < 3);
    expect(r.center[q][1]).toBeGreaterThan(4);
  });
  it('an open strip has one fewer quad', () => {
    const p = straight(500, 0, 0.5);
    const e = edgesFromPath(p);
    const r = ribbon(e.left, e.right, e.center, p);
    expect(r.closed).toBe(false);
    expect(r.index.length).toBe((r.positions.length / 6 - 1) * 6);
  });
  it('heights for points the lap never passed come from their neighbours', () => {
    const p = straight(100, 1, 0, 0.1);
    const h = heightsFrom([[10, 0], [5000, 5000], [50, 0]], p);
    expect(h[0]).toBeCloseTo(1, 3);
    expect(h[1]).toBeCloseTo(1, 3);
    expect(h[2]).toBeCloseTo(5, 3);
  });
});

/** Gear column every 10 ms at 120 km/h from a list of [gear, ms] runs. */
function gears(runs: [number, number][], speed = 120): Pose {
  const g: number[] = [];
  for (const [v, ms] of runs) for (let k = 0; k < ms / 10; k++) g.push(v);
  const n = g.length;
  const cols = [g.map((_, i) => i * 10), g.map((_, i) => i), g.map(() => 0), g.map(() => 0), g.map(() => speed), g, g.map(() => 1), g.map(() => 0), g.map(() => 0)];
  expect(cols[0].length).toBe(n);
  return parsePose(payload(cols));
}

describe('gear readout', () => {
  it('stored gear is the real gear: -1 R, 0 N, 1 first', () => {
    expect([-1, 0, 1, 2, 6].map(gearLabel)).toEqual(['R', 'N', '1', '2', '6']);
  });
  it('a ~250 ms shift neutral at speed shows the gear being engaged (real lap 95: 4 → 0 → 3 at 120 km/h)', () => {
    const p = gears([[4, 300], [0, 250], [3, 300]]);
    const g = shownGears(p);
    expect(g[35]).toBe(3);
    expect(gearLabel(stateAt(p, attitude(p), 400).gear)).toBe('3');
    expect(gearLabel(stateAt(p, attitude(p), 100).gear)).toBe('4');
  });
  it('a real neutral still shows N: long, standing still, or at the ends of the lap', () => {
    expect(shownGears(gears([[2, 300], [0, 2000], [1, 300]]))[100]).toBe(0);
    expect(shownGears(gears([[1, 300], [0, 250], [1, 300]], 0))[35]).toBe(0);
    expect(shownGears(gears([[0, 100], [3, 300]]))[0]).toBe(0);
    expect(shownGears(gears([[3, 300], [0, 100]]))[35]).toBe(0);
  });
});
