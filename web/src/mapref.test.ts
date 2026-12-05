import { describe, expect, it } from 'vitest';
import { LiveOutline, comboKey, type MapSnap, type Pt } from './mapref';
import { CROFT_X, CROFT_Z } from './mapref.fixture';

const RALLY: MapSnap = { game: 'rally', statics: { track: 'Greece Loutraki - Aghii Theodori', track_config: '', car: 'Hyundai i20N Rally2' }, ref_lap_id: 108 };
const croft = (ref: number | null): MapSnap => ({ game: 'ac', statics: { track: 'zw_croft', track_config: 'full', car: 'ks_bmw_m4' }, ref_lap_id: ref });
const LOUTRAKI = { x: [-2580, -2000, -1000, 0, 1000, 2400], z: [283, 400, 800, 1200, 1800, 2380] };
const croftPts: Pt[] = CROFT_X.map((x, i) => [x, CROFT_Z[i]]);
const flush = () => new Promise((r) => setTimeout(r, 0));

function outline() {
  const asked: number[] = [];
  const ol = new LiveOutline(async (id) => { asked.push(id); return id === 108 ? LOUTRAKI : { x: CROFT_X, z: CROFT_Z }; });
  return { ol, asked };
}

describe('live map outline', () => {
  it('keys the combo by game, track, layout and car', () => {
    expect(comboKey(croft(null))).toBe('ac|zw_croft|full|ks_bmw_m4');
    expect(comboKey({ ref_lap_id: null, statics: null })).toBe('');
  });

  it('drops the rally stage when Croft starts with no reference, then draws the Croft trail', async () => {
    const { ol } = outline();
    ol.update(RALLY, [-2580, 283]);
    await flush();
    expect(ol.outlineId).toBe(108);

    // Croft loaded, the server still on the rally reference for a moment.
    ol.update({ ...croft(null), ref_lap_id: 108 }, null);
    await flush();
    expect(ol.outlineId).toBe(108); // ...a stale reference id is loaded again for this combo
    ol.update(croft(null), null);
    expect(ol.outlineId).toBeNull();
    expect(ol.line()).toEqual([]);

    for (const p of croftPts) ol.update(croft(null), p);
    const line = ol.line();
    expect(line.length).toBeGreaterThan(150);
    const xs = line.map((p) => p[0]), zs = line.map((p) => p[1]);
    expect(Math.min(...xs)).toBeGreaterThan(-650);
    expect(Math.max(...xs)).toBeLessThan(250);
    expect(Math.min(...zs)).toBeGreaterThan(-340);
    expect(Math.max(...zs)).toBeLessThan(500);
  });

  it('a new combo clears the outline even when no null reference comes in between', async () => {
    const { ol, asked } = outline();
    ol.update(RALLY, null);
    await flush();
    ol.update(croft(110), null);
    expect(ol.outlineId).toBeNull();
    await flush();
    expect(asked).toEqual([108, 110]);
    expect(ol.outlineId).toBe(110);
    expect(ol.line().length).toBe(Math.ceil(CROFT_X.length / 3));
  });

  it('ignores a load that finishes after the reference changed', async () => {
    let release!: () => void;
    const slow = new Promise<void>((r) => { release = r; });
    const ol = new LiveOutline(async (id) => { if (id === 108) await slow; return id === 108 ? LOUTRAKI : { x: CROFT_X, z: CROFT_Z }; });
    ol.update(RALLY, null);
    ol.update(croft(null), [1, 1]);
    release();
    await flush();
    expect(ol.outlineId).toBeNull();
    expect(ol.line()).toEqual([[1, 1]]);
  });

  it('builds the trail only while there is no outline, skipping the origin and steps under 5 m', () => {
    const { ol } = outline();
    ol.update(croft(null), [0, 0]);
    ol.update(croft(null), [10, 10]);
    ol.update(croft(null), [12, 11]);
    ol.update(croft(null), [20, 10]);
    expect(ol.line()).toEqual([[10, 10], [20, 10]]);
  });
});
