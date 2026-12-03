// Push-to-talk to the race engineer (#57): hold a wheel button, ask a question,
// let go. The audio goes to the server's ask path: it transcribes it (Whisper in
// the voice sidecar), answers from live data and says the answer over the
// engineer's radio (/ws/engineer).
//
// Browsers only see the wheel and keys while their window has focus, so the
// server reads the button and records the microphone itself (crates/server/src/
// ptt.rs): 'Set talk button' asks it to learn the next wheel press, the mic
// picker lists its PipeWire sources, and its "listening…" / heard notices come
// on /ws/engineer (kind talk_*). The browser path (a key, or a gamepad when the
// server sees no wheel) is kept for testing: it needs the window focused, and the
// microphone needs a secure context (http://localhost:8420 on the game PC).

import './talk.css';
import type { EngMsg } from './engineer';

export type TalkBinding =
  | { kind: 'gamepad'; id: string; index: number }
  | { kind: 'key'; code: string };

export interface TalkPrefs {
  binding: TalkBinding | null;
  /** MediaDeviceInfo.deviceId of the chosen microphone ('' = pick automatically). */
  micId: string;
}

export const TALK_KEY = 'laptrace.engineer.talk';
/** A press shorter than this is a slip, not a question. */
export const MIN_HOLD_MS = 300;

export function loadTalk(raw: string | null): TalkPrefs {
  let o: Record<string, unknown> = {};
  try { o = raw ? (JSON.parse(raw) as Record<string, unknown>) : {}; } catch { o = {}; }
  if (typeof o !== 'object' || o === null) o = {};
  const b = o.binding as Record<string, unknown> | null | undefined;
  let binding: TalkBinding | null = null;
  if (b && b.kind === 'gamepad' && typeof b.id === 'string' && Number.isInteger(b.index) && (b.index as number) >= 0) {
    binding = { kind: 'gamepad', id: b.id, index: b.index as number };
  } else if (b && b.kind === 'key' && typeof b.code === 'string' && b.code) {
    binding = { kind: 'key', code: b.code };
  }
  return { binding, micId: typeof o.micId === 'string' ? o.micId : '' };
}

/** Short name of a gamepad: "Moza R9 Base (Vendor: 346e …)" → "Moza R9 Base". */
export function padName(id: string): string {
  const n = id.replace(/\s*\((?:Vendor|STANDARD)[^)]*\)\s*$/i, '').replace(/^[0-9a-f]{4}-[0-9a-f]{4}-/i, '').trim();
  return n || 'Gamepad';
}

/** "Moza R9 Base button 7", "key F". */
export function bindingLabel(b: TalkBinding | null): string {
  if (!b) return 'no talk button';
  if (b.kind === 'key') return 'key ' + b.code.replace(/^Key/, '').replace(/^Digit/, '');
  return `${padName(b.id)} button ${b.index + 1}`;
}

export interface MicInfo { deviceId: string; label: string }

/**
 * The microphone to use: the saved one if it is still there, else a Logitech
 * PRO X headset if one is plugged in, else the system default (first).
 */
export function pickMic(mics: MicInfo[], saved: string): string {
  if (!mics.length) return '';
  if (saved && mics.some((m) => m.deviceId === saved)) return saved;
  const pro = mics.find((m) => /pro x|logitech/i.test(m.label));
  if (pro) return pro.deviceId;
  return (mics.find((m) => m.deviceId === 'default') ?? mics[0]).deviceId;
}

/** Labels are empty until the page has microphone permission. */
export const micLabel = (m: MicInfo, i: number) => m.label || `Microphone ${i + 1}`;

/** Pressed button indices of a gamepad snapshot. */
export const pressedOf = (buttons: ReadonlyArray<{ pressed: boolean }>) => buttons.flatMap((b, i) => (b.pressed ? [i] : []));

