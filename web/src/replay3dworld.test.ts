import { describe, expect, it } from 'vitest';
import { bodySections, cabinGlass, frontAngle, loft, ring, WHEELS } from './car3d';
import { band, cornerMarks, cumDist, hillHeight, roadUVs, sharpBends, stepBy, turnAt } from './replay3dworld';
import type { Ribbon } from './replay3dpose';

type P3 = [number, number, number];

/** A circle of radius r, n points, going with increasing angle in (x, z): at a = 0 heading +z, a right-hander. */
const circle = (r: number, n: number, dir = 1): P3[] =>
  Array.from({ length: n }, (_, i) => {
    const a = (dir * i * 2 * Math.PI) / n;
    return [r * Math.cos(a), 0, r * Math.sin(a)];
  });

describe('turnAt', () => {
  it('reads a right-hander and a left-hander from the centre line', () => {
    expect(turnAt(circle(50, 100), 10, true)).toBe('R');
    expect(turnAt(circle(50, 100, -1), 10, true)).toBe('L');
  });
});

describe('stepBy', () => {
  it('walks metres along the line and wraps when closed', () => {
    const line: P3[] = Array.from({ length: 11 }, (_, i) => [0, 0, i * 10]);
    const d = cumDist(line);
    expect(stepBy(d, 2, 30, false)).toBe(5);
    expect(stepBy(d, 2, -50, false)).toBe(0);
    expect(stepBy(d, 9, 30, true)).toBe(2); // 120 m → 20 m round a 100 m loop
  });
});

describe('cornerMarks', () => {
  it('puts the apex kerb on the inside and the exit kerb and gravel outside', () => {
    const c = circle(60, 200);
    const m = cornerMarks(c, true, [{ ia: 50, ie: 70, dir: 'R' }]);
    expect(m.kerbs[0].side).toBe('R');
    expect(m.kerbs[1].side).toBe('L');
    expect(m.gravel[0].side).toBe('L');
    // ±16 m around the apex: point spacing 2πr/200 ≈ 1.88 m → ±8–9 points
    expect(50 - m.kerbs[0].from).toBeGreaterThanOrEqual(8);
    expect(m.kerbs[0].to - 50).toBeLessThanOrEqual(9);
  });
  it('takes the side from the bend when the corner has no direction', () => {
    const m = cornerMarks(circle(60, 200, -1), true, [{ ia: 50, ie: 50, dir: '' }]);
    expect(m.kerbs[0].side).toBe('L');
  });
});

describe('band', () => {
  it('builds even stripes outward of the edge', () => {
    const left: P3[] = Array.from({ length: 11 }, (_, i) => [5, 0, i * 10]);
    const right: P3[] = left.map(([, y, z]) => [-5, y, z]);
    const b = band(left, right, { from: 0, to: 10 }, false, 0, 1, 2);
    expect(b.pos.length / 18).toBe(50); // 100 m in 2 m quads
    // outward of the left edge is +x
    for (let v = 0; v < b.pos.length / 3; v++) expect(b.pos[v * 3]).toBeGreaterThanOrEqual(5);
    expect(Math.max(...Array.from({ length: b.pos.length / 3 }, (_, v) => b.pos[v * 3]))).toBeCloseTo(6);
    expect(b.quad[b.quad.length - 1]).toBe(49);
  });
  it('wraps round a closed loop', () => {
    const c = circle(50, 40);
    const inner = circle(40, 40);
    const all = band(c, inner, { from: 0, to: 0 }, true, 0, 1, 5);
    expect(all.pos.length / 18).toBeGreaterThan(60); // ≈ 314 m / 5
    const wrap = band(c, inner, { from: 38, to: 2 }, true, 0, 1, 1);
    expect(wrap.pos.length).toBeGreaterThan(0);
  });
});

describe('sharpBends', () => {
  it('finds the hairpin of a straight-bend-straight line once', () => {
    const pts: P3[] = [];
    for (let i = 0; i < 50; i++) pts.push([0, 0, i * 4]);
    for (let k = 1; k < 20; k++) { const a = (k / 20) * Math.PI; pts.push([20 - 20 * Math.cos(a), 0, 196 + 20 * Math.sin(a)]); }
    for (let i = 0; i < 50; i++) pts.push([40, 0, 196 - i * 4]);
    const b = sharpBends(pts, false);
    expect(b.length).toBe(1);
    expect(b[0]).toBeGreaterThan(48); // anywhere in the hairpin (points 50–68)
    expect(b[0]).toBeLessThan(70);
  });
});

describe('roadUVs', () => {
  it('runs u across the road and v along it in tiles', () => {
    const road: Ribbon = {
      positions: new Float32Array([5, 0, 0, -5, 0, 0, 5, 0, 14, -5, 0, 14]),
      index: new Uint32Array([0, 1, 2, 1, 3, 2]), closed: false, minY: 0, center: [[0, 0, 0], [0, 0, 14]],
    };
    expect(Array.from(roadUVs(road, 14)).map((x) => +x.toFixed(3))).toEqual([0, 0, 0.714, 0, 0, 1, 0.714, 1]);
  });
});

describe('hillHeight', () => {
  it('stays positive and is periodic', () => {
    for (let a = 0; a < 7; a += 0.1) expect(hillHeight(a)).toBeGreaterThanOrEqual(8);
    expect(hillHeight(0)).toBeCloseTo(hillHeight(2 * Math.PI));
  });
});

describe('car3d', () => {
  it('cuts the arches in over the wheels and leaves the doors alone', () => {
    const secs = bodySections();
    const over = secs.find((s) => Math.abs(s.z - WHEELS.zf) < 1e-6)!;
    const door = secs.find((s) => Math.abs(s.z) < 1e-6)!;
    const low = (s: typeof over) => Math.max(...ring(s).filter((p) => p.y < -0.05).map((p) => Math.abs(p.x)));
    expect(low(over)).toBeLessThan(WHEELS.x - WHEELS.wf / 2); // tyre visible from the side
    expect(low(door)).toBeGreaterThan(0.85);
    // nose first, strictly descending z
    for (let i = 1; i < secs.length; i++) expect(secs[i].z).toBeLessThan(secs[i - 1].z);
  });
  it('builds a closed loft with uvs and a glass group', () => {
    const g = loft(bodySections());
    expect(g.attributes.position.count).toBeGreaterThan(500);
    expect(g.attributes.uv.count).toBe(g.attributes.position.count);
    const top = Array.from({ length: 41 }, (_, k) => k).filter((k) => cabinGlass(3, k) === 0);
    expect(top).toContain(20); // painted roof
    expect(cabinGlass(0, 20)).toBe(1); // windscreen
  });
  it('steers the fronts against the channel sign, clamped', () => {
    expect(frontAngle(0.1)).toBeLessThan(0); // + = right = toward −x
    expect(Math.abs(frontAngle(5))).toBeCloseTo(0.55);
  });
});
