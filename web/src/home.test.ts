import { describe, expect, it } from 'vitest';
import type { Session } from './api';
import { ago, gap, nextItems, pickLastSession } from './home';
import type { Candidates, Item } from './plan';

const s = (key: number, start: number, valid: number, extra: Partial<Session> & { excluded?: boolean } = {}): Session => ({
  key, game: 'ac', track: 't', layout: '', car: 'c', track_length_m: 1000, start_ms: start, end_ms: start + 1000,
  lap_count: valid + 1, valid_laps: valid, best_ms: valid ? 90000 : null, best_lap_id: valid ? key : null, avg_ms: null, std_ms: null, ...extra,
});
const item = (key: string): Item => ({ kind: 'grip', key, corner: 1, label: key, why: '', todo: '', speech: '', before: 0, unit: '' });

describe('home', () => {
  it('leads with the newest counted session that has a valid lap', () => {
    expect(pickLastSession([s(1, 100, 3), s(2, 300, 0), s(3, 200, 2)])?.key).toBe(3);
    expect(pickLastSession([s(1, 100, 3), s(3, 200, 2, { excluded: true } as never)])?.key).toBe(1);
    expect(pickLastSession([s(1, 100, 0)])?.key).toBe(1);
    expect(pickLastSession([])).toBeNull();
  });

  it('gives the gap with its tone', () => {
    expect(gap(90500, 90000)).toEqual({ text: '+0.500 s', cls: 'slower' });
    expect(gap(89500, 90000)?.cls).toBe('faster');
    expect(gap(90000, 90000)?.cls).toBe('even');
    expect(gap(null, 90000)).toBeNull();
    expect(gap(90000, undefined)).toBeNull();
  });

  it('says how long ago in plain words', () => {
    const now = new Date(2026, 10, 30, 15, 0).getTime();
    expect(ago(now - 20_000, now)).toBe('just now');
    expect(ago(now - 12 * 60_000, now)).toBe('12 min ago');
    expect(ago(now - 3 * 3_600_000, now)).toBe('3 h ago');
    expect(ago(new Date(2026, 10, 29, 9, 0).getTime(), now)).toBe('yesterday');
  });

  it('shows the plan when there is one, else the suggested picks', () => {
    const cands: Candidates = { combo: 'ac|t||c', live: false, from_session: 1, session_end_ms: 0, items: [item('a'), item('b'), item('c'), item('d')], suggested: ['c', 'a'] };
    const planned = nextItems({ combo: 'ac|t||c', live: true, plan: { id: 1, combo: 'ac|t||c', created_ms: 0, from_session: 1, items: [item('x')] } }, cands);
    expect(planned.planned).toBe(true);
    expect(planned.items.map((i) => i.key)).toEqual(['x']);
    const sug = nextItems({ combo: null, live: false, plan: null }, cands);
    expect(sug.planned).toBe(false);
    expect(sug.items.map((i) => i.key)).toEqual(['c', 'a']);
    expect(nextItems(null, { ...cands, suggested: [] }).items.map((i) => i.key)).toEqual(['a', 'b', 'c']);
    expect(nextItems(null, null).items).toEqual([]);
  });
});
