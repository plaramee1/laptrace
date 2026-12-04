import { describe, expect, it } from 'vitest';
import { baseFillAt, baseFillKey, fontCss, fontOf, FONTS, patternAt, patternPlane, ramp } from './liveryfill';
import { layerLabel, loadProject, newLayer, newProject, restore, snapshot, type Fill, type Project } from './liverymodel';
import { decalExt } from './liverydecal';

const B: [number, number][] = [[-1, 1], [0, 1.2], [-2, 2]];

describe('fills', () => {
  it('ramps through 2 or 3 stops', () => {
    expect(ramp(['#000000', '#ffffff'], 0.5)[0]).toBeCloseTo(0.5);
    expect(ramp(['#ff0000', '#00ff00', '#0000ff'], 0.5)).toEqual([0, 1, 0]);
    expect(ramp(['#ff0000', '#00ff00', '#0000ff'], 2)).toEqual([0, 0, 1]);
  });

  it('patterns', () => {
    expect([patternAt('chequer', 0.5, 0.5), patternAt('chequer', 1.5, 0.5), patternAt('chequer', 1.5, 1.5)]).toEqual([0, 1, 0]);
    expect(patternAt('pinstripe', 0.01, 3)).toBe(1);
    expect(patternAt('pinstripe', 0.5, 3)).toBe(0);
    // a hexagon's centre is plain, the edge between two is a line
    expect(patternAt('hex', 0.5, Math.sqrt(3) / 2)).toBe(0);
    expect(patternAt('hex', 1.0, Math.sqrt(3) / 2)).toBe(1);
    for (let u = 0; u < 2; u += 0.13) for (let v = 0; v < 2; v += 0.17) {
      const c = patternAt('carbon', u, v);
      expect(c).toBeGreaterThanOrEqual(0);
      expect(c).toBeLessThanOrEqual(1);
    }
  });

  it('paints the base in the car’s space: front to back, bottom to top, radial, patterns on the facing plane', () => {
    const lin: Fill = { type: 'linear', colors: ['#ff0000', '#0000ff'], angle: 0, scale: 0.1 };
    expect(baseFillAt(lin, B, [0, 0.6, 2], [1, 0, 0])).toEqual([1, 0, 0]); // the nose (+z)
    expect(baseFillAt(lin, B, [0, 0.6, -2], [1, 0, 0])).toEqual([0, 0, 1]);
    const vert = { ...lin, angle: 90 };
    expect(baseFillAt(vert, B, [0, 0, 0], [1, 0, 0])[0]).toBeCloseTo(1);
    expect(baseFillAt(vert, B, [0, 1.2, 0], [1, 0, 0])[2]).toBeCloseTo(1);
    const rad: Fill = { ...lin, type: 'radial' };
    expect(baseFillAt(rad, B, [0, 0.6, 0], [1, 0, 0])).toEqual([1, 0, 0]);
    expect(baseFillAt(rad, B, [1, 0.6, 0], [1, 0, 0])).toEqual([0, 0, 1]);
    expect(patternPlane([1, 2, 3], [0.9, 0.1, 0.2])).toEqual([3, 2]); // a side: z along, y up
    expect(patternPlane([1, 2, 3], [0, 1, 0])).toEqual([1, 3]); // the bonnet
    const chk: Fill = { type: 'pattern', pattern: 'chequer', colors: ['#000000', '#ffffff'], angle: 0, scale: 0.1 };
    expect(baseFillAt(chk, B, [1, 0.05, 0.05], [1, 0, 0])).toEqual([0, 0, 0]);
    expect(baseFillAt(chk, B, [1, 0.05, 0.15], [1, 0, 0])).toEqual([1, 1, 1]);
    expect(baseFillKey(chk)).not.toBe(baseFillKey({ ...chk, scale: 0.2 }));
  });
});

describe('fonts and plates', () => {
  it('lists five OFL faces and falls back to Russo One', () => {
    expect(FONTS.map((f) => f.id)).toEqual(['russo', 'racing', 'audiowide', 'bebas', 'orbitron']);
    expect(fontOf('nope').id).toBe('russo');
    expect(fontCss('orbitron', 40.4)).toBe('800 40px "LaptraceLivery-orbitron", system-ui, sans-serif');
  });

  it('a number on a plate stays inside its box', () => {
    const n = { ...newLayer('number'), text: '23', outline: 0.1 };
    expect(decalExt(n)).toBeGreaterThan(1);
    expect(decalExt({ ...n, plate: 'endurance' })).toBe(1);
    expect(layerLabel({ ...n, plate: 'circle' })).toBe('Roundel “23”');
    expect(layerLabel({ ...newLayer('brush'), strokes: [{ c: '#fff', r: 0.1, h: 1, p: [] }] })).toBe('Brush · 1 stroke');
  });
});

describe('reopen', () => {
  it('keeps every phase-4 layer type through saving, undo and reopening', () => {
    const p: Project = {
      ...newProject('car', 'Skin_00.dds', '00_official'),
      baseFill: { type: 'linear', colors: ['#ffffff', '#1d4fd8', '#000000'], angle: 30, scale: 0.08 },
      layers: [
        { ...newLayer('rect'), fill: { type: 'pattern', pattern: 'hex', colors: ['#111111', '#eeeeee'], angle: 15, scale: 0.2 } },
        { ...newLayer('circle'), fill: { type: 'radial', colors: ['#ff0000', '#ffff00'], angle: 0, scale: 0.1 } },
        { ...newLayer('number'), text: '42', pair: 'readable', plate: 'endurance', plateColor: '#ffffff', classColor: '#f08a1c', font: 'bebas' },
        { ...newLayer('text'), text: 'TEAM', pair: 'mirror', font: 'racing' },
        { ...newLayer('brush'), sym: true, erase: false, size: 0.03, hard: 0.5, strokes: [{ c: '#00ff00', r: 0.03, h: 0.5, s: true, p: [0.1, 1, 0.2, 0, 1, 0] }, { c: '#000000', r: 0.01, h: 1, e: true, p: [0.1, 1, 0.2, 0, 1, 0] }] },
      ],
    };
    // what install sends as "project" and reopen reads back
    const back = loadProject(JSON.stringify(p), 'car')!;
    expect(back).toEqual(p);
    expect(restore(p, snapshot(p))).toEqual(p);
  });
});
