import { describe, expect, it } from 'vitest';
import {
  bindLine, comboId, driverLine, fmtS, focusLine, headline, liveCombo, padLine, pickModel, slug, waitingLine,
  type ArmView, type Model, type PadView, type ProcView, type Procs,
} from './mldrive';

const off: ArmView = { phase: 'off', countdown_s: null, left_s: null, max_s: 120, reason: null, driver: null, driver_seen_ms: null, focused: null, window: null };
const proc: ProcView = { running: false, pid: null, up_s: null, exit: null, label: null, lines: [] };
const pad: PadView = { ...proc, wanted: false, device: false, autostart: true, note: null, restarts: 0 };

describe('RL driver panel', () => {
  it('counts down, waits to take over, then shows the time left', () => {
    expect(headline(off)).toEqual({ text: 'Off', tone: 'off' });
    expect(headline({ ...off, phase: 'arming', countdown_s: 3.2 }).text).toBe('Arming in 4… click into the game');
    expect(headline({ ...off, phase: 'armed', engaged: false, left_s: 95.1 })).toEqual({ text: 'Armed · waiting to take over · 1:36 left', tone: 'waiting' });
    expect(headline({ ...off, phase: 'armed', engaged: true, left_s: 95.1 })).toEqual({ text: 'Driving · 1:36 left', tone: 'armed' });
  });

  it('says why it is waiting', () => {
    expect(waitingLine(off)).toBeNull();
    expect(waitingLine({ ...off, phase: 'armed', engaged: true })).toBeNull();
    expect(waitingLine({ ...off, phase: 'armed', engaged: false })).toBe('Waiting for the driver to start…');
    expect(waitingLine({ ...off, phase: 'armed', engaged: false, driver: { state: 'waiting', waiting: 'the car is in the pits: drive out first' } }))
      .toBe('Waiting: the car is in the pits: drive out first');
  });

  it('formats seconds', () => {
    expect(fmtS(0)).toBe('0 s');
    expect(fmtS(59.2)).toBe('1:00');
    expect(fmtS(600)).toBe('10:00');
    expect(fmtS(-3)).toBe('0 s');
  });

  it('says what the driver process is doing', () => {
    expect(driverLine(off)).toBe('Driver not running. Arm starts it.');
    expect(driverLine({ ...off, driver_seen_ms: 5000 })).toBe('Driver not running (no heartbeat).');
    const procs: Procs = { pad, bind: proc, live: { ...proc, running: true, label: 'drive' }, python: '', python_found: true, ml_dir: '', models: '' };
    expect(driverLine({ ...off, phase: 'arming', procs })).toBe('Driver starting…');
    expect(driverLine({ ...off, driver: { state: 'waiting', combo: 'ac-x' } })).toBe('Driver ready for ac-x, waiting for the switch.');
    expect(driverLine({ ...off, phase: 'armed', driver: { state: 'waiting', combo: 'ac-x' } })).toBe('Driver ready for ac-x.');
    expect(driverLine({ ...off, driver: { state: 'driving', speed_kmh: 151.4, steer: -0.123, gas: 1, brake: 0, offset_m: 0.42 } }))
      .toBe('Driving: 151 km/h · steer -0.12 · gas 1.00 · brake 0.00 · 0.4 m off the line');
    expect(driverLine({ ...off, driver: { state: 'disarmed', reason: 'real input: axis 0 on MOZA' } })).toBe('Driver disarmed: real input: axis 0 on MOZA');
  });

  it('shows focus only while on', () => {
    expect(focusLine(off)).toBeNull();
    expect(focusLine({ ...off, phase: 'arming' })).toBe('Game window: checking…');
    expect(focusLine({ ...off, phase: 'armed', focused: true, window: 'steam_app_244210' })).toBe('Game window focused (steam_app_244210)');
    expect(focusLine({ ...off, phase: 'armed', focused: false, window: 'firefox' })).toBe('Game window not focused (firefox)');
    expect(focusLine({ ...off, phase: 'arming', focused: false, window: 'firefox' })).toBe('Not in the game yet (firefox)');
  });
});

describe('virtual pad and binding', () => {
  it('pad status', () => {
    expect(padLine(pad)).toEqual({ text: 'Off · no virtual pad', tone: 'off' });
    expect(padLine({ ...pad, wanted: true }).tone).toBe('warn');
    expect(padLine({ ...pad, wanted: true, running: true, device: true })).toEqual({ text: 'On · the game can see "laptrace RL driver"', tone: 'on' });
    expect(padLine({ ...pad, device: true }).text).toBe('On (started outside laptrace)');
    expect(padLine({ ...pad, note: 'the pad keeps exiting, turned off: boom' }).text).toBe('Off: the pad keeps exiting, turned off: boom');
  });

  it('bind status', () => {
    expect(bindLine(proc)).toBe('');
    expect(bindLine({ ...proc, running: true, label: 'steer', up_s: 12.2 })).toBe('Steering moving · 48 s left. Click the Steering box in the game now.');
    expect(bindLine({ ...proc, label: 'brake', exit: 'exited', lines: ['$ drive bind --axis brake', 'brake back at rest (stopped)', ''] })).toBe('brake back at rest (stopped)');
    expect(bindLine({ ...proc, label: 'throttle', exit: 'exited with code 1', lines: ['$ drive bind'] })).toBe('Throttle: exited with code 1');
  });
});

describe('models', () => {
  it('combo id as data.py', () => {
    expect(slug('ks_mazda_mx5_cup')).toBe('ks_mazda_mx5_cup');
    expect(slug('Lime Rock (2)')).toBe('lime_rock__2');
    expect(comboId('ac', 'rt_lime_rock_park', 'no_chicane', 'ks_mazda_mx5_cup')).toBe('ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup');
    expect(comboId('evo', 'kyalami', '', 'ferrari_296_gt3')).toBe('evo-kyalami-default-ferrari_296_gt3');
    expect(liveCombo({ game: 'evo', connected: true, statics: { track: 'kyalami', track_config: 'gp', car: 'ferrari_296_gt3' } })).toBe('evo-kyalami-gp-ferrari_296_gt3');
    expect(liveCombo({ connected: false })).toBeNull();
    expect(liveCombo(null)).toBeNull();
  });

  it('defaults to the newest model of the live combo', () => {
    const m = (combo: string, dir: string, mtime: number): Model => ({ path: `/m/${dir}/${combo}.rl.pt`, combo, dir, label: `${dir} · ${combo}`, mtime });
    const list = [m('ac-a', 'dev', 10), m('ac-b', '2026-12-02', 30), m('ac-a', '2026-12-02', 20)];
    expect(pickModel(list, 'ac-a')?.path).toBe('/m/2026-12-02/ac-a.rl.pt');
    expect(pickModel(list, 'ac-z')?.path).toBe('/m/2026-12-02/ac-b.rl.pt');
    expect(pickModel(list, null)?.combo).toBe('ac-b');
    expect(pickModel([], 'ac-a')).toBeNull();
  });
});
