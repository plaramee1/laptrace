import { describe, expect, it } from 'vitest';
import { carLine, changes, pictureSource, weatherChoices, classes, counts, drivenTracks, filterCars, filterItems, filterTracks, fmtBytes, fmtKm, fmtTod, hasChanges, isDriven, originLabel, raceLine, statLine, step, trackLabel, type EvoCar, type EvoItem, type EvoTrack, type LaunchStatus } from './evomods';

const items: EvoItem[] = [
  { id: 'ks_ferrari_296_gt3', name: 'Ferrari 296 GT3', origin: 'builtin', driven: true },
  { id: 'ks_bmw_m4_gt3', name: 'BMW M4 GT3', origin: 'builtin', driven: false },
  { id: 'my_car', name: 'My Car', origin: 'mod', driven: false, source: '123' },
  { id: 'old_mod', name: 'Old Mod', origin: 'unknown', driven: true },
];

describe('evo content', () => {
  it('filters by origin, driven and text', () => {
    expect(filterItems(items, 'all', '').length).toBe(4);
    expect(filterItems(items, 'builtin', '').map((i) => i.id)).toEqual(['ks_ferrari_296_gt3', 'ks_bmw_m4_gt3']);
    expect(filterItems(items, 'mod', '').map((i) => i.id)).toEqual(['my_car']);
    expect(filterItems(items, 'driven', '').map((i) => i.id)).toEqual(['ks_ferrari_296_gt3', 'old_mod']);
    expect(filterItems(items, 'all', ' gt3 ').length).toBe(2);
    expect(filterItems(items, 'all', 'my_c').map((i) => i.name)).toEqual(['My Car']);
  });

  it('counts and labels', () => {
    expect(counts(items)).toEqual({ builtin: 2, mod: 1, driven: 2 });
    expect(originLabel('unknown')).toBe('Not in game list (likely a packed mod)');
    expect(fmtBytes(69070749696)).toBe('69.1 GB');
    expect(fmtBytes(5)).toBe('5 B');
    expect(fmtBytes(2500)).toBe('3 kB');
  });
});


const stats = (laps: number, races = 0, best: { track: string; layout: string; best_ms: number; laps: number }[] = []) =>
  ({ km: laps * 4.5, laps, sessions: laps ? 1 : 0, best, races, wins: 0, podiums: races, dnfs: 0, last_driven: laps ? 1 : null });
const car = (id: string, name: string, cls: string, guid: string | null, s = stats(0), selected = false): EvoCar =>
  ({ id, name, brand: name.split(' ')[0], year: 2022, class: cls, mass_kg: 1300, guid, selected, stats: s });
const kyalami: EvoTrack = { key: 'Kyalami|GP', name: 'Kyalami', layout: 'GP', event: 'GP Race', nation: 'RSA', continent: 'Africa', max_drivers: 20, length_m: 4522, seen: true, source: 'save', writable: true, map: 'kyalami-gp.svg' };
const monza: EvoTrack = { ...kyalami, key: 'Monza|GP', name: 'Monza', nation: 'ITA', continent: 'Europe', seen: false, source: 'content', writable: false, map: null };

const status: LaunchStatus = {
  running: false,
  launched_at: null,
  saved_dir: '/x',
  content: { found: true, trusted: true, build_id: '25170311', note: null },
  cars: [
    car('ks_ferrari_296_gt3', 'Ferrari 296 GT3', 'GT3', 'f', stats(19, 4, [{ track: 'Kyalami', layout: 'GP', best_ms: 111261, laps: 19 }])),
    car('ks_bmw_m4_gt3', 'BMW M4 GT3', 'GT3', 'b', stats(0), true),
    car('ks_toyota_gr86', 'Toyota GR86', 'Road', null),
    car('ks_ferrari_sf_25', 'Ferrari SF-25', 'Formula', null),
  ],
  car_note: null,
  modes: [
    { mode: 'practice', found: true, byte_exact: true, tracks: [], current: { track: 'Kyalami|GP', laps: null, opponents: null, time: [10, 45] }, max_drivers: 20 },
    { mode: 'race', found: true, byte_exact: true, tracks: [kyalami, monza], current: { track: 'Kyalami|GP', laps: 5, opponents: 9, time: [15, 0] }, max_drivers: 20 },
  ],
  last_mode: 'race',
  weather: 0,
  weather_names: ['Clear', 'Scattered clouds', 'Broken clouds', 'Overcast', 'Drizzle', 'Rain', 'Heavy rain', 'Custom', 'Damp'],
  backups: [],
};

