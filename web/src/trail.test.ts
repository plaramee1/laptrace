import { describe, expect, it } from 'vitest';
import type { Resampled } from './compare';
import { coach, steerSpan } from './coach';
import { cornerTrail, gripTrace, releaseTrace, trailMetrics, verdict, type TrailMetrics } from './trail';

/** A lap on a 2 m grid with channels given as functions of distance. */
function lapOf(len: number, f: Partial<Record<'speed' | 'gas' | 'brake' | 'steer' | 'x' | 'z', (d: number) => number>>): Resampled {
  const d = Array.from({ length: Math.floor(len / 2) + 1 }, (_, i) => i * 2);
  const ch = (k: keyof typeof f, dflt: number) => d.map((v) => (f[k] ? f[k]!(v) : dflt));
  const speed = ch('speed', 150);
  let t = 0;
  const ts = speed.map((v, i) => {
    if (i) t += (2 / Math.max(1, ((v + speed[i - 1]) / 2) / 3.6)) * 1000;
    return t;
  });
  return { d, t: ts, speed, gas: ch('gas', 1), brake: ch('brake', 0), steer: ch('steer', 0), gear: d.map(() => 3), rpm: d.map(() => 5000), x: ch('x', 0), z: d.map((v) => (f.z ? f.z(v) : v)) };
}

const ramp = (d: number, a: number, b: number) => Math.min(1, Math.max(0, (d - a) / (b - a)));
/** A right-hander: steering builds 400→450, holds, unwinds 520→560. */
const steer = (d: number) => 0.2 * (ramp(d, 400, 450) - ramp(d, 520, 560));
const vSpeed = (d: number) => 90 + Math.abs(d - 500) * 0.4;
/** Full brake from 340 m (reached by `bite` m later), released from `relFrom` to `relTo`. */
const brakeOf = (relFrom: number, relTo: number, bite = 0, peak = 0.9) => (d: number) =>
  d < 340 || d >= relTo ? 0 : peak * (bite ? ramp(d, 340, 340 + bite) : 1) * (1 - ramp(d, relFrom, relTo));
const lap = (brake: (d: number) => number) => lapOf(800, { speed: vSpeed, steer, brake, gas: (d) => (d < 340 ? 1 : d < 500 ? 0 : ramp(d, 500, 560)) });

function metricsOf(r: Resampled): TrailMetrics {
  const span = steerSpan(r, 0, 250, 350);
  return trailMetrics(r, 0, 250, 350, span);
}

describe('trailMetrics', () => {
  it('measures a release trailed into the turn', () => {
    const m = metricsOf(lap(brakeOf(420, 470)));
    expect(m.braked).toBe(true);
    expect(m.peak).toBeCloseTo(0.9, 2);
    expect(m.toPeakS).toBe(0);
    expect(m.atTurnIn).toBeGreaterThan(0.7); // turn-in ≈ 415 m, release starts at 420
    expect(m.offBeforeTurnInM).toBeLessThan(-40);
    expect(m.overlapM).toBeGreaterThan(40);
    expect(m.overlapS).toBeGreaterThan(1);
    expect(m.releaseS).toBeGreaterThan(1);
    // An even ramp: the rate hardly changes.
    expect(m.peakRate).toBeLessThan(m.releaseRate * 1.4);
  });

  it('sees the brake come off before turn-in', () => {
    const m = metricsOf(lap(brakeOf(370, 390)));
    expect(m.atTurnIn).toBe(0);
    expect(m.offBeforeTurnInM).toBeGreaterThan(15);
    expect(m.overlapM).toBe(0);
  });

  it('times the initial bite', () => {
    const slow = metricsOf(lap(brakeOf(420, 470, 40)));
    expect(slow.toPeakS).toBeGreaterThan(0.5);
  });

  it('is empty without braking', () => {
    expect(metricsOf(lap(() => 0)).braked).toBe(false);
  });
});

