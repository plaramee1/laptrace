import { describe, expect, it } from 'vitest';
import { effective, openItems, summaryLine, tabHref, tabOf, type SetupItem, type SetupView } from './mlsetup';

const item = (key: string, state: SetupItem['state'], label = key): SetupItem => ({ key, label, state, detail: '', fix: null });
const view = (...items: SetupItem[]): SetupView => ({ game: 'evo', car: 'ferrari_296_gt3', items, can_check: false, check_s: 6 });

describe('RL driver tabs', () => {
  it('reads the tab from the hash, Setup by default', () => {
    expect(tabOf('#/ml-driver')).toBe('setup');
    expect(tabOf('#/ml-driver/')).toBe('setup');
    expect(tabOf('#/ml-driver/runs')).toBe('runs');
    expect(tabOf('#/ml-driver/learning')).toBe('learning');
    expect(tabOf('#/ml-driver/drive?x=1')).toBe('drive');
    expect(tabOf('#/ml-driver/nope')).toBe('setup');
    expect(tabHref('drive')).toBe('#/ml-driver/drive');
  });
});

describe('setup checklist', () => {
  it('counts a gearbox ticked by hand as done', () => {
    const g = item('gearbox', 'ask');
    expect(effective(g, () => false)).toBe('ask');
    expect(effective(g, (k) => k === 'gearbox')).toBe('ok');
    expect(effective(item('pad', 'bad'), () => true)).toBe('bad');
  });

  it('lists the open items and sums them up', () => {
    const all = view(item('pad', 'ok'), item('gearbox', 'ask'));
    expect(openItems(all).map((i) => i.key)).toEqual(['gearbox']);
    expect(openItems(all, () => true)).toEqual([]);
    expect(summaryLine(all, () => true)).toEqual({ text: 'Setup: all ticked', tone: 'ok' });
    expect(summaryLine(all)).toEqual({ text: 'Setup: 1 not checked', tone: 'off' });
    const bad = view(item('pad', 'bad', 'Virtual pad on, before the game'), item('calibrated', 'bad', 'Calibrated for this car'), item('bound', 'unknown'));
    expect(summaryLine(bad)).toEqual({ text: 'Setup: virtual pad on, before the game · calibrated for this car', tone: 'warn' });
    expect(summaryLine(null).tone).toBe('off');
    expect(openItems(null)).toEqual([]);
  });
});
