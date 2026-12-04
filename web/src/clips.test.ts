import { describe, expect, it } from 'vitest';
import { clipOf, countByKind, reelSummary, variantLabel, variantOf, emptyReason, filterMoments, fmtSpan, kindLabel, kindOne, parseClipsHash, sessionClock, type Clip, type Moment, type MomentsReport } from './clips';

const m = (p: Partial<Moment>): Moment => ({ id: 'pb-1', kind: 'pb', title: 'PB', detail: '', lap_id: 1, lap_number: 1, start_ms: 1000, end_ms: 5000, video: null, ...p });
const clip = (p: Partial<Clip>): Clip => ({
  id: 1, path: '/c/a.mp4', recording_id: 1, kind: 'pb', title: 'PB', detail: '', session_key: 1, lap_id: 1,
  start_ms: 1000, end_ms: 5000, clip_s: 7, bytes: 1e6, reencoded: false, created_ms: 0, variant: '', exists: true, ...p,
});
const rep = (moments: Moment[]): MomentsReport => ({ session: 1, game: 'ac', track: 'monza', layout: '', car: 'gt3', start_ms: 0, end_ms: 1, trace_rows: 0, moments });

describe('clips', () => {
  it('counts moments per kind in a fixed order', () => {
    const c = countByKind([m({ kind: 'off' }), m({ kind: 'pb' }), m({ kind: 'off' }), m({ kind: 'lap' })]);
    expect(c.map((k) => [k.kind, k.n])).toEqual([['pb', 1], ['off', 2]]);
    expect(kindLabel('battle')).toBe('Close battles');
    expect(kindLabel('lap')).toBe('Lap');
    expect(kindOne('pb')).toBe('PB');
    expect(kindOne('lost')).toBe('Place lost');
  });

  it('clocks and spans', () => {
    expect(sessionClock(1_000 + 125_000, 1_000)).toBe('2:05');
    expect(sessionClock(3_725_000, 0)).toBe('1:02:05');
    expect(sessionClock(0, 5_000)).toBe('0:00');
    expect(fmtSpan(12_400)).toBe('12 s');
    expect(fmtSpan(65_000)).toBe('1:05');
  });

  it('knows which moments are already clipped', () => {
    expect(clipOf(m({}), [clip({})])?.id).toBe(1);
    expect(clipOf(m({}), [clip({ exists: false })])).toBeUndefined();
    expect(clipOf(m({ kind: 'sector' }), [clip({})])).toBeUndefined();
  });

  it('filters by kind', () => {
    const ms = [m({ kind: 'pb' }), m({ kind: 'off' })];
    expect(filterMoments(ms, new Set())).toHaveLength(2);
    expect(filterMoments(ms, new Set(['off'])).map((x) => x.kind)).toEqual(['off']);
  });

  it('says why there is nothing to clip', () => {
    expect(emptyReason(rep([]))).toMatch(/Nothing stood out/);
    expect(emptyReason(rep([m({})]))).toMatch(/No screen recording/);
    expect(emptyReason(rep([m({ video: { recording_id: 1, start_s: 0, end_s: 4, duration_s: 60 } })]))).toBeNull();
  });

  it('reads the session from the hash', () => {
    expect(parseClipsHash('#/clips/42')).toBe(42);
    expect(parseClipsHash('#/clips')).toBeNull();
  });

  it('names variants and keeps them apart', () => {
    expect(variantOf({ overlay: false, phone: false })).toBe('');
    expect(variantOf({ overlay: true, phone: false })).toBe('overlay');
    expect(variantOf({ overlay: true, phone: true })).toBe('phone-overlay');
    expect(variantLabel('phone-overlay')).toBe('Overlay · 9:16');
    expect(variantLabel('')).toBe('');
    expect(clipOf(m({}), [clip({ variant: 'overlay' })])).toBeUndefined();
    expect(clipOf(m({}), [clip({ variant: 'overlay' })], 'overlay')?.id).toBe(1);
  });

  it('sums up a reel plan', () => {
    const part = { moment: 'pb-1', kind: 'pb' as const, title: 'PB', start_ms: 0, end_ms: 12_000, recording_id: 1, from_s: 0, to_s: 12 };
    expect(reelSummary({ seconds: 57, card_s: 3, parts: [part, part] })).toBe('2 moments · 1:00');
    expect(reelSummary({ seconds: 0, card_s: 3, parts: [] })).toMatch(/No moment/);
  });
});
