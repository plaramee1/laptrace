// Screen recordings synced to laps (#247). The compare page shows each lap's
// recording side by side: hovering the charts or the map shows the frame at
// that point of each lap, and the ghost replay plays both videos on the
// replay's clock. #/video lists the recordings and holds the settings (OBS
// connection, recording folder, storage limit). The server works out where
// each lap starts in which file (crates/server/src/video.rs).

import './video.css';
import './videoplay.css';
import { fmtLap, type Lap } from './api';
import { pageHead } from './pagehead';
import { awakeNote, frozenEl, type AwakeStatus, type VidCheck } from './vidfrozen';

export interface LapVideo {
  recording_id: number;
  url: string;
  /** Seconds into the file where the lap's timer reads 0. */
  lap_start_s: number;
  duration_s: number;
  offset_ms: number;
  source: 'obs' | 'file' | 'import' | string;
}

export interface Recording {
  id: number;
  path: string;
  start_ms: number;
  duration_ms: number | null;
  bytes: number;
  source: string;
  offset_ms: number;
  keep: boolean;
}

export interface VideoSettings {
  dir: string;
  limit_gb: number;
  cleanup: boolean;
  obs_url: string;
  auto_record: boolean;
  /** Off (default): laptrace mutes the microphone in OBS before it records. */
  record_mic: boolean;
  /** Recording frame rate laptrace sets in OBS: 30 or 60. */
  fps: number;
  /** Keep the screen on while recording or night training (default on). */
  keep_awake?: boolean;
  obs_password?: string;
}

export interface VideoStatus {
  settings: VideoSettings;
  has_password: boolean;
  obs: { connected: boolean; recording: boolean; error: string | null; rec_start_ms: number | null; started_by_us: boolean; obs_version: string | null; fps_pending?: boolean };
  total_bytes: number;
  recordings: { rec: Recording; laps: number; check?: VidCheck | null }[];
  awake?: AwakeStatus;
}

// ------------------------------------------------------------------ pure parts (tested)

export const RATES = [0.25, 0.5, 1, 2, 4] as const;

/** Time in the file for a lap time (ms), kept inside the file. */
export function fileTime(v: LapVideo, lapMs: number, lapLen: number): number {
  const t = v.lap_start_s + Math.min(Math.max(0, lapMs), lapLen) / 1000;
  return Math.min(Math.max(0, t), v.duration_s > 0 ? v.duration_s : t);
}

/** Seek when the video is further than this from where it should be. */
export function needsSeek(current: number, target: number, playing: boolean): boolean {
  return Math.abs(current - target) > (playing ? 0.15 : 0.01);
}

/** Replay speed from how far its clock moved against the wall clock, snapped to the replay's speeds. */
export function rateFrom(dLapMs: number, dWallMs: number): number {
  if (dWallMs <= 0 || dLapMs <= 0) return 1;
  const r = dLapMs / dWallMs;
  return RATES.reduce((best, s) => (Math.abs(Math.log(s / r)) < Math.abs(Math.log(best / r)) ? s : best), 1 as number);
}

/**
 * Playback rate that pulls a playing video back onto the replay clock: up
 * to 5% faster or slower while it is more than 10 ms off (`err` = video
 * minus clock, seconds), so small drift is fixed without a visible seek.
 */
export function trimRate(rate: number, err: number): number {
  if (Math.abs(err) <= 0.01) return rate;
  return rate * (1 + Math.max(-0.05, Math.min(0.05, -err * 2)));
}

/** How a recording's start was found. */
export function sourceText(source: string): string {
  return source === 'obs' ? 'timed by OBS' : source === 'import' ? 'start given' : 'timed from the file';
}

