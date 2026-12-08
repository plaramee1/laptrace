import { describe, expect, it } from 'vitest';
import { awakeNote, frozenChip } from './vidfrozen';

describe('frozen recordings', () => {
  it('flags a frozen recording, with where it froze', () => {
    expect(frozenChip(null)).toBeNull();
    expect(frozenChip({ frozen: false, frozen_from_s: null, bpp: 0.08, mbps: 10.2, by: 'frames' })).toBeNull();
    const whole = frozenChip({ frozen: true, frozen_from_s: 0, bpp: 0.005, mbps: 0.6, by: 'frames' })!;
    expect(whole.text).toBe('picture froze (screen was off?)');
    expect(whole.title).toContain('the whole recording');
    expect(whole.title).toContain('0.6 Mb/s');
    const part = frozenChip({ frozen: true, frozen_from_s: 754, bpp: null, mbps: null, by: 'bitrate' })!;
    expect(part.title).toContain('from 12:34');
    expect(part.title).toContain('bitrate');
  });

  it('says when the screen is kept on', () => {
    expect(awakeNote(undefined)).toBe('');
    expect(awakeNote({ held: true, why: 'recording', how: 'ScreenSaver', error: null })).toBe(' · screen kept on');
    expect(awakeNote({ held: true, why: 'night training', how: 'ScreenSaver', error: null })).toBe(' · screen kept on (night training)');
    expect(awakeNote({ held: true, why: 'auto record', how: 'ScreenSaver', error: null })).toBe(' · screen kept on (auto record)');
    expect(awakeNote({ held: false, why: null, how: null, error: 'no bus' })).toBe(' · could not keep the screen on');
  });
});
