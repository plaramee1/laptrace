// Highlight clips (#305, steps 1–4). #/clips lists recent sessions;
// #/clips/<session> shows that session's moments — PBs, fastest sectors,
// overtakes and places lost, contacts, off-tracks and spins, close battles,
// the finish — each with a Clip button when a recording holds it, and the
// clips already cut, playable in the page. The compare page gets a
// "Clip lap" button (clipThis) and Settings → Video the clips folder
// (clipsSettingsCard). Detection: crates/server/src/moments.rs; cutting
// (ffmpeg, no re-encode): crates/server/src/clips.rs. Steps 3–4: a telemetry
// overlay and a 9:16 phone variant per clip, and a session reel of the best
// ~60 s with a title card (crates/server/src/clipreel.rs, clipoverlay.rs).

import './clips.css';
import { fmtLap, listSessions, pretty, type Lap, type Session } from './api';
import { pageHead } from './pagehead';
import { fmtBytes } from './video';

export interface VideoSpan { recording_id: number; start_s: number; end_s: number; duration_s: number }

export type MomentKind = 'pb' | 'sector' | 'overtake' | 'lost' | 'contact' | 'off' | 'spin' | 'battle' | 'finish' | 'lap';

export interface Moment {
  id: string;
  kind: MomentKind;
  title: string;
  detail: string;
  lap_id: number | null;
  lap_number: number | null;
  start_ms: number;
  end_ms: number;
  video: VideoSpan | null;
}

export interface MomentsReport {
  session: number;
  game: string;
  track: string;
  layout: string;
  car: string;
  start_ms: number;
  end_ms: number;
  trace_rows: number;
  moments: Moment[];
}

export interface Clip {
  id: number;
  path: string;
  recording_id: number | null;
  kind: string;
  title: string;
  detail: string;
  session_key: number | null;
  lap_id: number | null;
  start_ms: number;
  end_ms: number;
  clip_s: number;
  bytes: number;
  reencoded: boolean;
  created_ms: number;
  /** '', 'overlay', 'phone' or 'phone-overlay'. */
  variant: string;
  exists: boolean;
}

export interface ReelPart { moment: string; kind: MomentKind; title: string; start_ms: number; end_ms: number; recording_id: number; from_s: number; to_s: number }
export interface ReelPlan { seconds: number; card_s: number; parts: ReelPart[] }
export interface ClipOptions { overlay: boolean; phone: boolean }

export interface ClipSettings { dir: string; lead_s: number; tail_s: number }

export interface ClipsStatus {
  settings: ClipSettings;
  /** The folder clips are written to (the setting, or <recordings>/clips). */
  dir: string;
  ffmpeg: string | null;
  ffmpeg_error: string | null;
  clips: Clip[];
}

// ------------------------------------------------------------------ pure parts (tested)

export const KINDS: Array<{ kind: MomentKind; label: string }> = [
  { kind: 'pb', label: 'Personal bests' },
  { kind: 'sector', label: 'Fastest sectors' },
  { kind: 'overtake', label: 'Overtakes' },
  { kind: 'lost', label: 'Places lost' },
  { kind: 'battle', label: 'Close battles' },
  { kind: 'contact', label: 'Contacts' },
  { kind: 'off', label: 'Off track' },
  { kind: 'spin', label: 'Spins' },
  { kind: 'finish', label: 'Finish' },
];

export const kindLabel = (k: string) => KINDS.find((x) => x.kind === k)?.label ?? (k === 'lap' ? 'Lap' : k);

const ONE: Record<string, string> = { reel: 'Reel', pb: 'PB', sector: 'Fastest sector', overtake: 'Overtake', lost: 'Place lost', battle: 'Battle', contact: 'Contact', off: 'Off track', spin: 'Spin', finish: 'Finish', lap: 'Lap' };
/** The label of one moment or clip. */
export const kindOne = (k: string) => ONE[k] ?? k;

