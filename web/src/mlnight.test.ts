import { describe, expect, it } from 'vitest';
import { resetLine, resetStats, resetText, abText, chartByGen, lapsOf, milestoneMarks, milestoneRows, MILESTONES, type Milestone, endText, endTone, episodeRow, fmtDist, fmtLap, genColor, genLine, lastNightLine, modelLabel, stateLine, summaryLine, variationText, type Episode, type Gen, type GenView, type NightSettings, type NightView } from './mlnight';

const ep = (o: Partial<Episode> = {}): Episode => ({
  id: 1, night_ms: 0, model: '/m/2026-12-04/ac-road_america-default-ks_mazda_mx5_cup.rl.pt', combo: 'ac-road_america-default-ks_mazda_mx5_cup',
  started_ms: new Date(2026, 11, 5, 1, 23).getTime(), ended_ms: new Date(2026, 11, 5, 1, 24, 5).getTime(),
  end: 'off_track', end_label: 'off track', reason: 'driver: off track: 1.2 m past the left edge', engaged: true, distance_m: 812.4, lap_ms: null, lap_valid: null, ...o,
});

const settings: NightSettings = { enabled: true, start: '01:00', end: '07:00', give_up_after: 3, model: null, explore: 1, learn_every: 10, ab_episodes: 5, learn_minutes: 15, gpu: '3070' };
const view: NightView = { state: 'driving', doing: 'Episode 3: driving', night_ms: 1, episodes: 2, fails: 0, stopped_until_ms: null, stopped_reason: null, last_end: null, controls_switched: false };

describe('night training episodes', () => {
  it('formats a row', () => {
    const now = new Date(2026, 11, 5, 9, 0);
    expect(episodeRow(ep(), now)).toEqual({
      when: '01:23', model: '2026-12-04 · ac-road_america-default-ks_mazda_mx5_cup', end: 'off track: 1.2 m past the left edge', dist: '812 m', lap: '–', len: '1:05',
    });
    expect(episodeRow(ep({ engaged: false, end: 'no_take_over' }), now).dist).toBe('did not drive');
    expect(episodeRow(ep({ lap_ms: 152_345, lap_valid: false }), now).lap).toBe('2:32.345 (invalid)');
    expect(fmtDist(2345)).toBe('2.35 km');
    expect(fmtLap(61_005)).toBe('1:01.005');
    expect(modelLabel('x.rl.pt')).toBe('x');
    expect(modelLabel('/m/2026-12-02-sim3/work/rl/ac-x.rl.pt')).toBe('2026-12-02-sim3 · ac-x');
    expect(modelLabel('/m/night/ac-x/gen-003/work/rl/ac-x.rl.pt')).toBe('night gen-003');
    expect(modelLabel('/m/night/ac-x/distill-001/work/rl/ac-x.rl.pt')).toBe('night distill-001');
    expect(episodeRow(ep({ end: 'no_telemetry', end_label: 'no telemetry', reason: 'driver: telemetry stale (900 ms old)' }), now).end).toBe('no telemetry: telemetry stale (900 ms old)');
  });

  it('sums up and tones by how it ended', () => {
    const eps = [ep(), ep({ end: 'time', end_label: 'time', distance_m: 4000, lap_ms: 151_000, lap_valid: true }), ep({ end: 'start_failed', engaged: false, distance_m: null })];
    expect(summaryLine(eps)).toBe('3 episodes · 2 drove · furthest 4.00 km · 1 lap, best 2:31.000');
    expect(summaryLine([])).toBe('No episodes yet.');
    expect(endTone('real_input')).toBe('stop');
    expect(endTone('no_telemetry')).toBe('bad');
    expect(endTone('pad_not_read')).toBe('bad'); // #357: AC never moved under the pad
    const stuck: Episode = { id: 1, night_ms: 0, model: 'm', combo: 'c', started_ms: 0, ended_ms: 41000, end: 'pad_not_read', end_label: 'pad not read', reason: 'driver: no telemetry for 201 ms; asked for throttle for 34 s and the car never moved (the game read gas 0.00, brake 1.00, 0 km/h)', engaged: true, distance_m: 0, lap_ms: null, lap_valid: null };
    expect(endText(stuck)).toBe('pad not read: no telemetry for 201 ms; asked for throttle for 34 s and the car never moved (the game read gas 0.00, brake 1.00, 0 km/h)');
  });

  it('says what the loop is doing', () => {
    expect(stateLine(view, settings)).toEqual({ text: 'Driving · Episode 3: driving', tone: 'on' });
    expect(stateLine(view, { ...settings, enabled: false })).toEqual({ text: 'Off', tone: 'off' });
    expect(stateLine({ ...view, state: 'off', doing: 'Off.' }, settings)).toEqual({ text: 'On · not started yet', tone: 'wait' });
    expect(stateLine({ ...view, state: 'recovering', doing: '' }, settings)).toEqual({ text: 'Recovering', tone: 'warn' });
  });
});

