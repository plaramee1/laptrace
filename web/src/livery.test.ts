import { describe, expect, it } from 'vitest';
import {
  bandAt, bounds, drag, grab, handles, History, inside, layerLabel, loadProject, newLayer, newProject, onTop, paintParts, parseMesh, pick,
  projKey, prune, restore, rgb, skinId, snapshot, stripeAt, toLocal, uploadBytes, uvEdges, wrapUv, orient, type Layer,
} from './liverymodel';

const near = (a: number, b: number, e = 1e-6) => expect(Math.abs(a - b)).toBeLessThan(e);

/** The bytes livery.rs mesh_bytes writes, for `meshes`. */
function lvm(names: string[], meshes: { t: number; pos: number[]; uv: number[]; idx: number[] }[]): ArrayBuffer {
  const out: number[] = [];
  const u32 = (v: number) => out.push(v & 255, (v >> 8) & 255, (v >> 16) & 255, (v >>> 24) & 255);
  const f32 = (v: number) => out.push(...new Uint8Array(new Float32Array([v]).buffer));
  'LVM1'.split('').forEach((c) => out.push(c.charCodeAt(0)));
  u32(names.length);
  for (const n of names) { u32(n.length); n.split('').forEach((c) => out.push(c.charCodeAt(0))); }
  u32(meshes.length);
  for (const m of meshes) {
    const nv = m.pos.length / 3;
    u32(m.t); u32(nv); u32(m.idx.length);
    m.pos.forEach(f32);
    for (let i = 0; i < nv; i++) { f32(0); f32(1); f32(0); }
    m.uv.forEach(f32);
    m.idx.forEach((i) => out.push(i & 255, i >> 8));
    if (m.idx.length % 2) out.push(0, 0);
  }
  return new Uint8Array(out).buffer;
}

describe('mesh', () => {
  const buf = lvm(['Rim.dds', 'Skin_00.dds'], [
    { t: 1, pos: [0, 0, 0, 1, 0, 0, 1, 1, 0], uv: [0, 0, 0.5, 0, 0.5, 0.5], idx: [0, 1, 2] },
    { t: 0, pos: [2, 0, 0, 3, 0, 0, 3, -1, 2], uv: [0, 0, 1, 0, 1, 1], idx: [0, 1, 2] },
    { t: 2, pos: [0, 0, 0, 0, 0, 0, 0, 0, 0], uv: [0, 0, 0, 0, 0, 0], idx: [0, 1, 2] },
  ]);
  const parts = parseMesh(buf);
  it('reads parts and their textures', () => {
    expect(parts.map((p) => p.texture)).toEqual(['Skin_00.dds', 'Rim.dds', null]);
    expect(Array.from(parts[0].uv)).toEqual([0, 0, 0.5, 0, 0.5, 0.5]);
    expect(Array.from(parts[1].idx)).toEqual([0, 1, 2]);
    expect(parts[0].nrm[1]).toBe(1);
  });
  it('finds the paint whatever its case, and the extent', () => {
    expect(paintParts(parts, 'skin_00.DDS')).toHaveLength(1);
    expect(bounds(parts)).toEqual([[0, 3], [-1, 1], [0, 2]]);
  });
  it('lists each UV edge once', () => {
    const tri = parseMesh(lvm(['a'], [{ t: 0, pos: [0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0], uv: [0, 0, 1, 0, 1, 1, 0, 1], idx: [0, 1, 2, 0, 2, 3] }]));
    expect(uvEdges(tri).length / 4).toBe(5); // a quad as two triangles: 4 sides and the diagonal
  });
  it('shifts each mesh\'s UVs into 0..1 by whole units', () => {
    const [m] = parseMesh(lvm(['a'], [{ t: 0, pos: [0, 0, 0, 1, 0, 0, 1, 1, 0], uv: [0.25, -0.75, 0.5, -0.5, 1.25, -0.25], idx: [0, 1, 2] }]));
    expect(Array.from(m.uv)).toEqual([0.25, 0.25, 0.5, 0.5, 1.25, 0.75]);
    expect(Array.from(wrapUv(new Float32Array([2.5, 3.5])))).toEqual([0.5, 0.5]);
  });
  it('refuses other bytes', () => expect(() => parseMesh(new Uint8Array([1, 2, 3, 4]).buffer)).toThrow());
});

