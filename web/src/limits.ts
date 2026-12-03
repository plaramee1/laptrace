// Track limits explained (#69): where the wheels went off on the compare
// page's track map, and a session card listing the corners by how often they
// were cut. The server keeps each excursion with the lap as an `events` entry
// of kind 'off' (`wheel` = wheels out, 0 when only the game's invalid flag said
// so); /api/laps/{id}/limits also rebuilds them for older laps from their
// samples.

import './limits.css';
import { lapSamples } from './api';
import { A_COLOR, B_COLOR, type WheelEvent } from './lockups';

export interface OffEvent {
  pos: number;
  /** Wheels beyond the limit; 0 when only the game's lap-invalid flag said so. */
  wheel: number;
  kind: 'off';
  speed_kmh: number;
  duration_ms: number;
  x: number;
  z: number;
}

export interface CornerCuts {
  corner: number;
  pos: number;
  x: number;
  z: number;
  /** Lap ids cut here, in session order. */
  laps: number[];
}

export interface LapOff extends OffEvent {
  lap_id: number;
  lap_index: number;
  corner: number | null;
}

export interface SessionLimits {
  laps: number;
  ref_lap_id: number | null;
  corners: CornerCuts[];
  offs: LapOff[];
}

export const OFF_COLOR = '#ff5c5c';

async function json<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return r.json() as Promise<T>;
}

/** A lap's excursions; none for the ideal lap (negative id) or on error. */
export async function lapOffs(id: number): Promise<OffEvent[]> {
  if (id < 0) return [];
  return json<OffEvent[]>(`/api/laps/${id}/limits`).catch(() => []);
}

export const sessionLimits = (key: number) => json<SessionLimits>(`/api/sessions/${key}/limits`);

/** The lock-up/wheelspin events only: the lock-up map, legend and corner cards know nothing of 'off'. */
export function withoutOffs<T extends { kind: string }>(events: T[] | undefined): T[] | undefined {
  return events?.filter((e) => e.kind !== 'off');
}

/** Same, typed for lockups.ts. */
export const wheelEventsOnly = (events: WheelEvent[] | undefined): WheelEvent[] | undefined => withoutOffs(events);

/** "4 wheels off, 0.40 s at 121 km/h" or "Lap invalidated by the game". */
export function offText(e: Pick<OffEvent, 'wheel' | 'duration_ms' | 'speed_kmh'>): string {
  if (e.wheel === 0) return `Lap invalidated by the game at ${Math.round(e.speed_kmh)} km/h`;
  return `${e.wheel} wheels off, ${(e.duration_ms / 1000).toFixed(2)} s at ${Math.round(e.speed_kmh)} km/h`;
}

/** "Turn 7: 4 of 9 laps" */
export function cornerLine(c: Pick<CornerCuts, 'corner' | 'laps'>, laps: number): string {
  return `Turn ${c.corner}: ${c.laps.length} of ${laps} lap${laps === 1 ? '' : 's'}`;
}

/** A cross: where the wheels went off. */
function cross(ctx: CanvasRenderingContext2D, px: number, py: number, r: number, color: string) {
  ctx.lineCap = 'round';
  for (const [w, c] of [[4.5, '#0e1116'], [2, color]] as const) {
    ctx.lineWidth = w;
    ctx.strokeStyle = c;
    ctx.beginPath();
    ctx.moveTo(px - r, py - r);
    ctx.lineTo(px + r, py + r);
    ctx.moveTo(px + r, py - r);
    ctx.lineTo(px - r, py + r);
    ctx.stroke();
  }
}

/** Lap A's and lap B's excursions on the compare map, in the laps' colours. */
export function drawOffMarkers(
  ctx: CanvasRenderingContext2D,
  project: (x: number, z: number) => [number, number],
  a: OffEvent[] | undefined,
  b: OffEvent[] | undefined,
): number {
  let n = 0;
  for (const [events, color, size] of [[a, A_COLOR, 6], [b, B_COLOR, 4.5]] as const) {
    for (const e of events ?? []) {
      const [px, py] = project(e.x, e.z);
      if (!Number.isFinite(px) || !Number.isFinite(py)) continue;
      cross(ctx, px, py, size, color);
      n++;
    }
  }
  return n;
}

/** Text for the legend under the compare map; '' when neither lap went off. */
export function offLegendText(a: OffEvent[] | undefined, b: OffEvent[] | undefined): string {
  const na = a?.length ?? 0, nb = b?.length ?? 0;
  if (!na && !nb) return '';
  return `✕ track limits  ·  A: ${na}  ·  B: ${nb}`;
}

export function offLegend(a: OffEvent[] | undefined, b: OffEvent[] | undefined): HTMLElement {
  const box = document.createElement('div');
  box.className = 'muted hint limits-legend';
  box.textContent = offLegendText(a, b);
  return box;
}

/** Where a corner's label goes: the middle of its cuts, else its apex. */
export function labelAt(c: Pick<CornerCuts, 'corner' | 'x' | 'z'>, offs: Array<Pick<LapOff, 'corner' | 'x' | 'z'>>): [number, number] {
  const mine = offs.filter((o) => o.corner === c.corner);
  if (!mine.length) return [c.x, c.z];
  return [mine.reduce((a, o) => a + o.x, 0) / mine.length, mine.reduce((a, o) => a + o.z, 0) / mine.length];
}