describe('last night', () => {
  it('shows why a night never started, the next morning', () => {
    const now = new Date(2026, 11, 6, 9, 0);
    const l = { night_ms: new Date(2026, 11, 6, 1, 0).getTime(), started_ms: null, ended_ms: new Date(2026, 11, 6, 7, 0).getTime(), episodes: 0, why: 'x', text: 'never started — AC: use the laptrace RL controls first' };
    expect(lastNightLine(l, now)).toBe('Last night: never started — AC: use the laptrace RL controls first');
    expect(lastNightLine(null, now)).toBe('');
    expect(lastNightLine(l, new Date(2026, 11, 8, 9, 0))).toMatch(/^Night of .*6: never started/);
  });
});

describe('generations (#357 phase 2)', () => {
  const r = (d: number, seed = 1) => ({ var: { seed, temp: 1, handover_kmh: 45 }, distance_m: d, lap_ms: null });
  const gen = (o: Partial<Gen> = {}): Gen => ({ n: 1, model: 'm', dir: 'd', parent: 0, created_ms: 1, status: 'trial', why: 'w', ab_champion: [r(70), r(69.5)], ab_self: [r(300)], ...o });
  const gv = (o: Partial<GenView> = {}): GenView => ({ champion: 0, champion_model: 'm', trial: null, training: null, learn_in: 4, cannot_learn: null, last: null, gens: [], ...o });

  it('says which generation drives and what comes next', () => {
    expect(genLine(gv())).toBe('Gen 0 drives · learns again in 4 episodes');
    expect(genLine(gv({ learn_in: 1 }))).toBe('Gen 0 drives · learns again in 1 episode');
    expect(genLine(gv({ learn_in: 0 }))).toBe('Gen 0 drives · learns after this episode');
    expect(genLine(gv({ champion: 2, trial: [3, 1, 5], learn_in: null }))).toBe('Gen 2 drives · gen 3 on trial: 1/5');
    expect(genLine(gv({ training: 3 }))).toBe('Gen 0 drives · learning gen 3');
    expect(genLine(gv({ learn_in: null, cannot_learn: 'not a run' }))).toBe('Gen 0 drives · no learning: not a run');
    expect(genLine(null)).toBe('');
  });

  it('shows an A/B and how an attempt varied', () => {
    expect(abText(gen())).toBe('70 m → 300 m (1/2)');
    expect(abText(gen({ ab_self: [] }))).toBe('70 m → … (0/2)');
    expect(abText(gen({ ab_champion: [] }))).toBe('–');
    expect(variationText(ep({ gen: 0, seed: 12345, temp: 1, handover_kmh: 47.4 }))).toBe('seed 12345 · ×1.0 · 47 km/h');
    expect(variationText(ep({ gen: 0, seed: null, temp: 0, handover_kmh: null }))).toBe('none');
    expect(variationText(ep())).toBe('–');
  });

  it('charts the distance per episode by generation', () => {
    const eps = [ep(), ep({ gen: 0, distance_m: 70 }), ep({ gen: 1, distance_m: 410, trial: true }), ep({ gen: 0, engaged: false, distance_m: null })];
    const d = chartByGen(eps);
    expect(d.x).toEqual([1, 2, 3, 4]);
    expect(d.gens).toEqual([null, 0, 1]);
    expect(d.ys).toEqual([[812.4, null, null, null], [null, 70, null, 0], [null, null, 410, null]]);
    expect(genColor(0)).toBe('--a');
    expect(genColor(1)).toBe('--b');
    expect(genColor(null)).toBe('--muted');
    expect(genColor(9)).toBe(genColor(1));
  });
});

