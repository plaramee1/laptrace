import { describe, expect, it } from 'vitest';
import { importedBest } from './share';
import { comboKey, driverLabel, type Lap } from './api';

const lap = (p: Partial<Lap>): Lap => ({
  id: 1, game: 'ac', track: 't', layout: '', car: 'c', lap_number: 1, lap_ms: 100_000, sector_ms: [], valid: true, kind: 'timed',
  invalid_reason: null, track_length_m: 1000, sample_count: 10, recorded_at: 0, personal_best: false, has_setup: false,
  driver: 'Max', source: 'import', tag: null, ...p,
});

describe('share', () => {
  it('keeps each imported driver\'s fastest valid lap per car/track', () => {
    const laps = [
      lap({ id: 1, lap_ms: 101_000 }),
      lap({ id: 2, lap_ms: 99_000 }),
      lap({ id: 3, lap_ms: 90_000, valid: false }),
      lap({ id: 4, driver: 'Ana', lap_ms: 98_000 }),
      lap({ id: 5, source: 'ai', lap_ms: 80_000 }),
      lap({ id: 6, car: 'other', lap_ms: 97_000 }),
    ];
    const m = importedBest(laps, comboKey);
    expect(m.get('ac|t||c')!.map((l) => l.id)).toEqual([4, 2]);
    expect(m.get('ac|t||other')!.map((l) => l.id)).toEqual([6]);
  });
  it('labels imported laps with the driver alone', () => {
    expect(driverLabel(lap({}))).toBe('Max');
  });
});
