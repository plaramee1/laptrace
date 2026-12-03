import { describe, expect, it } from 'vitest';
import { at, modelLabel, ranked, sanityLine, signed, type Sanity, type ShadowCorner } from './rlshadow';

const corner = (n: number, items: string[]): ShadowCorner => ({
  n, dir: 'R', apex_m: 0, from_m: 0, to_m: 0, laps: 1, you_brake_m: 100, rl_brake_m: 120, brake_m: 20, you_brake_max: 0.9, rl_brake_max: 0.9,
  you_full_m: 20, rl_full_m: 20, throttle_m: 0, you_steer: 0.2, rl_steer: 0.2, items, text: `T${n}`,
});

const sane: Sanity = {
  frames: 900, missing: 0, steer_min: -0.4, steer_max: 0.5, steer_step_max: 0.05, full_lock: 0, both_pedals: 0,
  same_side: 0.93, steer_corr: 0.8, brakes_with_you: 0.7, gas_with_you: 0.9, problems: [], ok: true,
};

describe('rlshadow words', () => {
  it('signs differences and names missing points', () => {
    expect(signed(15.4)).toBe('+15 m');
    expect(signed(-20)).toBe('−20 m');
    expect(signed(0.2)).toBe('±0 m');
    expect(signed(null)).toBe('—');
    expect(at(null)).toBe('none');
    expect(at(112.4)).toBe('112 m');
  });

  it('says whether the commands are sane', () => {
    expect(sanityLine(sane)).toEqual({ ok: true, text: expect.stringContaining('93 %') });
    const bad = sanityLine({ ...sane, ok: false, problems: ['gas and brake together 12 %', 'jerks the wheel (0.80 in one frame)'] });
    expect(bad.ok).toBe(false);
    expect(bad.text).toBe('Not ready for the real car: gas and brake together 12 %; jerks the wheel (0.80 in one frame).');
  });

  it('labels a model by its run folder', () => {
    expect(modelLabel('/home/user/laptrace-ml/models/2026-12-02/work/rl/evo-kyalami.rl.pt')).toBe('2026-12-02');
    expect(modelLabel('/x/best/a.rl.pt')).toBe('a.rl.pt');
  });

  it('puts corners that differ first, most differences first', () => {
    const r = ranked([corner(1, []), corner(2, ['a']), corner(3, ['a', 'b']), corner(4, ['c'])]);
    expect(r.map((c) => c.n)).toEqual([3, 2, 4, 1]);
  });
});
