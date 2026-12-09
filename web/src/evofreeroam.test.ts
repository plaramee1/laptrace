// @vitest-environment happy-dom
import { describe, expect, it } from 'vitest';
import { freeRoamChanges, freeRoamFields, spawnLabel, type FreeRoam } from './evofreeroam';
import { evoExtraRequest } from './sessiontypes';

const f: FreeRoam = {
  options: { spawn: null, traffic: 2, traffic_mode: 0, collisions: true, experience: 0, nav_line: false, nav_turns: false, time: [14, 29], weather: 1 },
  spawns: [{ guid: '5723758932773942744', name: 'Adenau', kind: 'ParkingLot', default: true }, { guid: '3372160847342306723', name: 'Barweiler', kind: 'ParkingLot', default: false }],
};

describe('free roam', () => {
  it('sends only what differs from the file', () => {
    expect(freeRoamChanges(f.options, { traffic: 2, collisions: false, spawn: '' })).toEqual({ collisions: false });
    expect(freeRoamChanges(f.options, { spawn: '5723758932773942744', traffic: 0 })).toEqual({ spawn: '5723758932773942744', traffic: 0 });
    expect(freeRoamChanges({ ...f.options, spawn: '1' }, { spawn: '' })).toEqual({ spawn: '' });
  });

  it('names spawn points', () => {
    expect(spawnLabel(f, null)).toBe('as in EVO');
    expect(spawnLabel(f, '3372160847342306723')).toBe('Barweiler');
  });

  it('goes to session-prepare as free_roam, left out when empty', () => {
    expect(evoExtraRequest({ mode: 'practice', game_mode: 'FREEROAM', weather: 5, free_roam: { traffic: 3 } }, 'a-b')).toEqual({ game_mode: 'FREEROAM', car: 'a-b', weather: 5, free_roam: { traffic: 3 } });
    expect(evoExtraRequest({ mode: 'practice', game_mode: 'FREEROAM', free_roam: {} }, undefined)).toEqual({ game_mode: 'FREEROAM' });
  });

  it('rows change the pick in place', () => {
    const p = {};
    const rows = freeRoamFields(f, p);
    expect(rows.map((r) => r.querySelector('span')?.textContent)).toEqual(['Start at', 'Traffic', 'Drivers', 'Collisions', 'Experience', 'Navigation']);
    const start = rows[0].querySelector('select') as HTMLSelectElement;
    expect([...start.options].map((o) => o.textContent)).toEqual(['As in EVO', "Adenau (EVO's default)", 'Barweiler']);
    start.value = '3372160847342306723';
    start.dispatchEvent(new Event('change'));
    expect(p).toEqual({ spawn: '3372160847342306723' });
  });
});