/** Buttons pressed now that were not pressed before (for 'Set talk button'). */
export function newPresses(before: Map<string, number[]>, pads: ReadonlyArray<{ id: string; buttons: ReadonlyArray<{ pressed: boolean }> } | null>): { id: string; index: number } | null {
  for (const p of pads) {
    if (!p) continue;
    const was = before.get(p.id) ?? [];
    const now = pressedOf(p.buttons);
    const fresh = now.find((i) => !was.includes(i));
    if (fresh !== undefined) return { id: p.id, index: fresh };
  }
  return null;
}

/** Is the bound gamepad button held, in this snapshot? */
export function padHeld(b: TalkBinding | null, pads: ReadonlyArray<{ id: string; buttons: ReadonlyArray<{ pressed: boolean }> } | null>): boolean {
  if (!b || b.kind !== 'gamepad') return false;
  return pads.some((p) => !!p && p.id === b.id && !!p.buttons[b.index]?.pressed);
}

/** Why the microphone cannot work here, or null when it can. */
export function micBlocked(secure: boolean, hasMedia: boolean, host: string): string | null {
  if (!secure) return `The microphone only works on http://localhost:8420 (on the game PC), not ${host}.`;
  if (!hasMedia) return 'This browser has no microphone access.';
  return null;
}

/** A recording format the browser has and the sidecar reads. */
export function recordingType(supported: (t: string) => boolean): string {
  return ['audio/webm;codecs=opus', 'audio/ogg;codecs=opus', 'audio/webm', 'audio/ogg', 'audio/mp4'].find(supported) ?? '';
}

export interface AskReply {
  heard: string;
  intent: string;
  transcribe_ms: number;
  total_ms: number;
  answer: { text: string };
}

// ---------------------------------------------------------------- server push-to-talk

/** GET /api/talk. */
export interface ServerTalk {
  binding: { device: string; code: number; label: string } | null;
  /** PipeWire source name, '' = automatic. */
  mic: string;
  devices: Array<{ name: string; label: string }>;
  learning: boolean;
  listening: boolean;
}

export interface ServerSource { name: string; label: string }

/** A push-to-talk notice from the server (shown, never spoken). */
export const isTalkNotice = (m: Pick<EngMsg, 'kind'>) => m.kind.startsWith('talk_');

/** Status line for a notice; null = back to the idle hint. */
export function noticeStatus(kind: string, text: string): { text: string; cls: string } | null {
  switch (kind) {
    case 'talk_listening': return { text: text || 'listening…', cls: 'live' };
    case 'talk_thinking': return { text: '…', cls: 'muted' };
    case 'talk_heard': return { text, cls: '' };
    case 'talk_error': return { text, cls: 'warn' };
    default: return null;
  }
}

/** The server's microphone choices: Automatic (naming what it picks now), then each source. */
export function serverMicOptions(sources: ServerSource[], auto: string | null): Array<{ value: string; label: string }> {
  const a = sources.find((s) => s.name === auto);
  return [{ value: '', label: a ? `Auto: ${a.label}` : 'Auto' }, ...sources.map((s) => ({ value: s.name, label: s.label }))];
}

/** Idle hint with a server binding: the wheel may be off. */
export function serverIdle(t: ServerTalk): { text: string; cls: string } {
  const b = t.binding!;
  if (!t.devices.some((d) => d.name === b.device)) return { text: `${b.label.replace(/ button \d+$/, '')} not found: wheel off?`, cls: 'warn' };
  return { text: `Hold ${b.label} to ask`, cls: 'muted' };
}

// ---------------------------------------------------------------- panel

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

const pads = (): ReadonlyArray<Gamepad | null> => (typeof navigator.getGamepads === 'function' ? navigator.getGamepads() : []);

export interface TalkPanel {
  /** A talk_* notice from /ws/engineer. */
  notice(m: EngMsg): void;
  leave(): void;
}

