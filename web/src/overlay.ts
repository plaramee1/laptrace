// Streaming overlay for OBS (#240). The overlay itself is /overlay.html
// (overlayhud.ts): a transparent page for an OBS browser source. This module
// holds its URL config, the small state helpers it needs, and the #/overlay
// page that builds the URL with a live preview.

import { pageHead } from './pagehead';
import './overlay.css';

export const WIDGETS = ['speed', 'gear', 'rpm', 'inputs', 'delta', 'times', 'sectors', 'map'] as const;
export type Widget = (typeof WIDGETS)[number];

export const PRESETS: Record<string, { label: string; widgets: Widget[] }> = {
  full: { label: 'Full', widgets: [...WIDGETS] },
  minimal: { label: 'Minimal', widgets: ['speed', 'gear', 'rpm', 'delta'] },
  timing: { label: 'Timing', widgets: ['delta', 'times', 'sectors', 'map'] },
  inputs: { label: 'Inputs', widgets: ['speed', 'gear', 'rpm', 'inputs'] },
};

export const POSITIONS = { bl: 'bottom left', bc: 'bottom centre', br: 'bottom right', tl: 'top left', tr: 'top right' } as const;
export type Pos = keyof typeof POSITIONS;

export interface OverlayConfig {
  preset: string;
  widgets: Widget[];
  pos: Pos;
  scale: number;
  /** Panel background opacity, 0 = no panel at all. */
  bg: number;
  /** Most redraws per second. */
  hz: number;
  units: 'kmh' | 'mph';
  /** Seconds of throttle/brake history in the inputs trace. */
  trace: number;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const num = (s: string | null, d: number, lo: number, hi: number) => {
  const v = s == null || s === '' ? NaN : Number(s);
  return Number.isFinite(v) ? clamp(v, lo, hi) : d;
};
const list = (s: string | null): Widget[] =>
  (s ?? '').split(',').map((w) => w.trim()).filter((w): w is Widget => (WIDGETS as readonly string[]).includes(w));

/** Reads the overlay config from a query string: preset, show, hide, pos, scale, bg, hz, units, trace. */
export function parseConfig(query: string): OverlayConfig {
  const q = new URLSearchParams(query.startsWith('?') ? query.slice(1) : query);
  const preset = q.get('preset') && PRESETS[q.get('preset')!] ? q.get('preset')! : 'full';
  let widgets = q.has('show') ? list(q.get('show')) : [...PRESETS[preset].widgets];
  const hide = new Set(list(q.get('hide')));
  widgets = WIDGETS.filter((w) => widgets.includes(w) && !hide.has(w));
  const pos = (q.get('pos') ?? 'bl') as Pos;
  return {
    preset,
    widgets,
    pos: pos in POSITIONS ? pos : 'bl',
    scale: num(q.get('scale'), 1, 0.5, 3),
    bg: num(q.get('bg'), 0.55, 0, 1),
    hz: Math.round(num(q.get('hz'), 30, 5, 60)),
    units: q.get('units') === 'mph' ? 'mph' : 'kmh',
    trace: num(q.get('trace'), 6, 2, 20),
  };
}

/** The shortest query string that gives `c` back from parseConfig. */
export function configQuery(c: OverlayConfig): string {
  const q = new URLSearchParams();
  const d = parseConfig('');
  const preset = PRESETS[c.preset] ? c.preset : 'full';
  if (preset !== 'full') q.set('preset', preset);
  const base = PRESETS[preset].widgets;
  if (c.widgets.join() !== base.join()) {
    const hide = base.filter((w) => !c.widgets.includes(w));
    if (c.widgets.every((w) => base.includes(w))) q.set('hide', hide.join(','));
    else q.set('show', c.widgets.join(','));
  }
  if (c.pos !== d.pos) q.set('pos', c.pos);
  if (c.scale !== d.scale) q.set('scale', String(c.scale));
  if (c.bg !== d.bg) q.set('bg', String(c.bg));
  if (c.hz !== d.hz) q.set('hz', String(c.hz));
  if (c.units !== d.units) q.set('units', c.units);
  if (c.trace !== d.trace) q.set('trace', String(c.trace));
  const s = q.toString();
  return s ? `?${s}` : '';
}

export const speedIn = (kmh: number, units: OverlayConfig['units']) => (units === 'mph' ? kmh / 1.609344 : kmh);

/** Lit segments and their colours for an RPM bar of `n` segments. */
export function rpmSegments(rpm: number, maxRpm: number, n: number): { lit: number; shift: boolean; colour: (i: number) => 'g' | 'y' | 'r' } {
  const frac = clamp(rpm / (maxRpm > 0 ? maxRpm : 8000), 0, 1);
  return {
    lit: Math.round(frac * n),
    shift: frac >= 0.95,
    colour: (i) => (i < n * 0.6 ? 'g' : i < n * 0.85 ? 'y' : 'r'),
  };
}

/** Throttle and brake history for the inputs trace: a fixed-size ring, newest last. */
export class InputTrace {
  readonly gas: Float32Array;
  readonly brake: Float32Array;
  private head = 0;
  private filled = 0;
  constructor(readonly size: number) {
    this.gas = new Float32Array(size);
    this.brake = new Float32Array(size);
  }
  push(gas: number, brake: number) {
    this.gas[this.head] = clamp(gas, 0, 1);
    this.brake[this.head] = clamp(brake, 0, 1);
    this.head = (this.head + 1) % this.size;
    this.filled = Math.min(this.size, this.filled + 1);
  }
  get length() { return this.filled; }
  /** Sample `i` counted from the oldest kept one. */
  at(i: number): [number, number] {
    const k = (this.head - this.filled + i + this.size) % this.size;
    return [this.gas[k], this.brake[k]];
  }
}

export interface SectorState {
  /** This lap's sector times so far (ms), by sector. */
  current: number[];
  /** The last full lap's sector times. */
  last: number[];
  /** Best time per sector this session. */
  best: number[];
}

/** Session sector splits, built from the game's sector index and last-sector time
 *  (AC and ACC publish both; EVO publishes neither, so the widget hides there). */
export class SectorTracker {
  state: SectorState = { current: [], last: [], best: [] };
  private index = -1;
  private laps = -1;
  /** Sectors seen so far (highest index + 1), for games whose static page gives no count. */
  seen = 0;

