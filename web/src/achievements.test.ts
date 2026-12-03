import { describe, expect, it } from 'vitest';
import { byCategory, fmtValue, hrefOf, latest, nearest, progressText, share, type Achievement } from './achievements';

const a = (p: Partial<Achievement>): Achievement => ({
  id: 'laps-50', category: 'Distance', title: '50 laps', how: 'Drive 50 valid laps', goal: 50, unit: 'laps', value: 29, earned_at: null, what: '', session_key: null, ...p,
});

describe('achievements', () => {
  it('formats values in their unit', () => {
    expect(fmtValue(191.14, 'km')).toBe('191 km');
    expect(fmtValue(45.37, 'km')).toBe('45.3 km');
    expect(fmtValue(1577.4, '')).toBe('1,577');
    expect(fmtValue(3, 'grade')).toBe('B');
    expect(fmtValue(0, 'grade')).toBe('—');
  });

  it('says how far along a locked one is', () => {
    expect(progressText(a({}))).toBe('29 / 50 laps');
    expect(progressText(a({ unit: '', goal: 1600, value: 1577 }))).toBe('1,577 / 1,600');
    expect(progressText(a({ unit: 'grade', goal: 4, value: 3 }))).toBe('B now, A to earn');
    expect(share(a({}))).toBeCloseTo(0.58);
    expect(share(a({ value: 80 }))).toBe(1);
    expect(share(a({ value: 3, earned_at: 5 }))).toBe(1);
  });

  it('picks the latest earned and the nearest locked', () => {
    const list = [
      a({ id: 'x', earned_at: 10 }),
      a({ id: 'y', earned_at: 30 }),
      a({ id: 'z', value: 45 }),
      a({ id: 'w', value: 0 }),
      a({ id: 'v', value: 10 }),
    ];
    expect(latest(list).map((x) => x.id)).toEqual(['y', 'x']);
    expect(nearest(list).map((x) => x.id)).toEqual(['z', 'v']);
  });

  it('groups by category in list order', () => {
    const g = byCategory([a({ id: '1' }), a({ id: '2', category: 'Racing' }), a({ id: '3' })]);
    expect(g.map(([c, l]) => [c, l.map((x) => x.id)])).toEqual([['Distance', ['1', '3']], ['Racing', ['2']]]);
  });

  it('links an earned one to where it happened', () => {
    expect(hrefOf(a({}))).toBeNull();
    expect(hrefOf(a({ earned_at: 1, session_key: 53 }))).toBe('#/sessions/53');
    expect(hrefOf(a({ earned_at: 1, category: 'Racing' }))).toBe('#/races');
    expect(hrefOf(a({ earned_at: 1, category: 'Ratings' }))).toBe('#/ratings');
    expect(hrefOf(a({ earned_at: 1 }))).toBeNull();
  });
});
