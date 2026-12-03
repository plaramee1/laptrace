import { describe as group, expect, it, vi } from 'vitest';
import { cornerWheelsText, describe, drawWheelMarkers, eventsIn, eventsOf, summary, type WheelEvent } from './lockups';

const ev = (pos: number, wheel: number, kind: 'lock' | 'spin' = 'lock'): WheelEvent => ({ pos, wheel, kind, speed_kmh: 182.4, duration_ms: 300, x: pos * 100, z: 0 });

group('lock-ups', () => {
  it('describes an event', () => {
    expect(describe(ev(0.5, 0))).toBe('FL lock-up 0.30 s at 182 km/h');
    expect(describe(ev(0.5, 3, 'spin'))).toBe('RR wheelspin 0.30 s at 182 km/h');
    expect(summary(undefined)).toBe('not measured');
    expect(summary([])).toBe('none');
    const many = [ev(0.5, 0), { ...ev(0.51, 0), duration_ms: 450, speed_kmh: 150 }, ev(0.5, 1), ev(0.6, 3, 'spin')];
    expect(summary(many)).toBe('lock-up FL×2 FR, longest 0.45 s from 150 km/h; wheelspin RR, longest 0.30 s from 182 km/h');
  });

  it('finds the events inside a corner zone', () => {
    const all = [ev(0.1, 0), ev(0.25, 1), ev(0.999, 2)];
    expect(eventsIn(all, 200, 300, 1000).map((e) => e.wheel)).toEqual([1]);
    expect(eventsIn(all, 0, 150, 1000).map((e) => e.wheel)).toEqual([0, 2]); // 0.999 is just before the line
  });

  it('treats the ideal lap and unmeasured laps as not measured', () => {
    expect(eventsOf({ id: -1, events: [ev(0.1, 0)] })).toBeUndefined();
    expect(eventsOf({ id: 4 })).toBeUndefined();
    expect(eventsOf({ id: 4, events: [] })).toEqual([]);
  });

  it('corner card line only when something happened there', () => {
    expect(cornerWheelsText(0, 100, 1000, undefined, undefined)).toBeNull();
    expect(cornerWheelsText(0, 100, 1000, [], [ev(0.5, 0)])).toBeNull();
    expect(cornerWheelsText(400, 600, 1000, [], [ev(0.5, 0), ev(0.52, 1)])).toBe('Wheels: B lock-up FL FR, longest 0.30 s from 182 km/h · A none');
  });

  it('draws one marker per event at its world position', () => {
    const ctx = { arc: vi.fn(), moveTo: vi.fn(), lineTo: vi.fn(), beginPath: vi.fn(), closePath: vi.fn(), stroke: vi.fn(), fill: vi.fn() } as unknown as CanvasRenderingContext2D;
    const n = drawWheelMarkers(ctx, (x, z) => [x * 2, z + 10], [ev(0.5, 0)], [ev(0.2, 2, 'spin')]);
    expect(n).toBe(2);
    expect((ctx.arc as ReturnType<typeof vi.fn>).mock.calls[0].slice(0, 2)).toEqual([100, 10]);
    expect((ctx.moveTo as ReturnType<typeof vi.fn>).mock.calls[0]).toEqual([40, 4]); // B's triangle at normal size
  });
});
