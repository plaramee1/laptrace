import { describe, expect, it } from 'vitest';
import { cellText, cornerBalanceText, hintLine, lapPhrase, phasesIn, sessionTable, type LapBalance, type PhaseBalance } from './handling';

const ph = (corner: number, phase: PhaseBalance['phase'], from: number, ratio: number): PhaseBalance => ({
  corner, phase, from, to: from + 0.01, ratio,
  balance: ratio < 0.85 ? 'under' : ratio > 1.15 ? 'over' : 'neutral',
});
const lap = (...phases: PhaseBalance[]): LapBalance => ({ gain: 0.2, phases });

describe('handling balance', () => {
  const a = lap(ph(1, 'entry', 0.1, 1), ph(1, 'mid', 0.11, 0.72), ph(1, 'exit', 0.12, 1.31), ph(2, 'mid', 0.5, 1));
  const b = lap(ph(1, 'entry', 0.1, 1), ph(1, 'mid', 0.11, 0.95), ph(1, 'exit', 0.12, 1.05));

  it('picks the phases inside a corner zone', () => {
    expect(phasesIn(a, 90, 140, 1000).map((p) => p.phase)).toEqual(['entry', 'mid', 'exit']);
    expect(phasesIn(a, 400, 600, 1000).map((p) => p.corner)).toEqual([2]);
  });

  it('says what each lap did in a corner', () => {
    expect(lapPhrase(phasesIn(a, 90, 140, 1000))).toBe('pushing mid-corner (rotates 28 % less than the steering asks), loose on exit (rotates 31 % more than the steering asks)');
    expect(lapPhrase(phasesIn(b, 90, 140, 1000))).toBe('neutral');
    expect(cornerBalanceText(90, 140, 1000, a, b)).toBe('Balance: B neutral · A pushing mid-corner (rotates 28 % less than the steering asks), loose on exit (rotates 31 % more than the steering asks)');
    expect(cornerBalanceText(90, 140, 1000, a, undefined)).toBe('Balance: B not measured · A pushing mid-corner (rotates 28 % less than the steering asks), loose on exit (rotates 31 % more than the steering asks)');
    expect(cornerBalanceText(700, 800, 1000, a, b)).toBeNull();
    expect(cornerBalanceText(90, 140, 1000, undefined, undefined)).toBeNull();
  });

  it('counts a session corner by corner', () => {
    const t = sessionTable([a, b, a]);
    expect(t.map((r) => r.corner)).toEqual([1, 2]);
    expect(t[0].cells.mid).toEqual({ under: 2, over: 0, n: 3 });
    expect(cellText(t[0].cells.mid)).toBe('pushing 2/3');
    expect(cellText(t[0].cells.exit)).toBe('loose 2/3');
    expect(cellText(t[0].cells.entry)).toBe('neutral');
    expect(cellText(t[1].cells.entry)).toBe('');
  });

  it('writes a setup hint', () => {
    expect(hintLine({ phase: 'mid', balance: 'under', corners: [2, 5], share: 0.4, on_laps: 6, text: 'Softer front bar.' }, 10))
      .toBe('Pushing mid-corner — turns 2, 5, on 6 of 10 laps. Softer front bar.');
    expect(hintLine({ phase: 'exit', balance: 'over', corners: [3], share: 0.25, on_laps: 1, text: 'Less diff.' }, 1))
      .toBe('Loose on exit — turn 3, on 1 of 1 laps. Less diff.');
  });
});
