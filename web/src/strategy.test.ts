import { describe, expect, it } from 'vitest';
import { renderStrategy, type Plan } from './strategy';

const base: Plan = {
  per_lap_l: 3, fuel_l: 30, tank_l: 60, laps_to_go: 18, lap_ms: null, fuel_to_finish_l: 54, finishes: false,
  spare_l: -24, spare_laps: -8, stops: 1, stints: [9, 9], box_lap: 11, laps_to_box: 9, add_l: 27, margin_laps: 1,
};

describe('strategy panel', () => {
  it('shows the lap to box, the fuel to add and the stints', () => {
    const h = renderStrategy({ plan: base, measured: true, why: null });
    expect(h).toContain('L11');
    expect(h).toContain('in 9 laps');
    expect(h).toContain('27 L');
    expect(h).toContain('9·9');
    expect(h).toContain('3.00 L/lap measured');
    expect(h).not.toContain('st-now');
  });
  it('flags the box lap', () => {
    const h = renderStrategy({ plan: { ...base, laps_to_box: 1 }, measured: false, why: null });
    expect(h).toContain('box this lap');
    expect(h).toContain('st-now');
    expect(h).toContain('from the game');
  });
  it('no stop, and tight inside the margin', () => {
    const ok = renderStrategy({ plan: { ...base, finishes: true, spare_l: 9, spare_laps: 3, stops: 0, box_lap: null, laps_to_box: null, add_l: null }, measured: true, why: null });
    expect(ok).toContain('No stop');
    expect(ok).not.toContain('tight');
    const tight = renderStrategy({ plan: { ...base, finishes: true, spare_l: 1.5, spare_laps: 0.5, stops: 0, box_lap: null, laps_to_box: null, add_l: null }, measured: true, why: null });
    expect(tight).toContain('tight');
  });
  it('says why there is no plan', () => {
    expect(renderStrategy({ plan: null, measured: false, why: 'race only' })).toContain('race only');
  });
});
