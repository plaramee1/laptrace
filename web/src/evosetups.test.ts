import { describe, expect, it } from 'vitest';
import { buildRows, click, fmtDelta, fmtValue, parsePick, presetLabel, splitKey, variantLabel, type Limit, type Preset, type Side } from './evosetups';

const lim = (o: Partial<Limit> = {}): Limit => ({ step: 0, min: 0, max: 0, adjustable: true, clicks: false, negative: false, unit: '', digits: null, lut: [], ...o });

// Values as the server decodes the 296 GT3 "safe" preset (subset).
const SAFE: Record<string, number> = {
  'alignments[0].pressure': 24.5, 'alignments[1].pressure': 24.5, 'alignments[2].pressure': 24, 'alignments[3].pressure': 24,
  'alignments[0].camber': -3, 'alignments[1].camber': -3, 'alignments[2].camber': -2.5, 'alignments[3].camber': -2.5,
  'mechanical_balance.arbs[0]': 56800, 'mechanical_balance.arbs[1]': 40028,
  'mechanical_balance.brakes.front_bias': 58.8,
  'aero.rear_wing_angle': 8,
  'fuel_strategy.fuel': 30,
  'dampers[0].fast_bump': 8000, 'dampers[1].fast_bump': 8000, 'dampers[2].fast_bump': 7000, 'dampers[3].fast_bump': 7000,
};
const LIMITS: Record<string, Limit> = {
  'alignments[0].pressure': lim({ step: 0.1, min: 20, max: 35, unit: 'PSI', digits: 2 }),
  'alignments[1].pressure': lim({ step: 0.1, min: 20, max: 35, unit: 'PSI', digits: 2 }),
  'alignments[2].pressure': lim({ step: 0.1, min: 20, max: 35, unit: 'PSI', digits: 2 }),
  'alignments[3].pressure': lim({ step: 0.1, min: 20, max: 35, unit: 'PSI', digits: 2 }),
  'alignments[0].camber': lim({ step: 0.1, min: -4.5, max: -2.5, unit: 'DEG', digits: 2 }),
  'alignments[1].camber': lim({ step: 0.1, min: -4.5, max: -2.5, unit: 'DEG', digits: 2 }),
  'alignments[2].camber': lim({ step: 0.1, min: -3.5, max: -1.5, unit: 'DEG', digits: 2 }),
  'alignments[3].camber': lim({ step: 0.1, min: -3.5, max: -1.5, unit: 'DEG', digits: 2 }),
  'mechanical_balance.arbs[0]': lim({ step: 1, min: 1, max: 7, clicks: true, lut: [[1, 48100], [2, 49200], [3, 52400], [4, 56800], [5, 62200], [6, 66000], [7, 69800]] }),
  'mechanical_balance.arbs[1]': lim({ step: 1, min: 1, max: 7, clicks: true, lut: [[1, 29600], [2, 30700], [3, 33700], [4, 39900], [5, 48100], [6, 57400], [7, 60500]] }),
  'mechanical_balance.brakes.front_bias': lim({ step: 0.2, min: 50, max: 80 }),
  'aero.rear_wing_angle': lim({ step: 1, min: -2, max: 10, unit: 'deg' }),
  'fuel_strategy.fuel': lim({ step: 1, min: 1, max: 120 }),
  'dampers[0].fast_bump': lim({ adjustable: false, step: 1000, min: 2000, max: 20000, unit: 'Ns/m' }),
};
const A: Side = { values: SAFE, limits: LIMITS };

