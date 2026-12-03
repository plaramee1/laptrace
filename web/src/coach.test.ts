import { describe, expect, it } from 'vitest';
import type { Resampled } from './compare';
import { delta } from './compare';
import { coach, cornerLine, lateral, reversals, steerSpan, throttleLifts, tipsFor, type CornerLine, type CornerMetrics, type EdgeLines } from './coach';
import { nameCorners, trackCorners, type AiLine } from './cornernames';

/** A lap on a 2 m grid with channels given as functions of distance. */
function lapOf(len: number, f: Partial<Record<'speed' | 'gas' | 'brake' | 'steer' | 'x' | 'z', (d: number) => number>>): Resampled {
  const d = Array.from({ length: Math.floor(len / 2) + 1 }, (_, i) => i * 2);
  const ch = (k: keyof typeof f, dflt: number) => d.map((v) => (f[k] ? f[k]!(v) : dflt));
  const speed = ch('speed', 150);
  let t = 0;
  const ts = speed.map((v, i) => { if (i) t += (2 / Math.max(1, v / 3.6)) * 1000; return t; });
  return { d, t: ts, speed, gas: ch('gas', 1), brake: ch('brake', 0), steer: ch('steer', 0), gear: d.map(() => 3), rpm: d.map(() => 5000), x: ch('x', 0), z: ch('z', 0) };
}

const ramp = (d: number, a: number, b: number) => Math.min(1, Math.max(0, (d - a) / (b - a)));
/** A right-hander: steering builds 400→450, holds, unwinds 520→560. */
const steerCorner = (d: number) => 0.2 * (ramp(d, 400, 450) - ramp(d, 520, 560));
/** A V-shaped speed trace with its minimum at 500 m. */
const vSpeed = (d: number) => 90 + Math.abs(d - 500) * 0.4;

describe('reversals', () => {
  it('counts one for a ramp up and down, two more per wiggle', () => {
    expect(reversals([0, 0.1, 0.2, 0.1, 0], 0.02)).toBe(1);
    expect(reversals([0, 0.2, 0.1, 0.2, 0], 0.02)).toBe(3);
  });
  it('ignores noise smaller than the threshold', () => {
    expect(reversals([0, 0.2, 0.195, 0.2, 0], 0.02)).toBe(1);
  });
});

describe('throttleLifts', () => {
  it('is zero for a smooth squeeze', () => {
    expect(throttleLifts([0, 0.3, 0.6, 1, 1], [0, 0, 0, 0, 0])).toBe(0);
  });
  it('counts each lift of more than 15%', () => {
    expect(throttleLifts([0, 0.5, 0.2, 0.6, 1, 0.7, 1], new Array(7).fill(0))).toBe(2);
  });
  it('stops at the next braking zone', () => {
    expect(throttleLifts([0.5, 1, 1, 0, 0], [0, 0, 0, 0.8, 0.8])).toBe(0);
  });
});

describe('steerSpan', () => {
  it('finds turn-in and exit at 30% of the peak, ignoring the other half of an S', () => {
    // Left (negative) 300–380, then right 400–560.
    const r = lapOf(800, { steer: (d) => (d >= 300 && d < 380 ? -0.1 : steerCorner(d)) });
    const s = steerSpan(r, 150, 250, 350);
    expect(s.sgn).toBe(1);
    expect(s.peak).toBeCloseTo(0.2, 2);
    expect(r.d[s.turnIn]).toBeGreaterThanOrEqual(410);
    expect(r.d[s.turnIn]).toBeLessThanOrEqual(420);
    expect(r.d[s.exit]).toBeGreaterThanOrEqual(540);
    expect(r.d[s.exit]).toBeLessThanOrEqual(550);
  });
});