  feed(sectorIndex: number, lastSectorMs: number, completedLaps: number, status: number) {
    if (status !== 2) return;
    this.seen = Math.max(this.seen, sectorIndex + 1);
    if (this.index < 0) {
      this.index = sectorIndex;
      this.laps = completedLaps;
      return;
    }
    if (sectorIndex !== this.index) {
      const done = this.index;
      if (lastSectorMs > 0) {
        this.state.current[done] = lastSectorMs;
        const b = this.state.best[done];
        if (!b || lastSectorMs < b) this.state.best[done] = lastSectorMs;
      }
      this.index = sectorIndex;
    }
    if (completedLaps !== this.laps) {
      if (completedLaps > this.laps && this.state.current.length) this.state.last = this.state.current;
      this.state.current = [];
      this.laps = completedLaps;
    }
  }
  get sector() { return this.index; }
}

/** Fits points into a w×h box with `pad` margin; AC world x right, +z down. */
export function fitTrack(pts: Array<[number, number]>, w: number, h: number, pad: number) {
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  for (const [x, y] of pts) { minX = Math.min(minX, x); maxX = Math.max(maxX, x); minY = Math.min(minY, y); maxY = Math.max(maxY, y); }
  if (!pts.length) { minX = maxX = minY = maxY = 0; }
  const k = Math.min((w - 2 * pad) / (maxX - minX || 1), (h - 2 * pad) / (maxY - minY || 1));
  const ox = (w - (maxX - minX) * k) / 2, oy = (h - (maxY - minY) * k) / 2;
  return (x: number, y: number): [number, number] => [ox + (x - minX) * k, oy + (y - minY) * k];
}

// ---- #/overlay: build the URL, with a live preview -------------------------

export function showOverlayBuilder(app: HTMLElement): void {
  let cfg = parseConfig(location.hash.split('?')[1] ?? '');
  app.replaceChildren(pageHead({
    title: 'Stream overlay',
    sub: 'A transparent HUD for an OBS browser source. Pick what to show, then copy the URL into OBS (Sources ▸ Browser, 1920 × 1080).',
  }));
  const wrap = document.createElement('div');
  wrap.className = 'ovb';
  wrap.innerHTML = `
    <div class="ovb-form">
      <div class="ovb-row"><span class="ovb-lbl">Preset</span><div class="ovb-presets"></div></div>
      <div class="ovb-row"><span class="ovb-lbl">Show</span><div class="ovb-widgets"></div></div>
      <div class="ovb-row"><span class="ovb-lbl">Position</span><select class="ovb-pos">${Object.entries(POSITIONS).map(([k, v]) => `<option value="${k}">${v}</option>`).join('')}</select></div>
      <div class="ovb-row"><span class="ovb-lbl">Size</span><input class="ovb-scale" type="range" min="0.5" max="3" step="0.1"><span class="ovb-val ovb-scale-v"></span></div>
      <div class="ovb-row"><span class="ovb-lbl">Background</span><input class="ovb-bg" type="range" min="0" max="1" step="0.05"><span class="ovb-val ovb-bg-v"></span></div>
      <div class="ovb-row"><span class="ovb-lbl">Speed in</span><select class="ovb-units"><option value="kmh">km/h</option><option value="mph">mph</option></select></div>
      <div class="ovb-row"><span class="ovb-lbl">Updates</span><select class="ovb-hz"><option value="60">60 / s</option><option value="30">30 / s</option><option value="15">15 / s (lightest)</option></select></div>
      <div class="ovb-row ovb-url"><input class="ovb-link" readonly><button class="btn sm ovb-copy">Copy</button><a class="btn ghost sm ovb-open" target="_blank">Open</a></div>
    </div>
    <div class="ovb-preview"><iframe class="ovb-frame" title="Overlay preview"></iframe></div>`;
  app.append(wrap);
  const q = <T extends Element>(s: string) => wrap.querySelector<T>(s)!;
  const presets = q<HTMLElement>('.ovb-presets');
  const widgets = q<HTMLElement>('.ovb-widgets');
  const frame = q<HTMLIFrameElement>('.ovb-frame');
  let lastSrc = '';
  // The preview frame is a real 1920×1080 page, scaled to fit like OBS would.
  const box = q<HTMLElement>('.ovb-preview');
  const fit = () => box.style.setProperty('--ovb-k', String(box.clientWidth / 1920));
  if (typeof ResizeObserver !== 'undefined') new ResizeObserver(fit).observe(box);
  fit();

  function sync() {
    presets.replaceChildren(...Object.entries(PRESETS).map(([k, p]) => {
      const b = document.createElement('button');
      b.className = 'btn sm ' + (k === cfg.preset ? '' : 'ghost');
      b.textContent = p.label;
      b.onclick = () => { cfg = { ...cfg, preset: k, widgets: [...p.widgets] }; sync(); };
      return b;
    }));
    widgets.replaceChildren(...WIDGETS.map((w) => {
      const l = document.createElement('label');
      l.className = 'ovb-chk';
      const c = document.createElement('input');
      c.type = 'checkbox';
      c.checked = cfg.widgets.includes(w);
      c.onchange = () => { cfg = { ...cfg, widgets: WIDGETS.filter((x) => (x === w ? c.checked : cfg.widgets.includes(x))) }; sync(); };
      l.append(c, w === 'rpm' ? 'RPM' : w[0].toUpperCase() + w.slice(1));
      return l;
    }));
    q<HTMLSelectElement>('.ovb-pos').value = cfg.pos;
    q<HTMLInputElement>('.ovb-scale').value = String(cfg.scale);
    q<HTMLElement>('.ovb-scale-v').textContent = `${cfg.scale.toFixed(1)}×`;
    q<HTMLInputElement>('.ovb-bg').value = String(cfg.bg);
    q<HTMLElement>('.ovb-bg-v').textContent = `${Math.round(cfg.bg * 100)}%`;
    q<HTMLSelectElement>('.ovb-units').value = cfg.units;
    q<HTMLSelectElement>('.ovb-hz').value = String(cfg.hz);
    const qs = configQuery(cfg);
    const url = `${location.origin}/overlay.html${qs}`;
    q<HTMLInputElement>('.ovb-link').value = url;
    q<HTMLAnchorElement>('.ovb-open').href = url;
    history.replaceState(null, '', `#/overlay${qs}`);
    const src = `/overlay.html${qs}${qs ? '&' : '?'}preview=1`;
    if (src !== lastSrc) { frame.src = src; lastSrc = src; }
  }
  q<HTMLSelectElement>('.ovb-pos').onchange = (e) => { cfg = { ...cfg, pos: (e.target as HTMLSelectElement).value as Pos }; sync(); };
  q<HTMLInputElement>('.ovb-scale').onchange = (e) => { cfg = { ...cfg, scale: Number((e.target as HTMLInputElement).value) }; sync(); };
  q<HTMLInputElement>('.ovb-bg').onchange = (e) => { cfg = { ...cfg, bg: Number((e.target as HTMLInputElement).value) }; sync(); };
  q<HTMLSelectElement>('.ovb-units').onchange = (e) => { cfg = { ...cfg, units: (e.target as HTMLSelectElement).value as OverlayConfig['units'] }; sync(); };
  q<HTMLSelectElement>('.ovb-hz').onchange = (e) => { cfg = { ...cfg, hz: Number((e.target as HTMLSelectElement).value) }; sync(); };
  q<HTMLButtonElement>('.ovb-copy').onclick = () => {
    const i = q<HTMLInputElement>('.ovb-link');
    i.select();
    void navigator.clipboard?.writeText(i.value);
  };
  sync();
}
