import { describe, expect, it } from 'vitest';
import data from '../whatsnew.json';
import { badgeText, byDate, dayLabel, entries, entryKey, prUrl, unseen } from './whatsnew';

describe('whatsnew', () => {
  it('the repo file parses, every entry has a title, a date and a try-it route', () => {
    const list = entries(data);
    expect(list.length).toBe(data.entries.length);
    for (const e of list) {
      expect(e.title.length).toBeGreaterThan(0);
      expect(e.try).toMatch(/^#\//);
    }
    expect(new Set(list.map(entryKey)).size).toBe(list.length);
  });

  it('sorts newest date first, then highest PR, and drops malformed entries', () => {
    const list = entries({ entries: [
      { date: '2026-12-01', pr: 5, title: 'a' },
      { date: '2026-12-02', pr: 3, title: 'b' },
      { date: '2026-12-02', pr: 4, title: 'c' },
      { date: 'yesterday', title: 'bad' },
      { date: '2026-12-02' },
      null,
    ] });
    expect(list.map((e) => e.title)).toEqual(['c', 'b', 'a']);
    expect(entries({})).toEqual([]);
    expect(entries(null)).toEqual([]);
  });

  it('counts the entries not seen yet', () => {
    const list = entries({ entries: [
      { date: '2026-12-02', pr: 9, title: 'x' },
      { date: '2026-12-02', title: 'no pr' },
    ] });
    expect(unseen(list, new Set()).length).toBe(2);
    expect(unseen(list, new Set(['pr9'])).map((e) => e.title)).toEqual(['no pr']);
    expect(unseen(list, new Set(['pr9', '2026-12-02:no pr']))).toEqual([]);
  });

  it('groups by day', () => {
    const g = byDate(entries({ entries: [
      { date: '2026-12-01', title: 'a' },
      { date: '2026-12-02', title: 'b' },
      { date: '2026-12-02', title: 'c' },
    ] }));
    expect(g.map((d) => [d.date, d.items.length])).toEqual([['2026-12-02', 2], ['2026-12-01', 1]]);
  });

  it('labels today and yesterday', () => {
    const now = new Date(2026, 11, 2, 15);
    expect(dayLabel('2026-12-02', now)).toBe('Today');
    expect(dayLabel('2026-12-01', now)).toBe('Yesterday');
    expect(dayLabel('2026-11-28', now)).toContain('28');
  });

  it('badge text', () => {
    expect(badgeText(0)).toBe('');
    expect(badgeText(3)).toBe('3');
    expect(badgeText(18)).toBe('9+');
  });

  it('links a PR unless the file says prLinks: false (the public export, #275)', () => {
    expect(prUrl(213, { entries: [] })).toMatch(/\/pull\/213$/);
    expect(prUrl(undefined, { entries: [] })).toBeNull();
    expect(prUrl(213, { prLinks: false, entries: [] })).toBeNull();
    expect(prUrl(213, { prLinks: true, entries: [] })).toMatch(/\/pull\/213$/);
  });
});
