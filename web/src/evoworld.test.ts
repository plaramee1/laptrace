// @vitest-environment happy-dom
import { describe, expect, it, vi } from 'vitest';
import type { FreeRoam } from './evofreeroam';
import { fitView, nearestSpawn, routeKm, thingsToDo, toImage, worldHero, worldMap, worldTips, zoomAt, type MapBounds, type World } from './evoworld';

// The real bounds of build 27201243's map (evoworld.rs): 4096 px for 36.9 km.
const B: MapBounds = { w: 4096, h: 3668, x0: -17656, z0: -14656, x1: 19240, z1: 18384 };

const f: FreeRoam = {
  options: { spawn: null, traffic: 1, traffic_mode: 0, collisions: true, experience: 0, nav_line: true, nav_turns: true, time: null, weather: 0 },
  spawns: [
    { guid: '1', name: 'Adenau', kind: 'ParkingLot', default: true, x: 551, z: 7679 },
    { guid: '2', name: 'Nürburg', kind: 'ParkingLot', default: false, x: 4041, z: 4816 },
  ],
  places: [{ name: 'Burg Nürburg', kind: 'Landmark', x: 4100, z: 4700 }, { name: 'Aral', kind: 'GasStation', x: 600, z: 7600 }],
};
const world: World = {
  map: B, art: true, map_url: '/api/evo/image/freeroam/map.jpg?v=1', art_url: '/api/evo/image/freeroam/art.jpg?v=1',
  routes: [{ name: 'Quiddelbach', kinds: ['Time attack', 'A to B'], points: [{ name: 'Quiddelbach Start', x: 1092, z: 5723 }, { name: 'Quiddelbach 0', x: 1508, z: 5257 }, { name: 'Quiddelbach Finish', x: 1803, z: 4637 }] }],
  tips: { title: 'WELCOME', intro: 'Hi', sections: [{ title: 'WORLD MAP', text: 'Open it.' }, { title: 'CAR RESET', text: 'Back on the road.' }] },
};

describe('free roam world', () => {
  it('puts world points on the picture, z down', () => {
    expect(toImage(B, { x: B.x0, z: B.z0 })).toEqual([0, 0]);
    expect(toImage(B, { x: B.x1, z: B.z1 })).toEqual([B.w, B.h]);
    const [, north] = toImage(B, { x: 0, z: 0 });
    const [, south] = toImage(B, { x: 0, z: 5000 });
    expect(south).toBeGreaterThan(north);
  });

  it('fits points in a box and zooms about a point', () => {
    const v = fitView([[100, 100], [300, 200]], 840, 480, 20);
    expect(v.s).toBeCloseTo(1.5); // capped
    expect(100 * v.s + v.tx).toBeCloseTo(270);
    expect(200 * v.s + v.ty).toBeCloseTo(240 + 75);
    const z = zoomAt({ s: 1, tx: 10, ty: 20 }, 2, 110, 120);
    expect(z.s).toBe(2);
    expect(100 * z.s + z.tx).toBeCloseTo(110); // the picture point under the cursor stays
    expect(100 * z.s + z.ty).toBeCloseTo(120);
    expect(zoomAt({ s: 3, tx: 0, ty: 0 }, 10, 0, 0).s).toBe(4);
  });

  it('measures routes and finds the nearest start town', () => {
    expect(routeKm(world.routes[0])).toBeCloseTo((Math.hypot(416, 466) + Math.hypot(295, 620)) / 1000, 3);
    expect(nearestSpawn(f.spawns, world.routes[0].points[0])?.name).toBe('Adenau');
    expect(nearestSpawn([], { x: 0, z: 0 })).toBeNull();
  });

  it('draws the map with towns, routes and places, and picks a town', () => {
    let now = '';
    const choose = vi.fn((g: string) => { now = g; });
    const m = worldMap(f, world as World & { map: MapBounds; map_url: string }, { now: () => now, choose, size: 'big' });
    expect(m.box.querySelector('img')?.getAttribute('src')).toBe(world.map_url);
    expect(m.box.querySelectorAll('.fw-town')).toHaveLength(2);
    expect(m.box.querySelectorAll('.fw-route')).toHaveLength(1);
    expect(m.box.querySelectorAll('.fw-place')).toHaveLength(1); // fuel is off by default
    (m.box.querySelectorAll('.fw-town')[1] as SVGElement).dispatchEvent(new Event('click'));
    expect(choose).toHaveBeenCalledWith('2');
    expect(m.box.querySelector('.fw-town.on text')?.textContent).toBe('Nürburg');
    const fuel = [...m.box.querySelectorAll('.fw-chip')].find((c) => c.textContent?.startsWith('Fuel')) as HTMLButtonElement;
    fuel.click();
    expect(m.box.querySelectorAll('.fw-place')).toHaveLength(2);
    m.highlight('Quiddelbach');
    expect(m.box.querySelector('.fw-route.lit')).not.toBeNull();
  });

  it('builds the hero, the timed roads and the tips', () => {
    const h = worldHero(f, world);
    expect(h.style.backgroundImage).toContain('art.jpg');
    expect([...h.querySelectorAll('.fw-facts li')].map((x) => x.textContent)).toEqual(['2 start towns', '1 timed roads', '1 landmarks', '37 × 33 km of Eifel']);
    expect(worldHero(null, null).classList.contains('plain')).toBe(true);
    const start = vi.fn();
    const t = thingsToDo(f, world, null, start)!;
    expect(t.querySelector('h4')?.textContent).toBe('Quiddelbach');
    const go = t.querySelector('.fw-todo button') as HTMLButtonElement;
    expect(go.textContent).toBe('Start in Adenau');
    go.click();
    expect(start).toHaveBeenCalledWith('1');
    expect(thingsToDo(f, { ...world, routes: [] }, null, start)).toBeNull();
    const tips = worldTips(world)!;
    expect([...tips.querySelectorAll('h4')].map((x) => x.textContent)).toEqual(['World map', 'Car reset']);
    expect(worldTips(null)).toBeNull();
  });
});

describe('the Drive page tabs', () => {
  it('has free roam beside EVO', async () => {
    const { gameTabs } = await import('./aclaunch');
    const t = gameTabs('freeroam');
    expect([...t.querySelectorAll('a')].map((a) => a.textContent)).toEqual(['EVO', 'EVO Free roam', 'AC', 'ACC', 'AC Rally']);
    expect(t.querySelector('.on')?.getAttribute('href')).toBe('#/evo/freeroam');
  });
});
