import { describe, expect, it } from 'vitest';
import mainSrc from './main.ts?raw';
import { activeItem, isDriving, isHome, NAV, OFF_MENU, shortcuts, visibleNav } from './nav';
import { pageItems } from './palette';

describe('nav', () => {
  it('is exactly the menu of #282: groups, items, order', () => {
    expect(NAV.map((g) => [g.label, g.items.map((i) => i.label)])).toEqual([
      ['Drive', ['Drive']],
      ['Dashboards', ['Dashboard', 'Pit wall', 'Phone', 'Overlay']],
      ['Analyse', ['Laps', 'Sessions', 'Progress', 'Training', 'Tracks', 'Cars', 'Week', 'Races', 'Stages']],
      ['Achievements', ['Achievements', 'Ratings', 'Mastery', 'Weekly challenge']],
      ['Car', ['Setup', 'Compare', 'Shakers', 'Lights', 'Wheel', 'Livery editor']],
      ['AI Driver', ['RL Shadow', 'RL Driver']],
      ['Mods', ['EVO']],
      ['System', ['Health', 'Settings', 'Video', 'Debug']],
    ]);
    // Drive is a plain link to the launcher, no dropdown; no other group is.
    expect(NAV.filter((g) => g.direct).map((g) => g.label)).toEqual(['Drive']);
    expect(NAV[0].items[0].href).toBe('#/evo/launch');
    const hrefs = NAV.flatMap((g) => g.items.map((i) => i.href));
    expect(new Set(hrefs).size).toBe(hrefs.length);
  });

  it('shows RL Driver only with real driving on', () => {
    const labels = (on: boolean) => visibleNav({ real_driver: on }).find((g) => g.label === 'AI Driver')!.items.map((i) => i.label);
    expect(labels(false)).toEqual(['RL Shadow']);
    expect(labels(true)).toEqual(['RL Shadow', 'RL Driver']);
    expect(visibleNav({ real_driver: false }).map((g) => g.label)).toEqual(NAV.map((g) => g.label));
    // Still reachable without it: the palette, and RL Shadow's breadcrumb.
    expect(pageItems().some((i) => i.href === '#/ml-driver')).toBe(true);
  });

  it('keeps every route reachable: the menu, or a page named in OFF_MENU', () => {
    // Every hash the router in main.ts knows.
    const routes = new Set<string>();
    for (const m of mainSrc.matchAll(/startsWith\('(#\/[^']*)'\)/g)) routes.add(m[1]);
    for (const m of mainSrc.matchAll(/\^#\\\/([a-z-]+)(?:\\\/([a-z-]+))?/g)) routes.add(`#/${m[1]}${m[2] ? '/' + m[2] : ''}`);
    expect(routes.size).toBeGreaterThan(30);
    const linked = [
      ...visibleNav({ real_driver: false }).flatMap((g) => g.items.flatMap((i) => [i.href, ...(i.also ?? [])])),
      ...OFF_MENU.map((o) => o.href),
    ];
    const unreached = [...routes].filter((r) => !linked.some((h) => h === r || h === r + '/' || r.startsWith(h.endsWith('/') ? h : h + '/') || h.startsWith(r + '/')));
    expect(unreached).toEqual([]);
    // Off-menu pages say where they are reached from; the palette lists those it can open.
    for (const o of OFF_MENU) expect(o.from).not.toBe('');
    const pal = new Set(pageItems().map((i) => i.href));
    for (const o of OFF_MENU.filter((x) => x.palette)) expect(pal.has(o.href)).toBe(true);
    for (const g of NAV) for (const i of g.items) expect(pal.has(i.href)).toBe(true);
  });

  it('finds the active page, deep pages included; the longest match wins', () => {
    expect(activeItem('#/sessions/53')?.item.label).toBe('Sessions');
    expect(activeItem('#/sessions')?.group.label).toBe('Analyse');
    expect(activeItem('#/compare/ideal/56')?.item.label).toBe('Laps');
    expect(activeItem('#/weekly?week=1796014800000')?.item.label).toBe('Week');
    expect(activeItem('#/progress?game=ac&track=x')?.item.label).toBe('Progress');
    expect(activeItem('#/pitwall')?.group.label).toBe('Dashboards');
    expect(activeItem('#/cars')?.item.label).toBe('Cars');
    expect(activeItem('#/cars/compare?game=ac')?.item.label).toBe('Compare');
    expect(activeItem('#/evo/launch')?.group.label).toBe('Drive');
    expect(activeItem('#/ac/launch')?.group.label).toBe('Drive');
    expect(activeItem('#/evo/freeroam')?.group.label).toBe('Drive');
    expect(activeItem('#/evo')?.item.label).toBe('EVO');
    expect(activeItem('#/challenge')?.group.label).toBe('Achievements');
    expect(activeItem('#/evo/setups')?.item.label).toBe('EVO');
    expect(activeItem('#/setupsim')?.item.label).toBe('Setup');
    expect(activeItem('#/setupfx?game=ac')?.item.label).toBe('Setup');
    expect(activeItem('#/incidents/ac/monza/')?.item.label).toBe('Tracks');
    expect(activeItem('#/ml-driver/runs')?.item.label).toBe('RL Driver');
    expect(activeItem('#/')).toBeNull();
    expect(activeItem('')).toBeNull();
    expect(activeItem('#/sessionsx')).toBeNull();
  });

  it('knows home and the driving pages', () => {
    expect(isHome('')).toBe(true);
    expect(isHome('#/')).toBe(true);
    expect(isHome('#/laps')).toBe(false);
    expect(isDriving('#/dash')).toBe(true);
    expect(isDriving('#/phone')).toBe(true);
    expect(isDriving('#/pitwall')).toBe(true);
    expect(isDriving('#/dashboard-ish')).toBe(false);
    expect(isDriving('#/laps')).toBe(false);
  });

  it('has the asked-for shortcuts, none twice', () => {
    const s = shortcuts();
    expect(s.get('d')?.href).toBe('#/dash');
    expect(s.get('p')?.href).toBe('#/pitwall');
    expect(s.get('l')?.href).toBe('#/laps');
    expect(s.get('s')?.href).toBe('#/sessions');
    expect(s.get('c')?.href).toBe('#/cars');
    expect(s.get('h')?.href).toBe('#/');
    const keys = NAV.flatMap((g) => g.items.map((i) => i.key).filter(Boolean));
    expect(new Set(keys).size).toBe(keys.length);
    expect(keys).not.toContain('h');
  });
});
