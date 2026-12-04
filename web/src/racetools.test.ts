import { describe, expect, it } from 'vitest';
import { fuelAddHtml, fuelAddView, idealHtml, trendChip, trendView } from './racetools';
import type { Plan } from './strategy';

const n = (g: number | null, index = 3) => ({ index, gap_s: 1.5, gain_per_lap_s: g, span_s: 20 });
const plan = (o: Partial<Plan>): Plan => ({
  per_lap_l: 2, fuel_l: 30, tank_l: 60, laps_to_go: 20, lap_ms: 90_000, fuel_to_finish_l: 40, finishes: false,
  spare_l: -10, spare_laps: -5, stops: 1, stints: [15, 5], box_lap: 15, laps_to_box: 7, add_l: 12, margin_laps: 1, ...o,
});

describe('trendView', () => {
  it('shows gains and losses with the seconds per lap', () => {
    expect(trendView(n(0.31))).toEqual({ arrow: '▲', cls: 'rt-gain', text: '+0.31 s/lap' });
    expect(trendView(n(-1.2))).toEqual({ arrow: '▼', cls: 'rt-lose', text: '−1.20 s/lap' });
  });
  it('calls a tiny change holding, and no history measuring', () => {
    expect(trendView(n(0.02))?.text).toBe('holding');
    expect(trendView(n(null))?.text).toBe('measuring');
    expect(trendView(null)).toBeNull();
  });
});

describe('trendChip', () => {
  it('only shows for the car the row names', () => {
    expect(trendChip(n(0.5, 3), 3)).toContain('▲');
    expect(trendChip(n(0.5, 3), 4)).toBe('');
    expect(trendChip(undefined, 4)).toBe('');
  });
});

describe('idealHtml', () => {
  it('formats both and dashes missing ones', () => {
    const h = idealHtml(99_500, null);
    expect(h).toContain('1:39.500');
    expect(h).toContain('–');
  });
});

describe('fuelAddView', () => {
  it('gives laps of fuel and litres to add', () => {
    const v = fuelAddView({ plan: plan({}), measured: true, why: null })!;
    expect(v.laps).toBe('15.0');
    expect(v.add).toBe('12 L');
    expect(v.note).toBe('box in 7 laps');
  });
  it('says no stop when the fuel reaches the flag', () => {
    const v = fuelAddView({ plan: plan({ finishes: true, spare_l: 3.2 }), measured: true, why: null })!;
    expect(v.add).toBe('no stop');
    expect(v.note).toContain('3.2');
  });
  it('shows why there is no plan', () => {
    expect(fuelAddHtml({ plan: null, measured: false, why: 'race only' })).toContain('race only');
    expect(fuelAddView(null)).toBeNull();
  });
});
