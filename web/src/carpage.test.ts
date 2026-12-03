import { describe, expect, it } from 'vitest';
import { bestLevel, carCombos, carHash, carMilestones, carName, fmtDuration, incidentText, parseCarHash, progressSeries, rankText, specLines, type TrackRow } from './carpage';
import type { Combo, Milestone } from './mastery';

const track = (o: Partial<TrackRow>): TrackRow => ({
  track: 'Kyalami', layout: 'GP', laps: 3, valid_laps: 2, sessions: 1, km: 9, last_driven: 0, best: null, rank: null, ranked: 0,
  fastest_other: null, first_best_ms: null, history: [], std_ms: null, setups: 0, laps_without_setup: 0,
  incidents: { offs: 0, locks: 0, spins: 0, contacts: 0, penalties: 0 }, per10: null, ...o,
});

describe('car hash', () => {
  it('round-trips names with spaces, brackets and slashes', () => {
    const c = { game: 'evo', car: 'Porsche 911 GT3 Cup (992)' };
    expect(carHash(c)).toBe('#/car/evo/Porsche%20911%20GT3%20Cup%20(992)');
    expect(parseCarHash(carHash(c))).toEqual(c);
    const odd = { game: 'ac', car: 'a/b' };
    expect(parseCarHash(carHash(odd))).toEqual(odd);
  });
  it('is null for the list and for car compare', () => {
    expect(parseCarHash('#/cars')).toBeNull();
    expect(parseCarHash('#/cars/compare?game=ac')).toBeNull();
  });
});

describe('words', () => {
  it('names a car from the game, else from the laps', () => {
    expect(carName({ car: 'ks_mazda_mx5_cup', info: null })).toBe('Mazda MX5 Cup');
    expect(carName({ car: 'ks_mazda_mx5_cup', info: { id: 'x', name: 'Mazda MX-5 Cup', brand: '', year: null, class: '', image: null, specs: null, source: '' } })).toBe('Mazda MX-5 Cup');
  });
  it('formats durations', () => {
    expect(fmtDuration(42 * 60_000)).toBe('42 min');
    expect(fmtDuration(192 * 60_000)).toBe('3 h 12 min');
  });
  it('ranks', () => {
    expect(rankText({ rank: null, ranked: 0 })).toBe('—');
    expect(rankText({ rank: 1, ranked: 1 })).toBe('only car');
    expect(rankText({ rank: 1, ranked: 3 })).toBe('1st of 3');
    expect(rankText({ rank: 2, ranked: 3 })).toBe('2nd of 3');
    expect(rankText({ rank: 11, ranked: 12 })).toBe('11th of 12');
  });
  it('counts incidents, empty when clean', () => {
    expect(incidentText({ offs: 2, locks: 1, spins: 0, contacts: 0, penalties: 1 })).toBe('2 offs · 1 lock-up · 1 penalty');
    expect(incidentText({ offs: 0, locks: 0, spins: 0, contacts: 0, penalties: 0 })).toBe('');
  });
  it('lists specs it has', () => {
    expect(specLines(null)).toEqual([]);
    expect(specLines({ power_hp: 506, power_rpm: 8000, torque_nm: 700, torque_rpm: null, mass_kg: 1250, drive: 'RWD', gearbox: 'sequential', gears: 6, tyres: null, top_speed_kmh: null, accel_s: null, limiter_rpm: null }))
      .toEqual(['506 hp @ 8000 rpm', '700 Nm', '1250 kg', '405 hp/t', 'RWD · 6-speed sequential']);
  });
});

describe('mastery for a car', () => {
  const combo = (car: string, game: string, level: Combo['level']): Combo => ({ game, track: 't', layout: '', car, pb_ms: 1, pb_lap_id: 1, valid_laps: 3, sim_ms: null, pct: null, level, next: null, consistency: { within: 0, of: 0 }, last_driven: 0 });
  it('takes the exact car in the same game, and its best level', () => {
    const list = [combo('m4', 'evo', 'club'), combo('m4', 'evo', 'pro'), combo('m4', 'ac', 'alien'), combo('m4 gt3', 'evo', 'alien')];
    const mine = carCombos(list, { game: 'evo', car: 'm4' });
    expect(mine.length).toBe(2);
    expect(bestLevel(mine)).toBe('pro');
    expect(bestLevel([combo('m4', 'evo', null)])).toBeNull();
  });
  it('keeps the car\'s milestones', () => {
    const m = (car: string): Milestone => ({ kind: 'pb', at: 0, title: '', detail: '', game: 'evo', track: '', layout: '', car, session_key: null });
    expect(carMilestones([m('m4'), m(''), m('296')], { game: 'evo', car: 'm4' }).length).toBe(1);
  });
});

describe('progress series', () => {
  it('is % above the PB per session, tracks without a best left out', () => {
    const s = progressSeries([
      track({ best: { lap_id: 1, lap_ms: 100_000, recorded_at: 0 }, history: [[1, 102_000], [2, 100_000]] }),
      track({ track: 'Monza', best: null, history: [] }),
    ]);
    expect(s.length).toBe(1);
    expect(s[0].pts).toEqual([[1, 2], [2, 0]]);
  });
});
