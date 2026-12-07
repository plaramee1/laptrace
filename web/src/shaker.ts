// The Shakers page (#/shaker, Car › Shakers; #32): the audio outputs the bass
// shakers play through, each shaker (where it is wired, where it sits, its gain,
// filters, polarity and which effects it plays), the effect tuning (per car
// profile, #73), and a Test area that plays through the real outputs: an
// identify sweep per shaker, each effect once, and a simulated lap, with a live
// meter per shaker. Everything saves as you change it and applies at once.
// Settings keeps only the on/off switch and a link here.
import './shaker.css';
import { pageHead } from './pagehead';

export type EffectId = 'engine' | 'gear' | 'road' | 'kerbs' | 'slip' | 'lockup' | 'abs' | 'tc' | 'impact';
export type Position = 'pedals' | 'seat' | 'seat_back' | 'fl' | 'fr' | 'rl' | 'rr' | 'all';

export interface Effect { id: EffectId; on: boolean; gain: number; freq: number }
export interface Output { name: string; device: string; channels: number }
export interface Override { on: boolean; gain: number }
export interface Shaker {
  name: string;
  output: number;
  channel: number;
  position: Position;
  gain: number;
  /** High-pass, Hz (0 = off). */
  low_cut: number;
  /** Low-pass, Hz (0 = off). */
  high_cut: number;
  invert: boolean;
  effects: Partial<Record<EffectId, Override>>;
}
export interface ShakerConfig {
  version?: number;
  enabled: boolean;
  muted: boolean;
  master: number;
  outputs: Output[];
  shakers: Shaker[];
  effects: Effect[];
}
export interface Preset { name: string; channels: number; shakers: Shaker[] }
export interface OutputStatus { open: boolean; device: string | null; error: string | null }
export type TestKind = { effect: EffectId } | { shaker: number } | 'lap' | 'stop';
export interface ShakerStatus {
  state: 'off' | 'idle' | 'playing' | 'error';
  error: string | null;
  device: string | null;
  outputs?: OutputStatus[];
  /** Level per shaker, 0–1. */
  levels: number[];
  effects: Partial<Record<EffectId, number>>;
  driving: boolean;
  /** The live car (`game|car`) and the profile playing for it (#73). */
  car?: string | null;
  profile?: string | null;
  test?: TestKind | null;
  test_at?: number | null;
  test_len?: number | null;
  test_what?: string | null;
}
export interface ProfileInfo { key: string; game: string; car: string }
export interface Sink { name: string; description: string; channels: number }

export const EFFECTS: Record<EffectId, { name: string; hint: string }> = {
  engine: { name: 'Engine', hint: 'Tone rising with rpm, stronger on throttle' },
  gear: { name: 'Gear shift', hint: 'Short kick when a gear goes in' },
  road: { name: 'Road bumps', hint: 'Suspension movement at each wheel' },
  kerbs: { name: 'Kerbs', hint: 'Fast suspension buzz on one side of the car' },
  slip: { name: 'Wheel slip', hint: 'Wheels sliding or spinning, off the brakes' },
  lockup: { name: 'Lock-up', hint: 'Wheels sliding under braking' },
  abs: { name: 'ABS', hint: 'Pulses while ABS works' },
  tc: { name: 'Traction control', hint: 'Pulses while TC cuts in' },
  impact: { name: 'Impacts', hint: 'Sudden jolts: contact, hitting a wall' },
};
export const EFFECT_IDS = Object.keys(EFFECTS) as EffectId[];

export const POSITIONS: Array<[Position, string]> = [
  ['pedals', 'Pedals (front axle)'],
  ['seat', 'Seat (rear axle)'],
  ['seat_back', 'Seat back (rear axle)'],
  ['fl', 'Front left corner'],
  ['fr', 'Front right corner'],
  ['rl', 'Rear left corner'],
  ['rr', 'Rear right corner'],
  ['all', 'Everything (all four corners)'],
];

export const MAX_OUTPUTS = 8;
export const MAX_SHAKERS = 16;
export const MAX_CHANNELS = 8;

/** "Left", "Right" for stereo; surround names beyond that. */
export function channelName(i: number, n: number): string {
  if (n === 1) return 'Mono';
  if (n <= 2) return i === 0 ? 'Left' : 'Right';
  return ['Front left', 'Front right', 'Rear left', 'Rear right', 'Centre', 'Sub', 'Side left', 'Side right'][i] ?? `Channel ${i + 1}`;
}