export function fmtBytes(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(n >= 1e11 ? 0 : 1)} GB`;
  if (n >= 1e6) return `${Math.round(n / 1e6)} MB`;
  return `${Math.round(n / 1e3)} kB`;
}

export function fmtNudge(ms: number): string {
  return ms === 0 ? 'in sync' : `${ms > 0 ? '+' : '−'}${Math.abs(ms)} ms`;
}

export function fmtLength(ms: number | null): string {
  if (ms == null) return '–';
  const s = Math.round(ms / 1000);
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  return h ? `${h}:${String(m).padStart(2, '0')}:${String(sec).padStart(2, '0')}` : `${m}:${String(sec).padStart(2, '0')}`;
}

/** A lap driven during a recording (GET /api/video/recordings/{id}/laps). */
export interface RecLap {
  id: number;
  lap_number: number;
  lap_ms: number;
  valid: boolean;
  kind: string;
  track: string;
  car: string;
  /** Seconds into the file where the lap's timer reads 0. */
  start_s: number;
}

export type PlayerKey = { kind: 'toggle' } | { kind: 'seek'; by: number } | { kind: 'fullscreen' } | null;

/** What a key does in the Video page's player: space play/pause, arrows ±5 s, f full screen. */
export function playerKey(key: string): PlayerKey {
  if (key === ' ' || key === 'Spacebar') return { kind: 'toggle' };
  if (key === 'ArrowLeft') return { kind: 'seek', by: -5 };
  if (key === 'ArrowRight') return { kind: 'seek', by: 5 };
  if (key === 'f' || key === 'F') return { kind: 'fullscreen' };
  return null;
}

/** `t + by` kept inside the file (an unknown length only clamps at 0). */
export function seekTo(t: number, by: number, duration: number): number {
  const n = Math.max(0, t + by);
  return Number.isFinite(duration) && duration > 0 ? Math.min(n, duration) : n;
}

/** A lap chip's text: "Lap 4 · 1:32.456", with "(invalid)" or the lap kind when not a clean timed lap. */
export function lapChipText(l: RecLap): string {
  const note = l.kind !== 'timed' ? ` (${l.kind})` : l.valid ? '' : ' (invalid)';
  return `Lap ${l.lap_number} · ${fmtLap(l.lap_ms)}${note}`;
}

/** The lap playing at file time `t`: the last one whose start is at or before it. */
export function lapAt(laps: RecLap[], t: number): number | null {
  let at: number | null = null;
  for (const l of laps) if (l.start_s <= t + 0.05 && t < l.start_s + l.lap_ms / 1000) at = l.id;
  return at;
}

// ------------------------------------------------------------------ DOM

function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function fetchLapVideo(id: number): Promise<LapVideo | null> {
  const r = await fetch(`/api/video/lap/${id}`).catch(() => null);
  return r?.ok ? ((await r.json()) as LapVideo) : null;
}

/** One lap's video, seeking without piling up seeks. */
class Cell {
  readonly el: HTMLElement;
  video: HTMLVideoElement | null = null;
  private pending: number | null = null;
  constructor(readonly side: 'a' | 'b', readonly lap: Lap | null, public v: LapVideo | null, onSound: (c: Cell) => void, onNudge: (c: Cell, ms: number) => void) {
    const label = lap ? `${side.toUpperCase()} #${lap.lap_number} · ${fmtLap(lap.lap_ms)}` : `${side.toUpperCase()}`;
    this.el = h('div', { class: `vid-cell ${side}` }, h('div', { class: `vid-label ${side}` }, label));
    if (!v) {
      this.el.append(h('div', { class: 'vid-none' }, lap ? 'No recording for this lap' : 'Not a driven lap'));
      return;
    }
    const video = h('video', { preload: 'auto', playsinline: '', src: v.url });
    video.muted = true;
    video.addEventListener('seeked', () => {
      if (this.pending != null) { const t = this.pending; this.pending = null; video.currentTime = t; }
    });
    video.addEventListener('loadedmetadata', () => this.seek(fileTime(v, 0, lap!.lap_ms)), { once: true });
    this.video = video;
    const sound = h('button', { class: 'vid-btn', title: 'Sound from this lap' }, '🔇');
    sound.onclick = () => onSound(this);
    const nudge = h('span', { class: 'vid-nudge', title: 'Video vs telemetry. Nudge if the picture runs early or late.' }, fmtNudge(v.offset_ms));
    const btn = (txt: string, ms: number, title: string) => { const b = h('button', { class: 'vid-btn', title }, txt); b.onclick = () => onNudge(this, ms); return b; };
    this.el.append(video, h('div', { class: 'vid-bar' }, sound, h('span', { class: 'vid-src muted' }, sourceText(v.source)),
      h('span', { class: 'vid-sync' }, 'Sync ', btn('−50', -50, 'Picture is late: show it 50 ms earlier'), nudge, btn('+50', 50, 'Picture is early: show it 50 ms later'))));
  }
  get nudgeEl(): HTMLElement | null { return this.el.querySelector('.vid-nudge'); }
  get soundEl(): HTMLElement | null { return this.el.querySelector('.vid-btn'); }
  target(lapMs: number): number { return this.v && this.lap ? fileTime(this.v, lapMs, this.lap.lap_ms) : 0; }
  seek(t: number) {
    const v = this.video;
    if (!v || v.readyState < 1) return;
    if (v.seeking) this.pending = t;
    else if (needsSeek(v.currentTime, t, false)) v.currentTime = t;
  }
}

