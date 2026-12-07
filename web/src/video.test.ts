import { describe, expect, it } from 'vitest';
import { fileTime, fmtBytes, sourceText, trimRate, fmtLength, fmtNudge, needsSeek, obsLine, rateFrom, playerKey, seekTo, lapChipText, lapAt, type LapVideo, type RecLap, type VideoStatus } from './video';

const v: LapVideo = { recording_id: 1, url: '/api/video/file/1', lap_start_s: 20, duration_s: 200, offset_ms: 0, source: 'obs' };

describe('video sync maths', () => {
  it('maps lap time to file time, inside the lap and the file', () => {
    expect(fileTime(v, 0, 90_000)).toBe(20);
    expect(fileTime(v, 12_345, 90_000)).toBeCloseTo(32.345, 6);
    expect(fileTime(v, 95_000, 90_000)).toBe(110); // held at the lap's end
    expect(fileTime(v, -500, 90_000)).toBe(20);
    expect(fileTime({ ...v, lap_start_s: 150 }, 80_000, 90_000)).toBe(200); // file ends mid-lap
    expect(fileTime({ ...v, lap_start_s: -3 }, 1_000, 90_000)).toBe(0); // recording began mid-lap
  });

  it('seeks only when off by more than a frame (paused) or 150 ms (playing)', () => {
    expect(needsSeek(10, 10.005, false)).toBe(false);
    expect(needsSeek(10, 10.04, false)).toBe(true);
    expect(needsSeek(10, 10.1, true)).toBe(false);
    expect(needsSeek(10, 10.2, true)).toBe(true);
  });

  it('trims the rate to catch up small drift', () => {
    expect(trimRate(1, 0.005)).toBe(1);
    expect(trimRate(1, -0.02)).toBeCloseTo(1.04, 6); // behind: a little faster
    expect(trimRate(2, 0.1)).toBeCloseTo(1.9, 6); // ahead: capped at 5% slower
  });

  it('reads the replay speed from its clock', () => {
    expect(rateFrom(16, 16)).toBe(1);
    expect(rateFrom(66, 16.5)).toBe(4);
    expect(rateFrom(4, 16)).toBe(0.25);
    expect(rateFrom(9, 16)).toBe(0.5);
    expect(rateFrom(0, 16)).toBe(1);
  });
});

describe('video formatting', () => {
  it('formats sizes, lengths and the sync nudge', () => {
    expect(fmtBytes(3.2e9)).toBe('3.2 GB');
    expect(fmtBytes(250e9)).toBe('250 GB');
    expect(fmtBytes(48e6)).toBe('48 MB');
    expect(fmtLength(3_725_000)).toBe('1:02:05');
    expect(fmtLength(65_000)).toBe('1:05');
    expect(fmtLength(null)).toBe('–');
    expect(fmtNudge(0)).toBe('in sync');
    expect(fmtNudge(-100)).toBe('−100 ms');
    expect(fmtNudge(50)).toBe('+50 ms');
    expect([sourceText('obs'), sourceText('file'), sourceText('import')]).toEqual(['timed by OBS', 'timed from the file', 'start given']);
  });

  it('says how OBS is doing', () => {
    const base: VideoStatus = {
      settings: { dir: '/v', limit_gb: 200, cleanup: true, obs_url: 'ws://localhost:4455', auto_record: false, record_mic: false, fps: 60 },
      has_password: true,
      obs: { connected: false, recording: false, error: null, rec_start_ms: null, started_by_us: false, obs_version: null },
      total_bytes: 0,
      recordings: [],
    };
    expect(obsLine(base).cls).toBe('bad');
    expect(obsLine({ ...base, settings: { ...base.settings, obs_url: '' } }).cls).toBe('off');
    expect(obsLine({ ...base, obs: { ...base.obs, connected: true, recording: true, started_by_us: true } }).text).toContain('recording (auto)');
    expect(obsLine({ ...base, obs: { ...base.obs, connected: true, obs_version: 'websocket 5.6.3' } }).text).toBe('OBS connected (websocket 5.6.3) · not recording');
  });
});

describe('recording player', () => {
  it('maps keys to play/pause, 5 s seeks and full screen', () => {
    expect(playerKey(' ')).toEqual({ kind: 'toggle' });
    expect(playerKey('ArrowLeft')).toEqual({ kind: 'seek', by: -5 });
    expect(playerKey('ArrowRight')).toEqual({ kind: 'seek', by: 5 });
    expect(playerKey('f')).toEqual({ kind: 'fullscreen' });
    expect(playerKey('F')).toEqual({ kind: 'fullscreen' });
    expect(playerKey('ArrowUp')).toBeNull();
    expect(playerKey('k')).toBeNull();
  });

  it('keeps a seek inside the file', () => {
    expect(seekTo(10, 5, 100)).toBe(15);
    expect(seekTo(3, -5, 100)).toBe(0);
    expect(seekTo(98, 5, 100)).toBe(100);
    expect(seekTo(98, 5, NaN)).toBe(103); // length not known yet
  });

  const lap = (id: number, n: number, start: number, ms: number, extra: Partial<RecLap> = {}): RecLap =>
    ({ id, lap_number: n, lap_ms: ms, valid: true, kind: 'timed', track: 't', car: 'c', start_s: start, ...extra });

  it('labels lap chips', () => {
    expect(lapChipText(lap(1, 4, 0, 92_456))).toBe('Lap 4 · 1:32.456');
    expect(lapChipText(lap(1, 5, 0, 95_000, { valid: false }))).toBe('Lap 5 · 1:35.000 (invalid)');
    expect(lapChipText(lap(1, 1, 0, 120_000, { kind: 'outlap', valid: false }))).toBe('Lap 1 · 2:00.000 (outlap)');
  });

  it('finds the lap playing at a time', () => {
    const ls = [lap(1, 1, 10, 90_000), lap(2, 2, 100, 90_000)];
    expect(lapAt(ls, 5)).toBeNull();
    expect(lapAt(ls, 10)).toBe(1);
    expect(lapAt(ls, 99.9)).toBe(1);
    expect(lapAt(ls, 100)).toBe(2);
    expect(lapAt(ls, 99.97)).toBe(2); // a chip's seek lands a hair early
    expect(lapAt(ls, 191)).toBeNull();
  });
});
