import { beforeEach, describe, expect, it } from 'vitest';
import type { EvoCar, EvoTrack, LaunchStatus } from './evomods';
import { askFill, launcherCombo, placeName, share, takeFill, tally, tileWhy, timeLeft, type ChallengeWeek } from './challenge';

const H = 3_600_000;
const week = (o: Partial<ChallengeWeek> = {}): ChallengeWeek => ({
  week_start: 0, week_end: 168 * H, game: 'evo', track: 'Kyalami', layout: 'GP', car: 'Ferrari 296 GT3',
  target_ms: 104_000, pb_ms: 105_000, goal: '', reason: '', rerolls: 0, can_reroll: true,
  best_ms: null, best_lap_id: null, laps: 0, met_at: null, met_lap_id: null, ...o,
});

describe('time left', () => {
  it('reads at a glance', () => {
    expect(timeLeft(100 * H, 0)).toBe('4 days left');
    expect(timeLeft(30 * H, 0)).toBe('1 day left');
    expect(timeLeft(5 * H + 59 * 60_000, 0)).toBe('5 h left');
    expect(timeLeft(20 * 60_000, 0)).toBe('20 min left');
    expect(timeLeft(10_000, 0)).toBe('1 min left');
    expect(timeLeft(0, 0)).toBe('ended');
  });
});

describe('progress', () => {
  it('goes from the PB at the pick to the target', () => {
    expect(share(week())).toBe(0);
    expect(share(week({ best_ms: 106_000 }))).toBe(0);
    expect(share(week({ best_ms: 104_500 }))).toBe(0.5);
    expect(share(week({ best_ms: 103_000 }))).toBe(1);
    expect(share(week({ best_ms: 105_000, met_at: 5 }))).toBe(1);
  });

  it('tallies past weeks', () => {
    expect(tally([week({ met_at: 1 }), week(), week({ met_at: 2 })])).toBe('2 of 3 met');
  });

  it('names the place and the tile line', () => {
    expect(placeName({ track: 'rt_lime_rock_park', layout: 'no_chicane' })).toBe('Lime Rock Park No Chicane');
    expect(placeName({ track: 'lilski_road_america', layout: '' })).toBe('Lilski Road America');
    expect(tileWhy(week(), 0)).toBe('Target 1:44.000 · 7 days left');
    expect(tileWhy(week({ met_at: 1 }), 0)).toBe('Met · target 1:44.000');
  });
});

const stats = { km: 0, laps: 0, sessions: 0, best: [], races: 0, wins: 0, podiums: 0, dnfs: 0, last_driven: null };
const car = (id: string, name: string, guid: string | null): EvoCar => ({ id, name, brand: '', year: 2024, class: 'GT3', mass_kg: null, guid, selected: false, stats });
const track = (name: string, layout: string, writable = true): EvoTrack => ({
  key: `${name}|${layout}`, name, layout, event: '', nation: '', continent: '', max_drivers: 20, length_m: 4000, seen: true, source: 'save', writable, map: null,
});
const status = (tracks: EvoTrack[]): LaunchStatus => ({
  running: false, launched_at: null, saved_dir: '', content: { found: true, trusted: true, build_id: null, note: null },
  cars: [car('ks_ferrari_296_gt3', 'Ferrari 296 GT3', 'g-fer'), car('ks_bmw_m4_gt3', 'BMW M4 GT3 Evo', null)], car_note: null,
  modes: [{ mode: 'practice', found: true, byte_exact: true, tracks, current: { track: null, laps: null, opponents: null, time: null }, max_drivers: 20 }],
  last_mode: 'practice', weather: 0, weather_names: ['Clear'], backups: [],
});

describe('launcher pick', () => {
  it('fills EVO practice when the car has a GUID and the track is writable', () => {
    const s = status([track('Kyalami', 'GP')]);
    expect(launcherCombo(week(), 'evo', s)).toEqual({ mode: 'practice', car_id: 'ks_ferrari_296_gt3', car: 'g-fer', track: 'Kyalami|GP' });
    expect(launcherCombo(week({ car: 'BMW M4 GT3 Evo' }), 'evo', s)).toBeNull();
    expect(launcherCombo(week(), 'evo', status([track('Kyalami', 'GP', false)]))).toBeNull();
    expect(launcherCombo(week(), 'ac', s)).toBeNull();
    expect(launcherCombo(null, 'evo', s)).toBeNull();
  });

  it('fills AC from the ids laps keep', () => {
    expect(launcherCombo(week({ game: 'ac', track: 'rt_lime_rock_park', layout: 'no_chicane', car: 'ks_mazda_mx5_cup' }), 'ac'))
      .toEqual({ game: 'ac', mode: 'practice', car: 'ks_mazda_mx5_cup', track: 'rt_lime_rock_park|no_chicane' });
  });
});

describe('fill request', () => {
  beforeEach(() => {
    const m = new Map<string, string>();
    (globalThis as { sessionStorage?: unknown }).sessionStorage = { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), removeItem: (k: string) => void m.delete(k) };
  });
  it('is taken once, by the right launcher', () => {
    askFill('ac');
    expect(takeFill('evo')).toBe(false);
    expect(takeFill('ac')).toBe(true);
    expect(takeFill('ac')).toBe(false);
  });
});
