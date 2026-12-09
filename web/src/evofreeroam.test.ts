// @vitest-environment happy-dom
import { describe, expect, it } from 'vitest';
import { freeRoamChanges, freeRoamFields, mapBox, spawnLabel, type FreeRoam } from './evofreeroam';
import { evoExtraRequest } from './sessiontypes';

const f: FreeRoam = {
  options: { spawn: null, traffic: 2, traffic_mode: 0, collisions: true, experience: 0, nav_line: false, nav_turns: false, time: [14, 29], weather: 1 },
  spawns: [{ guid: '5723758932773942744', name: 'Adenau', kind: 'ParkingLot', default: true, x: 1507, z: 842 }, { guid: '3372160847342306723', name: 'Barweiler', kind: 'ParkingLot', default: false, x: -3288, z: 3696 }],
  places: [{ name: 'Kaiser Willhelm Turm', kind: 'Landmark', x: 7196, z: 432 }],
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

  it('rows change the pick in place: a town on the map, then the buttons', () => {
    const p: Record<string, unknown> = {};
    const rows = freeRoamFields(f, p);
    expect(rows.slice(1).map((r) => r.querySelector('span')?.textContent)).toEqual(['Traffic', 'Drivers', 'Collisions', 'Experience', 'Navigation line']);
    const towns = rows[0].querySelectorAll('.fr-town');
    expect([...towns].map((t) => t.querySelector('text')?.textContent)).toEqual(['Adenau', 'Barweiler']);
    expect(rows[0].querySelectorAll('.fr-place').length).toBe(1);
    (towns[1] as SVGGElement).dispatchEvent(new Event('click'));
    expect(p).toEqual({ spawn: '3372160847342306723' });
    expect(rows[0].querySelector('.fr-town.on text')?.textContent).toBe('Barweiler');
    expect(rows[0].querySelector('.fr-cap b')?.textContent).toBe('Barweiler');
    (rows[0].querySelector('.fr-asevo') as HTMLButtonElement).click();
    expect(p.spawn).toBe('');
    (rows[1].querySelectorAll('button')[3] as HTMLButtonElement).click();
    (rows[3].querySelectorAll('button')[0] as HTMLButtonElement).click();
    expect(p).toEqual({ spawn: '', traffic: 3, collisions: false });
  });

  it('maps world positions into the box, z up', () => {
    const at = mapBox([{ x: 0, z: 0 }, { x: 100, z: 50 }], 200, 100, 0);
    expect(at({ x: 0, z: 0 })).toEqual([0, 100]);
    expect(at({ x: 100, z: 50 })).toEqual([200, 0]);
  });

});
