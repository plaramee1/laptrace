import { describe, expect, it } from 'vitest';
import { activeItem, isDriving, isHome, NAV, shortcuts } from './nav';

describe('nav', () => {
  it('groups every page once', () => {
    const hrefs = NAV.flatMap((g) => g.items.map((i) => i.href));
    expect(NAV.map((g) => g.label)).toEqual(['Drive', 'Analyse', 'Car', 'System']);
    expect(new Set(hrefs).size).toBe(hrefs.length);
    for (const h of ['#/dash', '#/pitwall', '#/phone', '#/laps', '#/sessions', '#/progress', '#/weekly', '#/races', '#/setups', '#/shaker', '#/evo', '#/health', '#/settings', '/debug']) expect(hrefs).toContain(h);
  });

  it('finds the active page, deep pages included', () => {
    expect(activeItem('#/sessions/53')?.item.label).toBe('Sessions');
    expect(activeItem('#/sessions')?.group.label).toBe('Analyse');
    expect(activeItem('#/compare/ideal/56')?.item.label).toBe('Laps');
    expect(activeItem('#/weekly?week=1796014800000')?.item.label).toBe('Week');
    expect(activeItem('#/progress?game=ac&track=x')?.item.label).toBe('Progress');
    expect(activeItem('#/pitwall')?.group.label).toBe('Drive');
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
    expect(s.get('h')?.href).toBe('#/');
    const keys = NAV.flatMap((g) => g.items.map((i) => i.key).filter(Boolean));
    expect(new Set(keys).size).toBe(keys.length);
    expect(keys).not.toContain('h');
  });
});
