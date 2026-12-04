import { describe, expect, it } from 'vitest';
import { comboPace, pickItems } from './launchratings';
import type { ComboPace, Ratings } from './ratings';

const combo = (p: Partial<ComboPace>): ComboPace => ({ game: 'evo', track: 'Kyalami', layout: 'GP', car: 'Ferrari 296 GT3', rating: 1830, ref_ms: 106976, ref_label: 'AI 100 %', last_best_ms: 111261, km: 52.9, sessions: 2, ...p });
const ratings = (combos: ComboPace[]) => ({
  pace: { rating: 1782, delta: 13, history: [], combos },
  race: { classes: [{ class: 'GT3', rating: 1577, races: 3, history: [{ at: 1, value: 1577, delta: -20, session_key: 59 }] }] },
}) as unknown as Ratings;
const kyalami = { name: 'Kyalami', layout: 'GP' };

describe('launcher ratings', () => {
  it('finds the pace of the picked car and layout only', () => {
    const r = ratings([combo({}), combo({ game: 'ac', car: 'BMW M4 GT3', rating: 1 }), combo({ car: 'BMW M4 GT3 Evo', rating: 1500 }), combo({ car: 'BMW M4 GT3', rating: 1400 })]);
    expect(comboPace(r, { name: 'Ferrari 296 GT3' }, kyalami)?.rating).toBe(1830);
    expect(comboPace(r, { name: 'BMW M4 GT3' }, kyalami)?.rating).toBe(1400); // exact before longer
    expect(comboPace(r, { name: 'Ferrari 296 GT3' }, { name: 'Kyalami', layout: 'Short' })).toBeNull();
    expect(comboPace(r, { name: 'Ferrari 296 GTB' }, kyalami)).toBeNull();
    expect(comboPace(ratings([combo({ layout: '' })]), { name: 'Ferrari 296 GT3' }, kyalami)?.rating).toBe(1830);
  });

  it('says pace here and the class race rating', () => {
    const r = ratings([combo({})]);
    expect(pickItems(r, { name: 'Ferrari 296 GT3' }, kyalami, 'GT3')).toEqual([
      { label: 'Pace here', value: '1830', note: '2 sessions, 53 km' },
      { label: 'GT3 races', value: '1577', note: '3 rated races, last −20' },
    ]);
    expect(pickItems(r, { name: 'Mazda MX-5 ND Cup' }, kyalami, 'Cup')).toEqual([
      { label: 'Pace here', value: '—', note: 'no pace in this car here yet' },
      { label: 'Cup races', value: '—', note: 'no rated Cup race yet' },
    ]);
    expect(pickItems(r, undefined, kyalami, null)).toEqual([]);
  });
});
