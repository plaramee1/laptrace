import { describe, expect, it } from 'vitest';
import { dotFor, parseHealth, problems, worst, type Check } from './health';

const c = (name: string, state: Check['state'], detail = 'x'): Check => ({ id: name, name, state, detail });

describe('worst', () => {
  it('is ok when everything is ok or off', () => {
    expect(worst([c('a', 'ok'), c('b', 'off')])).toBe('ok');
    expect(worst([])).toBe('ok');
  });
  it('takes the worst state', () => {
    expect(worst([c('a', 'warn'), c('b', 'ok')])).toBe('warn');
    expect(worst([c('a', 'warn'), c('b', 'down'), c('c', 'off')])).toBe('down');
  });
});

describe('problems', () => {
  it('lists warn and down only, worst first', () => {
    const p = problems([c('a', 'warn'), c('b', 'ok'), c('c', 'down'), c('d', 'off')]);
    expect(p.map((x) => x.name)).toEqual(['c', 'a']);
  });
});

describe('dotFor', () => {
  it('is red when the server is not answering', () => {
    expect(dotFor(null)).toEqual({ cls: 'down', title: 'laptrace server not answering' });
  });
  it('is green when nothing needs attention', () => {
    expect(dotFor({ state: 'ok', checks: [c('Game data', 'off', 'No game running')] }).cls).toBe('ok');
  });
  it('names what is wrong in the tooltip', () => {
    const d = dotFor({ state: 'down', checks: [c('Voice', 'down', 'not answering'), c('Backups', 'warn', 'late')] });
    expect(d.cls).toBe('down');
    expect(d.title).toBe('Voice: not answering\nBackups: late');
  });
});

describe('parseHealth', () => {
  it('drops malformed checks and recomputes the state', () => {
    const h = parseHealth({ state: 'ok', checks: [c('a', 'down'), { name: 'b', state: 'weird' }, null] });
    expect(h?.checks.map((x) => x.name)).toEqual(['a']);
    expect(h?.state).toBe('down');
  });
  it('rejects a body without checks', () => {
    expect(parseHealth({ error: 'x' })).toBeNull();
    expect(parseHealth(null)).toBeNull();
  });
});
