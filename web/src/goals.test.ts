import { describe, expect, it } from 'vitest';
import { goalHtml, phoneHtml, parseLapTime, parseSeconds, targetFrom, type Goal } from './goals';

describe('goal inputs', () => {
  it('reads lap times', () => {
    expect(parseLapTime('1:52.5')).toBe(112_500);
    expect(parseLapTime('1:52.412')).toBe(112_412);
    expect(parseLapTime('112,5')).toBe(112_500);
    expect(parseLapTime('52.4')).toBe(52_400);
    expect(parseLapTime('1:75')).toBeNull();
    expect(parseLapTime('fast')).toBeNull();
    expect(parseLapTime('5')).toBeNull();
  });

  it('reads seconds', () => {
    expect(parseSeconds('0.3')).toBe(300);
    expect(parseSeconds('0,25 s')).toBe(250);
    expect(parseSeconds('-1')).toBeNull();
  });

  it('builds each kind of goal', () => {
    expect(targetFrom('lap', '1:52.5', '')).toEqual({ kind: 'lap', ms: 112_500 });
    expect(targetFrom('consistency', '5', '0.3')).toEqual({ kind: 'consistency', laps: 5, within_ms: 300 });
    expect(targetFrom('corner', 'T7', '0.1')).toEqual({ kind: 'corner', turn: 7, loss_ms: 100 });
    expect(targetFrom('corner', 'turn 7', '0.1')).toEqual({ kind: 'corner', turn: 7, loss_ms: 100 });
    expect(typeof targetFrom('consistency', '1', '0.3')).toBe('string');
    expect(typeof targetFrom('lap', 'soon', '')).toBe('string');
  });
});

describe('goal chip', () => {
  const g: Goal = { id: 3, target: { kind: 'lap', ms: 112_500 }, best: 112_412, last: 112_412, met_ms: 1, met_value: 112_412, label: 'Lap 1:52.5', progress: 'done: 1:52.412', met: true };
  it('ticks a met goal and escapes text', () => {
    const html = goalHtml(g, true);
    expect(html).toContain('goal-met');
    expect(html).toContain('✓ Lap 1:52.5');
    expect(html).toContain('data-del="3"');
    expect(goalHtml({ ...g, met: false, label: '<x>' })).toContain('&lt;x&gt;');
  });
  it('folds met goals on the phone', () => {
    const open = { ...g, id: 4, met: false, label: '20 laps within 0.20 s' };
    expect(phoneHtml([g, g, open])).toMatch(/20 laps within.*✓ 2 done/);
    expect(phoneHtml([g])).toContain('✓ all 1 goal done');
    expect(phoneHtml([])).toBe('');
  });
});