/** Meter width in %, on a loose dB-like curve so quiet effects still show. */
export function meterPct(level: number): number {
  if (!(level > 0)) return 0;
  return Math.round(Math.min(1, Math.sqrt(level)) * 100);
}

// ---------------------------------------------------------------- layout edits (pure)

const clone = (c: ShakerConfig): ShakerConfig => structuredClone(c);

export function newShaker(name: string, output: number, channel: number, position: Position): Shaker {
  return { name, output, channel, position, gain: 100, low_cut: 0, high_cut: 0, invert: false, effects: {} };
}

/** A saved config with every field present (older or partial JSON). */
export function withDefaults(c: Partial<ShakerConfig>): ShakerConfig {
  return {
    enabled: !!c.enabled,
    muted: !!c.muted,
    master: c.master ?? 35,
    outputs: (c.outputs ?? []).map((o) => ({ name: o.name ?? '', device: o.device ?? '', channels: o.channels ?? 2 })),
    shakers: (c.shakers ?? []).map((s) => ({ ...newShaker(s.name ?? '', s.output ?? 0, s.channel ?? 0, s.position ?? 'all'), ...s, effects: { ...(s.effects ?? {}) } })),
    effects: (c.effects ?? []).map((e) => ({ ...e })),
    ...(c.version != null ? { version: c.version } : {}),
  };
}

export function addOutput(c: ShakerConfig): ShakerConfig {
  const n = clone(c);
  if (n.outputs.length < MAX_OUTPUTS) n.outputs.push({ name: `Output ${n.outputs.length + 1}`, device: '', channels: 2 });
  return n;
}

/** Remove output `i`: its shakers go with it, the later outputs' shakers keep theirs. */
export function removeOutput(c: ShakerConfig, i: number): ShakerConfig {
  const n = clone(c);
  n.outputs.splice(i, 1);
  n.shakers = n.shakers.filter((s) => s.output !== i).map((s) => (s.output > i ? { ...s, output: s.output - 1 } : s));
  return n;
}

/** Change an output; fewer channels drops the shakers wired past the last one. */
export function updateOutput(c: ShakerConfig, i: number, p: Partial<Output>): ShakerConfig {
  const n = clone(c);
  n.outputs[i] = { ...n.outputs[i], ...p };
  if (p.channels != null) {
    n.outputs[i].channels = Math.max(1, Math.min(MAX_CHANNELS, Math.round(p.channels)));
    n.shakers = n.shakers.filter((s) => s.output !== i || s.channel < n.outputs[i].channels);
  }
  return n;
}

/** The first output channel no shaker uses yet (or the first channel). */
export function freeChannel(c: ShakerConfig): { output: number; channel: number } {
  for (let o = 0; o < c.outputs.length; o++) {
    for (let ch = 0; ch < c.outputs[o].channels; ch++) {
      if (!c.shakers.some((s) => s.output === o && s.channel === ch)) return { output: o, channel: ch };
    }
  }
  return { output: 0, channel: 0 };
}

export function addShaker(c: ShakerConfig): ShakerConfig {
  let n = clone(c);
  if (!n.outputs.length) n = addOutput(n);
  if (n.shakers.length >= MAX_SHAKERS) return n;
  const { output, channel } = freeChannel(n);
  n.shakers.push(newShaker(`Shaker ${n.shakers.length + 1}`, output, channel, 'all'));
  return n;
}

export function removeShaker(c: ShakerConfig, i: number): ShakerConfig {
  const n = clone(c);
  n.shakers.splice(i, 1);
  return n;
}

export function updateShaker(c: ShakerConfig, i: number, p: Partial<Shaker>): ShakerConfig {
  const n = clone(c);
  n.shakers[i] = { ...n.shakers[i], ...p };
  const out = n.outputs[n.shakers[i].output];
  if (out && n.shakers[i].channel >= out.channels) n.shakers[i].channel = 0;
  return n;
}

/** Set how shaker `i` plays effect `id`: null = as tuned (on, full strength). */
export function setOverride(c: ShakerConfig, i: number, id: EffectId, o: Override | null): ShakerConfig {
  const n = clone(c);
  const fx = { ...n.shakers[i].effects };
  if (!o || (o.on && o.gain >= 100)) delete fx[id];
  else fx[id] = { on: o.on, gain: Math.max(0, Math.min(100, Math.round(o.gain))) };
  n.shakers[i].effects = fx;
  return n;
}

