import { describe, expect, it } from 'vitest';
import { fmtLap, paceText, realLaps, stateLine, type RealStatus, type RealView, type VersionRow } from './mlreal';

const status: RealStatus = {
  combo: 'ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup', dir: '/x', state: 'ready', detail: 'Run 3: v2 (candidate) is ready. Put the car on track, then Arm.',
  driving: 'v2', run_count: 2, best: 'v1', candidate: 'v2', last_stop: { reason: 'session limit of 180 s', run: 2, v: 'v1', at: '2026-12-02T15:00:00' },
  versions: [], runs: [], updated_at: '2026-12-02T15:00:01',
};
const view = (s: Partial<RealView> = {}): RealView => ({ status, status_age_ms: 500, keep_training: true, laps: [], ...s });
const ver = (v: Partial<VersionRow>): VersionRow => ({ v: 'v1', parent: 'v0', made: 'trained', status: 'best', sim_lap_s: 58.9, verdict: null, lap_s: 61.2, laps: [61.2, 62.0], pace: 1.04, runs: 2, incidents: 0, metres: 3000, ...v });

describe('learning panel', () => {
  it('says what realtrain is doing', () => {
    expect(stateLine(view({ status: null })).text).toContain('not running');
    expect(stateLine(view())).toEqual({ text: status.detail, tone: 'ready' });
    expect(stateLine(view({ status: { ...status, state: 'training', detail: 'Training from v1: update 40' } })).tone).toBe('training');
    expect(stateLine(view({ status_age_ms: 60_000 })).text).toContain('not answering');
    expect(stateLine(view({ status: { ...status, state: 'stopped', detail: 'Stopped: Ctrl-C' }, status_age_ms: 60_000 })).text).toBe('Stopped: Ctrl-C');
  });

  it('formats lap times and pace', () => {
    expect(fmtLap(58.5541)).toBe('58.554');
    expect(fmtLap(108.0584)).toBe('1:48.058');
    expect(fmtLap(61.0)).toBe('1:01.000');
    expect(fmtLap(null)).toBe('–');
    expect(paceText(1.042)).toBe('+4.2 %');
    expect(paceText(0.99)).toBe('-1.0 %');
    expect(paceText(null)).toBe('–');
  });

  it("prefers the server's recorded laps of a version, timed and valid only", () => {
    const laps = [
      { id: 9, track: 't', car: 'c', lap_ms: 60_500, valid: true, kind: 'timed', recorded_at: 0, version: 'v1' },
      { id: 8, track: 't', car: 'c', lap_ms: 59_000, valid: false, kind: 'timed', recorded_at: 0, version: 'v1' },
      { id: 7, track: 't', car: 'c', lap_ms: 70_000, valid: true, kind: 'out', recorded_at: 0, version: 'v1' },
    ];
    expect(realLaps(ver({}), laps)).toBe('1:00.500');
    expect(realLaps(ver({}), [])).toBe('1:01.200, 1:02.000');
    expect(realLaps(ver({ laps: [] }), [])).toBe('–');
    expect(realLaps(ver({ laps: [64, 63, 62, 61, 65] }), [])).toBe('1:01.000, 1:02.000, 1:03.000 (+2)');
  });
});
