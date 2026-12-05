import { describe, expect, it } from 'vitest';
import { cornerRows, fmtBrake, lossClass, pickRuns, sortRows, trace, type StageCoach } from './rallycoach';

const corner = (n: number, best_ms: number, best_run: number) => ({ n, text: `left ${n}`, at_m: 300 + n * 100, end_m: 330 + n * 100, from_m: 250 + n * 100, to_m: 350 + n * 100, best_ms, best_run });
const rc = (ms: number, brake_m: number | null = 380) => ({ ms, brake_m, min_kmh: 60, exit_kmh: 90 });

// A 3-corner stage, the start line at 200 m: run 1 is the best, run 2 is newer and loses on corner 2.
const sc: StageCoach = {
  track: 't', layout: '', length_m: 1000, start_m: 200, finish_m: 900, best_id: 1, theoretical_ms: 29_700,
  corners: [corner(1, 10_000, 1), corner(2, 9_700, 1), corner(3, 10_000, 2)],
  runs: [
    { id: 1, ms: 29_800, valid: true, car: 'c', recorded_at: 1, corners: [rc(10_000), rc(9_700, null), rc(10_100)] },
    { id: 2, ms: 30_500, valid: true, car: 'c', recorded_at: 2, corners: [rc(10_050), rc(10_450, 470), rc(10_000)] },
  ],
  tips: [], route: [],
};

describe('rally coach', () => {
  it('shows the latest run against the best by default', () => {
    expect(pickRuns(sc).rb?.id).toBe(2);
    expect(pickRuns(sc).ra?.id).toBe(1);
    expect(pickRuns(sc, 2, 1)).toMatchObject({ ra: { id: 2 }, rb: { id: 1 } });
  });

  it('works out each corner\'s loss, brake point and distance from the start line', () => {
    const rows = cornerRows(sc, sc.runs[1]);
    expect(rows.map((r) => r.vsBest)).toEqual([50, 750, -100]);
    expect(rows.map((r) => r.vsEver)).toEqual([50, 750, 0]);
    expect(rows[1]).toMatchObject({ n: 2, at: 300, brakeBefore: 30 }); // braked at 470 m, the corner at 500 m
    // The best run against itself: no "vs best run".
    expect(cornerRows(sc, sc.runs[0]).map((r) => r.vsBest)).toEqual([null, null, null]);
    expect(cornerRows(sc, sc.runs[0])[1].brakeBefore).toBeNull();
  });

  it('sorts by time lost, biggest first, or in stage order', () => {
    const rows = cornerRows(sc, sc.runs[1]);
    expect(sortRows(rows, 'vsBest').map((r) => r.n)).toEqual([2, 1, 3]);
    expect(sortRows(rows, 'vsEver').map((r) => r.n)).toEqual([2, 1, 3]);
    expect(sortRows(sortRows(rows, 'vsBest'), 'n').map((r) => r.n)).toEqual([1, 2, 3]);
  });

  it('says where the brake went on', () => {
    expect([fmtBrake(30), fmtBrake(-20), fmtBrake(null)]).toEqual(['30 m', '20 m in', 'lift']);
  });

  it('colours losses', () => {
    expect([lossClass(null), lossClass(-200), lossClass(50), lossClass(200), lossClass(750)]).toEqual(['none', 'gain', 'even', 'small', 'big']);
  });

  it('traces a corner forward only', () => {
    const s = { pos: [0.1, 0.2, 0.3, 0.25, 0.35, 0.5], speed_kmh: [50, 60, 70, 10, 80, 90], brake: [0, 1, 0.5, 0, 0, 0] };
    expect(trace(s, 1000, 150, 400).map((p) => p.d)).toEqual([200, 300, 350]);
  });
});
