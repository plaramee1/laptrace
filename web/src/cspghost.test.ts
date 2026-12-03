import { describe, expect, it } from 'vitest';
import { bodyFor, statusText } from './cspghost';

describe('ghost in AC', () => {
  it('builds the setting for each mode', () => {
    expect(bodyFor('best', '')).toEqual({ mode: 'best', lap_id: null });
    expect(bodyFor('off', '12')).toEqual({ mode: 'off', lap_id: null });
    expect(bodyFor('lap', '#123 ')).toEqual({ mode: 'lap', lap_id: 123 });
    expect(bodyFor('lap', '')).toBeNull();
    expect(bodyFor('lap', 'abc')).toBeNull();
  });

  it('says what AC last asked for', () => {
    expect(statusText(null, 0)).toContain('has not asked');
    const base = { at_ms: 1000, track: 'rt_lime_rock_park', layout: 'no_chicane', car: 'ks_mazda_mx5_cup' };
    const shown = statusText({ ...base, pick: { id: 42, lap_ms: 58123, label: 'My best' }, reason: null }, 4000);
    expect(shown).toBe('AC asked 3 s ago for Lime Rock Park No Chicane, Mazda MX5 Cup — showing My best · 0:58.123 (lap #42).');
    const none = statusText({ ...base, pick: null, reason: 'ghost is off' }, 1000 + 125_000);
    expect(none).toContain('2 min ago');
    expect(none).toContain('no ghost: ghost is off');
  });
});
