// The spotter (#85) in the browser: its calls jump the engineer's queue and
// interrupt a long message, play from WAVs fetched and decoded when the panel
// opens (no network on a call), and skip the radio static. Also the pit wall's
// left/right overlap indicator, fed by /ws/spotter. The geometry runs in the
// server (crates/server/src/spotter.rs).

import './spotter.css';

export interface Sides { left: boolean; right: boolean }

export const isSpot = (m: { kind: string } | null | undefined) => m?.kind === 'spotter';

/**
 * Whether an incoming message stops the one playing. A spotter call stops an
 * older spotter call (it is out of date) and any other message with more than
 * `INTERRUPT_LEFT_S` still to say; a short tail is let finish.
 */
export const INTERRUPT_LEFT_S = 0.4;
export function interrupts(incoming: { kind: string }, playing: { kind: string } | null, leftS: number): boolean {
  if (!isSpot(incoming) || !playing) return false;
  return isSpot(playing) || leftS > INTERRUPT_LEFT_S;
}

/** Queue order: a spotter call goes first and replaces any spotter call not yet said. */
export function enqueue<T extends { kind: string }>(q: T[], m: T): T[] {
  return isSpot(m) ? [m, ...q.filter((x) => !isSpot(x))] : [...q, m];
}

export interface PhraseList { voice: string; phrases: Array<{ speech: string; audio: string }> }

/** Decoded spotter phrases for one voice, keyed by speech. */
export class PhraseCache {
  voice = '';
  private map = new Map<string, AudioBuffer>();
  private loading: Promise<void> | null = null;
  get(speech: string) { return this.map.get(speech); }
  get size() { return this.map.size; }

  /** Fetch and decode every phrase (again only when the voice changed). */
  load(ctx: BaseAudioContext, get: (url: string) => Promise<Response> = fetch): Promise<void> {
    if (this.loading) return this.loading;
    this.loading = (async () => {
      const list = (await (await get('/api/spotter/phrases')).json()) as PhraseList;
      if (list.voice === this.voice && this.map.size === list.phrases.length) return;
      const next = new Map<string, AudioBuffer>();
      await Promise.all(list.phrases.map(async (p) => {
        const r = await get(p.audio);
        if (r.ok) next.set(p.speech, await ctx.decodeAudioData(await r.arrayBuffer()));
      }));
      this.map = next;
      this.voice = list.voice;
    })().catch(() => {}).finally(() => { this.loading = null; });
    return this.loading;
  }
}

// ---------------------------------------------------------------- indicator

/** A small car with a bar on each side that lights when a car is alongside. */
export function sidesHtml(s: Sides, on: boolean): string {
  const bar = (k: 'left' | 'right') => `<div class="spot-bar ${k}${s[k] ? ' hot' : ''}"></div>`;
  const title = !on ? 'Spotter off' : s.left && s.right ? 'Three wide' : s.left ? 'Car left' : s.right ? 'Car right' : 'Clear';
  return `<div class="spot-ind${on ? '' : ' off'}" title="${title}">${bar('left')}<div class="spot-car"></div>${bar('right')}</div>`;
}

/** The overlap indicator; `host` sits beside the track relative. Returns the cleanup. */
export function mountSpotter(host: HTMLElement, on: () => boolean): () => void {
  host.classList.add('spot');
  host.parentElement?.classList.add('has-spot');
  let sides: Sides = { left: false, right: false };
  let closed = false;
  let ws: WebSocket | null = null;
  const render = () => { host.innerHTML = sidesHtml(sides, on()); };
  const connect = () => {
    if (closed) return;
    ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/spotter`);
    ws.onmessage = (e) => { sides = JSON.parse(e.data) as Sides; render(); };
    ws.onclose = () => { sides = { left: false, right: false }; render(); if (!closed) setTimeout(connect, 1500); };
  };
  render();
  connect();
  const timer = setInterval(render, 1000); // follows the on/off setting
  return () => { closed = true; ws?.close(); clearInterval(timer); };
}