/** Fit world x/z into a w×h box (AC: +z down the screen). */
export function fitProjector(xs: number[], zs: number[], w: number, h: number, pad = 14): (x: number, z: number) => [number, number] {
  const minX = Math.min(...xs), maxX = Math.max(...xs), minZ = Math.min(...zs), maxZ = Math.max(...zs);
  const scale = Math.min((w - 2 * pad) / (maxX - minX || 1), (h - 2 * pad) / (maxZ - minZ || 1));
  const ox = (w - (maxX - minX) * scale) / 2, oy = (h - (maxZ - minZ) * scale) / 2;
  return (x, z) => [ox + (x - minX) * scale, oy + (z - minZ) * scale];
}

function el(tag: string, cls = '', text = ''): HTMLElement {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

/** The session's map: the reference lap's line, every excursion, the cut corners labelled. */
async function sessionMap(host: HTMLElement, r: SessionLimits) {
  if (r.ref_lap_id == null) return;
  const s = await lapSamples(r.ref_lap_id).catch(() => null);
  if (!s || s.x.length < 2) return;
  const canvas = document.createElement('canvas');
  canvas.className = 'limits-map';
  host.append(canvas);
  const draw = () => {
    const dpr = window.devicePixelRatio || 1;
    const w = host.clientWidth || 360, h = Math.max(200, Math.min(340, w * 0.7));
    canvas.style.width = `${w}px`;
    canvas.style.height = `${h}px`;
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const project = fitProjector(s.x, s.z, w, h);
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    for (const [lw, c] of [[9, '#232a35'], [3, '#5b6474']] as const) {
      ctx.lineWidth = lw;
      ctx.strokeStyle = c;
      ctx.beginPath();
      s.x.forEach((x, i) => {
        const [px, py] = project(x, s.z[i]);
        if (i === 0) ctx.moveTo(px, py);
        else ctx.lineTo(px, py);
      });
      ctx.stroke();
    }
    for (const e of r.offs) {
      const [px, py] = project(e.x, e.z);
      if (Number.isFinite(px) && Number.isFinite(py)) cross(ctx, px, py, 4.5, OFF_COLOR);
    }
    ctx.font = '600 12px system-ui, sans-serif';
    ctx.textBaseline = 'middle';
    for (const c of r.corners) {
      // Label beside where that corner's cuts are (the apex can sit well away from them).
      const [px, py] = project(...labelAt(c, r.offs));
      const label = `T${c.corner} ×${c.laps.length}`;
      const tw = ctx.measureText(label).width;
      ctx.fillStyle = 'rgba(14,17,22,0.85)';
      ctx.fillRect(px + 8, py - 9, tw + 8, 18);
      ctx.fillStyle = '#e6e9ef';
      ctx.fillText(label, px + 12, py);
    }
  };
  draw();
  const onResize = () => (canvas.isConnected ? draw() : window.removeEventListener('resize', onResize));
  window.addEventListener('resize', onResize);
}

/** The session page's "Track limits" card; fills itself in once the report arrives. */
export function limitsCard(key: number, lapNo: (id: number) => number | undefined = () => undefined): HTMLElement {
  const box = el('section', 'combo limits-card');
  box.append(el('div', 'chart-title', 'Track limits'), el('p', 'muted', 'Loading…'));
  void sessionLimits(key)
    .then((r) => {
      box.replaceChildren(el('div', 'chart-title', 'Track limits'));
      if (!r.offs.length) {
        box.append(el('p', 'muted', r.laps ? `No wheels over the limit in ${r.laps} timed lap${r.laps === 1 ? '' : 's'}.` : 'No timed laps.'));
        return;
      }
      const body = el('div', 'limits-body');
      const list = el('div', 'limits-list');
      for (const c of r.corners) {
        const row = el('div', 'limits-row');
        const bar = el('span', 'limits-bar');
        bar.style.width = `${Math.round((100 * c.laps.length) / Math.max(1, r.laps))}%`;
        const laps = el('span', 'limits-laps muted');
        for (const id of c.laps) {
          const e = r.offs.find((o) => o.lap_id === id && o.corner === c.corner);
          const a = document.createElement('a');
          a.textContent = `#${lapNo(id) ?? e?.lap_index ?? id}`;
          if (r.ref_lap_id != null && r.ref_lap_id !== id) a.href = `#/compare/${r.ref_lap_id}/${id}`;
          if (e) a.title = offText(e);
          laps.append(a, ' ');
        }
        row.append(el('span', 'limits-corner', cornerLine(c, r.laps)), el('span', 'limits-track', ''), laps);
        row.children[1].append(bar);
        list.append(row);
      }
      const unplaced = r.offs.filter((o) => o.corner == null).length;
      if (unplaced) list.append(el('p', 'muted hint', `${unplaced} more not placed at a corner.`));
      list.append(el('p', 'muted hint', 'Turns counted the way the engineer counts them, from the session best. Lap links compare with it.'));
      const map = el('div', 'limits-mapbox');
      body.append(list, map);
      box.append(body);
      void sessionMap(map, r);
    })
    .catch((e) => box.replaceChildren(el('div', 'chart-title', 'Track limits'), el('p', 'error', `Could not load: ${e}`)));
  return box;
}
