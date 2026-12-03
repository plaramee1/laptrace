// Race engineer panel on the pit wall (#33): on/off, voice, chattiness, a test
// button and a caption of what was said. The rules run in the server
// (crates/server/src/engineer.rs) and send each message on /ws/engineer with a
// WAV from the Kokoro sidecar; this browser plays it.
//
// Team-radio feel, all Web Audio (no sound files): a click and a short burst of
// band-limited static before each message, a shorter one when it ends (the
// push-to-talk released), and an optional 'radio' filter on the voice
// (band-pass ~300 Hz–3.4 kHz plus light saturation). Those are per-browser
// settings (localStorage); the rest live in the server.

import './engineer.css';
import { isTalkNotice, mountTalk } from './talk';
import { enqueue, interrupts, isSpot, mountSpotter, PhraseCache } from './spotter';
import { codriverFirst } from './codriver';

export type Chattiness = 'minimal' | 'normal' | 'chatty';

export type EngMode = 'auto' | 'race' | 'coach';

export interface EngSettings {
  enabled: boolean;
  chattiness: Chattiness;
  /** auto = coach in practice/hotlap, race engineer in races (#49). */
  mode?: EngMode;
  voice: string;
  speed: number;
  min_gap_s: number;
  tyre_temp_lo: number;
  tyre_temp_hi: number;
  psi_lo: number;
  psi_hi: number;
  /** Spotter calls in races (#85). */
  spotter?: boolean;
  /** Coach mode: say when a corner was braked too early. */
  brake_points?: boolean;
}

export interface EngMsg {
  id: number;
  kind: string;
  priority: 'low' | 'normal' | 'high' | 'urgent';
  text: string;
  speech: string;
  audio: string | null;
  synth_ms: number;
  error: string | null;
}

export const VOICES: Array<[string, string]> = [
  ['am_michael', 'Michael (US)'],
  ['bm_george', 'George (UK)'],
  ['am_adam', 'Adam (US)'],
  ['bm_lewis', 'Lewis (UK)'],
  ['af_heart', 'Heart (US)'],
  ['bf_emma', 'Emma (UK)'],
];

// ---------------------------------------------------------------- radio settings

export interface RadioPrefs {
  /** Click + static before and after each message. */
  static: boolean;
  /** 0..1, relative to the voice. */
  staticVolume: number;
  /** Band-pass + saturation on the voice. */
  radioFilter: boolean;
  /** Master volume 0..1. */
  volume: number;
}

export const RADIO_KEY = 'laptrace.engineer.radio';
export const RADIO_DEFAULTS: RadioPrefs = { static: true, staticVolume: 0.35, radioFilter: true, volume: 0.9 };

const clamp01 = (v: unknown, d: number) => (typeof v === 'number' && Number.isFinite(v) ? Math.min(1, Math.max(0, v)) : d);

export function loadRadio(raw: string | null): RadioPrefs {
  let o: Partial<RadioPrefs> = {};
  try { o = raw ? (JSON.parse(raw) as Partial<RadioPrefs>) : {}; } catch { o = {}; }
  if (typeof o !== 'object' || o === null) o = {};
  return {
    static: typeof o.static === 'boolean' ? o.static : RADIO_DEFAULTS.static,
    staticVolume: clamp01(o.staticVolume, RADIO_DEFAULTS.staticVolume),
    radioFilter: typeof o.radioFilter === 'boolean' ? o.radioFilter : RADIO_DEFAULTS.radioFilter,
    volume: clamp01(o.volume, RADIO_DEFAULTS.volume),
  };
}

// ---------------------------------------------------------------- radio sound (pure parts)

/** Static burst lengths (s): before the message and at its end. */
export const OPEN_S = 0.2;
export const CLOSE_S = 0.09;
/** Silence between the static and the voice, and after the voice. */
export const GAP_S = 0.03;

/**
 * White noise with a fast attack and a quick fade, `ms` long. The band
 * limiting (300 Hz–3 kHz) is done by filters when it plays.
 */
