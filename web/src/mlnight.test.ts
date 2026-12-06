import { describe, expect, it } from 'vitest';
import { chartData, endText, endTone, episodeRow, fmtDist, fmtLap, lastNightLine, modelLabel, stateLine, summaryLine, type Episode, type NightSettings, type NightView } from './mlnight';

const ep = (o: Partial<Episode> = {}): Episode => ({
  id: 1, night_ms: 0, model: '/m/2026-12-04/ac-road_america-default-ks_mazda_mx5_cup.rl.pt', combo: 'ac-road_america-default-ks_mazda_mx5_cup',
  started_ms: new Date(2026, 11, 5, 1, 23).getTime(), ended_ms: new Date(2026, 11, 5, 1, 24, 5).getTime(),
  end: 'off_track', end_label: 'off track', reason: 'driver: off track: 1.2 m past the left edge', engaged: true, distance_m: 812.4, lap_ms: null, lap_valid: null, ...o,
});

const settings: NightSettings = { enabled: true, start: '01:00', end: '07:00', give_up_after: 3, model: null };
const view: NightView = { state: 'driving', doing: 'Episode 3: driving', night_ms: 1, episodes: 2, fails: 0, stopped_until_ms: null, stopped_reason: null, last_end: null, controls_switched: false };

describe('night training episodes', () => {
  it('formats a row', () => {
    const now = new Date(2026, 11, 5, 9, 0);
    expect(episodeRow(ep(), now)).toEqual({
      when: '01:23', model: '2026-12-04 · ac-road_america-default-ks_mazda_mx5_cup', end: 'off track: 1.2 m past the left edge', dist: '812 m', lap: '–', len: '1:05',
    });
    expect(episodeRow(ep({ engaged: false, end: 'no_take_over' }), now).dist).toBe('did not drive');
    expect(episodeRow(ep({ lap_ms: 152_345, lap_valid: false }), now).lap).toBe('2:32.345 (invalid)');
    expect(fmtDist(2345)).toBe('2.35 km');
    expect(fmtLap(61_005)).toBe('1:01.005');
    expect(modelLabel('x.rl.pt')).toBe('x');
    expect(modelLabel('/m/2026-12-02-sim3/work/rl/ac-x.rl.pt')).toBe('2026-12-02-sim3 · ac-x');
    expect(episodeRow(ep({ end: 'no_telemetry', end_label: 'no telemetry', reason: 'driver: telemetry stale (900 ms old)' }), now).end).toBe('no telemetry: telemetry stale (900 ms old)');
  });

  it('sums up and charts by how it ended', () => {
    const eps = [ep(), ep({ end: 'time', end_label: 'time', distance_m: 4000, lap_ms: 151_000, lap_valid: true }), ep({ end: 'start_failed', engaged: false, distance_m: null })];
    expect(summaryLine(eps)).toBe('3 episodes · 2 drove · furthest 4.00 km · 1 lap, best 2:31.000');
    expect(summaryLine([])).toBe('No episodes yet.');
    const d = chartData(eps);
    expect(d.x).toEqual([1, 2, 3]);
    expect(d.bad).toEqual([812.4, null, null]);
    expect(d.ok).toEqual([null, 4000, null]);
    expect(d.other).toEqual([null, null, 0]);
    expect(endTone('real_input')).toBe('stop');
    expect(endTone('no_telemetry')).toBe('bad');
    expect(endTone('pad_not_read')).toBe('bad'); // #357: AC never moved under the pad
    const stuck: Episode = { id: 1, night_ms: 0, model: 'm', combo: 'c', started_ms: 0, ended_ms: 41000, end: 'pad_not_read', end_label: 'pad not read', reason: 'driver: no telemetry for 201 ms; asked for throttle for 34 s and the car never moved (the game read gas 0.00, brake 1.00, 0 km/h)', engaged: true, distance_m: 0, lap_ms: null, lap_valid: null };
    expect(endText(stuck)).toBe('pad not read: no telemetry for 201 ms; asked for throttle for 34 s and the car never moved (the game read gas 0.00, brake 1.00, 0 km/h)');
  });

  it('says what the loop is doing', () => {
    expect(stateLine(view, settings)).toEqual({ text: 'Driving · Episode 3: driving', tone: 'on' });
    expect(stateLine(view, { ...settings, enabled: false })).toEqual({ text: 'Off', tone: 'off' });
    expect(stateLine({ ...view, state: 'off', doing: 'Off.' }, settings)).toEqual({ text: 'On · not started yet', tone: 'wait' });
    expect(stateLine({ ...view, state: 'recovering', doing: '' }, settings)).toEqual({ text: 'Recovering', tone: 'warn' });
  });
});

describe('last night', () => {
  it('shows why a night never started, the next morning', () => {
    const now = new Date(2026, 11, 6, 9, 0);
    const l = { night_ms: new Date(2026, 11, 6, 1, 0).getTime(), started_ms: null, ended_ms: new Date(2026, 11, 6, 7, 0).getTime(), episodes: 0, why: 'x', text: 'never started — AC: use the laptrace RL controls first' };
    expect(lastNightLine(l, now)).toBe('Last night: never started — AC: use the laptrace RL controls first');
    expect(lastNightLine(null, now)).toBe('');
    expect(lastNightLine(l, new Date(2026, 11, 8, 9, 0))).toMatch(/^Night of .*6: never started/);
  });
});
