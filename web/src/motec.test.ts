import { describe, expect, it } from 'vitest';
import { atDistance, fmtValue, ldUrl, union, type LapLog } from './motec';

const log = (names: string[]): LapLog => ({ file: 'f.ld', start_s: 0, end_s: 100, channels: names.map((name) => ({ name, short: '', unit: 'mm', freq: 200, n: 10 })) });

describe('motec', () => {
  it('puts log values on the distance grid', () => {
    // 4 samples at pos 0, 0.25, 0.5, 0.75 of a 1000 m lap.
    const v = atDistance([0, 0.25, 0.5, 0.75], [0, 10, 20, 30], 1000, [0, 125, 250, 500, 750]);
    expect(v).toEqual([0, 5, 10, 20, 30]);
  });
  it('keeps gaps where the log has none', () => {
    const v = atDistance([0, 0.5, 1], [null, 10, 20], 1000, [0, 100, 400, 750]);
    expect(v[0]).toBeNull();
    expect(v[1]).toBeNull();
    expect(v[2]).toBe(10);
    expect(v[3]).toBe(15);
  });
  it('offers each channel once, never the beacon', () => {
    const u = union(log(['LAP_BEACON', 'SUS_TRAVEL_LF', 'FUEL']), log(['FUEL', 'AERO_HEIGHT0']));
    expect(u.map((c) => c.name)).toEqual(['SUS_TRAVEL_LF', 'FUEL', 'AERO_HEIGHT0']);
    expect(union(null, null)).toEqual([]);
  });
  it('formats values with their unit', () => {
    expect(fmtValue(27.456, 'psi')).toBe('27.5 psi');
    expect(fmtValue(0.0123, '..')).toBe('0.01');
    expect(fmtValue(812.4, 'C')).toBe('812 C');
  });
  it('builds download urls', () => {
    expect(ldUrl('laps', 7)).toBe('/api/laps/7/motec.ld');
    expect(ldUrl('sessions', 3, 'ldx')).toBe('/api/sessions/3/motec.ldx');
  });
});
