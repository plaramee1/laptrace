import { describe, expect, it } from 'vitest';
import { advance, at, finished, frameAt, indexAtTime, timeAtIndex } from './replay';

// Grid every 2 m; lap A covers each 2 m in 100 ms, lap B in 125 ms (slower).
const ta = Array.from({ length: 11 }, (_, i) => i * 100);
const tb = Array.from({ length: 11 }, (_, i) => i * 125);

describe('indexAtTime', () => {
  it('lands exactly on grid points', () => {
    expect(indexAtTime(ta, 0)).toBe(0);
    expect(indexAtTime(ta, 300)).toBe(3);
    expect(indexAtTime(ta, 1000)).toBe(10);
  });
  it('interpolates between grid points', () => {
    expect(indexAtTime(ta, 350)).toBeCloseTo(3.5);
    expect(indexAtTime(tb, 500)).toBeCloseTo(4);
  });
  it('clamps before the start and after the finish', () => {
    expect(indexAtTime(ta, -50)).toBe(0);
    expect(indexAtTime(ta, 5000)).toBe(10);
  });
  it('handles a lap that starts a hair after zero and flat spots', () => {
    const t = [20, 120, 120, 220];
    expect(indexAtTime(t, 10)).toBe(0);
    expect(indexAtTime(t, 70)).toBeCloseTo(0.5);
    expect(indexAtTime(t, 170)).toBeCloseTo(2.5);
  });
  it('inverts timeAtIndex', () => {
    for (const i of [0, 1.25, 4.5, 9.9, 10]) expect(indexAtTime(tb, timeAtIndex(tb, i))).toBeCloseTo(i);
  });
});

describe('frameAt', () => {
  it('puts the slower car behind by the real gap', () => {
    const f = frameAt(ta, tb, 500);
    expect(f.a).toBeCloseTo(5); // 10 m
    expect(f.b).toBeCloseTo(4); // 8 m: B is 2 m behind at A's 0.5 s
  });
});

describe('advance', () => {
  it('scales wall time by speed', () => {
    expect(advance(1000, 16, 1)).toBe(1016);
    expect(advance(1000, 16, 0.25)).toBe(1004);
    expect(advance(1000, 16, 4)).toBe(1064);
  });
  it('caps a stalled frame so the cars do not jump', () => {
    expect(advance(0, 5000, 1)).toBe(100);
    expect(advance(0, -3, 1)).toBe(0);
  });
  it('steps through a whole lap in real time at 1×', () => {
    let t = 0;
    let frames = 0;
    while (!finished(frameAt(ta, tb, t), 10, 10, 10)) { t = advance(t, 1000 / 60, 1); frames++; }
    // B needs 1.25 s to finish; at 60 fps that is about 75 frames.
    expect(frames).toBeGreaterThanOrEqual(74);
    expect(frames).toBeLessThanOrEqual(76);
  });
});

describe('finished', () => {
  it('waits for the trailing car to reach the end of the range', () => {
    expect(finished(frameAt(ta, tb, 600), 6, 10, 10)).toBe(false); // A at 6, B at 4.8
    expect(finished(frameAt(ta, tb, 750), 6, 10, 10)).toBe(true);
  });
});

describe('at', () => {
  it('interpolates a channel at a fractional index', () => {
    expect(at([0, 10, 20], 1.5)).toBeCloseTo(15);
    expect(at([0, 10, 20], 9)).toBe(20);
  });
});
