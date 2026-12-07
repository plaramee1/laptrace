// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  addOutput, addShaker, applyPreset, carLabel, channelName, freeChannel, layoutProblem, meterPct, newShaker, overrideOf, profileText,
  removeOutput, removeShaker, setOverride, showShaker, statusText, updateOutput, updateShaker, withDefaults,
  type Effect, type ShakerConfig, type ShakerStatus,
} from './shaker';

const effects: Effect[] = ['engine', 'gear', 'road', 'kerbs', 'slip', 'lockup', 'abs', 'tc', 'impact'].map((id) => ({ id: id as Effect['id'], on: true, gain: 50, freq: 40 }));
const twoShakers = (): ShakerConfig => withDefaults({
  enabled: true, muted: false, master: 35,
  outputs: [{ name: 'Shaker amp', device: 'usb_amp', channels: 2 }],
  shakers: [newShaker('Pedals', 0, 0, 'pedals'), newShaker('Seat', 0, 1, 'seat')],
  effects,
});
const st = (p: Partial<ShakerStatus>): ShakerStatus => ({ state: 'idle', error: null, device: null, levels: [], effects: {}, driving: false, ...p });

describe('shaker layout edits', () => {
  it('adds and removes outputs, re-pointing the shakers', () => {
    let c = addOutput(twoShakers());
    expect(c.outputs.map((o) => o.name)).toEqual(['Shaker amp', 'Output 2']);
    c = updateShaker(c, 1, { output: 1, channel: 1 });
    c = removeOutput(c, 0);
    expect(c.outputs).toHaveLength(1);
    expect(c.shakers.map((s) => [s.name, s.output, s.channel])).toEqual([['Seat', 0, 1]]);
  });
  it('drops shakers past an output’s last channel', () => {
    const c = updateOutput(twoShakers(), 0, { channels: 1 });
    expect(c.shakers.map((s) => s.name)).toEqual(['Pedals']);
    expect(updateOutput(twoShakers(), 0, { channels: 99 }).outputs[0].channels).toBe(8);
  });
  it('adds a shaker on the first free channel', () => {
    const c0 = updateOutput(twoShakers(), 0, { channels: 4 });
    expect(freeChannel(c0)).toEqual({ output: 0, channel: 2 });
    const c = addShaker(c0);
    expect(c.shakers[2]).toMatchObject({ name: 'Shaker 3', output: 0, channel: 2, position: 'all' });
    expect(removeShaker(c, 0).shakers.map((s) => s.name)).toEqual(['Seat', 'Shaker 3']);
    // With no output yet, one is made.
    expect(addShaker(withDefaults({ effects })).outputs).toHaveLength(1);
  });
  it('keeps only overrides that change something', () => {
    let c = setOverride(twoShakers(), 1, 'abs', { on: false, gain: 100 });
    expect(overrideOf(c.shakers[1], 'abs')).toEqual({ on: false, gain: 100 });
    c = setOverride(c, 1, 'lockup', { on: true, gain: 60.4 });
    expect(c.shakers[1].effects.lockup).toEqual({ on: true, gain: 60 });
    c = setOverride(c, 1, 'abs', { on: true, gain: 100 });
    expect(c.shakers[1].effects.abs).toBeUndefined();
    expect(overrideOf(c.shakers[0], 'road')).toEqual({ on: true, gain: 100 });
  });
  it('applies a preset on the first output, keeping its device', () => {
    const c = applyPreset(twoShakers(), { name: 'Four corners', channels: 4, shakers: (['fl', 'fr', 'rl', 'rr'] as const).map((p, i) => newShaker(p, 0, i, p)) });
    expect(c.outputs[0]).toEqual({ name: 'Shaker amp', device: 'usb_amp', channels: 4 });
    expect(c.shakers.map((s) => s.position)).toEqual(['fl', 'fr', 'rl', 'rr']);
  });
  it('says what is missing before anything can play', () => {
    expect(layoutProblem(withDefaults({}))).toMatch(/Add an output/);
    expect(layoutProblem(updateOutput(twoShakers(), 0, { device: '' }))).toMatch(/Pick the device/);
    expect(layoutProblem(addOutput(updateShaker(twoShakers(), 1, { output: 0 })))).toBeNull();
    const c = updateShaker(addOutput(twoShakers()), 1, { output: 1 });
    expect(layoutProblem(c)).toBe('Seat is on an output with no device: it stays silent.');
    expect(layoutProblem(twoShakers())).toBeNull();
  });
});

