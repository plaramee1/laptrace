// Keep the screen on while a driving page is open (#37).
//
// The phone opens laptrace over plain http, where the Wake Lock API does not
// exist (it needs a secure context). There, a playing video keeps the screen
// on instead. Safari's rule (WebKit HTMLMediaElement::shouldDisableSleep) is
// strict: the video must have an audio track, must NOT be muted and must NOT
// have the `loop` attribute. So /awake.mp4 carries a silent audio track, and
// it is rewound by hand before it ends. Starting it needs a tap.

import './awake.css';

/** off: switched off. tap: waiting for a tap. on: the screen stays on. failed: the browser refused. */
export type Phase = 'off' | 'tap' | 'on' | 'failed';
export type Page = 'phone' | 'pitwall';

/** Something that holds the screen on. `start` rejects when the browser refuses. */
export interface Holder {
  start(): Promise<void>;
  stop(): void;
  /** Called when the browser let go by itself. */
  onLost: () => void;
}

export interface Store { getItem(k: string): string | null; setItem(k: string, v: string): void }

const storeKey = (page: Page) => `laptrace.awake.${page}`;

/** Saved choice. The phone starts on, the pit wall (usually a monitor) off. */
export function loadAwake(page: Page, store: Store): boolean {
  let v: string | null = null;
  try { v = store.getItem(storeKey(page)); } catch { /* private mode */ }
  return v === null ? page === 'phone' : v === '1';
}

export function saveAwake(page: Page, on: boolean, store: Store): void {
  try { store.setItem(storeKey(page), on ? '1' : '0'); } catch { /* private mode */ }
}

export function chipFor(phase: Phase): { text: string; cls: string; title: string } {
  switch (phase) {
    case 'on': return { text: 'Screen stays on', cls: 'aw-on', title: 'Tap to let the screen turn off' };
    case 'tap': return { text: 'Tap to keep screen on', cls: 'aw-tap', title: 'The browser needs one tap first' };
    case 'failed': return { text: "Can't keep screen on", cls: 'aw-failed', title: 'The browser refused. Tap to try again' };
    default: return { text: 'Screen can turn off', cls: 'aw-off', title: 'Tap to keep the screen on' };
  }
}

/** The switch, without any DOM: tries each holder in order and keeps the one that works. */
export class Awake {
  phase: Phase = 'off';
  private held: Holder | null = null;
  private busy = false;
  /** Bumped when switched off or closed, so a late start is dropped. */
  private gen = 0;

  constructor(private holders: Holder[], private visible: () => boolean, private changed: (p: Phase) => void = () => {}) {
    for (const h of holders) h.onLost = () => { if (this.held === h) { this.held = null; this.set('tap'); void this.arm(false); } };
  }

  private set(p: Phase) {
    if (p !== this.phase) { this.phase = p; this.changed(p); }
  }

  private isOff() { return this.phase === 'off'; }

  /** Switch on. `tapped`: called from a tap, so a refusal is final rather than "needs a tap". */
  async switchOn(tapped: boolean): Promise<void> {
    if (this.phase === 'off') this.set('tap');
    await this.arm(tapped);
  }

  switchOff(): void {
    this.gen++;
    this.busy = false;
    for (const h of this.holders) h.stop();
    this.held = null;
    this.set('off');
  }

  /** The chip: off ⇄ on; while waiting or refused, a tap tries again. */
  async toggle(): Promise<void> {
    if (this.phase === 'on') this.switchOff();
    else await this.switchOn(true);
  }

  /** A tap anywhere on the page. */
  async tapped(): Promise<void> {
    if (this.phase === 'tap') await this.arm(true);
  }

  /** The page came back (screen unlocked, app switched): browsers let go while hidden, so take it again. */
  async shown(): Promise<void> {
    if (this.phase === 'off' || !this.visible()) return;
    await this.arm(false);
  }

  private async arm(tapped: boolean): Promise<void> {
    // A tap is never dropped behind a slower attempt without one.
    if (this.phase === 'off' || !this.visible() || (this.busy && !tapped)) return;
    const gen = ++this.gen;
    this.busy = true;
    const held = this.held;
    for (const h of held ? [held] : this.holders) {
      let ok = true;
      try { await h.start(); } catch { ok = false; }
      if (gen !== this.gen) {
        // Switched off (or overtaken by a newer try) while starting.
        if (ok && this.isOff()) h.stop();
        return;
      }
      if (!ok) continue;
      this.held = h;
      this.busy = false;
      this.set('on');
      return;
    }
    this.held = null;
    this.busy = false;
    this.set(tapped ? 'failed' : 'tap');
  }
}

// ---------------------------------------------------------------- holders

