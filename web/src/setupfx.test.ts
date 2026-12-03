import { describe, expect, it } from 'vitest';
import { brakeDelta, changeLine, fxHash, movedCorners, parseFxHash, speedDelta, verdict, type CornerFx, type Version } from './setupfx';

const fig = (median: number | null, n = 5) => ({ median, spread: 1, n });
const d = (delta: number, within_noise = false) => ({ delta, noise: 0.4 * 1000, within_noise });
const version = (n: number, o: Partial<Version> = {}): Version => ({
  n, first_used: 0, last_used: 0, laps: 6, valid_laps: 5, off_laps: 0, best_ms: 90_000, best_lap_id: n * 10, lap: fig(90_200),
  changes: [], d_best_ms: null, d_median: null, corner_laps: [1, 2, 3], corners: [], ...o,
});
const corner = (n: number, o: Partial<CornerFx> = {}): CornerFx => ({
  n, apex: n / 10, dir: 'R', entry_kmh: fig(140), min_kmh: fig(80), exit_kmh: fig(140), brake_m: fig(120),
  d_entry: null, d_min: null, d_exit: null, d_brake: null, ...o,
});

describe('setupfx', () => {
  it('round-trips the page hash', () => {
    const c = { game: 'ac', track: 'lilski_road_america', layout: '', car: 'ks_mazda_mx5_cup' };
    expect(fxHash(c)).toBe('#/setupfx?game=ac&track=lilski_road_america&layout=&car=ks_mazda_mx5_cup');
    expect(parseFxHash(fxHash(c))).toEqual(c);
    expect(parseFxHash('#/setupfx?track=x')).toBeNull();
    expect(parseFxHash('#/setups')).toBeNull();
  });

  it('says what the change did to the lap time', () => {
    const prev = version(1);
    expect(verdict(prev, null, 3)).toContain('baseline');
    expect(verdict(version(2, { d_median: d(-1000) }), prev, 3)).toBe('Median lap 1.00 s faster than #1: more than lap-to-lap noise (0.40 s).');
    expect(verdict(version(2, { d_median: d(150, true) }), prev, 3)).toBe('Median lap 0.15 s slower than #1: within lap-to-lap noise (needs more than 0.40 s).');
    expect(verdict(version(2, { d_median: d(-900, true), lap: fig(89_000, 2) }), prev, 3)).toContain('fewer than 3 clean laps');
    expect(verdict(version(2), prev, 3)).toContain('No valid laps');
  });

  it('words the deltas', () => {
    expect(speedDelta(d(9.6))).toBe('+10');
    expect(speedDelta(d(-3.2))).toBe('−3');
    expect(speedDelta(d(0.2))).toBe('±0');
    expect(speedDelta(null)).toBe('');
    expect(brakeDelta(d(-12.4))).toBe('12 m later');
    expect(brakeDelta(d(8))).toBe('8 m earlier');
    expect(brakeDelta(d(0.3))).toBe('same');
    expect(changeLine({ key: 'ARB_FRONT', from: '2', to: '1' })).toBe('Anti-roll bar front 2 → 1');
    expect(changeLine({ key: 'CAMBER_LF', from: null, to: '-20' })).toBe('Camber FL — → -20');
  });

  it('picks the corners that moved beyond noise', () => {
    const v = version(2, { corners: [corner(1, { d_min: d(5, true) }), corner(2, { d_brake: d(-20) }), corner(3)] });
    expect(movedCorners(v).map((c) => c.n)).toEqual([2]);
  });
});
