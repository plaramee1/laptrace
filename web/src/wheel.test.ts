import { describe, expect, it } from 'vitest';
import { badCorners, fitView, overall, parseWheelHash, project, summary, wheelHash, type CornerHealth, type Finding } from './wheel';

const f = (level: Finding['level']): Finding => ({ key: 'k', level, title: 't', detail: '' });

describe('overall / summary', () => {
  it('takes the worst finding that has data', () => {
    expect(overall([f('ok'), f('info'), f('none')])).toBe('info');
    expect(overall([f('ok'), f('warn')])).toBe('warn');
    expect(overall([f('none')])).toBe('none');
  });
  it('counts what to fix and check', () => {
    expect(summary([f('warn'), f('warn'), f('info'), f('ok')])).toBe('2 to fix, 1 to check');
    expect(summary([f('ok'), f('none')])).toBe('All good');
    expect(summary([f('none')])).toBe('No data yet');
  });
});

describe('hash', () => {
  it('round-trips a car and track, layout optional', () => {
    const p = { game: 'evo', car: 'Ferrari 296 GT3', track: 'kyalami', layout: '' };
    expect(parseWheelHash(wheelHash(p))).toEqual(p);
    expect(parseWheelHash('#/wheel?game=ac&car=x&track=y')).toEqual({ game: 'ac', car: 'x', track: 'y', layout: '' });
    expect(parseWheelHash('#/wheel')).toBeNull();
    expect(parseWheelHash('#/wheel?game=ac')).toBeNull();
  });
});

describe('fitView', () => {
  it('keeps the shape and puts +z down the screen', () => {
    const v = fitView([[0, 0], [100, 0], [100, 50], [0, 50]], 216, 8)!;
    expect(v.scale).toBeCloseTo(2);
    expect(v.h).toBeCloseTo(116);
    const [x0, y0] = project(v, 0, 0);
    const [x1, y1] = project(v, 100, 50);
    expect([x0, y0]).toEqual([8, 8]);
    expect(x1).toBeCloseTo(208);
    expect(y1).toBeGreaterThan(y0);
  });
  it('caps a tall track and shrinks it to fit', () => {
    const v = fitView([[0, 0], [10, 1000]], 100, 0)!;
    expect(v.h).toBeCloseTo(120);
    expect(project(v, 10, 1000)[1]).toBeCloseTo(120);
  });
  it('needs two points', () => expect(fitView([[1, 1]], 100)).toBeNull());
});

describe('badCorners', () => {
  const c = (n: number, clip: number, lock: number): CornerHealth => ({ n, dir: 'L', x: 0, z: 0, clip_s_per_lap: clip, clip_laps: clip > 0 ? 1 : 0, lock_laps: lock });
  it('lists only corners with a problem, most clipping first', () => {
    expect(badCorners([c(1, 0, 0), c(2, 0.2, 0), c(3, 0.8, 0), c(4, 0, 3)]).map((x) => x.n)).toEqual([3, 2, 4]);
  });
});
