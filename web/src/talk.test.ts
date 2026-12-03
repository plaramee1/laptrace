import { describe, expect, it } from 'vitest';
import { bindingLabel, isTalkNotice, loadTalk, micBlocked, micLabel, newPresses, noticeStatus, padHeld, padName, pickMic, recordingType, serverIdle, serverMicOptions, type ServerTalk } from './talk';

const btns = (...down: number[]) => Array.from({ length: 12 }, (_, i) => ({ pressed: down.includes(i) }));
const MOZA = 'Gudsen MOZA R9 Base (Vendor: 346e Product: 0006)';

describe('talk prefs', () => {
  it('survive bad JSON and bad bindings', () => {
    expect(loadTalk(null)).toEqual({ binding: null, micId: '' });
    expect(loadTalk('{nope')).toEqual({ binding: null, micId: '' });
    expect(loadTalk('{"binding":{"kind":"gamepad","id":"x","index":-1}}').binding).toBeNull();
    expect(loadTalk('{"binding":{"kind":"key","code":""}}').binding).toBeNull();
  });
  it('round-trip a wheel button and a key', () => {
    const pad = { binding: { kind: 'gamepad' as const, id: MOZA, index: 7 }, micId: 'abc' };
    expect(loadTalk(JSON.stringify(pad))).toEqual(pad);
    expect(loadTalk('{"binding":{"kind":"key","code":"KeyT"}}').binding).toEqual({ kind: 'key', code: 'KeyT' });
  });
});

describe('labels', () => {
  it('name the wheel and the button from 1', () => {
    expect(padName(MOZA)).toBe('Gudsen MOZA R9 Base');
    expect(padName('346e-0006-Gudsen MOZA R9 Base')).toBe('Gudsen MOZA R9 Base');
    expect(bindingLabel({ kind: 'gamepad', id: MOZA, index: 7 })).toBe('Gudsen MOZA R9 Base button 8');
    expect(bindingLabel({ kind: 'key', code: 'KeyT' })).toBe('key T');
    expect(bindingLabel({ kind: 'key', code: 'Space' })).toBe('key Space');
    expect(bindingLabel(null)).toBe('no talk button');
  });
  it('number microphones without labels', () => {
    expect(micLabel({ deviceId: 'a', label: '' }, 1)).toBe('Microphone 2');
  });
});

describe('microphone choice', () => {
  const onboard = { deviceId: 'default', label: 'Default' };
  const analog = { deviceId: 'a1', label: 'Starship/Matisse HD Audio Controller Analog Stereo' };
  const prox = { deviceId: 'px', label: 'PRO X Mono' };
  it('is empty with no microphone', () => expect(pickMic([], 'px')).toBe(''));
  it('keeps the saved one while it is plugged in', () => expect(pickMic([onboard, analog, prox], 'a1')).toBe('a1'));
  it('prefers the PRO X / Logitech headset otherwise', () => {
    expect(pickMic([onboard, analog, prox], 'gone')).toBe('px');
    expect(pickMic([onboard, { deviceId: 'lg', label: 'Logitech G Pro X Gaming Headset' }], '')).toBe('lg');
  });
  it('falls back to the default device', () => expect(pickMic([analog, onboard], '')).toBe('default'));
});

describe('gamepad buttons', () => {
  it('finds a fresh press, not a button already held', () => {
    const before = new Map([[MOZA, [3]]]);
    expect(newPresses(before, [{ id: MOZA, buttons: btns(3) }])).toBeNull();
    expect(newPresses(before, [null, { id: MOZA, buttons: btns(3, 9) }])).toEqual({ id: MOZA, index: 9 });
    expect(newPresses(new Map(), [{ id: 'pad', buttons: btns(0) }])).toEqual({ id: 'pad', index: 0 });
  });
  it('reads the bound button only on the bound device', () => {
    const b = { kind: 'gamepad' as const, id: MOZA, index: 9 };
    expect(padHeld(b, [{ id: MOZA, buttons: btns(9) }])).toBe(true);
    expect(padHeld(b, [{ id: 'other', buttons: btns(9) }])).toBe(false);
    expect(padHeld(b, [{ id: MOZA, buttons: btns(1) }])).toBe(false);
    expect(padHeld({ kind: 'key', code: 'KeyT' }, [{ id: MOZA, buttons: btns(9) }])).toBe(false);
  });
});

describe('microphone access', () => {
  it('needs localhost (a secure context)', () => {
    expect(micBlocked(false, false, '192.168.1.20:8420')).toMatch(/localhost:8420/);
    expect(micBlocked(true, false, 'localhost:8420')).toMatch(/no microphone access/);
    expect(micBlocked(true, true, 'localhost:8420')).toBeNull();
  });
  it('records opus when the browser can', () => {
    expect(recordingType(() => true)).toBe('audio/webm;codecs=opus');
    expect(recordingType((t) => t === 'audio/ogg;codecs=opus')).toBe('audio/ogg;codecs=opus');
    expect(recordingType(() => false)).toBe('');
  });
});

describe('server push-to-talk', () => {
  const dev = 'usb-Gudsen_MOZA_R5_Base_27003E000551333234343336-if02-event-joystick';
  const talk: ServerTalk = {
    binding: { device: dev, code: 292, label: 'Gudsen MOZA R5 Base button 5' },
    mic: '',
    devices: [{ name: dev, label: 'Gudsen MOZA R5 Base' }],
    learning: false,
    listening: false,
  };
  it('picks its notices out of the engineer messages', () => {
    expect(isTalkNotice({ kind: 'talk_listening' })).toBe(true);
    expect(isTalkNotice({ kind: 'answer' })).toBe(false);
    expect(isTalkNotice({ kind: 'spotter' })).toBe(false);
  });
  it('shows listening, thinking, heard and errors', () => {
    expect(noticeStatus('talk_listening', 'listening…')).toEqual({ text: 'listening…', cls: 'live' });
    expect(noticeStatus('talk_thinking', '…')).toEqual({ text: '…', cls: 'muted' });
    expect(noticeStatus('talk_heard', '“Gap?” → Power ahead +1.4')).toEqual({ text: '“Gap?” → Power ahead +1.4', cls: '' });
    expect(noticeStatus('talk_error', 'Engineer could not hear: voice not running')?.cls).toBe('warn');
    expect(noticeStatus('talk_idle', '')).toBeNull();
  });
  it('says when the wheel is off', () => {
    expect(serverIdle(talk)).toEqual({ text: 'Hold Gudsen MOZA R5 Base button 5 to ask', cls: 'muted' });
    expect(serverIdle({ ...talk, devices: [] })).toEqual({ text: 'Gudsen MOZA R5 Base not found: wheel off?', cls: 'warn' });
  });
  it('offers Automatic first, naming what it picks', () => {
    const src = [{ name: 'onboard', label: 'Built-in Audio' }, { name: 'prox', label: 'PRO X Mono' }];
    expect(serverMicOptions(src, 'prox')).toEqual([{ value: '', label: 'Auto: PRO X Mono' }, { value: 'onboard', label: 'Built-in Audio' }, { value: 'prox', label: 'PRO X Mono' }]);
    expect(serverMicOptions([], null)).toEqual([{ value: '', label: 'Auto' }]);
  });
});