describe('shaker page helpers', () => {
  it('names channels', () => {
    expect([channelName(0, 2), channelName(1, 2)]).toEqual(['Left', 'Right']);
    expect(channelName(0, 1)).toBe('Mono');
    expect(channelName(3, 4)).toBe('Rear right');
    expect(channelName(9, 10)).toBe('Channel 10');
  });
  it('scales meters so quiet signals still show', () => {
    expect(meterPct(0)).toBe(0);
    expect(meterPct(NaN)).toBe(0);
    expect(meterPct(0.25)).toBe(50);
    expect(meterPct(2)).toBe(100);
  });
  it('says why it is not playing', () => {
    const cfg = twoShakers();
    expect(statusText(st({ state: 'error', error: 'audio device x not found' }), cfg)).toEqual({ text: "Can't play: audio device x not found", kind: 'error' });
    expect(statusText(st({ state: 'off' }), cfg).kind).toBe('off');
    expect(statusText(st({ state: 'playing', device: 'Analog', driving: true }), { ...cfg, muted: true }).text).toBe('Driving · Analog · muted');
    expect(statusText(st({}), cfg).text).toBe('Waiting for the car to be on track');
  });
  it('names cars and says which profile plays', () => {
    expect(carLabel('ac|ks_mazda_mx5_cup')).toBe('Mazda MX5 Cup · AC');
    expect(carLabel('acc|porsche_992_gt3_r')).toBe('Porsche 992 GT3 R · ACC');
    expect(carLabel('f40')).toBe('F40');
    expect(profileText({ car: 'ac|ks_ferrari_f40', profile: 'ac|ks_ferrari_f40' })).toBe('Playing the profile for Ferrari F40 · AC');
    expect(profileText({ car: 'evo|alfa_romeo_giulia', profile: null })).toBe('Playing the default (no profile for Alfa Romeo Giulia · AC EVO)');
    expect(profileText({})).toBe('Playing the default (no car loaded yet)');
  });
});

/** A fake server: GET /api/shaker, devices, status; PUT config echoes; POST test records. */
function fakeServer() {
  let saved = twoShakers();
  const calls: Array<{ method: string; url: string; body: unknown }> = [];
  const json = (v: unknown) => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } });
  const fetchFn = vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET';
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    calls.push({ method, url, body });
    if (url === '/api/shaker') return json({ config: saved, defaults: twoShakers(), default: saved, profiles: [], presets: [{ name: 'One shaker for everything', channels: 1, shakers: [newShaker('Shaker', 0, 0, 'all')] }], status: st({}) });
    if (url === '/api/shaker/devices') return json([{ name: 'usb_amp', description: 'USB amp', channels: 2 }, { name: 'board', description: 'Built-in audio', channels: 8 }]);
    if (url === '/api/shaker/status') return json(st({ state: 'playing', device: 'USB amp', levels: [0.25, 0.5] }));
    if (url === '/api/shaker/config' && method === 'PUT') { saved = body as ShakerConfig; return json(saved); }
    if (url === '/api/shaker/test') return json(st({}));
    return new Response('not found', { status: 404 });
  });
  return { fetchFn, calls, saved: () => saved };
}

const tick = (ms = 0) => new Promise((r) => setTimeout(r, ms));

