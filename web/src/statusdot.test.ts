import { describe, expect, it } from 'vitest';
import { dotFor, parseStatus, rowParts, worst, type SItem } from './statusdot';

const i = (id: string, state: SItem['state'], detail = 'x', fix?: string): SItem => ({ id, name: id, state, detail, fix, link: '#/health' });

describe('worst', () => {
  it('ignores unknown and off', () => {
    expect(worst([i('a', 'unknown'), i('b', 'off'), i('c', 'ok')])).toBe('ok');
    expect(worst([])).toBe('ok');
  });
  it('takes the worst of ok, warn, down', () => {
    expect(worst([i('a', 'warn'), i('b', 'unknown')])).toBe('warn');
    expect(worst([i('a', 'warn'), i('b', 'down')])).toBe('down');
  });
});

describe('dotFor', () => {
  it('is red when the server is not answering', () => {
    expect(dotFor(null).cls).toBe('down');
  });
  it('is green with only ok, off and unknown items', () => {
    expect(dotFor({ state: 'ok', items: [i('pc', 'unknown'), i('bridge', 'off')] })).toEqual({ cls: 'ok', title: 'Everything is working' });
  });
  it('is amber or red and names the problems, worst first', () => {
    const d = dotFor({ state: 'down', items: [i('backup', 'warn', 'late'), i('voice', 'down', 'not answering')] });
    expect(d.cls).toBe('down');
    expect(d.title).toBe('voice: not answering\nbackup: late');
    expect(dotFor({ state: 'warn', items: [i('backup', 'warn')] }).cls).toBe('warn');
  });
});

describe('parseStatus', () => {
  it('drops malformed items, fills defaults and recomputes the state', () => {
    const s = parseStatus({ state: 'ok', items: [i('a', 'down'), { name: 'b', state: 'weird' }, null, { id: 'c', name: 'c', state: 'unknown' }] });
    expect(s?.items.map((x) => x.id)).toEqual(['a', 'c']);
    expect(s?.items[1].link).toBe('#/health');
    expect(s?.items[1].detail).toBe('');
    expect(s?.state).toBe('down');
  });
  it('rejects bodies without items', () => {
    expect(parseStatus(null)).toBeNull();
    expect(parseStatus({ state: 'ok' })).toBeNull();
  });
});

describe('rowParts', () => {
  it('shows the fix and a fix link for a problem', () => {
    expect(rowParts(i('voice', 'down', 'not answering', 'systemctl --user restart laptrace-voice'))).toEqual({
      chip: 'Down', fix: 'systemctl --user restart laptrace-voice', link: 'Fix ›',
    });
    expect(rowParts(i('backup', 'warn')).fix).toBeNull();
  });
  it('shows no fix when fine, and ? when unknown', () => {
    expect(rowParts(i('pc', 'unknown', 'No sample', 'x'))).toEqual({ chip: '?', fix: null, link: 'Open ›' });
    expect(rowParts(i('bridge', 'off')).chip).toBe('Off');
  });
});