/** How a shaker plays an effect: on and at what % of its strength. */
export function overrideOf(s: Shaker, id: EffectId): Override {
  return s.effects[id] ?? { on: true, gain: 100 };
}

/** Replace the shakers with a preset's, on the first output (its device kept). */
export function applyPreset(c: ShakerConfig, p: Preset): ShakerConfig {
  const n = clone(c);
  if (!n.outputs.length) n.outputs.push({ name: 'Shaker amp', device: '', channels: 2 });
  n.outputs[0].channels = Math.max(n.outputs[0].channels, p.channels);
  n.shakers = structuredClone(p.shakers).map((s) => ({ ...s, output: 0 }));
  return n;
}

/** What still needs doing before anything can play, or null. */
export function layoutProblem(c: ShakerConfig): string | null {
  if (!c.outputs.length) return 'Add an output: the sound card or USB amp the shakers are wired to.';
  if (!c.outputs.some((o) => o.device)) return 'Pick the device for the output.';
  if (!c.shakers.length) return 'Add a shaker.';
  const idle = c.shakers.find((s) => !c.outputs[s.output]?.device);
  if (idle) return `${idle.name || 'A shaker'} is on an output with no device: it stays silent.`;
  return null;
}

export function statusText(s: ShakerStatus, cfg: ShakerConfig): { text: string; kind: 'ok' | 'idle' | 'off' | 'error' } {
  if (s.state === 'error') return { text: `Can't play: ${s.error ?? 'unknown error'}`, kind: 'error' };
  if (!cfg.enabled || s.state === 'off') return { text: 'Off', kind: 'off' };
  const muted = cfg.muted || cfg.master <= 0 ? ' · muted' : '';
  if (s.state === 'playing') return { text: `${s.driving ? 'Driving' : 'Ready'} · ${s.device ?? 'output open'}${muted}`, kind: 'ok' };
  return { text: `Waiting for the car to be on track${muted}`, kind: 'idle' };
}

const GAMES: Record<string, string> = { ac: 'AC', acc: 'ACC', evo: 'AC EVO', rally: 'AC Rally' };

/** "ks_mazda_mx5_cup" → "Mazda MX5 Cup"-ish: the car id made readable. */
export function carLabel(key: string): string {
  const [game, car] = key.includes('|') ? key.split('|', 2) : ['', key];
  const name = car.replace(/^ks_/, '').split('_').filter(Boolean).map((w) => (/\d/.test(w) || w.length <= 2 ? w.toUpperCase() : w[0].toUpperCase() + w.slice(1))).join(' ');
  return game ? `${name} · ${GAMES[game] ?? game}` : name;
}

/** The line saying what plays now. */
export function profileText(s: Pick<ShakerStatus, 'car' | 'profile'>): string {
  if (s.profile) return `Playing the profile for ${carLabel(s.profile)}`;
  if (s.car) return `Playing the default (no profile for ${carLabel(s.car)})`;
  return 'Playing the default (no car loaded yet)';
}

// ---------------------------------------------------------------- DOM

type Kids = (Node | string)[];
function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: Kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function errText(r: Response) { return (await r.text()).trim() || `HTTP ${r.status}`; }

async function putConfig(c: ShakerConfig, profile: string | null): Promise<ShakerConfig> {
  const url = profile ? `/api/shaker/profiles/${encodeURIComponent(profile)}` : '/api/shaker/config';
  const r = await fetch(url, { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(c) });
  if (!r.ok) throw new Error(await errText(r));
  return r.json();
}

