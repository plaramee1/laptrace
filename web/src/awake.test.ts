import { describe, expect, it, vi } from 'vitest';
import { Awake, chipFor, loadAwake, lockHolder, saveAwake, shouldRewind, type Holder, type Phase } from './awake';

const memory = () => {
  const m = new Map<string, string>();
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) };
};
const tick = () => new Promise<void>((r) => setTimeout(r, 0));

/** A holder that refuses until `allow` is set. */
function fake(allow = true) {
  const h = { allow, running: false, starts: 0, onLost: () => {}, async start() { h.starts++; if (!h.allow) throw new Error('NotAllowed'); h.running = true; }, stop() { h.running = false; } };
  return h;
}
/** A holder whose start finishes when told to. */
function slow() {
  const ends: Array<() => void> = [];
  const h = { running: false, ends, onLost: () => {}, start: () => new Promise<void>((r) => ends.push(() => { h.running = true; r(); })), stop() { h.running = false; } };
  return h;
}
function setup(...holders: Holder[]) {
  const seen: Phase[] = [];
  const env = { visible: true };
  const a = new Awake(holders, () => env.visible, (p) => seen.push(p));
  return { a, seen, env };
}

describe('saved choice', () => {
  it('starts on for the phone and off for the pit wall', () => {
    expect(loadAwake('phone', memory())).toBe(true);
    expect(loadAwake('pitwall', memory())).toBe(false);
  });
  it('is remembered per page', () => {
    const s = memory();
    saveAwake('phone', false, s);
    saveAwake('pitwall', true, s);
    expect(loadAwake('phone', s)).toBe(false);
    expect(loadAwake('pitwall', s)).toBe(true);
  });
  it('survives blocked storage', () => {
    const bad = { getItem: () => { throw new Error('x'); }, setItem: () => { throw new Error('x'); } };
    expect(loadAwake('phone', bad)).toBe(true);
    expect(() => saveAwake('phone', true, bad)).not.toThrow();
  });
});

describe('switch', () => {
  it('waits for a tap when the browser wants one, then holds', async () => {
    const v = fake(false), { a, seen } = setup(v);
    await a.switchOn(false);
    expect(a.phase).toBe('tap');
    v.allow = true;
    await a.tapped();
    expect(a.phase).toBe('on');
    expect(v.running).toBe(true);
    expect(seen).toEqual(['tap', 'on']);
  });
  it('says so when a tap is refused, and the chip tries again', async () => {
    const v = fake(false), { a } = setup(v);
    await a.switchOn(false);
    await a.tapped();
    expect(a.phase).toBe('failed');
    v.allow = true;
    await a.toggle();
    expect(a.phase).toBe('on');
  });
  it('falls back to the next holder', async () => {
    const lock = fake(false), v = fake(), { a } = setup(lock, v);
    await a.switchOn(false);
    expect(a.phase).toBe('on');
    expect(v.running).toBe(true);
  });
  it('toggles off and lets go; later taps and returns do nothing', async () => {
    const v = fake(), { a } = setup(v);
    await a.toggle();
    await a.toggle();
    expect(a.phase).toBe('off');
    expect(v.running).toBe(false);
    await a.tapped();
    await a.shown();
    expect(v.starts).toBe(1);
  });
  it('a tap on the page never switches it off', async () => {
    const { a } = setup(fake());
    await a.switchOn(false);
    await a.tapped();
    expect(a.phase).toBe('on');
  });
  it('switched off while starting: the late start is dropped', async () => {
    const v = slow(), { a } = setup(v);
    const p = a.switchOn(true);
    a.switchOff();
    v.ends[0]();
    await p;
    expect(a.phase).toBe('off');
    expect(v.running).toBe(false);
  });
  it('a tap is not held up by a start that is still pending', async () => {
    const v = slow(), { a } = setup(v);
    void a.switchOn(false);
    const p = a.tapped();
    expect(v.ends.length).toBe(2);
    v.ends[1]();
    await p;
    expect(a.phase).toBe('on');
    v.ends[0]();
    await tick();
    expect(a.phase).toBe('on');
    expect(v.running).toBe(true);
  });
});

describe('coming back', () => {
  it('re-arms when the page is shown again', async () => {
    const v = fake(), { a, env } = setup(v);
    await a.switchOn(true);
    env.visible = false;
    v.running = false;
    v.onLost();
    await tick();
    expect(a.phase).toBe('tap');
    expect(v.starts).toBe(1);
    env.visible = true;
    await a.shown();
    expect(a.phase).toBe('on');
    expect(v.starts).toBe(2);
  });
  it('asks for a tap when coming back is refused', async () => {
    const v = fake(), { a } = setup(v);
    await a.switchOn(true);
    v.allow = false;
    v.onLost();
    await tick();
    expect(a.phase).toBe('tap');
  });
  it('re-arms at once when interrupted while visible', async () => {
    const v = fake(), { a } = setup(v);
    await a.switchOn(true);
    v.onLost();
    await tick();
    expect(a.phase).toBe('on');
    expect(v.starts).toBe(2);
  });
});

describe('wake lock', () => {
  const sentinel = () => {
    let f = () => {};
    const s = { released: false, addEventListener: (_: 'release', g: () => void) => { f = g; }, release: vi.fn(async () => { s.released = true; f(); }) };
    return s;
  };
  it('asks once, and reports a release it did not ask for', async () => {
    const s = sentinel(), api = { request: vi.fn(async () => s) }, h = lockHolder(api);
    h.onLost = vi.fn();
    await h.start();
    await h.start();
    expect(api.request).toHaveBeenCalledTimes(1);
    await s.release();
    expect(h.onLost).toHaveBeenCalledTimes(1);
    await h.start();
    expect(api.request).toHaveBeenCalledTimes(2);
  });
  it('its own release is not a loss', async () => {
    const s = sentinel(), h = lockHolder({ request: async () => s });
    h.onLost = vi.fn();
    await h.start();
    h.stop();
    expect(s.release).toHaveBeenCalled();
    expect(h.onLost).not.toHaveBeenCalled();
  });
});

describe('display', () => {
  it('names every state', () => {
    expect((['off', 'tap', 'on', 'failed'] as Phase[]).map((p) => chipFor(p).text)).toEqual(['Screen can turn off', 'Tap to keep screen on', 'Screen stays on', "Can't keep screen on"]);
  });
  it('rewinds the video before its end', () => {
    expect(shouldRewind(54, 60)).toBe(false);
    expect(shouldRewind(55.5, 60)).toBe(true);
    expect(shouldRewind(1, NaN)).toBe(false);
  });
});
