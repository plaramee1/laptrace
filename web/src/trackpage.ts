// Track page (#124): every car you drove at one track, each car's best lap
// side by side — ideal and sim lap, sectors, top speed, the slowest corners —
// those best laps overlaid on shared charts and the map (one colour per car),
// and the time through every corner of the track's shared list (corners.rs).
// Excluded sessions are left out by the server. Also the list of tracks.

import { starToggle, trackKey } from './stars';
import uPlot from 'uplot';
import './trackpage.css';
import { fmtDelta, fmtLap, lapSamples, pretty } from './api';
import { attachCard } from './chartcard';
import { delta, grid, resample, type Resampled } from './compare';
import { trackConsistencyCard } from './consistency';
import { nameCorners, namesFor } from './cornernames';
import { turnLabel } from './corners';
import { fmtKm, getDistance, kmLine, type Distance, type Km } from './distance';
import { trackMastery } from './mastery';
import { trackFocus } from './focus';
import { trackBriefCard } from './trackbrief'; // #345
import { trackTrain } from './cornercoach';
import { trackRatings } from './ratings';
import { pageHead } from './pagehead';
import { incidentsLink } from './offtrack';

export interface TrackRef {
  game: string;
  track: string;
  layout: string;
  cars: number;
  laps: number;
  last_driven: number;
}

export interface TrackCornerDef {
  n: number;
  apex: number;
  start: number;
  end: number;
  dir: 'L' | 'R' | '';
  min_radius: number;
}

export interface CornerTime {
  n: number;
  ms: number;
  min_kmh: number;
}

export interface Best {
  lap_id: number;
  lap_ms: number;
  sector_ms: number[];
  ideal_ms: number | null;
  sim_ms: number | null;
  top_kmh: number;
  recorded_at: number;
  corners: CornerTime[];
}

export interface CarRow {
  car: string;
  laps: number;
  valid_laps: number;
  last_driven: number;
  best: Best | null;
}

export interface TrackPage {
  game: string;
  track: string;
  layout: string;
  track_length_m: number;
  corner_source: string;
  corners: TrackCornerDef[];
  cars: CarRow[];
}

type Where = Pick<TrackRef, 'game' | 'track' | 'layout'>;

// ------------------------------------------------------------------ pure (tested)

/** Link to a track's page. */
export function trackHash(t: Where): string {
  return `#/track/${encodeURIComponent(t.game)}/${encodeURIComponent(t.track)}/${encodeURIComponent(t.layout)}`;
}

