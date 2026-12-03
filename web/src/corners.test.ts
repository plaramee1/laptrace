import { describe, expect, it } from 'vitest';
import { nameOf, toTrackCorners, turnLabel, type ServerCorners } from './corners';
import { coach } from './coach';
import { delta, type Resampled } from './compare';
import { slowerNote, type SimSummary } from './simlap';
import { ratioWords } from './handling';

const server: ServerCorners = {
  source: 'ai',
  corners: [
    { n: 1, apex: 0.199, start: 0.17, end: 0.22, dir: 'R', min_radius: 70 },
    { n: 2, apex: 0.25, start: 0.24, end: 0.26, dir: '', min_radius: 0 },
  ],
};

describe('shared corner list', () => {
  it('keeps the server numbers and names the known corners', () => {
    const list = toTrackCorners(server, 'rt_lime_rock_park', 'no_chicane');
    expect(list.map((c) => c.n)).toEqual([1, 2]);
    expect(list[0].name).toBe('Big Bend');
    expect(list[1].dir).toBeUndefined();
    expect(nameOf(list, 1)).toBe('Big Bend');
    expect(turnLabel(2, nameOf(list, 2))).toBe('Turn 2');
  });

  it('the coach numbers corners as the list does, even when it skips one', () => {
    const n = 1000;
    const d = Array.from({ length: n }, (_, i) => i);
    // One dip at 40 % of the lap; the list has turns 6 and 7, 7 being the dip.
    const speed = d.map((x) => 200 - 120 * Math.exp(-(((x / n) - 0.4) ** 2) / 0.0005));
    const z = d.map(() => 0);
    const r = { d, speed, gas: z, brake: z, steer: z, gear: z, rpm: z, x: d, z, t: d.map((x) => x * 20) } as unknown as Resampled;
    const corners = coach(r, r, delta(r, r), { corners: [{ n: 6, apex: 0.1, start: 0.05, end: 0.15, minRadius: 0 }, { n: 7, apex: 0.4, start: 0.35, end: 0.45, minRadius: 0 }] });
    expect(corners.map((c) => c.n)).toEqual([6, 7]);
  });
});

describe('sim card', () => {
  const base: SimSummary = { lap_ms: 100_000, line: 'lap', laps_used: 3, pb_ms: 101_000, this_lap_ms: 101_000, corners: [{ n: 3, pos: 0.2, sim_kmh: 120, lap_kmh: 118, grip_use: 0.9 }] };
  it('says nothing when the sim is never slower', () => {
    expect(slowerNote(base)).toBeNull();
  });
  it('explains a slower corner', () => {
    const s = { ...base, line: 'ai' as const, corners: [{ n: 3, pos: 0.2, sim_kmh: 110, lap_kmh: 118, grip_use: 1 }] };
    expect(slowerNote(s)).toBe("T3: the sim is slower than lap B here because it drives the game's AI line, which is tighter than yours there.");
  });
});

describe('balance in plain words', () => {
  it('turns the ratio into words', () => {
    expect(ratioWords(1.1)).toBe('rotates 10 % more than the steering asks');
    expect(ratioWords(0.72)).toBe('rotates 28 % less than the steering asks');
    expect(ratioWords(1.001)).toBe('rotates as the steering asks');
  });
});
