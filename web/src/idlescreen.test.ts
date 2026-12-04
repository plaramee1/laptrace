import { describe, expect, it } from 'vitest';
import { DIM_FLOOR, GONE_MS, IdleGate, dimLevel, drift, flagEmoji, initials, lastLine, shownName, DEFAULT_PROFILE } from './idlescreen';

describe('idle screen', () => {
  it('makes flags from two letters', () => {
    expect(flagEmoji('CA')).toBe('🇨🇦');
    expect(flagEmoji('de')).toBe('🇩🇪');
    expect(flagEmoji('')).toBe('');
    expect(flagEmoji('CAN')).toBe('');
  });

  it('prefers the typed name over the game name', () => {
    expect(shownName({ ...DEFAULT_PROFILE, name: ' Pat ' }, 'Player1')).toBe('Pat');
    expect(shownName(DEFAULT_PROFILE, 'Player1')).toBe('Player1');
    expect(shownName(DEFAULT_PROFILE, null)).toBe('');
  });

  it('takes initials', () => {
    expect(initials('Alex Martin')).toBe('AM');
    expect(initials('pat')).toBe('PA');
    expect(initials('')).toBe('');
  });

  it('dims slowly to a floor', () => {
    expect(dimLevel(0)).toBe(1);
    expect(dimLevel(10 * 60_000)).toBeCloseTo(DIM_FLOOR);
    expect(dimLevel(10 * 60 * 60_000)).toBeCloseTo(DIM_FLOOR);
    expect(dimLevel(5 * 60_000)).toBeGreaterThan(DIM_FLOOR);
  });

  it('drifts a little, differently each minute', () => {
    const seen = new Set(Array.from({ length: 8 }, (_, m) => JSON.stringify(drift(m))));
    expect(seen.size).toBe(8);
    for (let m = -3; m < 50; m++) expect(Math.abs(drift(m).x) <= 2 && Math.abs(drift(m).y) <= 2).toBe(true);
  });

  it('describes the last session', () => {
    const now = 10_000_000;
    expect(lastLine(null, now)).toBe('');
    expect(lastLine({ car: 'ks_mazda_mx5', track: 'monza', at_ms: now - 5 * 3_600_000 }, now)).toBe('Last: Mazda MX5 at Monza · 5 h ago');
  });

  describe('gate', () => {
    it('starts idle, goes live on connect, comes back after a minute', () => {
      const g = new IdleGate(0);
      expect(g.update(false, 1000)).toBe(true);
      expect(g.update(true, 2000)).toBe(false);
      expect(g.update(false, 3000)).toBe(false);
      expect(g.update(false, 3000 + GONE_MS - 1)).toBe(false);
      expect(g.update(false, 3000 + GONE_MS)).toBe(true);
      expect(g.idleSince).toBe(3000 + GONE_MS);
    });

    it('a blip of data resets the minute', () => {
      const g = new IdleGate(0);
      g.update(true, 0);
      g.update(false, 10_000);
      g.update(true, 40_000);
      g.update(false, 50_000);
      expect(g.update(false, 50_000 + GONE_MS - 1)).toBe(false);
    });
  });
});
