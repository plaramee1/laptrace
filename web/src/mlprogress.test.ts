import { describe, expect, it } from 'vitest';
import { etaText, nightWindow, progressView, stageSteps, windowMarks, type Progress } from './mlprogress';

const p = (o: Partial<Progress> = {}): Progress => ({
  phase: 'collecting', text: 'Collecting: episode 4 of 10', stage: null, stages: [], done: 3, total: 10, frac: 0.3, eta_s: 400,
  champion_m: null, candidate_m: null, gen: null, champion: null, ...o,
});

describe('etaText', () => {
  it('reads as time left', () => {
    expect(etaText(null)).toBe('');
    expect(etaText(2)).toBe('almost done');
    expect(etaText(45)).toBe('45 s left');
    expect(etaText(400)).toBe('about 7 min left');
    expect(etaText(3 * 3600 + 5 * 60)).toBe('about 3 h 05 min left');
  });
});

describe('progressView', () => {
  it('collecting: fill, percent and time left', () => {
    expect(progressView(p())).toEqual({ text: 'Collecting: episode 4 of 10', frac: 0.3, pct: '30 %', eta: 'about 7 min left', detail: '' });
  });
  it('no number: no fill, no percent (never a fake animation)', () => {
    const v = progressView(p({ phase: 'learning', frac: null, eta_s: null, text: 'Waiting for AC to close before learning' }));
    expect([v.frac, v.pct, v.eta]).toEqual([null, '', '']);
  });
  it('clamps', () => {
    expect(progressView(p({ frac: 1.4 })).pct).toBe('100 %');
  });
  it('A/B: the running averages of the champion and the candidate', () => {
    const ab = p({ phase: 'ab', gen: 4, champion: 3, champion_m: 200, candidate_m: 1350 });
    expect(progressView(ab).detail).toBe('average so far: gen 3 200 m vs gen 4 1.35 km');
    expect(progressView({ ...ab, candidate_m: null }).detail).toBe('gen 3 200 m to beat');
  });
});

describe('stageSteps', () => {
  it('marks the stage it is in', () => {
    const s = stageSteps(p({ phase: 'learning', stage: 'train', stages: ['prepare', 'eval_before', 'train', 'eval_after'] }));
    expect(s.map((x) => x.at)).toEqual(['done', 'done', 'now', 'next']);
    expect(s[2].label).toBe('train');
    expect(stageSteps(p({ stage: 'wait', stages: ['prepare', 'train'] })).map((x) => x.at)).toEqual(['next', 'next']);
  });
});

describe('nightWindow', () => {
  const at = (d: number, h: number, m = 0) => new Date(2026, 11, d, h, m);
  it('over midnight: after the start and before the end', () => {
    const w = nightWindow('19:00', '07:00', at(7, 22))!;
    expect([w.start_ms, w.end_ms]).toEqual([at(7, 19).getTime(), at(8, 7).getTime()]);
    expect(w.frac).toBeCloseTo(3 / 12);
    const w2 = nightWindow('19:00', '07:00', at(8, 4))!;
    expect(w2.start_ms).toBe(at(7, 19).getTime());
    expect(w2.frac).toBeCloseTo(9 / 12);
  });
  it('same day, and outside the hours', () => {
    expect(nightWindow('01:00', '07:00', at(7, 4))!.frac).toBeCloseTo(0.5);
    expect(nightWindow('19:00', '07:00', at(7, 12))).toBeNull();
    expect(nightWindow('01:00', '07:00', at(7, 8))).toBeNull();
    expect(nightWindow('bad', '07:00', at(7, 4))).toBeNull();
  });
  it('marks the learning cycles inside it', () => {
    const w = { start_ms: 0, end_ms: 1000 };
    expect(windowMarks(w, [750, -5, 250, 2000])).toEqual([0.25, 0.75]);
  });
});
