import { describe, expect, it } from 'vitest';
import {
  axisWords, calibLine, calibrateLine, canUse, carLabel, curveAt, fitCells, fmtLen, goodAxes, liveGameCar, rows, runRow,
  type AxisFit, type Calib, type RunSummary,
} from './mlruns';
import type { ProcView } from './mldrive';

const ax = (o: Partial<AxisFit> = {}): AxisFit => ({
  axis: 'steer', n: 600, lag_s: 0.1, gain: 0.84, deadzone: 0.05, cover: 1, curve: [[0, 0], [0.05, 0], [1, 0.8]], rms: 0.012, ok: true, note: null, ...o,
});

const run: RunSummary = {
  id: '20261202T143456-789-drive', mode: 'drive', started: null, game: 'evo', track: 'kyalami', layout: 'gp', car: 'ferrari_296_gt3',
  combo: 'evo-kyalami-gp-ferrari_296_gt3', model: null, calib: null, ended: true, reason: 'real input: axis 0 on MOZA', frames: 1800, seconds: 61.4, fit: null,
};

describe('runs list', () => {
  it('one row per run', () => {
    expect(runRow(run)).toEqual({ when: '–', mode: 'Drive', car: 'EVO · ferrari_296_gt3', model: '', len: '1:01', end: 'real input: axis 0 on MOZA', fit: '' });
    expect(runRow({ ...run, model: '/m/night/evo-x/gen-012/work/rl/evo-x.rl.pt' }).model).toBe('night gen-012');
    expect(runRow({ ...run, ended: false, reason: null }).end).toBe('running, or ended without a stop line');
    expect(runRow({ ...run, mode: 'calibrate', fit: { steer: ax(), gas: ax({ ok: false, note: 'noisy' }) } }).fit).toBe('fit: steer');
    expect(runRow({ ...run, fit: { steer: ax({ ok: false }) } }).fit).toBe('fit not usable');
    expect(fmtLen(9.6)).toBe('10 s');
    expect(fmtLen(null)).toBe('–');
    expect(carLabel('ac', '')).toBe('AC');
  });

  it('a run can be used only with a good axis and its car', () => {
    expect(canUse(run)).toBe(false);
    expect(canUse({ ...run, fit: { brake: ax({ ok: false }) } })).toBe(false);
    expect(canUse({ ...run, fit: { brake: ax() } })).toBe(true);
    expect(canUse({ ...run, car: '', fit: { brake: ax() } })).toBe(false);
    expect(goodAxes({ steer: ax(), gas: ax(), brake: ax({ ok: false }) })).toEqual(['steer', 'gas']);
  });
});

describe('fit and calibration', () => {
  it('fit cells', () => {
    expect(fitCells(ax())).toEqual({ gain: '0.84', dz: '5 %', lag: '100 ms', err: '0.012', status: 'good' });
    expect(fitCells(ax({ ok: false, note: 'only 20% of the axis was used' })).status).toBe('not used: only 20% of the axis was used');
  });

  it('says which calibration the driver applies', () => {
    expect(calibLine(null, null).tone).toBe('off');
    expect(calibLine(null, { game: 'evo', car: 'f296' })).toEqual({ text: 'EVO · f296: no calibration. Commands go to the pad unchanged.', tone: 'off' });
    const c: Calib = { game: 'evo', car: 'f296', label: 'calibrate run 20261202T1434', steer: ax(), brake: ax({ deadzone: 0, lag_s: 0.033, gain: 1.02 }) };
    const l = calibLine(c, { game: 'evo', car: 'f296' });
    expect(l.tone).toBe('on');
    expect(l.text).toBe('EVO · f296: Steering: game reads 0.84× the pad, 5 % dead zone, 100 ms lag · Brake: game reads 1.02× the pad, 33 ms lag (from the calibrate run 20261202T1434). The driver pre-compensates.');
    expect(axisWords('Throttle', ax({ deadzone: 0.004 }))).toBe('Throttle: game reads 0.84× the pad, 100 ms lag');
  });

  it('the Calibrate process line', () => {
    const p: ProcView = { running: true, pid: 1, up_s: 3, exit: null, label: 'calibrate', lines: ['$ drive calibrate', 'click into the game: sweeping starts in 5 s (brake held)', 'steer: sweeping'] };
    expect(calibrateLine(p)).toBe('Calibrating… steer: sweeping');
    expect(calibrateLine({ ...p, running: false, lines: [...p.lines, 'refusing to calibrate: the car is not in the pits: stop in the pit lane first'] }))
      .toBe('refusing to calibrate: the car is not in the pits: stop in the pit lane first');
    expect(calibrateLine({ ...p, label: 'preview' })).toBe('');
    expect(calibrateLine({ ...p, running: false, lines: [], exit: 'exited with code 1' })).toBe('Calibration exited with code 1');
  });

  it('the live game and car', () => {
    expect(liveGameCar({ connected: true, game: 'evo', statics: { car: 'f296' } })).toEqual({ game: 'evo', car: 'f296' });
    expect(liveGameCar({ connected: true, statics: { car: 'mx5' } })).toEqual({ game: 'ac', car: 'mx5' });
    expect(liveGameCar({ connected: false })).toBeNull();
    expect(liveGameCar(null)).toBeNull();
  });
});

describe('chart data', () => {
  it('rows with x and any value', () => {
    expect(rows([0, 1, null, 3], [1, null, 2, null], [null, null, 5, 7])).toEqual([0, 3]);
    expect(rows([0, null, 2])).toEqual([0, 2]);
  });

  it('a curve on a grid', () => {
    const c: [number, number][] = [[0, 0], [0.1, 0], [1, 0.9]];
    expect(curveAt(c, [0, 0.05, 0.55, 1, 1.2]).map((v) => Math.round(v * 1000) / 1000)).toEqual([0, 0, 0.45, 0.9, 0.9]);
    expect(curveAt([], [0.3])).toEqual([0.3]);
  });
});
