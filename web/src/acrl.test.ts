import { describe, expect, it } from 'vitest';
import { acDemoLabel, backupLine, comboOfModel, controlsLine, isAc, startSteps, type AcrlStatus } from './acrl';
import { chips, type DemoView } from './rldemo';

const status: AcrlStatus = {
  docs: '/c/Documents/Assetto Corsa', input_method: 'WHEEL', applied: false, preset_saved: false, backup: null,
  ac_running: false, preset: [['[HEADER] INPUT_METHOD', 'X360']], hotlap: null, hotlap_error: null,
};

describe('AC controls (#281)', () => {
  it('reads the combo from a model path', () => {
    expect(comboOfModel('/m/2026-12-02/ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup.rl.pt')).toBe('ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup');
    expect(comboOfModel('')).toBeNull();
    expect(comboOfModel(null)).toBeNull();
    expect(isAc('ac-x-default-y')).toBe(true);
    expect(isAc('acc-x-default-y')).toBe(false);
    expect(isAc('evo-kyalami-gp-ferrari_296_gt3')).toBe(false);
  });

  it('says which controls AC will load', () => {
    expect(controlsLine(status)).toEqual({ text: 'AC will load your own controls (wheel).', tone: 'off' });
    expect(controlsLine({ ...status, applied: true, input_method: 'X360' }).tone).toBe('on');
    expect(controlsLine({ ...status, docs: null }).text).toContain('start AC once');
    expect(controlsLine({ ...status, input_method: null }).text).toContain('controls.ini');
    expect(controlsLine(null).tone).toBe('warn');
  });

  it('says when the backup was taken', () => {
    expect(backupLine(status)).toBe('');
    const on = { ...status, applied: true, backup: 1_000_000 };
    expect(backupLine(on, 1_000_000 + 5 * 60000)).toContain('5 min ago');
    expect(backupLine(on, 1_000_000 + 10_000)).toContain('just now');
    expect(backupLine(on, 1_000_000 + 3 * 3600_000)).toContain('3 h ago');
    expect(backupLine({ ...on, applied: false }), 'back on your own controls').toBe('');
  });

  it('shows the launch chips for an AC start, the pit chips otherwise', () => {
    expect(startSteps('launch', true).map((s) => [s.label, s.state])).toEqual([['Launch', 'now'], ['Handing over', 'next'], ['RL', 'next']]);
    expect(startSteps('rl', true).map((s) => s.state)).toEqual(['done', 'done', 'now']);
    expect(startSteps('handover', false).map((s) => s.label)).toEqual(['Pit exit', 'Handing over', 'RL']);
    expect(startSteps(null, true)).toEqual([]);
  });

  it('labels the demo for AC', () => {
    const v: DemoView = {
      id: 1, combo: 'ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup', model: '/m/x.rl.pt', laps: 2, started_ms: 0, phase: 'launch',
      launch_skipped: false, doing: 'Starting AC: a Hotlap, alone', laps_done: 0, outcome: null, reason: null, best_lap: null, rl_lap: null, replay: null,
    };
    expect(chips(v).map((c) => c.label)).toEqual(['Start AC: Hotlap, alone', 'Launch and drive, 2 laps', 'Stop', 'Replay vs your best']);
    expect(acDemoLabel('launch', { ...v, launch_skipped: true })).toBe('Already in the session');
    expect(acDemoLabel('launch', { ...v, combo: 'evo-x-default-y' })).toBeNull();
    expect(chips({ ...v, combo: 'evo-x-default-y' })[0].label).toBe('Start EVO, to the pits');
  });
});
