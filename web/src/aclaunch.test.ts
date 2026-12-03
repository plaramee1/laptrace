import { describe, expect, it } from 'vitest';
import { acCarLine, acClasses, acSteps, acTrackLine, aiOf, filterAcCars, filterAcTracks, firstPick, fit, fromCombo, maxAi, pickLines, request, starredAcCars, starredAcTracks, toCombo, trackImage, trackLaps, type AcCar, type AcStatus, type AcTrack } from './aclaunch';
import { byGame, type Stars } from './stars';

const none = { km: 0, laps: 0, sessions: 0, best: [], races: 0, wins: 0, podiums: 0, dnfs: 0, last_driven: null };
const car = (id: string, name: string, cls: string, stats: Partial<AcCar['stats']> = {}): AcCar => ({
  id, name, brand: name.split(' ')[0], class: cls, year: null, power: '160bhp', weight: '', skin: '00', skins: 3, stats: { ...none, ...stats },
});
const track = (id: string, layout: string, pits: number, ai = true): AcTrack => ({ key: `${id}|${layout}`, id, layout, name: `${id} ${layout}`.trim(), country: 'USA', length_m: 6448, pits, ai, preview: true, outline: true });

const s: AcStatus = {
  found: true, note: null, running: false, launched_at: null,
  cars: [
    car('ks_mazda_mx5_cup', 'Mazda MX5 Cup', 'race', { laps: 26, best: [{ track: 'lilski_road_america', layout: '', best_ms: 158000, laps: 10 }, { track: 'rt_lime', layout: 'no_chicane', best_ms: 0, laps: 16 }] }),
    car('ks_bmw_m4', 'BMW M4', 'street'),
    car('a_bmw', 'BMW E30', 'street', { laps: 2, best: [{ track: 'lilski_road_america', layout: '', best_ms: 150000, laps: 2 }] }),
  ],
  tracks: [track('lilski_road_america', '', 24), track('ADT', '', 10, false), track('spa', '2022', 6)],
  weather: [{ id: '4_mid_clear', name: 'Mid Clear', kind: 16 }, { id: 'sol_35_rain', name: 'Rain (Sol)', kind: 7 }],
  // race.ini is all lower case
  current: { mode: 'race', car: 'ks_mazda_mx5_cup', skin: '04_cup_29', track: 'lilski_road_america|', laps: 5, ai: 15, ai_level: 100, aggression: 0, start: 7, weather: '4_mid_clear', time: '14:25', ambient: 21 },
  backups: [],
};

describe('the pick', () => {
  it('starts from the race set up last', () => {
    expect(firstPick(s)).toEqual({ mode: 'race', car: 'ks_mazda_mx5_cup', skin: '04_cup_29', track: 'lilski_road_america|', laps: 5, ai: 15, ai_level: 100, aggression: 0, start: 7, weather: '4_mid_clear', time: '14:25', ambient: 21 });
    const p = firstPick({ ...s, current: { ...s.current, mode: 'practice', car: 'gone', track: 'adt|', ai: 0 } });
    expect(p).toMatchObject({ mode: 'practice', track: 'ADT|' });
    expect(p.car).toBeUndefined();
    expect(p.ai).toBeUndefined();
  });

  it('cuts AI cars to the track', () => {
    expect([maxAi(s.tracks[0]), maxAi(s.tracks[1]), maxAi(s.tracks[2]), maxAi(undefined)]).toEqual([23, 0, 5, 0]);
    expect(fit(s, { ...firstPick(s), track: 'spa|2022' })).toMatchObject({ ai: 5, start: 6 });
    expect(fit(s, { ...firstPick(s), track: 'ADT|' })).toMatchObject({ ai: 0, start: 1 });
    expect(aiOf(s, { mode: 'race', track: 'lilski_road_america|' })).toBe(9);
    expect(aiOf(s, { mode: 'race', track: 'spa|2022' })).toBe(5);
  });

  it('sends weather, time and air only when changed', () => {
    const p = firstPick(s);
    expect(request(s, p)).toEqual({ mode: 'race', car: 'ks_mazda_mx5_cup', skin: '04_cup_29', track: 'lilski_road_america|', ai: 15, laps: 5, ai_level: 100, aggression: 0, start: 7 });
    expect(request(s, { ...p, mode: 'practice', weather: 'sol_35_rain', time: '09:00', ambient: 12 })).toEqual({ mode: 'practice', car: p.car, skin: p.skin, track: p.track, weather: 'sol_35_rain', time: '09:00', ambient: 12 });
    expect(request(s, { mode: 'race', car: 'ks_bmw_m4', track: 'spa|2022' })).toMatchObject({ ai: 5, start: 6, laps: 5, ai_level: 90 });
  });

  it('goes to a favourite and back', () => {
    const p = firstPick(s);
    expect(toCombo(p).game).toBe('ac');
    expect(fromCombo(s, toCombo(p))).toEqual({ pick: p, notes: [] });
    const r = fromCombo(s, toCombo({ ...p, car: 'gone', track: 'gone|x', weather: 'gone' }));
    expect(r.notes).toEqual(['The car gone is not in AC any more.', 'The track gone x is not in AC any more.']);
    expect(r.pick.car ?? r.pick.skin ?? r.pick.track ?? r.pick.weather).toBeUndefined();
    expect(pickLines(s, p)).toEqual({ car: 'Mazda MX5 Cup', track: 'lilski_road_america', rest: 'Race · 5 laps · 15 AI · Mid Clear · 14:25' });
    expect(pickLines(s, { mode: 'practice' })).toEqual({ car: 'No car', track: 'No track', rest: 'Practice' });
  });
});

