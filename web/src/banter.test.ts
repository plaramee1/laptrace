import { describe, expect, it } from 'vitest';
import { MODE_LABEL, tidyGroups } from './banter';

describe('chatty engineer preview', () => {
  it('orders the session types and drops empty ones', () => {
    const g = tidyGroups([
      { mode: 'any', lines: ['Tyres are in now.'] },
      { mode: 'race', lines: ['Good pass on Nigel!', 'Bring it home.'] },
      { mode: 'qualifying', lines: [] },
    ]);
    expect(g.map((x) => x.mode)).toEqual(['race', 'any']);
    expect(g[0].lines).toEqual(['Good pass on Nigel!', 'Bring it home.']);
  });
  it('lists each line once', () => {
    expect(tidyGroups([{ mode: 'practice', lines: ['Lovely lap.', 'Lovely lap.'] }])[0].lines).toEqual(['Lovely lap.']);
  });
  it('labels every mode', () => {
    expect(Object.keys(MODE_LABEL).sort()).toEqual(['any', 'practice', 'qualifying', 'race']);
  });
});
