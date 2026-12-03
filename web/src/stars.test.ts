import { describe, expect, it } from 'vitest';
import type { EvoCar, EvoTrack, LaunchStatus } from './evomods';
import type { Combo as MasteryCombo } from './mastery';
import { carKey, comboFromPick, comboLines, favouriteName, isStarred, pickFromCombo, starredCars, starredTracks, suggestions, trackKey, trackStarred, withStar, type Stars } from './stars';

const stats = { km: 0, laps: 0, sessions: 0, best: [], races: 0, wins: 0, podiums: 0, dnfs: 0, last_driven: null };
const car = (id: string, name: string, guid: string | null, selected = false): EvoCar => ({ id, name, brand: '', year: 2024, class: 'GT3', mass_kg: null, guid, selected, stats });
const track = (name: string, layout: string, writable = true, max_drivers = 20): EvoTrack => ({
  key: `${name}|${layout}`, name, layout, event: '', nation: '', continent: '', max_drivers, length_m: 4000, seen: true, source: 'save', writable, map: null,
});

const tracks = [track('Kyalami', 'GP', true, 16), track('Brands Hatch', 'GP'), track('Brands Hatch', 'Indy'), track('Imola', 'GP', false)];
const status: LaunchStatus = {
  running: false, launched_at: null, saved_dir: '', content: { found: true, trusted: true, build_id: null, note: null },
  cars: [car('ks_bmw_m4_gt3', 'BMW M4 GT3 Evo', 'g-bmw', true), car('ks_ferrari_296_gt3', 'Ferrari 296 GT3', 'g-fer'), car('ks_ferrari_f2004', 'Ferrari F2004', null)],
  car_note: null,
  modes: [
    { mode: 'practice', found: true, byte_exact: true, tracks, current: { track: 'Brands Hatch|GP', laps: null, opponents: null, time: [14, 30] }, max_drivers: 20 },
    { mode: 'race', found: true, byte_exact: true, tracks, current: { track: 'Kyalami|GP', laps: 5, opponents: 9, time: [15, 0] }, max_drivers: 20 },
  ],
  last_mode: 'practice', weather: 0, weather_names: ['Clear', 'Few clouds', 'Overcast', 'Light rain', 'Rain', 'Heavy rain', 'Storm', 'Custom'], backups: [],
};

const empty: Stars = { cars: [], tracks: [], favourites: [], last: null };

describe('star keys', () => {
  it('are lower case and per layout', () => {
    expect(carKey('evo', 'ks_BMW_m4_gt3')).toBe('evo:ks_bmw_m4_gt3');
    expect(trackKey('evo', 'Brands Hatch', 'Indy')).toBe('evo:brands hatch|indy');
    expect(trackKey('ac', 'ks_nurburgring', '')).toBe('ac:ks_nurburgring|');
  });

  it('a whole-track star covers every layout', () => {
    const s = withStar(empty, 'track', trackKey('evo', 'Brands Hatch', ''), true);
    expect(trackStarred(s, 'evo', 'Brands Hatch', 'Indy')).toBe(true);
    expect(trackStarred(s, 'evo', 'brands hatch', 'GP')).toBe(true);
    expect(trackStarred(s, 'evo', 'Kyalami', 'GP')).toBe(false);
    expect(starredTracks(s, tracks).map((t) => t.key)).toEqual(['Brands Hatch|GP', 'Brands Hatch|Indy']);
  });

  it('toggles without duplicates and filters cars', () => {
    let s = withStar(null, 'car', carKey('evo', 'ks_ferrari_296_gt3'), true);
    s = withStar(s, 'car', carKey('evo', 'ks_ferrari_296_gt3'), true);
    expect(s.cars).toEqual(['evo:ks_ferrari_296_gt3']);
    expect(starredCars(s, status.cars).map((c) => c.id)).toEqual(['ks_ferrari_296_gt3']);
    s = withStar(s, 'car', carKey('evo', 'ks_ferrari_296_gt3'), false);
    expect(isStarred(s, 'car', 'evo:ks_ferrari_296_gt3')).toBe(false);
    expect(starredCars(null, status.cars)).toEqual([]);
  });
});