/** Start (or stop) a test; the error text, or null. */
export async function startTest(body: TestKind): Promise<string | null> {
  const r = await fetch('/api/shaker/test', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  return r.ok ? null : await errText(r);
}

function slider(min: number, max: number, step: number, value: number, onInput: (v: number) => void, onChange?: (v: number) => void): HTMLInputElement {
  const s = el('input', { type: 'range', min: String(min), max: String(max), step: String(step) }) as HTMLInputElement;
  s.value = String(value);
  s.oninput = () => onInput(Number(s.value));
  if (onChange) s.onchange = () => onChange(Number(s.value));
  return s;
}

function check(value: boolean, onChange: (v: boolean) => void, cls = ''): HTMLInputElement {
  const c = el('input', { type: 'checkbox', ...(cls ? { class: cls } : {}) }) as HTMLInputElement;
  c.checked = value;
  c.onchange = () => onChange(c.checked);
  return c;
}

function num(value: number, min: number, max: number, on: (v: number) => void, cls = 'sh-num'): HTMLInputElement {
  const i = el('input', { type: 'number', class: cls, value: String(value), min: String(min), max: String(max) }) as HTMLInputElement;
  i.onchange = () => on(Math.max(min, Math.min(max, Number(i.value) || 0)));
  return i;
}

function select<T extends string>(value: T, options: Array<[T, string]>, set: (v: T) => void, cls = 'sh-sel'): HTMLSelectElement {
  const s = el('select', { class: cls }, ...options.map(([v, t]) => el('option', { value: v }, t))) as HTMLSelectElement;
  s.value = value;
  s.onchange = () => set(s.value as T);
  return s;
}

function button(text: string, on: () => void, cls = 'sh-test', title = ''): HTMLButtonElement {
  const b = el('button', { type: 'button', class: cls, ...(title ? { title } : {}) }, text) as HTMLButtonElement;
  b.onclick = on;
  return b;
}

interface Loaded { config: ShakerConfig; defaults: ShakerConfig; presets?: Preset[]; profiles?: ProfileInfo[]; status: ShakerStatus }

/** Shows the page; returns a function that stops its polling. */
export function showShaker(app: HTMLElement): () => void {
  let stopped = false;
  let timer: number | undefined;
  app.replaceChildren(pageHead({ title: 'Bass shakers' }), el('p', { class: 'muted' }, 'Loading…'));
  void (async () => {
    let cfg!: ShakerConfig;
    let defaults!: ShakerConfig;
    let presets: Preset[] = [];
    let profiles: ProfileInfo[] = [];
    let car: string | null = null;
    let active: string | null = null;
    const load = (j: Loaded) => {
      cfg = withDefaults(j.config);
      defaults = withDefaults(j.defaults);
      presets = j.presets ?? presets;
      profiles = j.profiles ?? [];
      car = j.status.car ?? null;
      active = j.status.profile ?? null;
    };
    try {
      const r = await fetch('/api/shaker');
      if (!r.ok) throw new Error(`${r.status}`);
      load(await r.json());
    } catch (e) {
      app.replaceChildren(pageHead({ title: 'Bass shakers' }), el('p', { class: 'error' }, `Could not load the shaker settings: ${e}`));
      return;
    }
    if (stopped) return;
    let sinks: Sink[] = [];
    let sinkError = '';
    const loadSinks = async () => {
      try {
        const r = await fetch('/api/shaker/devices');
        if (!r.ok) throw new Error(await errText(r));
        sinks = await r.json();
        sinkError = '';
      } catch (e) {
        sinkError = `Could not list the audio devices: ${String(e).replace(/^Error: /, '')}`;
      }
    };
    await loadSinks();

    const note = el('div', { class: 'sh-note' });
    let noteTimer: number | undefined;
    const say = (msg: string, error = false) => {
      note.textContent = msg;
      note.className = `sh-note${error ? ' error' : ''}`;
      clearTimeout(noteTimer);
      noteTimer = window.setTimeout(() => (note.textContent = ''), 5000);
    };
    let saveTimer: number | undefined;
    const save = (rerender = false) => {
      clearTimeout(saveTimer);
      if (rerender) render();
      saveTimer = window.setTimeout(async () => {
        try {
          cfg = withDefaults(await putConfig(cfg, active));
        } catch (e) {
          say(`Not saved: ${String(e).replace(/^Error: /, '')}`, true);
        }
      }, 250);
    };
    /** A layout edit: keep it, redraw, save. */
    const set = (next: ShakerConfig) => { cfg = next; save(true); };
    const runTest = async (body: TestKind) => {
      const err = await startTest(body).catch((e) => String(e));
      if (err) say(err, true);
    };

    const profileCall = async (url: string, method: string, body?: unknown) => {
      clearTimeout(saveTimer);
      try {
        const r = await fetch(url, { method, headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
        if (!r.ok) throw new Error(await errText(r));
        load(await r.json());
        render();
      } catch (e) {
        say(String(e).replace(/^Error: /, ''), true);
      }
    };
    let switching = false;
    /** The server switched profile (the car changed): show what plays now. */
    const reload = async () => {
      if (switching) return;
      switching = true;
      try {
        const r = await fetch('/api/shaker');
        if (r.ok && !stopped) {
          clearTimeout(saveTimer); // an edit in flight belonged to the previous car
          load(await r.json());
          render();
        }
      } finally {
        switching = false;
      }
    };

    const statusChip = el('span', { class: 'sh-status' });
    const testLine = el('div', { class: 'sh-testline muted' });
    const meters: HTMLElement[] = [];
    const fxMeters = new Map<EffectId, HTMLElement>();
    const outStatus: HTMLElement[] = [];
    const page = el('div', { class: 'shaker' });

    // ---- master + test area
    function masterPanel(): HTMLElement {
      const vol = el('span', { class: 'sh-val' }, `${Math.round(cfg.master)}%`);
      return el('section', { class: 'sh-panel sh-master' },
        el('label', { class: 'sh-switch' }, check(cfg.enabled, (v) => { cfg.enabled = v; save(); }, 'sh-on'), 'Shakers on'),
        el('label', { class: 'sh-switch' }, check(cfg.muted, (v) => { cfg.muted = v; save(); }), 'Mute'),
        el('label', { class: 'sh-vol' }, el('span', { class: 'muted' }, 'Volume'),
          slider(0, 100, 1, cfg.master, (v) => { cfg.master = v; vol.textContent = `${v}%`; save(); }), vol),
        el('span', { class: 'sh-problem' }, layoutProblem(cfg) ?? ''),
      );
    }

    function testPanel(): HTMLElement {
      const rows = cfg.shakers.map((s, i) => {
        const bar = el('div', { class: 'sh-bar' });
        meters.push(bar);
        const where = POSITIONS.find(([k]) => k === s.position)?.[1].replace(/ \(.*\)$/, '') ?? s.position;
        return el('div', { class: 'sh-meter' },
          el('span', { class: 'sh-mlabel' }, el('b', {}, s.name || `Shaker ${i + 1}`), s.name.toLowerCase() === where.toLowerCase() ? '' : ` · ${where}`),
          el('div', { class: 'sh-track' }, bar),
          button('Identify', () => void runTest({ shaker: i }), 'sh-test sh-identify', 'A 2 s sweep from 25 to 80 Hz on this shaker alone'));
      });
      const fxButtons = EFFECT_IDS.map((id) => button(EFFECTS[id].name, () => void runTest({ effect: id }), 'sh-test sh-once', `Play ${EFFECTS[id].name.toLowerCase()} once, routed as set below`));
      return el('section', { class: 'sh-panel sh-testarea' },
        el('h3', {}, 'Test'),
        el('div', { class: 'sh-row' },
          button('Simulated lap', () => void runTest('lap'), 'sh-test sh-lap', '20 s: engine through the gears, a kerb, ABS braking, a lock-up, wheelspin, an impact'),
          button('Stop', () => void runTest('stop'), 'sh-test sh-stop'),
          testLine),
        el('div', { class: 'sh-meters' }, ...(rows.length ? rows : [el('p', { class: 'muted' }, 'No shakers yet: add one below.')])),
        el('div', { class: 'sh-row sh-oncerow' }, el('span', { class: 'muted' }, 'Play once:'), ...fxButtons),
        el('p', { class: 'muted sh-hint' }, 'Tests play through the real outputs, with the volume, routing and per-shaker settings below.'),
      );
    }

    // ---- outputs (hardware, every car)
    function outputsPanel(): HTMLElement {
      outStatus.length = 0;
      const rows = cfg.outputs.map((o, i) => {
        const name = el('input', { type: 'text', class: 'sh-name', value: o.name, placeholder: `Output ${i + 1}` }) as HTMLInputElement;
        name.onchange = () => set(updateOutput(cfg, i, { name: name.value }));
        const known = sinks.find((s) => s.name === o.device);
        const opts: Array<[string, string]> = [['', '— choose a device —'], ...sinks.map((s) => [s.name, `${s.description} · ${s.channels} ch`] as [string, string])];
        if (o.device && !known) opts.push([o.device, `${o.device} (not found)`]);
        const dev = select(o.device, opts, (v) => {
          const ch = sinks.find((s) => s.name === v)?.channels;
          set(updateOutput(cfg, i, { device: v, ...(ch && ch < o.channels ? { channels: ch } : {}) }));
        }, 'sh-sel sh-device');
        const result = el('span', { class: 'sh-check' });
        const chk = button('Check', async () => {
          result.textContent = '…';
          result.className = 'sh-check';
          const r = await fetch('/api/shaker/check', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ device: cfg.outputs[i].device, channels: cfg.outputs[i].channels }) });
          if (r.ok) {
            const j = await r.json();
            result.textContent = `Opened: ${j.description} (${j.channels} ch)`;
          } else result.textContent = await errText(r);
          result.className = `sh-check ${r.ok ? 'ok' : 'bad'}`;
        }, 'sh-test', 'Open the device for a moment and close it again');
        const st = el('span', { class: 'sh-ostatus muted' });
        outStatus.push(st);
        const maxCh = Math.min(MAX_CHANNELS, known?.channels ?? MAX_CHANNELS);
        const used = cfg.shakers.filter((s) => s.output === i).length;
        const del = button('×', () => {
          if (!used || confirm(`Remove ${o.name || `output ${i + 1}`} and its ${used} shaker${used > 1 ? 's' : ''}?`)) set(removeOutput(cfg, i));
        }, 'sh-del', 'Remove');
        return el('div', { class: 'sh-output' },
          name, dev,
          el('label', {}, num(o.channels, 1, maxCh, (v) => set(updateOutput(cfg, i, { channels: v }))), ' channels'),
          chk, result, st, del);
      });
      const refresh = button('Refresh devices', async () => { await loadSinks(); render(); say(sinkError || `${sinks.length} audio device${sinks.length === 1 ? '' : 's'} found.`, !!sinkError); }, 'sh-link');
      const add = button('+ Output', () => set(addOutput(cfg)), 'sh-test sh-addout');
      if (cfg.outputs.length >= MAX_OUTPUTS) add.disabled = true;
      return el('section', { class: 'sh-panel' },
        el('h3', {}, 'Outputs ', el('span', { class: 'sh-scope' }, 'every car')),
        el('p', { class: 'muted sh-hint' }, 'The sound cards and USB amps the shakers are wired to. Several are fine — say a USB amp for the seat and the motherboard output for the pedals.'),
        ...(sinkError ? [el('p', { class: 'error sh-hint' }, sinkError)] : []),
        el('div', { class: 'sh-outputs' }, ...rows),
        el('div', { class: 'sh-row' }, add, refresh));
    }

    // ---- shakers (hardware, every car)
    function shakerCard(s: Shaker, i: number): HTMLElement {
      const up = (p: Partial<Shaker>, redraw = true) => { cfg = updateShaker(cfg, i, p); save(redraw); };
      const name = el('input', { type: 'text', class: 'sh-name', value: s.name, placeholder: `Shaker ${i + 1}` }) as HTMLInputElement;
      name.onchange = () => up({ name: name.value });
      const out = cfg.outputs[s.output];
      const outSel = select(String(s.output), cfg.outputs.map((o, k) => [String(k), o.name || `Output ${k + 1}`] as [string, string]), (v) => up({ output: Number(v) }));
      const chSel = select(String(s.channel), Array.from({ length: out?.channels ?? 2 }, (_, k) => [String(k), channelName(k, out?.channels ?? 2)] as [string, string]), (v) => up({ channel: Number(v) }));
      const pos = select(s.position, POSITIONS, (v) => up({ position: v }));
      const gain = el('span', { class: 'sh-val' }, `${Math.round(s.gain)}%`);
      const fx = EFFECT_IDS.map((id) => {
        const o = overrideOf(s, id);
        const g = num(o.gain, 0, 100, (v) => { cfg = setOverride(cfg, i, id, { on: o.on, gain: v }); save(); }, 'sh-num sh-fxgain');
        g.disabled = !o.on;
        return el('span', { class: `sh-fxchip${o.on ? '' : ' off'}${o.on && o.gain < 100 ? ' trimmed' : ''}`, title: EFFECTS[id].hint },
          el('label', {}, check(o.on, (v) => { cfg = setOverride(cfg, i, id, { on: v, gain: o.gain }); save(true); }), ` ${EFFECTS[id].name}`), g, '%');
      });
      return el('div', { class: 'sh-card' },
        el('div', { class: 'sh-row' },
          name,
          el('label', {}, 'on ', outSel), el('label', {}, chSel),
          el('label', {}, 'sits at ', pos),
          button('Identify', () => void runTest({ shaker: i }), 'sh-test'),
          button('×', () => set(removeShaker(cfg, i)), 'sh-del', 'Remove')),
        el('div', { class: 'sh-row' },
          el('label', { class: 'sh-cell' }, 'Gain ', slider(0, 100, 1, s.gain, (v) => { gain.textContent = `${v}%`; up({ gain: v }, false); }), gain),
          el('label', {}, 'Low cut ', num(s.low_cut, 0, 200, (v) => up({ low_cut: v })), ' Hz'),
          el('label', {}, 'High cut ', num(s.high_cut, 0, 500, (v) => up({ high_cut: v })), ' Hz'),
          el('span', { class: 'muted sh-hint' }, '0 = off'),
          el('label', { class: 'sh-switch' }, check(s.invert, (v) => up({ invert: v })), 'Polarity flipped')),
        el('div', { class: 'sh-fxchips' }, el('span', { class: 'muted sh-hint' }, 'Plays:'), ...fx),
      );
    }

    function shakersPanel(): HTMLElement {
      const add = button('+ Shaker', () => set(addShaker(cfg)), 'sh-test sh-addshaker');
      if (cfg.shakers.length >= MAX_SHAKERS) add.disabled = true;
      const pre = presets.map((p) => button(p.name, () => {
        if (!cfg.shakers.length || confirm(`Replace the ${cfg.shakers.length} shaker${cfg.shakers.length > 1 ? 's' : ''} with “${p.name}”?`)) {
          set(applyPreset(cfg, p));
          say(`Shakers set to “${p.name}”. Pick the output's device if it has none.`);
        }
      }, 'sh-link sh-preset'));
      return el('section', { class: 'sh-panel' },
        el('h3', {}, 'Shakers ', el('span', { class: 'sh-scope' }, 'every car')),
        el('p', { class: 'muted sh-hint' }, 'Each shaker: the output channel it is wired to, where it sits (which wheels it feels), its gain, filters, polarity, and which effects it plays — say the seat gets road and impacts but not ABS. A number beside an effect plays it weaker on this shaker.'),
        el('div', { class: 'sh-cards' }, ...cfg.shakers.map(shakerCard)),
        el('div', { class: 'sh-row' }, add, ...(pre.length ? [el('span', { class: 'muted' }, 'or start from'), ...pre] : [])));
    }

    // ---- effects (tuning: per car profile)
    function effectsPanel(): HTMLElement {
      fxMeters.clear();
      const fx = el('table', { class: 'sh-fx' },
        el('thead', {}, el('tr', {}, el('th', {}, ''), el('th', {}, 'Effect'), el('th', {}, 'Strength'), el('th', {}, 'Tone'), el('th', {}, 'Now'))),
        el('tbody', {}, ...cfg.effects.map((e) => {
          const info = EFFECTS[e.id];
          const gain = el('span', { class: 'sh-val' }, `${Math.round(e.gain)}%`);
          const hz = el('span', { class: 'sh-val' }, `${Math.round(e.freq)} Hz`);
          const bar = el('div', { class: 'sh-bar' });
          fxMeters.set(e.id, bar);
          const row = el('tr', { class: e.on ? '' : 'off' },
            el('td', {}, check(e.on, (v) => { e.on = v; row.className = v ? '' : 'off'; save(); })),
            el('td', {}, el('div', {}, info.name), el('div', { class: 'muted sh-hint' }, info.hint)),
            el('td', { class: 'sh-cell' }, slider(0, 100, 1, e.gain, (v) => { e.gain = v; gain.textContent = `${v}%`; save(); }), gain),
            el('td', { class: 'sh-cell' }, slider(20, 80, 1, e.freq, (v) => { e.freq = v; hz.textContent = `${v} Hz`; save(); }), hz),
            el('td', { class: 'sh-now' }, el('div', { class: 'sh-track' }, bar)),
          );
          return row;
        })),
      );
      const reset = button('Reset effects to the defaults', () => { cfg.effects = structuredClone(defaults.effects); save(true); }, 'sh-link');
      return el('section', { class: 'sh-panel' },
        el('h3', {}, 'Effects ', el('span', { class: 'sh-scope' }, active ? `this car: ${carLabel(active)}` : 'default for every car')),
        fx,
        el('div', { class: 'sh-foot' }, reset, el('span', { class: 'muted' }, 'Defaults come from SimHub’s ShakeIt default profile. Thresholds still need tuning by feel.')));
    }

    function profilePanel(): HTMLElement {
      const saveBtn = el('button', { class: 'sh-test', type: 'button' }, active ? 'Saved for this car' : 'Save for this car') as HTMLButtonElement;
      saveBtn.disabled = !car || active !== null;
      saveBtn.title = car ? `Keep these settings for ${carLabel(car)} and use them whenever it is loaded` : 'Load a car in the game first';
      saveBtn.onclick = () => void profileCall('/api/shaker/profiles', 'POST', {});
      const list = profiles.length
        ? el('ul', { class: 'sh-profiles' }, ...profiles.map((p) => {
            const del = button('Delete', () => {
              if (confirm(`Delete the shaker profile for ${carLabel(p.key)}?`)) void profileCall(`/api/shaker/profiles/${encodeURIComponent(p.key)}`, 'DELETE');
            }, 'sh-link');
            return el('li', { class: p.key === active ? 'on' : '' }, el('span', {}, carLabel(p.key)), p.key === active ? el('span', { class: 'sh-badge' }, 'playing') : '', del);
          }))
        : el('p', { class: 'muted sh-hint' }, 'No car has its own profile yet: every car plays the default.');
      return el('section', { class: 'sh-panel' },
        el('h3', {}, 'Profile'),
        el('p', { class: `sh-active${active ? ' on' : ''}` }, profileText({ car, profile: active })),
        saveBtn,
        el('p', { class: 'muted sh-hint' }, 'Volume and effects can differ per car: changes to them save to the car’s profile while one plays, else to the default. Outputs and shakers — the hardware — are the same for every car.'),
        list);
    }

    function render() {
      meters.length = 0;
      page.replaceChildren(
        pageHead({ title: 'Bass shakers', sub: note, actions: [statusChip] }),
        masterPanel(),
        testPanel(),
        el('div', { class: 'sh-grid' },
          el('div', {}, outputsPanel(), shakersPanel()),
          el('div', {}, effectsPanel(), profilePanel())),
      );
    }

    const poll = async () => {
      if (stopped) return;
      try {
        const s: ShakerStatus = await fetch('/api/shaker/status').then((r) => r.json());
        if ((s.profile ?? null) !== active || (s.car ?? null) !== car) void reload();
        const st = statusText(s, cfg);
        statusChip.textContent = st.text;
        statusChip.className = `sh-status ${st.kind}`;
        meters.forEach((m, i) => (m.style.width = `${meterPct(s.levels?.[i] ?? 0)}%`));
        for (const [id, m] of fxMeters) m.style.width = `${meterPct(s.effects?.[id] ?? 0)}%`;
        outStatus.forEach((o, i) => {
          const x = s.outputs?.[i];
          o.textContent = x?.error ? x.error : x?.open ? `open: ${x.device ?? ''}` : '';
          o.className = `sh-ostatus ${x?.error ? 'bad' : x?.open ? 'ok' : 'muted'}`;
        });
        testLine.textContent = s.test_what ? `${s.test_what} · ${Math.min(s.test_at ?? 0, s.test_len ?? 0).toFixed(1)} / ${(s.test_len ?? 0).toFixed(0)} s` : '';
      } catch {
        statusChip.textContent = 'Server not reachable';
        statusChip.className = 'sh-status error';
      }
      timer = window.setTimeout(poll, 100);
    };
    render();
    app.replaceChildren(page);
    void poll();
  })();
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}

