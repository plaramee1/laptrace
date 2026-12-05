import { describe, expect, it } from 'vitest';
import { clampBox, fitBox, fromText, moveBox, photoFor, resizeBox, scaleBox } from './carpics';
import type { LpContent } from './launchpics';

describe('crop box', () => {
  it('starts as the largest centred 16:9 box', () => {
    expect(fitBox(1600, 900)).toEqual({ x: 0, y: 0, w: 1600, h: 900 });
    // an ultrawide desktop screenshot: full height, centred
    const b = fitBox(3200, 900);
    expect(b).toEqual({ x: 800, y: 0, w: 1600, h: 900 });
    const t = fitBox(900, 1600);
    expect(t.w).toBe(900);
    expect(t.h).toBeCloseTo(506.25);
    expect(t.y).toBeCloseTo((1600 - 506.25) / 2);
  });

  it('moves but stays inside the picture', () => {
    const b = { x: 100, y: 100, w: 320, h: 180 };
    expect(moveBox(b, 50, -20, 1000, 600)).toEqual({ x: 150, y: 80, w: 320, h: 180 });
    expect(moveBox(b, 5000, 5000, 1000, 600)).toEqual({ x: 680, y: 420, w: 320, h: 180 });
    expect(moveBox(b, -500, -500, 1000, 600)).toEqual({ x: 0, y: 0, w: 320, h: 180 });
  });

  it('resizes from the corner, keeps 16:9 and the edges', () => {
    const b = { x: 100, y: 100, w: 320, h: 180 };
    expect(resizeBox(b, 480, 1000, 600)).toEqual({ x: 100, y: 100, w: 480, h: 270 });
    // limited by the bottom edge: (600-100)*16/9
    const big = resizeBox(b, 5000, 1000, 600);
    expect(big.w).toBeCloseTo(888.9, 1);
    expect(big.y + big.h).toBeCloseTo(600);
    expect(resizeBox(b, 1, 1000, 600).w).toBe(48);
  });

  it('a box larger than the picture shrinks to fit', () => {
    expect(clampBox({ x: -10, y: -10, w: 4000, h: 2250 }, 1600, 900)).toEqual({ x: 0, y: 0, w: 1600, h: 900 });
  });

  it('scales to the picture\'s own pixels', () => {
    expect(scaleBox({ x: 10, y: 20, w: 160, h: 90 }, 2)).toEqual({ x: 20, y: 40, w: 320, h: 180 });
  });
});

describe('fallback photo and labels', () => {
  const content: LpContent = { rally: { 'car:HyundaiI20': { image: '/launchpics/rally-car-hyundaii20.webp', file: 'f', author: 'A', licence: 'CC BY 2.0' } } };

  it('uses the launcher\'s Commons photo for the same car id', () => {
    expect(photoFor(content, 'rally', 'HyundaiI20')?.image).toBe('/launchpics/rally-car-hyundaii20.webp');
    expect(photoFor(content, 'rally', 'Porsche911ST')).toBeUndefined();
    expect(photoFor(content, 'ac', 'HyundaiI20')).toBeUndefined();
    expect(photoFor(content, 'rally', null)).toBeUndefined();
  });

  it('says where the picture comes from', () => {
    expect(fromText({ from: 'game', game_art: true }, true)).toMatch(/game's own/);
    expect(fromText({ from: 'screenshot', game_art: false }, true)).toMatch(/screenshot/);
    expect(fromText({ from: null, game_art: false }, true)).toMatch(/Wikimedia/);
    expect(fromText({ from: null, game_art: false }, false)).toMatch(/No picture/);
  });
});