/** The track in a #/track/<game>/<track>/<layout> hash; null for the list (#/track). */
export function parseTrackHash(hash: string): Where | null {
  const m = hash.match(/^#\/track\/([^/?]+)\/([^/?]+)(?:\/([^/?]*))?/);
  if (!m) return null;
  return { game: decodeURIComponent(m[1]), track: decodeURIComponent(m[2]), layout: decodeURIComponent(m[3] ?? '') };
}

/** "Kyalami · GP". */
export function trackName(t: Pick<Where, 'track' | 'layout'>): string {
  return `${pretty(t.track)}${t.layout ? ' · ' + pretty(t.layout) : ''}`;
}

export const CAR_COLORS = ['#4c9aff', '#ff8b3d', '#4cc38a', '#c77dff', '#ffd166', '#ff5c8a', '#5ce1e6', '#b0b8c8'];
export const carColor = (i: number) => CAR_COLORS[i % CAR_COLORS.length];

/** Per corner number, the fastest time through it among `cars`. */
export function cornerBests(cars: CarRow[]): Map<number, number> {
  const out = new Map<number, number>();
  for (const c of cars) for (const t of c.best?.corners ?? []) {
    const cur = out.get(t.n);
    if (cur == null || t.ms < cur) out.set(t.n, t.ms);
  }
  return out;
}

/** The `k` corners with the lowest minimum speed (any car), in lap order. */
export function slowestCorners(cars: CarRow[], k = 3): number[] {
  const low = new Map<number, number>();
  for (const c of cars) for (const t of c.best?.corners ?? []) low.set(t.n, Math.min(low.get(t.n) ?? Infinity, t.min_kmh));
  return [...low.entries()].sort((a, b) => a[1] - b[1]).slice(0, k).map(([n]) => n).sort((a, b) => a - b);
}

/** Km driven by `car` here (null when /api/distance has nothing). */
export function carKm(d: Distance | null, t: Where, car: string): Km | null {
  return d?.combos.find((c) => c.game === t.game && c.track === t.track && c.layout === t.layout && c.car === car) ?? null;
}

/** Km driven at the track in all cars. */
export function trackKm(d: Distance | null, t: Where): Km | null {
  return d?.tracks.find((c) => c.game === t.game && c.track === t.track && c.layout === t.layout) ?? null;
}

/** Index of the shown car with the fastest best lap (the delta reference), or -1. */
export function fastestShown(cars: CarRow[], shown: Set<number>): number {
  let best = -1;
  cars.forEach((c, i) => {
    if (!c.best || !shown.has(i)) return;
    if (best < 0 || c.best.lap_ms < cars[best].best!.lap_ms) best = i;
  });
  return best;
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** A link to a track's page, for other pages' track names. */
export function trackLink(t: Where, text = trackName(t)): HTMLAnchorElement {
  return el('a', { href: trackHash(t), class: 'tp-link', title: 'Every car\'s best lap here' }, text);
}

const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' });
const gapText = (ms: number, ref: number) => (ms === ref ? '' : fmtDelta(ms - ref));

export async function showTracks(app: HTMLElement): Promise<void> {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading tracks…'));
  let list: TrackRef[];
  try {
    list = await fetch('/api/tracks').then((r) => (r.ok ? r.json() : Promise.reject(new Error(`HTTP ${r.status}`))));
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load tracks: ${e}`));
    return;
  }
  const dist = await getDistance().catch(() => null);
  const head = pageHead({ title: 'Tracks', sub: 'Every track you drove. Open one to see each car\'s best lap there.' });
  if (!list.length) return void app.replaceChildren(head, el('p', { class: 'muted' }, 'No laps yet.'));
  const t = el('table', { class: 'laps tp-table' },
    el('tr', {}, ...['Track', 'Game', 'Cars', 'Laps', 'Distance', 'Last driven'].map((h) => el('th', {}, h))));
  for (const r of list) {
    const km = trackKm(dist, r);
    t.append(el('tr', {},
      el('td', {}, trackLink(r)),
      el('td', { class: 'muted' }, r.game.toUpperCase()),
      el('td', { class: 'num' }, String(r.cars)),
      el('td', { class: 'num' }, String(r.laps)),
      el('td', { class: 'num' }, km ? kmLine(km) : '—'),
      el('td', { class: 'muted' }, day(r.last_driven))));
  }
  app.replaceChildren(head, el('section', { class: 'combo' }, t));
}

let charts: uPlot[] = [];
let leave: (() => void) | null = null;

export async function showTrack(app: HTMLElement, where: Where): Promise<void> {
  leave?.();
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading track…'));
  const q = new URLSearchParams({ game: where.game, track: where.track, layout: where.layout });
  let d: TrackPage;
  try {
    const r = await fetch(`/api/track?${q}`);
    if (r.status === 404) return void app.replaceChildren(pageHead({ crumbs: [{ label: 'Tracks', href: '#/track' }, { label: trackName(where) }], title: trackName(where) }), el('p', { class: 'muted' }, 'No laps of yours at this track.'));
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    d = await r.json();
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load the track: ${e}`));
    return;
  }
  const dist = await getDistance().catch(() => null);
  const here = location.hash;
  const names = nameCorners(d.corners.map((c) => ({ ...c, name: undefined as string | undefined })), namesFor(d.track, d.layout));
  const label = (n: number) => turnLabel(n, names.find((c) => c.n === n)?.name);
  const cars = d.cars;
  const timed = cars.filter((c) => c.best);
  const fastest = timed.length ? Math.min(...timed.map((c) => c.best!.lap_ms)) : 0;
  const shown = new Set(cars.map((_, i) => i).filter((i) => cars[i].best));
  const picked: { a?: number; b?: number } = {};
  const tkm = trackKm(dist, d);

  const head = pageHead({
    crumbs: [{ label: 'Tracks', href: '#/track' }, { label: trackName(d) }],
    title: trackName(d),
    actions: [incidentsLink(d), starToggle('track', trackKey(d.game, d.track, d.layout), { big: true, track: { game: d.game, track: d.track, layout: d.layout } })],
    sub: [`${d.game.toUpperCase()} · ${(d.track_length_m / 1000).toFixed(2)} km lap · ${cars.length} car${cars.length === 1 ? '' : 's'}`, tkm ? ` · ${kmLine(tkm)} driven` : ''],
  });

  // ---- summary table
  const slow = slowestCorners(cars);
  const bar = el('div', { class: 'pickbar' });
  const renderBar = () => {
    const name = (i?: number) => (i == null ? '–' : pretty(cars[i].car));
    bar.replaceChildren(el('span', {}, 'Compare two cars\' best laps: '), el('span', { class: 'chip a' }, `A ${name(picked.a)}`), el('span', { class: 'chip b' }, `B ${name(picked.b)}`));
    if (picked.a != null && picked.b != null && picked.a !== picked.b) bar.append(el('a', { class: 'button', href: `#/compare/${cars[picked.a].best!.lap_id}/${cars[picked.b].best!.lap_id}` }, 'Compare'));
  };
  renderBar();
  const table = el('table', { class: 'laps tp-table' },
    el('tr', {}, ...['', 'Car', 'Best', 'Gap', 'Ideal', 'Sim', 'Sectors', 'Top speed', slow.length ? `Min speed ${slow.map((n) => `T${n}`).join(' · ')}` : 'Min speed', 'Laps', 'Distance', 'Last driven', 'Compare'].map((h) => el('th', {}, h))));
  cars.forEach((c, i) => {
    const b = c.best;
    const show = el('input', { type: 'checkbox', title: 'Show on the charts and the map' }) as HTMLInputElement;
    show.checked = shown.has(i);
    show.disabled = !b;
    show.onchange = () => { if (show.checked) shown.add(i); else shown.delete(i); drawOverlay(); };
    const pick = (which: 'a' | 'b') => {
      const btn = el('button', { class: `mini ${which}`, title: `Use as lap ${which.toUpperCase()}` }, which.toUpperCase());
      btn.onclick = () => { picked[which] = i; renderBar(); };
      return btn;
    };
    const km = carKm(dist, d, c.car);
    const mins = b ? slow.map((n) => b.corners.find((t) => t.n === n)).map((t) => (t ? Math.round(t.min_kmh) : '—')).join(' · ') : '';
    table.append(el('tr', { class: b ? '' : 'tp-nobest' },
      el('td', {}, el('label', { class: 'tp-show' }, show, el('span', { class: 'tp-swatch', style: `background:${carColor(i)}` }))),
      el('td', {}, pretty(c.car)),
      el('td', { class: 'num' }, b ? el('b', {}, fmtLap(b.lap_ms)) : el('span', { class: 'muted' }, 'no valid lap')),
      el('td', { class: 'num slower' }, b ? gapText(b.lap_ms, fastest) : ''),
      el('td', { class: 'num' }, b?.ideal_ms != null ? fmtLap(b.ideal_ms) : '—'),
      el('td', { class: 'num' }, b?.sim_ms != null ? fmtLap(b.sim_ms) : '—'),
      el('td', { class: 'num muted' }, b && b.sector_ms.length > 1 ? b.sector_ms.map(fmtLap).join(' · ') : '—'),
      el('td', { class: 'num' }, b ? `${Math.round(b.top_kmh)} km/h` : '—'),
      el('td', { class: 'num' }, mins || '—'),
      el('td', { class: 'num' }, `${c.valid_laps} / ${c.laps}`),
      el('td', { class: 'num' }, km ? fmtKm(km.km + km.excluded_km) : '—'),
      el('td', { class: 'muted' }, day(c.last_driven)),
      el('td', {}, b ? pick('a') : '', b ? pick('b') : '')));
  });
  const summary = el('section', { class: 'combo' }, table, bar,
    el('p', { class: 'muted hint' }, 'Best = your fastest valid lap in each car (excluded sessions left out). Min speed = the lowest speed in the track\'s slowest corners.'));

  // ---- overlay: charts + map
  const chartBox = el('div', { class: 'tp-charts' });
  const mapBox = el('div', { class: 'tp-map' });
  const overlay = el('section', { class: 'charts tp-overlay' }, el('h2', {}, 'Best laps overlaid'), el('div', { class: 'tp-overlay-grid' }, chartBox, mapBox));
  const cornerSec = el('section', { class: 'combo' }, el('h2', {}, 'Corners'));

  app.replaceChildren(head, trackRatings(d), summary, trackFocus(d), trackBriefCard(d), trackTrain({ game: d.game, track: d.track, layout: d.layout }), trackMastery(d), overlay, cornerSec, trackConsistencyCard(d));
  if (!timed.length) {
    overlay.replaceChildren(el('p', { class: 'muted' }, 'No valid lap here yet in any car.'));
    cornerSec.remove();
    return;
  }

  const len = d.track_length_m;
  const g = grid(len);
  const laps = new Map<number, Resampled>();
  await Promise.all(cars.map(async (c, i) => {
    if (!c.best) return;
    try { laps.set(i, resample(await lapSamples(c.best.lap_id), len, g)); } catch { /* left out */ }
  }));
  if (location.hash !== here) return;

  let zoom: ((from: number, to: number) => void) | null = null;
  let map: { mark(i: number | null): void; destroy(): void } | null = null;
  const onResize = () => {
    if (location.hash !== here) return leave?.();
    for (const c of charts) c.setSize({ width: chartBox.clientWidth, height: c.height });
  };
  window.addEventListener('resize', onResize);
  leave = () => { window.removeEventListener('resize', onResize); for (const c of charts) c.destroy(); charts = []; map?.destroy(); leave = null; };

  function drawOverlay() {
    for (const c of charts) c.destroy();
    charts = [];
    map?.destroy();
    chartBox.replaceChildren();
    const idx = [...shown].filter((i) => laps.has(i)).sort((a, b) => a - b);
    if (!idx.length) { chartBox.append(el('p', { class: 'muted' }, 'Tick a car to show its best lap.')); return; }
    const ref = fastestShown(cars, new Set(idx));
    const rs = idx.map((i) => laps.get(i)!);
    const labels = idx.map((i) => pretty(cars[i].car));
    const colors = idx.map(carColor);
    const sync = uPlot.sync(`tp-${here}`);
    const mk = (title: string, height: number, data: number[][], fmt: (v: number) => string, yOpts: uPlot.Scale = {}, stepped = false) => {
      const wrap = el('div', { class: 'chart' }, el('div', { class: 'chart-title' }, title));
      chartBox.append(wrap);
      let cardDraw: (() => void) | null = null;
      const u = new uPlot({
        width: chartBox.clientWidth || 800,
        height,
        cursor: { sync: { key: sync.key, setSeries: true }, drag: { x: true, y: false } },
        legend: { show: false },
        scales: { x: { time: false }, y: yOpts },
        axes: [
          { stroke: '#8b93a3', grid: { stroke: '#1d232c' }, values: (_u, v) => v.map((m) => `${(m / 1000).toFixed(m % 1000 ? 1 : 0)} km`) },
          { stroke: '#8b93a3', grid: { stroke: '#1d232c' }, size: 56 },
        ],
        series: [{}, ...colors.map((stroke, k) => ({ label: labels[k], stroke, width: 1.5, points: { show: false }, ...(stepped ? { paths: uPlot.paths.stepped!({ align: 1 }) } : {}) }))],
        hooks: {
          setCursor: [(self) => { cardDraw?.(); const i = self.cursor.idx ?? null; if (i != null || self.cursor.left == null || self.cursor.left < 0) map?.mark(i); }],
          setScale: [(self, key) => {
            if (key !== 'x') return;
            const { min, max } = self.scales.x;
            for (const o of charts) if (o !== self && (o.scales.x.min !== min || o.scales.x.max !== max)) o.setScale('x', { min: min!, max: max! });
          }],
        },
      }, [g, ...data] as uPlot.AlignedData, wrap);
      sync.sub(u);
      charts.push(u);
      cardDraw = attachCard(u, { labels, colors, fmt });
    };
    const pct = (v: number[]) => v.map((x) => x * 100);
    if (ref >= 0 && idx.length > 1) {
      const r0 = laps.get(ref)!;
      mk(`Time to ${pretty(cars[ref].car)} (s) — above zero: behind`, 150, rs.map((r) => delta(r0, r)), (v) => `${v >= 0 ? '+' : '−'}${Math.abs(v).toFixed(2)} s`);
    }
    mk('Speed (km/h)', 220, rs.map((r) => r.speed), (v) => `${Math.round(v)} km/h`);
    mk('Throttle (%)', 110, rs.map((r) => pct(r.gas)), (v) => `${Math.round(v)}%`, { range: [0, 100] });
    mk('Brake (%)', 110, rs.map((r) => pct(r.brake)), (v) => `${Math.round(v)}%`, { range: [0, 100] });
    const gears = rs.flatMap((r) => [Math.min(...r.gear), Math.max(...r.gear)]);
    mk('Gear', 140, rs.map((r) => r.gear), (v) => String(Math.round(v)), { range: [Math.min(...gears) - 0.5, Math.max(...gears) + 0.5] }, true);
    chartBox.append(el('p', { class: 'muted hint' }, 'Drag across any chart to zoom; double-click to reset.'));
    map = drawMap(mapBox, rs, colors, d.corners, len, (i) => {
      for (const c of charts) c.setCursor({ left: i == null ? -10 : c.valToPos(g[i], 'x'), top: 10 }, true);
    });
    zoom = (from, to) => {
      const pad = 80;
      charts[0]?.setScale('x', { min: Math.max(0, from - pad), max: Math.min(len, to + pad) });
      overlay.scrollIntoView({ behavior: 'smooth', block: 'start' });
    };
  }
  drawOverlay();

  // ---- corner table
  const bests = cornerBests(cars);
  const ct = el('table', { class: 'laps tp-table tp-corners' },
    el('tr', {}, el('th', {}, 'Corner'), ...timed.map((c) => el('th', { class: 'num' }, el('span', { class: 'tp-swatch', style: `background:${carColor(cars.indexOf(c))}` }), ' ', pretty(c.car)))));
  for (const corner of d.corners) {
    const tr = el('tr', { class: 'link', title: 'Zoom the charts to this corner' },
      el('td', {}, label(corner.n), corner.dir ? el('span', { class: 'muted' }, ` ${corner.dir === 'L' ? 'left' : 'right'}`) : ''),
      ...timed.map((c) => {
        const t = c.best!.corners.find((x) => x.n === corner.n);
        if (!t) return el('td', { class: 'num muted' }, '—');
        const best = bests.get(corner.n)!;
        return el('td', { class: `num${t.ms === best && timed.length > 1 ? ' tp-fastest' : ''}` },
          `${(t.ms / 1000).toFixed(2)} s`, el('span', { class: 'slower' }, t.ms === best ? '' : ` ${fmtDelta(t.ms - best)}`), el('div', { class: 'muted tp-min' }, `${Math.round(t.min_kmh)} km/h min`));
      }));
    tr.onclick = () => {
      const s = (corner.end >= corner.start ? corner.start : corner.start - 1) * len;
      const e = (corner.end === corner.start ? corner.apex : corner.end) * len;
      zoom?.(Math.max(0, s - (corner.end === corner.start ? 60 : 0)), e + (corner.end === corner.start ? 60 : 0));
    };
    ct.append(tr);
  }
  const src = d.corner_source === 'ai' ? 'the game\'s AI line' : d.corner_source === 'driven' ? 'the line driven on your laps' : 'your fastest lap\'s speed';
  cornerSec.append(d.corners.length ? ct : el('p', { class: 'muted' }, 'No corner list for this track yet.'),
    el('p', { class: 'muted hint' }, `Time from just before each corner to just after it, and the lowest speed in it; fastest in green. Corners from ${src}.`));
}

