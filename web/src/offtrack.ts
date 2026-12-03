// Incidents per track (#239): where you went off, locked up, spun the wheels
// or had a big moment, over every lap of a track, as a heatmap on the track map
// with counts per corner and "your problem corners" linking to the laps.
//
// The server (crates/server/src/offtrack.rs, GET /api/incidents) sends every
// lap with its incidents; filtering (pit/out and RL laps hidden by default, as
// the laps lists' chips in lapsfilter.ts; session; period; kind) and counting
// happen here, so a filter change redraws without a reload.

import './offtrack.css';
import { fmtLap, pretty } from './api';
import { nameCorners, namesFor } from './cornernames';
import { turnLabel } from './corners';
import { isPitOut, isRl } from './lapsfilter';
import { pageHead } from './pagehead';

export type IncidentKind = 'off' | 'lock' | 'spin' | 'slow';

export interface Incident {
  lap_id: number;
  kind: IncidentKind;
  pos: number;
  x: number;
  z: number;
  speed_kmh: number;
  duration_ms: number;
  /** off: wheels out (0 = the game's flag); lock/spin: wheel bits (1 FL, 2 FR, 4 RL, 8 RR). */
  wheel: number;
  past_m?: number;
  how: 'tyres' | 'edge' | 'game' | 'wheels' | 'speed';
  corner: number | null;
}

export interface IncLap {
  id: number;
  car: string;
  session: number | null;
  recorded_at: number;
  lap_ms: number;
  kind: string;
  valid: boolean;
  invalid_reason: string | null;
  source: string;
  tag: string | null;
  driver: string;
}

export interface IncCorner { n: number; apex: number; dir: 'L' | 'R' | ''; x: number; z: number }

export interface IncReport {
  game: string;
  track: string;
  layout: string;
  car: string;
  cars: Array<[string, number]>;
  ref_lap_id: number | null;
  line: Array<[number, number]>;
  left: Array<[number, number]>;
  right: Array<[number, number]>;
  edges: 'ai' | 'evo' | '';
  corners: IncCorner[];
  laps: IncLap[];
  incidents: Incident[];
}

export const KINDS: Array<{ key: IncidentKind; label: string; color: string; title: string }> = [
  { key: 'off', label: 'Off track', color: '#ff5c5c', title: 'Beyond track limits' },
  { key: 'lock', label: 'Lock-ups', color: '#4c9aff', title: 'A wheel locked under braking' },
  { key: 'spin', label: 'Wheelspin', color: '#f5a623', title: 'Wheels spinning under throttle' },
  { key: 'slow', label: 'Spins/moments', color: '#c86bff', title: 'Under 60 % of your best lap\'s speed there for half a second or more: a spin, a stop or a big moment' },
];
export const kindOf = (k: IncidentKind) => KINDS.find((x) => x.key === k)!;

export interface Filter {
  pit: boolean;
  rl: boolean;
  /** Session key, or null for all. */
  session: number | null;
  /** Days back, or 0 for all time. */
  days: number;
  kinds: Record<IncidentKind, boolean>;
}

export const DEFAULT_FILTER: Filter = { pit: false, rl: false, session: null, days: 0, kinds: { off: true, lock: true, spin: true, slow: true } };

// ------------------------------------------------------------------ pure (tested)

type Where = { game: string; track: string; layout: string };

// As trackpage.ts (not imported from there: it imports this module for its button).
const trackHash = (t: Where) => `#/track/${encodeURIComponent(t.game)}/${encodeURIComponent(t.track)}/${encodeURIComponent(t.layout)}`;
const trackName = (t: Where) => `${pretty(t.track)}${t.layout ? ' · ' + pretty(t.layout) : ''}`;

/** Link to a track's incidents page; `car` '' = the server's pick, '*' = every car. */
export function incidentsHash(t: Where, car = ''): string {
  const base = `#/incidents/${encodeURIComponent(t.game)}/${encodeURIComponent(t.track)}/${encodeURIComponent(t.layout)}`;
  return car ? `${base}?car=${encodeURIComponent(car)}` : base;
}

