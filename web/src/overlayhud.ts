// Entry of /overlay.html (#240): the transparent HUD for an OBS browser source.
// One websocket (/ws/live), plain DOM + two small canvases, no chart library.
// Redraws at most `hz` times a second and only writes text that changed.

import './theme.css';
import { fmtDelta, fmtLap, lapSamples } from './api';
import { InputTrace, SectorTracker, fitTrack, parseConfig, rpmSegments, speedIn, type Widget } from './overlay';
import './overlay.css';

interface Live {
  game: string | null;
  connected: boolean;
  gear: string | null;
  physics: { speed_kmh: number; rpm: number; gas: number; brake: number } | null;
  graphics: {
    coords: [number, number, number]; status: number; current_ms: number; last_ms: number; best_ms: number;
    completed_laps: number; sector_index: number; last_sector_ms: number; position: number;
  } | null;
  statics: { max_rpm: number; sector_count: number } | null;
  delta_ms: number | null;
  ref_lap_ms: number | null;
  ref_lap_id: number | null;
  predicted_ms: number | null;
  cars: { player: number; session_type: number; cars: Array<{ index: number; x: number; z: number; race_position: number; in_pitlane: boolean }> } | null;
}

const SEGMENTS = 20;
const cfg = parseConfig(location.search);
const on = (w: Widget) => cfg.widgets.includes(w);
const preview = new URLSearchParams(location.search).has('preview');

document.documentElement.classList.add('ov-page');
document.body.classList.add('ov-page');
if (preview) document.body.classList.add('ov-preview');

const root = document.getElementById('ov')!;
root.className = `ov ov-${cfg.pos}`;
root.style.setProperty('--ov-scale', String(cfg.scale));
root.style.setProperty('--ov-bg', String(cfg.bg));

root.innerHTML = `
  <div class="ov-panel">
    ${on('rpm') ? `<div class="ov-rpm">${'<i></i>'.repeat(SEGMENTS)}</div>` : ''}
    <div class="ov-main">
      ${on('gear') ? '<div class="ov-gear" data-k="gear">–</div>' : ''}
      ${on('speed') ? `<div class="ov-speed"><b data-k="speed">–</b><span>${cfg.units === 'mph' ? 'mph' : 'km/h'}</span></div>` : ''}
      ${on('delta') ? '<div class="ov-delta"><b data-k="delta">–</b><span data-k="pred"></span></div>' : ''}
    </div>
    ${on('inputs') ? '<canvas class="ov-inputs"></canvas>' : ''}
    ${on('times') ? `<div class="ov-times">
      <div><span>Lap</span><b data-k="cur">–</b></div>
      <div><span>Last</span><b data-k="last">–</b></div>
      <div><span>Best</span><b data-k="best">–</b></div>
      <div><span data-k="poslbl">Laps</span><b data-k="laps">–</b></div></div>` : ''}
    ${on('sectors') ? '<div class="ov-sectors" data-k="sectors"></div>' : ''}
    ${on('map') ? '<canvas class="ov-map"></canvas>' : ''}
    <div class="ov-status" data-k="status"></div>
  </div>`;

// ---- text cells: only touch the DOM when a value changes ----
const cells = new Map<string, HTMLElement>();
root.querySelectorAll<HTMLElement>('[data-k]').forEach((e) => cells.set(e.dataset.k!, e));
const shown = new Map<string, string>();
function put(k: string, v: string, cls?: string) {
  const e = cells.get(k);
  if (!e) return;
  if (shown.get(k) !== v) { e.textContent = v; shown.set(k, v); }
  if (cls !== undefined && e.className !== cls) e.className = cls;
}

const segs = [...root.querySelectorAll<HTMLElement>('.ov-rpm i')];
const rpmBar = root.querySelector<HTMLElement>('.ov-rpm');
const segState: string[] = [];

// ---- inputs trace ----
const inputsCanvas = root.querySelector<HTMLCanvasElement>('.ov-inputs');
// The server pushes /ws/live every 33 ms; the trace keeps every message.
const trace = new InputTrace(Math.round(cfg.trace * 30));

function sizeCanvas(c: HTMLCanvasElement) {
  const dpr = window.devicePixelRatio || 1;
  const w = c.clientWidth, h = c.clientHeight;
  if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
    c.width = Math.round(w * dpr);
    c.height = Math.round(h * dpr);
  }
  const ctx = c.getContext('2d')!;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { ctx, w, h };
}

