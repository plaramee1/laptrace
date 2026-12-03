import { describe, expect, it } from 'vitest';
import { choosable, currentLivery, liveryCount, liveryGroups, liveryLine, pickGuid, type EvoLivery } from './evolivery';
import { changes, hasChanges, type EvoCar, type LaunchStatus } from './evomods';

const stats = { km: 0, laps: 0, sessions: 0, best: [], races: 0, wins: 0, podiums: 0, dnfs: 0, last_driven: null };
const car = (id: string, guid: string | null, selected: boolean, liveries: EvoLivery[]): EvoCar =>
  ({ id, name: id, brand: '', year: 2024, class: 'GT3', mass_kg: null, guid, selected, stats, liveries });
const l = (name: string, guid: string | null, version: string | null = null, label = `L${name}`, number = 0): EvoLivery => ({ name, image: `/i/${name}.jpg`, label, version, number, guid });

const fer = car('ferrari', 'f1', false, [l('1', 'f1'), l('99', 'f99')]);
const cup = car('cup', 'c12', true, [l('1', 'c11', 'ABS'), l('2', 'c12', 'ABS'), l('3~1', 'c31', 'No ABS')]);
const s = {
  running: false, launched_at: null, saved_dir: '', content: { found: true, trusted: true, build_id: null, note: null }, cars: [fer, cup], car_note: null,
  modes: [{ mode: 'practice', found: true, byte_exact: true, tracks: [], current: null, max_drivers: 20 }],
  last_mode: 'practice', weather: 0, weather_names: [], backups: [],
} as LaunchStatus;

describe('evo liveries', () => {
  it('writes the livery of the picked car only', () => {
    expect(pickGuid(s, { mode: 'practice', car: 'f1', livery: 'f99' })).toBe('f99');
    expect(pickGuid(s, { mode: 'practice', car: 'f1', livery: 'c11' })).toBe('f1');
    expect(pickGuid(s, { mode: 'practice', livery: 'c31' })).toBe('c31');
    expect(pickGuid(s, { mode: 'practice' })).toBeUndefined();
  });

  it('is a change only when EVO is on another one', () => {
    expect(changes(s, { mode: 'practice', car: 'f1', livery: 'f99' })).toEqual({ mode: 'practice', car: 'f99' });
    expect(changes(s, { mode: 'practice', car: 'c12', livery: 'c11' })).toEqual({ mode: 'practice', car: 'c11' });
    expect(changes(s, { mode: 'practice', livery: 'c12' })).toEqual({ mode: 'practice' });
    expect(hasChanges(s, { mode: 'practice', livery: 'c12' })).toBe(false);
    expect(hasChanges(s, { mode: 'practice', livery: 'c31' })).toBe(true);
  });

  it('knows which one the car is on', () => {
    expect(currentLivery(cup, undefined)?.guid).toBe('c12');
    expect(currentLivery(cup, 'c31')?.guid).toBe('c31');
    expect(currentLivery(cup, 'f99')?.guid).toBe('c12');
    const shown = car('x', null, false, [l('1', null), l('2', null)]);
    expect(choosable(shown)).toBe(false);
    expect(currentLivery(shown, undefined)?.name).toBe('1');
    expect(choosable(car('y', 'a', false, [l('1', 'a')]))).toBe(false);
  });

  it('groups by version and names them', () => {
    expect(liveryGroups(cup.liveries!).map((g) => [g.version, g.list.length])).toEqual([['ABS', 2], ['No ABS', 1]]);
    expect(liveryCount(cup.liveries!)).toBe('3 liveries · 2 versions');
    expect(liveryCount(fer.liveries!)).toBe('2 liveries');
    expect(liveryLine(l('2', 'g', 'ND2', 'Plain', 7))).toBe('ND2 · Plain · no. 7');
    expect(liveryLine(l('1', 'g', 'Tuned', 'Tuned'))).toBe('Tuned');
    expect(liveryLine({ name: '4', image: '' })).toBe('Livery 4');
  });
});