/** Moments per kind, in KINDS order, kinds with none left out. */
export function countByKind(ms: Moment[]): Array<{ kind: MomentKind; label: string; n: number }> {
  return KINDS.map((k) => ({ ...k, n: ms.filter((m) => m.kind === k.kind).length })).filter((k) => k.n > 0);
}

/** Time into the session, "m:ss" (or "h:mm:ss"). */
export function sessionClock(ms: number, sessionStart: number): string {
  const s = Math.max(0, Math.round((ms - sessionStart) / 1000));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  return h ? `${h}:${String(m).padStart(2, '0')}:${String(sec).padStart(2, '0')}` : `${m}:${String(sec).padStart(2, '0')}`;
}

/** Length of a moment as shown: "12 s", "1:05". */
export function fmtSpan(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} s` : `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** The variant name the server stores for these options. */
export function variantOf(o: ClipOptions): string {
  return [o.phone ? 'phone' : '', o.overlay ? 'overlay' : ''].filter(Boolean).join('-');
}

/** "Overlay · 9:16" for a clip's variant ('' for a plain cut). */
export function variantLabel(v: string): string {
  return [v.includes('overlay') ? 'Overlay' : '', v.includes('phone') ? '9:16' : ''].filter(Boolean).join(' · ');
}

/** The clip already cut for this moment in this variant, if any (same kind and range). */
export function clipOf(m: Moment, clips: Clip[], variant = ''): Clip | undefined {
  return clips.find((c) => c.exists && c.kind === m.kind && c.start_ms === m.start_ms && c.end_ms === m.end_ms && (c.variant ?? '') === variant);
}

/** "6 moments · 1:02" for a reel plan (title card included). */
export function reelSummary(p: ReelPlan): string {
  if (!p.parts.length) return 'No moment of this session is in a recording.';
  return `${p.parts.length} moment${p.parts.length === 1 ? '' : 's'} · ${fmtSpan((p.seconds + p.card_s) * 1000)}`;
}

const OPTS_KEY = 'laptrace.clipOptions';
export function loadOptions(): ClipOptions {
  try {
    const o = JSON.parse(localStorage.getItem(OPTS_KEY) ?? '{}') as Partial<ClipOptions>;
    return { overlay: !!o.overlay, phone: !!o.phone };
  } catch { return { overlay: false, phone: false }; }
}

/** Only the kinds in `on` (all when empty). */
export function filterMoments(ms: Moment[], on: Set<string>): Moment[] {
  return on.size ? ms.filter((m) => on.has(m.kind)) : ms;
}

/** Why there is nothing to clip, or null. */
export function emptyReason(r: MomentsReport): string | null {
  if (!r.moments.length) return 'Nothing stood out in this session: no PB, fastest sector, incident or race moment.';
  if (!r.moments.some((m) => m.video)) return 'No screen recording covers this session, so nothing can be clipped. Recordings are set up in Settings → Video.';
  return null;
}

export function parseClipsHash(hash: string): number | null {
  const m = hash.match(/^#\/clips\/(\d+)/);
  return m ? Number(m[1]) : null;
}

// ------------------------------------------------------------------ DOM

function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function errorText(r: Response): Promise<string> {
  const t = await r.text().catch(() => '');
  return t || `${r.status} ${r.statusText}`;
}

async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(await errorText(r));
  return (await r.json()) as T;
}