describe('decals', () => {
  const box: Layer = { ...newLayer('rect'), x: 0.5, y: 0.5, w: 0.2, h: 0.1, rot: 0 };
  it('hit tests in the layer frame, rotated', () => {
    expect(inside(box, { x: 0.59, y: 0.5 })).toBe(true);
    expect(inside(box, { x: 0.5, y: 0.59 })).toBe(false);
    const r = { ...box, rot: 90 };
    expect(inside(r, { x: 0.5, y: 0.59 })).toBe(true);
    expect(inside(r, { x: 0.59, y: 0.5 })).toBe(false);
    const q = toLocal(r, { x: 0.5, y: 0.6 });
    near(q.x, 0.1);
    near(q.y, 0);
  });
  it('circles are round, projected layers are not picked', () => {
    const c = { ...newLayer('circle'), x: 0.5, y: 0.5, w: 0.2, h: 0.2 };
    expect(inside(c, { x: 0.59, y: 0.59 })).toBe(false);
    expect(inside(c, { x: 0.57, y: 0.57 })).toBe(true);
    expect(inside(newLayer('stripes'), { x: 0.5, y: 0.5 })).toBe(false);
  });
  it('picks the topmost visible decal', () => {
    const a = { ...box, id: 'a' }, b = { ...box, id: 'b', w: 0.05 }, hidden = { ...box, id: 'h', visible: false };
    expect(pick([a, b, hidden], { x: 0.5, y: 0.5 })?.id).toBe('b');
    expect(pick([a, b], { x: 0.58, y: 0.5 })?.id).toBe('a');
    expect(pick([a, b], { x: 0.9, y: 0.9 })).toBeUndefined();
  });
  it('grabs corners to scale, the knob to rotate, the body to move', () => {
    const h = handles(box, 1, 0.04);
    expect(h.corners[2]).toEqual({ x: 0.6, y: 0.55 });
    near(h.rotate.y, 0.41);
    expect(grab(box, { x: 0.6, y: 0.55 })).toBe('scale');
    expect(grab(box, { x: 0.5, y: 0.45 - 0.0375 })).toBe('rotate');
    expect(grab(box, { x: 0.52, y: 0.5 })).toBe('move');
    expect(grab(box, { x: 0.9, y: 0.9 })).toBeNull();
  });
  it('drags: move, scale keeping the ratio, rotate with a 15° snap', () => {
    const m = drag(box, 'move', { x: 0.5, y: 0.5 }, { x: 0.6, y: 0.4 });
    near(m.x, 0.6);
    near(m.y, 0.4);
    const s = drag(box, 'scale', { x: 0.6, y: 0.55 }, { x: 0.7, y: 0.6 });
    near(s.w, 0.4);
    near(s.h, 0.2);
    const free = drag(box, 'scale', { x: 0.6, y: 0.55 }, { x: 0.7, y: 0.55 }, 1, false);
    near(free.w, 0.4);
    near(free.h, 0.1);
    // knob straight to the right of the centre: a quarter turn
    expect(drag(box, 'rotate', { x: 0.5, y: 0.4 }, { x: 0.8, y: 0.501 }).rot).toBe(90);
    expect(drag(box, 'rotate', { x: 0.5, y: 0.4 }, { x: 0.5, y: 0.2 }).rot).toBe(0);
  });
  it('rotates in pixels on a non-square texture', () => {
    const r = { ...box, rot: 90 };
    // texture twice as wide as tall: a 0.2-wide box turned upright covers 0.4 of the height
    expect(inside(r, { x: 0.5, y: 0.69 }, 2)).toBe(true);
    expect(inside(r, { x: 0.5, y: 0.71 }, 2)).toBe(false);
  });
});

describe('placing on the car', () => {
  // a door facing +x: corner, a point above it, a point towards the front (+z)
  const door: [[number, number, number], [number, number, number], [number, number, number]] = [[1, 0, 0], [1, 1, 0], [1, 0, 1]];
  it('stands a decal upright and mirrors it where the island is mirrored', () => {
    // up on the car is up in the texture; the front is to the right in the texture,
    // but to the left of someone looking at this side: mirrored
    expect(orient(door, [{ x: 0.5, y: 0.5 }, { x: 0.5, y: 0.4 }, { x: 0.6, y: 0.5 }])).toEqual({ rot: 0, flip: true });
    expect(orient(door, [{ x: 0.5, y: 0.5 }, { x: 0.5, y: 0.4 }, { x: 0.4, y: 0.5 }])).toEqual({ rot: 0, flip: false });
  });
  it('turns it with an island laid on its side', () => {
    expect(orient(door, [{ x: 0.5, y: 0.5 }, { x: 0.6, y: 0.5 }, { x: 0.5, y: 0.4 }])?.rot).toBe(90);
    expect(orient(door, [{ x: 0.5, y: 0.5 }, { x: 0.4, y: 0.5 }, { x: 0.5, y: 0.6 }])?.rot).toBe(-90);
  });
  it('on the bonnet, up is towards the windscreen', () => {
    const hood: [[number, number, number], [number, number, number], [number, number, number]] = [[0, 1, 1], [0, 1, 0], [1, 1, 1]];
    // the rear (-z) is up in the texture
    expect(orient(hood, [{ x: 0.5, y: 0.5 }, { x: 0.5, y: 0.3 }, { x: 0.6, y: 0.5 }])?.rot).toBe(0);
  });
  it('gives up on a flat triangle', () => expect(orient([[0, 0, 0], [1, 0, 0], [2, 0, 0]], [{ x: 0, y: 0 }, { x: 1, y: 0 }, { x: 0, y: 1 }])).toBeNull());
});

