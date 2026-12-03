import { describe, expect, it } from 'vitest';
import { chipFor } from './recording';

describe('recording chip', () => {
  it('shows recording, paused and automatic skips', () => {
    expect(chipFor(null, false).cls).toBe('rec-on');
    expect(chipFor(null, true).text).toBe('⏸ Recording paused');
    const auto = chipFor('Not recording: EVO session type 4 (free roam?)', false);
    expect(auto.cls).toBe('rec-auto');
    expect(auto.text).toContain('session type 4');
  });
});