describe('technique metrics', () => {
  const ref = lapOf(800, { speed: vSpeed, steer: steerCorner, brake: (d) => (d >= 340 && d < 470 ? 0.9 * (1 - ramp(d, 420, 470)) : 0), gas: (d) => (d < 340 ? 1 : d < 470 ? 0 : ramp(d, 500, 560)) });

  it('measures trail braking and says when you release before turn-in', () => {
    const you = lapOf(800, { speed: (d) => vSpeed(d) - 2, steer: steerCorner, brake: (d) => (d >= 340 && d < 395 ? 0.9 : 0), gas: (d) => (d < 340 ? 1 : d < 470 ? 0 : ramp(d, 500, 560)) });
    const [c] = coach(ref, you, delta(ref, you));
    expect(c.ref.trailM).toBeGreaterThan(30);
    expect(c.you.trailM).toBe(0);
    expect(c.you.brakeOffD! - c.you.turnInD!).toBeLessThan(-10);
    const tip = c.tips.find((t) => t.includes('release the brake'));
    expect(tip).toMatch(/release the brake \d+ m before turn-in; the reference trails it \d+ m into the corner/);
  });

  it('counts steering corrections and says so', () => {
    const wobble = (d: number) => steerCorner(d) + (d > 460 && d < 520 ? 0.05 * Math.sign(Math.sin((d - 460) / 8)) : 0);
    const you = lapOf(800, { speed: vSpeed, steer: wobble, brake: (d) => ref.brake[d / 2], gas: (d) => ref.gas[d / 2] });
    const [c] = coach(ref, you, delta(ref, you));
    expect(c.ref.corrections).toBe(0);
    expect(c.you.corrections).toBeGreaterThanOrEqual(2);
    expect(c.tips.join(' ')).toContain('steering corrections mid-corner (reference 0)');
  });

  it('counts throttle lifts on exit', () => {
    const you = lapOf(800, { speed: vSpeed, steer: steerCorner, brake: (d) => ref.brake[d / 2], gas: (d) => (d >= 530 && d < 545 ? 0.2 : ref.gas[d / 2]) });
    const [c] = coach(ref, you, delta(ref, you));
    expect(c.ref.throttleLifts).toBe(0);
    expect(c.you.throttleLifts).toBe(1);
    expect(c.tips.join(' ')).toContain('lift off the throttle once on exit');
  });
});

describe('lateral position', () => {
  // A straight road along +z: left edge at x = +2, right edge at x = −6 (8 m wide).
  const n = 401;
  const edges: EdgeLines = {
    center: Array.from({ length: n }, (_, i) => [0, i * 2] as [number, number]),
    left: Array.from({ length: n }, (_, i) => [2, i * 2] as [number, number]),
    right: Array.from({ length: n }, (_, i) => [-6, i * 2] as [number, number]),
  };
  it('gives metres from the left edge and the width', () => {
    const r = lapOf(800, { x: () => -1, z: (d) => d });
    const lat = lateral(r, edges);
    expect(lat.fromLeft[100]).toBeCloseTo(3);
    expect(lat.width[100]).toBeCloseTo(8);
  });
  it('is NaN far from the road', () => {
    const r = lapOf(100, { x: () => 500, z: (d) => d });
    expect(lateral(r, edges).fromLeft[10]).toBeNaN();
  });
  it('compares both laps at the reference turn-in, apex and exit', () => {
    // Right-hander: inside = the right edge (x = −6). Ref comes to 0.5 m from it at 500 m; you stay 2 m wider.
    const refX = (d: number) => -6 + 0.5 + 5 * Math.min(1, Math.abs(d - 500) / 80);
    const ref = lapOf(800, { steer: steerCorner, x: refX, z: (d) => d });
    const you = lapOf(800, { steer: steerCorner, x: (d) => refX(d) + 2 * (1 - Math.min(1, Math.abs(d - 500) / 80)), z: (d) => d });
    const line = cornerLine(ref, lateral(ref, edges), lateral(you, edges), 150, 250, 350, 'R')!;
    expect(line.apex.d).toBeCloseTo(500, -1);
    expect(line.apex.refInside).toBeCloseTo(0.5, 1);
    expect(line.apex.youInside).toBeCloseTo(2.5, 1);
    expect(line.apex.refFromLeft).toBeCloseTo(7.5, 1);
    expect(line.turnIn.d).toBeLessThan(line.apex.d);
    expect(line.exit.d).toBeGreaterThan(line.apex.d);
  });
});