export interface VideoPanel {
  readonly el: HTMLElement;
  /** Hover: grid index on the compare page's distance grid (null = left). */
  at(idx: number | null): void;
  /** Replay frame: both laps at elapsed time `timeMs`. */
  frame(timeMs: number): void;
  stop(): void;
}

/**
 * The compare page's video pair. `ta`/`tb` are each lap's elapsed time per
 * grid point, so a hover shows both laps at the same place on track.
 */
export function videoPanel(a: Lap | null, b: Lap, ta: number[], tb: number[]): VideoPanel {
  const el = h('section', { class: 'vid' });
  let cells: Cell[] = [];
  let ready = false;
  let lastFrame = { lap: 0, wall: 0 };
  let rate = 1;
  let playing = false;
  let watchdog = 0;
  let lastTime = 0;

  const save = async (c: Cell, ms: number) => {
    if (!c.v) return;
    const offset = c.v.offset_ms + ms;
    const r = await fetch(`/api/video/recordings/${c.v.recording_id}`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ offset_ms: offset }) });
    if (!r.ok) return;
    // The same file may hold both laps: move every cell showing it.
    for (const o of cells) if (o.v && o.v.recording_id === c.v.recording_id) {
      o.v = { ...o.v, lap_start_s: o.v.lap_start_s + (offset - o.v.offset_ms) / 1000, offset_ms: offset };
      const n = o.nudgeEl;
      if (n) n.textContent = fmtNudge(offset);
    }
    api.frameOrHold();
  };
  const sound = (c: Cell) => {
    for (const o of cells) if (o.video) {
      o.video.muted = o !== c || !o.video.muted;
      const s = o.soundEl;
      if (s) s.textContent = o.video.muted ? '🔇' : '🔊';
    }
  };

  void Promise.all([a && a.id > 0 ? fetchLapVideo(a.id) : Promise.resolve(null), fetchLapVideo(b.id)]).then(([va, vb]) => {
    if (!va && !vb) {
      el.className = 'vid vid-empty';
      el.append(h('p', { class: 'muted hint' }, 'No screen recording for these laps. ', h('a', { href: '#/video' }, 'Video setup →')));
      return;
    }
    cells = [new Cell('a', a, va, sound, save), new Cell('b', b, vb, sound, save)];
    el.append(h('div', { class: 'vid-pair' }, ...cells.map((c) => c.el)),
      h('p', { class: 'muted hint' }, 'Hover the charts or the map to see both laps at that point; Play runs both videos on the replay clock. ', h('a', { href: '#/video' }, 'Recordings →')));
    ready = true;
  });

  const pauseAll = () => {
    playing = false;
    for (const c of cells) c.video?.pause();
  };
  const hold = (timeMs: number) => { for (const c of cells) c.seek(c.target(timeMs)); };

  const api = {
    el,
    at(idx: number | null) {
      if (!ready || idx == null || playing) return;
      for (const c of cells) c.seek(c.target((c.side === 'a' ? ta : tb)[Math.min(idx, (c.side === 'a' ? ta : tb).length - 1)] ?? 0));
    },
    frame(timeMs: number) {
      if (!ready) return;
      lastTime = timeMs;
      const now = performance.now();
      if (now - lastFrame.wall < 400) rate = rateFrom(timeMs - lastFrame.lap, now - lastFrame.wall) || rate;
      const fresh = now - lastFrame.wall > 400; // first frame after a pause: hold still, start next frame
      lastFrame = { lap: timeMs, wall: now };
      if (fresh) { hold(timeMs); return; }
      playing = true;
      for (const c of cells) {
        const v = c.video;
        if (!v || !c.lap) continue;
        const t = c.target(timeMs);
        const ended = timeMs >= c.lap.lap_ms;
        if (ended) { if (!v.paused) v.pause(); c.seek(t); continue; }
        if (needsSeek(v.currentTime, t, true)) c.seek(t);
        const want = trimRate(rate, v.currentTime - t);
        if (Math.abs(v.playbackRate - want) > 0.001) v.playbackRate = want;
        if (v.paused) void v.play().catch(() => {});
      }
      // The replay paused or stopped: freeze the pictures on its last frame.
      clearTimeout(watchdog);
      watchdog = window.setTimeout(() => { pauseAll(); hold(lastTime); }, 250);
    },
    frameOrHold() { hold(lastTime); },
    stop() {
      clearTimeout(watchdog);
      pauseAll();
      lastFrame = { lap: 0, wall: 0 };
    },
  };
  return api;
}

