import { describe, expect, it } from 'vitest';
import {
  addDevice, addRole, addSegment, addStop, chain, moveRole, removeRole, rolesText, decodeLeds, deviceLeds, hexRgb, layoutProblem, matrixIndex, moveSegment, newSegment, previewColour,
  removeDevice, removeSegment, rgbHex, segIndex, segmentGrid, statusText, toggleFlag, toSave, totalLeds, updateDevice, updateSegment, withDefaults,
  SEGMENT_DEFAULTS, type LightsConfig, type LightsStatus, type Rgb, type Segment,
} from './lights';
import { NAV } from './nav';

const base = (): LightsConfig => withDefaults({ segments: [newSegment('strip', 0, { name: 'Shift bar' })] });

describe('lights mapping', () => {
  it('maps like the server (lights_layout.rs matrix_index)', () => {
    const m = (s: boolean, r: number, f: boolean, x: number, y: number) => matrixIndex(8, 8, s, r, f, x, y);
    expect([m(false, 0, false, 0, 0), m(false, 0, false, 7, 0), m(false, 0, false, 0, 1)]).toEqual([0, 7, 8]);
    expect([m(true, 0, false, 7, 1), m(true, 0, false, 0, 1), m(true, 0, false, 0, 7)]).toEqual([8, 15, 63]);
    expect([m(false, 90, false, 0, 0), m(false, 180, false, 0, 0), m(false, 270, false, 0, 0), m(false, 0, true, 0, 0)]).toEqual([56, 63, 7, 7]);
    expect(matrixIndex(16, 8, false, 90, false, 0, 0)).toBe(120);
  });
  it('is a bijection for any size and orientation', () => {
    for (const [w, h] of [[8, 8], [16, 8], [5, 3], [1, 7]]) for (const r of [0, 90, 180, 270]) for (const f of [false, true]) for (const s of [false, true]) {
      const seen = new Set<number>();
      for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) seen.add(matrixIndex(w, h, s, r, f, x, y));
      expect(seen.size).toBe(w * h);
    }
  });
  it('reverses strips', () => {
    expect(segIndex(newSegment('strip', 0, { length: 16, reverse: true }), 0, 0)).toBe(15);
  });
});

describe('lights layout editing', () => {
  it('starts small: one 16-LED shift strip, one controller with no address', () => {
    const c = withDefaults({});
    expect(c.devices).toEqual([{ name: 'WLED', host: '', protocol: 'ddp', port: 0 }]);
    expect(c.segments).toEqual([]);
    expect(base().segments[0]).toMatchObject({ kind: 'strip', length: 16, roles: ['shift'], hold_ms: 0, brightness: 255 });
  });
  it('adds segments after the last LED, picking a sensible job', () => {
    let c = base();
    c = addSegment(c, 'matrix');
    expect(c.segments[1]).toMatchObject({ kind: 'matrix', start: 16, roles: ['flags'], width: 8, height: 8 });
    c = addSegment(c, 'matrix');
    expect(c.segments[2]).toMatchObject({ start: 80, roles: ['gear'] });
    c = addSegment(c, 'strip');
    expect(c.segments[3]).toMatchObject({ start: 144, roles: ['ambient'] });
    expect(totalLeds(c)).toBe(160);
    expect(layoutProblem(c)).toBeNull();
  });
  it('edits, reorders and removes segments without touching the original', () => {
    const c0 = addSegment(base(), 'matrix');
    const c1 = updateSegment(c0, 1, { width: 32, roles: ['shift'], fill: 'centre' });
    expect(c1.segments[1]).toMatchObject({ width: 32, roles: ['shift'], fill: 'centre' });
    expect(c0.segments[1].width).toBe(8);
    const c2 = moveSegment(c1, 1, -1);
    expect(c2.segments.map((s) => s.kind)).toEqual(['matrix', 'strip']);
    expect(moveSegment(c2, 0, -1)).toBe(c2);
    const c3 = removeSegment(c2, 0);
    expect(c3.segments.map((s) => s.name)).toEqual(['Shift bar']);
  });
  it('validates like the server', () => {
    const c = base();
    expect(layoutProblem(updateSegment(addSegment(c, 'matrix'), 1, { start: 10 }))).toBe('Shift bar and Segment 2 overlap (LEDs 0..15 and 10..73).');
    expect(layoutProblem(updateSegment(c, 0, { start: 4095, length: 2 }))).toMatch(/limit/);
    expect(layoutProblem(updateSegment(c, 0, { length: 0 }))).toMatch(/at least one/);
    expect(layoutProblem(updateSegment(c, 0, { kind: 'matrix', width: 65 }))).toMatch(/1 to 64/);
    expect(layoutProblem({ ...c, enabled: true })).toMatch(/address/);
    expect(layoutProblem(updateSegment(c, 0, { device: 1 }))).toBe('Shift bar: no controller 2.');
    expect(layoutProblem({ ...c, segments: [] })).toBeNull();
  });
  it('handles several controllers: own chains, no cross-controller overlap', () => {
    let c = addDevice(base());
    expect(c.devices[1].name).toBe('WLED 2');
    c = updateDevice(c, 1, { host: '10.0.0.3', protocol: 'drgb' });
    c = addSegment(c, 'matrix', 1);
    expect(c.segments[1]).toMatchObject({ device: 1, start: 0 });
    expect([deviceLeds(c, 0), deviceLeds(c, 1), totalLeds(c)]).toEqual([16, 64, 80]);
    expect(layoutProblem(c)).toBeNull();
    expect(removeDevice(c, 1)).toBe(c);
    const d = removeDevice(addDevice(c), 1);
    expect(d).toBe(d);
    const e = removeDevice(removeSegment(c, 1), 1);
    expect(e.devices.length).toBe(1);
    expect(removeDevice(base(), 0).devices.length).toBe(1);
    // A device removed from the middle shifts later segments down.
    let f = addDevice(addDevice(base()));
    f = addSegment(f, 'strip', 2);
    f = removeDevice(f, 1);
    expect(f.segments[1].device).toBe(1);
  });
  it('draws the chain with gaps', () => {
    const c = updateSegment(addSegment(base(), 'matrix'), 1, { start: 20 });
    expect(chain(c, 0)).toEqual([{ start: 0, end: 16, seg: 0 }, { start: 16, end: 20, seg: null }, { start: 20, end: 84, seg: 1 }]);
  });
});

