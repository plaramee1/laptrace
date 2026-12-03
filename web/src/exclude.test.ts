import { describe, expect, it } from 'vitest';
import { deleteQuestion, isExcluded, visible } from './exclude';

describe('exclude (#90)', () => {
  const rows = [{ key: 1 }, { key: 2, excluded: true }, { key: 3, excluded: false }];

  it('hides excluded rows unless asked', () => {
    expect(visible(rows, false).map((r) => r.key)).toEqual([1, 3]);
    expect(visible(rows, true).map((r) => r.key)).toEqual([1, 2, 3]);
  });

  it('treats a missing flag as counted', () => {
    expect(isExcluded({})).toBe(false);
    expect(isExcluded({ excluded: true })).toBe(true);
  });

  it('names the lap count in the delete confirm', () => {
    expect(deleteQuestion(12)).toContain('Its 12 laps,');
    expect(deleteQuestion(1)).toContain('Its 1 lap,');
  });
});
