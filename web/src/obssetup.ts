// Settings → Video (#267): the recording settings (moved here from #/video,
// which keeps the recordings) and "Set up OBS for me", which edits OBS's own
// config while it is closed: WebSocket server on with a password laptrace
// keeps, recording folder, Hybrid MP4, file splitting off, and a laptrace
// profile and scene when OBS has none. Every OBS file it changes is backed
// up first. While OBS runs, "Apply through OBS" sets what it can over the
// WebSocket. Server side: crates/server/src/obssetup.rs.

import './obssetup.css';
import { obsLine, type VideoSettings, type VideoStatus } from './video';

export type Layout = 'linux' | 'flatpak' | 'windows';

export interface SetupItem {
  key: string;
  label: string;
  ok: boolean;
  detail: string;
}

export interface ObsInstall {
  layout: Layout;
  dir: string;
  exists: boolean;
  /** "32.2" from OBS's last start. */
  obs_version?: string | null;
  items: SetupItem[];
}

export interface SetupStatus {
  running: boolean;
  installs: ObsInstall[];
  rec_dir: string;
  obs_url: string;
  has_password: boolean;
}

export interface SetupResult {
  changed: string[];
  backups: string[];
  installs: ObsInstall[];
}

// ------------------------------------------------------------------ pure parts (tested)

export function layoutName(l: Layout): string {
  return l === 'flatpak' ? 'OBS (Flatpak)' : l === 'windows' ? 'OBS (Windows)' : 'OBS';
}

/** Everything on the checklist is done in every OBS folder. */
export function allDone(s: Pick<SetupStatus, 'installs'>): boolean {
  return s.installs.length > 0 && s.installs.every((i) => i.items.every((it) => it.ok));
}

/** Which buttons to offer and the line above them. */
export function setupState(s: Pick<SetupStatus, 'running' | 'installs'>, connected: boolean): { text: string; cls: string; files: boolean; live: boolean } {
  if (s.running) {
    return connected
      ? { text: 'OBS is running. Apply through OBS sets folder, format and splitting now; close OBS to set up the rest.', cls: 'warn', files: false, live: true }
      : { text: 'OBS is running. Close it and press Set up OBS for me (OBS rewrites its files when it closes).', cls: 'warn', files: false, live: false };
  }
  if (allDone(s)) return { text: 'OBS is set up for laptrace.', cls: 'ok', files: true, live: false };
  if (s.installs.every((i) => !i.exists)) return { text: 'OBS has not been started yet: this makes a laptrace profile and scene for it.', cls: '', files: true, live: false };
  return { text: 'OBS is closed. Set up OBS for me changes what is not ticked; every file it changes is backed up first.', cls: '', files: true, live: false };
}

/** The line after a setup: what changed and where the backups went. */
export function resultText(r: Pick<SetupResult, 'changed' | 'backups'>): string {
  if (!r.changed.length) return 'Nothing to change: OBS was already set up.';
  const files = `${r.changed.length} OBS file${r.changed.length === 1 ? '' : 's'} changed`;
  return r.backups.length ? `${files}. Old ones backed up to ${r.backups.join(', ')}. Start OBS.` : `${files}. Start OBS.`;
}

// ------------------------------------------------------------------ DOM

function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function errorText(r: Response): Promise<string> {
  const t = await r.text();
  return t || `${r.status} ${r.statusText}`;
}

function checklist(installs: ObsInstall[]): HTMLElement {
  return h('div', { class: 'obs-installs' }, ...installs.map((i) =>
    h('div', { class: 'obs-install' },
      h('div', { class: 'obs-where' }, h('b', {}, layoutName(i.layout), i.obs_version ? ` ${i.obs_version}` : ''), ' ', h('span', { class: 'muted' }, i.dir)),
      h('ul', { class: 'obs-check' }, ...i.items.map((it) =>
        h('li', { class: it.ok ? 'ok' : 'todo' },
          h('span', { class: 'obs-mark' }, it.ok ? '✓' : '○'),
          h('span', { class: 'obs-lbl' }, it.label),
          h('span', { class: 'obs-detail' }, it.detail)))))));
}

/** The Video card on the Settings page; `#/settings/video` scrolls to it. */
export function videoSettingsCard(): HTMLElement {
  const card = h('section', { class: 'combo obs', id: 'video' }, h('h3', {}, 'Video'), h('p', { class: 'muted' }, 'Loading…'));
  void fill(card);
  return card;
}