describe('verdict', () => {
  const ref = metricsOf(lap(brakeOf(420, 470)));
  it('off the brake before turn-in', () => {
    expect(verdict(metricsOf(lap(brakeOf(370, 390))), ref)).toMatch(/^Off the brake \d+ m before turn-in; the reference still has \d+% on as it turns\. Carry some brake into the turn\.$/);
  });
  it('release too sudden', () => {
    expect(verdict(metricsOf(lap(brakeOf(430, 436))), ref)).toMatch(/^Release is too sudden: 0\.\d\d s against 1\.\d\d s\. Ease off as you turn\.$/);
  });
  it('soft and slow bite', () => {
    expect(verdict(metricsOf(lap(brakeOf(420, 470, 0, 0.6))), ref)).toMatch(/^Soft initial bite: 60% peak against 90%/);
    expect(verdict(metricsOf(lap(brakeOf(420, 470, 40))), ref)).toMatch(/^Slow initial bite/);
  });
  it('the same braking', () => {
    expect(verdict(ref, ref)).toBe('Braking and release close to the reference.');
  });
  it('lift against brake', () => {
    const lift = metricsOf(lap(() => 0));
    expect(verdict(lift, ref)).toBe('You only lift here; the reference brakes.');
    expect(verdict(lift, lift)).toBe('Lift only on both laps: no braking here.');
  });
});

describe('gripTrace', () => {
  it('lateral g from the path curvature at constant speed', () => {
    const R = 50; // 20 m/s on a 50 m radius: 0.82 g
    const r = lapOf(300, { speed: () => 72, x: (d) => R * Math.cos(d / R), z: (d) => R * Math.sin(d / R) });
    const g = gripTrace(r, 40, 100);
    for (let i = 0; i < g.lat.length; i++) {
      expect(g.lat[i]).toBeCloseTo(400 / R / 9.81, 1);
      expect(Math.abs(g.lon[i])).toBeLessThan(0.02);
    }
  });

  it('longitudinal g from the speed change in a straight line', () => {
    // 10 m/s² from 50 m/s: v² = 2500 − 20 d.
    const r = lapOf(200, { speed: (d) => Math.sqrt(Math.max(400, 2500 - 20 * Math.max(0, d - 20))) * 3.6 });
    const g = gripTrace(r, 25, 40);
    for (let i = 0; i < g.lon.length; i++) {
      expect(g.lon[i]).toBeCloseTo(-10 / 9.81, 1);
      expect(g.lat[i]).toBeLessThan(0.02);
    }
  });
});

describe('releaseTrace', () => {
  it('measures to the apex and scales the steering to its peak', () => {
    const r = lap(brakeOf(420, 470));
    const tr = releaseTrace(r, 150, 260, 500, 1);
    expect(tr[0].x).toBe(-200);
    expect(tr[tr.length - 1].x).toBe(20);
    expect(Math.max(...tr.map((p) => p.steer))).toBeCloseTo(1, 5);
    expect(tr.find((p) => p.x === -150)!.brake).toBeCloseTo(0.9, 5);
  });
});

describe('cornerTrail', () => {
  it('compares the two laps of a coach corner', () => {
    const ref = lap(brakeOf(420, 470));
    const you = lap(brakeOf(370, 390));
    const [c] = coach(ref, you, ref.t.map(() => 0));
    const tr = cornerTrail(c, ref, you);
    expect(tr.ref.atTurnIn).toBeGreaterThan(0.5);
    expect(tr.you.atTurnIn).toBe(0);
    expect(tr.verdict).toMatch(/^Off the brake/);
    expect(ref.d[tr.i0]).toBeLessThanOrEqual(320);
    expect(ref.d[tr.i1]).toBeGreaterThanOrEqual(540);
  });
});

