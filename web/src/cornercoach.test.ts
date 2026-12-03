import { describe, expect, it } from 'vitest';
import { cornerOptions, hint, query, saidLines, sectionLabel, type CoachView } from './cornercoach';

const view = (o: Partial<CoachView> = {}): CoachView => ({
  key: 'ac|ks_laguna_seca|',
  live: true,
  corners: [{ n: 1, dir: 'L', apex: 0.1 }, { n: 2, dir: 'R', apex: 0.7 }, { n: 3, dir: '', apex: 0.98 }],
  training: null,
  said: [],
  ...o,
});

describe('corner coach picker', () => {
  it('names the section', () => {
    expect(sectionLabel({ from: 5, to: 5 })).toBe('T5');
    expect(sectionLabel({ from: 5, to: 7 })).toBe('T5–7');
    expect(query({ game: 'evo', track: 'Kyalami', layout: 'GP' })).toBe('game=evo&track=Kyalami&layout=GP');
    expect(query(null)).toBe('');
  });

  it('lists the corners with their real names when known', () => {
    const o = cornerOptions(view(), { game: 'ac', track: 'ks_laguna_seca', layout: '' });
    expect(o.map((x) => x.n)).toEqual([1, 2, 3]);
    expect(o[1].label).toBe('T2 Corkscrew (T8A) (R)');
    expect(o[2].label).toBe('T3');
    expect(cornerOptions(view(), null)[0].label).toBe('T1 (L)');
  });

  it('says what happens and where the pick came from', () => {
    expect(hint(view({ corners: [], key: '' }))).toMatch(/^No track yet/);
    expect(hint(view({ corners: [] }))).toMatch(/drive a few laps/);
    expect(hint(view())).toMatch(/^Pick a corner/);
    expect(hint(view({ training: { from: 5, to: 7, source: 'talk' } }))).toMatch(/^Training T5–7 \(asked on the radio\)\. In practice only/);
    expect(hint(view({ training: { from: 4, to: 4, source: 'focus' } }))).toMatch(/from the session focus/);
  });

  it('lists the latest calls with their speed', () => {
    const said = [
      { at_ms: 3, kind: 'result' as const, text: 'T2: −0.20 s', speech: '', kmh: null },
      { at_ms: 2, kind: 'call' as const, text: 'T2: brake 15 m later', speech: '', kmh: 212.4, before_m: 301.6 },
      { at_ms: 1, kind: 'call' as const, text: 'T2: same again', speech: '', kmh: 200 },
      { at_ms: 0, kind: 'call' as const, text: 'old', speech: '', kmh: 200 },
    ];
    expect(saidLines(view({ said }))).toEqual(['T2: −0.20 s', 'T2: brake 15 m later · 302 m before braking, 212 km/h', 'T2: same again · 200 km/h']);
  });
});
