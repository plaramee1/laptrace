import { describe, expect, it } from 'vitest';
import { blendTexel, BrushIndex, dabsBetween, mirrorDab, rasterStrokes, roundDab, type Dab } from './liverybrush';
import type { MeshPart, Stroke } from './liverymodel';

function quad(p: [number, number, number][], uv: [number, number][], n: [number, number, number]): MeshPart {
  return { texture: 'Skin_00.dds', pos: new Float32Array(p.flat()), nrm: new Float32Array([n, n, n, n].flat()), uv: new Float32Array(uv.flat()), idx: new Uint16Array([0, 1, 2, 0, 2, 3]) };
}
// A bonnet 1.2 m wide, 1 m long, facing up, cut down the middle into two
// islands (the right one mirrored), and a panel 2 cm under it facing down.
const left = quad([[-0.6, 1, 0], [0, 1, 0], [0, 1, 1], [-0.6, 1, 1]], [[0.1, 0.1], [0.4, 0.1], [0.4, 0.6], [0.1, 0.6]], [0, 1, 0]);
const right = quad([[0, 1, 0], [0.6, 1, 0], [0.6, 1, 1], [0, 1, 1]], [[0.9, 0.1], [0.6, 0.1], [0.6, 0.6], [0.9, 0.6]], [0, 1, 0]);
const under = quad([[-0.6, 0.98, 0], [0.6, 0.98, 0], [0.6, 0.98, 1], [-0.6, 0.98, 1]], [[0.1, 0.7], [0.9, 0.7], [0.9, 0.95], [0.1, 0.95]], [0, -1, 0]);
const W = 200, H = 200;
const ix = new BrushIndex([left, right, under], W, H, 0);
const up = (x: number, z: number): Dab => [x, 1, z, 0, 1, 0];
const at = (rgba: Uint8ClampedArray, u: number, v: number) => Array.from(rgba.slice((Math.floor(v * H) * W + Math.floor(u * W)) * 4, (Math.floor(v * H) * W + Math.floor(u * W)) * 4 + 4));
const stroke = (p: Dab[], o: Partial<Stroke> = {}): Stroke => ({ c: '#ff0000', r: 0.05, h: 0.9, p: p.flat(), ...o });

describe('brush on the car', () => {
  it('paints a disc of its radius on the surface it touches, not the panel behind', () => {
    const cov = new Uint8Array(W * H), changed: number[] = [];
    ix.dab(up(-0.3, 0.5), 0.05, 0.98, cov, changed);
    // 0.05 m is 0.025 of u (0.3 u per 0.6 m): about pi * 5^2 texels at 200 px
    const n = cov.reduce((s, c) => s + (c > 0 ? 1 : 0), 0);
    expect(n).toBeGreaterThan(60);
    expect(n).toBeLessThan(100);
    expect(cov[Math.floor(0.35 * H) * W + Math.floor(0.25 * W)]).toBe(255);
    // the panel under it (facing down, 2 cm away) gets nothing
    for (let v = 0.7; v < 0.95; v += 0.005) for (let u = 0.1; u < 0.9; u += 0.005) expect(cov[Math.floor(v * H) * W + Math.floor(u * W)]).toBe(0);
  });

  it('carries on over a UV seam', () => {
    const rgba = new Uint8ClampedArray(W * H * 4);
    rasterStrokes(ix, [stroke([up(0, 0.5)])], rgba);
    // just left of the seam (u 0.395) and just right of it (the mirrored island starts at u 0.9)
    expect(at(rgba, 0.395, 0.35)).toEqual([255, 0, 0, 255]);
    expect(at(rgba, 0.895, 0.35)).toEqual([255, 0, 0, 255]);
  });

  it('paints the other side too in symmetric mode', () => {
    const rgba = new Uint8ClampedArray(W * H * 4);
    rasterStrokes(ix, [stroke([up(-0.3, 0.5)], { s: true })], rgba);
    expect(at(rgba, 0.25, 0.35)[3]).toBe(255);
    expect(at(rgba, 0.75, 0.35)[3]).toBe(255);
    rasterStrokes(ix, [stroke([up(-0.3, 0.5)])], rgba);
    expect(at(rgba, 0.75, 0.35)[3]).toBe(0);
    expect(mirrorDab([0.2, 1, 2, 0.5, 0.5, 0], 0.1)).toEqual([0, 1, 2, -0.5, 0.5, 0]);
  });

  it('erases its own paint; overlapping dabs of one stroke do not build up', () => {
    const rgba = new Uint8ClampedArray(W * H * 4);
    rasterStrokes(ix, [stroke([up(-0.3, 0.5), up(-0.29, 0.5)], { h: 0, c: '#00ff00' })], rgba);
    const once = at(rgba, 0.25, 0.35)[3];
    rasterStrokes(ix, [stroke([up(-0.3, 0.5)], { h: 0, c: '#00ff00' })], rgba);
    expect(at(rgba, 0.25, 0.35)[3]).toBe(once);
    rasterStrokes(ix, [stroke([up(-0.3, 0.5)]), stroke([up(-0.3, 0.5)], { r: 0.02, e: true })], rgba);
    expect(at(rgba, 0.25, 0.35)[3]).toBe(0);
    expect(at(rgba, 0.25 + 0.0375 * 0.5, 0.35)[3]).toBe(255);
  });

  it('blends over what is there', () => {
    const under = new Uint8ClampedArray([0, 0, 255, 255]), out = new Uint8ClampedArray(4);
    blendTexel(out, under, 0, 128, stroke([]), [1, 0, 0]);
    expect(Array.from(out)).toEqual([128, 0, 127, 255]);
    blendTexel(out, under, 0, 255, stroke([], { e: true }), [1, 0, 0]);
    expect(out[3]).toBe(0);
  });

  it('spaces dabs along a drag and rounds them for storing', () => {
    expect(dabsBetween(null, up(0, 0), 0.01)).toHaveLength(1);
    const d = dabsBetween(up(0, 0), up(0.1, 0), 0.01);
    expect(d).toHaveLength(10);
    expect(d[9][0]).toBeCloseTo(0.1);
    expect(dabsBetween(up(0, 0), up(0.005, 0), 0.01)).toHaveLength(0);
    expect(dabsBetween(up(0, 0), up(2, 0), 0.01)).toHaveLength(1); // a jump: no line across the car
    expect(roundDab([0.123456, 1, 2, 0.70711, 0.70711, 0])).toEqual([0.1235, 1, 2, 0.707, 0.707, 0]);
  });
});
