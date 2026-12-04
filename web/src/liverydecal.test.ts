import { describe, expect, it } from 'vitest';
import { anchorAt, applyBleed, bleedMap, bleedRadius, decalAt, decalFrame, decalKey, isDecal, mirrorFrame, projectDecalCpu, twinLayer } from './liverydecal';
import { FINISH_COLOR, finishLook, finishOf, inside, layerLabel, newLayer, newProject, uploadBytes, type Layer, type MeshPart } from './liverymodel';

/** A flat quad (two triangles) from its four car corners and their UVs. */
function quad(p: [number, number, number][], uv: [number, number][], n: [number, number, number]): MeshPart {
  return {
    texture: 'Skin_00.dds',
    pos: new Float32Array(p.flat()),
    nrm: new Float32Array([n, n, n, n].flat()),
    uv: new Float32Array(uv.flat()),
    idx: new Uint16Array([0, 1, 2, 0, 2, 3]),
  };
}

// A bonnet 1.2 m wide (x) and 1 m long (z) at y = 1, facing up, cut down the
// middle into two UV islands as the MX-5's is: the left half at u 0.1..0.4,
// the right half mirrored at u 0.9..0.6. Below it, a panel facing down that
// shares nothing with the decal.
const left = quad([[-0.6, 1, 0], [0, 1, 0], [0, 1, 1], [-0.6, 1, 1]], [[0.1, 0.1], [0.4, 0.1], [0.4, 0.6], [0.1, 0.6]], [0, 1, 0]);
const right = quad([[0, 1, 0], [0.6, 1, 0], [0.6, 1, 1], [0, 1, 1]], [[0.9, 0.1], [0.6, 0.1], [0.6, 0.6], [0.9, 0.6]], [0, 1, 0]);
const under = quad([[-0.6, 0.98, 0], [0.6, 0.98, 0], [0.6, 0.98, 1], [-0.6, 0.98, 1]], [[0.1, 0.7], [0.9, 0.7], [0.9, 0.95], [0.1, 0.95]], [0, -1, 0]);
const parts = [left, right, under];
const W = 200, H = 200;

/** Text across the seam: centred just left of it, 0.4 m wide (0.2 of the texture). */
const text = (): Layer => ({ ...newLayer('text'), x: 0.39, y: 0.35, w: 0.2, h: 0.05, rot: 0, outline: 0 });
/** The decal picture: red on its left half, blue on its right (to read the order of the letters). */
const halves = (s: number): [number, number, number, number] => (s < 0.5 ? [255, 0, 0, 255] : [0, 0, 255, 255]);
const texel = (img: Uint8ClampedArray, u: number, v: number) => Array.from(img.slice((Math.floor(v * H) * W + Math.floor(u * W)) * 4, (Math.floor(v * H) * W + Math.floor(u * W)) * 4 + 4));

