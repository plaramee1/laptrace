import { describe, expect, it } from 'vitest';
import type { Lap } from './api';
import { actionItems, isPaletteKey, lapItems, pageItems, pushRecent, rank, score, scoreWord, sessionItems, trackItems, type Item } from './palette';

const lap = (o: Partial<Lap>): Lap => ({
  id: 1, game: 'ac', track: 'ks_nordschleife', layout: 'endurance', car: 'ks_porsche_911_gt3_r', lap_number: 1, lap_ms: 90_000, sector_ms: [],
  valid: true, kind: 'timed', invalid_reason: null, track_length_m: 5000, sample_count: 1, recorded_at: 1_000, personal_best: false,
  has_setup: false, driver: 'me', source: 'player', tag: null, ...o,
});

describe('fuzzy score', () => {
  it('matches letters in order, and rejects the rest', () => {
    expect(scoreWord('pwl', 'Pit wall')).not.toBeNull();
    expect(scoreWord('lwp', 'Pit wall')).toBeNull();
    expect(scoreWord('', 'x')).toBe(0);
  });

  it('prefers a substring, a word start and the label', () => {
    expect(scoreWord('wall', 'Pit wall')!).toBeGreaterThan(scoreWord('pwl', 'Pit wall')!);
    expect(scoreWord('ses', 'Sessions')!).toBeGreaterThan(scoreWord('ses', 'Progresses')!);
    expect(score('laps', { label: 'Laps' })!).toBeGreaterThan(score('laps', { label: 'Week', note: 'all laps' })!);
  });

  it('needs every word to match somewhere', () => {
    const it = { label: 'Porsche 911 GT3 R @ Nordschleife', note: 'AC · 3 laps' };
    expect(score('911 nord', it)).not.toBeNull();
    expect(score('911 monza', it)).toBeNull();
  });
});

describe('rank', () => {
  const items: Item[] = [
    { id: 'page:#/laps', kind: 'page', label: 'Laps' },
    { id: 'track:a', kind: 'track', label: 'Laguna Seca' },
    { id: 'action:x', kind: 'action', label: 'Launch EVO' },
    { id: 'lap:1', kind: 'lap', label: '1:30.000 · Lotus @ Lago' },
  ];

  it('with no query: recent first, then actions and pages', () => {
    expect(rank(items, '', ['lap:1', 'gone']).map((i) => i.id)).toEqual(['lap:1', 'action:x', 'page:#/laps', 'track:a']);
  });

  it('with a query: by score, a recent pick lifted', () => {
    expect(rank(items, 'la', []).map((i) => i.id).slice(0, 2)).toEqual(['page:#/laps', 'action:x']); // a tie: pages first
    expect(rank(items, 'la', ['track:a']).map((i) => i.id)[0]).toBe('track:a');
    expect(rank(items, 'zzz', [])).toEqual([]);
  });

  it('keeps recent picks unique, newest first, capped', () => {
    expect(pushRecent(['a', 'b', 'c'], 'b')).toEqual(['b', 'a', 'c']);
    expect(pushRecent(['a', 'b'], 'c', 2)).toEqual(['c', 'a']);
  });
});

