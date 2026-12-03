import { describe, expect, it } from 'vitest';
import { filterRaces, isPodium, isWin, lapsText, NO_FILTER, positions, tally, trackKey, trackLabel, type Race } from './races';

const race = (p: Partial<Race>): Race => ({
  id: 1, started_at: 0, ended_at: 0, game: 'ac', track: 'monza', layout: '', car: 'ks_ferrari_488_gt3', driver: 'Charlie',
  start_position: 5, finish_position: 2, field_size: 8, laps: 3, total_laps: 3, best_lap_ms: 110_000,
  incidents: 0, penalties: 0, winner: 'Ayrton', finished: true, session_key: 1, ...p,
});

describe('race log', () => {
  const races = [
    race({ id: 1, finish_position: 1 }),
    race({ id: 2, finish_position: 3, car: 'bmw_m4_gt3' }),
    race({ id: 3, finish_position: 6, track: 'spa' }),
    race({ id: 4, finish_position: 1, finished: false, laps: 1 }),
    race({ id: 5, finish_position: 2, track: 'ks_nordschleife', layout: 'endurance', game: 'evo' }),
  ];

  it('wins and podiums need the flag', () => {
    expect(races.filter(isWin).map((r) => r.id)).toEqual([1]);
    expect(races.filter(isPodium).map((r) => r.id)).toEqual([1, 2, 5]);
  });

  it('filters by game, track, car and result', () => {
    expect(filterRaces(races, NO_FILTER)).toHaveLength(5);
    expect(filterRaces(races, { ...NO_FILTER, track: 'monza|' }).map((r) => r.id)).toEqual([1, 2, 4]);
    expect(filterRaces(races, { ...NO_FILTER, car: 'bmw_m4_gt3' }).map((r) => r.id)).toEqual([2]);
    expect(filterRaces(races, { ...NO_FILTER, game: 'evo' }).map((r) => r.id)).toEqual([5]);
    expect(filterRaces(races, { ...NO_FILTER, result: 'podium' }).map((r) => r.id)).toEqual([1, 2, 5]);
    expect(filterRaces(races, { ...NO_FILTER, result: 'dnf' }).map((r) => r.id)).toEqual([4]);
  });

  it('tallies per track, most races first', () => {
    const t = tally(races, trackKey, trackLabel);
    expect(t[0]).toEqual({ key: 'monza|', label: 'Monza', races: 3, wins: 1, podiums: 2, avg_finish: 2 });
    expect(t.find((x) => x.key === 'ks_nordschleife|endurance')?.label).toBe('Nordschleife · Endurance');
    expect(t.find((x) => x.key === 'spa|')).toMatchObject({ wins: 0, podiums: 0, avg_finish: 6 });
  });

  it('shows positions gained and lost', () => {
    expect(positions({ start_position: 5, finish_position: 2 })).toBe('P5 → P2 (+3)');
    expect(positions({ start_position: 2, finish_position: 4 })).toBe('P2 → P4 (−2)');
    expect(positions({ start_position: 3, finish_position: 3 })).toBe('P3 → P3');
    expect(positions({ start_position: null, finish_position: 3 })).toBe('P3');
    expect(positions({ start_position: null, finish_position: null })).toBe('—');
  });

  it('shows laps of a lap race and of a timed race', () => {
    expect(lapsText({ laps: 3, total_laps: 5 })).toBe('3 / 5');
    expect(lapsText({ laps: 12, total_laps: 0 })).toBe('12');
  });
});
