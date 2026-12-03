import { describe, expect, it } from 'vitest';
import {
  cornerColumns, countsText, DEFAULT_FILTER, fit, heatColor, hiddenCounts, incidentsHash, incidentText, keptIncidents, keptLaps,
  parseIncidentsHash, perCorner, problemCorners, sessionsOf, type Filter, type IncLap, type Incident,
} from './offtrack';

const DAY = 86_400_000;
const NOW = 100 * DAY;

const lap = (id: number, over: Partial<IncLap> = {}): IncLap => ({
  id, car: 'ks_mazda_mx5_cup', session: 1, recorded_at: NOW - id * 1000, lap_ms: 60_000, kind: 'timed', valid: true,
  invalid_reason: null, source: 'player', tag: null, driver: 'Charlie', ...over,
});

const inc = (lap_id: number, kind: Incident['kind'], corner: number | null, over: Partial<Incident> = {}): Incident => ({
  lap_id, kind, pos: 0.5, x: 0, z: 0, speed_kmh: 121.4, duration_ms: 400, wheel: 3, how: 'tyres', corner, ...over,
});

const filter = (over: Partial<Filter> = {}): Filter => ({ ...DEFAULT_FILTER, kinds: { ...DEFAULT_FILTER.kinds }, ...over });

describe('incidents page', () => {
  it('links round-trip', () => {
    const t = { game: 'evo', track: 'Kyalami', layout: 'GP' };
    expect(incidentsHash(t)).toBe('#/incidents/evo/Kyalami/GP');
    expect(parseIncidentsHash(incidentsHash(t, 'Ferrari 296 GT3'))).toEqual({ ...t, car: 'Ferrari 296 GT3' });
    expect(parseIncidentsHash('#/incidents/ac/rt_lime_rock_park/no_chicane')).toEqual({ game: 'ac', track: 'rt_lime_rock_park', layout: 'no_chicane', car: '' });
    expect(parseIncidentsHash('#/track/ac/x')).toBeNull();
  });

  it('hides pit/out and RL laps by default, like the laps lists', () => {
    const laps = [
      lap(1),
      lap(2, { kind: 'outlap', valid: false, invalid_reason: 'out lap' }),
      lap(3, { invalid_reason: 'pit', valid: false }),
      lap(4, { tag: 'rl-real' }),
      lap(5, { source: 'ghost', session: null }),
      lap(6, { valid: false, invalid_reason: '4 tyres off track' }),
    ];
    expect(keptLaps(laps, filter(), NOW).map((l) => l.id)).toEqual([1, 6]);
    expect(hiddenCounts(laps, filter(), NOW)).toEqual({ pit: 2, rl: 2 });
    expect(keptLaps(laps, filter({ pit: true, rl: true }), NOW)).toHaveLength(6);
  });

  it('filters by session and period', () => {
    const laps = [lap(1, { session: 10 }), lap(2, { session: 20, recorded_at: NOW - 40 * DAY })];
    expect(keptLaps(laps, filter({ session: 20 }), NOW).map((l) => l.id)).toEqual([2]);
    expect(keptLaps(laps, filter({ days: 30 }), NOW).map((l) => l.id)).toEqual([1]);
    expect(sessionsOf([...laps, lap(3, { session: 10 }), lap(4, { session: null })]).map((s) => [s.key, s.laps])).toEqual([[10, 2], [20, 1]]);
  });

  it('counts per corner, most laps first, and picks the problem corners', () => {
    const incidents = [
      inc(1, 'off', 5), inc(1, 'lock', 5), inc(2, 'off', 5), inc(3, 'lock', 5),
      inc(1, 'spin', 2), inc(1, 'spin', 2), inc(1, 'spin', 2),
      inc(2, 'slow', 7), inc(4, 'slow', 7),
      inc(3, 'off', null),
    ];
    const rows = perCorner(incidents, [1, 2, 3, 4]);
    expect(rows.map((r) => [r.n, r.laps.length, r.total])).toEqual([[5, 3, 4], [7, 2, 2], [2, 1, 3]]);
    expect(rows[0].counts).toEqual({ off: 2, lock: 2, spin: 0, slow: 0 });
    expect(rows[1].laps).toEqual([2, 4]);
    // Four laps: a problem corner repeats on two or more; one lap's three wheelspins do not.
    expect(problemCorners(rows, 4).map((r) => r.n)).toEqual([5, 7]);
    // Twenty laps: 20 % = four laps.
    expect(problemCorners(rows, 20)).toEqual([]);
  });

  it('kind chips filter the incidents, and only the kept laps count', () => {
    const r = { incidents: [inc(1, 'off', 1), inc(1, 'lock', 1), inc(9, 'off', 1)] };
    const f = filter();
    f.kinds.lock = false;
    expect(keptIncidents(r, [lap(1)], f).map((i) => i.kind)).toEqual(['off']);
  });

  it('says what happened', () => {
    expect(countsText({ off: 3, lock: 1, spin: 0, slow: 2 })).toBe('3 off · 1 lock-up · 2 spins/moments');
    expect(incidentText(inc(1, 'off', 1, { wheel: 4 }))).toBe('4 wheels off, 0.4 s at 121 km/h');
    expect(incidentText(inc(1, 'off', 1, { how: 'edge', past_m: 2.34, wheel: 4 }))).toBe('Off track, 2.3 m past the edge, 0.4 s at 121 km/h');
    expect(incidentText(inc(1, 'off', 1, { how: 'game', wheel: 0 }))).toBe('Lap invalidated by the game at 121 km/h');
    expect(incidentText(inc(1, 'lock', 1, { wheel: 0b11, how: 'wheels' }))).toBe('Lock-up FL+FR, 0.4 s at 121 km/h');
    expect(incidentText(inc(1, 'slow', 1, { duration_ms: 2100 }))).toBe('Big moment: slow for 2.1 s from 121 km/h');
  });

  it('maps the world with +z down the screen', () => {
    const p = fit([[0, 0], [100, 50]], 220, 120, 10);
    expect(p(0, 0)).toEqual([10, 10]);
    expect(p(100, 50)).toEqual([210, 110]);
  });

  it('heat colours run transparent → yellow → red', () => {
    expect(heatColor(0)[3]).toBe(0);
    const lo = heatColor(0.1), hi = heatColor(0.7);
    expect(lo[1]).toBeGreaterThan(hi[1]);
    expect(hi[3]).toBeGreaterThan(lo[3]);
  });

  it('right-aligns every count header like its cells (#245)', () => {
    const cols = cornerColumns();
    expect(cols.map((c) => c.label)).toEqual(['Corner', 'Laps', 'Off track', 'Lock-ups', 'Wheelspin', 'Spins/moments', 'Lap links']);
    expect(cols.map((c) => c.num)).toEqual([false, true, true, true, true, true, false]);
  });
});
