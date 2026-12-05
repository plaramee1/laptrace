import { describe, expect, it } from 'vitest';
import { detailWeight } from './liverydetail';

describe('detail weight', () => {
  it('follows the alpha the server writes', () => {
    // as the base skin: the base's alpha (the M4's 54 lets most of it through)
    expect(detailWeight(0, 0, 0, 54)).toBeCloseTo(1 - 54 / 255);
    expect(detailWeight(0, 0, 0, 255)).toBe(0);
    // gloss and matte: alpha 255, no detail; metallic: alpha 0, all of it
    expect(detailWeight(255, 0, 0, 54)).toBe(0);
    expect(detailWeight(0, 255, 0, 54)).toBe(0);
    expect(detailWeight(0, 0, 255, 54)).toBe(1);
    // half metallic over a base of 200: alpha 100
    expect(detailWeight(0, 0, 128, 200)).toBeCloseTo(1 - 100 / 255, 2);
    // more than one in all: shared out
    expect(detailWeight(255, 0, 255, 0)).toBeCloseTo(1 - 128 / 255, 2);
  });
});
