import { describe, expect, it } from 'vitest';
import { MINI, cornerWords, headline, miniPoints, topCorners, trackSessions, typicalLap, type Consistency, type CornerStats } from './consistency';
import type { Session } from './api';

const laps = [1, 2, 3, 4].map((no) => ({ id: no * 10, no, lap_ms: 100_000 }));
const corner = (n: number, free: number, o: Partial<CornerStats> = {}): CornerStats => ({
  n, apex: n / 10, dir: 'L', best_ms: 5000, best_lap_id: 20, median_ms: 5000 + free, std_ms: 50, free_ms: free, trend: '', trend_ms: 0, times: [5000 + free, 5000, 5300, 5400], ...o,
});
const report = (corners: CornerStats[], o: Partial<Consistency> = {}): Consistency => ({
  session: 1, game: 'ac', track: 'x', layout: '', car: 'y', corner_source: 'ai', min_laps: 3, laps, left_out: 0,
  best_ms: 99_000, median_ms: 100_000, std_ms: 400, free_ms: corners.reduce((a, c) => a + c.free_ms, 0), corners, ...o,
});

describe('consistency', () => {
  it('says where the free time is', () => {
    const c = report([corner(5, 210), corner(2, 140), corner(7, 60), corner(1, 30), corner(3, 5)]);
    expect(topCorners(c).map((x) => x.n)).toEqual([5, 2, 7]);
    expect(headline(c)).toBe('A normal lap gives away 0.45 s to times you already drove this session; 0.41 s of it in 3 corners.');
    expect(cornerWords(c.corners[0], laps)).toBe('Turn 5: a normal lap loses 0.21 s here to what you did on lap 2.');
    expect(cornerWords(corner(5, 210, { trend: 'slower', trend_ms: 120 }), laps, 'Big Bend'))
      .toBe('Big Bend (turn 5): a normal lap loses 0.21 s here to what you did on lap 2. You got slower through the session (0.12 s).');
    expect(cornerWords(corner(5, 210, { trend: 'faster', trend_ms: -80 }), laps)).toContain('quicker through the session (0.08 s)');
  });

  it('has an answer when there is nothing to say', () => {
    expect(headline(report([], { laps: laps.slice(0, 2), free_ms: null }))).toBe('Needs at least 3 valid laps in the session.');
    expect(headline(report([], { free_ms: null }))).toBe('No corner list for this track yet.');
    expect(headline(report([corner(1, 10)]))).toContain('No corner stands out');
    expect(headline(report([corner(1, 100), corner(2, 5)]))).toContain('in one corner.');
  });

  it('picks a normal lap to compare the best with', () => {
    expect(typicalLap(corner(1, 290), laps)?.no).toBe(1);
    expect(typicalLap(corner(1, 310, { times: [null, 5000, 5300, 5400] }), laps)?.no).toBe(3);
    expect(typicalLap(corner(1, 0, { times: [null, 5000, null, null] }), laps)).toBeNull();
  });

  it('draws slower laps higher, keeps gaps, and does not magnify a steady corner', () => {
    const m = miniPoints(corner(1, 100, { times: [5400, null, 5000, 5200] }));
    expect(m.pts.map((p) => p.i)).toEqual([0, 2, 3]);
    expect(m.pts[0].y).toBeCloseTo(MINI.pad);
    expect(m.pts[1].y).toBeCloseTo(MINI.h - MINI.pad);
    expect(m.pts[2].x).toBeCloseTo(MINI.w - MINI.pad);
    const steady = miniPoints(corner(1, 5, { times: [5000, 5005, 5010] }));
    expect(Math.max(...steady.pts.map((p) => p.y)) - Math.min(...steady.pts.map((p) => p.y))).toBeLessThan(3);
  });

  it('lists the sessions of the track that can be measured', () => {
    const s = (key: number, o: Partial<Session> & { excluded?: boolean } = {}) => ({ key, game: 'ac', track: 'x', layout: '', car: 'y', valid_laps: 5, excluded: false, ...o }) as Session;
    const list = [s(9), s(8, { valid_laps: 2 }), s(7, { excluded: true }), s(6, { track: 'z' }), s(5)];
    expect(trackSessions(list, { game: 'ac', track: 'x', layout: '' }).map((x) => x.key)).toEqual([9, 5]);
    expect(trackSessions(list, { game: 'ac', track: 'x', layout: '' }, 3, 1).map((x) => x.key)).toEqual([9]);
  });
});
