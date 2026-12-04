import { describe, expect, it } from 'vitest';
import { parseTrainingHash, resultText, sameWho, scoreClass, trainingHash, weakestFirst, type DrillResult, type SkillScore } from './training';

const who = { game: 'ac', track: 'rt_lime_rock_park', layout: 'no_chicane', car: 'ks_mazda_mx5_cup' };

describe('training', () => {
  it('round-trips a car and track through the hash', () => {
    const h = trainingHash(who);
    expect(h.startsWith('#/training?')).toBe(true);
    expect(parseTrainingHash(h)).toEqual(who);
    expect(parseTrainingHash('#/training')).toBeNull();
    expect(parseTrainingHash('#/training?game=ac&track=x')).toBeNull();
    expect(parseTrainingHash('#/training?game=ac&track=x&car=y')).toEqual({ game: 'ac', track: 'x', layout: '', car: 'y' });
    expect(sameWho(who, { ...who })).toBe(true);
    expect(sameWho(who, { ...who, layout: '' })).toBe(false);
  });

  it('classes scores', () => {
    expect([scoreClass(100), scoreClass(80), scoreClass(79), scoreClass(50), scoreClass(49)]).toEqual(['good', 'good', 'ok', 'ok', 'weak']);
  });

  it('says how a drill went', () => {
    const r = (laps: number, passed: number, done = false): DrillResult => ({ laps, passed, avg_score: 72, best_score: 100, done, scores: [] });
    expect(resultText(null, 10)).toBe('not driven yet');
    expect(resultText(r(10, 5), 10)).toBe('5 of 10 passed · avg 72');
    expect(resultText(r(9, 5), 10)).toBe('5 of 9 passed · avg 72 · 1 lap to go');
    expect(resultText(r(4, 1), 10)).toBe('1 of 4 passed · avg 72 · 6 laps to go');
    expect(resultText(r(8, 7, true), 10)).toBe('done: 7 of 8 passed · avg 72');
  });

  it('puts the weakest skill first', () => {
    const s = (skill: SkillScore['skill'], score: number, loss_s: number): SkillScore => ({ skill, name: skill, score, loss_s, corners: [] });
    const out = weakestFirst([s('trail', 100, 0), s('braking', 60, 0.3), s('min_speed', 60, 0.5), s('throttle', 20, 0.1)]);
    expect(out.map((x) => x.skill)).toEqual(['throttle', 'min_speed', 'braking', 'trail']);
    const withNone = weakestFirst([{ ...s('braking', 0, 0), score: null }, s('trail', 100, 0)]);
    expect(withNone.map((x) => x.skill)).toEqual(['trail', 'braking']);
  });
});