// ------------------------------------------------------------------ #/video page

async function getStatus(): Promise<VideoStatus> {
  const r = await fetch('/api/video');
  if (!r.ok) throw new Error(await r.text());
  return (await r.json()) as VideoStatus;
}

function when(ms: number): string {
  return new Date(ms).toLocaleString(undefined, { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
}

export function obsLine(s: VideoStatus): { text: string; cls: string } {
  if (!s.settings.obs_url) return { text: 'OBS connection off', cls: 'off' };
  if (!s.obs.connected) return { text: s.obs.error ? `OBS not connected: ${s.obs.error}` : 'OBS not connected', cls: 'bad' };
  if (s.obs.recording) return { text: `OBS connected · ● recording${s.obs.started_by_us ? ' (auto)' : ''}${s.obs.fps_pending ? ' · frame rate applies after the current recording' : ''}`, cls: 'rec' };
  const fpsNote = s.obs.fps_pending ? ' · frame rate applies after the current recording' : '';
  return { text: `OBS connected${s.obs.obs_version ? ` (${s.obs.obs_version})` : ''} · not recording${fpsNote}`, cls: 'ok' };
}

/**
 * The Video page's player: one recording at a time. Closing it removes the
 * source and calls load(), so the browser drops the file and stops fetching
 * ranges of it (a recording is often over a gigabyte).
 */
function recordingPlayer(rec: Recording, onClose: () => void): { el: HTMLElement; close(): void } {
  const name = rec.path.split('/').pop() ?? rec.path;
  const video = h('video', { controls: '', preload: 'metadata', playsinline: '', src: `/api/video/file/${rec.id}` });
  const closeBtn = h('button', { class: 'btn ghost sm', title: 'Close the player and stop loading the file' }, 'Close');
  const chips = h('div', { class: 'vidp-laps' });
  const el = h('section', { class: 'panel vidp', tabindex: '0' },
    h('div', { class: 'vidp-head' },
      h('strong', { class: 'vidp-name', title: rec.path }, name),
      h('span', { class: 'muted' }, `${when(rec.start_ms)} · ${fmtLength(rec.duration_ms)}`),
      h('span', { class: 'muted vidp-keys' }, 'space play/pause · ← → 5 s · f full screen'),
      closeBtn),
    video, chips);
  let closed = false;
  let laps: RecLap[] = [];
  const close = () => {
    if (closed) return;
    closed = true;
    video.pause();
    video.removeAttribute('src');
    video.load();
    el.remove();
    onClose();
  };
  closeBtn.onclick = close;
  el.addEventListener('keydown', (e) => {
    const k = playerKey(e.key);
    if (!k || e.ctrlKey || e.metaKey || e.altKey) return;
    // Space on a focused button presses it; leave those alone.
    if (k.kind === 'toggle' && e.target instanceof HTMLButtonElement) return;
    e.preventDefault();
    if (k.kind === 'toggle') { if (video.paused) void video.play().catch(() => {}); else video.pause(); }
    else if (k.kind === 'seek') video.currentTime = seekTo(video.currentTime, k.by, video.duration);
    else if (document.fullscreenElement) void document.exitFullscreen();
    else void video.requestFullscreen().catch(() => {});
  });
  const mark = () => {
    const id = lapAt(laps, video.currentTime);
    for (const c of chips.querySelectorAll<HTMLElement>('.vidp-lap')) c.classList.toggle('on', Number(c.dataset.id) === id);
  };
  video.addEventListener('timeupdate', mark);
  void fetch(`/api/video/recordings/${rec.id}/laps`).then((r) => (r.ok ? (r.json() as Promise<RecLap[]>) : [])).catch(() => [] as RecLap[]).then((ls) => {
    if (closed) return;
    laps = ls;
    if (!ls.length) { chips.append(h('span', { class: 'muted' }, 'No laps saved during this recording.')); return; }
    chips.append(h('span', { class: 'muted' }, 'Jump to'));
    for (const l of ls) {
      const c = h('button', { class: `chip vidp-lap${l.valid && l.kind === 'timed' ? '' : ' off-lap'}`, title: `${l.track} · ${l.car} · starts at ${fmtLength(l.start_s * 1000)}`, 'data-id': String(l.id) }, lapChipText(l));
      c.onclick = () => { video.currentTime = l.start_s; el.focus({ preventScroll: true }); mark(); };
      chips.append(c);
    }
    mark();
  });
  return { el, close };
}

// The player open on #/video. Re-rendering the page or leaving it closes it,
// so a detached <video> never keeps fetching the file.
let activePlayer: { el: HTMLElement; close(): void } | null = null;
if (typeof window !== 'undefined') window.addEventListener('hashchange', () => { if (!location.hash.startsWith('#/video')) activePlayer?.close(); });

export async function showVideo(app: HTMLElement): Promise<void> {
  activePlayer?.close();
  app.replaceChildren(h('p', { class: 'muted' }, 'Loading…'));
  let s: VideoStatus;
  try { s = await getStatus(); } catch (e) { app.replaceChildren(h('p', { class: 'error' }, `${e}`)); return; }
  const top = pageHead({ title: 'Video', sub: 'OBS screen recordings, synced to your laps on the compare page' });
  const o = obsLine(s);
  const limit = s.settings.limit_gb * 1e9;
  const used = h('div', { class: 'vid-used' },
    h('div', { class: 'vid-used-bar' }, h('div', { style: `width:${limit > 0 ? Math.min(100, (s.total_bytes / limit) * 100) : 0}%` })),
    h('span', {}, `${fmtBytes(s.total_bytes)} of ${limit > 0 ? fmtBytes(limit) : 'no limit'}${s.settings.cleanup && limit > 0 ? ' · oldest deleted when full' : ''}`));

  // Settings live in Settings → Video (#267); the folder scan stays with the recordings.
  const inp = (type: string, value: string, attrs: Record<string, string> = {}) => { const i = h('input', { type, ...attrs }); i.value = value; return i; };
  const msg = h('span', { class: 'muted' });
  const scanBtn = h('button', { class: 'btn ghost' }, 'Look in the folder now');
  scanBtn.onclick = async () => {
    const r = await fetch('/api/video/scan', { method: 'POST' });
    if (r.ok) { const j = (await r.json()) as { added: number; deleted: number }; msg.textContent = `${j.added} added, ${j.deleted} deleted`; void showVideo(app); }
  };
  const settings = h('section', { class: 'panel vid-settings' },
    h('div', { class: 'vid-actions' }, scanBtn, msg, h('a', { href: '#/settings/video' }, 'Settings → Video'), h('span', { class: 'muted' }, 'folder, storage limit, OBS connection, Set up OBS for me')));

  // Recordings, and the one playing (at most one at a time).
  const list = h('tbody', {});
  const slot = h('div', { class: 'vidp-slot' });
  let playingRow: HTMLElement | null = null;
  const stopPlayer = () => { activePlayer?.close(); };
  for (const { rec, laps, check } of [...s.recordings].reverse()) {
    const keep = inp('checkbox', ''); keep.checked = rec.keep;
    keep.onchange = () => void fetch(`/api/video/recordings/${rec.id}`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ keep: keep.checked }) });
    const del = h('button', { class: 'btn danger sm' }, 'Delete');
    del.onclick = async () => {
      if (!confirm(`Delete ${rec.path.split('/').pop()} (${fmtBytes(rec.bytes)}) from disk?`)) return;
      const r = await fetch(`/api/video/recordings/${rec.id}`, { method: 'DELETE' });
      if (r.ok) void showVideo(app);
    };
    const play = h('button', { class: 'btn ghost sm', title: 'Play this recording here' }, '▶ Play');
    const row = h('tr', {});
    play.onclick = () => {
      stopPlayer();
      const p = recordingPlayer(rec, () => { if (activePlayer === p) activePlayer = null; row.classList.remove('vidp-row'); if (playingRow === row) playingRow = null; });
      activePlayer = p;
      playingRow?.classList.remove('vidp-row');
      playingRow = row; row.classList.add('vidp-row');
      slot.append(p.el);
      p.el.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
      p.el.focus({ preventScroll: true });
      void (p.el.querySelector('video') as HTMLVideoElement).play().catch(() => {});
    };
    list.append(row);
    row.append(
      h('td', {}, play),
      h('td', {}, when(rec.start_ms), ...[frozenEl(check)].filter((x): x is HTMLElement => !!x)),
      h('td', { class: 'num' }, fmtLength(rec.duration_ms)),
      h('td', { class: 'num' }, fmtBytes(rec.bytes)),
      h('td', { class: 'num' }, String(laps)),
      h('td', {}, sourceText(rec.source)),
      h('td', { class: 'num' }, fmtNudge(rec.offset_ms)),
      h('td', { title: rec.path, class: 'vid-path' }, rec.path.split('/').pop() ?? rec.path),
      h('td', {}, h('label', {}, keep, ' keep')),
      h('td', {}, del));
  }
  const table = s.recordings.length
    ? h('table', { class: 'vid-table' }, h('thead', {}, h('tr', {}, ...['', 'Recorded', 'Length', 'Size', 'Laps', 'Timed by', 'Sync', 'File', '', ''].map((t) => h('th', {}, t)))), list)
    : h('p', { class: 'muted' }, `No recordings yet in ${s.settings.dir}.`);

  app.replaceChildren(top,
    h('section', { class: 'panel vid-status' }, h('div', { class: `vid-obs ${o.cls}` }, o.text + awakeNote(s.awake)), used),
    slot,
    h('section', { class: 'panel' }, h('h3', {}, 'Recordings'), table),
    settings);
}
