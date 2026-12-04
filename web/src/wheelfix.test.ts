import { describe, expect, it } from 'vitest';
import { applicable, compareRows, type Compare, type Side, type Suggestion } from './wheelfix';

const side = (o: Partial<Side>): Side => ({ laps: 5, ffb_laps: 5, clip: null, ffb_p95: null, full_lock: null, brake_max: null, gas_floor: null, brake_drag: null, ...o });
const change = { backup: 1, at_ms: 0, game: 'ac', car: 'x', lap_id: 3, summary: [], restored_ms: null };

describe('compareRows', () => {
  it('shows rows with data on both sides and which way they went', () => {
    const c: Compare = { change, before: side({ clip: 0.05, ffb_p95: 0.9, brake_max: 0.85, gas_floor: 0.04 }), after: side({ clip: 0.004, ffb_p95: 0.8, brake_max: 0.84, gas_floor: 0.05, full_lock: 0 }) };
    expect(compareRows(c)).toEqual([
      { label: 'FFB at full force', before: '5 %', after: '0.4 %', trend: 'better' },
      { label: 'Typical peak force', before: '90 %', after: '80 %', trend: '' },
      { label: 'Hardest stop', before: '85 %', after: '84 %', trend: 'same' },
      { label: 'Throttle at rest', before: '4 %', after: '5 %', trend: 'worse' },
    ]);
  });
});

describe('applicable', () => {
  it('keeps what laptrace can write', () => {
    const s = (edits: number): Suggestion => ({ key: 'k', title: 't', from: null, to: '1', reason: '', note: null, global: false, edits: Array.from({ length: edits }, () => ({ file: 'cfg/controls.ini', section: 'S', key: 'K', value: '1' })) });
    expect(applicable([s(0), s(1), s(2)]).length).toBe(2);
  });
});