describe('decals across a UV seam', () => {
  it('finds the triangle under a texture point', () => {
    expect(anchorAt(parts, 0.2, 0.3)?.part).toBe(left);
    expect(anchorAt(parts, 0.7, 0.3)?.part).toBe(right);
    expect(anchorAt(parts, 0.5, 0.3)).toBeNull();
    // off every island: the nearest within reach
    expect(anchorAt(parts, 0.42, 0.3, 0.2)?.part).toBe(left);
  });

  it('gives the decal a plane on the car', () => {
    const f = decalFrame(parts, text())!;
    // u 0.39 on the left island is x = -0.02 on the car
    expect(f.a[0]).toBeCloseTo(-0.02, 6);
    expect(f.a[1]).toBeCloseTo(1, 6);
    expect(f.a[2]).toBeCloseTo(0.5, 6);
    expect(f.n).toEqual([0, 1, 0]);
    // 0.3 of u is 0.6 m: 0.5 u per metre along x
    expect(f.mu[0]).toBeCloseTo(0.5, 6);
    expect(f.mv[2]).toBeCloseTo(0.5, 6);
  });

  it('paints "LAPTRACE" whole: the part past the seam lands on the other island', () => {
    const l = text();
    const f = decalFrame(parts, l)!;
    const img = projectDecalCpu(parts, f, l, W, H, halves);
    // the left island has the start (red) of the text
    expect(texel(img, 0.35, 0.35)).toEqual([255, 0, 0, 255]);
    // the right island, mirrored, has its end (blue): x = 0.1 m is u = 0.85
    expect(texel(img, 0.85, 0.35)).toEqual([0, 0, 255, 255]);
    // and only as far as its picture reaches (the box plus room for an outline, decalExt 1.2):
    // x = 0.22 m (u 0.79); u 0.75 is x = 0.3 m
    expect(texel(img, 0.75, 0.35)[3]).toBe(0);
    // the gap between the islands and the panel facing away get nothing
    expect(texel(img, 0.5, 0.35)[3]).toBe(0);
    for (let u = 0.1; u < 0.9; u += 0.01) expect(texel(img, u, 0.8)[3]).toBe(0);
    // how much of the right island it covers: 0.22 m of 0.6 m, along x
    let n = 0;
    for (let u = 0.6; u < 0.9; u += 0.0025) if (texel(img, u, 0.35)[3] > 0) n++;
    expect(n / 120).toBeGreaterThan(0.33);
    expect(n / 120).toBeLessThan(0.4);
  });

  it('reads the picture mirrored when the layer is', () => {
    const l = { ...text(), flip: true };
    const f = decalFrame(parts, l)!;
    expect(decalAt(f, l, 1, [-0.1, 1, 0.5], [0, 1, 0])!.s).toBeGreaterThan(0.5);
    expect(decalAt(f, { ...l, flip: false }, 1, [-0.1, 1, 0.5], [0, 1, 0])!.s).toBeLessThan(0.5);
  });

  it('has no plane where the texture has no paint', () => {
    expect(decalFrame(parts, { ...text(), x: 0.5, w: 0.01, h: 0.01 })).toBeNull();
  });

  it('which layers are decals, and what their pixels depend on', () => {
    expect(isDecal(newLayer('text'))).toBe(true);
    expect(isDecal(newLayer('stripes'))).toBe(false);
    expect(isDecal({ ...newLayer('image'), sheet: true })).toBe(false);
    const l = text();
    expect(decalKey(l, 4, 4)).not.toBe(decalKey({ ...l, x: 0.3 }, 4, 4));
    expect(decalKey(l, 4, 4)).toBe(decalKey({ ...l, opacity: 0.2 }, 4, 4));
  });
});

describe('seam bleed', () => {
  it('copies the nearest island texel a few texels out', () => {
    const map = bleedMap(new Uint8Array([0, 1, 1, 0, 0, 0]), 6, 1, 2);
    expect(Array.from(map)).toEqual([0, 1, 3, 2, 4, 2]);
    const px = new Uint8ClampedArray(6 * 4);
    px.set([10, 20, 30, 255], 4);
    px.set([40, 50, 60, 255], 8);
    applyBleed(px, map);
    expect(Array.from(px.slice(0, 4))).toEqual([10, 20, 30, 255]);
    expect(Array.from(px.slice(16, 20))).toEqual([40, 50, 60, 255]);
    expect(Array.from(px.slice(20, 24))).toEqual([0, 0, 0, 0]);
  });
});