describe('line tips', () => {
  const base: CornerMetrics = { brakeAt: 400, peakBrake: 0.9, minSpeed: 95, minSpeedAt: 500, throttleAt: 520, coastM: 0, exitSpeed: 180, apexGear: 2 };
  const pt = (d: number, refInside: number, youInside: number, width = 10) => ({ d, width, refInside, youInside, refFromLeft: width - refInside, youFromLeft: width - youInside });
  it('says how far wide of the apex', () => {
    const line: CornerLine = { dir: 'R', turnIn: pt(420, 9, 9), apex: pt(500, 0.4, 2.2), exit: pt(580, 9, 9) };
    expect(tipsFor(base, base, line)[0]).toContain('1.8 m wide of the apex');
  });
  it('calls out a narrow entry and an exit that does not use the road', () => {
    const line: CornerLine = { dir: 'R', turnIn: pt(420, 9.5, 7.5), apex: pt(500, 0.5, 0.5), exit: pt(580, 9.5, 8) };
    const t = tipsFor(base, base, line).join(' ');
    expect(t).toContain('turn in 2.0 m further from the outside edge');
    expect(t).toContain('On exit you stay 1.5 m further from the outside edge');
  });
  it('is quiet when the lines match', () => {
    const line: CornerLine = { dir: 'L', turnIn: pt(420, 9, 9), apex: pt(500, 0.5, 0.6), exit: pt(580, 9, 9.2) };
    expect(tipsFor(base, base, line)).toEqual([]);
  });
});

/** An AI line from segments: [length m, signed curvature 1/m (+ = right)]. */
function aiLine(segs: Array<[number, number]>, speedAt?: (d: number, k: number) => number): AiLine {
  const center: [number, number][] = [], d: number[] = [], speed: number[] = [], radius: number[] = [];
  let x = 0, z = 0, th = 0, s = 0;
  for (const [len, k] of segs) {
    for (let i = 0; i < len; i++) {
      center.push([x, z]); d.push(s);
      radius.push(k === 0 ? 1e5 : 1 / Math.abs(k));
      speed.push(speedAt ? speedAt(s, k) : (k === 0 ? 60 : 30));
      // Heading (cos θ, sin θ); driver's left is (sin θ, −cos θ), so a right turn increases θ.
      th += k; x += Math.cos(th); z += Math.sin(th); s += 1;
    }
  }
  return { center, d, speed, radius, length: s };
}

describe('trackCorners (AI line)', () => {
  const line = aiLine([[300, 0], [80, 1 / 50], [300, 0], [60, -1 / 40], [20, 0], [60, 1 / 40], [400, 0]]);
  it('finds each bend with its direction, splitting an S', () => {
    const c = trackCorners(line);
    expect(c.map((x) => x.dir)).toEqual(['R', 'L', 'R']);
    expect(c[0].apex * line.length).toBeGreaterThan(320);
    expect(c[0].apex * line.length).toBeLessThan(360);
    expect(c[0].minRadius).toBe(50);
  });
  it('puts the apex at the AI slowest point', () => {
    const slow = aiLine([[300, 0], [100, 1 / 60], [400, 0]], (d) => 30 + Math.abs(d - 370) * 0.1);
    const [c] = trackCorners(slow);
    expect(c.apex * slow.length).toBeCloseTo(370, -1);
  });
  it('ignores gentle kinks', () => {
    expect(trackCorners(aiLine([[300, 0], [60, 1 / 400], [300, 0]]))).toEqual([]);
  });
  it('names corners by where they fall on the lap', () => {
    const c = trackCorners(line);
    const named = nameCorners(c, [{ at: c[2].apex + 0.01, name: 'Third' }, { at: c[0].apex - 0.02, name: 'First' }, { at: 0.99, name: 'Nowhere' }]);
    expect(named.map((x) => x.name)).toEqual(['First', undefined, 'Third']);
  });
});

describe('coach with AI corners', () => {
  it('uses the AI apexes and names instead of the speed trace', () => {
    const ref = lapOf(1000, { speed: vSpeed, steer: steerCorner });
    const you = lapOf(1000, { speed: (d) => vSpeed(d) - 5, steer: steerCorner });
    const corners = coach(ref, you, delta(ref, you), { corners: [{ apex: 0.5, start: 0.4, end: 0.56, dir: 'R', minRadius: 60, name: 'Big Bend' }] });
    expect(corners).toHaveLength(1);
    expect(corners[0].name).toBe('Big Bend');
    expect(corners[0].dir).toBe('R');
    expect(corners[0].apexD).toBe(500);
  });
});
