import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { applyShow, chipsFor, classesOf, countClasses, DEFAULT_SHOW, LAPS_SHOW_KEY, loadShow, saveShow, type Classifiable } from './lapsfilter';

const lap = (p: Partial<Classifiable> & { id: number }) =>
  ({ kind: 'timed', valid: true, invalid_reason: null, source: 'player', tag: null, driver: '', ...p });

const laps = [
  lap({ id: 1 }),
  lap({ id: 2, kind: 'outlap', valid: false, invalid_reason: 'out lap' }),
  lap({ id: 3, kind: 'partial', valid: false, invalid_reason: 'recording started mid-lap' }),
  lap({ id: 4, valid: false, invalid_reason: 'pit' }),
  lap({ id: 5, valid: false, invalid_reason: '4 tyres off track' }),
  lap({ id: 6, source: 'ghost', tag: 'rl', driver: 'RL driver' }),
  lap({ id: 7, tag: 'rl-real' }),
  lap({ id: 8, source: 'remote', driver: 'RL driver' }),
  lap({ id: 9, source: 'ai', tag: 'winner fastest' }),
  lap({ id: 10, source: 'ghost', kind: 'partial', valid: false, invalid_reason: 'recording started mid-lap' }),
];

describe('lapsfilter (#224)', () => {
  it('classifies pit/out, RL and invalid laps', () => {
    expect(laps.map((l) => classesOf(l).join('+'))).toEqual(['', 'pit', 'pit', 'pit', 'invalid', 'rl', 'rl', 'rl', '', 'pit+rl']);
  });

  it('counts each class', () => {
    expect(countClasses(laps)).toEqual({ pit: 4, rl: 4, invalid: 1 });
  });

  it('hides all three by default', () => {
    expect(applyShow(laps, DEFAULT_SHOW).map((l) => l.id)).toEqual([1, 9]);
  });

  it('a lap in two classes needs both shown', () => {
    expect(applyShow(laps, { pit: true, rl: false, invalid: false }).map((l) => l.id)).toEqual([1, 2, 3, 4, 9]);
    expect(applyShow(laps, { pit: true, rl: true, invalid: false }).map((l) => l.id)).toEqual([1, 2, 3, 4, 6, 7, 8, 9, 10]);
    expect(applyShow(laps, { pit: true, rl: true, invalid: true })).toHaveLength(10);
  });

  it('draws only chips with laps or already on', () => {
    expect(chipsFor({ pit: 2, rl: 0, invalid: 0 }, DEFAULT_SHOW).map((c) => c.key)).toEqual(['pit']);
    expect(chipsFor({ pit: 0, rl: 0, invalid: 0 }, { pit: false, rl: true, invalid: false }).map((c) => c.key)).toEqual(['rl']);
  });

  describe('remembered', () => {
    const store = new Map<string, string>();
    beforeEach(() => {
      store.clear();
      (globalThis as { localStorage?: unknown }).localStorage = {
        getItem: (k: string) => store.get(k) ?? null,
        setItem: (k: string, v: string) => void store.set(k, v),
      };
    });
    afterEach(() => { delete (globalThis as { localStorage?: unknown }).localStorage; });

    it('defaults to hidden, round-trips, ignores junk', () => {
      expect(loadShow()).toEqual(DEFAULT_SHOW);
      saveShow({ pit: true, rl: false, invalid: true });
      expect(loadShow()).toEqual({ pit: true, rl: false, invalid: true });
      store.set(LAPS_SHOW_KEY, '{"pit":"yes","rl":true}');
      expect(loadShow()).toEqual({ pit: false, rl: true, invalid: false });
      store.set(LAPS_SHOW_KEY, 'not json');
      expect(loadShow()).toEqual(DEFAULT_SHOW);
    });
  });
});
