import { describe, expect, it } from 'vitest';
import { measuringText, refQuery, usedText, type ComboRefs } from './references';

const refs = (p: Partial<ComboRefs> = {}): ComboRefs => ({ kunos: null, ai: null, target: null, measuring: null, used: null, can_measure: true, ...p });
const used = (kind: 'kunos' | 'ai' | 'target') => ({ kind, base_ms: 1, club_ms: 1, pro_ms: 1, alien_ms: 1, label: '', detail: null, needs_consistency: false, min_laps: 1 });

describe('references', () => {
  it('says which reference is used', () => {
    expect(usedText(refs())).toContain('simulated lap');
    expect(usedText(refs({ used: used('target'), target: { lap_ms: 1, note: null, set_at: 1 } }))).toBe('Your target is used here.');
    expect(usedText(refs({ used: used('ai'), target: { lap_ms: 1, note: null, set_at: 1 } }))).toBe('The AI lap is used here; your target counts only without it.');
    expect(usedText(refs({ used: used('kunos') }))).toBe("Kunos' times are used here.");
  });

  it('reports an open AI measurement', () => {
    expect(measuringText(null)).toBe('');
    expect(measuringText([1, null, 0])).toContain('waiting');
    expect(measuringText([1, 92400, 2])).toBe('Measuring: 2 AI laps, best 1:32.400. Its fastest valid lap is kept.');
  });

  it('puts the car/track in the query', () => {
    expect(refQuery({ game: 'ac', track: 'rt_daytona', layout: 'sportscar', car: 'ks_mazda_mx5_cup' })).toBe('game=ac&track=rt_daytona&layout=sportscar&car=ks_mazda_mx5_cup');
  });
});