describe('EVO setups', () => {
  it('splits a key into setting and wheel', () => {
    expect(splitKey('alignments[2].camber')).toEqual({ base: 'alignments.camber', i: 2 });
    expect(splitKey('fuel_strategy.fuel')).toEqual({ base: 'fuel_strategy.fuel', i: 0 });
  });

  it('formats values with the game units', () => {
    expect(fmtValue('alignments.pressure', 24.5, LIMITS['alignments[0].pressure'])).toBe('24.50 psi');
    expect(fmtValue('alignments.camber', -3, LIMITS['alignments[0].camber'])).toBe('-3.00°');
    expect(fmtValue('mechanical_balance.brakes.front_bias', 58.8, LIMITS['mechanical_balance.brakes.front_bias'])).toBe('58.8%');
    expect(fmtValue('alignments.camber', -2.6, lim({ unit: 'Deg', digits: 1 }))).toBe('-2.6°');
    expect(fmtValue('fuel_strategy.fuel', 30, LIMITS['fuel_strategy.fuel'])).toBe('30 L');
    expect(fmtValue('suspensions.wheel_rate', 300000, lim({ unit: 'N/m' }))).toBe('300,000 N/m');
    expect(fmtValue('suspensions.bump_stop_up.range', -0.037, null)).toBe('-37 mm');
    expect(fmtValue('mechanical_balance.steer_ratio', 14.3, lim({ step: 1, min: 11.3, max: 17.3 }))).toBe('14.3');
  });

  it('finds the menu click', () => {
    expect(click(56800, LIMITS['mechanical_balance.arbs[0]'])).toEqual({ n: 4, of: 7 });
    expect(click(40028, LIMITS['mechanical_balance.arbs[1]'])).toEqual({ n: 4, of: 7 });
    expect(click(24, lim({ clicks: true, step: 1, min: 1, max: 59 }))).toEqual({ n: 24, of: 59 });
    expect(click(24.5, LIMITS['alignments[0].pressure'])).toBeNull();
  });

  it('groups a preset and folds equal wheels', () => {
    const g = buildRows(A, null, { adjustableOnly: true, diffOnly: false });
    expect(g.map((x) => x.group)).toEqual(['Tyres', 'Aero', 'Suspension', 'Brakes', 'Fuel']);
    const tyres = g[0].rows.map((r) => `${r.label} ${r.where} ${r.a?.text}`);
    expect(tyres).toEqual(['Pressure front 24.50 psi', 'Pressure rear 24.00 psi', 'Camber front -3.00°', 'Camber rear -2.50°']);
    const arb = g.find((x) => x.group === 'Suspension')!.rows;
    expect(arb.map((r) => [r.where, r.a?.click])).toEqual([['front', 'click 4/7'], ['rear', 'click 4/7']]);
    // fixed values only on request
    expect(g.some((x) => x.group === 'Dampers')).toBe(false);
    const all = buildRows(A, null, { adjustableOnly: false, diffOnly: false });
    expect(all.find((x) => x.group === 'Dampers')!.rows.map((r) => r.where)).toEqual(['front', 'rear']);
  });

  it('diffs two presets', () => {
    const wet: Side = { values: { ...SAFE, 'aero.rear_wing_angle': 10, 'alignments[0].pressure': 23.5 }, limits: LIMITS };
    const g = buildRows(A, wet, { adjustableOnly: true, diffOnly: true });
    const rows = g.flatMap((x) => x.rows.map((r) => `${r.label} ${r.where}: ${r.a?.text} → ${r.b?.text} (${r.delta})`));
    expect(rows).toEqual([
      'Pressure FL: 24.50 psi → 23.50 psi (−1.00)',
      'Pressure FR: 24.50 psi → 24.50 psi ()',
      'Rear wing : 8° → 10° (+2)',
    ].filter((x) => !x.includes('()')));
    expect(fmtDelta('alignments.camber', -3, -2.8, LIMITS['alignments[0].camber'])).toBe('+0.20');
    expect(fmtDelta('alignments.static_camber', -0.2093, -0.2091, null)).toBe('');
    const noise: Side = { values: { 'alignments[0].static_camber': -0.20931 }, limits: null };
    const noise2: Side = { values: { 'alignments[0].static_camber': -0.20929 }, limits: null };
    expect(buildRows(noise, noise2, { adjustableOnly: false, diffOnly: true })).toEqual([]);
  });

  it('folds front-only settings and reads missing zeros', () => {
    const caster: Limit = lim({ clicks: true, step: 0.005, min: -0.082, max: -0.032, unit: 'DEG' });
    const side: Side = {
      values: { 'alignments[0].caster': -0.067, 'alignments[1].caster': -0.067 },
      limits: { 'alignments[0].caster': caster, 'alignments[1].caster': caster, 'alignments[0].compound': lim({ step: 1, min: 0, max: 1 }) },
    };
    const wet: Side = { ...side, values: { ...side.values, 'alignments[0].compound': 1 } };
    const rows = buildRows(side, wet, { adjustableOnly: true, diffOnly: false })[0].rows;
    expect(rows.map((r) => `${r.label} ${r.where} ${r.a?.text} ${r.b?.text}`)).toEqual(['Compound FL 0 1', 'Caster front -0.067° -0.067°']);
  });

  it('diffs two cars, keeping settings only one has', () => {
    const mx5: Side = { values: { 'alignments[0].pressure': 28, 'alignments[1].pressure': 28, 'alignments[2].pressure': 28, 'alignments[3].pressure': 28 }, limits: null };
    const g = buildRows(A, mx5, { adjustableOnly: true, diffOnly: false });
    const wing = g.find((x) => x.group === 'Aero')!.rows[0];
    expect([wing.a?.text, wing.b, wing.differs]).toEqual(['8°', null, true]);
  });

  it('reads picks and labels', () => {
    expect(parsePick('ks_ferrari_296_gt3/ks_ferrari_296_gt3_safe.carsetup')).toEqual({ car: 'ks_ferrari_296_gt3', file: 'ks_ferrari_296_gt3_safe.carsetup' });
    expect(parsePick('nope')).toBeNull();
    expect(variantLabel('ks_ferrari_296_gt3_preset_296gt3_mech_1_preset_296gt3_visual_1')).toBe('mechanical variant 1');
    const p: Preset = { file: 'a', name: 'Safe', default: true, saved: false, track: '', limits: '', variant: '', values: {} };
    expect(presetLabel(p)).toBe('Safe (default)');
    expect(presetLabel({ ...p, default: false, saved: true, track: 'kyalami' })).toBe('Safe (saved, kyalami)');
  });
});
