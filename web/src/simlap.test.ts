import { describe, expect, it } from 'vitest';
import type { Lap } from './api';
import { gripLine, gripText, lineText, SIM_ID, simLap, simWarning, type SimSummary } from './simlap';

const sim: SimSummary = {
  lap_ms: 107_618,
  line: 'lap',
  laps_used: 8,
  pb_ms: 111_261,
  this_lap_ms: 111_261,
  corners: [
    { n: 5, pos: 0.437, sim_kmh: 100, lap_kmh: 94, grip_use: 0.82 },
    { n: 6, pos: 0.493, sim_kmh: 142, lap_kmh: 141, grip_use: 1.04 },
  ],
};

const lapB = { id: 57, lap_number: 9, lap_ms: 111_261, track_length_m: 4522, sector_ms: [30_000, 40_000, 41_261], valid: true, personal_best: true, has_setup: true, source: 'player' } as unknown as Lap;

describe('simulated lap', () => {
  it('says the grip used the way the coach would', () => {
    expect(gripText(0.82)).toBe('82%');
    expect(gripText(1.07)).toBe('at the limit');
    expect(gripLine(sim.corners[0])).toBe('Turn 5: you use 82% of the grip');
    expect(gripLine(sim.corners[1])).toBe('Turn 6: you use all the grip');
  });

  it('stands in as lap A with the sim time', () => {
    const a = simLap(lapB, sim);
    expect(a.id).toBe(SIM_ID);
    expect(a.lap_ms).toBe(107_618);
    expect(a.sector_ms).toEqual([]);
    expect(a.track_length_m).toBe(4522);
  });

  it('names the line it ran on', () => {
    expect(lineText(sim)).toBe("on your best lap's line, from 8 valid laps");
    expect(lineText({ ...sim, line: 'ai', laps_used: 1 })).toBe('on the AI line, from 1 valid lap');
  });

  it('flags a sim more than 5% under the PB', () => {
    expect(simWarning(sim)).toBeNull(); // 3.3% under
    expect(simWarning({ ...sim, pb_ms: null })).toBeNull();
    const w = simWarning({ ...sim, lap_ms: 102_063 });
    expect(w).toContain('8.3% faster than your best lap');
    expect(w).toContain('With 8 valid laps');
  });
});