async function fill(card: HTMLElement): Promise<void> {
  let v: VideoStatus;
  let s: SetupStatus;
  try {
    const [rv, rs] = await Promise.all([fetch('/api/video'), fetch('/api/obs/setup')]);
    if (!rv.ok) throw new Error(await errorText(rv));
    if (!rs.ok) throw new Error(await errorText(rs));
    v = (await rv.json()) as VideoStatus;
    s = (await rs.json()) as SetupStatus;
  } catch (e) {
    card.replaceChildren(h('h3', {}, 'Video'), h('p', { class: 'error' }, `Could not load: ${e}`));
    return;
  }

  // Recording settings.
  const inp = (type: string, value: string, attrs: Record<string, string> = {}) => { const i = h('input', { type, ...attrs }); i.value = value; return i; };
  const dir = inp('text', v.settings.dir, { class: 'obs-in', spellcheck: 'false' });
  const gb = inp('number', String(v.settings.limit_gb), { min: '0', step: '10', class: 'obs-num' });
  const cleanup = inp('checkbox', ''); cleanup.checked = v.settings.cleanup;
  const url = inp('text', v.settings.obs_url, { class: 'obs-in', placeholder: 'ws://localhost:4455', spellcheck: 'false' });
  const pw = inp('password', '', { class: 'obs-in', placeholder: v.has_password ? 'unchanged' : 'from OBS', autocomplete: 'off' });
  const auto = inp('checkbox', ''); auto.checked = v.settings.auto_record;
  const mic = inp('checkbox', ''); mic.checked = v.settings.record_mic;
  const awake = inp('checkbox', ''); awake.checked = v.settings.keep_awake ?? true;
  const fps = h('select', { class: 'obs-num' }, h('option', { value: '30' }, '30 fps'), h('option', { value: '60' }, '60 fps')); fps.value = String(v.settings.fps ?? 60);
  const msg = h('span', { class: 'obs-msg' });
  const say = (el: HTMLElement, text: string, cls = '') => { el.textContent = text; el.classList.remove('ok', 'bad'); if (cls) el.classList.add(cls); };
  const save = h('button', { class: 'btn', type: 'button' }, 'Save');
  save.onclick = async () => {
    const body: VideoSettings = { dir: dir.value.trim(), limit_gb: Number(gb.value) || 0, cleanup: cleanup.checked, obs_url: url.value.trim(), auto_record: auto.checked, record_mic: mic.checked, fps: Number(fps.value), keep_awake: awake.checked };
    if (pw.value) body.obs_password = pw.value;
    const r = await fetch('/api/video/settings', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    say(msg, r.ok ? 'Saved. OBS reconnects within 10 s.' : await errorText(r), r.ok ? 'ok' : 'bad');
    if (r.ok) { pw.value = ''; void fill(card); }
  };
  const row = (label: string, ...kids: (Node | string)[]) => h('label', { class: 'obs-row' }, h('span', { class: 'obs-row-l' }, label), ...kids);

  // OBS setup.
  const o = obsLine(v);
  const st = setupState(s, v.obs.connected);
  const out = h('span', { class: 'obs-msg obs-out' });
  const setup = h('button', { class: 'btn', type: 'button' }, 'Set up OBS for me');
  if (!st.files) { setup.setAttribute('disabled', ''); setup.title = 'Close OBS first'; }
  setup.onclick = async () => {
    setup.setAttribute('disabled', '');
    say(out, 'Setting up…');
    const r = await fetch('/api/obs/setup', { method: 'POST' });
    if (!r.ok) { say(out, await errorText(r), 'bad'); setup.removeAttribute('disabled'); return; }
    const res = (await r.json()) as SetupResult;
    await fill(card);
    card.querySelectorAll<HTMLElement>('.obs-out').forEach((e) => say(e, resultText(res), 'ok'));
  };
  const live = h('button', { class: 'btn ghost', type: 'button' }, 'Apply through OBS');
  live.onclick = async () => {
    live.setAttribute('disabled', '');
    say(out, 'Applying…');
    const r = await fetch('/api/obs/setup/live', { method: 'POST' });
    live.removeAttribute('disabled');
    if (!r.ok) return say(out, await errorText(r), 'bad');
    const j = (await r.json()) as { done: string[] };
    say(out, `Set in OBS: ${j.done.join(' · ')}`, 'ok');
  };
  const test = h('button', { class: 'btn ghost', type: 'button' }, 'Test connection');
  test.onclick = async () => {
    test.setAttribute('disabled', '');
    say(out, 'Connecting…');
    const body = { url: url.value.trim(), password: pw.value };
    const r = await fetch('/api/obs/test', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    test.removeAttribute('disabled');
    const j = r.ok ? ((await r.json()) as { ok: boolean; obs_version?: string; error?: string }) : { ok: false, error: await errorText(r) };
    say(out, j.ok ? `Connected to OBS ${j.obs_version ?? ''}`.trim() : `Not connected: ${j.error}`, j.ok ? 'ok' : 'bad');
  };

  card.replaceChildren(
    h('h3', {}, 'Video'),
    h('p', { class: 'muted' }, 'OBS screen recordings, synced to laps on the compare page. The recordings are on the ', h('a', { href: '#/video' }, 'Video'), ' page.'),
    h('div', { class: 'obs-setup' },
      h('div', { class: 'obs-head' }, h('h4', {}, 'OBS'), h('span', { class: `obs-conn ${o.cls}` }, o.text)),
      h('p', { class: `obs-state ${st.cls}` }, st.text),
      checklist(s.installs),
      h('div', { class: 'obs-actions' }, setup, ...(st.live ? [live] : []), test, out)),
    h('h4', {}, 'Recording'),
    row('Recording folder', dir),
    row('Storage limit', gb, ' GB'),
    row('When full', cleanup, ' delete the oldest recordings (kept ones stay)'),
    row('OBS WebSocket', url),
    row('Password', pw),
    row('Auto record', auto, ' start OBS recording while a game is running, stop 30 s after'),
    row('Record microphone', mic, ' off: OBS\'s microphone is muted while laptrace records (game audio stays)'),
    row('Recording frame rate', fps, ' set in OBS before each recording (waits if one is running)'),
    row('Keep the screen on while recording', awake, ' while recording, while Auto record waits for a game, and during night training: once the screen sleeps, OBS records one frozen picture'),
    h('div', { class: 'obs-actions' }, save, msg),
    h('p', { class: 'muted hint' }, 'Set up OBS for me fills in the WebSocket address and password. Still to do in OBS: add the screen or game capture if the scene has none. Full steps: docs/video.md.'));
  if (location.hash.startsWith('#/settings/video')) card.scrollIntoView({ block: 'start' });
}
