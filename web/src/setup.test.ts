import { describe, expect, it } from 'vitest';
import { diffSetups, prettySetupKey } from './setup';

describe('setup', () => {
  it('names keys', () => {
    expect(prettySetupKey('PRESSURE_LF')).toBe('Tyre pressure FL');
    expect(prettySetupKey('WING_1')).toBe('Wing 1');
    expect(prettySetupKey('INTERNAL_GEAR_3')).toBe('Gear 3');
    expect(prettySetupKey('SOMETHING_ODD')).toBe('Something odd');
  });

  it('diffs only real settings', () => {
    const d = diffSetups(
      { WING_1: '3', PRESSURE_LF: '26', 'CAR.MODEL': 'x', ABS: '2' },
      { WING_1: '5', PRESSURE_LF: '26', 'CAR.MODEL': 'x', FUEL: '20' },
    );
    expect(d.changed.map((c) => c.key)).toEqual(['ABS', 'FUEL', 'WING_1']);
    expect(d.same).toBe(1);
  });
});
