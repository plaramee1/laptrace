import { describe, expect, it } from 'vitest';
import { fmtChange, lapRange, setLabel, waitingNote, type StintPressure } from './pressure';

describe('pressure coach labels', () => {
  it('formats a cold change with a real minus sign', () => {
    expect(fmtChange(-0.4)).toBe('−0.4');
    expect(fmtChange(0.3)).toBe('+0.3');
    expect(setLabel(-0.4)).toBe('set −0.4');
    expect(setLabel(null)).toBe('ok');
  });
  it('names the laps averaged by their place in the session', () => {
    expect(lapRange([12, 13, 14], [10, 11, 12, 13, 14])).toBe('laps 3–5');
    expect(lapRange([11], [10, 11])).toBe('lap 2');
    expect(lapRange([99], [10, 11])).toBe('');
  });
  it('says why there is no advice', () => {
    const p: StintPressure = { game: 'ac', car: 'x', window: { lo: 27, hi: 28 }, stint_laps: 2, with_psi: 0, advice: null };
    expect(waitingNote(p)).toMatch(/No tyre pressures/);
    expect(waitingNote({ ...p, with_psi: 2 })).toMatch(/settled laps/);
  });
});