async function cutClip(body: { moment?: string; session?: number; lap?: number; overlay?: boolean; phone?: boolean }): Promise<Clip> {
  const r = await fetch('/api/clips', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  if (!r.ok) throw new Error(await errorText(r));
  return (await r.json()) as Clip;
}

const when = (ms: number) => new Date(ms).toLocaleString(undefined, { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;

const isTall = (c: Clip) => (c.variant ?? '').includes('phone');

function player(c: Clip): HTMLElement {
  const v = h('video', { controls: '', preload: 'metadata', src: `/api/clips/file/${c.id}` });
  return h('div', { class: `clip-player${isTall(c) ? ' tall' : ''}` }, v);
}

function clipCard(c: Clip, onDelete: () => void): HTMLElement {
  const del = h('button', { class: 'btn danger sm', type: 'button' }, 'Delete');
  del.onclick = async () => {
    if (!confirm(`Delete ${fileName(c.path)}?`)) return;
    const r = await fetch(`/api/clips/${c.id}`, { method: 'DELETE' });
    if (r.ok) onDelete();
  };
  const meta = h('div', { class: 'clip-meta' },
    h('div', { class: 'clip-title' }, h('span', { class: `clip-kind k-${c.kind}` }, kindOne(c.kind)), ' ', c.title),
    h('div', { class: 'muted' }, [c.detail, variantLabel(c.variant ?? ''), `${c.clip_s.toFixed(1)} s`, fmtBytes(c.bytes), c.reencoded && !c.variant ? 're-encoded' : ''].filter(Boolean).join(' · ')),
    h('div', { class: 'clip-actions' },
      h('a', { class: 'btn ghost sm', href: `/api/clips/file/${c.id}`, download: fileName(c.path) }, 'Download'),
      del,
      h('span', { class: 'muted clip-path', title: c.path }, fileName(c.path))));
  return h('div', { class: 'clip-card' }, c.exists ? player(c) : h('div', { class: 'clip-player gone muted' }, 'File gone'), meta);
}

// ------------------------------------------------------------------ #/clips

export async function showClips(app: HTMLElement): Promise<void> {
  const key = parseClipsHash(location.hash);
  if (key != null) return showSessionClips(app, key);
  app.replaceChildren(h('p', { class: 'muted' }, 'Loading…'));
  let sessions: Session[];
  let st: ClipsStatus;
  try {
    [sessions, st] = await Promise.all([listSessions(), getJson<ClipsStatus>('/api/clips')]);
  } catch (e) {
    app.replaceChildren(h('p', { class: 'error' }, `${e}`));
    return;
  }
  const perSession = new Map<number, number>();
  for (const c of st.clips) if (c.session_key != null) perSession.set(c.session_key, (perSession.get(c.session_key) ?? 0) + 1);
  const rows = sessions.slice(0, 40).map((s) => {
    const tr = h('tr', { class: 'link' },
      h('td', {}, when(s.start_ms)),
      h('td', {}, `${pretty(s.track)}${s.layout ? ' · ' + pretty(s.layout) : ''}`),
      h('td', {}, pretty(s.car)),
      h('td', { class: 'num' }, String(s.lap_count)),
      h('td', { class: 'num' }, s.best_ms ? fmtLap(s.best_ms) : '–'),
      h('td', { class: 'num' }, String(perSession.get(s.key) ?? '')));
    tr.onclick = () => { location.hash = `#/clips/${s.key}`; };
    return tr;
  });
  const recent = st.clips.slice(0, 6);
  app.replaceChildren(
    pageHead({ title: 'Clips', sub: 'Highlights cut from your screen recordings. Pick a session to see its moments.', actions: [h('a', { class: 'btn ghost', href: '#/settings' }, 'Clips folder')] }),
    ffmpegLine(st),
    recent.length ? h('section', { class: 'panel' }, h('h3', {}, 'Latest clips'), h('div', { class: 'clip-grid' }, ...recent.map((c) => clipCard(c, () => void showClips(app))))) : h('span', {}),
    h('section', { class: 'panel' }, h('h3', {}, 'Sessions'),
      rows.length
        ? h('table', { class: 'clip-sessions' }, h('thead', {}, h('tr', {}, ...['Started', 'Track', 'Car', 'Laps', 'Best', 'Clips'].map((t) => h('th', {}, t)))), h('tbody', {}, ...rows))
        : h('p', { class: 'muted' }, 'No sessions yet.')),
  );
}

function ffmpegLine(st: ClipsStatus): HTMLElement {
  return st.ffmpeg
    ? h('p', { class: 'muted clip-ff' }, `Clips go to ${st.dir}`)
    : h('p', { class: 'error clip-ff' }, `ffmpeg not found (${st.ffmpeg_error ?? 'unknown'}). Install ffmpeg, or put ffmpeg next to laptrace-server.`);
}

async function showSessionClips(app: HTMLElement, key: number): Promise<void> {
  app.replaceChildren(h('p', { class: 'muted' }, 'Finding moments…'));
  let rep: MomentsReport;
  let st: ClipsStatus;
  try {
    [rep, st] = await Promise.all([getJson<MomentsReport>(`/api/moments?session=${key}`), getJson<ClipsStatus>(`/api/clips?session=${key}`)]);
  } catch (e) {
    app.replaceChildren(h('p', { class: 'error' }, `${e}`), h('a', { href: '#/clips' }, 'Back to clips'));
    return;
  }
  const on = new Set<string>();
  const opts = loadOptions();
  const list = h('div', { class: 'moments' });
  const clipsBox = h('div', { class: 'clip-grid' });
  const drawClips = () => {
    clipsBox.replaceChildren(...(st.clips.length ? st.clips.map((c) => clipCard(c, () => void refresh())) : [h('p', { class: 'muted' }, 'No clips cut from this session yet.')]));
  };
  const refresh = async () => {
    st = await getJson<ClipsStatus>(`/api/clips?session=${key}`);
    drawClips();
    draw();
  };
  const chips = h('div', { class: 'moment-chips' });
  const drawChips = () => {
    chips.replaceChildren(...countByKind(rep.moments).map((k) => {
      const b = h('button', { type: 'button', class: `chip-btn k-${k.kind}${on.has(k.kind) ? ' on' : ''}` }, `${k.label} ${k.n}`);
      b.onclick = () => { if (on.has(k.kind)) on.delete(k.kind); else on.add(k.kind); drawChips(); draw(); };
      return b;
    }));
  };
  const draw = () => {
    const ms = filterMoments(rep.moments, on);
    list.replaceChildren(...ms.map((m) => {
      const done = clipOf(m, st.clips, variantOf(opts));
      const msg = h('span', { class: 'muted moment-msg' });
      let action: HTMLElement;
      if (done) action = h('span', { class: 'moment-done' }, '✓ clipped');
      else if (!m.video) action = h('span', { class: 'muted', title: 'No screen recording holds this moment' }, 'no recording');
      else {
        const b = h('button', { class: 'btn sm', type: 'button' }, 'Clip');
        if (!st.ffmpeg) b.setAttribute('disabled', '');
        b.onclick = async () => {
          b.setAttribute('disabled', '');
          msg.textContent = opts.overlay || opts.phone ? 'Rendering…' : 'Cutting…';
          try {
            await cutClip({ moment: m.id, session: key, ...opts });
            await refresh();
          } catch (e) {
            msg.textContent = `${e}`;
            msg.className = 'error moment-msg';
            b.removeAttribute('disabled');
          }
        };
        action = b;
      }
      return h('div', { class: `moment k-${m.kind}` },
        h('span', { class: 'moment-at num' }, sessionClock(m.start_ms, rep.start_ms)),
        h('span', { class: `clip-kind k-${m.kind}` }, kindOne(m.kind)),
        h('span', { class: 'moment-title' }, m.title, h('span', { class: 'muted' }, ` · ${m.detail}`)),
        h('span', { class: 'muted num' }, fmtSpan(m.end_ms - m.start_ms)),
        h('span', { class: 'moment-act' }, action, msg));
    }));
  };
  const optBox = (label: string, k: keyof ClipOptions, title: string) => {
    const i = h('input', { type: 'checkbox' });
    i.checked = opts[k];
    i.onchange = () => { opts[k] = i.checked; localStorage.setItem(OPTS_KEY, JSON.stringify(opts)); draw(); };
    return h('label', { class: 'clip-opt', title }, i, ' ', label);
  };
  const options = h('div', { class: 'clip-opts' },
    optBox('Telemetry overlay', 'overlay', 'Speed, gear, pedals, steering, lap, sector and delta to PB burned into the video (re-encodes)'),
    optBox('Phone (9:16)', 'phone', 'Cropped around the centre to 1080×1920 (re-encodes)'));
  const reelBox = h('div', { class: 'reel' }, h('p', { class: 'muted' }, 'Planning…'));
  void getJson<ReelPlan>(`/api/clips/reel?session=${key}`).then((plan) => {
    const msg = h('span', { class: 'muted moment-msg' });
    const b = h('button', { class: 'btn', type: 'button' }, 'Make reel');
    if (!st.ffmpeg || !plan.parts.length) b.setAttribute('disabled', '');
    b.onclick = async () => {
      b.setAttribute('disabled', '');
      msg.className = 'muted moment-msg';
      msg.textContent = 'Rendering the reel… this takes about as long as the reel.';
      try {
        const r = await fetch('/api/clips/reel', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ session: key, ...opts }) });
        if (!r.ok) throw new Error(await errorText(r));
        msg.textContent = '';
        await refresh();
      } catch (e) {
        msg.textContent = `${e}`;
        msg.className = 'error moment-msg';
      }
      b.removeAttribute('disabled');
    };
    reelBox.replaceChildren(
      h('div', { class: 'reel-head' }, h('strong', {}, reelSummary(plan)), b, msg),
      h('ol', { class: 'reel-parts' }, ...plan.parts.map((p) => h('li', {},
        h('span', { class: 'moment-at num' }, sessionClock(p.start_ms, rep.start_ms)),
        h('span', { class: `clip-kind k-${p.kind}` }, kindOne(p.kind)), ' ', p.title,
        h('span', { class: 'muted num' }, ` ${fmtSpan((p.to_s - p.from_s) * 1000)}`)))),
      h('p', { class: 'muted hint' }, 'A title card (track, car, best lap), then the best moments in order — finish, PB, overtakes, battles first — each with its title. No music. Uses the overlay and 9:16 options above.'));
  }).catch((e) => reelBox.replaceChildren(h('p', { class: 'error' }, `${e}`)));
  const empty = emptyReason(rep);
  const traceNote = rep.trace_rows ? '' : ' Overtakes and battles are known for races driven from now on.';
  app.replaceChildren(
    pageHead({
      crumbs: [{ label: 'Clips', href: '#/clips' }, { label: 'Session' }],
      title: `${pretty(rep.track)}${rep.layout ? ' · ' + pretty(rep.layout) : ''}`,
      sub: [`${pretty(rep.car)} · ${when(rep.start_ms)} · `, h('a', { href: `#/sessions/${key}` }, 'Session')],
    }),
    ffmpegLine(st),
    h('section', { class: 'panel' }, h('h3', {}, 'Moments'), options, chips,
      empty ? h('p', { class: 'muted' }, empty) : h('span', {}),
      list,
      h('p', { class: 'muted hint' }, `Each clip gets ${st.settings.lead_s} s before and ${st.settings.tail_s} s after, cut without re-encoding (it can start up to 2 s earlier, at a keyframe) unless the overlay or 9:16 is on.${traceNote}`)),
    h('section', { class: 'panel' }, h('h3', {}, 'Session reel'), reelBox),
    h('section', { class: 'panel' }, h('h3', {}, 'Clips'), clipsBox),
  );
  drawChips();
  draw();
  drawClips();
}