function drawInputs() {
  if (!inputsCanvas) return;
  const { ctx, w, h } = sizeCanvas(inputsCanvas);
  ctx.clearRect(0, 0, w, h);
  const n = trace.length;
  if (n < 2) return;
  const dx = w / (trace.size - 1);
  const x0 = w - (n - 1) * dx;
  ctx.lineWidth = 2;
  ctx.lineJoin = 'round';
  for (const [k, colour] of [[0, '#3ecf7a'], [1, '#ff4d4d']] as const) {
    ctx.strokeStyle = colour;
    ctx.beginPath();
    for (let i = 0; i < n; i++) {
      const v = trace.at(i)[k];
      const x = x0 + i * dx, y = 2 + (h - 4) * (1 - v);
      if (i) ctx.lineTo(x, y); else ctx.moveTo(x, y);
    }
    ctx.stroke();
  }
}

// ---- map: outline from the PB lap (else the driven path), drawn once to an offscreen canvas ----
const mapCanvas = root.querySelector<HTMLCanvasElement>('.ov-map');
let outline: Array<[number, number]> = [];
let outlineId: number | null = null;
let loading = false;
const path: Array<[number, number]> = [];
let bake: { key: string; img: HTMLCanvasElement; P: (x: number, y: number) => [number, number] } | null = null;

async function loadOutline(id: number) {
  loading = true;
  try {
    const s = await lapSamples(id);
    outline = s.x.map((x, i) => [x, s.z[i]] as [number, number]).filter((_, i) => i % 3 === 0);
    outlineId = id;
    bake = null;
  } catch { /* keep the driven path */ }
  loading = false;
}

function drawMap(s: Live) {
  if (!mapCanvas) return;
  if (s.ref_lap_id != null && s.ref_lap_id !== outlineId && !loading) void loadOutline(s.ref_lap_id);
  const g = s.graphics;
  const cars = s.cars?.cars ?? [];
  const mine = cars.find((c) => c.index === s.cars!.player);
  const me: [number, number] | null = mine ? [mine.x, mine.z] : g && g.status === 2 ? [g.coords[0], g.coords[2]] : null;
  if (me && outlineId == null) {
    const last = path[path.length - 1];
    if (!last || Math.hypot(me[0] - last[0], me[1] - last[1]) > 5) { path.push(me); if (path.length % 20 === 0) bake = null; }
  }
  const { ctx, w, h } = sizeCanvas(mapCanvas);
  const line = outline.length ? outline : path;
  const key = `${w}x${h}:${outlineId}:${line.length}`;
  if (!bake || bake.key !== key) {
    const img = document.createElement('canvas');
    const dpr = window.devicePixelRatio || 1;
    img.width = Math.round(w * dpr); img.height = Math.round(h * dpr);
    const P = fitTrack(line.length > 1 ? line : me ? [me] : [], w, h, 10);
    const c = img.getContext('2d')!;
    c.setTransform(dpr, 0, 0, dpr, 0, 0);
    if (line.length > 1) {
      c.strokeStyle = 'rgba(255,255,255,0.85)'; c.lineWidth = 5; c.lineJoin = c.lineCap = 'round';
      c.beginPath();
      line.forEach(([x, y], i) => { const [px, py] = P(x, y); if (i) c.lineTo(px, py); else c.moveTo(px, py); });
      c.stroke();
      c.strokeStyle = '#1a2029'; c.lineWidth = 3; c.stroke();
    }
    bake = { key, img, P };
  }
  ctx.clearRect(0, 0, w, h);
  ctx.drawImage(bake.img, 0, 0, w, h);
  if (line.length < 2) return;
  for (const c of cars) {
    if (c.index === s.cars!.player) continue;
    const [px, py] = bake.P(c.x, c.z);
    ctx.fillStyle = c.in_pitlane ? '#5d6574' : '#e8ebf1';
    ctx.beginPath(); ctx.arc(px, py, 3.5, 0, Math.PI * 2); ctx.fill();
  }
  if (me) {
    const [px, py] = bake.P(me[0], me[1]);
    ctx.fillStyle = '#4c9aff'; ctx.strokeStyle = '#fff'; ctx.lineWidth = 1.5;
    ctx.beginPath(); ctx.arc(px, py, 5, 0, Math.PI * 2); ctx.fill(); ctx.stroke();
  }
}

