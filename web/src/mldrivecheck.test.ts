import { describe, expect, it } from 'vitest';
import type { ArmView, Model } from './mldrive';
import { alertTitle, alertTracker, inputAlert, modelInUse, modelOptions, spoken } from './mldrivecheck';

const STEER = 'steering is not reaching the game: check the GAMEPAD tab steer binding and that the wheel is not also bound to steering (asked +0.38 for 0.4 s, the game read +0.00)';

function view(phase: ArmView['phase'], reason: string | null, driverReason: string | null = null): ArmView {
  return {
    phase, countdown_s: null, left_s: null, max_s: 120, reason, focused: null, window: null, driver_seen_ms: null,
    driver: driverReason ? { state: 'disarmed', reason: driverReason } : null,
  };
}

describe('the pad not reaching the game', () => {
  it('finds the stop reason, from the switch or the driver', () => {
    expect(inputAlert(view('off', `driver: ${STEER}`))).toBe(STEER);
    expect(inputAlert(view('off', null, STEER))).toBe(STEER);
    expect(inputAlert(view('off', 'driver: off track: 0.8 m past the left edge'))).toBeNull();
    expect(inputAlert(null)).toBeNull();
  });

  it('also shows AC not reading the pad at all (#357)', () => {
    const r = "AC is not reading the laptrace virtual pad: check RL driver → Setup, AC controls: the laptrace RL preset skips AC's start menu (asked throttle 1.00 for 5.0 s at 0 km/h; the game read gas 0.00, brake 1.00)";
    expect(inputAlert(view('off', `driver: ${r}`))).toBe(r);
    const t = alertTitle(r);
    expect(t.title).toBe('AC is not reading the laptrace virtual pad');
    expect(t.check).toBe("Check RL driver → Setup, AC controls: the laptrace RL preset skips AC's start menu");
    expect(spoken(r)).not.toContain('1.00');
  });

  it('splits it into what happened and what to check, and says it without numbers', () => {
    const t = alertTitle(STEER);
    expect(t.title).toBe('Steering is not reaching the game');
    expect(t.check).toBe('Check the GAMEPAD tab steer binding and that the wheel is not also bound to steering');
    expect(spoken(STEER)).not.toContain('0.38');
  });

  it('shows it, says each new stop once, not one from before the page opened', () => {
    const t = alertTracker();
    expect(t(view('off', `driver: ${STEER}`))).toEqual({ show: STEER, say: null });
    expect(t(view('armed', null)).show).toBeNull();
    const again = t(view('off', `driver: ${STEER}`));
    expect(again.show).toBe(STEER);
    expect(again.say).toContain('Steering is not reaching the game');
    expect(t(view('off', `driver: ${STEER}`)).say).toBeNull();
  });
});

describe('model choice', () => {
  const m = (path: string, combo: string, mtime: number): Model => ({ path, combo, dir: path.split('/')[2], label: path, mtime });
  const list = [
    m('/m/2026-12-02-sim3/work/rl/evo-kyalami-gp-ferrari_296_gt3.rl.pt', 'evo-kyalami-gp-ferrari_296_gt3', 30),
    m('/m/2026-12-02/work/rl/ac-lilski_road_america-default-ks_mazda_mx5_cup.rl.pt', 'ac-lilski_road_america-default-ks_mazda_mx5_cup', 20),
    m('/m/2026-12-02/work/rl/evo-kyalami-gp-ferrari_296_gt3.rl.pt', 'evo-kyalami-gp-ferrari_296_gt3', 10),
  ];

  it('defaults to automatic and cannot pick another combo while a game is live', () => {
    const o = modelOptions(list, 'evo-kyalami-gp-ferrari_296_gt3');
    expect(o[0].value).toBe('');
    expect(o[0].label).toContain('newest finished model');
    const ra = o.find((x) => x.value.includes('road_america'));
    expect(ra?.disabled).toBe(true);
    expect(ra?.label).toContain('other car/track');
    expect(o.filter((x) => x.value.includes('kyalami')).every((x) => !x.disabled)).toBe(true);
    expect(o[1].value).toContain('kyalami'); // the live combo's models first
  });

  it('lists everything with no game live', () => {
    expect(modelOptions(list, null).every((x) => !x.disabled)).toBe(true);
  });

  it('reads the model drive.py chose from its output', () => {
    const lines = ['$ python -m laptrace_ml.drive live', 'model /m/2026-12-02/work/rl/x.rl.pt (newest finished run for x)', 'data  /m/d', 'waiting: in the pits'];
    expect(modelInUse(lines)).toBe('/m/2026-12-02/work/rl/x.rl.pt (newest finished run for x)');
    expect(modelInUse(['waiting'])).toBeNull();
  });
});