export function parseIncidentsHash(hash: string): (Where & { car: string }) | null {
  const m = hash.match(/^#\/incidents\/([^/?]+)\/([^/?]+)(?:\/([^/?]*))?(?:\?(.*))?$/);
  if (!m) return null;
  const q = new URLSearchParams(m[4] ?? '');
  return { game: decodeURIComponent(m[1]), track: decodeURIComponent(m[2]), layout: decodeURIComponent(m[3] ?? ''), car: q.get('car') ?? '' };
}

/** The laps the filter keeps (RL = isRl, pit/out = isPitOut, as the laps lists). */
export function keptLaps(laps: IncLap[], f: Filter, now = Date.now()): IncLap[] {
  return laps.filter((l) => {
    if (!f.pit && isPitOut(l)) return false;
    if (!f.rl && isRl(l)) return false;
    if (f.session != null && l.session !== f.session) return false;
    if (f.days > 0 && l.recorded_at < now - f.days * 86_400_000) return false;
    return true;
  });
}

/** How many laps the pit/out and RL chips hide (after the session/period filters). */
export function hiddenCounts(laps: IncLap[], f: Filter, now = Date.now()): { pit: number; rl: number } {
  const base = keptLaps(laps, { ...f, pit: true, rl: true }, now);
  return { pit: base.filter((l) => isPitOut(l)).length, rl: base.filter((l) => isRl(l)).length };
}

/** Incidents on the kept laps, of the kinds switched on. */
export function keptIncidents(r: Pick<IncReport, 'incidents'>, laps: IncLap[], f: Filter): Incident[] {
  const ids = new Set(laps.map((l) => l.id));
  return r.incidents.filter((i) => ids.has(i.lap_id) && f.kinds[i.kind]);
}

export interface CornerCount {
  n: number;
  counts: Record<IncidentKind, number>;
  total: number;
  /** Laps with any incident here, in lap order. */
  laps: number[];
}

/** Per corner, most laps hit first (then most incidents, then lap order). */
export function perCorner(incidents: Incident[], lapOrder: number[]): CornerCount[] {
  const at = new Map<number, CornerCount>();
  for (const i of incidents) {
    if (i.corner == null) continue;
    let c = at.get(i.corner);
    if (!c) at.set(i.corner, (c = { n: i.corner, counts: { off: 0, lock: 0, spin: 0, slow: 0 }, total: 0, laps: [] }));
    c.counts[i.kind]++;
    c.total++;
    if (!c.laps.includes(i.lap_id)) c.laps.push(i.lap_id);
  }
  const idx = new Map(lapOrder.map((id, k) => [id, k]));
  const out = [...at.values()];
  for (const c of out) c.laps.sort((a, b) => (idx.get(a) ?? 0) - (idx.get(b) ?? 0));
  return out.sort((a, b) => b.laps.length - a.laps.length || b.total - a.total || a.n - b.n);
}

/** Problem corners: hit on at least two laps (or 20 % of them), at most `k`. */
export function problemCorners(rows: CornerCount[], laps: number, k = 5): CornerCount[] {
  const min = Math.max(2, Math.ceil(laps * 0.2));
  return rows.filter((r) => r.laps.length >= min).slice(0, k);
}

/** "3 off · 2 lock-ups · 1 spin/moment" for the kinds with any. */
export function countsText(c: Record<IncidentKind, number>): string {
  const words: Record<IncidentKind, [string, string]> = {
    off: ['off', 'off'],
    lock: ['lock-up', 'lock-ups'],
    spin: ['wheelspin', 'wheelspin'],
    slow: ['spin/moment', 'spins/moments'],
  };
  return KINDS.filter((k) => c[k.key] > 0).map((k) => `${c[k.key]} ${words[k.key][c[k.key] === 1 ? 0 : 1]}`).join(' · ');
}

const WHEELS = ['FL', 'FR', 'RL', 'RR'];

/** One incident in words, for a lap link's tooltip. */
export function incidentText(i: Incident): string {
  const kmh = `${Math.round(i.speed_kmh)} km/h`;
  const s = (i.duration_ms / 1000).toFixed(1);
  switch (i.kind) {
    case 'off':
      if (i.how === 'edge') return `Off track, ${i.past_m?.toFixed(1) ?? '?'} m past the edge, ${s} s at ${kmh}`;
      if (i.how === 'game' || i.wheel === 0) return `Lap invalidated by the game at ${kmh}`;
      return `${i.wheel} wheels off, ${s} s at ${kmh}`;
    case 'lock':
    case 'spin': {
      const w = WHEELS.filter((_, k) => i.wheel & (1 << k)).join('+');
      return `${i.kind === 'lock' ? 'Lock-up' : 'Wheelspin'} ${w}, ${s} s at ${kmh}`;
    }
    case 'slow':
      return `Big moment: slow for ${s} s from ${kmh}`;
  }
}

/** Sessions in the laps, newest first, for the session menu. */
export function sessionsOf(laps: IncLap[]): Array<{ key: number; at: number; laps: number }> {
  const m = new Map<number, { key: number; at: number; laps: number }>();
  for (const l of laps) {
    if (l.session == null) continue;
    const s = m.get(l.session) ?? { key: l.session, at: l.recorded_at, laps: 0 };
    s.laps++;
    s.at = Math.max(s.at, l.recorded_at);
    m.set(l.session, s);
  }
  return [...m.values()].sort((a, b) => b.at - a.at);
}

/** Fit world x/z into a w×h box (+z down the screen, AC/EVO's left-handed world). */
export function fit(points: Array<[number, number]>, w: number, h: number, pad = 18): (x: number, z: number) => [number, number] {
  const xs = points.map((p) => p[0]), zs = points.map((p) => p[1]);
  const minX = Math.min(...xs), maxX = Math.max(...xs), minZ = Math.min(...zs), maxZ = Math.max(...zs);
  const scale = Math.min((w - 2 * pad) / (maxX - minX || 1), (h - 2 * pad) / (maxZ - minZ || 1));
  const ox = (w - (maxX - minX) * scale) / 2, oy = (h - (maxZ - minZ) * scale) / 2;
  return (x, z) => [ox + (x - minX) * scale, oy + (z - minZ) * scale];
}

/** Heat colour for a density 0..1: transparent → yellow → orange → red → white-hot. */
export function heatColor(v: number): [number, number, number, number] {
  const t = Math.max(0, Math.min(1, v));
  if (t <= 0) return [0, 0, 0, 0];
  const stops: Array<[number, [number, number, number]]> = [[0, [255, 230, 90]], [0.35, [255, 160, 40]], [0.7, [255, 70, 50]], [1, [255, 235, 235]]];
  let k = 0;
  while (k < stops.length - 2 && t > stops[k + 1][0]) k++;
  const [t0, c0] = stops[k], [t1, c1] = stops[k + 1];
  const f = (t - t0) / (t1 - t0 || 1);
  const c = c0.map((v0, i) => Math.round(v0 + (c1[i] - v0) * f)) as [number, number, number];
  return [c[0], c[1], c[2], Math.round(255 * Math.min(0.92, 0.25 + t * 0.9))];
}

// ------------------------------------------------------------------ DOM

/** The Every corner table's columns, in cell order; count columns are right-aligned in header and cells alike (#245). */
export function cornerColumns(): { label: string; num: boolean }[] {
  return [
    { label: 'Corner', num: false },
    { label: 'Laps', num: true },
    ...KINDS.map((k) => ({ label: k.label, num: true })),
    { label: 'Lap links', num: false },
  ];
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** The "Incidents" button for the track page's header. */
export function incidentsLink(t: Where): HTMLAnchorElement {
  return el('a', { class: 'button ot-link', href: incidentsHash(t), title: 'Where you go off, lock up or spin here, over all your laps' }, 'Incidents');
}

const dayTime = (ms: number) => new Date(ms).toLocaleString(undefined, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });

function drawMap(canvas: HTMLCanvasElement, host: HTMLElement, r: IncReport, inc: Incident[], label: (n: number) => string, top: CornerCount[], picked: number | null) {
  const dpr = window.devicePixelRatio || 1;
  const w = host.clientWidth || 600;
  const h = Math.max(260, Math.min(560, w * 0.72));
  canvas.style.width = `${w}px`;
  canvas.style.height = `${h}px`;
  canvas.width = Math.round(w * dpr);
  canvas.height = Math.round(h * dpr);
  const ctx = canvas.getContext('2d');
  if (!ctx) return;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const all = r.left.length ? [...r.left, ...r.right] : r.line;
  if (all.length < 2) return;
  const project = fit(all, w, h);
  const path = (pts: Array<[number, number]>, close: boolean, keep = false) => {
    if (!keep) ctx.beginPath();
    pts.forEach(([x, z], i) => {
      const [px, py] = project(x, z);
      if (i === 0) ctx.moveTo(px, py);
      else ctx.lineTo(px, py);
    });
    if (close) ctx.closePath();
  };
  ctx.lineCap = 'round';
  ctx.lineJoin = 'round';
  // The road: between the edges when known, else a band around the line.
  if (r.left.length && r.right.length) {
    // Both edges in one path, even-odd: the ring between them, whichever is inside.
    ctx.fillStyle = '#1e252f';
    path(r.left, true);
    path(r.right, true, true);
    ctx.fill('evenodd');
    // A track that crosses itself breaks the ring: the centre band keeps the road readable.
    ctx.strokeStyle = '#1e252f';
    ctx.lineWidth = 8;
    path(r.line, false);
    ctx.stroke();
    ctx.strokeStyle = '#3a4352';
    ctx.lineWidth = 1;
    path(r.left, true);
    ctx.stroke();
    path(r.right, true);
    ctx.stroke();
  } else {
    for (const [lw, c] of [[11, '#1e252f'], [2, '#3a4352']] as const) {
      ctx.lineWidth = lw;
      ctx.strokeStyle = c;
      path(r.line, false);
      ctx.stroke();
    }
  }
  // Start/finish.
  if (r.line.length) {
    const [sx, sy] = project(...r.line[0]);
    ctx.fillStyle = '#e8ebf1';
    ctx.fillRect(sx - 2, sy - 2, 4, 4);
  }
  // Heat: density into an offscreen alpha layer, then coloured.
  const heat = document.createElement('canvas');
  heat.width = canvas.width;
  heat.height = canvas.height;
  const hc = heat.getContext('2d');
  if (hc && inc.length) {
    const rad = Math.max(12, Math.min(26, w / 40)) * dpr;
    hc.globalCompositeOperation = 'lighter';
    for (const i of inc) {
      const [px, py] = project(i.x, i.z).map((v) => v * dpr);
      if (!Number.isFinite(px) || !Number.isFinite(py)) continue;
      const g = hc.createRadialGradient(px, py, 0, px, py, rad);
      g.addColorStop(0, 'rgba(0,0,0,0.38)');
      g.addColorStop(1, 'rgba(0,0,0,0)');
      hc.fillStyle = g;
      hc.fillRect(px - rad, py - rad, 2 * rad, 2 * rad);
    }
    const img = hc.getImageData(0, 0, heat.width, heat.height);
    const d = img.data;
    for (let k = 0; k < d.length; k += 4) {
      const a = d[k + 3];
      if (!a) continue;
      const c = heatColor(a / 255);
      d[k] = c[0]; d[k + 1] = c[1]; d[k + 2] = c[2]; d[k + 3] = c[3];
    }
    hc.putImageData(img, 0, 0);
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.drawImage(heat, 0, 0);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  }
  // Each incident as a small dot in its kind's colour.
  for (const i of inc) {
    const [px, py] = project(i.x, i.z);
    if (!Number.isFinite(px) || !Number.isFinite(py)) continue;
    ctx.fillStyle = kindOf(i.kind).color;
    ctx.strokeStyle = '#0d1015';
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.arc(px, py, 2.6, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
  }
  // Labels on the problem corners, beside where their incidents are.
  ctx.font = '600 12px system-ui, sans-serif';
  ctx.textBaseline = 'middle';
  for (const c of top) {
    const mine = inc.filter((i) => i.corner === c.n);
    const corner = r.corners.find((k) => k.n === c.n);
    const [wx, wz] = mine.length ? [mine.reduce((a, i) => a + i.x, 0) / mine.length, mine.reduce((a, i) => a + i.z, 0) / mine.length] : corner ? [corner.x, corner.z] : [NaN, NaN];
    const [px, py] = project(wx, wz);
    if (!Number.isFinite(px)) continue;
    if (picked === c.n) {
      ctx.strokeStyle = '#ffffff';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.arc(px, py, 22, 0, Math.PI * 2);
      ctx.stroke();
    }
    const text = `${label(c.n)} ×${c.laps.length}`;
    const tw = ctx.measureText(text).width;
    const lx = px + 14 + tw + 8 > w ? px - 14 - tw - 8 : px + 14;
    ctx.fillStyle = picked === c.n ? 'rgba(47,111,224,0.92)' : 'rgba(13,16,21,0.86)';
    ctx.fillRect(lx, py - 10, tw + 8, 20);
    ctx.fillStyle = '#e8ebf1';
    ctx.fillText(text, lx + 4, py);
  }
}

let leave: (() => void) | null = null;

export async function showIncidents(app: HTMLElement): Promise<void> {
  leave?.();
  leave = null;
  const where = parseIncidentsHash(location.hash);
  if (!where) return void app.replaceChildren(el('p', { class: 'error' }, 'No track in the link.'));
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading incidents…'));
  const q = new URLSearchParams({ game: where.game, track: where.track, layout: where.layout, car: where.car });
  let r: IncReport;
  try {
    const res = await fetch(`/api/incidents?${q}`);
    if (res.status === 404) {
      return void app.replaceChildren(pageHead({ crumbs: [{ label: 'Tracks', href: '#/track' }, { label: trackName(where), href: trackHash(where) }, { label: 'Incidents' }], title: 'Incidents' }), el('p', { class: 'muted' }, 'No laps of yours at this track.'));
    }
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    r = await res.json();
  } catch (e) {
    return void app.replaceChildren(el('p', { class: 'error' }, `Could not load incidents: ${e}`));
  }
  const here = location.hash;
  const names = nameCorners(r.corners.map((c) => ({ ...c, name: undefined as string | undefined })), namesFor(r.track, r.layout));
  const label = (n: number) => turnLabel(n, names.find((c) => c.n === n)?.name);
  const f: Filter = { ...DEFAULT_FILTER, kinds: { ...DEFAULT_FILTER.kinds } };
  let picked: number | null = null;

  // ---- controls
  const carSel = el('select', { class: 'ot-select', title: 'Car' }) as HTMLSelectElement;
  carSel.append(el('option', { value: '*' }, 'All cars'));
  for (const [c, n] of r.cars) carSel.append(el('option', { value: c }, `${pretty(c)} (${n})`));
  carSel.value = r.car || '*';
  carSel.onchange = () => { location.hash = incidentsHash(where, carSel.value); };
  const sessSel = el('select', { class: 'ot-select', title: 'Session' }) as HTMLSelectElement;
  sessSel.append(el('option', { value: '' }, 'All sessions'));
  for (const s of sessionsOf(r.laps)) sessSel.append(el('option', { value: String(s.key) }, `${dayTime(s.at)} · ${s.laps} lap${s.laps === 1 ? '' : 's'}`));
  sessSel.onchange = () => { f.session = sessSel.value ? Number(sessSel.value) : null; draw(); };
  const daysSel = el('select', { class: 'ot-select', title: 'Period' }) as HTMLSelectElement;
  for (const [v, t] of [['0', 'All time'], ['90', 'Last 90 days'], ['30', 'Last 30 days'], ['7', 'Last 7 days']]) daysSel.append(el('option', { value: v }, t));
  daysSel.onchange = () => { f.days = Number(daysSel.value); draw(); };
  const kindRow = el('div', { class: 'ot-kinds' });
  const lapRow = el('div', { class: 'ot-lapchips' });
  const controls = el('div', { class: 'ot-controls' }, carSel, sessSel, daysSel, kindRow, lapRow);

  const mapHost = el('div', { class: 'ot-maphost' });
  const canvas = el('canvas', { class: 'ot-map' }) as HTMLCanvasElement;
  mapHost.append(canvas);
  const mapNote = el('p', { class: 'muted hint' });
  const problems = el('div', { class: 'ot-problems' });
  const table = el('div', { class: 'ot-tablebox' });
  const mapCard = el('section', { class: 'combo ot-mapcard' }, el('div', { class: 'chart-title' }, 'Where it happens'), mapHost, mapNote);
  const probCard = el('section', { class: 'combo ot-probcard' }, el('div', { class: 'chart-title' }, 'Your problem corners'), problems);
  const head = pageHead({
    crumbs: [{ label: 'Tracks', href: '#/track' }, { label: trackName(r), href: trackHash(r) }, { label: 'Incidents' }],
    title: `Incidents · ${trackName(r)}`,
    sub: `${r.car ? pretty(r.car) : 'All cars'} · off track, lock-ups, wheelspin and big moments over your laps`,
  });
  app.replaceChildren(head, controls, el('div', { class: 'ot-grid' }, mapCard, probCard), el('section', { class: 'combo' }, el('div', { class: 'chart-title' }, 'Every corner'), table));

  let last: { inc: Incident[]; top: CornerCount[] } = { inc: [], top: [] };
  const redrawMap = () => drawMap(canvas, mapHost, r, last.inc, label, last.top, picked);

  function chip(text: string, n: number | null, on: boolean, title: string, color: string | null, click: () => void) {
    const b = el('button', { type: 'button', class: 'lf-chip ot-chip' + (on ? ' on' : ''), 'aria-pressed': String(on), title });
    if (color) b.append(el('span', { class: 'ot-sw', style: `background:${color}` }));
    b.append(text);
    if (n != null) b.append(' ', el('span', { class: 'lf-n' }, String(n)));
    b.onclick = click;
    return b;
  }

  function draw() {
    const laps = keptLaps(r.laps, f);
    const order = laps.map((l) => l.id);
    const lapNo = new Map(order.map((id, k) => [id, k + 1]));
    const inc = keptIncidents(r, laps, f);
    const allKinds = r.incidents.filter((i) => order.includes(i.lap_id));
    const rows = perCorner(inc, order);
    const top = problemCorners(rows, laps.length);
    last = { inc, top };

    kindRow.replaceChildren(...KINDS.map((k) => chip(k.label, allKinds.filter((i) => i.kind === k.key).length, f.kinds[k.key], k.title, k.color, () => { f.kinds[k.key] = !f.kinds[k.key]; draw(); })));
    const hid = hiddenCounts(r.laps, f);
    const lc: HTMLElement[] = [el('span', { class: 'muted' }, `${laps.length} lap${laps.length === 1 ? '' : 's'}`)];
    if (hid.pit || f.pit) lc.push(chip('Pit/out', hid.pit, f.pit, 'Out laps, laps through the pit lane and laps recorded from mid-lap', null, () => { f.pit = !f.pit; draw(); }));
    if (hid.rl || f.rl) lc.push(chip('RL driver', hid.rl, f.rl, 'Laps the RL driver drove', null, () => { f.rl = !f.rl; draw(); }));
    lapRow.replaceChildren(...lc);

    const unplaced = inc.filter((i) => i.corner == null).length;
    const edgeWord = r.edges === 'evo' ? 'Off track = the car\'s centre over 1.3 m past the game\'s track edge (EVO track widths), or the game invalidating the lap.' : r.edges === 'ai' ? 'Off track = more than two wheels out (the game\'s count).' : 'Off track = more than two wheels out, or the game invalidating the lap.';
    mapNote.textContent = `${inc.length} incident${inc.length === 1 ? '' : 's'} in ${laps.length} lap${laps.length === 1 ? '' : 's'}${unplaced ? ` (${unplaced} not at a corner)` : ''}. Brighter = more. ${edgeWord}`;

    const lapLink = (id: number, c: number) => {
      const a = el('a', {}, `#${lapNo.get(id) ?? '?'}`);
      const l = r.laps.find((x) => x.id === id);
      const evs = inc.filter((i) => i.lap_id === id && i.corner === c);
      a.title = [l ? `${dayTime(l.recorded_at)} · ${fmtLap(l.lap_ms)}${l.valid ? '' : ' (invalid)'}` : '', ...evs.map(incidentText)].filter(Boolean).join('\n');
      a.href = r.ref_lap_id != null && r.ref_lap_id !== id ? `#/compare/${r.ref_lap_id}/${id}` : `#/compare/${id}/${id}`;
      return a;
    };

    if (!laps.length) problems.replaceChildren(el('p', { class: 'muted' }, 'No laps with these filters.'));
    else if (!rows.length) problems.replaceChildren(el('p', { class: 'muted' }, 'Clean: no incidents on these laps.'));
    else {
      // Nothing repeats yet: still list where it happened, saying so.
      const repeats = top.length > 0;
      const list = repeats ? top : rows.slice(0, 5);
      problems.replaceChildren(...(repeats ? [] : [el('p', { class: 'muted hint' }, 'Nothing repeats on two laps or more yet. Where it happened:')]), ...list.map((c) => {
        const row = el('div', { class: 'ot-prob' + (picked === c.n ? ' on' : '') });
        const share = Math.round((100 * c.laps.length) / Math.max(1, laps.length));
        const bar = el('span', { class: 'ot-bar' });
        bar.style.width = `${share}%`;
        const links = el('span', { class: 'ot-laps' });
        for (const id of c.laps) links.append(lapLink(id, c.n), ' ');
        row.append(
          el('div', { class: 'ot-prob-head' }, el('b', {}, label(c.n)), el('span', { class: 'muted' }, ` ${c.laps.length} of ${laps.length} laps`)),
          el('div', { class: 'ot-track' }, bar),
          el('div', { class: 'ot-what' }, countsText(c.counts)),
          links,
        );
        row.onclick = (e) => {
          if ((e.target as HTMLElement).tagName === 'A') return;
          picked = picked === c.n ? null : c.n;
          draw();
        };
        return row;
      }), el('p', { class: 'muted hint' }, 'Click a corner to find it on the map. Lap links compare with your best lap here.'));
      last.top = list;
    }

    if (!rows.length) table.replaceChildren(el('p', { class: 'muted' }, 'Nothing to count.'));
    else {
      const t = el('table', { class: 'laps ot-table' }, el('tr', {}, ...cornerColumns().map((c) => el('th', c.num ? { class: 'num' } : {}, c.label))));
      for (const c of [...rows].sort((a, b) => a.n - b.n)) {
        const links = el('td', { class: 'ot-laps' });
        for (const id of c.laps) links.append(lapLink(id, c.n), ' ');
        t.append(el('tr', {},
          el('td', {}, label(c.n)),
          el('td', { class: 'num' }, `${c.laps.length} / ${laps.length}`),
          ...KINDS.map((k) => el('td', { class: 'num' + (c.counts[k.key] ? '' : ' muted') }, c.counts[k.key] ? String(c.counts[k.key]) : '–')),
          links));
      }
      table.replaceChildren(t);
    }
    redrawMap();
  }

  draw();
  const onResize = () => (location.hash === here ? redrawMap() : undefined);
  window.addEventListener('resize', onResize);
  leave = () => window.removeEventListener('resize', onResize);
}
