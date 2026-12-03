import { describe, expect, it } from 'vitest';
import type { SessionDetail } from './api';
import type { Corner } from './coach';
import type { Resampled } from './compare';
import { buildFindings, citeLines, tipPair, tipsFrom } from './debrief';
import type { CornerStat } from './sessions';

const detail = (over: Partial<SessionDetail> = {}): SessionDetail => ({
  key: 1, game: 'ac', track: 'ks_lime_rock', layout: 'full', car: 'ks_porsche_911_gt3_rs', track_length_m: 2400,
  start_ms: 0, end_ms: 1, lap_count: 10, valid_laps: 8, best_ms: 59412, best_lap_id: 5, avg_ms: 60102.4, std_ms: 512.3,
  laps: [], personal_best_id: 2, personal_best_ms: 58990, setups: 1, ...over,
});

const stat = (n: number, over: Partial<CornerStat> = {}): CornerStat => ({
  n, startD: 0, apexD: 100 * n, endD: 0, times: [4.1, 4.3], best: 4.1234, avg: 4.2345, std: 0.0789, spreadCost: 0.1111,
  ref: null, slowBy: null, brakeSpreadM: 13.27, minSpeedSpread: 2.345, minSpeedAvg: 87.66, verdict: 'inconsistent', ...over,
});

const lap = (tag: number): Resampled => ({ d: [tag], t: [], speed: [], gas: [], brake: [], steer: [], gear: [], rpm: [], x: [], z: [] });

describe('buildFindings', () => {
  it('sends stats and corners as plain numbers, rounded, with pretty names', () => {
    const f = buildFindings(detail(), [stat(1), stat(2, { slowBy: 0.1234, verdict: 'slow', brakeSpreadM: null })], [], 'your best ever (0:58.990)');
    expect(f.track).toBe('Lime Rock Full');
    expect(f.car).toBe('Porsche 911 GT3 Rs');
    expect(f.personal_best_ms).toBe(58990);
    expect(f.corners[0]).toEqual({
      n: 1, name: null, best_s: 4.123, avg_s: 4.235, std_s: 0.079, spread_cost_s: 0.111,
      brake_spread_m: 13.3, min_speed_avg: 87.7, min_speed_spread: 2.35, slow_by_s: null, verdict: 'inconsistent',
    });
    expect(f.corners[1].slow_by_s).toBe(0.123);
    expect(f.corners[1].brake_spread_m).toBeNull();
    expect(f.reference).toBe('your best ever (0:58.990)');
  });
  it('leaves the best ever out when this session holds it', () => {
    expect(buildFindings(detail({ personal_best_id: 5 }), [], [], '').personal_best_ms).toBeNull();
  });
  it('never sends samples', () => {
    const json = JSON.stringify(buildFindings(detail(), [stat(1)], [], ''));
    expect(json).not.toMatch(/"times"|"speed"|"laps"/);
  });
});

describe('tipsFrom', () => {
  const corner = (n: number, lossS: number, tips: string[]) => ({ n, lossS, tips }) as unknown as Corner;
  it('keeps the top tip of each losing corner, costliest first', () => {
    const t = tipsFrom([corner(1, 0.05, ['a', 'b']), corner(2, -0.1, ['gain']), corner(3, 0.2, ['c']), corner(4, 0.3, [])]);
    expect(t).toEqual([
      { n: 3, name: null, loss_s: 0.2, text: 'c' },
      { n: 1, name: null, loss_s: 0.05, text: 'a' },
    ]);
  });
});

describe('tipPair', () => {
  it('uses the reference when there is one', () => {
    const best = lap(1), ref = lap(9);
    expect(tipPair({ best, laps: [best], lapMs: [60000], ref, refName: 'PB' })).toEqual({ ref, you: best, refName: 'PB' });
  });
  it('otherwise compares the most typical lap against the session best', () => {
    const best = lap(1), a = lap(2), b = lap(3), c = lap(4);
    const p = tipPair({ best, laps: [a, best, b, c], lapMs: [61000, 59000, 60100, 64000], ref: null, refName: '' });
    expect(p?.ref).toBe(best);
    expect(p?.you).toBe(a);
    expect(p?.refName).toBe('your best lap of this session');
  });
  it('is null with only the best lap', () => {
    const best = lap(1);
    expect(tipPair({ best, laps: [best], lapMs: [1], ref: null, refName: '' })).toBeNull();
  });
});

describe('citeLines', () => {
  it('pulls fact ids out of each line', () => {
    expect(citeLines('1. Brake later into T2 [F4, F7].\n\n2. **Carry speed** [F5]\n3. Plain')).toEqual([
      { text: '1. Brake later into T2.', cites: ['F4', 'F7'] },
      { text: '2. Carry speed', cites: ['F5'] },
      { text: '3. Plain', cites: [] },
    ]);
  });
});
