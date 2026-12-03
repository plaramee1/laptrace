import { describe, expect, it } from 'vitest';
import { cardLines, diffText } from './chartcard';

const kmh = (v: number) => `${Math.round(v)} km/h`;

describe('chart hover card', () => {
  it('shows both laps and B − A', () => {
    const l = cardLines({ fmt: kmh, labels: ['A', 'B'], colors: ['#4c9aff', '#ff8b3d'] }, 3510, [221.4, 215.4]);
    expect(l.head).toBe('3.51 km');
    expect(l.rows.map((r) => r.text)).toEqual(['221 km/h', '215 km/h']);
    expect(l.diff).toBe('B −6 km/h');
  });
  it('one series (delta) has no difference line; gaps show a dash', () => {
    const l = cardLines({ fmt: (v) => `${v.toFixed(2)} s`, labels: ['Δ'], colors: ['#e6e9ef'] }, 0, [null]);
    expect(l.rows[0].text).toBe('–');
    expect(l.diff).toBe('');
  });
  it('equal values', () => {
    expect(diffText(3, 3, String)).toBe('B = A');
    expect(diffText(null, 3, String)).toBe('');
  });
});