describe('lights behaviour options', () => {
  it('toggles flags and adds colour stops', () => {
    const s = base().segments[0];
    expect(toggleFlag(s, 'blue', false)).toEqual({ flags_hidden: ['blue'] });
    expect(toggleFlag({ ...s, flags_hidden: ['blue', 'yellow'] }, 'blue', true)).toEqual({ flags_hidden: ['yellow'] });
    const more = addStop(s).stops!;
    expect(more.length).toBe(4);
    expect(more[3].at).toBeCloseTo(0.9);
    expect(addStop({ ...s, stops: Array.from({ length: 8 }, (_, i) => ({ at: i / 8, colour: [0, 0, 0] as Rgb })) }).stops!.length).toBe(8);
  });
  it('has the same defaults as the server', () => {
    expect(SEGMENT_DEFAULTS).toMatchObject({ brightness: 255, pit_blink_ms: 500, ambient_level: 0.35, fill: 'start', gear_font: 'large', limit_colour: [0, 70, 255] });
  });
  it('round-trips through save', () => {
    let c = addSegment(addDevice(base()), 'matrix', 1);
    c = updateSegment(c, 0, { shift_start: 0.6, shift_full: 0.9, stops: [{ at: 0, colour: [1, 2, 3] }], limit_colour: [9, 9, 9], fill: 'edges' });
    c = updateSegment(c, 1, { flags_hidden: ['blue'], flag_colours: { yellow: [200, 200, 0] }, flag_blink: true, brightness: 100 });
    c = { ...c, enabled: true, devices: c.devices.map((d) => ({ ...d, host: 'x' })) };
    const back = withDefaults(JSON.parse(toSave(c)));
    expect(back).toEqual(c);
  });
  it('fills in options an older saved config lacks', () => {
    const old = { devices: [{ host: 'wled.local' }], segments: [{ name: 'Bar', kind: 'strip', start: 0, length: 24, role: 'shift' }] } as unknown as Partial<LightsConfig>;
    const c = withDefaults(old);
    expect(c.devices[0]).toEqual({ name: 'WLED', host: 'wled.local', protocol: 'ddp', port: 0 });
    expect(c.segments[0]).toMatchObject({ length: 24, brightness: 255, stops: SEGMENT_DEFAULTS.stops, device: 0 });
  });
  it('converts colours for the colour inputs', () => {
    expect(rgbHex([255, 140, 0])).toBe('#ff8c00');
    expect(hexRgb('#ff8c00')).toEqual([255, 140, 0]);
    expect(hexRgb('nope')).toEqual([0, 0, 0]);
  });
});

