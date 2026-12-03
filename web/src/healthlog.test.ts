import { describe, expect, it } from 'vitest';
import { busyLine, charts, gpuNames, lastRows, previousLine, span, withGaps, type Log, type Sample } from './healthlog';

const s = (t: number, extra: Partial<Sample> = {}): Sample => ({
  t,
  boot: 'now',
  load: [1.5, 1, 1],
  mem_avail_mb: 32768,
  mem_total_mb: 65536,
  swap_used_mb: 0,
  cpu_c: 60,
  gpus: [
    { i: 0, name: 'RTX 3070 Ti', temp_c: 52, power_w: 79, sm_mhz: 1815, mem_mhz: 9251, util: 33, vram_mb: 2791 },
    { i: 1, name: 'RTX 5070 Ti', temp_c: 51, power_w: 42, sm_mhz: 2482, mem_mhz: 13801, util: 0, vram_mb: 2135 },
  ],
  ...extra,
});

describe('healthlog', () => {
  it('names each GPU once, in index order', () => {
    expect([...gpuNames([s(1), s(2)])]).toEqual([[0, 'RTX 3070 Ti'], [1, 'RTX 5070 Ti']]);
  });

  it('charts a line per GPU and the CPU temperature', () => {
    const c = charts([s(1), s(2, { cpu_c: null })]);
    expect(c.map(([t]) => t)).toEqual(['Temperature (°C)', 'GPU power (W)', 'GPU clock (MHz)', 'GPU load (%)', 'Load average · free RAM (GB)']);
    const temp = c[0][1];
    expect(temp.map((l) => l.label)).toEqual(['RTX 3070 Ti', 'RTX 5070 Ti', 'CPU']);
    expect(temp[2].data).toEqual([60, null]);
    expect(c[4][1][1].data).toEqual([32, 32]);
  });

  it('breaks the lines where the log stopped (a restart)', () => {
    const g = withGaps([s(0), s(10), s(200)], 10);
    expect(g.map((v) => v.t)).toEqual([0, 10, 20, 200]);
    const temp = charts(g)[0][1];
    expect(temp[0].data[2]).toBeNull();
    expect(temp[2].data[2]).toBeNull();
  });

  it('says when the previous boot stopped and for how long nothing came', () => {
    const log: Log = { boot: 'now', now: 1000, every_s: 10, samples: [s(700)], previous: { boot: 'old', last_t: 400, samples: [s(400, { boot: 'old', game: 'evo' })] } };
    const line = previousLine(log.previous!, log);
    expect(line).toContain('(AC EVO running)');
    expect(line).toContain('nothing for 5 min, then this boot');
  });

  it('tables the last samples newest first', () => {
    const rows = lastRows([s(0), s(10, { xid: ['Xid 79'], game: 'ac' })]);
    expect(rows).toHaveLength(2);
    expect(rows[0][1]).toBe('52° 79 W 1815 MHz 33%');
    expect(rows[0].slice(-2)).toEqual(['AC', 'Xid 79']);
  });

  it('busy line', () => {
    expect(busyLine(null).cls).toBe('muted');
    expect(busyLine({ busy: false, game: null, name: null, since: null, in_session: false }).cls).toBe('ok');
    const b = busyLine({ busy: true, game: 'evo', name: 'AC EVO', since: null, in_session: true });
    expect(b).toEqual({ cls: 'busy', text: 'AC EVO running, on track: training, builds and deploys wait.' });
  });

  it('spans', () => {
    expect(span(30)).toBe('30 s');
    expect(span(300)).toBe('5 min');
    expect(span(7200)).toBe('2.0 h');
  });
});
