import { describe, expect, it } from 'vitest';
import { conflictText, handText, kindText, shownByManager, stateText, totals, uploads, type Mod, type ModsView } from './evomodmgr';

const mod = (o: Partial<Mod> = {}): Mod => ({
  id: 'a-1', name: 'A', source: 'a.zip', added_ms: 0, state: 'on', left_out: [], bytes: 1500, conflicts: [], problems: [],
  files: [{ root: 'mods', path: 'a.kspkg', bytes: 1500, sha256: 'x' }], ...o,
});
const file = (name: string, rel = '') => ({ name, size: 1, webkitRelativePath: rel }) as File;

describe('evo mods', () => {
  it('says what a mod is', () => {
    expect(stateText(mod())).toBe('On');
    expect(stateText(mod({ state: 'moving' }))).toBe('Cut short');
    expect(kindText(mod())).toBe('1 package');
    const livery = { root: 'ExternalLiveries', path: 'g/a.json', bytes: 1, sha256: '' };
    expect(kindText(mod({ files: [livery] }))).toBe('livery');
    expect(kindText(mod({ files: [...mod().files, ...mod().files, livery] }))).toBe('2 packages and livery');
  });

  it('names conflicts and shortens long ones', () => {
    expect(conflictText({ with: 'B', files: ['a'] })).toBe('Same file as B: a');
    expect(conflictText({ with: 'B', files: ['a', 'b', 'c', 'd', 'e'] })).toBe('Same file as B: a, b, c and 2 more');
  });

  it('describes what was added by hand', () => {
    expect(handText({ name: 'x', root: 'mods', path: '', bytes: 2500, track: true })).toBe('Track, in mods, 3 kB');
    expect(handText({ name: 'x', root: 'game', path: '', bytes: 5, track: false })).toBe('in the game folder, 5 B');
  });

  it('totals', () => {
    const v = { mods: [mod(), mod({ state: 'off' })] } as ModsView;
    expect(totals(v)).toBe('2 installed · 1 on · 3 kB');
    expect(totals({ mods: [] as Mod[] } as ModsView)).toBe('');
  });

  it('files are one mod each, a folder is one mod', () => {
    const u = uploads([file('a.zip'), file('b.zip'), file('c.kspkg', 'Car/c.kspkg'), file('.DS_Store', 'Car/.DS_Store'), file('i.png', 'Car/ui/i.png')]);
    expect(u.map((x) => [x.name, x.files.map((f) => f.path)])).toEqual([
      ['a.zip', ['a.zip']], ['b.zip', ['b.zip']], ['Car', ['Car/c.kspkg', 'Car/ui/i.png']],
    ]);
    expect(uploads([file('.DS_Store')])).toEqual([]);
  });

  it('leaves what the manager lists out of the other list', () => {
    expect(shownByManager('/s/ACE/mods/a.kspkg', '/s/ACE')).toBe(true);
    expect(shownByManager('/s/ACE/ExternalLiveries/x', '/s/ACE')).toBe(true);
    expect(shownByManager('/game/mods/a', '/s/ACE')).toBe(false);
  });
});