describe('lights priority list', () => {
  const panel = () => newSegment('matrix', 0, { roles: ['gear'] });
  it('adds roles: pit/flag/chequered in front of the fallback, others at the end, no repeats', () => {
    let s = panel();
    s = { ...s, ...addRole(s, 'pit') };
    expect(s.roles).toEqual(['pit', 'gear']);
    s = { ...s, ...addRole(s, 'flags') };
    expect(s.roles).toEqual(['pit', 'flags', 'gear']);
    expect(rolesText(s.roles)).toBe('Pit limiter → Flags → Gear');
    expect(addRole(s, 'pit').roles).toEqual(['pit', 'flags', 'gear']);
    expect(addRole(s, 'ambient').roles).toEqual(['pit', 'flags', 'gear', 'ambient']);
    const all: Segment['roles'] = ['pit', 'flags', 'chequered', 'shift', 'gear', 'ambient', 'off'];
    expect(addRole({ ...s, roles: all.slice(0, 6) }, 'off').roles).toEqual(all);
    expect(addRole({ ...s, roles: ['gear'] }, 'chequered').roles).toEqual(['chequered', 'gear']);
  });
  it('reorders and removes roles, keeping at least one', () => {
    const s = { ...panel(), roles: ['pit', 'flags', 'gear'] as Segment['roles'] };
    expect(moveRole(s, 1, -1).roles).toEqual(['flags', 'pit', 'gear']);
    expect(moveRole(s, 2, 1).roles).toEqual(['pit', 'flags', 'gear']);
    expect(moveRole(s, 0, -1).roles).toEqual(['pit', 'flags', 'gear']);
    expect(removeRole(s, 0).roles).toEqual(['flags', 'gear']);
    expect(removeRole({ ...s, roles: ['gear'] }, 0).roles).toEqual(['gear']);
    expect(s.roles, 'the original is untouched').toEqual(['pit', 'flags', 'gear']);
  });
  it('saves and loads a priority list and its hold', () => {
    let c = addSegment(base(), 'matrix');
    c = updateSegment(c, 1, { ...addRole(c.segments[1], 'pit'), hold_ms: 500 });
    c = updateSegment(c, 1, moveRole(c.segments[1], 0, 1));
    expect(c.segments[1].roles).toEqual(['pit', 'flags']);
    const body = JSON.parse(toSave(c));
    expect(body.segments[1]).toMatchObject({ roles: ['pit', 'flags'], hold_ms: 500 });
    expect(body.segments[1].role).toBeUndefined();
    expect(withDefaults(body)).toEqual(c);
  });
  it('reads a config saved with one role per segment', () => {
    const old = { segments: [{ kind: 'strip', start: 0, length: 16, role: 'pit' }, { kind: 'matrix', start: 16, role: 'flags' }] } as unknown as Partial<LightsConfig>;
    const c = withDefaults(old);
    expect(c.segments.map((s) => s.roles)).toEqual([['pit'], ['flags']]);
    expect('role' in c.segments[0]).toBe(false);
    expect(withDefaults({ segments: [{ kind: 'strip' }] } as unknown as Partial<LightsConfig>).segments[0].roles).toEqual(['shift']);
  });
});

describe('lights preview and status', () => {
  it('reads segments out of each controller’s frame', () => {
    const leds: Rgb[] = Array.from({ length: 64 + 256 }, () => [0, 0, 0]);
    leds[0] = [255, 0, 0];
    leds[64 + 15] = [0, 255, 0];
    const d = decodeLeds(leds.map((c) => c.map((v) => v.toString(16).padStart(2, '0')).join('')).join(''));
    expect(d.length).toBe(320);
    expect(segmentGrid(d, newSegment('matrix', 0))[0][0]).toEqual([255, 0, 0]);
    const wide = segmentGrid(d, newSegment('matrix', 64, { width: 32, height: 8, serpentine: false }));
    expect([wide.length, wide[0].length, wide[0][15]]).toEqual([8, 32, [0, 255, 0]]);
  });
  it('lifts dim colours for the screen', () => {
    expect(previewColour([64, 0, 32], 128)).toBe('rgb(128,0,64)');
  });
  it('says what it is doing', () => {
    const st: LightsStatus = { sending: false, can_send: true, testing: null, error: null, devices: [], packets: 0, frames_sent: 0, fps: 40, total_leds: 16 };
    const c = base();
    expect(statusText(st, c).text).toMatch(/address under Controllers/);
    expect(statusText(st, { ...c, segments: [] }).text).toMatch(/Add a strip/);
    const sending = { ...st, sending: true, devices: [{ sending: true, address: '10.0.0.5:4048', error: null, leds: 16 }, { sending: true, address: '10.0.0.6:21324', error: null, leds: 128 }] };
    expect(statusText(sending, c).text).toBe('Sending 16 LEDs at 40 fps → 10.0.0.5:4048, 10.0.0.6:21324');
    expect(statusText({ ...sending, testing: 'lap' }, c).text).toBe('Simulated lap → 10.0.0.5:4048, 10.0.0.6:21324');
    expect(statusText({ ...st, testing: 'pattern' }, c).text).toBe('Test pattern in the preview');
    expect(statusText({ ...st, can_send: false }, c).kind).toBe('off');
    expect(statusText({ ...st, error: 'Cannot find x' }, c).kind).toBe('bad');
  });
});

describe('lights route', () => {
  it('has its own page under Car', () => {
    const car = NAV.find((s) => s.label === 'Car');
    expect(car?.items.some((i) => i.href === '#/lights' && i.label === 'Lights')).toBe(true);
  });
});
