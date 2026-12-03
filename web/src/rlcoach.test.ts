import { describe, expect, it } from 'vitest';
import { bestText, gainText, totalGain, type RlReport, type RlTip } from './rlcoach';

const tip = (n: number, gain: number, bestGain: number | null, bestId: number | null = 7): RlTip => ({
  n, dir: 'L', apex_m: 100 * n, from_m: 100 * n - 80, to_m: 100 * n + 60, gain_s: gain, best_lap_id: bestId, best_gain_s: bestGain,
  items: [], text: `T${n}: brake 10 m later`, speech: '',
});

describe('rlcoach', () => {
  it('formats gains', () => {
    expect(gainText(0.321)).toBe('0.32 s');
  });

  it('says when another lap was as quick as the ghost', () => {
    const name = (id: number) => `lap ${id}`;
    expect(bestText(tip(3, 0.3, -0.01), name)).toBe('You have been as quick here: lap 7');
    expect(bestText(tip(3, 0.3, 0.12), name)).toBe('Your best pass (lap 7) is 0.12 s off it');
    expect(bestText(tip(3, 0.3, 0.29), name)).toBeNull();
    expect(bestText(tip(3, 0.3, null, null), name)).toBeNull();
  });

  it('adds the gains up', () => {
    const r: RlReport = { ghost_id: 76, ghost_ms: 107966, pb_id: 1, pb_ms: 110000, tips: [tip(10, 0.5, null), tip(17, 0.25, null)], off_track: [], edges_approx: false, edges_known: true };
    expect(totalGain(r)).toBeCloseTo(0.75);
  });
});