/** The track map: each shown car's line in its colour, turn numbers, a marker per car following the cursor. */
function drawMap(host: HTMLElement, lines: Resampled[], colors: string[], corners: TrackCornerDef[], len: number, onHover: (i: number | null) => void) {
  const canvas = document.createElement('canvas');
  canvas.className = 'trackmap';
  host.replaceChildren(canvas);
  const ctx = canvas.getContext('2d')!;
  // AC's world is left-handed: x right, +z down the screen.
  const xs = lines.flatMap((l) => l.x), zs = lines.flatMap((l) => l.z);
  let minX = Infinity, maxX = -Infinity, minZ = Infinity, maxZ = -Infinity;
  for (const v of xs) { if (v < minX) minX = v; if (v > maxX) maxX = v; }
  for (const v of zs) { if (v < minZ) minZ = v; if (v > maxZ) maxZ = v; }
  let scale = 1, ox = 0, oy = 0, marker: number | null = null;
  const P = (x: number, z: number): [number, number] => [ox + (x - minX) * scale, oy + (z - minZ) * scale];
  const step = lines[0].d.length > 1 ? lines[0].d[1] - lines[0].d[0] : 2;
  function render() {
    const dpr = window.devicePixelRatio || 1;
    const w = host.clientWidth || 400;
    const h = Math.max(240, Math.min(480, w * 0.85));
    canvas.style.width = `${w}px`;
    canvas.style.height = `${h}px`;
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    const pad = 22;
    scale = Math.min((w - 2 * pad) / (maxX - minX || 1), (h - 2 * pad) / (maxZ - minZ || 1));
    ox = (w - (maxX - minX) * scale) / 2;
    oy = (h - (maxZ - minZ) * scale) / 2;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    const path = (l: Resampled) => { ctx.beginPath(); l.x.forEach((x, i) => { const [px, py] = P(x, l.z[i]); if (i) ctx.lineTo(px, py); else ctx.moveTo(px, py); }); };
    ctx.strokeStyle = '#232a35';
    ctx.lineWidth = 12;
    path(lines[0]);
    ctx.stroke();
    ctx.lineWidth = 1.6;
    lines.forEach((l, k) => { ctx.strokeStyle = colors[k]; ctx.globalAlpha = 0.9; path(l); ctx.stroke(); });
    ctx.globalAlpha = 1;
    const [sx, sy] = P(lines[0].x[0], lines[0].z[0]);
    ctx.fillStyle = '#e6e9ef';
    ctx.fillRect(sx - 3, sy - 3, 6, 6);
    // Turn numbers, set off the line towards the outside of the drawing's centre.
    ctx.font = '600 11px system-ui, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    const [cx, cy] = P((minX + maxX) / 2, (minZ + maxZ) / 2);
    for (const c of corners) {
      const i = Math.min(lines[0].x.length - 1, Math.max(0, Math.round((c.apex * len) / step)));
      const [px, py] = P(lines[0].x[i], lines[0].z[i]);
      const dx = px - cx, dy = py - cy, n = Math.hypot(dx, dy) || 1;
      const [lx, ly] = [px + (dx / n) * 14, py + (dy / n) * 14];
      ctx.fillStyle = 'rgba(14,17,22,0.8)';
      ctx.beginPath();
      ctx.arc(lx, ly, 8, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = '#c9d1dd';
      ctx.fillText(String(c.n), lx, ly);
    }
    if (marker != null) lines.forEach((l, k) => {
      const i = Math.min(marker!, l.x.length - 1);
      const [px, py] = P(l.x[i], l.z[i]);
      ctx.fillStyle = colors[k];
      ctx.strokeStyle = '#0e1116';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.arc(px, py, 5, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    });
  }
  canvas.addEventListener('mousemove', (e) => {
    const r = canvas.getBoundingClientRect();
    const mx = e.clientX - r.left, my = e.clientY - r.top;
    let best = -1, bd = Infinity;
    const l = lines[0];
    for (let i = 0; i < l.x.length; i += 2) {
      const [px, py] = P(l.x[i], l.z[i]);
      const dd = (px - mx) ** 2 + (py - my) ** 2;
      if (dd < bd) { bd = dd; best = i; }
    }
    onHover(bd < 30 ** 2 ? best : null);
  });
  canvas.addEventListener('mouseleave', () => onHover(null));
  const onResize = () => render();
  window.addEventListener('resize', onResize);
  render();
  return {
    mark(i: number | null) { if (i === marker) return; marker = i; render(); },
    destroy() { window.removeEventListener('resize', onResize); canvas.remove(); },
  };
}
