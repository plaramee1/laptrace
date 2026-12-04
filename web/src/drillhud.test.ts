import { describe, expect, it } from 'vitest';
import { hud, hudHtml, type ActiveDrill, type DrillState } from './drillhud';

const active = (over: Partial<ActiveDrill> = {}): ActiveDrill => ({
  who: { game: 'ac', track: 't', layout: '', car: 'c' }, plan_id: 1, key: 'brake_point-1', run_id: 3, started_ms: 1000,
  title: 'Brake point into T1', how: '', target: 'brake 108 m ±5 · under +0.20 s',
  pass_laps: 7, drill_laps: 10, laps: 3, passed: 2, missed: 1,
  scores: [{ lap_id: 1, score: 100, pass: true, note: '' }, { lap_id: 2, score: 40, pass: false, note: '' }, { lap_id: 3, score: 100, pass: true, note: '' }],
  here: true, ...over,
});

describe('drill hud', () => {
  it('is hidden without a drill', () => {
    expect(hud({ active: null, said: [] })).toBeNull();
  });

  it('shows the target, a dot per lap and the count', () => {
    const s: DrillState = { active: active(), said: [{ at_ms: 5000, text: 'Drill T1: ✓ brake 104 m · 2/7', speech: '' }] };
    const h = hud(s)!;
    expect(h.dots).toEqual(['pass', 'miss', 'pass', 'todo', 'todo', 'todo', 'todo', 'todo', 'todo', 'todo']);
    expect(h.count).toBe('2/7 passed · 1 missed · lap 4 of 10');
    expect(h.cue).toBe('Drill T1: ✓ brake 104 m · 2/7');
    expect(h.elsewhere).toBe(false);
    const html = hudHtml(h, true);
    expect(html).toContain('dh-stop');
    expect(html.match(/dh-dot pass/g)?.length).toBe(2);
    expect(hudHtml(h, false)).not.toContain('dh-stop');
  });

  it('leaves out a cue from before this run, and says when another car is driven', () => {
    const h = hud({ active: active({ here: false, started_ms: 10_000 }), said: [{ at_ms: 2000, text: 'old <b>', speech: '' }] })!;
    expect(h.cue).toBe('');
    expect(h.elsewhere).toBe(true);
    expect(hudHtml({ ...h, cue: 'a <b>' }, false)).toContain('a &lt;b&gt;');
  });
});
