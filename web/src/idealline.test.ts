import { describe, expect, it } from 'vitest';
import { drawLine, fmtInside, insideOfIdeal, offsetFromLine, type IdealLine } from './idealline';

/** A straight ideal line driven along +z, a point every metre. */
const straight: IdealLine = {
  points: Array.from({ length: 50 }, (_, i) => [0, i] as [number, number]),
  d: Array.from({ length: 50 }, (_, i) => i),
  length: 100,
  source: 'test',
};

describe('offsetFromLine', () => {
  it('is + on the driver\'s left, which is +x when driving +z (left-handed world)', () => {
    expect(offsetFromLine(straight, 2, 20).off).toBeCloseTo(2);
    expect(offsetFromLine(straight, -3, 20).off).toBeCloseTo(-3);
    expect(offsetFromLine(straight, 2, 20).i).toBe(20);
  });
});

describe('insideOfIdeal', () => {
  const lap = (x: number) => ({ d: [0, 2, 4, 6], x: [x, x, x, x], z: [10, 12, 14, 16] });
  it('turns the side into inside/outside for the corner', () => {
    expect(insideOfIdeal(straight, lap(1.5), 4, 'L')).toBeCloseTo(1.5);
    expect(insideOfIdeal(straight, lap(1.5), 4, 'R')).toBeCloseTo(-1.5);
  });
  it('gives nothing far from the line or without a direction', () => {
    expect(insideOfIdeal(straight, lap(80), 4, 'L')).toBeNull();
    expect(insideOfIdeal(straight, lap(1), 4, undefined)).toBeNull();
  });
  it('formats', () => {
    expect(fmtInside(0.1)).toBe('on it');
    expect(fmtInside(1.24)).toBe('1.2 m inside');
    expect(fmtInside(-2)).toBe('2.0 m outside');
  });
});

describe('drawLine', () => {
  it('strokes every point through the projection, closed', () => {
    const pts: [number, number][] = [];
    const ctx = {
      save() {}, restore() {}, setLineDash() {}, beginPath() {}, closePath() {}, stroke() {},
      moveTo(x: number, y: number) { pts.push([x, y]); }, lineTo(x: number, y: number) { pts.push([x, y]); },
    } as unknown as CanvasRenderingContext2D;
    drawLine(ctx, (x, z) => [x * 2, z * 2], straight, 2, []);
    expect(pts.length).toBe(50);
    expect(pts[3]).toEqual([0, 6]);
  });
});
