import { describe, expect, it } from 'vitest';
import { fmtMinutes, optChanges, strengthOk, type OptsView } from './evoopts';

// What GET /api/evo/options says for the player's saves of 2026-11-30.
const view = (o: Partial<OptsView> = {}): OptsView => ({
  sessions: [
    { mode: 'practice', seconds: 600, ai: null },
    { mode: 'race', seconds: null, ai: { min: 88, max: 93, aggression: 1 } },
  ],
  assists: {
    found: true, writable: true, note: null,
    values: [{ key: 'gearbox', label: 'Automatic gearbox', value: 0 }, { key: 'clutch', label: 'Automatic clutch', value: 1 }, { key: 'line', label: 'Racing line', value: 2 }],
  },
  strength: [50, 100],
  aggression: [[1, 'Safe'], [5, 'Normal'], [10, 'Competitive']],
  minutes_max: 240,
  missing: [{ what: 'Fuel', why: 'no setup' }],
  ...o,
});

describe('EVO session options', () => {
  it('sends only what differs from the saves', () => {
    expect(optChanges(view(), 'practice', { minutes: 10 })).toEqual({});
    expect(optChanges(view(), 'practice', { minutes: 25 })).toEqual({ minutes: 25 });
    expect(optChanges(view(), 'race', { minutes: 25 })).toEqual({}); // the race is in laps
    expect(optChanges(null, 'race', { ai_min: 70 })).toEqual({});
  });

  it('sends both ends of the AI strength when one moves', () => {
    expect(optChanges(view(), 'race', { ai_min: 88, ai_max: 93 })).toEqual({});
    expect(optChanges(view(), 'race', { ai_max: 97 })).toEqual({ ai_min: 88, ai_max: 97 });
    expect(optChanges(view(), 'race', { ai_aggression: 10 })).toEqual({ ai_aggression: 10 });
    expect(optChanges(view(), 'practice', { ai_min: 70, ai_aggression: 10 })).toEqual({}); // no AI in practice
  });

  it('sends changed assists, and none when the files cannot be written', () => {
    expect(optChanges(view(), 'race', { assists: { gearbox: 1, clutch: 1 } })).toEqual({ assists: { gearbox: 1 } });
    expect(optChanges(view(), 'practice', { assists: { line: 0 } })).toEqual({ assists: { line: 0 } });
    expect(optChanges(view(), 'race', { assists: { clutch: 1 } })).toEqual({});
    const locked = view({ assists: { ...view().assists, writable: false } });
    expect(optChanges(locked, 'race', { assists: { gearbox: 1 } })).toEqual({});
  });

  it('checks the strength range and shows minutes', () => {
    expect(strengthOk(view(), 70, 100)).toBe(true);
    expect(strengthOk(view(), 95, 90)).toBe(false);
    expect(strengthOk(view(), 40, 90)).toBe(false);
    expect(strengthOk(view(), 70.5, 90)).toBe(false);
    expect(fmtMinutes(600)).toBe('10');
    expect(fmtMinutes(150)).toBe('2.5');
  });
});