export function noiseBurst(sampleRate: number, ms: number, rand: () => number = Math.random): Float32Array {
  const n = Math.max(1, Math.round((sampleRate * ms) / 1000));
  const out = new Float32Array(n);
  const attack = Math.max(1, Math.round(sampleRate * 0.004));
  for (let i = 0; i < n; i++) {
    const a = i < attack ? i / attack : 1;
    // Exponential-ish fade over the whole burst, reaching 0 at the end.
    const f = Math.pow(1 - i / n, 1.6);
    out[i] = (rand() * 2 - 1) * a * f;
  }
  return out;
}

/** The squelch click: a few ms of a damped ~1.6 kHz ring after a sharp edge. */
export function clickPulse(sampleRate: number, ms = 8): Float32Array {
  const n = Math.max(2, Math.round((sampleRate * ms) / 1000));
  const out = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const t = i / sampleRate;
    out[i] = Math.exp(-t * 900) * Math.sin(2 * Math.PI * 1600 * t + Math.PI / 2) * (i === n - 1 ? 0 : 1);
  }
  return out;
}

/** Soft clipping curve for the radio filter: tanh(k·x) normalised to ±1. */
export function saturationCurve(n = 1024, drive = 2.2): Float32Array<ArrayBuffer> {
  const out = new Float32Array(new ArrayBuffer(n * 4));
  const norm = Math.tanh(drive);
  for (let i = 0; i < n; i++) {
    const x = (i / (n - 1)) * 2 - 1;
    out[i] = Math.tanh(drive * x) / norm;
  }
  return out;
}

/** When each part plays, from `start` (s): static → voice → closing static. No overlap. */
export function cueTimeline(start: number, voiceS: number, withStatic: boolean) {
  const voiceAt = withStatic ? start + OPEN_S + GAP_S : start;
  const voiceEnd = voiceAt + voiceS;
  const closeAt = withStatic ? voiceEnd + GAP_S : voiceEnd;
  const end = withStatic ? closeAt + CLOSE_S : voiceEnd;
  return { openAt: start, voiceAt, closeAt, end };
}