interface Sentinel { released: boolean; release(): Promise<void>; addEventListener(t: 'release', f: () => void): void }
interface WakeLockApi { request(type: 'screen'): Promise<Sentinel> }

/** The real Wake Lock API (https, or http://localhost). */
export function lockHolder(api: WakeLockApi): Holder {
  let lock: Sentinel | null = null;
  const h: Holder = {
    onLost: () => {},
    async start() {
      if (lock && !lock.released) return;
      const l = await api.request('screen');
      if (lock && !lock.released) return void l.release().catch(() => {}); // two requests at once: keep one
      lock = l;
      l.addEventListener('release', () => { if (lock === l) { lock = null; h.onLost(); } });
    },
    stop() {
      const l = lock;
      lock = null;
      void l?.release().catch(() => {});
    },
  };
  return h;
}

/** Seconds before the end at which the video is rewound (it must never reach the end). */
const REWIND_S = 5;
export const shouldRewind = (time: number, duration: number) => duration > REWIND_S && time > duration - REWIND_S;

/** One element for the whole visit: once a tap has started it, Safari lets it start again without one. */
let video: HTMLVideoElement | null = null;
/** The holder the video is playing for. */
let owner: Holder | null = null;

function awakeVideo(): HTMLVideoElement {
  if (video) return video;
  const v = document.createElement('video');
  v.src = '/awake.mp4';
  v.className = 'aw-video';
  v.preload = 'auto';
  v.title = 'laptrace';
  v.setAttribute('playsinline', '');
  v.setAttribute('aria-hidden', 'true');
  v.tabIndex = -1;
  // Safari ignores muted or looping videos: see the top of this file.
  v.muted = false;
  v.loop = false;
  v.disableRemotePlayback = true;
  v.addEventListener('timeupdate', () => { if (shouldRewind(v.currentTime, v.duration)) v.currentTime = 0; });
  // A call, Siri or the lock screen pauses it.
  const lost = () => {
    const o = owner;
    if (!o || !v.paused && !v.ended) return;
    owner = null;
    o.onLost();
  };
  v.addEventListener('pause', lost);
  v.addEventListener('ended', lost);
  document.body.append(v);
  video = v;
  return v;
}

/** Mix with music instead of stopping it (Safari 16.4+). */
function audioSession(type: 'ambient' | 'auto') {
  const s = (navigator as Navigator & { audioSession?: { type: string } }).audioSession;
  if (s) try { s.type = type; } catch { /* not allowed here */ }
}

export function videoHolder(): Holder {
  const h: Holder = {
    onLost: () => {},
    async start() {
      audioSession('ambient');
      await awakeVideo().play();
      owner = h;
    },
    stop() {
      if (owner !== null && owner !== h) return;
      owner = null;
      video?.pause();
      audioSession('auto');
    },
  };
  return h;
}

// ---------------------------------------------------------------- page

function pageHolders(): Holder[] {
  const api = (navigator as Navigator & { wakeLock?: WakeLockApi }).wakeLock;
  return window.isSecureContext && api ? [lockHolder(api), videoHolder()] : [videoHolder()];
}

/** Add the chip to a driving page. Returns the function that lets go when the page closes. */
export function mountAwake(host: HTMLElement, page: Page): () => void {
  const chip = document.createElement('button');
  chip.type = 'button';
  const draw = (p: Phase) => {
    const c = chipFor(p);
    chip.className = `aw-chip aw-${page} ${c.cls}`;
    chip.textContent = c.text;
    chip.title = c.title;
    chip.setAttribute('aria-pressed', String(p === 'on'));
  };
  const awake = new Awake(pageHolders(), () => document.visibilityState === 'visible', draw);
  draw(awake.phase);
  host.append(chip);

  chip.addEventListener('click', () => {
    const wasOn = awake.phase === 'on';
    saveAwake(page, !wasOn, localStorage);
    void awake.toggle();
  });
  // iOS does not send `click` for taps on plain elements; touchend it does.
  const onTap = (e: Event) => { if (!chip.contains(e.target as Node)) void awake.tapped(); };
  const onVisible = () => void awake.shown();
  document.addEventListener('touchend', onTap, true);
  document.addEventListener('click', onTap, true);
  document.addEventListener('visibilitychange', onVisible);
  window.addEventListener('pageshow', onVisible);
  if (loadAwake(page, localStorage)) void awake.switchOn(false);

  return () => {
    awake.switchOff();
    document.removeEventListener('touchend', onTap, true);
    document.removeEventListener('click', onTap, true);
    document.removeEventListener('visibilitychange', onVisible);
    window.removeEventListener('pageshow', onVisible);
    chip.remove();
  };
}
