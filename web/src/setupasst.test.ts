import { describe, expect, it } from 'vitest';
import { changeText, fileName, saveBody, sourcesLine, type Proposal } from './setupasst';

const p: Proposal = {
  supported: true, note: null, base_lap: 33, base_at: 1, balance_laps: 6, has_pressure: true,
  changes: [
    { key: 'ARB_FRONT', from: 2, to: 1, label: 'softer front ARB', why: 'w' },
    { key: 'PRESSURE_LF', from: 18, to: 17, label: 'pressures', why: 'w' },
  ],
  notes: [], name: 'softer front ARB, pressures', folder: '/x', existing: [],
};

describe('setup assistant', () => {
  it('names the file with the laptrace prefix and no unsafe characters', () => {
    expect(fileName('softer front ARB')).toBe('laptrace – softer front ARB.ini');
    expect(fileName('a/b:c')).toBe('laptrace – abc.ini');
    expect(fileName('  ')).toBe('laptrace – setup change.ini');
  });
  it('says each change in plain words', () => {
    expect(changeText(p.changes[0])).toBe('Anti-roll bar front 2 → 1 (−1)');
    expect(changeText({ ...p.changes[1], to: 20 })).toBe('Tyre pressure FL 18 → 20 (+2)');
  });
  it('says what the suggestion is based on', () => {
    expect(sourcesLine(p)).toBe('Based on balance from the last 6 laps; tyre pressures from the latest stint.');
    expect(sourcesLine({ ...p, balance_laps: 0, has_pressure: false })).toMatch(/no balance readings yet; no pressure advice yet/);
  });
  it('sends only the changes kept, with the base lap', () => {
    const b = saveBody({ game: 'ac', track: 't', layout: '', car: 'c' }, p, [p.changes[1]], 'n');
    expect(b).toEqual({ game: 'ac', track: 't', layout: '', car: 'c', base_lap: 33, name: 'n', changes: [{ key: 'PRESSURE_LF', to: 17 }] });
  });
  it('names ACC setups .json and shows pressures in psi', () => {
    expect(fileName('pressures', 'json')).toBe('laptrace – pressures.json');
    const c = { key: 'PRESSURE_LF', from: 60, to: 49, label: 'pressures', why: 'w', from_text: '26.3 psi', to_text: '25.2 psi' };
    expect(changeText(c)).toBe('Tyre pressure FL 26.3 → 25.2 psi (−11 clicks)');
    expect(changeText({ ...c, to: 61, to_text: '26.4 psi' })).toBe('Tyre pressure FL 26.3 → 26.4 psi (+1 click)');
    expect(changeText({ key: 'DIFF_PRELOAD', from: 12, to: 11, label: '', why: '' })).toBe('Diff preload 12 → 11 (−1)');
  });
  it('sends the ACC base file instead of a lap', () => {
    const acc: Proposal = { ...p, base_lap: null, base_file: 'race.json', bases: ['race.json', 'quali.json'], ext: 'json' };
    const b = saveBody({ game: 'acc', track: 'monza', layout: '', car: 'porsche_992_gt3_r' }, acc, [p.changes[0]], 'n');
    expect(b).toEqual({ game: 'acc', track: 'monza', layout: '', car: 'porsche_992_gt3_r', base: 'race.json', base_lap: null, name: 'n', changes: [{ key: 'ARB_FRONT', to: 1 }] });
  });
});
