import { describe, expect, it } from 'vitest';
import { CHIP_ROWS, applyChip, callKind, chipOn, parseCall, renderCall } from './pacecall';

describe('pace-note calls (#344)', () => {
  it('renders every word of the vocabulary in the house order', () => {
    expect(renderCall(parseCall("keep in don't cut double caution tightens left 4 long over crest narrows, 100")))
      .toBe("double caution left 4 long tightens over crest don't cut keep in narrows, 100");
    expect(renderCall(parseCall('4 left'))).toBe('left 4');
    expect(renderCall(parseCall('Hairpin right, into'))).toBe('hairpin right into');
    expect(renderCall(parseCall('jump, 200'))).toBe('jump, 200');
    expect(renderCall(parseCall('right 3 do not cut keep outside opens'))).toBe("right 3 opens don't cut keep out");
  });
  it('keeps generated calls as they are', () => {
    for (const t of ['left 4 long, 100', 'caution right 3 tightens over crest into', 'hairpin left into', 'crest, 150', 'jump', 'left 5 over jump, 70', 'finish'])
      expect(renderCall(parseCall(t))).toBe(t);
  });
  it('knows the kind', () => {
    expect(callKind(parseCall('left 4'))).toBe('corner');
    expect(callKind(parseCall('hairpin'))).toBe('corner');
    expect(callKind(parseCall('crest, 100'))).toBe('crest');
    expect(callKind(parseCall('caution jump'))).toBe('jump');
    expect(callKind(parseCall('caution bump'))).toBe('note');
  });
  it('chips add and take out words, one of each pair', () => {
    let t = '';
    for (const id of ['left', 'sev4', 'long', 'caution', "don't cut", 'd100']) t = applyChip(t, id);
    expect(t).toBe("caution left 4 long don't cut, 100");
    expect(applyChip(t, 'double caution')).toBe("double caution left 4 long don't cut, 100");
    expect(applyChip(t, 'right')).toBe("caution right 4 long don't cut, 100");
    expect(applyChip(t, 'sev2')).toBe("caution left 2 long don't cut, 100");
    expect(applyChip(t, 'into')).toBe("caution left 4 long don't cut into");
    expect(applyChip(applyChip(t, 'into'), 'd50')).toBe("caution left 4 long don't cut, 50");
    expect(applyChip(t, 'long')).toBe("caution left 4 don't cut, 100");
    expect(applyChip(applyChip(t, 'keep in'), 'keep out')).toBe("caution left 4 long don't cut keep out, 100");
    expect(applyChip(applyChip(t, 'tightens'), 'opens')).toBe("caution left 4 long opens don't cut, 100");
    expect(applyChip(t, 'crest')).toBe("caution left 4 long over crest don't cut, 100");
    expect(applyChip(applyChip(t, 'crest'), 'jump')).toBe("caution left 4 long over jump don't cut, 100");
    expect(applyChip('', 'jump')).toBe('jump');
    expect(applyChip('left 2', 'hairpin')).toBe('hairpin left');
  });
  it('shows which chips are on', () => {
    const c = parseCall("double caution right 3 keep out into");
    const on = CHIP_ROWS.flat().filter((ch) => chipOn(c, ch.id)).map((ch) => ch.id);
    expect(on).toEqual(['right', 'sev3', 'double caution', 'keep out', 'into']);
  });
});
