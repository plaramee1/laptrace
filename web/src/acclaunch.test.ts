import { describe, expect, it } from 'vitest';
import { accClasses, accSteps, accTrackLine, filterAccCars, filterAccTracks, firstPick, menuHint, trackBest, type AccCar, type AccStatus } from './acclaunch';

const none = { km: 0, laps: 0, sessions: 0, best: [], races: 0, wins: 0, podiums: 0, dnfs: 0, last_driven: null };
const car = (model: number, id: string, name: string, cls: string, stats: Partial<AccCar['stats']> = {}): AccCar => ({ model, id, name, class: cls, year: 2023, stats: { ...none, ...stats } });

const s: AccStatus = {
  found: true, writable: true, note: null, running: false, launched_at: null,
  cars: [
    car(34, 'porsche_992_gt3_r', 'Porsche 992 GT3 R', 'GT3', { laps: 4, best: [{ track: 'spa', layout: '', best_ms: 138000, laps: 4 }] }),
    car(61, 'porsche_718_cayman_gt4_mr', 'Porsche 718 Cayman GT4 MR', 'GT4'),
    car(28, 'porsche_992_gt3_cup', 'Porsche 992 GT3 Cup', 'Cup', { laps: 2, best: [{ track: 'spa', layout: '', best_ms: 150000, laps: 2 }] }),
    car(30, 'bmw_m4_gt3', 'BMW M4 GT3', 'GT3'),
  ],
  tracks: [
    { id: 'spa', name: 'Spa-Francorchamps', country: 'Belgium', length_m: 7004, pits: 82 },
    { id: 'monza', name: 'Monza', country: 'Italy', length_m: 5793, pits: 29 },
  ],
  current: { track: 'monza', car: 30 },
  backups: [],
};

describe('the ACC pick', () => {
  it('starts from what seasonEntity.json holds', () => {
    expect(firstPick(s)).toEqual({ mode: 'practice', car: 'bmw_m4_gt3', track: 'monza' });
    expect(firstPick({ ...s, current: { track: null, car: null } })).toEqual({ mode: 'practice' });
    expect(firstPick({ ...s, current: { track: 'gone', car: 999 } })).toEqual({ mode: 'practice' });
  });

  it('tells what to open in ACC', () => {
    expect(menuHint({ mode: 'race' }, true)).toContain('Quick Race');
    expect(menuHint({ mode: 'practice' }, false)).toContain('pick the car and track there');
  });
});

describe('the catalogue', () => {
  it('orders classes as ACC does', () => {
    expect(accClasses(s.cars)).toEqual([['GT3', 2], ['GT4', 1], ['Cup', 1]]);
  });

  it('filters cars by class and words', () => {
    expect(filterAccCars(s.cars, 'GT3', '').map((c) => c.model)).toEqual([34, 30]);
    expect(filterAccCars(s.cars, '', 'porsche cup').map((c) => c.model)).toEqual([28]);
    expect(filterAccTracks(s.tracks, 'belg').map((t) => t.id)).toEqual(['spa']);
  });

  it('describes a track and its best lap over all cars', () => {
    expect(accTrackLine(s.tracks[0])).toBe('Belgium · 7.00 km · 82 pits');
    expect(trackBest(s.cars).get('spa')).toEqual({ laps: 6, best: 138000 });
  });

  it('steps go on with ACC live', () => {
    expect(accSteps(null, false, null).map((x) => x[1])).toEqual([false, false, false]);
    expect(accSteps(1, false, { connected: true, game: 'acc', graphics: { status: 2 } }).map((x) => x[1])).toEqual([true, true, true]);
    expect(accSteps(1, false, { connected: true, game: 'ac', graphics: { status: 2 } }).map((x) => x[1])).toEqual([true, false, false]);
  });
});
