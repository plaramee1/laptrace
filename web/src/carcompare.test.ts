import { describe, expect, it } from 'vitest';
import { better, compareHash, fmtCell, gapText, masteryOf, mergeCurves, paceOf, parseHash, sortChoices, trackCounts, visibleChoices, type Compare } from './carcompare';
import type { Mastery, Combo } from './mastery';
import type { Ratings } from './ratings';

describe('car compare', () => {
  it('reads and writes the page address', () => {
    expect(parseHash('#/cars/compare?game=ac&a=ks_mazda_mx5_cup&b=ks_porsche_911_gt3_rs')).toEqual({ game: 'ac', a: 'ks_mazda_mx5_cup', b: 'ks_porsche_911_gt3_rs', driven: false });
    expect(parseHash('#/cars/compare')).toEqual({ game: 'evo', a: '', b: '', driven: false });
    expect(compareHash({ game: 'evo', a: 'ks_ferrari_296_gt3' })).toBe('#/cars/compare?game=evo&a=ks_ferrari_296_gt3');
    expect(parseHash(compareHash({ game: 'evo', a: 'x y', b: 'z&w' }))).toEqual({ game: 'evo', a: 'x y', b: 'z&w', driven: false });
  });

  it('marks the better car, with a tie under 0.5 %', () => {
    expect(better(2.99, 8.55, false)).toBe('a');
    expect(better(1830, 1790, true)).toBe('a');
    expect(better(644, 645, true)).toBeNull();
    expect(better(null, 3, true)).toBeNull();
    expect(better(500, 607, true)).toBe('b');
  });

  it('formats spec cells', () => {
    expect(fmtCell(507, 'hp')).toBe('507 hp');
    expect(fmtCell(3.1, 's')).toBe('3.1 s');
    expect(fmtCell(6, '')).toBe('6');
    expect(fmtCell('RWD', '')).toBe('RWD');
    expect(fmtCell(null, 'kg')).toBe('—');
  });

  it('puts both curves on one rpm axis', () => {
    const d = mergeCurves([[1000, 300, 42], [2000, 400, 112]], [[1500, 350, 74], [2000, 380, 107]]);
    expect(d[0]).toEqual([1000, 1500, 2000]);
    expect(d[1]).toEqual([300, null, 400]);
    expect(d[2]).toEqual([42, null, 112]);
    expect(d[3]).toEqual([null, 350, 380]);
    expect(d[4]).toEqual([null, 74, 107]);
    expect(mergeCurves([], [])).toEqual([[], [], [], [], []]);
  });

  it('takes pace and mastery for the car from the existing ratings and mastery data', () => {
    const combo = (car: string, level: Combo['level'], track = 'Kyalami'): Combo => ({ game: 'evo', track, layout: 'GP', car, pb_ms: 1, pb_lap_id: 1, valid_laps: 9, sim_ms: null, pct: null, level, next: null, consistency: { within: 0, of: 0 }, last_driven: 0 });
    const m = { combos: [combo('Ferrari 296 GT3', 'club'), combo('BMW M4 GT3 Evo', 'rookie'), combo('Ferrari 296 GT3', 'pro', 'Monza')], milestones: [], min_laps: 5, notify: false } as Mastery;
    expect(masteryOf(m, 'evo', 'Ferrari 296 GT3').map((c) => c.level)).toEqual(['pro', 'club']);
    expect(masteryOf(m, 'ac', 'Ferrari 296 GT3')).toEqual([]);
    expect(masteryOf(null, 'evo', 'x')).toEqual([]);
    const r = { pace: { combos: [
      { game: 'evo', track: 'Kyalami', layout: 'GP', car: 'BMW M4 GT3 Evo', rating: 1800, ref_ms: 1, ref_label: 'x', last_best_ms: 1, km: 10, sessions: 1 },
      { game: 'evo', track: 'Monza', layout: 'GP', car: 'BMW M4 GT3 Evo', rating: 1900, ref_ms: 1, ref_label: 'x', last_best_ms: 1, km: 30, sessions: 1 },
    ] }, race: { list: [] } } as unknown as Ratings;
    expect(paceOf(r, 'evo', 'BMW M4 GT3 Evo')).toBe(1875);
    expect(paceOf(r, 'evo', 'Ferrari 296 GT3')).toBeNull();
    expect(paceOf(null, 'evo', 'BMW M4 GT3 Evo')).toBeNull();
  });

  it('counts tracks and says the gap', () => {
    const c = { a: { driving: { best: [{}, {}] } }, b: { driving: { best: [{}] } }, shared: [{}] } as unknown as Compare;
    expect(trackCounts(c)).toEqual({ a: 2, b: 1, shared: 1 });
    expect(gapText(354)).toBe('B +0.354 s');
    expect(gapText(-120)).toBe('B −0.120 s');
    expect(gapText(0)).toBe('Same time');
  });

  it('groups by class, not by driven', () => {
    const l = sortChoices([
      { id: 'c', name: 'Zeta', class: 'GT3', driven: false },
      { id: 'a', name: 'Alpha', class: 'Road', driven: true },
      { id: 'b', name: 'Beta', class: 'GT3', driven: false },
    ]);
    expect(l.map((c) => c.id)).toEqual(['b', 'c', 'a']);
  });

  it('filters to driven cars but keeps the picked ones', () => {
    const l = [
      { id: 'a', name: 'Alpha', class: 'Road', driven: true },
      { id: 'b', name: 'Beta', class: 'GT3', driven: false },
      { id: 'c', name: 'Zeta', class: 'GT3', driven: false },
    ];
    expect(visibleChoices(l, false).map((c) => c.id)).toEqual(['a', 'b', 'c']);
    expect(visibleChoices(l, true).map((c) => c.id)).toEqual(['a']);
    expect(visibleChoices(l, true, ['c', '']).map((c) => c.id)).toEqual(['a', 'c']);
    expect(parseHash('#/cars/compare?game=ac&driven=1').driven).toBe(true);
    expect(compareHash({ game: 'ac', a: 'x', driven: true })).toBe('#/cars/compare?game=ac&driven=1&a=x');
  });
});
