import { describe, expect, it } from 'vitest';
import { liveWarnings } from './versionwarn';

describe('liveWarnings', () => {
  it('returns the server warnings', () => {
    expect(liveWarnings({ warnings: ['restart AC to load the new in-game app'] })).toEqual(['restart AC to load the new in-game app']);
  });
  it('is empty for an older server or a bad body', () => {
    expect(liveWarnings({})).toEqual([]);
    expect(liveWarnings(null)).toEqual([]);
    expect(liveWarnings({ warnings: 'x' })).toEqual([]);
    expect(liveWarnings({ warnings: [1, '', 'ok'] })).toEqual(['ok']);
  });
});
