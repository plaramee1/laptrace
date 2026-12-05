import { describe, expect, it } from 'vitest';
import { buildEdit, changes, channelLabel, emptyDraft, fromHex, key, mainColour, toHex, type SavedCar } from './evoliv';

// What /api/evoliv returns for the 296 GT3 saved in the 2026-12-04 test (green, 42), trimmed.
const f32 = Math.fround;
const car = (): SavedCar => ({
  id: 'prof/ks_ferrari_296_gt3_4d112cbe.carfinalstatewithconsumable', car: 'ks_ferrari_296_gt3', name: 'Ferrari 296 GT3', number: 42, visual: '407df269-8a7c-1b9b-f7f0-e402e67eba97', thumb: true,
  materials: [
    { group: 10, at: 3, name: 'EXT SKIN DESIGN', material: 'EXT_SKIN_DESIGN_PRES', channels: [
      { slot: 2, rgb: [0, f32(0.7874123454093933), 0], preset: null, finish: [[3, f32(0.3)], [4, f32(0.6)]] },
      { slot: 3, rgb: [f32(0.005981058813631535), f32(0.005981058813631535), f32(0.005981058813631535)], preset: null, finish: [] },
    ] },
    { group: 20, at: 2, name: 'RIM', material: 'EXT_RIM', channels: [{ slot: 2, rgb: null, preset: 'ferrari_rim_grigio_matte', finish: [] }] },
  ],
});

describe('EVO livery colours', () => {
  it('reads the file as linear: the 296 green is sRGB 0.9', () => {
    expect(toHex([0, 0.7874123454093933, 0])).toBe('#00e600');
    expect(toHex([0.005981058813631535, 0.005981058813631535, 0.005981058813631535])).toBe('#121212');
    expect(mainColour(car())).toBe('#00e600');
  });

  it('round-trips a picked colour', () => {
    for (const h of ['#000000', '#ffffff', '#1f6feb', '#00e600', '#808080']) expect(toHex(fromHex(h))).toBe(h);
    const [r, g, b] = fromHex('#0000cc');
    expect([r, g]).toEqual([0, 0]);
    expect(b).toBeCloseTo(0.6038, 3);
  });

  it('labels', () => {
    expect([channelLabel(2), channelLabel(3), channelLabel(4)]).toEqual(['Main colour', 'Colour 2', 'Colour 3']);
  });
});

describe('EVO livery edits', () => {
  it('sends nothing when nothing changed, even after re-picking the same colour', () => {
    const c = car();
    const d = emptyDraft(c);
    d.colours[key(c.materials[0], 2)] = '#00E600';
    d.finish[key(c.materials[0], 2)] = { 3: 0.3 };
    const e = buildEdit(c, d);
    expect(e).toEqual({ id: c.id, channels: [] });
    expect(changes(e)).toBe(0);
  });

  it('blue and 7: the main colour and the number only', () => {
    const c = car();
    const d = emptyDraft(c);
    d.colours[key(c.materials[0], 2)] = '#0000cc';
    d.number = 7;
    const e = buildEdit(c, d);
    expect(e.number).toBe(7);
    expect(e.channels).toHaveLength(1);
    expect(e.channels[0]).toMatchObject({ group: 10, at: 3, name: 'EXT SKIN DESIGN', slot: 2, finish: [] });
    expect(e.channels[0].rgb![2]).toBeCloseTo(0.6038, 3);
    expect(changes(e)).toBe(2);
  });

  it('finish values are clamped and only existing ones are sent', () => {
    const c = car();
    const d = emptyDraft(c);
    d.finish[key(c.materials[0], 2)] = { 4: 1.7, 5: 0.2 };
    expect(buildEdit(c, d).channels[0].finish).toEqual([[4, 1]]);
  });

  it('a car with no number: an empty field stays none', () => {
    const c = { ...car(), number: null };
    expect(buildEdit(c, emptyDraft(c)).number).toBeUndefined();
    expect(buildEdit(c, { ...emptyDraft(c), number: 0 }).number).toBeUndefined();
    expect(buildEdit(c, { ...emptyDraft(c), number: 12 }).number).toBe(12);
  });

  it('never edits a preset colour', () => {
    const c = car();
    const d = emptyDraft(c);
    d.colours[key(c.materials[1], 2)] = '#ff0000';
    expect(buildEdit(c, d).channels).toEqual([]);
  });
});
