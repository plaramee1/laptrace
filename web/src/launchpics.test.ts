import { describe, expect, it } from 'vitest';
import { choose, creditLine, hue, initials, ownUrl, startOf, usedCredits, type LpContent, type LpCredit, type LpIndex } from './launchpics';

const photo = (file: string): LpCredit => ({ image: `/launchpics/${file}.webp`, file: `https://commons.wikimedia.org/wiki/File:${file}.jpg`, author: 'Jane Doe', licence: 'CC BY-SA 4.0' });
const empty: LpIndex = { routes: {}, own: {}, frames: [] };

describe('launch card pictures', () => {
  const content: LpContent = { acc: { 'track:spa': photo('Spa'), 'car:bmw_m4_gt3': photo('M4') }, rally: { 'location:MonteCarloS2Sisteron': photo('Sisteron') } };

  it('own picture first, then photo, then the driven line, then plain', () => {
    const idx: LpIndex = { routes: { 'track:spa': 'M1 2L3 4Z', 'track:monza': 'M5 6L7 8Z' }, own: { 'car:bmw_m4_gt3': 17 }, frames: [] };
    expect(choose('acc', { key: 'car:bmw_m4_gt3', label: 'BMW M4 GT3' }, idx, content)).toEqual({ kind: 'own', src: ownUrl('acc', 'car:bmw_m4_gt3', 17), route: undefined });
    expect(choose('acc', { key: 'track:spa', label: 'Spa' }, idx, content)).toMatchObject({ kind: 'photo', src: '/launchpics/Spa.webp', route: 'M1 2L3 4Z' });
    expect(choose('acc', { key: 'track:monza', label: 'Monza' }, idx, content)).toEqual({ kind: 'route', route: 'M5 6L7 8Z' });
    expect(choose('acc', { key: 'track:zolder', label: 'Zolder' }, idx, content)).toEqual({ kind: 'plain' });
  });

  it('the game\'s car picture or a screenshot comes after your own, before the photo', () => {
    const idx: LpIndex = { routes: {}, own: { 'car:bmw_m4_gt3': 3 }, frames: [], pics: { 'car:bmw_m4_gt3': '/x.jpg', 'car:HyundaiI20': '/api/carpics/art/rally/HyundaiI20' } };
    expect(choose('acc', { key: 'car:bmw_m4_gt3', label: 'M4' }, idx, content)).toMatchObject({ kind: 'own', src: ownUrl('acc', 'car:bmw_m4_gt3', 3) });
    const rc: LpContent = { rally: { 'car:HyundaiI20': photo('i20') } };
    expect(choose('rally', { key: 'car:HyundaiI20', label: 'i20' }, idx, rc)).toEqual({ kind: 'own', src: '/api/carpics/art/rally/HyundaiI20', route: undefined });
  });

  it('a photo is never borrowed from the other game', () => {
    expect(choose('rally', { key: 'car:bmw_m4_gt3', label: 'x' }, empty, content).kind).toBe('plain');
  });

  it('a stage falls back to its location for photo and line', () => {
    const idx: LpIndex = { ...empty, routes: { 'location:MonteCarloS2Sisteron': 'M0 0L9 9' } };
    const spec = { key: 'stage:MonteCarloS2Sisteron/C1F', also: ['location:MonteCarloS2Sisteron'], label: 'Sisteron' };
    expect(choose('rally', spec, idx, content)).toMatchObject({ kind: 'photo', route: 'M0 0L9 9' });
    const own = { ...idx, own: { 'stage:MonteCarloS2Sisteron/C1F': 3 } };
    expect(choose('rally', spec, own, content).kind).toBe('own');
  });

  it('own picture urls carry the key and a version', () => {
    expect(ownUrl('rally', 'stage:A/B', 42)).toBe('/api/launchpics/rally/own?key=stage%3AA%2FB&v=42');
  });

  it('credit lines name author and licence', () => {
    expect(creditLine(photo('Spa'))).toBe('Photo: Jane Doe · CC BY-SA 4.0');
    expect(creditLine({ ...photo('Spa'), author: '' })).toBe('Photo: unknown · CC BY-SA 4.0');
  });

  it('lists each photo shown once', () => {
    const specs = [{ key: 'track:spa', label: 'a' }, { key: 'track:spa', label: 'b' }, { key: 'car:bmw_m4_gt3', label: 'c' }, { key: 'track:zolder', label: 'd' }];
    expect(usedCredits('acc', specs, empty, content).map((c) => c.image)).toEqual(['/launchpics/Spa.webp', '/launchpics/M4.webp']);
    expect(usedCredits('acc', specs, { ...empty, own: { 'track:spa': 1 } }, content)).toHaveLength(1);
  });

  it('plain cards: initials and a stable hue', () => {
    expect(initials('Lamborghini Huracán GT3 Evo2')).toBe('LHG');
    expect(initials('McLaren 720S GT3')).toBe('M7G');
    expect(initials('zolder')).toBe('ZO');
    expect(hue('track:zolder')).toBe(hue('track:zolder'));
    expect(hue('track:zolder')).not.toBe(hue('track:spa'));
    expect(hue('car:x')).toBeGreaterThanOrEqual(0);
    expect(hue('car:x')).toBeLessThan(360);
  });

  it('the start dot sits on the first point', () => {
    expect(startOf('M12.5 40.1L13 41Z')).toEqual([12.5, 40.1]);
    expect(startOf('')).toBeNull();
  });
});
