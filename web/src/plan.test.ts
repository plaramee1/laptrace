import { describe, expect, it } from 'vitest';
import { chipsHtml, comboName, pickerHtml, reviewItemHtml, reviewSummary, togglePick, verdictMark, type Candidates, type Item, type Reviewed } from './plan';

const item = (key: string, kind: Item['kind'] = 'grip', label = key): Item => ({
  kind, key, corner: 3, label, why: 'why', todo: 'todo', speech: key, before: 8, unit: 'kmh',
});
const rev = (key: string, improved: boolean | null, mark: boolean | null = null): Reviewed => ({
  ...item(key), after: 5, auto: improved, mark, improved, result: '8 km/h under the sim → 5 km/h under the sim',
});

describe('plan', () => {
  it('names the combo', () => {
    expect(comboName('evo|Kyalami|GP|Ferrari 296 GT3')).toBe('Kyalami GP · Ferrari 296 GT3');
    expect(comboName('ac|ks_vallelunga||ks_mazda_mx5_cup')).toBe('ks_vallelunga · ks_mazda_mx5_cup');
    expect(comboName(null)).toBe('');
  });

  it('keeps at most three picks, dropping the oldest', () => {
    expect(togglePick(['a', 'b'], 'c')).toEqual(['a', 'b', 'c']);
    expect(togglePick(['a', 'b', 'c'], 'd')).toEqual(['b', 'c', 'd']);
    expect(togglePick(['a', 'b', 'c'], 'b')).toEqual(['a', 'c']);
  });

  it('numbers the chips and escapes labels', () => {
    const h = chipsHtml([item('grip:3', 'grip', 'T3: more speed'), item('x', 'limits', '<b>')]);
    expect(h).toContain('<b>1</b> T3: more speed');
    expect(h).toContain('<b>2</b> &lt;b&gt;');
  });

  it('lists candidates by kind with the picks ticked and numbered', () => {
    const c: Candidates = { combo: 'evo|Kyalami|GP|Ferrari 296 GT3', live: true, from_session: 39, session_end_ms: 0, items: [item('grip:3'), item('grip:5'), item('pressure', 'pressure')], suggested: [] };
    const h = pickerHtml(c, ['pressure', 'grip:5']);
    expect(h.indexOf('Grip vs the sim')).toBeLessThan(h.indexOf('Pressures'));
    expect(h).toMatch(/data-key="grip:5" checked><span class="plan-n">2</);
    expect(h).toMatch(/data-key="pressure" checked><span class="plan-n">1</);
    expect(h).toMatch(/data-key="grip:3"><span class="plan-n"></);
    expect(pickerHtml({ ...c, items: [], from_session: null }, [])).toContain('drive one first');
  });

  it('summarises the review', () => {
    expect(reviewSummary([rev('a', true), rev('b', false), rev('c', true)])).toBe('2 of 3 improved');
    expect(reviewSummary([rev('a', true), rev('b', null)])).toBe('1 of 2 improved, 1 not measured');
    expect([true, false, null].map(verdictMark)).toEqual(['✓', '✗', '–']);
  });

  it('shows the driver\'s own verdict', () => {
    const h = reviewItemHtml(rev('grip:3', false, false), 0);
    expect(h).toContain('class="plan-no"');
    expect(h).toContain('(your call)');
    expect(h).toContain('<button data-v="0" class="on">Not</button>');
    expect(reviewItemHtml(rev('grip:3', true), 1)).not.toContain('your call');
  });
});
