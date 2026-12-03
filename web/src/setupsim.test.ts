import { describe, expect, it } from 'vitest';
import { baseLine, gripLine, knobRows, lapS, leadLine, leads, secs, suggestionLine, type Sweep, type Variant } from './setupsim';

const variant = (o: Partial<Variant>): Variant => ({
  knob: 'brake_bias', step: 2, label: '+2 % front', delta_s: -0.2, agree: 0.9, n_paired: 10, finished: 12, finished_base: 12, n: 13,
  follower_delta_s: -0.1, simlap_delta_s: null, confidence: 'high', why: ['90 % of 10 cars agree'], ...o,
});

const sweep = (o: Partial<Sweep> = {}): Sweep => ({
  game: 'evo', track: 'Kyalami', layout: 'GP', car: 'Ferrari 296 GT3', generated: Date.UTC(2026, 11, 3, 12),
  base: { lap_s: 120.057, finished: 10, n: 13, simlap_s: 106.976, follower_pace: 0.95, follower_lap_s: 111.9 },
  noise_floor_s: 0.02, bar_s: 0.1, min_gain_s: 0.1,
  knobs: [
    { key: 'brake_bias', label: 'Brake bias', setting: 'Brake bias', what: 'front share', sensitivity_only: false },
    { key: 'aero', label: 'Downforce', setting: 'Rear wing', what: 'assumed', sensitivity_only: false },
    { key: 'grip', label: 'Tyre grip (pressures)', setting: 'Tyre pressures', what: 'at stake', sensitivity_only: true },
  ],
  not_modelled: [{ key: 'diff', label: 'Differential', why: 'one rear axle' }],
  variants: [
    variant({}),
    variant({ step: -2, label: '-2 % front', delta_s: 0.05, confidence: 'noise' }),
    variant({ knob: 'aero', step: 1, label: '+1 step', delta_s: -0.3, simlap_delta_s: -0.4, follower_delta_s: null }),
    variant({ knob: 'grip', step: 1, label: '+1 % grip', delta_s: -0.5 }),
  ],
  suggestions: [{ knob: 'brake_bias', step: 2, label: 'Brake bias', setting: 'Brake bias', change: '+2 % front', delta_s: -0.2, confidence: 'high', why: ['90 % of 10 cars agree'] }],
  grip_s_per_pct: -0.48,
  caveats: ['The driver has not adapted to the change.'],
  ...o,
});

describe('setupsim', () => {
  it('formats seconds and laps', () => {
    expect(secs(-0.184)).toBe('−0.18 s');
    expect(secs(0.31)).toBe('+0.31 s');
    expect(secs(0)).toBe('±0.00 s');
    expect(secs(null)).toBe('—');
    expect(lapS(120.057)).toBe('2:00.057');
    expect(lapS(null)).toBe('DNF');
  });

  it('says a suggestion in one line', () => {
    expect(suggestionLine(sweep().suggestions[0])).toBe('Brake bias +2 % front: −0.20 s a lap (high confidence)');
    expect(suggestionLine({ ...sweep().suggestions[0], change: '-4 % front', confidence: 'medium' })).toContain('−4 % front');
  });

  it('says what grip is worth, or nothing', () => {
    expect(gripLine(sweep())).toContain('about 0.48 s a lap');
    expect(gripLine(sweep({ grip_s_per_pct: null }))).toBe('');
  });

  it('names the drivers and the bar', () => {
    const b = baseLine(sweep());
    expect(b).toContain('2:00.057 (10 of 13 cars finished)');
    expect(b).toContain('optimal lap 1:46.976');
    expect(b).toContain('line follower at 95 % pace 1:51.900');
    expect(b).toContain('from 0.10 s (noise 0.020 s)');
    expect(baseLine(sweep({ base: { ...sweep().base, follower_pace: null } }))).not.toContain('line follower');
  });

  it('lists a knob\'s steps in order, with the driver columns that have figures', () => {
    const b = knobRows(sweep(), 'brake_bias');
    expect(b.rows.map((v) => v.step)).toEqual([-2, 2]);
    expect([b.fol, b.aero]).toEqual([true, false]);
    const a = knobRows(sweep(), 'aero');
    expect([a.fol, a.aero]).toEqual([false, true]);
    expect(knobRows(sweep(), 'balance').rows).toEqual([]);
  });

  it('lists disputed leads, best per setting, never grip', () => {
    const sw = sweep({
      variants: [
        variant({ knob: 'aero', step: 1, label: '+1 step', delta_s: 0.11, follower_delta_s: -0.16, simlap_delta_s: -0.15, confidence: 'low' }),
        variant({ knob: 'aero', step: 2, label: '+2 steps', delta_s: 0.22, follower_delta_s: -0.3, simlap_delta_s: -0.29, confidence: 'low' }),
        variant({ knob: 'aero', step: -1, label: '-1 step', delta_s: -0.05, follower_delta_s: 0.13, simlap_delta_s: 0.14, confidence: 'low' }),
        variant({ knob: 'brake_bias', step: 2, delta_s: -0.3, follower_delta_s: null, confidence: 'high' }),
        variant({ knob: 'grip', step: -2, label: '-2 % grip', delta_s: -0.19, confidence: 'low' }),
      ],
    });
    const l = leads(sw);
    expect(l.map((v) => [v.knob, v.step])).toEqual([['aero', 2]]);
    expect(leadLine(sw, l[0])).toBe('Rear wing +2 steps: RL driver +0.22 s, line follower −0.30 s, optimal lap −0.29 s');
  });
});
