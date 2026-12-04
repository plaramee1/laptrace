import { describe, expect, it } from 'vitest';
import { clampSession, DEFAULT_SESSION, hasAi, lengthsOf, maxOpponents, menuWhere, sessionHint, sessionLine, type AccSession } from './accsession';

const s = (p: Partial<AccSession>): AccSession => ({ ...DEFAULT_SESSION, ...p });

describe('ACC session types', () => {
  it('each type has its own lengths', () => {
    expect(lengthsOf('practice').map((x) => x[0])).toEqual(['practice_min']);
    expect(lengthsOf('hotlap')).toEqual([]);
    expect(lengthsOf('qualify').map((x) => x[0])).toEqual(['qualify_min']);
    expect(lengthsOf('race').map((x) => x[0])).toEqual(['race_min']);
    expect(lengthsOf('weekend').map((x) => x[0])).toEqual(['practice_min', 'qualify_min', 'race_min']);
    expect(hasAi('hotlap')).toBe(false);
    expect(hasAi('race')).toBe(true);
  });

  it('says it in one line', () => {
    expect(sessionLine(s({ kind: 'race', race_min: 25, opponents: 19, skill: 95, aggro: 40 }))).toBe('Race · 25 min · 19 AI, strength 95, aggression 40');
    expect(sessionLine(s({ kind: 'weekend' }))).toBe('Race weekend · P 20 + Q 10 + R 20 min · 20 AI, strength 90, aggression 50');
    expect(sessionLine(s({ kind: 'hotlap' }))).toBe('Hotlap');
    expect(sessionLine(s({ kind: 'practice', opponents: 0 }))).toBe('Practice · 20 min · no AI');
  });

  it('keeps to ACC limits, like the server', () => {
    expect(maxOpponents(25)).toBe(24);
    expect(maxOpponents(82)).toBe(49);
    expect(maxOpponents(null)).toBe(49);
    const c = clampSession(s({ practice_min: 0, race_min: 99999, opponents: 60, skill: 10, aggro: 300, qualify_min: Number.NaN }), 25);
    expect(c).toEqual({ kind: 'practice', practice_min: 1, qualify_min: 1, race_min: 1440, opponents: 24, skill: 80, aggro: 100 });
  });

  it('points at the right ACC menu', () => {
    expect(menuWhere('practice')).toBe('Single Player → Practice');
    expect(menuWhere('hotlap')).toBe('Single Player → Hotlap');
    expect(menuWhere('weekend')).toBe('Single Player → Custom Race');
    expect(sessionHint(s({ kind: 'qualify' }), false)).toBe('In ACC: Single Player → Custom Race, then set the car, track and session there.');
    expect(sessionHint(s({ kind: 'hotlap' }), true)).toContain('Car, track and Hotlap should already be set');
  });
});
