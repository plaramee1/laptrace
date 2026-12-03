// Ghost in AC (#205): choose which lap the laptrace CSP app draws as a
// see-through car on track. The app asks /api/cspghost/pick every few seconds
// with its track and car (crates/server/src/cspghost.rs); this card sets the
// choice and shows what the app last got.

import './cspghost.css';
import { fmtLap, pretty } from './api';

export type GhostMode = 'off' | 'best' | 'rl' | 'lap';
export interface GhostSettings { mode: GhostMode; lap_id: number | null }
export interface GhostPick { id: number; lap_ms: number; label: string }
export interface LastAsk { at_ms: number; track: string; layout: string; car: string; pick: GhostPick | null; reason: string | null }
export interface GhostState { settings: GhostSettings; last: LastAsk | null; now_ms: number }

export const MODES: Array<{ mode: GhostMode; label: string; hint: string }> = [
  { mode: 'off', label: 'Off', hint: 'No ghost.' },
  { mode: 'best', label: 'My best', hint: 'Your fastest valid lap in the car and on the track you are driving.' },
  { mode: 'rl', label: 'RL driver', hint: 'The RL driver’s fastest lap on this track (same car if it has one).' },
  { mode: 'lap', label: 'One lap', hint: 'A lap you pin, from any driver or car, on its own track.' },
];

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function ago(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s} s ago`;
  const m = Math.round(s / 60);
  return m < 60 ? `${m} min ago` : `${Math.round(m / 60)} h ago`;
}

/** One line on what the in-game app last asked for and got. */
export function statusText(last: LastAsk | null, nowMs: number): string {
  if (!last) return 'AC has not asked since laptrace started (start AC with the laptrace app).';
  const where = `${pretty(last.track)}${last.layout ? ' ' + pretty(last.layout) : ''}, ${pretty(last.car)}`;
  const got = last.pick ? `showing ${last.pick.label} · ${fmtLap(last.pick.lap_ms)} (lap #${last.pick.id})` : `no ghost: ${last.reason ?? 'unknown'}`;
  return `AC asked ${ago(nowMs - last.at_ms)} for ${where} — ${got}.`;
}

/** The PUT body for a mode; null when the pinned lap number is missing. */
export function bodyFor(mode: GhostMode, lapText: string): GhostSettings | null {
  if (mode !== 'lap') return { mode, lap_id: null };
  const id = Number(lapText.trim().replace(/^#/, ''));
  return Number.isInteger(id) && id > 0 ? { mode, lap_id: id } : null;
}

async function put(s: GhostSettings): Promise<string | null> {
  const r = await fetch('/api/cspghost/settings', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(s) });
  return r.ok ? null : (await r.text()).trim() || `HTTP ${r.status}`;
}

/** The settings-page card. */
export function cspGhostCard(): HTMLElement {
  const card = el('section', { class: 'combo cg' },
    el('h3', {}, 'Ghost in AC'),
    el('p', { class: 'muted' }, 'The laptrace app in Assetto Corsa draws this lap as a see-through car and its line ahead, started at the timing line with your own lap. It appears from your first timed lap and hides in the pit lane.'));
  const opts = el('div', { class: 'cg-opts', role: 'radiogroup' });
  const lapIn = el('input', { type: 'text', class: 'cg-lap', placeholder: 'lap #', inputmode: 'numeric', spellcheck: 'false' }) as HTMLInputElement;
  const status = el('p', { class: 'cg-status muted' }, 'Loading…');
  const msg = el('span', { class: 'cg-msg' });
  const radios = new Map<GhostMode, HTMLInputElement>();
  for (const m of MODES) {
    const r = el('input', { type: 'radio', name: 'cg-mode', value: m.mode }) as HTMLInputElement;
    radios.set(m.mode, r);
    const row = el('label', { class: 'cg-opt', title: m.hint }, r, el('span', { class: 'cg-name' }, m.label), el('span', { class: 'cg-hint muted' }, m.hint));
    if (m.mode === 'lap') row.append(lapIn);
    opts.append(row);
  }
  const selected = (): GhostMode => [...radios].find(([, r]) => r.checked)?.[0] ?? 'best';
  const save = async () => {
    const body = bodyFor(selected(), lapIn.value);
    if (!body) { msg.textContent = 'Type a lap number to pin.'; msg.className = 'cg-msg bad'; return; }
    const err = await put(body);
    msg.textContent = err ?? 'Saved. AC picks it up within 5 s.';
    msg.className = `cg-msg ${err ? 'bad' : 'ok'}`;
  };
  for (const r of radios.values()) r.addEventListener('change', () => { if (selected() !== 'lap' || lapIn.value.trim()) void save(); else lapIn.focus(); });
  lapIn.addEventListener('change', () => { radios.get('lap')!.checked = true; void save(); });
  card.append(opts, el('div', { class: 'cg-foot' }, msg), status);

  const refresh = async () => {
    try {
      const s = (await (await fetch('/api/cspghost/settings')).json()) as GhostState;
      return s;
    } catch { return null; }
  };
  void refresh().then((s) => {
    if (!s) { status.textContent = 'Could not load the ghost setting.'; return; }
    radios.get(s.settings.mode)!.checked = true;
    if (s.settings.lap_id) lapIn.value = String(s.settings.lap_id);
    status.textContent = statusText(s.last, s.now_ms);
  });
  const timer = setInterval(async () => {
    if (!card.isConnected) return clearInterval(timer);
    const s = await refresh();
    if (s) status.textContent = statusText(s.last, s.now_ms);
  }, 5000);
  return card;
}

/** A "Ghost in AC" button that pins one AC lap (used on the compare page). */
export function cspGhostPin(lap: { id: number; game: string }): HTMLElement {
  if (lap.game !== 'ac' || lap.id <= 0) return el('span', {});
  const b = el('button', { type: 'button', class: 'cg-pin', title: 'Show this lap as the ghost car in AC (Settings → Ghost in AC)' }, 'B as ghost in AC') as HTMLButtonElement;
  b.onclick = async () => {
    const err = await put({ mode: 'lap', lap_id: lap.id });
    b.textContent = err ? 'Ghost: failed' : 'Ghost set ✓';
    b.title = err ?? `Lap #${lap.id} is now the ghost in AC`;
  };
  return b;
}
