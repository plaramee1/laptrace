import { describe, expect, it } from 'vitest';
import { metaText, onPitwall, SHOW_MS, type SpokenDebrief } from './spokendebrief';

const d: SpokenDebrief = { session: 1, last_lap: 5, saved_ms: 1_000_000, text: 'Best lap 1:44.7.', spoken: true, source: 'template' };

describe('spoken debrief', () => {
  it('shows on the pit wall while recent', () => {
    expect(onPitwall(null, 1_000_000, 0)).toBe(false);
    expect(onPitwall(d, d.saved_ms + SHOW_MS - 1, 0)).toBe(true);
    expect(onPitwall(d, d.saved_ms + SHOW_MS, 0)).toBe(false);
  });
  it('stays hidden once dismissed, until the next one', () => {
    expect(onPitwall(d, d.saved_ms + 1, d.saved_ms)).toBe(false);
    expect(onPitwall({ ...d, saved_ms: d.saved_ms + 10 }, d.saved_ms + 20, d.saved_ms)).toBe(true);
  });
  it('says whether it was spoken', () => {
    expect(metaText(d)).toMatch(/^Sent to the voice at /);
    expect(metaText({ ...d, spoken: false })).toMatch(/not spoken$/);
  });
});