/** "12 s ago", "3 min ago". */
export function ago(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} s ago` : `${Math.round(s / 60)} min ago`;
}

/** Messages to play, in arrival order, each id once (the test reply also comes over the socket);
 *  a spotter call goes first and replaces an unsaid one (#85). */
export class PlayQueue {
  private seen = new Set<number>();
  private q: EngMsg[] = [];
  push(m: EngMsg): boolean {
    if (this.seen.has(m.id)) return false;
    this.seen.add(m.id);
    if (this.seen.size > 200) this.seen = new Set([...this.seen].slice(-100));
    this.q = codriverFirst(enqueue(this.q, m)); // co-driver calls next (#76)
    return true;
  }
  next(): EngMsg | undefined { return this.q.shift(); }
  peek(): EngMsg | undefined { return this.q[0]; }
  get length() { return this.q.length; }
}

// ---------------------------------------------------------------- playback

class Radio {
  ctx: AudioContext | null = null;

  /** Must first be called from a click (browsers keep audio off until then). */
  unlock() {
    if (!this.ctx) this.ctx = new AudioContext();
    void this.ctx.resume();
  }

  get ready() { return this.ctx?.state === 'running'; }

  private buffer(data: Float32Array) {
    const ctx = this.ctx!;
    const b = ctx.createBuffer(1, data.length, ctx.sampleRate);
    b.getChannelData(0).set(data);
    return b;
  }

  /** Click + band-limited static at `at`, `s` long. */
  private cue(at: number, s: number, prefs: RadioPrefs, out: AudioNode) {
    const ctx = this.ctx!;
    const g = ctx.createGain();
    g.gain.value = prefs.staticVolume * 0.6;
    const hp = ctx.createBiquadFilter(); hp.type = 'highpass'; hp.frequency.value = 300;
    const lp = ctx.createBiquadFilter(); lp.type = 'lowpass'; lp.frequency.value = 3000;
    hp.connect(lp).connect(g).connect(out);
    const noise = ctx.createBufferSource();
    noise.buffer = this.buffer(noiseBurst(ctx.sampleRate, s * 1000));
    noise.connect(hp);
    noise.start(at);
    const click = ctx.createBufferSource();
    click.buffer = this.buffer(clickPulse(ctx.sampleRate));
    const cg = ctx.createGain(); cg.gain.value = prefs.staticVolume * 0.8;
    click.connect(cg).connect(out);
    click.start(at);
  }

  decode(wav: ArrayBuffer) { return this.ctx!.decodeAudioData(wav); }

  /**
   * Starts one message; `done` resolves when its last sound has ended or it was
   * stopped. Spotter calls (#85) go without the static and start sooner.
   */
  start(voice: AudioBuffer, prefs: RadioPrefs, spot = false): Playback {
    const ctx = this.ctx!;
    const withStatic = prefs.static && !spot;
    const master = ctx.createGain();
    master.gain.value = prefs.volume;
    master.connect(ctx.destination);
    const tl = cueTimeline(ctx.currentTime + (spot ? 0.005 : 0.03), voice.duration, withStatic);
    if (withStatic) this.cue(tl.openAt, OPEN_S, prefs, master);
    const src = ctx.createBufferSource();
    src.buffer = voice;
    if (prefs.radioFilter) {
      const hp = ctx.createBiquadFilter(); hp.type = 'highpass'; hp.frequency.value = 300; hp.Q.value = 0.8;
      const lp = ctx.createBiquadFilter(); lp.type = 'lowpass'; lp.frequency.value = 3400; lp.Q.value = 0.8;
      const pre = ctx.createGain(); pre.gain.value = 1.6;
      const sat = ctx.createWaveShaper(); sat.curve = saturationCurve(); sat.oversample = '2x';
      const post = ctx.createGain(); post.gain.value = 0.8;
      src.connect(hp).connect(lp).connect(pre).connect(sat).connect(post).connect(master);
    } else {
      src.connect(master);
    }
    src.start(tl.voiceAt);
    if (withStatic) this.cue(tl.closeAt, CLOSE_S, prefs, master);
    let finish = () => {};
    const done = new Promise<void>((r) => {
      const timer = setTimeout(r, Math.max(0, (tl.end - ctx.currentTime) * 1000) + 60);
      finish = () => { clearTimeout(timer); r(); };
    }).then(() => master.disconnect());
    // Wall clock of the first sample at the speakers (latency checks).
    const audibleAt = Date.now() + (tl.voiceAt - ctx.currentTime + (ctx.outputLatency || 0)) * 1000;
    return {
      done,
      audibleAt,
      left: () => Math.max(0, tl.end - ctx.currentTime),
      stop: () => { master.gain.setTargetAtTime(0, ctx.currentTime, 0.01); setTimeout(finish, 40); },
    };
  }
}

interface Playback { done: Promise<void>; audibleAt: number; left(): number; stop(): void }

// ---------------------------------------------------------------- panel

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

/** The engineer panel; `host` is an empty element inside the pit wall. */
export function mountEngineer(host: HTMLElement): () => void {
  host.classList.add('eng');
  host.innerHTML = `
    <div class="eng-bar">
      <button class="eng-toggle" id="eng-toggle">Engineer</button>
      <select id="eng-voice" title="Voice">${VOICES.map(([v, l]) => `<option value="${v}">${l}</option>`).join('')}</select>
      <select id="eng-mode" title="Race engineer in races, driving coach in practice and hotlap (Auto picks from the session)">
        <option value="auto">Auto</option><option value="race">Race</option><option value="coach">Coach</option>
      </select>
      <select id="eng-chat" title="How much the engineer says">
        <option value="minimal">Minimal</option><option value="normal">Normal</option><option value="chatty">Chatty</option>
      </select>
      <label title="Spotter in races: car left, car right, clear"><input type="checkbox" id="eng-spot"> Spotter</label>
      <label title="Coach mode: after a corner braked 15 m or more earlier than your best lap that cost a tenth or more"><input type="checkbox" id="eng-brake"> Brake points</label>
      <label title="Radio click and static before each message"><input type="checkbox" id="eng-static"> Static</label>
      <input type="range" id="eng-svol" min="0" max="1" step="0.05" title="Static volume">
      <label title="Band-pass and light saturation on the voice"><input type="checkbox" id="eng-filter"> Radio</label>
      <input type="range" id="eng-vol" min="0" max="1" step="0.05" title="Volume">
      <button id="eng-test">Test</button>
      <span class="eng-state" id="eng-state"></span>
    </div>
    <div class="eng-caption" id="eng-caption"><span class="muted">Nothing said yet.</span></div>
    <div id="eng-talk"></div>`;
  const $ = <T extends HTMLElement>(id: string) => host.querySelector<T>('#' + id)!;
  const radio = new Radio();
  const queue = new PlayQueue();
  const phrases = new PhraseCache();
  let current: { m: EngMsg; p: Playback } | null = null;
  let prefs = loadRadio(localStorage.getItem(RADIO_KEY));
  let settings: EngSettings | null = null;
  let last: { m: EngMsg; at: number } | null = null;
  let playing = false;
  let closed = false;
  let ws: WebSocket | null = null;
  let voiceNote = '';

  const savePrefs = () => localStorage.setItem(RADIO_KEY, JSON.stringify(prefs));
  const showPrefs = () => {
    $<HTMLInputElement>('eng-static').checked = prefs.static;
    $<HTMLInputElement>('eng-svol').value = String(prefs.staticVolume);
    $<HTMLInputElement>('eng-svol').disabled = !prefs.static;
    $<HTMLInputElement>('eng-filter').checked = prefs.radioFilter;
    $<HTMLInputElement>('eng-vol').value = String(prefs.volume);
  };
  const showSettings = () => {
    if (!settings) return;
    const t = $('eng-toggle');
    t.textContent = settings.enabled ? 'Engineer ON' : 'Engineer OFF';
    t.classList.toggle('on', settings.enabled);
    $<HTMLSelectElement>('eng-voice').value = settings.voice;
    $<HTMLSelectElement>('eng-chat').value = settings.chattiness;
    $<HTMLSelectElement>('eng-mode').value = settings.mode ?? 'auto';
    $<HTMLInputElement>('eng-spot').checked = settings.spotter ?? true;
    $<HTMLInputElement>('eng-brake').checked = settings.brake_points ?? true;
    loadPhrases();
  };
  const spotOn = () => !!settings?.enabled && (settings.spotter ?? true);
  // Spotter phrases decoded up front, once sound is allowed (a reload needs a click).
  const loadPhrases = () => { if (spotOn() && radio.ready) void phrases.load(radio.ctx!); };
  const showState = () => {
    const needsClick = settings?.enabled && !radio.ready;
    $('eng-state').innerHTML = needsClick ? '<span class="warn">click to allow sound</span>' : esc(voiceNote);
  };
  const showCaption = () => {
    if (!last) return;
    const { m, at } = last;
    const meta = [ago(Date.now() - at), m.audio ? `${m.synth_ms} ms` : m.error ? 'no voice: ' + m.error : ''].filter(Boolean).join(' · ');
    $('eng-caption').innerHTML = `<span class="eng-text pri-${m.priority}">“${esc(m.text)}”</span> <span class="muted">${esc(meta)}</span>`;
  };

  async function putSettings(patch: Partial<EngSettings>) {
    if (!settings) return;
    const r = await fetch('/api/engineer/settings', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ ...settings, ...patch }) });
    if (r.ok) settings = (await r.json()) as EngSettings;
    showSettings(); showState();
  }

  async function pump() {
    if (playing) return;
    playing = true;
    try {
      for (let m = queue.next(); m; m = queue.next()) {
        last = { m, at: Date.now() };
        showCaption();
        if (!m.audio || !radio.ready) {
          // No WAV (sidecar down) or sound not allowed yet: the browser's own voice, if any.
          if (!m.audio && 'speechSynthesis' in window) speechSynthesis.speak(new SpeechSynthesisUtterance(m.speech));
          continue;
        }
        try {
          const spot = isSpot(m);
          const got = Date.now();
          const voice = (spot && phrases.get(m.speech)) || await radio.decode(await (await fetch(m.audio)).arrayBuffer());
          // A newer spotter call came while this one was loading: it goes instead.
          if (spot && isSpot(queue.peek())) continue;
          const p = radio.start(voice, prefs, spot);
          current = { m, p };
          if (spot) console.debug(`[spotter] "${m.text}" id=${m.id} received=${got} audible=${Math.round(p.audibleAt)} cached=${!!phrases.get(m.speech)}`);
          await p.done;
        } catch { /* one bad message must not stop the rest */ } finally { current = null; }
      }
    } finally { playing = false; }
  }

  function receive(m: EngMsg) {
    if (!queue.push(m)) return;
    if (current && interrupts(m, current.m, current.p.left())) current.p.stop();
    void pump();
  }

  function connect() {
    if (closed) return;
    ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/engineer`);
    ws.onmessage = (e) => {
      const m = JSON.parse(e.data) as EngMsg;
      if (isTalkNotice(m)) talk.notice(m); // push-to-talk status from the server (#57)
      else receive(m);
    };
    ws.onclose = () => { if (!closed) setTimeout(connect, 1500); };
  }

  // Controls.
  const unlock = () => { radio.unlock(); setTimeout(() => { showState(); loadPhrases(); }, 100); };
  $('eng-toggle').addEventListener('click', () => { unlock(); void putSettings({ enabled: !settings?.enabled }); });
  $<HTMLSelectElement>('eng-voice').addEventListener('change', (e) => void putSettings({ voice: (e.target as HTMLSelectElement).value }));
  $<HTMLInputElement>('eng-spot').addEventListener('change', (e) => { unlock(); void putSettings({ spotter: (e.target as HTMLInputElement).checked }); });
  $<HTMLInputElement>('eng-brake').addEventListener('change', (e) => void putSettings({ brake_points: (e.target as HTMLInputElement).checked }));
  $<HTMLSelectElement>('eng-mode').addEventListener('change', (e) => void putSettings({ mode: (e.target as HTMLSelectElement).value as EngMode }));
  $<HTMLSelectElement>('eng-chat').addEventListener('change', (e) => void putSettings({ chattiness: (e.target as HTMLSelectElement).value as Chattiness }));
  $<HTMLInputElement>('eng-static').addEventListener('change', (e) => { prefs = { ...prefs, static: (e.target as HTMLInputElement).checked }; savePrefs(); showPrefs(); });
  $<HTMLInputElement>('eng-svol').addEventListener('input', (e) => { prefs = { ...prefs, staticVolume: Number((e.target as HTMLInputElement).value) }; savePrefs(); });
  $<HTMLInputElement>('eng-filter').addEventListener('change', (e) => { prefs = { ...prefs, radioFilter: (e.target as HTMLInputElement).checked }; savePrefs(); });
  $<HTMLInputElement>('eng-vol').addEventListener('input', (e) => { prefs = { ...prefs, volume: Number((e.target as HTMLInputElement).value) }; savePrefs(); });
  $('eng-test').addEventListener('click', async () => {
    unlock();
    const r = await fetch('/api/engineer/test', { method: 'POST' });
    if (r.ok) receive((await r.json()) as EngMsg);
  });
  // Sound needs one click on the page after a reload.
  const anyClick = () => { unlock(); };
  document.addEventListener('pointerdown', anyClick, { once: true });

  showPrefs();
  fetch('/api/engineer/settings').then((r) => r.json()).then((s: EngSettings) => { settings = s; showSettings(); showState(); }).catch(() => {});
  fetch('/api/engineer/voice').then((r) => r.json()).then((h: { ok: boolean; device?: string; error?: string }) => {
    voiceNote = h.ok ? `voice ready (${h.device ?? '?'})` : 'voice not running';
    showState();
  }).catch(() => { voiceNote = 'voice not running'; showState(); });
  const talk = mountTalk($('eng-talk')); // push-to-talk (#57)
  connect();
  // The overlap indicator, between the track relative and this panel on the pit wall.
  let leaveSpot = () => {};
  if (host.parentElement?.classList.contains('pw-row2')) {
    const spot = document.createElement('section');
    host.before(spot);
    leaveSpot = mountSpotter(spot, spotOn);
  }
  const timer = setInterval(() => { showCaption(); showState(); }, 1000);

  return () => {
    closed = true;
    talk.leave();
    leaveSpot();
    ws?.close();
    clearInterval(timer);
    document.removeEventListener('pointerdown', anyClick);
    void radio.ctx?.close();
  };
}