/** Settings → Shakers: the on/off switch and a link to the Shakers page. */
export function shakerSettingsCard(): HTMLElement {
  const sec = el('section', { class: 'combo shaker-card' }, el('h3', {}, 'Bass shakers'));
  const status = el('span', { class: 'sh-note' });
  const on = el('input', { type: 'checkbox' }) as HTMLInputElement;
  on.disabled = true;
  sec.append(
    el('p', { class: 'muted' }, 'Bass shakers driven from the live telemetry. Outputs, shakers, effects and tests are on the Shakers page.'),
    el('div', { class: 'sh-row' }, el('label', { class: 'sh-switch' }, on, ' Shakers on'), el('a', { href: '#/shaker' }, 'Open the Shakers page →'), status),
  );
  void (async () => {
    try {
      const r = await fetch('/api/shaker');
      if (!r.ok) throw new Error(await errText(r));
      // The default config (not a car's profile): its tuning is what stays saved.
      const j = await r.json();
      const c = withDefaults(j.default ?? j.config);
      on.checked = c.enabled;
      on.disabled = false;
      on.onchange = async () => {
        const r2 = await fetch('/api/shaker/config', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ ...c, enabled: on.checked }) });
        if (r2.ok) { c.enabled = on.checked; status.textContent = on.checked ? 'On.' : 'Off: no device is opened.'; status.className = 'sh-note'; }
        else { on.checked = c.enabled; status.textContent = await errText(r2); status.className = 'sh-note error'; }
      };
    } catch (e) {
      status.textContent = `Could not load: ${e}`;
      status.className = 'sh-note error';
    }
  })();
  return sec;
}
