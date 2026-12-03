import { describe, expect, it } from 'vitest';
import { InputTrace, PRESETS, SectorTracker, WIDGETS, configQuery, fitTrack, parseConfig, rpmSegments, speedIn } from './overlay';

describe('parseConfig', () => {
  it('defaults to the full preset, bottom left', () => {
    const c = parseConfig('');
    expect(c.preset).toBe('full');
    expect(c.widgets).toEqual([...WIDGETS]);
    expect(c).toMatchObject({ pos: 'bl', scale: 1, bg: 0.55, hz: 30, units: 'kmh', trace: 6 });
  });
  it('reads a preset, then show/hide', () => {
    expect(parseConfig('?preset=minimal').widgets).toEqual(PRESETS.minimal.widgets);
    expect(parseConfig('preset=timing&hide=map').widgets).toEqual(['delta', 'times', 'sectors']);
    expect(parseConfig('show=map,gear,bogus').widgets).toEqual(['gear', 'map']);
  });
  it('clamps numbers and ignores junk', () => {
    const c = parseConfig('preset=nope&pos=middle&scale=9&bg=-1&hz=abc&units=mph&trace=1');
    expect(c).toMatchObject({ preset: 'full', pos: 'bl', scale: 3, bg: 0, hz: 30, units: 'mph', trace: 2 });
  });
});

describe('configQuery', () => {
  it('is empty for the defaults', () => {
    expect(configQuery(parseConfig(''))).toBe('');
  });
  it('round-trips through parseConfig', () => {
    for (const q of ['?preset=minimal', '?preset=timing&hide=map', '?show=gear%2Cmap', '?pos=tr&scale=1.5&bg=0&hz=15&units=mph&trace=10']) {
      const c = parseConfig(q);
      expect(parseConfig(configQuery(c))).toEqual(c);
    }
  });
  it('uses hide when only removing from the preset', () => {
    const c = parseConfig('');
    expect(configQuery({ ...c, widgets: c.widgets.filter((w) => w !== 'map') })).toBe('?hide=map');
  });
});

describe('rpmSegments', () => {
  it('lights a share of the bar and flags the shift point', () => {
    expect(rpmSegments(4000, 8000, 20).lit).toBe(10);
    expect(rpmSegments(7700, 8000, 20).shift).toBe(true);
    expect(rpmSegments(9999, 8000, 20).lit).toBe(20);
    expect(rpmSegments(4000, 0, 20).lit).toBe(10); // unknown max rpm → 8000
  });
  it('colours green, then yellow, then red', () => {
    const r = rpmSegments(0, 8000, 20);
    expect([r.colour(0), r.colour(12), r.colour(19)]).toEqual(['g', 'y', 'r']);
  });
});

describe('speedIn', () => {
  it('converts to mph', () => {
    expect(speedIn(160.9344, 'mph')).toBeCloseTo(100);
    expect(speedIn(100, 'kmh')).toBe(100);
  });
});

describe('InputTrace', () => {
  it('keeps the newest values, oldest first', () => {
    const t = new InputTrace(3);
    t.push(0.1, 0); t.push(0.2, 0); t.push(0.3, 0.5); t.push(2, -1);
    expect(t.length).toBe(3);
    expect([0, 1, 2].map((i) => t.at(i)[0])).toEqual([expect.closeTo(0.2), expect.closeTo(0.3), 1]);
    expect(t.at(2)[1]).toBe(0);
  });
});

describe('SectorTracker', () => {
  it('records sector times, the last lap and the session best', () => {
    const s = new SectorTracker();
    s.feed(0, 0, 0, 2);
    s.feed(1, 30000, 0, 2);
    s.feed(2, 31000, 0, 2);
    expect(s.state.current).toEqual([30000, 31000]);
    s.feed(0, 29000, 1, 2); // crossed the line
    expect(s.state.last).toEqual([30000, 31000, 29000]);
    expect(s.state.current).toEqual([]);
    s.feed(1, 29500, 1, 2);
    expect(s.state.best).toEqual([29500, 31000, 29000]);
    expect(s.sector).toBe(1);
    expect(s.seen).toBe(3);
  });
  it('ignores frames while not driving', () => {
    const s = new SectorTracker();
    s.feed(0, 0, 0, 3);
    s.feed(1, 30000, 0, 3);
    expect(s.state.best).toEqual([]);
  });
});

describe('fitTrack', () => {
  it('fits and centres, keeping +z down', () => {
    const P = fitTrack([[0, 0], [100, 50]], 220, 220, 10);
    expect(P(0, 0)).toEqual([10, 60]);
    expect(P(100, 50)).toEqual([210, 160]);
  });
});
