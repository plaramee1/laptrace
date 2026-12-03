import { describe, expect, it } from 'vitest';
import { GripMeter, gripColor, gripPct, gripUse, simCornerIn, type SimGrip } from './gripmeter';

const LEN = 1000;
// Two reference zones: 150–600 and 600–1000 (+ 0–150).
const ZONES = [{ startD: 150, endD: 600 }, { startD: 600, endD: 1000 }];

describe('gripUse', () => {
  it('is the square of the speed ratio', () => {
    expect(gripUse(100, 100)).toBeCloseTo(1);
    expect(gripUse(90, 100)).toBeCloseTo(0.81);
    expect(gripUse(110, 100)).toBeCloseTo(1.21);
  });
  it('gives null without speeds', () => {
    expect(gripUse(0, 100)).toBeNull();
    expect(gripUse(90, 0)).toBeNull();
  });
});

describe('simCornerIn', () => {
  const sim = [
    { n: 1, pos: 0.3, sim_kmh: 90 },
    { n: 2, pos: 0.7, sim_kmh: 120 },
    { n: 3, pos: 0.75, sim_kmh: 80 },
    { n: 4, pos: 0.05, sim_kmh: 150 },
  ];
  it('finds the corner in the zone', () => {
    expect(simCornerIn(sim, ZONES[0], LEN, 150, false)?.n).toBe(1);
  });
  it('takes the slowest of a chicane', () => {
    expect(simCornerIn(sim.slice(0, 3), ZONES[1], LEN, 150, true)?.n).toBe(3);
  });
  it('lets the last zone cover the stretch before the first', () => {
    expect(simCornerIn([sim[3]], ZONES[1], LEN, 150, true)?.n).toBe(4);
    expect(simCornerIn([sim[3]], ZONES[0], LEN, 150, false)).toBeNull();
  });
});

describe('labels', () => {
  it('prints a whole percent, capped at 100', () => {
    expect(gripPct(0.774)).toBe('77%');
    expect(gripPct(1.08)).toBe('100%');
  });
  it('goes red to green', () => {
    expect(gripColor(0.5)).toBe('hsl(0, 85%, 55%)');
    expect(gripColor(0.85)).toBe('hsl(60, 85%, 55%)');
    expect(gripColor(1.2)).toBe('hsl(120, 85%, 55%)');
  });
});

describe('GripMeter', () => {
  const SIM: SimGrip = { corners: [{ n: 1, pos: 0.3, sim_kmh: 100 }] };
  it('rates a corner once the sim has loaded', async () => {
    const asked: number[] = [];
    const g = new GripMeter(async (id) => { asked.push(id); return SIM; });
    expect(g.rate(ZONES, 0, LEN, 90)).toBeNull();
    g.setRef(7);
    g.setRef(7);
    await Promise.resolve();
    await Promise.resolve();
    expect(asked).toEqual([7]);
    expect(g.rate(ZONES, 0, LEN, 90)).toBeCloseTo(0.81);
    expect(g.rate(ZONES, 1, LEN, 90)).toBeNull();
  });
  it('drops the sim when the reference changes or has none', async () => {
    const g = new GripMeter(async () => SIM);
    g.setRef(7);
    await Promise.resolve();
    await Promise.resolve();
    g.setRef(null);
    expect(g.rate(ZONES, 0, LEN, 90)).toBeNull();
  });
  it('shows nothing when the sim fails to load', async () => {
    const g = new GripMeter(() => Promise.reject(new Error('404')));
    g.setRef(7);
    await new Promise((r) => setTimeout(r, 0));
    expect(g.rate(ZONES, 0, LEN, 90)).toBeNull();
  });
});
