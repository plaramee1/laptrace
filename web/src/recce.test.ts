import { describe, expect, it } from 'vitest';
import { pinsToNotes, recceView, type RecceStatus } from './recce';
import { fileName, notesFile, readNotesFile, type Note } from './pacenotes';

const stage = { track: 'Loutraki', layout: '', length_m: 10470 };
const n = (at_m: number, text: string, kind = 'corner'): Note => ({ at_m, text, kind });

describe('pace notes file (#344)', () => {
  it('round-trips a stage\'s notes', () => {
    const notes = [n(400, "caution right 2 don't cut"), n(120.04, 'left 4 long, 100'), n(980, 'crest', 'crest')];
    const json = JSON.stringify(notesFile(stage, notes, new Date('2026-12-05T10:00:00Z')));
    const back = readNotesFile(json, stage);
    expect(back.warning).toBeUndefined();
    expect(back.notes).toEqual([n(120, 'left 4 long, 100'), n(400, "caution right 2 don't cut"), n(980, 'crest', 'crest')]);
    expect(JSON.parse(json)).toMatchObject({ format: 'laptrace-pacenotes', version: 1, track: 'Loutraki', length_m: 10470, exported_at: '2026-12-05T10:00:00.000Z' });
    expect(fileName({ track: 'Loutraki', layout: 'Rev 2' })).toBe('Loutraki-Rev_2-pacenotes.json');
  });
  it('warns about another stage or notes past the finish, refuses junk', () => {
    const json = JSON.stringify(notesFile({ track: 'Other', layout: '', length_m: 20000 }, [n(100, 'left 3'), n(15000, 'finish', 'note')]));
    expect(readNotesFile(json, stage).warning).toBe('These notes are from Other. 1 note past the finish.');
    expect(() => readNotesFile('nope', stage)).toThrow('not a JSON file');
    expect(() => readNotesFile('{"format":"x","notes":[]}', stage)).toThrow('not a laptrace pace-notes file');
    expect(() => readNotesFile('{"format":"laptrace-pacenotes","notes":[{"at_m":"a","text":1}]}', stage)).toThrow('no notes');
    // A note without a kind gets one from its call.
    const k = readNotesFile('{"format":"laptrace-pacenotes","track":"Loutraki","layout":"","notes":[{"at_m":5,"text":"jump"}]}', stage);
    expect(k.notes).toEqual([n(5, 'jump', 'jump')]);
  });
});

describe('recce panel (#344)', () => {
  const st = (recce: RecceStatus['recce']): RecceStatus => ({ recce, live_track: null, live_m: null });
  const r = { track: 'Loutraki', layout: '', active: true, started_ms: 0, pins: [] };
  it('shows the right view for this stage', () => {
    expect(recceView(null, 'Loutraki', '')).toBe('idle');
    expect(recceView(st(null), 'Loutraki', '')).toBe('idle');
    expect(recceView(st(r), 'Loutraki', '')).toBe('recording');
    expect(recceView(st({ ...r, active: false }), 'Loutraki', '')).toBe('review');
    expect(recceView(st(r), 'Kalamata', '')).toBe('other');
  });
  it('turns the reviewed pins into notes', () => {
    expect(pinsToNotes([
      { at_m: 310.4, text: 'caution right 2 into', kind: 'corner', heard: 'caution right two into' },
      { at_m: 120, text: 'left 4, 100', kind: 'corner', heard: 'four left one hundred' },
      { at_m: 200, text: '  ', kind: 'note', heard: '' },
    ])).toEqual([n(120, 'left 4, 100'), n(310.4, 'caution right 2 into')]);
  });
});
