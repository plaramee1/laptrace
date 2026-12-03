import { describe, expect, it } from 'vitest';
import { consistencyText, fmtDriven, parseWeekHash, raceResult, topCorners, weekHash, weekLabel, type ComboWeek, type Race } from './weekly';

const combo = (over: Partial<ComboWeek> = {}): ComboWeek => ({
  game: 'ac', track: 'monza', layout: '', car: 'mx5',
  sessions: 1, laps: 10, valid_laps: 8, driven_ms: 900_000, pbs: 0,
  best_ms: 100_000, best_lap_id: 1, pb_before_ms: null, pb_before_lap_id: null,
  avg_ms: 101_000, std_ms: 500, prev_week_ms: null, prev_avg_ms: null, prev_std_ms: null,
  sim_ms: null, corners: [], ...over,
});

describe('weekly', () => {
  it('round-trips the week in the hash', () => {
    expect(parseWeekHash(weekHash(1_795_392_000_000))).toBe(1_795_392_000_000);
    expect(parseWeekHash('#/weekly')).toBeNull();
    expect(parseWeekHash('#/weekly?week=abc')).toBeNull();
  });

  it('formats time driven', () => {
    expect(fmtDriven(0)).toBe('0 min');
    expect(fmtDriven(45 * 60_000)).toBe('45 min');
    expect(fmtDriven(125 * 60_000)).toBe('2 h 05 min');
  });

  it('labels a week within and across months', () => {
    expect(weekLabel(new Date(2026, 10, 23).getTime(), undefined, 'en-US')).toBe('Nov 23 – 29');
    expect(weekLabel(new Date(2026, 10, 30).getTime(), undefined, 'en-US')).toBe('Nov 30 – Dec 6');
  });

  it('picks, per car/track, the corners that improved most and those losing most to the sim', () => {
    const a = combo({ corners: [
      { n: 1, dir: 'R', vs_before_ms: -250, vs_sim_ms: 100 },
      { n: 2, dir: 'L', vs_before_ms: -10, vs_sim_ms: 600 },
      { n: 3, dir: 'L', vs_before_ms: 80, vs_sim_ms: 10 },
    ] });
    const b = combo({ car: 'gt3', corners: [{ n: 4, dir: '', vs_before_ms: -400, vs_sim_ms: null }] });
    const { improved, costing } = topCorners([a, b]);
    expect(improved.map((x) => [x.car, x.n, x.ms])).toEqual([['mx5', 1, -250], ['gt3', 4, -400]]);
    expect(costing.map((x) => [x.n, x.ms])).toEqual([[2, 600], [1, 100]]);
    expect(topCorners([a, b], 1).costing.map((x) => x.n)).toEqual([2]);
  });

  it('says whether laps got steadier than the last week driven', () => {
    expect(consistencyText(combo({ std_ms: null, valid_laps: 1 }))).toBe('one valid lap');
    expect(consistencyText(combo())).toBe('±0.50 s');
    expect(consistencyText(combo({ prev_std_ms: 900 }))).toBe('±0.50 s, steadier than ±0.90 s');
    expect(consistencyText(combo({ prev_std_ms: 300 }))).toBe('±0.50 s, less steady than ±0.30 s');
    expect(consistencyText(combo({ prev_std_ms: 480 }))).toBe('±0.50 s, about the same');
  });

  it('writes a race result', () => {
    const r = { start_position: 5, finish_position: 2, field_size: 8 } as Race;
    expect(raceResult(r)).toBe('P5 → P2 of 8');
    expect(raceResult({ ...r, start_position: 2 })).toBe('P2 of 8');
    expect(raceResult({ ...r, finish_position: null })).toBe('—');
  });
});
