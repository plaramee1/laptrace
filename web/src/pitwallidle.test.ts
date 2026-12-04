import { describe, expect, it } from 'vitest';
import { gateInput, idleOnPitwall, setIdleOnPitwall, STALE_MS } from './pitwallidle';

const base = { connected: true, lastMsgAt: 1000, now: 1500, warning: false, enabled: true };
const mem = () => { const m = new Map<string, string>(); return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) }; };

describe('gateInput', () => {
  it('is live while telemetry flows', () => expect(gateInput(base)).toBe(true));
  it('is idle when the game is not connected', () => expect(gateInput({ ...base, connected: false })).toBe(false));
  it('is idle when messages stop', () => expect(gateInput({ ...base, now: 1000 + STALE_MS + 1 })).toBe(false));
  it('is idle before any message', () => expect(gateInput({ ...base, lastMsgAt: null })).toBe(false));
  it('never idle with the no-telemetry warning up', () => expect(gateInput({ ...base, connected: false, warning: true })).toBe(true));
  it('never idle with the toggle off', () => expect(gateInput({ ...base, connected: false, enabled: false })).toBe(true));
});

describe('toggle', () => {
  it('defaults on and remembers', () => {
    const s = mem();
    expect(idleOnPitwall(s)).toBe(true);
    setIdleOnPitwall(false, s);
    expect(idleOnPitwall(s)).toBe(false);
    setIdleOnPitwall(true, s);
    expect(idleOnPitwall(s)).toBe(true);
  });
});
