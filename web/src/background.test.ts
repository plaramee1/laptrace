import { describe, expect, it } from 'vitest';
import { folderLine, lookVars, ownBackground, parseFolders, Rotator, type Pick } from './background';

const look = { enabled: true, darkness: 0.78, blur: 6 };

describe('background look', () => {
  it('maps the settings to CSS variables, clamped', () => {
    expect(lookVars(look)).toEqual({ '--bg-shade': '0.78', '--bg-blur': '6px' });
    expect(lookVars({ ...look, darkness: 2, blur: -4 })).toEqual({ '--bg-shade': '0.95', '--bg-blur': '0px' });
    expect(lookVars({ ...look, darkness: 0.1, blur: 50 })).toEqual({ '--bg-shade': '0.30', '--bg-blur': '20px' });
    expect(lookVars({ ...look, darkness: NaN, blur: NaN })).toEqual({ '--bg-shade': '0.78', '--bg-blur': '6px' });
  });

  it('leaves the dash, pit wall and phone pages alone', () => {
    const body = (c: string[]) => ({ classList: { contains: (x: string) => c.includes(x) } });
    expect(ownBackground(body(['dash-mode']))).toBe(true);
    expect(ownBackground(body(['dash-mode', 'phone-mode']))).toBe(true);
    expect(ownBackground(body([]))).toBe(false);
  });
});

describe('background settings', () => {
  it('reads one folder per line', () => {
    expect(parseFolders(' /a \n\n/b\r\n/a\n')).toEqual(['/a', '/b']);
    expect(parseFolders('')).toEqual([]);
  });

  it('says what each folder holds', () => {
    const f = { label: 'Assetto Corsa', path: '/x', custom: false, exists: true, count: 4 };
    expect(folderLine(f)).toBe('4 pictures');
    expect(folderLine({ ...f, count: 1 })).toBe('1 picture');
    expect(folderLine({ ...f, exists: false })).toBe('not found');
  });
});

describe('Rotator', () => {
  function fake(ids: (string | null)[], enabled = true) {
    const asked: string[][] = [];
    const loaded: string[] = [];
    let i = 0;
    const pickFn = (not: string[]): Promise<Pick> => {
      asked.push(not);
      const id = ids[i++ % ids.length];
      return Promise.resolve({ look: { ...look, enabled }, id, url: id ? `/api/backgrounds/img/${id}` : null });
    };
    const preload = (url: string) => { loaded.push(url); return Promise.resolve(); };
    return { r: new Rotator(pickFn, preload), asked, loaded };
  }

  it('shows the preloaded picture next and preloads the one after', async () => {
    const { r, asked, loaded } = fake(['a', 'b', 'c']);
    expect((await r.next()).id).toBe('a');
    // 'b' was asked for (not 'a') and decoded before it is needed.
    await new Promise((ok) => setTimeout(ok, 0));
    expect(asked[1]).toEqual(['a']);
    expect(loaded).toContain('/api/backgrounds/img/b');
    expect((await r.next()).id).toBe('b');
    expect(asked[2]).toEqual(['b']);
    expect((await r.next()).id).toBe('c');
  });

  it('does not preload when there is nothing to show', async () => {
    const { r, asked } = fake([null]);
    expect((await r.next()).url).toBeNull();
    expect(asked.length).toBe(1);
  });

  it('does not preload when the background is off', async () => {
    const { r, asked } = fake(['a'], false);
    await r.next();
    expect(asked.length).toBe(1);
  });

  it('asks again after a reset', async () => {
    const { r, asked } = fake(['a', 'b', 'c']);
    await r.next();
    r.reset();
    expect((await r.next()).id).toBe('c');
    expect(asked.length).toBe(4); // a, preload b (dropped), c, preload a
  });
});
