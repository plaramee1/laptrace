import { describe, expect, it } from 'vitest';
import { brakeFill, brakeHue, brakeState } from './brakes';

describe('brake colours', () => {
  it('goes blue, green, red', () => {
    expect(brakeHue(29)).toBe(215);
    expect(brakeHue(450)).toBe(135);
    expect(brakeHue(900)).toBe(0);
  });
  it('blends between the bands', () => {
    const h = brakeHue(225);
    expect(h).toBeLessThan(215);
    expect(h).toBeGreaterThan(135);
    expect(brakeHue(700)).toBeCloseTo(67.5, 1);
  });
  it('names the state and clamps the gauge', () => {
    expect([29, 200, 450, 700, 850].map(brakeState)).toEqual(['cold', 'warming', 'ok', 'hot', 'fade']);
    expect(brakeFill(-5)).toBe(0);
    expect(brakeFill(1500)).toBe(1);
    expect(brakeHue(NaN)).toBe(215);
  });
});