describe('evo launcher', () => {
  it('labels tracks and cars', () => {
    expect(trackLabel(kyalami)).toBe('Kyalami GP');
    expect(trackLabel(monza)).toBe('Monza GP (pick once in EVO)');
    expect(carLine(status.cars[0], { power_hp: 600 })).toBe('Ferrari · 2022 · GT3 · 600 hp · 1300 kg');
    expect(statLine(status.cars[0])).toBe('85.5 km · 19 laps');
    expect(raceLine(status.cars[0])).toBe('4 races · 4 podiums');
    expect(raceLine(status.cars[2])).toBe('');
    expect(statLine(status.cars[2])).toBe('Not driven yet');
    expect(fmtKm(123.4)).toBe('123 km');
    expect(fmtTod([9, 5])).toBe('09:05');
  });

  it('filters cars by class, driven and text', () => {
    expect(classes(status.cars)).toEqual(['Formula', 'GT3', 'Road']);
    expect(filterCars(status.cars, { cls: 'GT3', driven: 'all', q: '' }).map((c) => c.id)).toEqual(['ks_ferrari_296_gt3', 'ks_bmw_m4_gt3']);
    expect(filterCars(status.cars, { cls: '', driven: 'driven', q: '' }).map((c) => c.id)).toEqual(['ks_ferrari_296_gt3']);
    expect(filterCars(status.cars, { cls: '', driven: 'new', q: 'ferrari' }).map((c) => c.id)).toEqual(['ks_ferrari_sf_25']);
    expect(filterTracks([kyalami, monza], 'europe').map((t) => t.name)).toEqual(['Monza']);
    const d = drivenTracks(status.cars);
    expect(isDriven(kyalami, d)).toBe(true);
    expect(isDriven(monza, d)).toBe(false);
    expect(isDriven(monza, new Set(['monza|']))).toBe(true);
  });

  it('sends only what differs from the saves', () => {
    expect(changes(status, { mode: 'race', track: 'Kyalami|GP', car: 'b', laps: 5, opponents: 9, weather: 0, time: '15:00' })).toEqual({ mode: 'race' });
    expect(hasChanges(status, { mode: 'race', track: 'Kyalami|GP', car: 'b', laps: 5, opponents: 9 })).toBe(false);
    expect(changes(status, { mode: 'race', car: 'f', laps: 8, opponents: 3, weather: 5, time: '13:30' })).toEqual({ mode: 'race', car: 'f', laps: 8, opponents: 3, weather: 5, time: '13:30' });
    expect(changes(status, { mode: 'practice', laps: 8, opponents: 3 })).toEqual({ mode: 'practice' });
    expect(hasChanges(status, { mode: 'practice' })).toBe(true); // the menu's last mode changes
  });

  it('tracks launch progress from /api/live', () => {
    expect(step(null, false, null)).toBe('idle');
    expect(step(1, false, { connected: false, game: null, graphics: null })).toBe('launched');
    expect(step(null, true, null)).toBe('launched');
    expect(step(1, true, { connected: true, game: 'evo', graphics: { status: 1 } })).toBe('bridge');
    expect(step(1, true, { connected: true, game: 'evo', graphics: { status: 2 } })).toBe('session');
    expect(step(1, true, { connected: true, game: 'ac', graphics: { status: 2 } })).toBe('launched');
  });
});

describe('evo pages', () => {
  it('launcher and content are separate nav entries', async () => {
    const { activeItem } = await import('./nav');
    // #282: the launcher is the Drive link; content and mods are Mods ▸ EVO.
    expect(activeItem('#/evo/launch')?.item.label).toBe('Drive');
    expect(activeItem('#/evo/launch')?.group.label).toBe('Drive');
    expect(activeItem('#/ac/launch')?.item.label).toBe('Drive');
    expect(activeItem('#/evo')?.item.label).toBe('EVO');
    expect(activeItem('#/evo')?.group.label).toBe('Mods');
  });
});

describe('game pictures', () => {
  const photo = { image: '/evo/x.webp', page: 'p', file: 'f', author: 'a', licence: 'CC BY' };
  it('prefers the game picture over the web photo', () => {
    expect(pictureSource('/api/evo/image/cars/ks_a.jpg', photo)).toEqual({ src: '/api/evo/image/cars/ks_a.jpg', credit: undefined });
    expect(pictureSource(null, photo)).toEqual({ src: '/evo/x.webp', credit: photo });
    expect(pictureSource(undefined, undefined)).toBeNull();
  });
  it('weather choices carry the game pictures, Custom only when set in EVO', () => {
    const names = ['Clear', 'Scattered clouds', 'Broken clouds', 'Overcast', 'Drizzle', 'Rain', 'Heavy rain', 'Custom', 'Damp'];
    const imgs = names.map((_, i) => (i === 8 ? null : `/api/evo/image/weather/${i}.jpg`));
    const w = weatherChoices({ weather: 0, weather_names: names, weather_images: imgs });
    expect(w.map((x) => x.value)).toEqual([0, 1, 2, 3, 4, 5, 6, 8]);
    expect(w[5]).toEqual({ value: 5, name: 'Rain', image: '/api/evo/image/weather/5.jpg' });
    expect(w[7].image).toBeNull();
    expect(weatherChoices({ weather: 7, weather_names: names }).find((x) => x.value === 7)).toEqual({ value: 7, name: 'Custom (as set in EVO)', image: null });
  });
});
