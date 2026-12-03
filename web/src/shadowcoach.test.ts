import { describe, expect, it } from 'vitest';
import { comboText, planText, type ShadowCoachView } from './shadowcoach';

const view = (plan: ShadowCoachView['plan']): ShadowCoachView => ({ on: true, plan, said: [] });

describe('shadowcoach', () => {
  it('names the car and track', () => {
    expect(comboText('ac|spa||ks_porsche_911_gt3_r')).toBe('ks_porsche_911_gt3_r at spa');
    expect(comboText('ac|ks_nurburgring|gp|bmw_m3')).toBe('bmw_m3 at ks_nurburgring (gp)');
  });

  it('says where the tips come from, or why there are none', () => {
    expect(planText(view(null))).toBe('Tips load with the first lap of a session.');
    expect(planText(view({ combo: 'ac|spa||c', run: '20261203-1-live', laps: 4, tips: [{ n: 3, text: 'T3: brake 70 m later' }], note: null })))
      .toBe('From shadow run 20261203-1-live (4 laps) for c at spa. Biggest difference first, one tip at a time.');
    expect(planText(view({ combo: 'ac|spa||c', run: null, laps: 0, tips: [], note: 'No shadow run for this car and track.' })))
      .toBe('c at spa: No shadow run for this car and track.');
  });
});
