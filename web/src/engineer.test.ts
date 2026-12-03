import { describe, expect, it } from 'vitest';
import { ago, clickPulse, CLOSE_S, cueTimeline, GAP_S, loadRadio, noiseBurst, OPEN_S, PlayQueue, RADIO_DEFAULTS, saturationCurve, type EngMsg } from './engineer';

const msg = (id: number, text = 'Box this lap.'): EngMsg =>
  ({ id, kind: 'fuel', priority: 'urgent', text, speech: text, audio: `/api/engineer/audio/${id}`, synth_ms: 60, error: null });

describe('radio settings', () => {
  it('default to static and radio filter on', () => {
    expect(loadRadio(null)).toEqual(RADIO_DEFAULTS);
    expect(RADIO_DEFAULTS.static).toBe(true);
    expect(RADIO_DEFAULTS.radioFilter).toBe(true);
  });
  it('survive bad JSON and out-of-range values', () => {
    expect(loadRadio('{nope')).toEqual(RADIO_DEFAULTS);
    expect(loadRadio('null')).toEqual(RADIO_DEFAULTS);
    const p = loadRadio(JSON.stringify({ static: false, staticVolume: 3, volume: -1, radioFilter: 'yes' }));
    expect(p).toEqual({ static: false, staticVolume: 1, volume: 0, radioFilter: true });
  });
});

describe('static burst', () => {
  it('is the asked length, starts soft and fades to silence', () => {
    let k = 0;
    const rand = () => ((k = (k * 9301 + 49297) % 233280) / 233280);
    const b = noiseBurst(48_000, 200, rand);
    expect(b.length).toBe(9_600);
    expect(Math.abs(b[0])).toBeLessThan(0.01);
    const peak = (from: number, to: number) => Math.max(...Array.from(b.slice(from, to), Math.abs));
    expect(peak(400, 2_000)).toBeGreaterThan(0.3);
    expect(peak(9_400, 9_600)).toBeLessThan(0.02);
    expect(peak(0, b.length)).toBeLessThanOrEqual(1);
  });
  it('click is short and ends at zero', () => {
    const c = clickPulse(48_000);
    expect(c.length).toBe(384);
    expect(c[0]).toBeCloseTo(1, 5);
    expect(c[c.length - 1]).toBe(0);
  });
});

describe('radio filter saturation', () => {
  it('is odd, monotonic and bounded by ±1', () => {
    const c = saturationCurve(257);
    expect(c[0]).toBeCloseTo(-1, 6);
    expect(c[256]).toBeCloseTo(1, 6);
    expect(c[128]).toBeCloseTo(0, 6);
    for (let i = 1; i < c.length; i++) expect(c[i]).toBeGreaterThan(c[i - 1]);
    // Light: a quarter-scale input comes out boosted but well under clipping.
    expect(c[160]).toBeGreaterThan(0.25);
    expect(c[160]).toBeLessThan(0.6);
  });
});

describe('cue timeline', () => {
  it('plays static, then the voice, then the closing static, without overlap', () => {
    const t = cueTimeline(10, 2.5, true);
    expect(t.openAt).toBe(10);
    expect(t.voiceAt).toBeCloseTo(10 + OPEN_S + GAP_S);
    expect(t.closeAt).toBeCloseTo(t.voiceAt + 2.5 + GAP_S);
    expect(t.end).toBeCloseTo(t.closeAt + CLOSE_S);
  });
  it('starts the voice straight away without static', () => {
    expect(cueTimeline(4, 1, false)).toEqual({ openAt: 4, voiceAt: 4, closeAt: 5, end: 5 });
  });
});

describe('play queue', () => {
  it('plays each message once, in order (the test reply also arrives on the socket)', () => {
    const q = new PlayQueue();
    expect(q.push(msg(1))).toBe(true);
    expect(q.push(msg(2, 'P three.'))).toBe(true);
    expect(q.push(msg(1))).toBe(false);
    expect(q.next()?.id).toBe(1);
    expect(q.next()?.id).toBe(2);
    expect(q.next()).toBeUndefined();
  });
});

describe('caption age', () => {
  it('reads seconds, then minutes', () => {
    expect(ago(400)).toBe('0 s ago');
    expect(ago(12_300)).toBe('12 s ago');
    expect(ago(150_000)).toBe('3 min ago');
  });
});