const mile = (o: Partial<Milestone>): Milestone => ({
  id: 1, combo: 'c', kind: 'dist_500', label: 'first 500 m', text: 'First 500 m: 612 m (gen 2)', episode_id: 2, gen: 2, model: 'm',
  at_ms: new Date(2026, 11, 6, 1, 40).getTime(), value: 612, pb_ms: null, lap_id: null, log_path: null, video_id: null, ...o,
});

describe('night training milestones', () => {
  it('lists every milestone, reached or not', () => {
    const now = new Date(2026, 11, 6, 9, 0);
    const rows = milestoneRows([mile({}), mile({ id: 2, kind: 'pb_5', value: 94_000, gen: 3 }), mile({ id: 3, kind: 'first_lap', value: 1, gen: null })], now);
    expect(rows).toHaveLength(MILESTONES.length);
    expect(rows[0]).toEqual({ kind: 'dist_500', label: 'First 500 m', done: true, detail: '612 m · 01:40 · gen 2' });
    expect(rows[1]).toMatchObject({ kind: 'dist_1k', done: false, detail: 'not yet' });
    expect(rows[3].detail).toBe('01:40');
    expect(rows.find((r) => r.kind === 'pb_5')?.detail).toBe('1:34.000 · 01:40 · gen 3');
  });

  it('marks the chart at the episode that reached them, several in one', () => {
    const eps = [ep({ id: 10, distance_m: 70 }), ep({ id: 11, distance_m: 2600, laps: 1 }), ep({ id: 12, distance_m: 90 })];
    const marks = milestoneMarks(eps, [
      mile({ episode_id: 11, kind: 'first_lap', text: 'First full lap' }), mile({ episode_id: 11, kind: 'dist_500', text: 'First 500 m' }),
      mile({ episode_id: 99, kind: 'dist_1k' }), // not on the chart
    ]);
    expect(marks).toEqual([{ x: 2, y: 2600, label: '500 m, lap', text: 'First 500 m\nFirst full lap' }]);
  });

  it('counts laps, one for an older row with only a lap time', () => {
    expect(lapsOf(ep({ laps: 4 }))).toBe(4);
    expect(lapsOf(ep({ lap_ms: 95_000 }))).toBe(1);
    expect(lapsOf(ep())).toBe(0);
  });
});

describe('how each episode was reset (in AC or by relaunching it)', () => {
  it('labels the start and its time', () => {
    expect(resetText(ep())).toBe('–');
    expect(resetText(ep({ reset: 'launch', reset_ms: null }))).toBe('AC started');
    expect(resetText(ep({ reset: 'in_game', reset_ms: 4_230 }))).toBe('in AC · 4.2 s');
    expect(resetText(ep({ reset: 'fallback', reset_ms: 61_000 }))).toBe('relaunch (fallback) · 61.0 s');
  });

  it('averages the time back on track, in AC vs relaunching', () => {
    const eps = [ep({ reset: 'launch' }), ep({ reset: 'in_game', reset_ms: 4000 }), ep({ reset: 'in_game', reset_ms: 5000 }), ep({ reset: 'relaunch', reset_ms: 44_000 }), ep({ reset: 'scheduled', reset_ms: 48_000 }), ep({ reset: 'drive_on', reset_ms: 900 })];
    expect(resetStats(eps)).toEqual({ in_ac: { n: 2, avg_s: 4.5 }, relaunch: { n: 2, avg_s: 46 } });
    expect(resetLine(eps)).toBe('Back on track: 4.5 s restarting in AC (2) · 46 s relaunching AC (2)');
    expect(resetLine([ep()])).toBe('');
  });
});
