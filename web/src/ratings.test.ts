import { describe, expect, it } from 'vitest';
import { atTrack, fmtChange, formulaLines, here, hereText, inCar, per10Text, resultText, sameCar, scale, tone, type ComboPace, type Formula, type RatedRace, type Ratings } from './ratings';

const formula: Formula = {
  start: 1500, k: 64, provisional: 5, provisional_k: 2, min_race_laps: 2, ai_strength: 88, ai_from: 'save', ai_at_90: 1500, ai_per_pct: 30,
  pace_max: 3000, pace_per_pct: 250, pace_half_life: 2, window_km: 200, min_km: 20, pts: [1, 0.5, 2, 4, 2], grades: [2, 4, 8],
};

const race = (p: Partial<RatedRace>): RatedRace => ({
  started_at: 0, at: 1, game: 'evo', track: 'Kyalami', layout: 'GP', car: 'Ferrari 296 GT3', source: 'evo results', laps: 5, position: 1, field: 10, dnf: false,
  wins: 9, losses: 0, ai_strength: 88, ai_from: 'save', session_key: 53, class: 'GT3', skipped: null, ai_rating: 1440, before: 1500, after: 1553, delta: 53.1,
  class_before: 1500, class_after: 1553, ...p,
});
const combo = (p: Partial<ComboPace>): ComboPace => ({ game: 'evo', track: 'Kyalami', layout: 'GP', car: 'Ferrari 296 GT3', rating: 1830, ref_ms: 106976, ref_label: 'AI 100 %', last_best_ms: 111261, km: 52.9, sessions: 2, ...p });

const ratings = (list: RatedRace[], combos: ComboPace[]): Ratings => ({
  race: { rating: 1577, delta: -20, races: list.length, provisional: true, history: [], classes: [], list },
  pace: { rating: 1782, delta: 13, history: [], combos },
  safety: { km: 174, counts: { offs: 16, locks: 2, spins: 11, contacts: 1, penalties: 0 }, per10: 2.47, grade: 'B', delta: -0.09, history: [] },
  formula,
});

describe('ratings', () => {
  it('formats changes with their tone', () => {
    expect(fmtChange(12.4)).toBe('+12');
    expect(fmtChange(-20)).toBe('−20');
    expect(fmtChange(0.2)).toBe('±0');
    expect(fmtChange(null)).toBe('');
    expect(tone(12)).toBe('gain');
    expect(tone(-3)).toBe('loss');
    expect(tone(0.2)).toBe('');
    expect(tone(-0.09, true)).toBe('gain'); // fewer incidents is better
    expect(tone(0.5, true)).toBe('loss');
    expect(per10Text(2.471)).toBe('2.47 per 10 km');
  });

  it('matches EVO car names one way or the other', () => {
    expect(sameCar('BMW M4 GT3', 'BMW M4 GT3 Evo')).toBe(true);
    expect(sameCar('BMW M4 GT3 Evo', 'bmw m4 gt3 evo')).toBe(true);
    expect(sameCar('BMW M4', 'BMW M440')).toBe(false);
    expect(sameCar('', 'x')).toBe(false);
  });

  it('sums the rated races and weighs pace by km for a track or a car', () => {
    const r = ratings(
      [race({ delta: 53 }), race({ delta: -20, car: 'BMW M4 GT3 Evo' }), race({ skipped: 'under 2 laps', delta: 0 }), race({ track: 'Laguna Seca', delta: 10 })],
      [combo({}), combo({ car: 'Mazda MX-5 ND Cup', rating: 1876, km: 20.1, track: 'Laguna Seca' }), combo({ car: 'BMW M4 GT3 Evo', rating: 1500, km: 10 })]);
    const k = atTrack(r, { game: 'evo', track: 'Kyalami', layout: 'GP' });
    expect(k.races).toBe(2);
    expect(k.change).toBe(33);
    expect(k.pace).toBe(Math.round((1830 * 52.9 + 1500 * 10) / 62.9));
    expect(hereText(k)).toBe(`Pace ${k.pace} · 2 rated races, +33 race rating`);
    const bmw = inCar(r, 'BMW M4 GT3');
    expect([bmw.races, bmw.pace]).toEqual([1, 1500]);
    expect(hereText(here(r, () => false, () => false))).toBe('');
  });

  it('says the result', () => {
    expect(resultText({ position: 1, field: 10, dnf: false })).toBe('P1 of 10');
    expect(resultText({ position: 4, field: 10, dnf: true })).toBe('DNF (P4 of 10)');
    expect(resultText({ position: 0, field: 0, dnf: false })).toBe('position unknown');
  });

  it('scales a history, one point centred', () => {
    const s = scale([1500, 1600], 640, 190)!;
    expect(s.y(1600)).toBeLessThan(s.y(1500));
    expect(s.x(0)).toBe(48);
    expect(s.x(1)).toBe(628);
    expect(scale([1500], 640, 190)!.x(0)).toBe(338);
    expect(scale([], 640, 190)).toBeNull();
    expect(scale([0.1, 3], 640, 190, undefined, 0)!.lo).toBe(0);
  });

  it('explains the formula with the server\'s numbers', () => {
    const text = formulaLines(formula).flatMap((s) => s.lines).join(' ');
    expect(text).toContain('80% = 1200, 90% = 1500, 100% = 1800');
    expect(text).toContain("EVO's race save says 88% (1440)");
    expect(text).toContain('K = 64 (128 for the first 5 races)');
    expect(text).toContain('Its Alien time scores 2500, its Pro time 2000, its Club time 1250');
    expect(text).toContain('112% or slower on that scale (the Club time being 107%) scores 0');
    expect(text).toContain('Grade: A under 2, B under 4, C under 8');
    expect(formulaLines({ ...formula, ai_from: 'default', ai_strength: 90 }).flatMap((s) => s.lines).join(' ')).toContain('90% (1500) is assumed');
  });
});
