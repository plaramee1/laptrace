import { describe, expect, it } from 'vitest';
import { fmtDist, shownSplits, splitLabel, stripHtml, withRallyDelta, type RallyLive } from './rallylive';

const live = (over: Partial<RallyLive> = {}): RallyLive => ({
  dist_m: 2_300, to_go_m: 7_908, stage_m: 10_208, finish_estimated: false,
  delta_ms: -420, ref_ms: 569_967, ref_id: 108, ref_car: 'Hyundai i20N Rally2', other_car: false,
  splits: Array.from({ length: 10 }, (_, i) => ({ at_m: (i + 1) * 1020.8, ms: i < 2 ? (i + 1) * 57_000 : null, delta_ms: i < 2 ? [-300, 250][i] : null, tone: i === 0 ? 'purple' : i === 1 ? 'yellow' : '' })) as RallyLive['splits'],
  next: 2,
  ...over,
});

describe('rally live strip', () => {
  it('uses the stage best for delta, best and predicted', () => {
    const s = withRallyDelta({ delta_ms: 99, ref_lap_ms: 1, predicted_ms: 2, rally: live() });
    expect([s.delta_ms, s.ref_lap_ms, s.predicted_ms]).toEqual([-420, 569_967, 569_547]);
    const none = { delta_ms: 99, ref_lap_ms: 1, predicted_ms: 2, rally: live({ ref_ms: null, delta_ms: null }) };
    expect(withRallyDelta(none)).toBe(none);
  });

  it('formats distances and labels', () => {
    expect([fmtDist(7908), fmtDist(850.4)]).toEqual(['7.91 km', '850 m']);
    const r = live();
    expect([splitLabel(r, 0), splitLabel(r, 9)]).toEqual(['1.0 km', 'Finish']);
  });

  it('shows the last passed splits and the next when they do not all fit', () => {
    expect(shownSplits(live(), 10)).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    expect(shownSplits(live(), 4)).toEqual([0, 1, 2, 3]);
    expect(shownSplits(live({ next: 6 }), 4)).toEqual([3, 4, 5, 6]);
    expect(shownSplits(live({ next: 10 }), 4)).toEqual([6, 7, 8, 9]);
  });

  it('colours the splits and marks the next one', () => {
    const html = stripHtml(live(), 4);
    expect(html).toContain('7.91 km');
    expect(html).toContain('rl-split purple');
    expect(html).toContain('−0.300');
    expect(html).toContain('rl-split yellow');
    expect(html).toContain('rl-next');
    expect(html).toContain('vs best 9:29.967');
    expect(stripHtml(live({ other_car: true, ref_car: 'Škoda <Fabia>' }))).toContain('(Škoda &lt;Fabia&gt;)');
    expect(stripHtml(live({ ref_ms: null, finish_estimated: true }))).toContain('~7.91 km');
  });
});
