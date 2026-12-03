import { describe, expect, it } from 'vitest';
import { count, lapRows, release, ROWS, sessionRows, usedLine, worthShowing, type LapFundamentals, type Numbers, type SessionFundamentals, type Totals } from './fundamentals';

const zero: Numbers = { coast_s: 0, coast_m: 0, throttle_lifts: 0, releases: 0, sharp_releases: 0, release_s: null, steer_corrections: 0 };
const totals: Totals = { ...zero, full_throttle_pct: 61.4 };
const lap = (over: Partial<LapFundamentals>): LapFundamentals => ({ ...totals, lap_id: 1, lap_ms: 90000, has_inputs: true, complete: true, corners: [], fixes: [], ...over });

describe('fundamentals', () => {
  it('writes counts and times', () => {
    expect(count(3)).toBe('3');
    expect(count(2.25)).toBe('2.3');
    expect(release(zero)).toBe('—');
    expect(release({ ...zero, release_s: 0.456 })).toBe('0.46 s');
    const t: Totals = { ...totals, coast_s: 1.26, coast_m: 41.6, releases: 8.5, sharp_releases: 2 };
    expect(ROWS.map((r) => r.text(t))).toEqual(['1.3 s · 42 m', '61%', '0', '—', '2 of 8.5', '0']);
  });

  it('pairs the laps by corner, leaving out a lap without pedals', () => {
    const c = (corner: number, coast_s: number) => ({ ...zero, coast_s, corner, phase: 'into' as const });
    const a = lap({ corners: [c(1, 0.5), c(2, 0)] }), b = lap({ corners: [c(2, 0.3), c(3, 0.4)] });
    expect(lapRows(a, b).map((r) => [r.corner, r.one?.coast_s ?? null, r.two?.coast_s ?? null])).toEqual([[1, 0.5, null], [2, 0, 0.3], [3, null, 0.4]]);
    expect(lapRows({ ...a, has_inputs: false }, b).map((r) => r.corner)).toEqual([2, 3]);
    expect(lapRows(null, null)).toEqual([]);
  });

  it('shows a session average beside its best lap, only corners where something happened', () => {
    const s: SessionFundamentals = {
      left_out: 2, best_lap_id: 1, avg: totals, best: totals, fixes: [],
      laps: [{ ...totals, lap_id: 1, lap_index: 1, lap_ms: 1 }, { ...totals, lap_id: 2, lap_index: 2, lap_ms: 2 }],
      corners: [{ corner: 1, phase: null, coast_laps: 0, avg: zero, best: zero }, { corner: 2, phase: 'out', coast_laps: 2, avg: zero, best: { ...zero, steer_corrections: 1 } }],
    };
    expect(worthShowing(sessionRows(s)).map((r) => r.corner)).toEqual([2]);
    expect(usedLine(s)).toBe('Average of 2 laps; 2 left out (not a full timed lap, or more than 7% slower than the best).');
    expect(usedLine({ ...s, left_out: 0, laps: s.laps.slice(0, 1) })).toBe('One lap counted.');
  });
});
