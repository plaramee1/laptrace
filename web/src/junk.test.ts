import { afterEach, describe, expect, it, vi } from 'vitest';
import { KEPT_KEY, loadKept, question, saveKept, toAsk } from './junk';

describe('junk sessions (#107)', () => {
  const suspects = [{ key: 1, text: 'only 1 timed lap' }, { key: 2, text: 'no valid lap' }, { key: 3, text: 'race left early' }];

  it('asks only about rows on the list that were not kept', () => {
    expect(toAsk(suspects, new Set([1, 2]), new Set([2])).map((s) => s.key)).toEqual([1]);
    expect(toAsk(suspects, new Set(), new Set())).toEqual([]);
  });

  it('puts the reasons in the question', () => {
    expect(question(suspects[0])).toBe('Looks like a test: only 1 timed lap. Exclude it from stats?');
  });

  describe('kept sessions', () => {
    const store = new Map<string, string>();
    vi.stubGlobal('localStorage', {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
    });
    afterEach(() => store.clear());

    it('are remembered', () => {
      saveKept(new Set([4, 7]));
      expect([...loadKept()]).toEqual([4, 7]);
    });

    it('survive a bad stored value', () => {
      store.set(KEPT_KEY, '{oops');
      expect(loadKept().size).toBe(0);
      store.set(KEPT_KEY, '[1,"x",2]');
      expect([...loadKept()]).toEqual([1, 2]);
    });
  });
});
