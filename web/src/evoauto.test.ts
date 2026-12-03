import { describe, expect, it } from 'vitest';
import { current, describeStep, editable, mismatches, parseEdit, pitLine, statusLine, strip, usedLine, type AutoConfig, type AutoProgress, type Used } from './evoauto';

const used: Used = { mode: 'PRACTICE', event: 'Laguna Seca GP Time Attack Practice', length: '600 seconds', time: '10:45', car: 'ks_mazda_mx5_nd_cup', weather: 'CLEAR', opponents: 0, car_guid: '440d059f-e70d-b3fc-717c-f009b552b993', scene: 'laguna_seca' };

function prog(o: Partial<AutoProgress> = {}): AutoProgress {
  return { started_ms: 1000, test: false, auto: true, stage: 'launched', doing: 'Waiting for EVO\'s main menu', step: 0, steps: 3, keys_sent: 0, stopped: null, finished: false, log: null, used: null, checks: [], notes: [], ...o };
}

const states = (c: { state: string }[]) => c.map((x) => x.state);

describe('evo auto-start strip', () => {
  it('follows the run', () => {
    expect(strip(null, false, null, false, null).map((c) => c.label)).toEqual(['Launched', 'Menu', 'Auto-start off', 'In session']);
    expect(states(strip(null, true, null, false, null))).toEqual(['todo', 'todo', 'todo', 'todo']);
    expect(states(strip(prog(), true, 1000, true, null))).toEqual(['done', 'now', 'todo', 'todo']);
    expect(states(strip(prog({ stage: 'keys', step: 2 }), true, 1000, true, null))).toEqual(['done', 'done', 'now', 'todo']);
    expect(states(strip(prog({ stage: 'session', finished: true, keys_sent: 2 }), true, 1000, true, null))).toEqual(['done', 'done', 'done', 'done']);
  });

  it('shows where it stopped', () => {
    expect(states(strip(prog({ stage: 'keys', finished: true, stopped: 'EVO is not the active window (firefox).' }), true, 1000, true, null))).toEqual(['done', 'done', 'stopped', 'todo']);
    expect(states(strip(prog({ finished: true, stopped: 'EVO\'s main menu did not show up within 300 s.' }), true, 1000, true, null))).toEqual(['done', 'stopped', 'todo', 'todo']);
    // The player started the session themselves during the settle delay
    expect(states(strip(prog({ stage: 'session', finished: true, stopped: 'EVO is already starting a session.' }), true, 1000, true, null))).toEqual(['done', 'done', 'stopped', 'done']);
  });

  it('with auto-start off, still shows menu and session', () => {
    const p = prog({ auto: false, stage: 'menu' });
    expect(states(strip(p, false, 1000, true, null))).toEqual(['done', 'done', 'off', 'todo']);
    expect(states(strip(p, false, 1000, true, { connected: true, game: 'evo', graphics: { status: 2 } }))).toEqual(['done', 'done', 'off', 'done']);
  });

  it('ignores a run from an earlier launch', () => {
    expect(current(prog({ started_ms: 1000 }), 5000)).toBeNull();
    expect(current(prog({ started_ms: 5200 }), 5000)).not.toBeNull();
    expect(current(prog({ started_ms: 1000, test: true }), 5000)).not.toBeNull();
  });
});

describe('evo auto-start text', () => {
  it('says what it does and why it stopped', () => {
    expect(statusLine(null)).toBe('');
    expect(statusLine(prog({ stage: 'keys', step: 2, doing: 'Drive\'s page opens (wait for singleplayer.html)' }))).toBe('Step 2/3: Drive\'s page opens (wait for singleplayer.html)…');
    expect(statusLine(prog({ stopped: 'You touched a wheel button on MOZA R5 Base (wheel), so auto-start stopped.', finished: true }))).toMatch(/^Auto-start stopped: You touched/);
    expect(statusLine(prog({ stage: 'session', finished: true, keys_sent: 2 }))).toBe('In session: 2 keys sent.');
    expect(statusLine(prog({ test: true, stage: 'menu', doing: 'Switch to EVO now: keys in 5 s' }))).toBe('Test: Switch to EVO now: keys in 5 s…');
  });

  it('says what EVO used and what it did not honour', () => {
    expect(usedLine(used)).toBe('Laguna Seca GP Time Attack Practice · ks_mazda_mx5_nd_cup · Clear · 10:45 · 600 seconds');
    expect(usedLine({ ...used, weather: 'HEAVY_RAIN', opponents: 9, car_name: 'Mazda MX-5 Cup' })).toBe('Laguna Seca GP Time Attack Practice · Mazda MX-5 Cup · Heavy rain · 10:45 · 600 seconds · 9 AI');
    expect(mismatches([{ what: 'weather', wanted: 'Rain', got: 'Clear', ok: false }, { what: 'track', wanted: 'Laguna Seca GP', got: 'Laguna Seca GP Time Attack Practice', ok: true }])).toEqual(['weather: picked Rain, EVO used Clear']);
  });

  it('describes and edits the steps', () => {
    expect(describeStep({ key: 'enter', note: 'Drive' })).toBe('Drive: press enter');
    expect(describeStep({ key: 'enter', delay_ms: 2500, note: 'Start' })).toBe('Start: press enter after 2.5 s');
    expect(describeStep({ wait: 'singleplayer.html' })).toBe('wait for singleplayer.html');
    const c: AutoConfig = { enabled: true, settle_ms: 3000, menu_timeout_s: 300, timeout_s: 60, steps: [{ key: 'enter' }], tuned: false };
    const text = editable(c);
    expect(text).not.toContain('enabled');
    expect(parseEdit(text, true)).toEqual(c);
    expect(() => parseEdit('{', true)).toThrow(/Not JSON/);
    expect(() => parseEdit('{"settle_ms": 1}', true)).toThrow(/steps/);
  });

  it('describes the pit-lane tries and which key worked', () => {
    expect(describeStep({ try: [['enter'], ['up', 'enter']], delay_ms: 2500, note: 'Drive out of the pit lane', session: true }))
      .toBe('Drive out of the pit lane: try enter, then up + enter until the car is on track after 2.5 s');
    expect(pitLine(null, false)).toBe('');
    expect(pitLine(prog({ pit_key: null, pit_tried: 5 }), false)).toBe('');
    expect(pitLine(prog({ pit_key: ['enter'], pit_tried: 1, pit_saved: false }), true)).toBe('Pit-lane key that worked: enter (1 tried).');
    expect(pitLine(prog({ pit_key: ['up', 'enter'], pit_tried: 3, pit_saved: true }), false))
      .toBe('Pit-lane key that worked: up + enter (3 tried). Saved as the first to try next time. Set "tuned": true in the steps once you are happy with it.');
  });
});