describe('the lists', () => {
  it('filter', () => {
    const f = { cls: '', driven: 'all' as const, q: '' };
    expect(filterAcCars(s.cars, { ...f, q: 'bmw' }).map((c) => c.id)).toEqual(['ks_bmw_m4', 'a_bmw']);
    expect(filterAcCars(s.cars, { ...f, q: 'mx5 cup' }).length).toBe(1);
    expect(filterAcCars(s.cars, { ...f, cls: 'street', driven: 'driven' }).map((c) => c.id)).toEqual(['a_bmw']);
    expect(filterAcCars(s.cars, { ...f, driven: 'new' }).map((c) => c.id)).toEqual(['ks_bmw_m4']);
    expect(filterAcTracks(s.tracks, '2022').map((t) => t.key)).toEqual(['spa|2022']);
    const es = [{ ...track('alcaniz', '', 20), country: 'Spain' }, track('spa_old', '', 20), track('spa', '', 20)];
    expect(filterAcTracks(es, 'spa').map((t) => t.id)).toEqual(['spa', 'spa_old', 'alcaniz']);
    expect(acClasses(s.cars)).toEqual([['street', 2], ['race', 1]]);
  });

  it('stars are AC\'s own', () => {
    const st: Stars = { cars: ['ac:ks_bmw_m4', 'evo:a_bmw'], tracks: ['ac:adt|', 'ac:spa|'], favourites: [], last: null };
    expect(starredAcCars(st, s.cars).map((c) => c.id)).toEqual(['ks_bmw_m4']);
    expect(starredAcTracks(st, s.tracks).map((t) => t.key)).toEqual(['ADT|', 'spa|2022']);
  });

  it('favourites never reach the EVO pages', () => {
    const fav = (id: number, combo: object) => ({ id, name: String(id), combo, created_ms: id });
    const st = byGame({ cars: [], tracks: [], favourites: [fav(1, toCombo(firstPick(s))), fav(2, { car_id: 'x' })], last: null });
    expect(st.favourites.map((f) => f.id)).toEqual([2]);
    expect(st.acFavourites?.map((f) => f.id)).toEqual([1]);
  });

  it('say what they know', () => {
    expect(acCarLine(s.cars[1])).toBe('BMW · street · 160bhp');
    expect(acTrackLine(s.tracks[0])).toBe('USA · 6.45 km · 24 pits');
    expect(acTrackLine({ ...s.tracks[0], length_m: null, pits: null })).toBe('USA');
    expect(trackLaps(s.cars).get('lilski_road_america|')).toEqual({ laps: 12, best: 150000 });
    expect(trackLaps(s.cars).get('rt_lime|no_chicane')).toEqual({ laps: 16, best: 0 });
    expect(trackImage(s.tracks[0], 'outline')).toBe('/api/ac/image/track/lilski_road_america/-/outline');
    expect(trackImage(track('a b', 'x y', 1), 'preview')).toBe('/api/ac/image/track/a%20b/x%20y/preview');
  });
});

it('launch steps', () => {
  const on = (l: Parameters<typeof acSteps>[2], at: number | null = null, run = false) => acSteps(at, run, l).map((x) => x[1]);
  expect(on(null)).toEqual([false, false, false]);
  expect(on(null, 5)).toEqual([true, false, false]);
  expect(on({ connected: true, game: 'evo', graphics: { status: 2 } })).toEqual([false, false, false]);
  expect(on({ connected: true, game: 'ac', graphics: { status: 0 } })).toEqual([true, true, false]);
  expect(on({ connected: true, game: 'ac', graphics: { status: 2 } })).toEqual([true, true, true]);
});