describe('finish', () => {
  it('a layer as the base takes the project finish', () => {
    const p = { ...newProject('c', 't', 'b'), finish: 'matte' as const };
    expect(finishOf(newLayer('rect'), p)).toBe('matte');
    expect(finishOf({ ...newLayer('rect'), finish: 'metallic' }, p)).toBe('metallic');
    expect(FINISH_COLOR.matte).toBe('#00ff00');
    expect(newProject('c', 't', 'b').compress).toBe(true);
  });

  it('looks: matte rough, metallic metal, as base like before', () => {
    expect(finishLook(0, 0, 0)).toEqual([0.32, 0.05]);
    expect(finishLook(0, 255, 0)[0]).toBeCloseTo(0.85);
    expect(finishLook(0, 0, 255)[1]).toBeCloseTo(0.75);
    expect(finishLook(255, 0, 0)[0]).toBeCloseTo(0.16);
  });

  it('sends the finish mask as a fifth part (LVI2)', () => {
    const b = uploadBytes({ base: 's', texture: 't', name: 'n', number: '', driver: '', team: '', country: '', project: null, compress: false, replace: 'lt_x' }, new Uint8Array([1]), new Uint8Array([]), new Uint8Array([]), new Uint8Array([7, 7]));
    expect(String.fromCharCode(...b.slice(0, 4))).toBe('LVI2');
    const d = new DataView(b.buffer);
    const jl = d.getUint32(4, true);
    expect(JSON.parse(new TextDecoder().decode(b.slice(8, 8 + jl)))).toMatchObject({ compress: false, replace: 'lt_x' });
    expect(Array.from(b.slice(b.length - 6))).toEqual([2, 0, 0, 0, 7, 7]);
  });
});

describe('imported paint', () => {
  it('covers the texture but is never picked on the UV view', () => {
    const l = { ...newLayer('image'), sheet: true, x: 0.5, y: 0.5, w: 1, h: 1 };
    expect(inside(l, { x: 0.5, y: 0.5 })).toBe(false);
    expect(layerLabel(l)).toBe('Imported paint');
  });
});

describe('mirrored pairs (phase 4)', () => {
  // text on the left half of the bonnet, at x = -0.3 m (u 0.25), z = 0.5 m
  const l = (): Layer => ({ ...newLayer('text'), x: 0.25, y: 0.35, w: 0.1, h: 0.04, rot: 0, outline: 0 });

  it('mirrors the frame across the centre plane', () => {
    const f = decalFrame(parts, l())!;
    const m = mirrorFrame(f, 0);
    expect(m.a[0]).toBeCloseTo(0.3, 6);
    expect(m.a[2]).toBeCloseTo(f.a[2], 6);
    expect(m.mu[0]).toBeCloseTo(-f.mu[0], 6);
    expect(mirrorFrame(f, 0.1).a[0]).toBeCloseTo(0.5, 6);
  });

  it('readable keeps the text reading the same way; mirrored is its reflection', () => {
    const a = { ...l(), pair: 'readable' as const }, b = { ...l(), pair: 'mirror' as const };
    const f = decalFrame(parts, a)!;
    // the original: its start (s < 0.5) towards -x
    expect(decalAt(f, a, 1, [-0.33, 1, 0.5], [0, 1, 0])!.s).toBeLessThan(0.5);
    // the reflection of that point, on the right half
    expect(decalAt(mirrorFrame(f, 0), twinLayer(b), 1, [0.33, 1, 0.5], [0, 1, 0])!.s).toBeLessThan(0.5);
    expect(decalAt(mirrorFrame(f, 0), twinLayer(a), 1, [0.33, 1, 0.5], [0, 1, 0])!.s).toBeGreaterThan(0.5);
    expect(twinLayer({ ...a, flip: true }).flip).toBe(false);
  });

  it('paints the twin on the other island', () => {
    const a = { ...l(), pair: 'readable' as const };
    const f = decalFrame(parts, a)!;
    const twin = projectDecalCpu(parts, mirrorFrame(f, 0), twinLayer(a), W, H, halves);
    // x = +0.3 m is u 0.75 on the right (mirrored) island
    expect(texel(twin, 0.75, 0.35)[3]).toBe(255);
    expect(texel(twin, 0.25, 0.35)[3]).toBe(0);
    expect(decalKey(a, 4, 4)).not.toBe(decalKey({ ...a, pair: 'mirror' }, 4, 4));
  });

  it('bleeds far enough for the small mip levels', () => {
    expect(bleedRadius(2048, 2048)).toBe(32);
    expect(bleedRadius(4096, 2048)).toBe(64);
    expect(bleedRadius(256, 256)).toBe(8);
  });
});
