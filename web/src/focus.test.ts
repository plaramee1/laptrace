import { describe, expect, it } from 'vitest';
import { chips, hint, query, sameWho, type FocusView } from './focus';

const who = { game: 'evo', track: 'Kyalami', layout: 'GP', car: 'Ferrari 296 GT3' };
const view = (o: Partial<FocusView> = {}): FocusView => ({
  who, laps: 8, pb_ms: 111_261, current: null,
  suggestions: [{ key: 'lap', label: 'Lap 1:51.000', why: 'Your best is 1:51.261' }, { key: 'corner:5', label: 'T5: find 0.14 s a lap', why: 'x' }],
  ...o,
});
const cur = (key: string, label: string) => ({ key, label, why: 'Why', briefing: '', created_ms: 1 });

describe('focus picker', () => {
  it('asks for a car and track', () => {
    expect(query(who)).toBe('game=evo&track=Kyalami&layout=GP&car=Ferrari+296+GT3');
    expect(sameWho(who, { ...who })).toBe(true);
    expect(sameWho(who, { ...who, layout: '' })).toBe(false);
    expect(sameWho(null, null)).toBe(true);
    expect(sameWho(null, who)).toBe(false);
  });

  it('marks the pick', () => {
    expect(chips(view()).map((c) => c.on)).toEqual([false, false]);
    expect(chips(view({ current: cur('corner:5', 'T5: find 0.14 s a lap') })).map((c) => c.on)).toEqual([false, true]);
  });

  it('shows a typed lap first, beside the suggested one', () => {
    const c = chips(view({ current: cur('lap', 'Lap 1:50.500') }));
    expect(c.map((x) => [x.label, x.on])).toEqual([['Lap 1:50.500', true], ['Lap 1:51.000', false], ['T5: find 0.14 s a lap', false]]);
  });

  it('says what is missing', () => {
    expect(hint(view({ laps: 0, suggestions: [] }))).toContain('No laps here yet');
    expect(hint(view({ suggestions: [view().suggestions[0]] }))).toContain('need a session here');
    expect(hint(view())).toContain('Pick one');
    expect(hint(view({ current: cur('lap', 'x') }))).toMatch(/^Why\. The engineer/);
  });
});
