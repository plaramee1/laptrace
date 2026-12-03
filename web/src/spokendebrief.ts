// Spoken debrief: what the engineer says when a session ends, as text on the
// session page and the pit wall, and its setting. Server: spokendebrief.rs.

import './spokendebrief.css';

export type Mode = 'off' | 'short' | 'full';

export interface SpokenDebrief {
  session: number;
  last_lap: number;
  saved_ms: number;
  text: string;
  spoken: boolean;
  source: 'template' | 'model';
}

export interface Preview { session: number; text: string; speech: string; seconds: number }

export const MODES: Array<[Mode, string]> = [['off', 'Off'], ['short', 'Short'], ['full', 'Full']];

/** The pit wall shows a debrief this long. */
export const SHOW_MS = 15 * 60 * 1000;
const DISMISSED = 'laptrace.debrief.dismissed';

/** Shown on the pit wall? Recent and not dismissed (a new one has a new time). */
export function onPitwall(d: SpokenDebrief | null, now: number, dismissed: number): boolean {
  return d != null && now - d.saved_ms < SHOW_MS && d.saved_ms > dismissed;
}

/** "Sent to the voice at 21:14" / "Written at 21:14, not spoken" (engineer off, or no page open). */
export function metaText(d: SpokenDebrief): string {
  const at = new Date(d.saved_ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return d.spoken ? `Sent to the voice at ${at}` : `Written at ${at}, not spoken`;
}

async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

/** Session page: the debrief kept with the session (hidden when none). */
export function sessionSpokenDebrief(key: number): HTMLElement {
  const box = el('section', 'combo session-spoken');
  box.hidden = true;
  getJson<SpokenDebrief | null>(`/api/spoken-debrief/${key}`).then((d) => {
    if (!d) return;
    box.append(el('div', 'chart-title', "Engineer's debrief"), el('p', 'sd-text', d.text), el('p', 'sd-meta', metaText(d)));
    box.hidden = false;
  }).catch(() => {});
  return box;
}

/** Pit wall: the latest debrief above the timing table until dismissed. */
export function mountSpokenDebrief(board: HTMLElement): () => void {
  const row = el('div', 'pw-debrief');
  row.hidden = true;
  const text = el('span');
  const close = el('button', '', '×');
  close.title = 'Hide';
  row.append(el('b', '', 'Debrief'), text, close);
  const head = board.querySelector('.pw-head');
  if (head) head.after(row); else board.prepend(row);
  let current: SpokenDebrief | null = null;
  let stopped = false;
  const draw = () => {
    row.hidden = !onPitwall(current, Date.now(), Number(localStorage.getItem(DISMISSED) ?? 0));
    if (current && text.textContent !== current.text) text.textContent = current.text;
  };
  close.onclick = () => {
    if (current) localStorage.setItem(DISMISSED, String(current.saved_ms));
    draw();
  };
  const tick = () => getJson<SpokenDebrief | null>('/api/spoken-debrief/latest').then((d) => {
    if (stopped) return;
    current = d;
    draw();
  }).catch(() => {});
  void tick();
  const timer = setInterval(tick, 3000);
  return () => { stopped = true; clearInterval(timer); row.remove(); };
}

/** Settings page: off, short or full, with what the last session would get. */
export function spokenDebriefSettings(): HTMLElement {
  const status = el('span', 'sd-meta');
  const preview = el('div', 'sd-preview');
  const modes = el('div', 'sd-modes');
  const radios = MODES.map(([value, label]) => {
    const r = el('input');
    r.type = 'radio';
    r.name = 'sd-mode';
    r.value = value;
    r.onchange = () => void save(value);
    modes.append(el('label', '', r, label));
    return r;
  });
  const show = (m: Mode) => radios.forEach((r) => { r.checked = r.value === m; });
  let mode: Mode = 'short';
  async function loadPreview() {
    if (mode === 'off') return preview.replaceChildren();
    const m = mode;
    try {
      const p = await getJson<Preview>(`/api/spoken-debrief/preview?mode=${m}`);
      if (m === mode) preview.replaceChildren(el('p', 'sd-text', p.text), el('p', 'sd-meta', `Your last session, about ${p.seconds} s spoken.`));
    } catch {
      preview.replaceChildren();
    }
  }
  async function save(m: Mode) {
    const before = mode;
    const r = await fetch('/api/spoken-debrief/settings', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ mode: m }) }).catch(() => null);
    mode = r?.ok ? m : before;
    show(mode);
    status.textContent = r?.ok ? 'Saved.' : 'Could not save.';
    void loadPreview();
  }
  getJson<{ mode: Mode }>('/api/spoken-debrief/settings').then((s) => { mode = s.mode; show(mode); void loadPreview(); }).catch(() => { status.textContent = 'Could not load.'; });
  modes.append(status);
  return el('section', 'combo nt',
    el('h3', '', 'Spoken debrief'),
    el('p', 'muted', 'When a session of 3 or more timed laps ends (game closed, or over a minute in the pits or the menu), the engineer says how it went. Needs the engineer on and the pit wall open to be heard; the text is kept on the session page either way.'),
    modes, preview);
}