// Kyalami GP (EVO), Ferrari 296 GT3, laps 45 (A) and 46 (B), 840–1100 m every
// 4 m: the tail of turn 4 (left, apex ≈ 862 m) runs into turn 5 (left, apex
// ≈ 1008 m) with no straight between. Turn-in used to land in turn 4's tail
// (920 m, before either lap braked), so the card said "Trail braking 22 m
// (ref 46)" while the panel said "Brake at turn-in 0% / 0%".
const KY = {
  b: {
    brake: [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0.09,0.26,0.59,0.77,0.87,0.92,0.95,0.96,0.97,0.95,0.91,0.79,0.54,0,0,0,0,0,0.05,0.11,0.25,0.15,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],
    steer: [0.163,0.092,0.064,0.059,0.039,-0.042,-0.153,-0.197,-0.172,-0.117,-0.044,-0.013,-0.032,-0.051,-0.073,-0.105,-0.121,-0.122,-0.13,-0.142,-0.142,-0.137,-0.118,-0.035,0.013,-0.023,-0.069,-0.086,-0.066,-0.044,-0.042,-0.049,-0.049,-0.053,-0.073,-0.083,-0.099,-0.123,-0.137,-0.164,-0.169,-0.154,-0.083,-0.041,-0.078,-0.114,0.045,0.075,-0.265,-0.38,-0.352,-0.329,-0.319,-0.249,-0.201,-0.206,0.035,0.282,-0.161,-0.262,-0.083,-0.036,-0.001,-0.008,0,-0.011],
    speed: [129,130,132,133,134,135,136,137,139,140,142,143,144,145,147,148,149,150,151,151,152,153,154,155,156,157,158,159,160,161,160,158,154,150,145,139,134,129,124,119,115,110,106,104,103,101,99,98,96,92,89,87,86,87,88,90,91,93,95,97,100,102,105,107,110,112],
  },
  a: {
    brake: [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0.25,0.61,0.83,0.86,0.88,0.87,0.77,0.53,0.46,0.42,0.44,0.28,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],
    steer: [0.156,0.179,0.149,0.09,0.062,0.077,0.083,0.071,0.074,0.062,0.02,-0.021,-0.044,-0.05,-0.062,-0.084,-0.098,-0.095,-0.109,-0.165,-0.197,-0.163,-0.104,-0.021,0.085,0.042,-0.081,-0.095,-0.061,-0.053,-0.054,-0.074,-0.08,-0.089,-0.102,-0.095,-0.114,-0.119,-0.14,-0.17,-0.204,-0.242,-0.233,-0.233,-0.205,-0.148,-0.217,-0.253,-0.234,-0.203,-0.193,-0.203,-0.226,-0.12,-0.104,-0.105,-0.15,-0.147,-0.148,-0.134,-0.123,-0.103,-0.085,-0.091,-0.072,-0.059],
    speed: [129,129,130,131,133,134,135,137,138,139,141,142,143,145,146,147,147,147,146,145,144,144,143,142,142,142,142,142,142,142,141,140,137,133,127,122,116,111,106,101,96,91,87,84,86,88,90,91,93,94,96,97,98,99,101,103,105,107,109,111,113,115,117,119,120,122],
  },
};
/** That stretch on a 2 m grid from 0 (= 840 m), linearly between the 4 m samples. */
const kyalami = (k: 'a' | 'b') => {
  const at = (v: number[]) => (d: number) => {
    const j = Math.min(v.length - 2, Math.floor(d / 4)), f = d / 4 - j;
    return v[j] + (v[j + 1] - v[j]) * f;
  };
  const s = KY[k];
  return lapOf(260, { brake: at(s.brake), steer: at(s.steer), speed: at(s.speed) });
};

describe('turn-in after a bend turning the same way (Kyalami T5, laps 45/46)', () => {
  const ra = kyalami('a'), rb = kyalami('b');
  // Turn 4's and turn 5's apexes as AI corners on this 260 m stretch.
  const corners = [
    { apex: 22 / 260, start: 0, end: 0.3, dir: 'L' as const, minRadius: 200 },
    { apex: 168 / 260, start: 0.3, end: 1, dir: 'L' as const, minRadius: 60 },
  ];
  const c = coach(ra, rb, ra.t.map(() => 0), { corners })[1];
  const tr = cornerTrail(c, ra, rb);

  it('turns in once the braking has started, not in the previous bend', () => {
    expect(c.you.turnInD! + 840).toBeGreaterThan(956); // B brakes from ≈ 956 m
    expect(c.ref.turnInD! + 840).toBeGreaterThan(962); // A from ≈ 962 m
    expect(c.you.turnInD!).toBeLessThan(c.you.brakeOffD!);
    expect(c.ref.turnInD!).toBeLessThan(c.ref.brakeOffD!);
  });

  it('card and panel agree: brake on at turn-in, trailed into the corner', () => {
    expect(tr.you.atTurnIn).toBeGreaterThan(0.5);
    expect(tr.ref.atTurnIn).toBeGreaterThan(0.3);
    expect(c.you.trailM).toBeGreaterThan(10);
    expect(c.ref.trailM).toBeGreaterThan(c.you.trailM!);
    expect(tr.you.overlapM).toBe(c.you.trailM);
    expect(tr.ref.overlapM).toBe(c.ref.trailM);
  });
});
