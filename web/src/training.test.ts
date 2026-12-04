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

describe('training: live drills and progress', () => {
  it('says how the live runs went', async () => {
    const { liveText } = await import('./training');
    const r = { runs: 1, laps: 4, passed: 3, missed: 1, outcome: null, ended_ms: null } as const;
    expect(liveText(null, 7)).toBe('');
    expect(liveText(r, 7)).toBe('Live: 3 of 7 passed · 1 missed');
    expect(liveText({ ...r, runs: 2, outcome: 'missed' }, 7)).toBe('Live: count restarted at 3 of 7 passed · 1 missed (run 2)');
    expect(liveText({ ...r, laps: 8, passed: 7, outcome: 'passed' }, 7)).toBe('Live: passed, 7 of 8');
  });

  it('links mastery and the weekly challenge', async () => {
    const { masteryText, challengeText } = await import('./training');
    expect(masteryText({ level: 'club', next: { level: 'pro', target_ms: 57_900, gap_ms: 400 }, pb_ms: 58_300, valid_laps: 20, min_laps: 15 })).toBe('Club · Pro at 0:57.900, 0.40 s to go');
    expect(masteryText({ level: 'alien', next: null, pb_ms: 1, valid_laps: 20, min_laps: 15 })).toBe('Alien: top level');
    expect(masteryText({ level: null, next: null, pb_ms: 1, valid_laps: 13, min_laps: 15 })).toBe('No level yet: 2 more valid laps');
    expect(masteryText({ level: null, next: null, pb_ms: 1, valid_laps: 20, min_laps: 15 })).toBe('No level yet');
    expect(challengeText({ target_ms: 58_100, goal: 'Pro', week_end: 0, best_ms: 58_400, met: false })).toBe('Target 0:58.100 · best 0:58.400 this week');
    expect(challengeText({ target_ms: 58_100, goal: 'Pro', week_end: 0, best_ms: null, met: false })).toBe('Target 0:58.100 · no lap this week yet');
    expect(challengeText({ target_ms: 58_100, goal: 'Pro', week_end: 0, best_ms: 58_000, met: true })).toBe('Met: 0:58.000 against 0:58.100');
  });

  it('shows the change of a skill over the weeks', async () => {
    const { trend } = await import('./training');
    const w = (braking: number | null) => ({ week_ms: 0, laps: 5, pb_ms: 1, best_ms: 1, drills_passed: 0, skills: [{ skill: 'braking' as const, score: braking, loss_s: 0 }] });
    expect(trend([w(50), w(null), w(62)], 'braking')).toBe('+12');
    expect(trend([w(70), w(65)], 'braking')).toBe('−5');
    expect(trend([w(70)], 'braking')).toBe('');
    expect(trend([w(70), w(70)], 'trail')).toBe('');
  });

  it('hands the car and track to the AC launcher once', async () => {
    const { askDrillFill, takeDrillFill } = await import('./training');
    const store = new Map<string, string>();
    (globalThis as { sessionStorage?: unknown }).sessionStorage = {
      getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v), removeItem: (k: string) => void store.delete(k),
    };
    askDrillFill(who);
    expect(takeDrillFill('evo')).toBeNull();
    expect(takeDrillFill('ac')).toEqual({ game: 'ac', mode: 'practice', car: 'ks_mazda_mx5_cup', track: 'rt_lime_rock_park|no_chicane' });
    expect(takeDrillFill('ac')).toBeNull();
  });
});
