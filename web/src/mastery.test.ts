import { describe, expect, it } from 'vitest';
import { at, closest, consistencyText, evoCar, fmtGap, fmtPct, milestoneHref, milestoneWhere, nextText, progress, type Combo, type Milestone } from './mastery';

const combo = (p: Partial<Combo> = {}): Combo => ({
  game: 'evo', track: 'Kyalami', layout: 'GP', car: 'Ferrari 296 GT3', pb_ms: 111261, pb_lap_id: 57, valid_laps: 8, sim_ms: 106976, pct: 104.0055,
  level: 'club', next: { level: 'pro', target_ms: 111255, gap_ms: 6 }, consistency: { within: 3, of: 8 }, last_driven: 1, ...p,
});

const ms = (p: Partial<Milestone>): Milestone => ({ kind: 'pb', at: 1, title: 'New PB 1:51.261', detail: '0.746 s faster', game: 'evo', track: 'Kyalami', layout: 'GP', car: 'Ferrari 296 GT3', session_key: 53, ...p });

describe('mastery', () => {
  it('says how far the next level is', () => {
    expect(nextText(combo({ next: { level: 'pro', target_ms: 1, gap_ms: 310 } }), 3)).toBe('0.31 s to Pro');
    expect(nextText(combo(), 3)).toBe('0.01 s to Pro');
    expect(nextText(combo({ level: 'alien', next: null }), 3)).toBe('Top level');
    expect(nextText(combo({ valid_laps: 1, level: null, next: null, sim_ms: null }), 3)).toBe('2 more valid laps for a level');
    expect(nextText(combo({ valid_laps: 2, level: null, next: null, sim_ms: null }), 3)).toBe('1 more valid lap for a level');
    expect(nextText(combo({ level: null, next: null, sim_ms: null }), 3)).toBe('No simulated lap');
    expect(fmtGap(1)).toBe('0.01 s');
  });

  it('never rounds a percentage into another level', () => {
    expect(fmtPct(combo())).toBe('104.01%'); // Club, so not 104.00%
    expect(fmtPct(combo({ pct: 104, level: 'pro' }))).toBe('104.00%');
    expect(fmtPct(combo({ pct: 102, level: 'pro' }))).toBe('102.00%');
    expect(fmtPct(combo({ pct: 101.999, level: 'alien' }))).toBe('101.99%');
    expect(fmtPct(combo({ pct: 107.001, level: 'rookie' }))).toBe('107.01%');
    expect(fmtPct(combo({ pct: null }))).toBe('—');
  });

  it('ranks combos by the share of the lap still to find', () => {
    const long = combo({ car: 'long', sim_ms: 400000, next: { level: 'pro', target_ms: 1, gap_ms: 800 } });
    const short = combo({ car: 'short', sim_ms: 50000, next: { level: 'pro', target_ms: 1, gap_ms: 500 } });
    const top = combo({ level: 'alien', next: null });
    const none = combo({ level: null, next: null, sim_ms: null });
    expect(closest([short, top, none, long]).map((c) => c.car)).toEqual(['long', 'short']);
    expect(closest([short, long], 1)).toHaveLength(1);
  });

  it('fills the bar through a level', () => {
    expect(progress(combo({ pct: 105.5 }))).toBeCloseTo(0.5);
    expect(progress(combo({ pct: 103, level: 'pro' }))).toBeCloseTo(0.5);
    expect(progress(combo({ pct: 130, level: 'rookie' }))).toBe(0);
    expect(progress(combo({ level: 'alien', next: null }))).toBe(1);
    expect(progress(combo({ level: null, next: null, pct: null }))).toBe(0);
  });

  it('finds a track\'s and an EVO car\'s combos', () => {
    const list = [combo(), combo({ car: 'BMW M4 GT3 Evo' }), combo({ game: 'ac', car: 'BMW M4 GT3 Evo' }), combo({ layout: 'Short' })];
    expect(at(list, { game: 'evo', track: 'Kyalami', layout: 'GP' })).toHaveLength(2);
    expect(evoCar(list, 'BMW M4 GT3 EVO')).toHaveLength(1);
    expect(evoCar(list, 'BMW M4 GT3')).toHaveLength(1);
    expect(evoCar(list, 'BMW M2')).toHaveLength(0);
    expect(evoCar(list, '')).toHaveLength(0);
  });

  it('describes and links milestones', () => {
    expect(milestoneWhere(ms({}))).toBe('Kyalami · GP, Ferrari 296 GT3');
    expect(milestoneWhere(ms({ kind: 'track', title: 'First lap at Kyalami GP' }))).toBe('');
    expect(milestoneWhere(ms({ kind: 'win', title: 'First win in the Ferrari 296 GT3' }))).toBe('Kyalami · GP');
    expect(milestoneWhere(ms({ kind: 'km', track: '', layout: '' }))).toBe('');
    expect(milestoneHref(ms({}))).toBe('#/sessions/53');
    expect(milestoneHref(ms({ kind: 'win' }))).toBe('#/races');
    expect(milestoneHref(ms({ kind: 'km', track: '', session_key: null }))).toBe('#/mastery');
    expect(milestoneHref(ms({ kind: 'track', session_key: null }))).toBe('#/track/evo/Kyalami/GP');
  });

  it('counts consistency, not from a single lap', () => {
    expect(consistencyText(combo())).toBe('3 of 8 laps within 1%');
    expect(consistencyText(combo({ valid_laps: 1 }))).toBe('—');
  });
});
