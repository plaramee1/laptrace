import { describe, expect, it } from 'vitest';
import { acLengthRequest, acLengthRows, acSummary, byTime, evoChoices, evoExtraRequest, evoModeOf, firstEvoType, hasAi, isAcMode, missingHint, switchTo, type EvoType, type EvoTypes } from './sessiontypes';
import type { ModeState } from './evomods';

const type = (name: string, o: Partial<EvoType> = {}): EvoType => ({
  name, label: name, num: 1, base: null, found: true, ready: true, note: null, sessions: 1, tracks: [], current: null, ...o,
});

const modes: ModeState[] = [
  { mode: 'practice', found: true, byte_exact: true, tracks: [], current: { track: 'Kyalami|GP', laps: null, opponents: null, time: [10, 45] }, max_drivers: 20 },
  { mode: 'race', found: true, byte_exact: true, tracks: [], current: { track: 'Kyalami|GP', laps: 5, opponents: 9, time: [15, 0] }, max_drivers: 20 },
];

describe('AC session types', () => {
  it('knows which types have AI cars and race lengths', () => {
    expect(['practice', 'hotlap', 'qualify', 'race', 'weekend'].filter((m) => hasAi(m as never))).toEqual(['qualify', 'race', 'weekend']);
    expect(isAcMode('weekend')).toBe(true);
    expect(isAcMode('drift')).toBe(false);
    expect(byTime({ minutes: 0 })).toBe(false);
    expect(byTime({ minutes: 20 })).toBe(true);
  });

  it('sends only the lengths a type uses, and only when picked', () => {
    const all = { minutes: 25, practice_minutes: 5, qualify_minutes: 12 };
    expect(acLengthRequest('practice', all)).toEqual({});
    expect(acLengthRequest('hotlap', all)).toEqual({});
    expect(acLengthRequest('qualify', all)).toEqual({ qualify_minutes: 12 });
    expect(acLengthRequest('race', all)).toEqual({ minutes: 25 });
    expect(acLengthRequest('weekend', all)).toEqual(all);
    expect(acLengthRequest('race', {})).toEqual({});
  });

  it('says what the session is', () => {
    expect(acSummary('race', { laps: 8 })).toEqual(['Race', '8 laps']);
    expect(acSummary('race', { minutes: 30, laps: 8 })).toEqual(['Race', '30 min race']);
    expect(acSummary('weekend', { laps: 12 })).toEqual(['Race weekend', 'P 10 · Q 15 min', '12 laps']);
    expect(acSummary('qualify', {})).toEqual(['Qualify', '15 min']);
    expect(acSummary('hotlap', {})).toEqual(['Hotlap']);
  });

  it('shows laps or time for a race, and the weekend lengths', () => {
    const rows = (mode: Parameters<typeof acLengthRows>[0], p: object) => acLengthRows(mode, p).map((r) => r.kind === 'by' ? `by ${r.timed ? 'time' : 'laps'}` : `${r.label}=${r.value} (${r.min}-${r.max})`);
    expect(rows('practice', {})).toEqual([]);
    expect(rows('hotlap', {})).toEqual([]);
    expect(rows('race', { laps: 7 })).toEqual(['by laps', 'Laps=7 (1-500)']);
    expect(rows('race', { minutes: 40, laps: 7 })).toEqual(['by time', 'Race=40 (1-600)']);
    expect(rows('weekend', {})).toEqual(['Practice=10 (0-600)', 'Qualify=15 (0-600)', 'by laps', 'Laps=5 (1-500)']);
    expect(rows('qualify', { qualify_minutes: 0 })).toEqual(['Length=15 (1-600)']);
    expect(switchTo(true, { laps: 7 })).toEqual({ minutes: 20 });
    expect(switchTo(true, { minutes: 35 })).toEqual({ minutes: 35 });
    expect(switchTo(false, { minutes: 35 })).toEqual({ minutes: 0 });
  });
});

describe('EVO session types', () => {
  const types: EvoTypes = {
    types: [
      type('PRACTICE', { base: 'practice', label: 'Practice' }),
      type('HOTLAP', { label: 'Hotlap', tracks: [{ key: 'Kyalami|GP' } as never], current: { track: 'Kyalami|GP', laps: null, opponents: null, time: [9, 0] } }),
      type('HOTSTINT', { label: 'Hotstint', found: false, ready: false, note: 'Start this mode once in EVO, then it appears here.' }),
      type('INSTANT_RACE', { base: 'race', label: 'Race' }),
      type('RACE_WEEKEND', { label: 'Race weekend', sessions: 3, current: { track: 'Kyalami|GP', laps: null, opponents: null, time: [14, 0] } }),
      type('SUPERPOLE', { label: 'Superpole', ready: false, note: 'This save is not in a form laptrace can rewrite exactly.' }),
    ],
    last: 'INSTANT_RACE',
    remembered: null,
  };

  it('opens on the type picked last, else the one EVO opens on', () => {
    expect(firstEvoType(types, 'practice')).toEqual({ mode: 'race' });
    expect(firstEvoType({ ...types, remembered: 'HOTLAP' }, 'practice')).toEqual({ mode: 'practice', game_mode: 'HOTLAP' });
    expect(firstEvoType({ ...types, remembered: 'HOTSTINT', last: null }, 'race')).toEqual({ mode: 'race' }); // no template: not opened on
    expect(firstEvoType(null, null)).toEqual({ mode: 'practice' });
  });

  it('gives each type its tracks and start time', () => {
    expect(evoModeOf(modes, types, { mode: 'race' })).toBe(modes[1]);
    const h = evoModeOf(modes, types, { mode: 'practice', game_mode: 'HOTLAP' });
    expect(h.tracks.map((t) => t.key)).toEqual(['Kyalami|GP']);
    expect(h.current?.time).toEqual([9, 0]);
    expect(h.byte_exact).toBe(true);
    expect(evoModeOf(modes, types, { mode: 'practice', game_mode: 'RACE_WEEKEND' }).current?.time).toBeNull(); // several sessions: no single start time
  });

  it('greys the types without a template, with the hint', () => {
    const c = evoChoices(types, []);
    expect(c.map((x) => [x.label, x.enabled])).toEqual([['Practice', true], ['Hotlap', true], ['Hotstint', false], ['Race', true], ['Race weekend', true], ['Superpole', false]]);
    expect(missingHint(c)).toBe('Hotstint: start this mode once in EVO, then it appears here.');
    expect(c[4].pick).toEqual({ mode: 'practice', game_mode: 'RACE_WEEKEND' });
    expect(c[3].pick).toEqual({ mode: 'race' });
    // the server could not be read: Practice and Race as before
    const old = evoChoices(null, [['practice', 'Practice'], ['race', 'Race']]);
    expect(old.map((x) => [x.name, x.enabled])).toEqual([['PRACTICE', true], ['INSTANT_RACE', true]]);
    expect(missingHint(old)).toBe('');
  });

  it('sends what the other types take', () => {
    expect(evoExtraRequest({ mode: 'practice', game_mode: 'HOTLAP', track: 'Kyalami|GP', weather: 0, time: '09:30' }, 'a-b', { line: 1 }))
      .toEqual({ game_mode: 'HOTLAP', track: 'Kyalami|GP', car: 'a-b', weather: 0, time: '09:30', assists: { line: 1 } });
    expect(evoExtraRequest({ mode: 'practice', game_mode: 'HOTLAP' }, undefined, {})).toEqual({ game_mode: 'HOTLAP' });
  });
});
