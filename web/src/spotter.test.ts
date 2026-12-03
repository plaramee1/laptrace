import { describe, expect, it } from 'vitest';
import { PlayQueue, type EngMsg } from './engineer';
import { enqueue, interrupts, PhraseCache, sidesHtml } from './spotter';

const msg = (id: number, kind: string, text = 'Fuel for five laps.'): EngMsg =>
  ({ id, kind, priority: kind === 'spotter' ? 'urgent' : 'normal', text, speech: text, audio: `/api/engineer/audio/${id}`, synth_ms: 0, error: null });

describe('spotter queue', () => {
  it('goes first and replaces an unsaid spotter call', () => {
    const q = new PlayQueue();
    q.push(msg(1, 'fuel'));
    q.push(msg(2, 'lap'));
    q.push(msg(3, 'spotter', 'Car left'));
    q.push(msg(4, 'spotter', 'Three wide'));
    expect([q.next(), q.next(), q.next()].map((m) => m?.text)).toEqual(['Three wide', 'Fuel for five laps.', 'Fuel for five laps.']);
    expect(q.next()).toBeUndefined();
  });
  it('leaves other messages in arrival order', () => {
    expect(enqueue([msg(1, 'fuel')], msg(2, 'lap')).map((m) => m.id)).toEqual([1, 2]);
  });
});

describe('spotter interrupts', () => {
  it('a long message, and an older call', () => {
    expect(interrupts(msg(2, 'spotter'), msg(1, 'fuel'), 2.5)).toBe(true);
    expect(interrupts(msg(2, 'spotter'), msg(1, 'spotter'), 0.2)).toBe(true);
  });
  it('lets a short tail finish, and never for other messages', () => {
    expect(interrupts(msg(2, 'spotter'), msg(1, 'fuel'), 0.3)).toBe(false);
    expect(interrupts(msg(2, 'lap'), msg(1, 'fuel'), 5)).toBe(false);
    expect(interrupts(msg(2, 'spotter'), null, 0)).toBe(false);
  });
});

describe('phrase cache', () => {
  const list = (voice: string) => ({ voice, phrases: [{ speech: 'Car left', audio: '/a/0' }, { speech: 'Clear', audio: '/a/1' }] });
  it('fetches and decodes every phrase, again only for a new voice', async () => {
    let voice = 'am_michael|1.00';
    const got: string[] = [];
    const get = async (url: string) => {
      got.push(url);
      return url === '/api/spotter/phrases' ? new Response(JSON.stringify(list(voice))) : new Response(new ArrayBuffer(8));
    };
    const ctx = { decodeAudioData: async () => ({ duration: 0.5 }) as unknown as AudioBuffer } as unknown as BaseAudioContext;
    const c = new PhraseCache();
    await c.load(ctx, get);
    expect(c.size).toBe(2);
    expect(c.get('Car left')).toBeDefined();
    expect(got).toEqual(['/api/spotter/phrases', '/a/0', '/a/1']);
    await c.load(ctx, get);
    expect(got.length).toBe(4); // only the list
    voice = 'bf_emma|1.00';
    await c.load(ctx, get);
    expect(got.length).toBe(7);
    expect(c.voice).toBe('bf_emma|1.00');
  });
});

describe('overlap indicator', () => {
  it('lights the side with a car', () => {
    const h = sidesHtml({ left: true, right: false }, true);
    expect(h).toContain('spot-bar left hot');
    expect(h).not.toContain('spot-bar right hot');
    expect(h).toContain('title="Car left"');
    expect(sidesHtml({ left: true, right: true }, true)).toContain('Three wide');
    expect(sidesHtml({ left: false, right: false }, false)).toContain('spot-ind off');
  });
});
