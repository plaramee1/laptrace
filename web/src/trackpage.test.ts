import { describe, expect, it } from 'vitest';
import { carKm, cornerBests, fastestShown, parseTrackHash, slowestCorners, trackHash, trackKm, trackName, type CarRow } from './trackpage';
import { fmtKm, kmLine, type Distance } from './distance';

const row = (car: string, lap_ms: number | null, corners: Array<[number, number, number]> = []): CarRow => ({
  car, laps: 3, valid_laps: lap_ms == null ? 0 : 2, last_driven: 0,
  best: lap_ms == null ? null : { lap_id: lap_ms, lap_ms, sector_ms: [], ideal_ms: null, sim_ms: null, top_kmh: 250, recorded_at: 0, corners: corners.map(([n, ms, min_kmh]) => ({ n, ms, min_kmh })) },
});

describe('track hash', () => {
  it('round-trips, layout and odd characters included', () => {
    const t = { game: 'evo', track: 'Kyalami', layout: 'GP' };
    expect(trackHash(t)).toBe('#/track/evo/Kyalami/GP');
    expect(parseTrackHash(trackHash(t))).toEqual(t);
    const odd = { game: 'ac', track: 'ks laguna/seca', layout: '' };
    expect(parseTrackHash(trackHash(odd))).toEqual(odd);
  });
  it('is null for the track list', () => {
    expect(parseTrackHash('#/track')).toBeNull();
    expect(parseTrackHash('#/laps')).toBeNull();
  });
  it('names the track with its layout', () => {
    expect(trackName({ track: 'rt_lime_rock_park', layout: 'no_chicane' })).toBe('Lime Rock Park · No Chicane');
    expect(trackName({ track: 'Kyalami', layout: '' })).toBe('Kyalami');
  });
});

describe('corners across cars', () => {
  const cars = [row('m4', 111_615, [[1, 7303, 66], [2, 5012, 81], [3, 1950, 149]]), row('296', 111_261, [[1, 7153, 76], [2, 5456, 83], [3, 2196, 128]]), row('r8', null)];
  it('finds the fastest time through each corner', () => {
    expect([...cornerBests(cars).entries()]).toEqual([[1, 7153], [2, 5012], [3, 1950]]);
  });
  it('picks the slowest corners by their lowest speed, in lap order', () => {
    expect(slowestCorners(cars, 2)).toEqual([1, 2]);
    expect(slowestCorners([row('r8', null)])).toEqual([]);
  });
  it('takes the fastest shown car as the delta reference', () => {
    expect(fastestShown(cars, new Set([0, 1, 2]))).toBe(1);
    expect(fastestShown(cars, new Set([0, 2]))).toBe(0);
    expect(fastestShown(cars, new Set([2]))).toBe(-1);
  });
});

describe('km driven', () => {
  const d: Distance = {
    total: { km: 120, excluded_km: 4.5, laps: 30 },
    cars: [],
    tracks: [{ game: 'evo', track: 'Kyalami', layout: 'GP', km: 80.2, excluded_km: 0, laps: 19 }],
    combos: [{ game: 'evo', track: 'Kyalami', layout: 'GP', car: 'm4', km: 22.6, excluded_km: 4.5, laps: 5 }],
  };
  const k = { game: 'evo', track: 'Kyalami', layout: 'GP' };
  it('finds the track and the car at the track', () => {
    expect(trackKm(d, k)?.km).toBe(80.2);
    expect(carKm(d, k, 'm4')?.laps).toBe(5);
    expect(carKm(d, k, 'r8')).toBeNull();
    expect(carKm(null, k, 'm4')).toBeNull();
  });
  it('formats km and says the excluded part', () => {
    expect(fmtKm(22.64)).toBe('22.6 km');
    expect(fmtKm(1234.4)).toBe('1,234 km');
    expect(kmLine(d.combos[0])).toBe('27.1 km (4.5 km in excluded sessions)');
    expect(kmLine(d.tracks[0])).toBe('80.2 km');
  });
});