describe('combos', () => {
  it('records the whole pick, filling in from EVO\'s saves', () => {
    expect(comboFromPick(status, { mode: 'practice' })).toEqual({ mode: 'practice', car_id: 'ks_bmw_m4_gt3', car: 'g-bmw', track: 'Brands Hatch|GP', weather: 0, time: '14:30' });
    expect(comboFromPick(status, { mode: 'race', car: 'g-fer', laps: 8, weather: 3 }))
      .toEqual({ mode: 'race', car_id: 'ks_ferrari_296_gt3', car: 'g-fer', track: 'Kyalami|GP', weather: 3, time: '15:00', laps: 8, opponents: 9 });
  });

  it('fills the Drive panel from a combo, by car id, keeping what it does not say', () => {
    const r = pickFromCombo(status, { mode: 'practice', weather: 2 }, { mode: 'race', car_id: 'ks_ferrari_296_gt3', car: 'old-guid', track: 'Brands Hatch|Indy', laps: 12, opponents: 30, time: '09:15' });
    expect(r.notes).toEqual([]);
    expect(r.pick).toEqual({ mode: 'race', car: 'g-fer', weather: 2, track: 'Brands Hatch|Indy', laps: 12, opponents: 19, time: '09:15' });
    // a suggestion: car and track only, the current mode stays
    const s = pickFromCombo(status, { mode: 'race', laps: 3 }, { car_id: 'ks_bmw_m4_gt3', track: 'Kyalami|GP', opponents: 40 });
    expect(s.pick).toEqual({ mode: 'race', laps: 3, car: 'g-bmw', track: 'Kyalami|GP', opponents: 15 });
  });

  it('respects what EVO cannot take', () => {
    const r = pickFromCombo(status, { mode: 'practice', track: 'Kyalami|GP' }, { mode: 'practice', car_id: 'ks_ferrari_f2004', track: 'Imola|GP', weather: 7 });
    expect(r.pick).toEqual({ mode: 'practice', track: 'Kyalami|GP' });
    expect(r.notes).toEqual(["Ferrari F2004 can't be pre-selected yet: pick it once in EVO.", 'Imola GP: pick it once in EVO first.']);
    expect(pickFromCombo(status, { mode: 'practice' }, { car_id: 'gone' }).notes).toEqual(['That car is not in EVO any more.']);
    const noRace = { ...status, modes: [status.modes[0], { ...status.modes[1], found: false }] };
    expect(pickFromCombo(noRace, { mode: 'practice' }, { mode: 'race', laps: 5 }).pick).toEqual({ mode: 'practice' });
  });

  it('labels a combo', () => {
    const c = { mode: 'race' as const, car_id: 'ks_bmw_m4_gt3', track: 'Kyalami|GP', laps: 5, opponents: 9, weather: 4, time: '15:00' };
    expect(comboLines(status, c)).toEqual({ car: 'BMW M4 GT3 Evo', track: 'Kyalami GP', rest: 'Race · 5 laps · 9 AI · Rain · 15:00' });
    expect(comboLines(status, { mode: 'practice' })).toEqual({ car: 'Car as in EVO', track: 'Track as in EVO', rest: 'Practice' });
    expect(favouriteName(status, c)).toBe('BMW M4 GT3 Evo · Kyalami GP');
  });
});

describe('suggestions', () => {
  const mc = (car: string, trackName: string, layout: string, gap: number | null, sim = 100_000): MasteryCombo => ({
    game: 'evo', track: trackName, layout, car, pb_ms: 0, pb_lap_id: 1, valid_laps: 10, sim_ms: sim, pct: 105, level: 'club',
    next: gap == null ? null : { level: 'pro', target_ms: 0, gap_ms: gap }, consistency: { within: 0, of: 0 }, last_driven: 0,
  });

  it('nearest next level first, only combos the launcher can fill', () => {
    const combos = [
      mc('BMW M4 GT3 Evo', 'Kyalami', 'GP', 900),
      mc('Ferrari 296 GT3', 'Brands Hatch', 'Indy', 300),
      mc('Ferrari F2004', 'Kyalami', 'GP', 10), // no GUID
      mc('BMW M4 GT3 Evo', 'Imola', 'GP', 20), // not writable
      mc('BMW M4 GT3 Evo', 'Brands Hatch', 'GP', null), // top level
      { ...mc('BMW M4 GT3', 'Kyalami', 'GP', 5), game: 'ac' },
    ];
    const s = suggestions(status, combos);
    expect(s.map((x) => x.combo)).toEqual([
      { mode: 'practice', car_id: 'ks_ferrari_296_gt3', car: 'g-fer', track: 'Brands Hatch|Indy' },
      { mode: 'practice', car_id: 'ks_bmw_m4_gt3', car: 'g-bmw', track: 'Kyalami|GP' },
    ]);
    expect(s[0].why).toBe('0.30 s to Pro');
    expect(suggestions(status, combos, 1)).toHaveLength(1);
  });
});