/** The push-to-talk row inside the engineer panel. */
export function mountTalk(host: HTMLElement): TalkPanel {
  host.classList.add('talk');
  host.innerHTML = `
    <button id="talk-set" title="Press this, then the wheel button you want to hold to talk (or a key, for testing)">Set talk button</button>
    <span class="talk-bind" id="talk-bind"></span>
    <button id="talk-clear" class="talk-clear" title="Remove the talk button" hidden>×</button>
    <select id="talk-mic" title="Microphone"></select>
    <span class="talk-status" id="talk-status"></span>`;
  const $ = <T extends HTMLElement>(id: string) => host.querySelector<T>('#' + id)!;
  let prefs = loadTalk(localStorage.getItem(TALK_KEY));
  let server: ServerTalk | null = null;
  let sources: ServerSource[] = [];
  let autoSource: string | null = null;
  let mics: MicInfo[] = [];
  let micId = '';
  /** Waiting for a press: 'server' = the server is learning, 'pad' = this window's gamepads. */
  let picking: '' | 'server' | 'pad' = '';
  let pickToken = 0;
  let pickBase = new Map<string, number[]>();
  let stream: MediaStream | null = null;
  let rec: MediaRecorder | null = null;
  let recStart = 0;
  let held = false;
  let closed = false;
  let blocked = micBlocked(window.isSecureContext, !!navigator.mediaDevices?.getUserMedia, location.host);
  const onServer = () => !!server?.binding;

  const save = () => localStorage.setItem(TALK_KEY, JSON.stringify(prefs));
  const status = (html: string, cls = '') => { const s = $('talk-status'); s.className = 'talk-status ' + cls; s.innerHTML = html; };
  const idle = () => {
    if (onServer()) { const i = serverIdle(server!); return status(esc(i.text), i.cls); }
    if (blocked) return status(esc(blocked), 'warn');
    if (!mics.length) return status('No microphone found', 'warn');
    if (!prefs.binding) return status('Set a talk button to ask the engineer', 'muted');
    status(`Hold ${esc(bindingLabel(prefs.binding))} to ask (this window must have focus)`, 'muted');
  };
  const showBinding = () => {
    const key = prefs.binding?.kind === 'key' ? prefs.binding : null;
    $('talk-bind').textContent = picking === 'server' ? 'press the wheel button… (or a key; Esc cancels)'
      : picking === 'pad' ? 'press a button in this window… (Esc cancels)'
      : onServer() ? server!.binding!.label + (key ? ' · ' + bindingLabel(key) : '')
      : bindingLabel(prefs.binding);
    $('talk-set').classList.toggle('on', !!picking);
    $('talk-clear').hidden = !!picking || !onServer();
  };
  const showMics = () => {
    const sel = $<HTMLSelectElement>('talk-mic');
    if (onServer()) {
      const opts = serverMicOptions(sources, autoSource);
      sel.innerHTML = opts.map((o) => `<option value="${esc(o.value)}">${esc(o.label)}</option>`).join('');
      sel.disabled = false;
      sel.value = opts.some((o) => o.value === server!.mic) ? server!.mic : '';
      return;
    }
    sel.innerHTML = mics.length ? mics.map((m, i) => `<option value="${esc(m.deviceId)}">${esc(micLabel(m, i))}</option>`).join('') : '<option value="">No microphone</option>';
    sel.disabled = !mics.length;
    sel.value = micId;
  };
  const showAll = () => { showBinding(); showMics(); if (!rec) idle(); };

  async function loadServer() {
    try {
      const r = await fetch('/api/talk');
      if (!r.ok) return;
      const was = JSON.stringify(server);
      server = (await r.json()) as ServerTalk;
      if (server.binding && !sources.length) await loadSources();
      if (JSON.stringify(server) !== was && !picking) showAll();
    } catch { /* an older server: the browser path only */ }
  }
  async function loadSources() {
    try {
      const j = (await (await fetch('/api/talk/sources')).json()) as { sources: ServerSource[]; auto: string | null };
      sources = j.sources; autoSource = j.auto;
    } catch { sources = []; }
  }
  async function putServer(patch: Partial<{ binding: { device: string; code: number } | null; mic: string }>) {
    const b = server?.binding;
    const body = { binding: b ? { device: b.device, code: b.code } : null, mic: server?.mic ?? '', ...patch };
    const r = await fetch('/api/talk', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    if (r.ok) server = (await r.json()) as ServerTalk;
    showAll();
  }

  async function listMics() {
    if (blocked) { showMics(); if (!rec) idle(); return; }
    try {
      const all = await navigator.mediaDevices.enumerateDevices();
      mics = all.filter((d) => d.kind === 'audioinput').map((d) => ({ deviceId: d.deviceId, label: d.label }));
    } catch { mics = []; }
    const before = micId;
    micId = pickMic(mics, prefs.micId);
    if (before && before !== micId) dropStream();
    showMics();
    if (!rec) idle();
  }

  function dropStream() {
    stream?.getTracks().forEach((t) => t.stop());
    stream = null;
  }

  async function openMic(): Promise<MediaStream> {
    if (stream && stream.getAudioTracks().some((t) => t.readyState === 'live')) return stream;
    const audio: MediaTrackConstraints = { echoCancellation: true, noiseSuppression: true };
    if (micId && micId !== 'default') audio.deviceId = { exact: micId };
    stream = await navigator.mediaDevices.getUserMedia({ audio });
    // Labels appear once permission is granted.
    if (mics.some((m) => !m.label)) void listMics();
    return stream;
  }

  async function startTalk() {
    if (rec || blocked) return;
    if (!mics.length) { idle(); return; }
    held = true;
    status('listening…', 'live');
    try {
      const s = await openMic();
      if (!held) return; // let go while the microphone was opening
      const type = recordingType((t) => MediaRecorder.isTypeSupported(t));
      const r = new MediaRecorder(s, type ? { mimeType: type } : undefined);
      const chunks: Blob[] = [];
      r.ondataavailable = (e) => { if (e.data.size) chunks.push(e.data); };
      r.onstop = () => void send(new Blob(chunks, { type: r.mimeType || type || 'audio/webm' }), Date.now() - recStart);
      rec = r;
      recStart = Date.now();
      r.start();
    } catch (e) {
      rec = null;
      const name = (e as DOMException)?.name;
      status(name === 'NotFoundError' || name === 'OverconstrainedError' ? 'No microphone found' : name === 'NotAllowedError' ? 'Microphone blocked: allow it for this page' : 'Microphone error: ' + esc(String(e)), 'warn');
    }
  }

  function stopTalk() {
    held = false;
    const r = rec;
    rec = null;
    if (r && r.state !== 'inactive') r.stop();
  }

  async function send(audio: Blob, ms: number) {
    if (ms < MIN_HOLD_MS || !audio.size) { idle(); return; }
    status('…', 'muted');
    try {
      const res = await fetch('/api/engineer/ask', { method: 'POST', headers: { 'Content-Type': audio.type }, body: audio });
      const j = (await res.json()) as AskReply & { error?: string };
      if (!res.ok) { status('Engineer could not hear: ' + esc(j.error ?? `HTTP ${res.status}`), 'warn'); return; }
      status(`<span class="talk-heard">“${esc(j.heard || '…')}”</span> → ${esc(j.answer.text)} <span class="muted">${j.total_ms} ms</span>`);
    } catch (e) {
      status('Engineer could not hear: ' + esc(String(e)), 'warn');
    }
  }

  const padSnapshot = () => new Map(pads().flatMap((p) => (p ? [[p.id, pressedOf(p.buttons)] as [string, number[]]] : [])));
  const endPick = () => {
    if (picking === 'server') void fetch('/api/talk/learn', { method: 'DELETE' }).catch(() => {});
    picking = '';
    pickToken++;
    showBinding();
  };

  async function learn() {
    const token = ++pickToken;
    picking = 'server';
    showBinding();
    status('Press the button on the wheel', 'live');
    let res: Response;
    try { res = await fetch('/api/talk/learn', { method: 'POST' }); } catch { res = new Response(null, { status: 404 }); }
    if (token !== pickToken) return; // cancelled, or a key was chosen
    if (res.ok) {
      server = (await res.json()) as ServerTalk;
      if (prefs.binding?.kind === 'gamepad') { prefs = { ...prefs, binding: null }; save(); }
      picking = '';
      await loadSources();
      showAll();
      return;
    }
    const err = ((await res.json().catch(() => ({}))) as { error?: string }).error;
    if (res.status === 408) { picking = ''; showAll(); status(esc(err ?? 'No button pressed'), 'warn'); return; }
    // The server has no wheel (or is too old): this window's gamepads, while it has focus.
    picking = 'pad';
    pickBase = padSnapshot();
    showBinding();
    status(esc(err ?? 'The server cannot read the wheel') + ': press a button in this window', 'warn');
  }

  // Gamepads (browser path): poll (the Gamepad API has no button events).
  const poll = () => {
    if (closed) return;
    const now = pads();
    if (picking === 'pad') {
      const hit = newPresses(pickBase, now);
      if (hit) {
        prefs = { ...prefs, binding: { kind: 'gamepad', id: hit.id, index: hit.index } };
        picking = ''; save(); showAll();
      }
      // A button already down when picking started counts once it is released and pressed again.
      pickBase = new Map(now.flatMap((p) => (p ? [[p.id, pressedOf(p.buttons)] as [string, number[]]] : [])));
    } else if (prefs.binding?.kind === 'gamepad' && !onServer()) {
      const down = padHeld(prefs.binding, now);
      if (down && !held) void startTalk();
      else if (!down && held) stopTalk();
    }
    raf = requestAnimationFrame(poll);
  };
  let raf = requestAnimationFrame(poll);

  // Keyboard: a key can be the talk button too (testing without the wheel).
  const typing = (e: KeyboardEvent) => e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement || e.target instanceof HTMLSelectElement;
  const keydown = (e: KeyboardEvent) => {
    if (picking) {
      e.preventDefault();
      if (e.code !== 'Escape') { prefs = { ...prefs, binding: { kind: 'key', code: e.code } }; save(); }
      endPick(); showAll();
      return;
    }
    if (prefs.binding?.kind === 'key' && e.code === prefs.binding.code && !e.repeat && !typing(e)) { e.preventDefault(); void startTalk(); }
  };
  const keyup = (e: KeyboardEvent) => {
    if (prefs.binding?.kind === 'key' && e.code === prefs.binding.code && held) { e.preventDefault(); stopTalk(); }
  };
  window.addEventListener('keydown', keydown);
  window.addEventListener('keyup', keyup);

  $('talk-set').addEventListener('click', (e) => {
    (e.currentTarget as HTMLElement).blur();
    if (picking) { endPick(); showAll(); return; }
    void learn();
  });
  $('talk-clear').addEventListener('click', () => void putServer({ binding: null }));
  $<HTMLSelectElement>('talk-mic').addEventListener('change', (e) => {
    const v = (e.target as HTMLSelectElement).value;
    if (onServer()) { void putServer({ mic: v }); return; }
    micId = v;
    prefs = { ...prefs, micId };
    save(); dropStream();
  });
  const devchange = () => void listMics();
  navigator.mediaDevices?.addEventListener?.('devicechange', devchange);
  // The wheel can be switched on and off: refresh what the server has open.
  const timer = setInterval(() => void loadServer(), 5000);

  showBinding();
  void listMics();
  void loadServer();

  return {
    notice(m: EngMsg) {
      if (!onServer() || picking) return;
      const st = noticeStatus(m.kind, m.text);
      if (st) status(esc(st.text), st.cls); else idle();
    },
    leave() {
      closed = true;
      if (picking) endPick();
      clearInterval(timer);
      cancelAnimationFrame(raf);
      stopTalk();
      dropStream();
      window.removeEventListener('keydown', keydown);
      window.removeEventListener('keyup', keyup);
      navigator.mediaDevices?.removeEventListener?.('devicechange', devchange);
      blocked = null;
    },
  };
}