describe('stripes and bands', () => {
  const s = { ...newLayer('stripes'), count: 2, width: 0.2, gap: 0.1, offset: 0 };
  it('lays out stripes across the car', () => {
    // total 0.5 m: stripes at -0.25..-0.05 and 0.05..0.25
    expect(stripeAt(s, -0.15)).toBe(1);
    expect(stripeAt(s, 0)).toBe(0);
    expect(stripeAt(s, 0.15)).toBe(1);
    expect(stripeAt(s, 0.3)).toBe(0);
    expect(stripeAt({ ...s, offset: 0.3 }, 0.45)).toBe(1);
    expect(stripeAt({ ...s, count: 1 }, 0)).toBe(1);
  });
  it('keeps stripes off the sides, bands on them', () => {
    expect(onTop(0)).toBe(true);
    expect(onTop(0.9)).toBe(false);
    const b = { ...newLayer('band'), y0: 0.3, y1: 0.5, side: 0 };
    expect(bandAt(b, 0.4, 1)).toBe(1);
    expect(bandAt(b, 0.4, -1)).toBe(1);
    expect(bandAt(b, 0.4, 0)).toBe(0);
    expect(bandAt(b, 0.6, 1)).toBe(0);
    expect(bandAt({ ...b, side: 1 }, 0.4, -1)).toBe(0);
  });
  it('re-renders a projected layer only when its look changes', () => {
    expect(projKey(s)).toBe(projKey({ ...s, x: 0.9, opacity: 0.5 }));
    expect(projKey(s)).not.toBe(projKey({ ...s, width: 0.3 }));
  });
});

describe('undo and storage', () => {
  it('undoes and redoes, and a new change drops the redo', () => {
    const h = new History('a');
    h.push('b');
    h.push('c');
    h.push('c');
    expect(h.undo()).toBe('b');
    expect(h.undo()).toBe('a');
    expect(h.undo()).toBeNull();
    expect(h.redo()).toBe('b');
    h.push('d');
    expect(h.canRedo).toBe(false);
    expect(h.undo()).toBe('b');
  });
  it('keeps at most max steps', () => {
    const h = new History('0', 3);
    for (let i = 1; i <= 10; i++) h.push(`${i}`);
    expect([h.undo(), h.undo(), h.undo(), h.undo()]).toEqual(['9', '8', '7', null]);
  });
  it('snapshots leave the pictures aside', () => {
    const p = { ...newProject('car', 'Skin_00.dds', '00_official'), images: { i1: 'data:big' } };
    const s = snapshot(p);
    expect(s).not.toContain('data:big');
    expect(restore(p, s).images).toEqual({ i1: 'data:big' });
  });
  it('reads back only a project of this car', () => {
    const p = newProject('car', 'Skin_00.dds', '00_official');
    p.layers.push(newLayer('number'));
    const text = JSON.stringify(p);
    expect(loadProject(text, 'car')?.layers).toHaveLength(1);
    expect(loadProject(text, 'other')).toBeNull();
    expect(loadProject('{bad', 'car')).toBeNull();
    expect(loadProject(null, 'car')).toBeNull();
  });
  it('drops pictures no layer uses', () => {
    const p = { ...newProject('car', 't', 'b'), images: { a: 'x', b: 'y' }, layers: [{ ...newLayer('image'), img: 'b' }] };
    expect(Object.keys(prune(p).images)).toEqual(['b']);
  });
});

describe('install', () => {
  it('packs the upload livery.rs reads', () => {
    const b = uploadBytes({ base: 's', texture: 't', name: 'n', number: '7', driver: '', team: '', country: '', project: null }, new Uint8Array([1, 2]), new Uint8Array([]), new Uint8Array([9]));
    expect(String.fromCharCode(...b.slice(0, 4))).toBe('LVI1');
    const d = new DataView(b.buffer);
    const jl = d.getUint32(4, true);
    expect(JSON.parse(new TextDecoder().decode(b.slice(8, 8 + jl))).number).toBe('7');
    let p = 8 + jl;
    expect(d.getUint32(p, true)).toBe(2);
    p += 6;
    expect(d.getUint32(p, true)).toBe(0);
    p += 4;
    expect(d.getUint32(p, true)).toBe(1);
    expect(b[p + 4]).toBe(9);
    expect(b.length).toBe(p + 5);
  });
  it('names the folder like the server', () => {
    expect(skinId('Blue #7')).toBe('lt_blue_7');
    expect(skinId('  Été — Racing!! ')).toBe('lt_t_racing');
    expect(skinId('###')).toBe('lt_livery');
  });
  it('colours and labels', () => {
    expect(rgb('#ff8000')).toEqual([1, 128 / 255, 0]);
    expect(layerLabel({ ...newLayer('number'), text: '23' })).toBe('Number “23”');
    expect(layerLabel({ ...newLayer('stripes'), count: 1 })).toBe('1 stripe');
  });
});
