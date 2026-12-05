import { describe, expect, it } from 'vitest';
import { surfaceClass, surfaceText, surfaceTitle } from './rallysurface';

describe('rally surface', () => {
  it('names the surface and where it comes from', () => {
    expect(surfaceText({ surface: 'gravel', mix: 'tarmac', from: 'game' })).toBe('gravel + tarmac');
    expect(surfaceTitle({ surface: 'snow', from: 'game' })).toContain("game's road materials");
    expect(surfaceTitle({ surface: 'ice', from: 'table' })).toContain('not read from the game');
    expect(surfaceTitle({ surface: 'unknown', from: '' })).toContain('unknown');
  });

  it('marks table and unknown surfaces', () => {
    expect(surfaceClass({ surface: 'ice', from: 'table' })).toBe('evo-tag rl-surf rl-surf-ice rs-table');
    expect(surfaceClass({ surface: 'gravel', mix: 'tarmac', from: 'game' })).toBe('evo-tag rl-surf rl-surf-gravel');
    expect(surfaceClass({ surface: 'unknown', from: '' })).toContain('rs-unknown');
  });
});