describe('the Shakers page', () => {
  let stop: (() => void) | null = null;
  afterEach(() => { stop?.(); stop = null; vi.unstubAllGlobals(); });

  async function open() {
    const srv = fakeServer();
    vi.stubGlobal('fetch', srv.fetchFn);
    vi.stubGlobal('confirm', () => true);
    const app = document.createElement('div');
    document.body.replaceChildren(app);
    stop = showShaker(app);
    for (let i = 0; i < 20 && !app.querySelector('.sh-card'); i++) await tick(5);
    return { app, srv };
  }
  const click = (e: Element | null | undefined) => { expect(e).toBeTruthy(); (e as HTMLElement).click(); };

  it('renders outputs, shakers, effects and live meters', async () => {
    const { app } = await open();
    expect(app.querySelectorAll('.sh-output')).toHaveLength(1);
    expect(app.querySelectorAll('.sh-card')).toHaveLength(2);
    expect(app.querySelectorAll('.sh-fx tbody tr')).toHaveLength(9);
    const dev = app.querySelector<HTMLSelectElement>('.sh-device')!;
    expect(dev.value).toBe('usb_amp');
    expect([...dev.options].map((o) => o.textContent)).toContain('Built-in audio · 8 ch');
    expect(app.textContent).toContain('every car');
    await tick(150);
    const bars = app.querySelectorAll<HTMLElement>('.sh-testarea .sh-bar');
    expect([...bars].map((b) => b.style.width)).toEqual(['50%', '71%']);
  });

  it('adds and removes outputs and shakers, and saves the layout', async () => {
    const { app, srv } = await open();
    click(app.querySelector('.sh-addout'));
    expect(app.querySelectorAll('.sh-output')).toHaveLength(2);
    click(app.querySelector('.sh-addshaker'));
    expect(app.querySelectorAll('.sh-card')).toHaveLength(3);
    click(app.querySelectorAll('.sh-card')[0].querySelector('.sh-del'));
    expect(app.querySelectorAll('.sh-card')).toHaveLength(2);
    await tick(300);
    const put = srv.calls.filter((c) => c.method === 'PUT');
    expect(put.length).toBe(1);
    expect(put[0].url).toBe('/api/shaker/config');
    const saved = srv.saved();
    expect(saved.outputs.map((o) => o.name)).toEqual(['Shaker amp', 'Output 2']);
    expect(saved.shakers.map((s) => [s.name, s.output, s.channel])).toEqual([['Seat', 0, 1], ['Shaker 3', 1, 0]]);
    // Removing the second output takes its shaker with it.
    click(app.querySelectorAll('.sh-output')[1].querySelector('.sh-del'));
    await tick(300);
    expect(srv.saved().outputs).toHaveLength(1);
    expect(srv.saved().shakers.map((s) => s.name)).toEqual(['Seat']);
  });

  it('saves a per-shaker effect switch and round-trips it', async () => {
    const { app, srv } = await open();
    const seat = app.querySelectorAll('.sh-card')[1];
    const abs = [...seat.querySelectorAll('.sh-fxchip')].find((c) => c.textContent?.includes('ABS'))!;
    const box = abs.querySelector<HTMLInputElement>('input[type=checkbox]')!;
    box.checked = false;
    box.dispatchEvent(new Event('change'));
    await tick(300);
    expect(srv.saved().shakers[1].effects).toEqual({ abs: { on: false, gain: 100 } });
    // The page shows it switched off.
    const again = [...app.querySelectorAll('.sh-card')[1].querySelectorAll('.sh-fxchip')].find((c) => c.textContent?.includes('ABS'))!;
    expect(again.classList.contains('off')).toBe(true);
  });

  it('test buttons call the API', async () => {
    const { app, srv } = await open();
    click(app.querySelector('.sh-lap'));
    click(app.querySelectorAll('.sh-identify')[1]);
    click(app.querySelector('.sh-once'));
    click(app.querySelector('.sh-stop'));
    await tick(10);
    const tests = srv.calls.filter((c) => c.url === '/api/shaker/test').map((c) => c.body);
    expect(tests).toEqual(['lap', { shaker: 1 }, { effect: 'engine' }, 'stop']);
  });

  it('applies a preset', async () => {
    const { app, srv } = await open();
    click(app.querySelector('.sh-preset'));
    await tick(300);
    expect(srv.saved().shakers.map((s) => s.position)).toEqual(['all']);
    expect(srv.saved().outputs[0].device).toBe('usb_amp');
  });
});