// ------------------------------------------------------------------ session page link

export function clipsLink(key: number): HTMLElement {
  return h('a', { class: 'btn ghost', href: `#/clips/${key}`, title: 'PBs, passes, incidents and battles of this session, as clips' }, 'Clips');
}

// ------------------------------------------------------------------ compare page: Clip this

/** "Clip lap A / B" for the laps that a recording holds; nothing otherwise. */
export function clipThis(laps: Array<[string, Lap]>): HTMLElement {
  const box = h('span', { class: 'clip-this' });
  const real = laps.filter(([, l]) => l.id > 0 && l.source === 'player');
  void Promise.all(real.map(async ([label, l]) => {
    const r = await fetch(`/api/video/lap/${l.id}`).catch(() => null);
    return r?.ok ? ([label, l] as [string, Lap]) : null;
  })).then((have) => {
    for (const x of have) {
      if (!x) continue;
      const [label, l] = x;
      const b = h('button', { class: 'btn ghost sm', type: 'button', title: `Cut lap #${l.lap_number} out of its recording` }, real.length > 1 ? `Clip lap ${label}` : 'Clip this lap');
      b.onclick = async () => {
        b.setAttribute('disabled', '');
        b.textContent = 'Cutting…';
        try {
          const c = await cutClip({ lap: l.id });
          box.replaceChildren(h('a', { class: 'btn ghost sm', href: c.session_key != null ? `#/clips/${c.session_key}` : '#/clips' }, `Clipped lap ${label} →`));
        } catch (e) {
          b.textContent = 'Clip failed';
          b.title = `${e}`;
          b.removeAttribute('disabled');
        }
      };
      box.append(b);
    }
  });
  return box;
}

