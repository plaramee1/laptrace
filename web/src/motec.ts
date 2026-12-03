// MoTeC i2 (#164): download a lap or session as a .ld (+ .ldx with the lap
// beacons), and add channels from EVO's own MoTeC log of a lap (suspension,
// tyre temps, wheel speeds…) to the compare charts. The server finds the log
// and lines it up with the lap (crates/server/src/motec.rs).
import './motec.css';
import type { Lap, LapSamples } from './api';
import { distanceAxis } from './compare';

export interface LogChannel { name: string; short: string; unit: string; freq: number; n: number }
export interface LapLog { file: string; start_s: number; end_s: number; channels: LogChannel[] }
export interface ChannelValues { name: string; unit: string; values: Array<number | null> }

export const ldUrl = (kind: 'laps' | 'sessions', id: number, ext: 'ld' | 'ldx' = 'ld') => `/api/${kind}/${id}/motec.${ext}`;

/** The EVO log holding a lap, or null (not EVO, or no log matched). */
export async function lapLog(id: number): Promise<LapLog | null> {
  if (id <= 0) return null;
  const r = await fetch(`/api/laps/${id}/motec`).catch(() => null);
  return r?.ok ? ((await r.json()) as LapLog) : null;
}

export async function channelValues(id: number, name: string): Promise<ChannelValues | null> {
  const r = await fetch(`/api/laps/${id}/motec/${encodeURIComponent(name)}`).catch(() => null);
  return r?.ok ? ((await r.json()) as ChannelValues) : null;
}

/**
 * Values at each lap sample put on the distance grid (metres), like
 * compare.resample does for laptrace's own channels. Null where the log has
 * no value on either side.
 */
export function atDistance(pos: number[], values: Array<number | null>, trackLen: number, grid: number[]): Array<number | null> {
  const dist = distanceAxis(pos, trackLen);
  const out = new Array<number | null>(grid.length).fill(null);
  const last = dist.length - 1;
  if (last < 0) return out;
  let j = 0;
  for (let i = 0; i < grid.length; i++) {
    const g = grid[i];
    while (j < last - 1 && dist[j + 1] <= g) j++;
    const k = Math.min(j + 1, last);
    const d0 = dist[j], d1 = dist[k];
    const f = d1 > d0 ? Math.min(1, Math.max(0, (g - d0) / (d1 - d0))) : 0;
    const a = values[j], b = values[k];
    out[i] = a == null ? (f > 0.5 ? b : null) : b == null ? (f <= 0.5 ? a : null) : a + (b - a) * f;
  }
  return out;
}

/** Channels worth offering: everything but the beacon. */
export function pickable(log: LapLog | null): LogChannel[] {
  return (log?.channels ?? []).filter((c) => c.name !== 'LAP_BEACON');
}

/** Channels of either lap's log, by name, A's order first. */
export function union(a: LapLog | null, b: LapLog | null): LogChannel[] {
  const seen = new Set<string>();
  const out: LogChannel[] = [];
  for (const c of [...pickable(a), ...pickable(b)]) if (!seen.has(c.name)) { seen.add(c.name); out.push(c); }
  return out;
}

export function fmtValue(v: number, unit: string): string {
  const a = Math.abs(v);
  const n = a >= 100 ? v.toFixed(0) : a >= 10 ? v.toFixed(1) : v.toFixed(2);
  return unit && unit !== '..' && unit !== 'no' ? `${n} ${unit}` : n;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function dl(href: string, text: string, title: string): HTMLAnchorElement {
  const a = el('a', { href, class: 'motec-dl', title, download: '' }, text);
  return a;
}

/** Download links for the compare page, one per real lap (not the ideal or sim lap). */
export function motecLapLinks(laps: Array<[string, Lap]>): HTMLElement {
  const real = laps.filter(([, l]) => l.id > 0);
  const box = el('span', { class: 'motec-links', title: 'MoTeC i2 log of the lap (.ld)' }, 'MoTeC ');
  real.forEach(([label, l], i) => {
    if (i) box.append(' · ');
    box.append(dl(ldUrl('laps', l.id), `${label} .ld`, `Lap #${l.lap_number} as a MoTeC i2 log`));
  });
  return real.length ? box : el('span', {});
}

/** Download links for a session: every lap in one .ld, one beacon per lap. */
export function motecSessionLinks(key: number): HTMLElement {
  return el('span', { class: 'motec-links' }, 'MoTeC ',
    dl(ldUrl('sessions', key), '.ld', 'Every lap of the session as one MoTeC i2 log'), ' + ',
    dl(ldUrl('sessions', key, 'ldx'), '.ldx', 'Lap markers for the .ld (save both in the same folder)'));
}

export interface PanelOpts {
  a: Lap;
  b: Lap;
  sa: LapSamples;
  sb: LapSamples;
  len: number;
  grid: number[];
  /** Adds a synced chart below the others (main.ts's mk). */
  addChart: (title: string, a: Array<number | null>, b: Array<number | null>, fmt: (v: number) => string) => void;
}

/** "EVO's log: N more channels [pick] [Add chart]", only when a lap has a log. */
export function motecPanel(o: PanelOpts): HTMLElement {
  const box = el('div', { class: 'motec-panel' });
  void (async () => {
    const [la, lb] = await Promise.all([lapLog(o.a.id), lapLog(o.b.id)]);
    const chans = union(la, lb);
    if (!chans.length) return;
    const sel = el('select', { 'aria-label': 'Channel from EVO\'s log' });
    for (const c of chans) sel.append(el('option', { value: c.name }, `${c.name}${c.unit && c.unit !== '..' ? ` (${c.unit})` : ''}`));
    const add = el('button', { class: 'btn ghost' }, 'Add chart');
    const note = el('span', { class: 'muted hint' });
    const which = la && lb ? 'both laps' : la ? 'lap A' : 'lap B';
    add.addEventListener('click', async () => {
      const name = sel.value;
      add.setAttribute('disabled', '');
      note.textContent = 'Loading…';
      const [va, vb] = await Promise.all([la ? channelValues(o.a.id, name) : null, lb ? channelValues(o.b.id, name) : null]);
      add.removeAttribute('disabled');
      if (!va && !vb) { note.textContent = 'Could not read that channel.'; return; }
      note.textContent = '';
      const unit = (va ?? vb)!.unit;
      const none = () => new Array<number | null>(o.grid.length).fill(null);
      o.addChart(`${name}${unit && unit !== '..' ? ` (${unit})` : ''} — EVO log`,
        va ? atDistance(o.sa.pos, va.values, o.len, o.grid) : none(),
        vb ? atDistance(o.sb.pos, vb.values, o.len, o.grid) : none(),
        (v) => fmtValue(v, unit));
      sel.querySelector(`option[value="${CSS.escape(name)}"]`)?.remove();
    });
    box.append(el('span', { class: 'motec-title' }, `EVO's MoTeC log (${which}): ${chans.length} more channels`), sel, add, note);
  })();
  return box;
}
