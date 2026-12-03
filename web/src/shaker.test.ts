import { describe, expect, it } from 'vitest';
import { carLabel, channelName, profileText, meterPct, mixLabel, statusText, type ShakerConfig, type ShakerStatus } from './shaker';

const cfg: ShakerConfig = { enabled: true, muted: false, master: 35, device: 'sink', channels: ['front', 'rear'], mono: false, effects: [] };
const st = (p: Partial<ShakerStatus>): ShakerStatus => ({ state: 'idle', error: null, device: null, levels: [], effects: {}, driving: false, ...p });

describe('shaker page helpers', () => {
  it('names channels', () => {
    expect([channelName(0, 2), channelName(1, 2)]).toEqual(['Left', 'Right']);
    expect(channelName(3, 4)).toBe('Rear right');
    expect(channelName(9, 10)).toBe('Channel 10');
  });
  it('reads the front/rear mix like the server weights it', () => {
    expect(mixLabel(100)).toBe('Front only');
    expect(mixLabel(0)).toBe('Rear only');
    expect(mixLabel(50)).toBe('Front + rear');
    expect(mixLabel(70)).toBe('More front (rear 60%)');
    expect(mixLabel(25)).toBe('More rear (front 50%)');
  });
  it('scales meters so quiet signals still show', () => {
    expect(meterPct(0)).toBe(0);
    expect(meterPct(NaN)).toBe(0);
    expect(meterPct(0.25)).toBe(50);
    expect(meterPct(2)).toBe(100);
  });
  it('says why it is not playing', () => {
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