// ------------------------------------------------------------------ Settings → Video: clips

export function clipsSettingsCard(): HTMLElement {
  const card = h('section', { class: 'combo clip-settings', id: 'clips' }, h('h3', {}, 'Clips'), h('p', { class: 'muted' }, 'Loading…'));
  void (async () => {
    let st: ClipsStatus;
    try { st = await getJson<ClipsStatus>('/api/clips'); } catch (e) { card.replaceChildren(h('h3', {}, 'Clips'), h('p', { class: 'error' }, `${e}`)); return; }
    const inp = (type: string, value: string, attrs: Record<string, string> = {}) => { const i = h('input', { type, ...attrs }); i.value = value; return i; };
    const dir = inp('text', st.settings.dir, { class: 'obs-in', placeholder: st.dir, spellcheck: 'false' });
    const lead = inp('number', String(st.settings.lead_s), { min: '0', max: '60', step: '1', class: 'obs-num' });
    const tail = inp('number', String(st.settings.tail_s), { min: '0', max: '60', step: '1', class: 'obs-num' });
    const msg = h('span', { class: 'obs-msg' });
    const save = h('button', { class: 'btn', type: 'button' }, 'Save');
    save.onclick = async () => {
      const body: ClipSettings = { dir: dir.value.trim(), lead_s: Number(lead.value) || 0, tail_s: Number(tail.value) || 0 };
      const r = await fetch('/api/clips/settings', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
      msg.textContent = r.ok ? 'Saved.' : await errorText(r);
      msg.className = `obs-msg ${r.ok ? 'ok' : 'bad'}`;
    };
    const row = (label: string, ...kids: (Node | string)[]) => h('label', { class: 'obs-row' }, h('span', { class: 'obs-row-l' }, label), ...kids);
    card.replaceChildren(
      h('h3', {}, 'Clips'),
      h('p', { class: 'muted' }, 'Highlights cut from the recordings on the ', h('a', { href: '#/clips' }, 'Clips'), ' page and with "Clip this lap" on the compare page.'),
      row('Clips folder', dir),
      row('Before the moment', lead, ' s'),
      row('After the moment', tail, ' s'),
      h('p', { class: st.ffmpeg ? 'muted' : 'error' }, st.ffmpeg ? `${st.ffmpeg.split(' Copyright')[0]}` : `ffmpeg not found: ${st.ffmpeg_error ?? ''}`),
      h('div', {}, save, ' ', msg));
  })();
  return card;
}
