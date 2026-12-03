import { describe, expect, it } from 'vitest';
import { buttonLabel, chips, shouldOpen, statusLine, type DemoView } from './rldemo';

const base: DemoView = {
  id: 3, combo: 'evo-kyalami-gp-ferrari_296_gt3', model: '/m/x.rl.pt', laps: 1, started_ms: 0, phase: 'launch',
  launch_skipped: false, doing: 'Auto-start: Waiting for EVO\'s main menu', laps_done: 0, outcome: null, reason: null,
  best_lap: null, rl_lap: null, replay: null,
};

describe('demo lap', () => {
  it('names the combo on the button', () => {
    expect(buttonLabel('evo-kyalami-gp-ferrari_296_gt3')).toBe('Watch the RL driver lap kyalami-gp-ferrari_296_gt3');
    expect(buttonLabel(null)).toBe('Watch the RL driver lap');
  });

  it('marks each phase', () => {
    expect(chips(base).map((c) => c.state)).toEqual(['now', 'next', 'next', 'next']);
    expect(chips({ ...base, phase: 'drive', laps: 2 }).map((c) => `${c.label}:${c.state}`)).toEqual(['Start EVO, to the pits:done', 'Drive out, 2 laps:now', 'Stop:next', 'Replay vs your best:next']);
    expect(chips({ ...base, phase: 'drive', launch_skipped: true })[0]).toEqual({ phase: 'launch', label: 'Already in the pits', state: 'skipped' });
    expect(chips({ ...base, phase: 'replay', outcome: 'done' }).map((c) => c.state)).toEqual(['done', 'done', 'done', 'done']);
    expect(chips({ ...base, phase: 'drive', outcome: 'cancelled' }).map((c) => c.state)).toEqual(['done', 'failed', 'next', 'next']);
  });

  it('says how it went', () => {
    expect(statusLine(base)).toEqual({ text: base.doing, tone: 'run' });
    expect(statusLine({ ...base, outcome: 'done', laps_done: 1 })).toEqual({ text: 'Done: 1 of 1 lap.', tone: 'ok' });
    expect(statusLine({ ...base, outcome: 'done', laps: 2, laps_done: 1, reason: 'The driver stopped before 2 laps: driver: wheel moved' }).text).toBe('The driver stopped before 2 laps: driver: wheel moved (1 of 2 laps).');
    expect(statusLine({ ...base, outcome: 'cancelled', reason: 'Cancelled while driving.' }).tone).toBe('warn');
    expect(statusLine({ ...base, outcome: 'failed', reason: 'Auto-start stopped: x' }).tone).toBe('bad');
  });

  it('opens the replay only for a run it watched finish', () => {
    const done = { ...base, phase: 'replay' as const, outcome: 'done' as const, replay: '#/compare/7/41?play=1' };
    expect(shouldOpen(base, done)).toBe(true);
    expect(shouldOpen(null, done)).toBe(false); // the page opened after it ended
    expect(shouldOpen(done, done)).toBe(false);
    expect(shouldOpen({ ...base, id: 2 }, done)).toBe(false);
    expect(shouldOpen(base, { ...done, outcome: 'cancelled' })).toBe(false);
    expect(shouldOpen(base, { ...done, replay: null })).toBe(false);
  });
});
