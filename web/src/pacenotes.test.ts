import { describe, expect, it } from 'vitest';
import { addAfter, cleanNotes, fmtAt, noteClass, noteWhy, routeAt, sameNotes, type Note } from './pacenotes';
import { codriverFirst } from './codriver';

const n = (at_m: number, text: string, kind = 'corner'): Note => ({ at_m, text, kind });

describe('pace notes list', () => {
  it('cleans a list for saving: trimmed, empties dropped, by distance', () => {
    expect(cleanNotes([n(400, ' right 3 '), n(120.04, 'left 4, 100'), n(50, '   ')])).toEqual([
      { at_m: 120, text: 'left 4, 100', kind: 'corner' },
      { at_m: 400, text: 'right 3', kind: 'corner' },
    ]);
  });
  it('sees edits but not whitespace or order', () => {
    const a = [n(100, 'left 4'), n(300, 'right 3')];
    expect(sameNotes(a, [n(300, 'right 3 '), n(100, 'left 4')])).toBe(true);
    expect(sameNotes(a, [n(100, 'left 4'), n(300, 'right 2')])).toBe(false);
    expect(sameNotes(a, [n(100, 'left 4')])).toBe(false);
  });
  it('adds a note halfway to the next, or further on after the last', () => {
    const a = [n(100, 'left 4'), n(300, 'right 3')];
    expect(addAfter(a, 0, 5000)).toEqual({ notes: [a[0], { at_m: 200, text: '', kind: 'note' }, a[1]], index: 1 });
    expect(addAfter(a, 1, 5000).notes[2].at_m).toBe(400);
    expect(addAfter(a, 1, 350).notes[2].at_m).toBe(325);
    expect(addAfter([], -1, 5000).notes).toEqual([{ at_m: 100, text: '', kind: 'note' }]);
  });
  it('finds a note on the route', () => {
    const route: Array<[number, number]> = [[0, 0], [10, 0], [20, 0]];
    expect(routeAt(route, 12)).toEqual([10, 0]);
    expect(routeAt(route, 999)).toEqual([20, 0]);
    expect(routeAt([], 10)).toBeNull();
  });
  it('colours notes by what they say', () => {
    expect(noteClass(n(0, 'caution right 3'))).toBe('caution');
    expect(noteClass(n(0, 'left 4 over crest'))).toBe('crest');
    expect(noteClass(n(0, 'jump', 'jump'))).toBe('jump');
    expect(noteClass(n(0, 'hairpin left into'))).toBe('left');
    expect(noteClass(n(0, 'Right 6'))).toBe('right');
    expect(noteClass(n(0, 'bridge', 'note'))).toBe('other');
    expect(fmtAt(1234)).toBe('1.23 km');
  });
  it('explains a generated note', () => {
    const g: Note = { ...n(100, 'caution left 3'), detail: { end_m: 160, radius_m: 41.6, angle_deg: 92, mods: [], caution: true, into: false } };
    expect(noteWhy(g)).toBe('tightest 42 m radius, 92°, 60 m long, you slowed far more than its radius needs on most runs');
    expect(noteWhy(n(1, 'x'))).toBe('');
  });
});

describe('co-driver on the radio queue', () => {
  it('goes ahead of the engineer, behind the spotter, in order', () => {
    const q = [{ kind: 'lap' }, { kind: 'codriver', id: 1 }, { kind: 'spotter' }, { kind: 'fuel' }, { kind: 'codriver', id: 2 }];
    expect(codriverFirst(q).map((m) => m.kind)).toEqual(['spotter', 'codriver', 'codriver', 'lap', 'fuel']);
    expect(codriverFirst(q).filter((m) => m.kind === 'codriver')).toEqual([{ kind: 'codriver', id: 1 }, { kind: 'codriver', id: 2 }]);
  });
});