describe('items', () => {
  it('lists every top-bar page and Home', () => {
    const p = pageItems();
    expect(p[0]).toMatchObject({ label: 'Home', href: '#/' });
    expect(p.find((i) => i.label === 'Pit wall')?.href).toBe('#/pitwall');
    expect(new Set(p.map((i) => i.id)).size).toBe(p.length);
  });

  it('links tracks, newest driven first', () => {
    const t = trackItems([
      { game: 'ac', track: 'monza', layout: '', cars: 1, laps: 1, last_driven: 1 },
      { game: 'evo', track: 'imola', layout: 'gp', cars: 2, laps: 5, last_driven: 9 },
    ]);
    expect(t.map((i) => i.href)).toEqual(['#/track/evo/imola/gp', '#/track/ac/monza/']);
    expect(t[0].note).toBe('EVO · 5 laps · 2 cars');
  });

  it('builds cars, combos and recent laps from your own laps only', () => {
    const laps = [
      lap({ id: 1, lap_ms: 92_000, recorded_at: 1 }),
      lap({ id: 2, lap_ms: 90_000, recorded_at: 2 }),
      lap({ id: 3, lap_ms: 95_000, recorded_at: 3 }),
      lap({ id: 4, lap_ms: 80_000, recorded_at: 4, source: 'ai', car: 'ai_car' }),
      lap({ id: 5, kind: 'outlap', recorded_at: 5 }),
    ];
    const it = lapItems(laps);
    expect(it.filter((i) => i.kind === 'car').map((i) => i.label)).toEqual(['Porsche 911 GT3 R']);
    const combo = it.find((i) => i.kind === 'combo')!;
    expect(combo.href).toBe('#/progress?game=ac&track=ks_nordschleife&layout=endurance&car=ks_porsche_911_gt3_r');
    expect(combo.note).toContain('4 laps');
    const l = it.filter((i) => i.kind === 'lap');
    expect(l.map((i) => i.id)).toEqual(['lap:3', 'lap:2', 'lap:1']);
    expect(l[0].href).toBe('#/compare/2/3'); // against your best
    expect(l[1].href).toBe('#/compare/ideal/2'); // the best itself: against the ideal
  });

  it('links recent sessions, hiding excluded ones', () => {
    const s = sessionItems([
      { key: 7, game: 'ac', track: 'monza', layout: '', car: 'bmw_m4', start_ms: 1, lap_count: 1 },
      { key: 9, game: 'ac', track: 'monza', layout: '', car: 'bmw_m4', start_ms: 5, lap_count: 3 },
      { key: 8, game: 'ac', track: 'monza', layout: '', car: 'bmw_m4', start_ms: 3, lap_count: 3, excluded: true },
    ]);
    expect(s.map((i) => i.href)).toEqual(['#/sessions/9', '#/sessions/7']);
  });

  it('words the actions for the current state', () => {
    const off = actionItems({ recording: { paused: false }, ml: { phase: 'off' }, realDriver: true }).map((i) => i.label);
    expect(off).toEqual(['Arm RL driver', 'Launch EVO', 'Pause recording']);
    const on = actionItems({ recording: { paused: true }, ml: { phase: 'armed' }, realDriver: true }).map((i) => i.label);
    expect(on).toEqual(['Stop RL driver', 'Launch EVO', 'Resume recording']);
    expect(actionItems({ recording: null, ml: null, realDriver: true }).map((i) => i.label)).toEqual(['Arm RL driver', 'Launch EVO']);
    for (const a of actionItems({ recording: { paused: false }, ml: null, realDriver: true })) expect(a.run).toBeTypeOf('function');
  });

  it('has no RL driver actions with real-car driving off (#259)', () => {
    expect(actionItems({ recording: null, ml: null, realDriver: false }).map((i) => i.label)).toEqual(['Launch EVO']);
    expect(actionItems({ recording: null, ml: { phase: 'armed' }, realDriver: false }).map((i) => i.label)).toEqual(['Launch EVO']);
  });
});

describe('keys', () => {
  const k = (o: Partial<KeyboardEvent>) => ({ key: 'k', metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...o });
  it('opens on Cmd-K or Ctrl-K only', () => {
    expect(isPaletteKey(k({ metaKey: true }))).toBe(true);
    expect(isPaletteKey(k({ ctrlKey: true }))).toBe(true);
    expect(isPaletteKey(k({ key: 'K', metaKey: true }))).toBe(true);
    expect(isPaletteKey(k({}))).toBe(false);
    expect(isPaletteKey(k({ metaKey: true, shiftKey: true }))).toBe(false);
    expect(isPaletteKey(k({ key: 'j', ctrlKey: true }))).toBe(false);
  });
});
