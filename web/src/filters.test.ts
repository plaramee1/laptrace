import { describe, expect, it } from 'vitest';
import type { Lap } from './api';
import { applyFilter } from './filters';

const now = new Date('2026-11-29T18:00:00').getTime();
const lap = (p: Partial<Lap>): Lap => ({
  id: 1, game: 'ac', track: 'lime', layout: '', car: 'mx5', lap_number: 1, lap_ms: 60_000, sector_ms: [],
  valid: true, kind: 'timed', invalid_reason: null, track_length_m: 2360, sample_count: 100,
  recorded_at: now - 3600_000, personal_best: false, has_setup: false, driver: '', source: 'player', tag: null, ...p,
});

describe('applyFilter', () => {
  const laps = [
    lap({ id: 1 }),
    lap({ id: 2, valid: false }),
    lap({ id: 3, kind: 'outlap', valid: false }),
    lap({ id: 4, car: 'gt3' }),
    lap({ id: 5, track: 'spa' }),
    lap({ id: 6, recorded_at: now - 3 * 86_400_000 }),
    lap({ id: 7, recorded_at: now - 30 * 86_400_000 }),
  ];
  const ids = (f: Parameters<typeof applyFilter>[1]) => applyFilter(laps, f, now).map((l) => l.id);
  const base = { track: '', car: '', validOnly: false, hideOutLaps: false, when: 'all' as const, others: true };

  it('keeps everything with no filter', () => expect(ids(base)).toHaveLength(7));
  it('filters by track and car', () => {
    expect(ids({ ...base, track: 'lime|' })).toEqual([1, 2, 3, 4, 6, 7]);
    expect(ids({ ...base, track: 'lime|', car: 'gt3' })).toEqual([4]);
  });
  it('valid only and hide out laps', () => {
    expect(ids({ ...base, validOnly: true })).not.toContain(2);
    expect(ids({ ...base, hideOutLaps: true })).not.toContain(3);
  });
  it('hides other drivers when asked', () => {
    const withAi = [...laps, lap({ id: 8, source: 'ai', driver: 'Gus' })];
    expect(applyFilter(withAi, { ...base, others: false }, now).map((l) => l.id)).not.toContain(8);
    expect(applyFilter(withAi, base, now).map((l) => l.id)).toContain(8);
  });
  it('by date', () => {
    expect(ids({ ...base, when: 'week' })).not.toContain(7);
    expect(ids({ ...base, when: 'today' })).toEqual([1, 2, 3, 4, 5]);
  });
});
