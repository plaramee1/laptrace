import { describe, expect, it } from 'vitest';
import { cutAtOff, dnfText, isGhost, parseAutoplay, watchHref } from './ghostplay';

describe('ghost laps', () => {
  it('only the ghost source is a ghost', () => {
    expect(isGhost({ source: 'ghost' })).toBe(true);
    for (const s of ['player', 'ai', 'remote', 'import']) expect(isGhost({ source: s })).toBe(false);
  });
  it('watch opens the compare page against the best, playing', () => {
    expect(watchHref({ id: 42 }, { id: 7 })).toBe('#/compare/7/42?play=1');
    expect(watchHref({ id: 42 }, { id: 7 }, 2)).toBe('#/compare/7/42?play=2');
    expect(watchHref({ id: 42 }, undefined)).toBeNull();
  });
});

describe('parseAutoplay', () => {
  it('asks for nothing without a query', () => {
    expect(parseAutoplay('#/compare/7/42')).toBeNull();
    expect(parseAutoplay('#/compare/7/42?foo=1')).toBeNull();
  });
  it('reads speed, start point and pause', () => {
    expect(parseAutoplay('#/compare/7/42?play=4')).toEqual({ speed: 4, atM: null, pause: false });
    expect(parseAutoplay('#/compare/7/42?play=1&at=1850&pause')).toEqual({ speed: 1, atM: 1850, pause: true });
    expect(parseAutoplay('#/compare/7/42?at=300')).toEqual({ speed: null, atM: 300, pause: false });
  });
  it('ignores a speed the replay does not have and a bad point', () => {
    expect(parseAutoplay('#/compare/7/42?play=3&at=-5')).toEqual({ speed: null, atM: null, pause: false });
    expect(parseAutoplay('#/compare/7/42?play')).toEqual({ speed: null, atM: null, pause: false });
  });
});

describe('DNF ghosts', () => {
  const dnf = { source: 'ghost', valid: false, invalid_reason: 'DNF: off at 4279 m' };
  it('say DNF in place of a lap delta', () => {
    expect(dnfText(dnf)).toBe('B DNF · off at 4279 m');
    expect(dnfText({ ...dnf, valid: true })).toBeNull();
    expect(dnfText({ source: 'player', valid: false, invalid_reason: 'cut' })).toBeNull();
  });
  it('blank traces and delta past the off, keep them before', () => {
    const d = [0, 100, 200, 300, 400];
    const col = () => d.map(() => 1);
    const r = { d, speed: col(), gas: col(), brake: col(), steer: col(), gear: col(), rpm: col() };
    const dl: (number | null)[] = d.map(() => 0.5);
    expect(cutAtOff(dnf, [0, 0.25, 0.5], 400, r, dl)).toBe(200);
    expect(r.speed).toEqual([1, 1, 1, null, null]);
    expect(dl).toEqual([0.5, 0.5, 0.5, null, null]);
  });
  it('leaves a finished lap alone', () => {
    const r = { d: [0, 1], speed: [1, 1], gas: [1, 1], brake: [1, 1], steer: [1, 1], gear: [1, 1], rpm: [1, 1] };
    expect(cutAtOff({ source: 'ghost', valid: true }, [0, 0.1], 10, r, [0, 0])).toBeNull();
    expect(r.speed).toEqual([1, 1]);
  });
});