// ---- sectors ----
const sectors = new SectorTracker();
const sectorBox = cells.get('sectors');
let sectorKey = '';
function drawSectors(s: Live) {
  if (!sectorBox || !s.graphics) return;
  const count = s.statics?.sector_count ?? 0;
  const n = s.game === 'evo' ? 0 : count > 1 ? count : sectors.seen;
  sectorBox.hidden = n < 2;
  if (n < 2) return;
  const st = sectors.state;
  const parts: string[] = [];
  for (let i = 0; i < n; i++) {
    const cur = st.current[i];
    const t = cur ?? (i > sectors.sector ? st.last[i] : undefined);
    const fresh = cur != null;
    const cls = !t ? 'none' : fresh && t === st.best[i] ? 'best' : fresh && st.last[i] && t < st.last[i] ? 'gain' : fresh ? 'cur' : 'old';
    parts.push(`${i === sectors.sector ? 'on ' : ''}${cls}|${t ? (t / 1000).toFixed(3) : '–'}`);
  }
  const key = parts.join(',');
  if (key === sectorKey) return;
  sectorKey = key;
  sectorBox.replaceChildren(...parts.map((p, i) => {
    const [cls, v] = p.split('|');
    const d = document.createElement('div');
    d.className = 'ov-sec ' + cls;
    d.innerHTML = `<span>S${i + 1}</span><b></b>`;
    d.querySelector('b')!.textContent = v;
    return d;
  }));
}

// ---- render loop ----
let latest: Live | null = null;
let dirty = false;

function render(s: Live) {
  const p = s.physics, g = s.graphics;
  put('status', s.connected ? '' : preview ? (s.game ? 'no telemetry — is the game running?' : 'waiting for the game…') : '');
  root.classList.toggle('ov-idle', !s.connected || !p || !g);
  if (!p || !g) return;
  const live = g.status === 2;
  put('gear', s.gear ?? '–');
  put('speed', speedIn(p.speed_kmh, cfg.units).toFixed(0));
  if (segs.length) {
    const r = rpmSegments(p.rpm, s.statics?.max_rpm ?? 0, SEGMENTS);
    segs.forEach((e, i) => {
      const c = i < r.lit ? r.colour(i) : '';
      if (segState[i] !== c) { e.className = c; segState[i] = c; }
    });
    rpmBar!.classList.toggle('shift', r.shift);
  }
  if (s.delta_ms != null && live) {
    put('delta', fmtDelta(s.delta_ms), s.delta_ms > 0 ? 'slower' : 'faster');
    put('pred', s.predicted_ms ? fmtLap(s.predicted_ms) : '');
  } else {
    put('delta', s.ref_lap_ms ? '–' : 'no PB', 'muted');
    put('pred', '');
  }
  put('cur', live ? fmtLap(g.current_ms) : '–');
  put('last', g.last_ms > 0 ? fmtLap(g.last_ms) : '–');
  const best = s.ref_lap_ms ?? (g.best_ms > 0 ? g.best_ms : null);
  put('best', best ? fmtLap(best) : '–');
  const me = s.cars?.cars.find((c) => c.index === s.cars!.player);
  const pos = s.cars?.session_type === 3 && me && me.race_position > 0 ? me.race_position : g.position > 0 && s.cars ? g.position : 0;
  put('poslbl', pos ? 'Pos' : 'Laps');
  put('laps', pos ? `P${pos}` : String(g.completed_laps));
  drawSectors(s);
  drawInputs();
  drawMap(s);
}

function onLive(s: Live) {
  latest = s;
  if (s.physics && s.graphics) {
    trace.push(s.physics.gas, s.physics.brake);
    sectors.feed(s.graphics.sector_index, s.graphics.last_sector_ms, s.graphics.completed_laps, s.graphics.status);
  }
  dirty = true;
}

const every = 1000 / cfg.hz;
let lastDraw = 0;
function frame(t: number) {
  if (dirty && latest && t - lastDraw >= every - 2) {
    dirty = false;
    lastDraw = t;
    render(latest);
  }
  requestAnimationFrame(frame);
}
requestAnimationFrame(frame);

function connect() {
  const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/live`);
  ws.onmessage = (e) => onLive(JSON.parse(e.data) as Live);
  ws.onclose = () => {
    root.classList.add('ov-idle');
    put('status', preview ? 'server unreachable — retrying' : '');
    setTimeout(connect, 1000);
  };
}
connect();
