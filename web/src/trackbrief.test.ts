import { describe, expect, it } from 'vitest';
import { briefHash, characterLine, cornerLabel, dashLine, hardestItems, parseBriefHash, shouldShow, sourceLine, type Brief } from './trackbrief';

const brief = (o: Partial<Brief> = {}): Brief => ({
  game: 'ac', track: 'ks_vallelunga', layout: 'club_circuit', car: 'ks_mazda_mx5_cup',
  has_laps: false, source: 'ai', from: 'AI lap in this car (1:20.000)', ref_ms: 80_000,
  length_m: 1745, top_kmh: 171.4, flat: 0.42, heavy_stops: 1,
  corners: [
    { n: 1, apex: 0.1, dir: 'R', brake_m: 120, entry_kmh: 170, min_kmh: 70, heavy: true },
    { n: 2, apex: 0.4, dir: 'L', brake_m: 40, entry_kmh: 140, min_kmh: 105, heavy: false },
    { n: 3, apex: 0.7, dir: 'R', brake_m: null, entry_kmh: 150, min_kmh: 140, heavy: false },
  ],
  hardest: [1, 2],
  ...o,
});

describe('new-track brief', () => {
  it('shows only for a new combo with something to show', () => {
    expect(shouldShow(brief())).toBe(true);
    expect(shouldShow(brief({ has_laps: true }))).toBe(false);
    expect(shouldShow(brief({ source: '', corners: [] }))).toBe(false);
    expect(shouldShow(null)).toBe(false);
  });

  it('says what the track is like', () => {
    expect(characterLine(brief())).toBe('1.7 km · 3 corners · 1 heavy stop · top 171 km/h · 42 % flat out');
  });

  it('names the corners where time goes, with brake points and min speeds', () => {
    expect(hardestItems(brief())).toEqual([
      { label: 'T1', target: 'brake 120 m before, 70 km/h', drop: 100 },
      { label: 'T2', target: 'brake 40 m before, 105 km/h', drop: 35 },
    ]);
  });

  it('warns when the numbers come from the simulated lap', () => {
    expect(sourceLine(brief()).warn).toBe(false);
    expect(sourceLine(brief({ source: 'sim', from: 'Simulated lap, not an AI lap' })).warn).toBe(true);
    expect(dashLine(brief({ source: 'sim' }))).toBe('New track · 1.7 km · 1 heavy stop · watch T1, T2 · sim lap');
  });

  it('uses pace notes on a stage', () => {
    const b = brief({ source: 'stage', corners: [{ n: 1, apex: 0.2, dir: 'L', note: 'left 2 long', brake_m: null, entry_kmh: 120, min_kmh: 55, heavy: true }], hardest: [1] });
    expect(cornerLabel(b, b.corners[0])).toBe('#1 left 2 long');
    expect(dashLine(b)).toBe('New stage · 1.7 km · 1 heavy stop · watch #1');
  });

  it('links round trip', () => {
    const w = { game: 'evo', track: 'Kyalami', layout: '', car: 'Ferrari 296 GT3' };
    expect(parseBriefHash(briefHash(w))).toEqual(w);
    expect(parseBriefHash('#/brief/x')).toBeNull();
  });
});
