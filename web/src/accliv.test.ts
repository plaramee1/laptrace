import { describe, expect, it } from 'vitest';
import { accUpload, carFields, clampInt, installMeta, loadAccProject, material, MATERIAL_TYPES, newAccLayer, newAccProject, sheetLayers, STICKER_FINISH } from './accliv';

describe('ACC livery model', () => {
  it('starts from the values of a custom car ACC wrote', () => {
    const f = carFields(newAccProject(35));
    expect(f).toMatchObject({ carModelType: 35, skinTemplateKey: 100, skinColor1Id: 341, skinColor2Id: 1, skinColor3Id: 243, rimColor1Id: 1, rimColor2Id: 340, rimMaterialType1: 2, rimMaterialType2: 1, useEnduranceKit: 1 });
  });

  it('keeps car fields whole numbers in range', () => {
    const p = newAccProject(1);
    p.car.raceNumber = 12.6;
    p.car.skinMaterialType1 = 9;
    p.car.skinColor2Id = -4;
    p.car.teamName = 'x'.repeat(100);
    const f = carFields(p);
    expect(f.raceNumber).toBe(13);
    expect(f.skinMaterialType1).toBe(6);
    expect(f.skinColor2Id).toBe(0);
    expect(String(f.teamName).length).toBe(64);
    expect(clampInt('abc', 0, 9, 3)).toBe(3);
  });

  it('material files carry the four sticker parameters', () => {
    for (const k of Object.keys(STICKER_FINISH) as Array<keyof typeof STICKER_FINISH>) {
      expect(Object.keys(material(k)).sort()).toEqual(['baseRoughness', 'clearCoat', 'clearCoatRoughness', 'metallic']);
    }
    expect(material('matte').clearCoat).toBe(0);
    expect(MATERIAL_TYPES.map(([id]) => id)).toEqual([0, 1, 2, 3, 4, 5, 6]);
  });

  it('puts layers on the right picture', () => {
    const p = newAccProject(1);
    p.layers = [newAccLayer('stripe', 7), newAccLayer('text', 7), newAccLayer('plate', 7), { ...newAccLayer('rect', 7), visible: false }];
    expect(sheetLayers(p, 'decals').map((l) => l.kind)).toEqual(['rect', 'number']);
    expect(sheetLayers(p, 'sponsors').map((l) => l.kind)).toEqual(['text']);
    expect(p.layers[0].w).toBe(1);
    expect(p.layers[2].text).toBe('7');
  });

  it('installs as new unless asked to update our own livery', () => {
    const p = { ...newAccProject(1), livery: 'lt_mine' };
    expect(installMeta(p, false).update).toBeNull();
    expect(installMeta(p, true).update).toBe('lt_mine');
    expect((installMeta(p, true).project as { livery?: string }).livery).toBeUndefined();
    expect(installMeta(newAccProject(1), true).update).toBeNull();
  });

  it('encodes the upload as accliv.rs reads it', () => {
    const b = accUpload({ name: 'A' }, new Uint8Array([1, 2]), new Uint8Array([3]));
    expect(new TextDecoder().decode(b.slice(0, 4))).toBe('ACL1');
    const dv = new DataView(b.buffer);
    const n = dv.getUint32(4, true);
    expect(JSON.parse(new TextDecoder().decode(b.slice(8, 8 + n)))).toEqual({ name: 'A' });
    expect(dv.getUint32(8 + n, true)).toBe(2);
    expect([...b.slice(12 + n, 14 + n)]).toEqual([1, 2]);
    expect(dv.getUint32(14 + n, true)).toBe(1);
    expect(b[18 + n]).toBe(3);
    expect(b.length).toBe(19 + n);
  });

  it('reads back only a project of this car', () => {
    const p = newAccProject(35);
    p.car.raceNumber = 44;
    const t = JSON.stringify(p);
    expect(loadAccProject(t, 35)?.car.raceNumber).toBe(44);
    expect(loadAccProject(t, 1)).toBeNull();
    expect(loadAccProject('nope', 35)).toBeNull();
    // an older project missing a new field gets the default
    const old = JSON.parse(t);
    delete old.car.rimColor2Id;
    expect(loadAccProject(JSON.stringify(old), 35)?.car.rimColor2Id).toBe(340);
  });
});
