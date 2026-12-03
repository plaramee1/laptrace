import { describe, expect, it } from 'vitest';
import { brakeCue, brakeLabel, cornerHint, cornerLabel, CornerTracker, refCorners, zoneAt, type RefCorner } from './livecoach';
import { grid, type Resampled } from './compare';

const LEN = 1000;
const corner = (n: number, startD: number, brakeD: number, apexD: number, endD: number, kind: RefCorner['kind'] = 'brake'): RefCorner =>
  ({ n, startD, brakeD, apexD, endD, kind, minSpeed: 80 });
// Two corners: T1 brakes at 200, T2 at 700; zones 150–600 and 600–1000 (+ 0–150).
const CORNERS = [corner(1, 150, 200, 300, 600), corner(2, 600, 700, 800, 1000)];

describe('brakeCue', () => {
  it('counts down to the next braking point', () => {
    expect(brakeCue(CORNERS, 120, LEN)).toEqual({ state: 'count', corner: CORNERS[0], distM: 80 });
    expect(brakeCue(CORNERS, 560, LEN)).toEqual({ state: 'count', corner: CORNERS[1], distM: 140 });
  });
  it('shows nothing far from a braking point', () => {
    expect(brakeCue(CORNERS, 400, LEN)).toBeNull();
  });
  it('flashes just after the point', () => {
    expect(brakeCue(CORNERS, 210, LEN)).toEqual({ state: 'flash', corner: CORNERS[0] });
    expect(brakeCue(CORNERS, 230, LEN)).toBeNull();
  });
  it('wraps at the line', () => {
    const c = [corner(1, 900, 30, 120, 400)];
    expect(brakeCue(c, 950, LEN)).toEqual({ state: 'count', corner: c[0], distM: 80 });
  });
  it('labels in 10 m steps, LIFT for lift-only corners', () => {
    expect(brakeLabel({ state: 'count', corner: CORNERS[0], distM: 47 })).toBe('BRAKE 50 m');
    expect(brakeLabel({ state: 'count', corner: CORNERS[0], distM: 2 })).toBe('BRAKE 10 m');
    expect(brakeLabel({ state: 'flash', corner: corner(1, 0, 0, 0, 0, 'lift') })).toBe('LIFT');
  });
});

describe('zoneAt', () => {
  it('puts the stretch before the first corner in the last zone', () => {
    expect(zoneAt(CORNERS, 50)).toBe(1);
    expect(zoneAt(CORNERS, 150)).toBe(0);
    expect(zoneAt(CORNERS, 599)).toBe(0);
    expect(zoneAt(CORNERS, 600)).toBe(1);
  });
});

describe('CornerTracker', () => {
  /** Drive from `from` to `to` metres in 5 m steps with the delta growing by `msPerM`. */
  function drive(t: CornerTracker, from: number, to: number, startDelta: number, msPerM: number, brakeAt?: number) {
    const out = [];
    for (let d = from; d <= to; d += 5) {
      const pos = d % LEN;
      const delta = startDelta + (d - from) * msPerM;
      const r = t.feed(pos, d >= LEN ? delta - 999 : delta, 80, brakeAt != null && d >= brakeAt && d < brakeAt + 60 ? 1 : 0);
      if (r) out.push(r);
    }
    return out;
  }

  it('reports a corner when its zone ends, with the delta change across it', () => {
    const t = new CornerTracker(CORNERS, LEN);
    // Start before T1's zone, lose 0.5 ms/m: 450 m of zone = 0.225 s.
    const out = drive(t, 100, 650, 0, 0.5);
    expect(out).toHaveLength(1);
    expect(out[0].n).toBe(1);
    expect(out[0].lossS).toBeCloseTo(0.225, 2);
  });

  it('skips a zone it did not see from the start', () => {
    const t = new CornerTracker(CORNERS, LEN);
    expect(drive(t, 300, 650, 0, 0.5)).toHaveLength(0);
  });

  it('ignores the delta reset at the line for the zone that spans it', () => {
    const t = new CornerTracker(CORNERS, LEN);
    // Gain 0.2 ms/m through T2's zone (600 → 1000 → 150); at the line the delta drops by 999 ms.
    const out = drive(t, 550, 1160, 0, -0.2);
    const t2 = out.find((r) => r.n === 2)!;
    expect(t2.lossS).toBeCloseTo(-0.11, 2); // 550 m of zone, minus one skipped step at the line
    expect(cornerLabel(t2)).toBe('T2 −0.11');
  });

  it('measures the live braking point against the reference', () => {
    const t = new CornerTracker(CORNERS, LEN);
    const [r] = drive(t, 100, 650, 0, 0.5, 180); // brakes at 180, reference at 200
    expect(r.brakeDiffM).toBe(-20);
    expect(r.hint).toBe('Brake 20 m later');
  });

  it('starts over after a jump', () => {
    const t = new CornerTracker(CORNERS, LEN);
    t.feed(160, 0, 100, 0);
    t.feed(500, 0, 100, 0); // teleport
    expect(t.feed(605, 0, 100, 0)).toBeNull();
  });
});

describe('cornerHint', () => {
  const base = { n: 1, lossS: 0.2, minSpeed: 80, refMinSpeed: 80, brakeDiffM: 0 };
  it('says nothing when the loss is small', () => {
    expect(cornerHint({ ...base, lossS: 0.08 }, 'brake')).toBeNull();
  });
  it('names the slower apex speed', () => {
    expect(cornerHint({ ...base, minSpeed: 72 }, 'brake')).toBe('Carry more speed: 72 vs 80 km/h');
  });
  it('falls back to the exit', () => {
    expect(cornerHint(base, 'brake')).toBe('Back on the power earlier');
  });
});

describe('refCorners', () => {
  it('finds the braking point of each corner, or the lift point', () => {
    const d = grid(1000);
    const n = d.length;
    const speed = d.map((x) => 150 + 60 * Math.cos((x / 1000) * Math.PI * 4)); // apexes at 250 and 750
    const brake = d.map((x) => (x >= 160 && x < 240 ? 0.8 : 0)); // brakes for T1 only
    const gas = d.map((x) => (x >= 620 && x < 750 ? 0.2 : 1)); // lifts at 620 for T2
    const r: Resampled = { d, t: d.map((x) => x * 30), speed, gas, brake, steer: Array(n).fill(0), gear: Array(n).fill(3), rpm: Array(n).fill(5000), x: d, z: Array(n).fill(0) };
    const c = refCorners(r);
    expect(c.map((x) => x.n)).toEqual([1, 2]);
    expect(c[0].kind).toBe('brake');
    expect(c[0].brakeD).toBe(160);
    expect(c[1].kind).toBe('lift');
    expect(c[1].brakeD).toBe(620);
    expect(Math.round(c[0].minSpeed)).toBe(90);
  });
});
