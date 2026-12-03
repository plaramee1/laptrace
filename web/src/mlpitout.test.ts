import { describe, expect, it } from 'vitest';
import { carXZ, fitView, inPits, phaseLabel, phaseSteps, pitoutSummary, runs, type PitoutFile } from './mlpitout';
import { driverLine, headline, type ArmView } from './mldrive';

const file: PitoutFile = {
  combo: 'evo-kyalami-gp-ferrari_296_gt3',
  x: [0, 1, 2, 3, 4, 5], z: [0, 0, 0, 1, 2, 3], v: [0, 10, 20, 30, 40, 50], src: [0, 0, 0, 1, 1, 2],
  handover_from: 4, length_m: 6, pit_limit_kmh: 60, merge: 'synthetic',
  departures: [{ laps: [47], metres: 15, seconds: 2, end: 'ended', max_kmh: 45 }, { laps: [77, 78], metres: 162, seconds: 18, end: 'stopped', max_kmh: 42 }],
};

describe('start from the pits', () => {
  it('knows when the car is in the pits, EVO included', () => {
    expect(inPits(null)).toBe(false);
    expect(inPits({ connected: false, graphics: { is_in_pit: 1 } })).toBe(false);
    expect(inPits({ connected: true, graphics: { is_in_pit: 1 } })).toBe(true);
    expect(inPits({ connected: true, graphics: { is_in_pit: 0, is_in_pit_lane: 1 } })).toBe(true);
    // EVO: is_in_pit stays 0, the player's car says in_pitlane
    expect(inPits({ connected: true, graphics: { is_in_pit: 0 }, cars: { cars: [{ ai: true, in_pitlane: true }, { ai: false, in_pitlane: true }] } })).toBe(true);
    expect(inPits({ connected: true, graphics: { is_in_pit: 0 }, cars: { cars: [{ ai: true, in_pitlane: true }, { ai: false, in_pitlane: false }] } })).toBe(false);
    expect(carXZ({ connected: true, graphics: { coords: [1, 2, 3] } })).toEqual([1, 3]);
    expect(carXZ({ connected: false, graphics: { coords: [1, 2, 3] } })).toBeNull();
  });

  it('names the phases and marks where it is', () => {
    expect(phaseLabel('pit exit')).toBe('Pit exit');
    expect(phaseLabel('handover')).toBe('Handing over');
    expect(phaseLabel(null)).toBeNull();
    expect(phaseSteps('handover').map((s) => s.state)).toEqual(['done', 'now', 'next']);
    expect(phaseSteps('rl').map((s) => s.label)).toEqual(['Pit exit', 'Handing over', 'RL']);
    expect(phaseSteps(null)).toEqual([]);
  });

  it('shows the phase on the drive card', () => {
    const v: ArmView = { phase: 'armed', engaged: true, countdown_s: null, left_s: 95, max_s: 120, reason: null, driver_seen_ms: 10, focused: true, window: null,
      driver: { state: 'driving', phase: 'pit exit', speed_kmh: 32, steer: 0.1, gas: 0.4, brake: 0, offset_m: 11.5 } };
    expect(headline(v).text).toBe('Driving · Pit exit · 1:35 left');
    expect(driverLine(v)).toMatch(/^Driving: Pit exit: 32 km\/h/);
    expect(headline({ ...v, driver: { ...v.driver!, phase: 'rl' } }).text).toBe('Driving · 1:35 left');
  });

  it('says what the path is made of, and what was never driven', () => {
    const s = pitoutSummary(file);
    expect(s).toContain('3 m averaged from 2 of your pit exits (laps 47, 77, 78)');
    expect(s).toContain('from 4 m');
    expect(s).toContain('never driven');
    expect(pitoutSummary({ ...file, merge: 'driven', src: [0, 0, 0, 0, 0, 0] })).not.toContain('never driven');
  });

  it('maps the world into the box, +z down', () => {
    const m = fitView([[0, 0], [100, 50]], 220, 120, 10);
    const [ax, az] = m([0, 0]);
    const [bx, bz] = m([100, 50]);
    expect(ax).toBeCloseTo(10);
    expect(bx).toBeCloseTo(210);
    expect(bz).toBeGreaterThan(az);
    expect(bz - az).toBeCloseTo(100);
  });

  it('splits the path by what it is made of, joined end to end', () => {
    const r = runs(file, (p) => p);
    expect(r.map((x) => x.src)).toEqual([0, 1, 2]);
    expect(r[1].points.split(' ')[0]).toBe('2.0,0.0'); // starts where the demos end
    expect(r[2].points.split(' ').length).toBe(2);
  });
});
