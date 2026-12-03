import { describe, expect, it } from 'vitest';
import type { EvoCar, EvoTrack, LaunchStatus } from './evomods';
import type { AutoProgress } from './evoauto';
import { active, drive, driveButton, plan, tiles, type Calls } from './phonelaunch';
import type { Combo, Stars } from './stars';

const stats = { km: 0, laps: 0, sessions: 0, best: [], races: 0, wins: 0, podiums: 0, dnfs: 0, last_driven: null };
const car = (id: string, name: string, guid: string | null, selected = false): EvoCar => ({ id, name, brand: '', year: 2024, class: 'GT3', mass_kg: null, guid, selected, stats });
const track = (name: string, layout: string, writable = true): EvoTrack => ({
  key: `${name}|${layout}`, name, layout, event: '', nation: '', continent: '', max_drivers: 16, length_m: 4000, seen: true, source: 'save', writable, map: null,
});
const list = [track('Kyalami', 'GP'), track('Monza', 'GP'), track('Imola', 'GP', false)];
const status: LaunchStatus = {
  running: false, launched_at: null, saved_dir: '', content: { found: true, trusted: true, build_id: null, note: null },
  cars: [car('bmw', 'BMW M4 GT3 Evo', 'g-bmw', true), car('fer', 'Ferrari 296 GT3', 'g-fer'), car('f1', 'F2004', null)],
  car_note: null,
  modes: [
    { mode: 'practice', found: true, byte_exact: true, tracks: list, current: { track: 'Monza|GP', laps: null, opponents: null, time: [14, 30] }, max_drivers: 20 },
    { mode: 'race', found: true, byte_exact: true, tracks: list, current: { track: 'Kyalami|GP', laps: 5, opponents: 9, time: [15, 0] }, max_drivers: 20 },
  ],
  last_mode: 'practice', weather: 0, weather_names: ['Clear', 'Few clouds', 'Overcast'], backups: [],
};
const race: Combo = { mode: 'race', car_id: 'fer', car: 'old-guid', track: 'Monza|GP', weather: 2, time: '09:15', laps: 8, opponents: 11 };
const st = (o: Partial<Stars> = {}): Stars => ({ cars: [], tracks: [], favourites: [], last: null, ...o });

function fake(s: LaunchStatus, fail?: string) {
  const calls: [string, unknown][] = [];
  const api: Calls = {
    status: async () => s,
    post: async <T>(url: string, body?: unknown) => {
      calls.push([url, body]);
      if (url === fail) throw new Error('refused');
      return { launched_at: 42 } as T;
    },
    remember: (c) => calls.push(['remember', c]),
  };
  return { api, calls };
}

describe('tiles', () => {
  it('Continue first, then favourites; with neither, what EVO is on', () => {
    expect(tiles(status, st({ last: race, favourites: [{ id: 3, name: 'Monza night', combo: race, created_ms: 1 }] })).map((t) => [t.key, t.label])).toEqual([['last', 'Continue'], ['fav3', 'Monza night']]);
    for (const none of [null, st()]) {
      const t = tiles(status, none);
      expect(t.map((x) => x.label)).toEqual(['As in EVO']);
      expect(t[0].combo).toMatchObject({ mode: 'practice', car_id: 'bmw', track: 'Monza|GP', time: '14:30' });
    }
  });
});

describe('tile to launch', () => {
  it('writes the whole combo, with the car\'s GUID of today', async () => {
    const { api, calls } = fake(status);
    const r = await drive(race, api);
    expect(calls).toEqual([
      ['/api/evo/prepare', { mode: 'race', track: 'Monza|GP', car: 'g-fer', laps: 8, opponents: 11, weather: 2, time: '09:15' }],
      ['/api/evo/launch', undefined],
      ['remember', { ...race, car: 'g-fer' }],
    ]);
    expect(r.status.launched_at).toBe(42);
    expect(r.notes).toEqual([]);
    expect(r.combo).toEqual({ ...race, car: 'g-fer' });
  });

  it('only what differs from EVO\'s saves; nothing at all when they match', async () => {
    expect(plan(status, { mode: 'practice', car_id: 'bmw', track: 'Kyalami|GP' }).prepare).toEqual({ mode: 'practice', track: 'Kyalami|GP' });
    const { api, calls } = fake(status);
    await drive({ mode: 'practice', car_id: 'bmw', track: 'Monza|GP', weather: 0, time: '14:30' }, api);
    expect(calls.map((c) => c[0])).toEqual(['/api/evo/launch', 'remember']);
    // the mode alone is a change
    expect(plan(status, { mode: 'race' }).prepare).toEqual({ mode: 'race' });
  });

  it('says what EVO cannot take, and shows what it will drive instead', () => {
    const p = plan(status, { mode: 'practice', car_id: 'f1', track: 'Imola|GP' });
    expect(p.notes).toHaveLength(2);
    expect(p.prepare).toBeNull();
    expect(p.combo).toMatchObject({ car_id: 'bmw', track: 'Monza|GP' });
  });

  it('leaves a save it cannot rewrite exactly alone', () => {
    const s = { ...status, modes: status.modes.map((m) => ({ ...m, byte_exact: m.mode !== 'race' })) };
    const p = plan(s, race);
    expect(p.prepare).toBeNull();
    expect(p.combo).toMatchObject({ mode: 'practice', car_id: 'bmw' });
    expect(p.notes[0]).toMatch(/last choice/);
  });

  it('does not launch when EVO runs or the write is refused', async () => {
    const run = fake({ ...status, running: true });
    await expect(drive(race, run.api)).rejects.toThrow('already running');
    expect(run.calls).toEqual([]);
    const no = fake(status, '/api/evo/prepare');
    await expect(drive(race, no.api)).rejects.toThrow('refused');
    expect(no.calls.map((c) => c[0])).toEqual(['/api/evo/prepare']);
    const nl = fake(status, '/api/evo/launch');
    await expect(drive(race, nl.api)).rejects.toThrow('refused');
    expect(nl.calls.map((c) => c[0])).not.toContain('remember');
  });
});

describe('progress and the button', () => {
  const run = { finished: false } as AutoProgress;
  it('shows progress while launching or running, not an hour later', () => {
    expect(active(status, null, 1e9)).toBe(false);
    expect(active({ ...status, launched_at: 1e9 }, null, 1e9 + 60_000)).toBe(true);
    expect(active({ ...status, launched_at: 1e9 }, null, 1e9 + 3_600_000)).toBe(false);
    expect(active({ ...status, running: true }, null, 1e9)).toBe(true);
    expect(active(status, run, 1e9)).toBe(true);
    expect(active(status, { ...run, finished: true }, 1e9)).toBe(false);
  });

  it('Drive only when nothing runs', () => {
    const evo = (g: number) => ({ connected: true, game: 'evo', graphics: { status: g } });
    expect(driveButton(status, null, null, 0)).toEqual({ text: 'Drive', ok: true });
    expect(driveButton(status, null, 1000, 5000)).toEqual({ text: 'Starting EVO…', ok: false });
    expect(driveButton(status, null, 1000, 90_000).ok).toBe(true);
    expect(driveButton({ ...status, running: true }, null, 1000, 5000).text).toBe('EVO is running');
    expect(driveButton(status, evo(0), null, 0).text).toBe('EVO is running');
    expect(driveButton(status, evo(2), null, 0)).toEqual({ text: 'In session', ok: false });
    expect(driveButton(status, { connected: true, game: 'ac', graphics: null }, null, 0)).toEqual({ text: 'AC is running', ok: false });
  });
});
