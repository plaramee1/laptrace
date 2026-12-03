// Bass shakers (#32): the server's synthesizer settings, test buttons and a
// live level meter per output channel. Everything is saved as you change it.
import './shaker.css';
import { pageHead } from './pagehead';

export type EffectId = 'engine' | 'gear' | 'road' | 'kerbs' | 'slip' | 'lockup' | 'abs' | 'tc' | 'impact';
export type Position = 'front' | 'rear' | 'fl' | 'fr' | 'rl' | 'rr' | 'none';

export interface Effect { id: EffectId; on: boolean; gain: number; freq: number; front: number }
export interface ShakerConfig {
  enabled: boolean;
  muted: boolean;
  master: number;
  device: string;
  channels: Position[];
  mono: boolean;
  effects: Effect[];
}
export interface ShakerStatus {
  state: 'off' | 'idle' | 'playing' | 'error';
  error: string | null;
  device: string | null;
  levels: number[];
  effects: Partial<Record<EffectId, number>>;
  driving: boolean;
  /** The live car (`game|car`) and the profile playing for it (#73). */
  car?: string | null;
  profile?: string | null;
}
export interface ProfileInfo { key: string; game: string; car: string }
interface Sink { name: string; description: string; channels: number }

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

export const POSITIONS: Array<[Position, string]> = [
  ['front', 'Front (pedals)'],
  ['rear', 'Rear (seat)'],
  ['fl', 'Front left'],
  ['fr', 'Front right'],
  ['rl', 'Rear left'],
  ['rr', 'Rear right'],
  ['none', 'Not used'],
];

/** "Left", "Right" for stereo; numbered beyond that. */
export function channelName(i: number, n: number): string {
  if (n <= 2) return i === 0 ? 'Left' : 'Right';
  return ['Front left', 'Front right', 'Rear left', 'Rear right', 'Centre', 'Sub', 'Side left', 'Side right'][i] ?? `Channel ${i + 1}`;
}

/** The front/rear slider's reading. */
export function mixLabel(front: number): string {
  if (front >= 100) return 'Front only';
  if (front <= 0) return 'Rear only';
  if (front === 50) return 'Front + rear';
  return front > 50 ? `More front (rear ${Math.round(((100 - front) / 50) * 100)}%)` : `More rear (front ${Math.round((front / 50) * 100)}%)`;
}

/** Meter width in %, on a loose dB-like curve so quiet effects still show. */
export function meterPct(level: number): number {
  if (!(level > 0)) return 0;
  return Math.round(Math.min(1, Math.sqrt(level)) * 100);
}

export function statusText(s: ShakerStatus, cfg: ShakerConfig): { text: string; kind: 'ok' | 'idle' | 'off' | 'error' } {
  if (s.state === 'error') return { text: `Can't play: ${s.error ?? 'unknown error'}`, kind: 'error' };
  if (!cfg.enabled || s.state === 'off') return { text: 'Off', kind: 'off' };
  const muted = cfg.muted || cfg.master <= 0 ? ' · muted' : '';
  if (s.state === 'playing') return { text: `${s.driving ? 'Driving' : 'Ready'} · ${s.device ?? cfg.device}${muted}`, kind: 'ok' };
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

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function putConfig(c: ShakerConfig, profile: string | null): Promise<ShakerConfig> {
  const url = profile ? `/api/shaker/profiles/${encodeURIComponent(profile)}` : '/api/shaker/config';
  const r = await fetch(url, { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify(c) });
  if (!r.ok) throw new Error(await r.text());
  return r.json();
}

async function test(body: { effect: EffectId } | { position: Position }): Promise<string | null> {
  const r = await fetch('/api/shaker/test', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  return r.ok ? null : await r.text();
}

function slider(min: number, max: number, step: number, value: number, onInput: (v: number) => void): HTMLInputElement {
  const s = el('input', { type: 'range', min: String(min), max: String(max), step: String(step) }) as HTMLInputElement;
  s.value = String(value);
  s.oninput = () => onInput(Number(s.value));
  return s;
}

function check(value: boolean, onChange: (v: boolean) => void): HTMLInputElement {
  const c = el('input', { type: 'checkbox' }) as HTMLInputElement;
  c.checked = value;
  c.onchange = () => onChange(c.checked);
  return c;
}

/** Shows the page; returns a function that stops its polling. */
export function showShaker(app: HTMLElement): () => void {
  let stopped = false;
  let timer: number | undefined;
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading…'));
  void (async () => {
    let cfg!: ShakerConfig;
    let defaults!: ShakerConfig;
    let profiles: ProfileInfo[] = [];
    let car: string | null = null;
    let active: string | null = null;
    const load = (j: { config: ShakerConfig; defaults: ShakerConfig; profiles?: ProfileInfo[]; status: ShakerStatus }) => {
      cfg = j.config;
      defaults = j.defaults;
      profiles = j.profiles ?? [];
      car = j.status.car ?? null;
      active = j.status.profile ?? null;
    };
    try {
      const r = await fetch('/api/shaker');
      if (!r.ok) throw new Error(`${r.status}`);
      load(await r.json());
    } catch (e) {
      app.replaceChildren(el('p', { class: 'error' }, `Could not load the shaker settings: ${e}`));
      return;
    }
    if (stopped) return;
    const sinks: Sink[] = await fetch('/api/shaker/devices').then((r) => (r.ok ? r.json() : [])).catch(() => []);

    const note = el('div', { class: 'sh-note' });
    let noteTimer: number | undefined;
    const say = (msg: string, error = false) => {
      note.textContent = msg;
      note.className = `sh-note${error ? ' error' : ''}`;
      clearTimeout(noteTimer);
      noteTimer = window.setTimeout(() => (note.textContent = ''), 4000);
    };
    let saveTimer: number | undefined;
    const save = (rerender = false) => {
      clearTimeout(saveTimer);
      saveTimer = window.setTimeout(async () => {
        try {
          cfg = await putConfig(cfg, active);
          if (rerender) render();
        } catch (e) {
          say(`Not saved: ${e}`, true);
        }
      }, 250);
    };
    const runTest = async (body: { effect: EffectId } | { position: Position }) => {
      const err = await test(body).catch((e) => String(e));
      if (err) say(err, true);
    };

    const profileCall = async (url: string, method: string, body?: unknown) => {
      clearTimeout(saveTimer);
      try {
        const r = await fetch(url, { method, headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
        if (!r.ok) throw new Error(await r.text());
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
    const meters: HTMLElement[] = [];
    const fxMeters = new Map<EffectId, HTMLElement>();
    const page = el('div', { class: 'shaker' });

    function render() {
      meters.length = 0;
      fxMeters.clear();
      const n = cfg.channels.length;

      // Master
      const vol = el('span', { class: 'sh-val' }, `${Math.round(cfg.master)}%`);
      const master = el('section', { class: 'sh-panel sh-master' },
        el('label', { class: 'sh-switch' }, check(cfg.enabled, (v) => { cfg.enabled = v; save(); }), 'Shakers on'),
        el('label', { class: 'sh-switch' }, check(cfg.muted, (v) => { cfg.muted = v; save(); }), 'Mute'),
        el('label', { class: 'sh-vol' }, el('span', { class: 'muted' }, 'Volume'),
          slider(0, 100, 1, cfg.master, (v) => { cfg.master = v; vol.textContent = `${v}%`; save(); }), vol),
        el('div', { class: 'sh-meters' }, ...cfg.channels.map((p, i) => {
          const bar = el('div', { class: 'sh-bar' });
          meters.push(bar);
          const label = POSITIONS.find(([k]) => k === p)?.[1] ?? p;
          return el('div', { class: 'sh-meter' }, el('span', { class: 'sh-mlabel' }, `${channelName(i, n)} · ${label}`), el('div', { class: 'sh-track' }, bar));
        })),
      );

      // Outputs
      const devSel = el('select', {}) as HTMLSelectElement;
      const known = sinks.some((s) => s.name === cfg.device);
      for (const s of known ? sinks : [...sinks, { name: cfg.device, description: `${cfg.device} (not found)`, channels: 2 }]) {
        const o = el('option', { value: s.name }, `${s.description}${s.channels !== 2 ? ` · ${s.channels} ch` : ''}`) as HTMLOptionElement;
        o.selected = s.name === cfg.device;
        devSel.append(o);
      }
      devSel.onchange = () => {
        cfg.device = devSel.value;
        const ch = sinks.find((s) => s.name === cfg.device)?.channels ?? 2;
        if (ch < cfg.channels.length) cfg.channels = cfg.channels.slice(0, ch);
        save(true);
      };
      const sinkChannels = sinks.find((s) => s.name === cfg.device)?.channels ?? n;
      const rows = cfg.channels.map((p, i) => {
        const sel = el('select', {}, ...POSITIONS.map(([k, t]) => {
          const o = el('option', { value: k }, t) as HTMLOptionElement;
          o.selected = k === p;
          return o;
        })) as HTMLSelectElement;
        sel.onchange = () => { cfg.channels[i] = sel.value as Position; save(true); };
        const t = el('button', { class: 'sh-test', type: 'button' }, 'Test');
        t.onclick = () => void runTest({ position: cfg.channels[i] });
        return el('div', { class: 'sh-chan' }, el('span', { class: 'sh-mlabel' }, channelName(i, n)), sel, t);
      });
      const addCh = el('button', { class: 'sh-link', type: 'button' }, 'Add a channel');
      addCh.onclick = () => { cfg.channels.push('none'); save(true); };
      const outputs = el('section', { class: 'sh-panel' },
        el('h3', {}, 'Output'),
        el('label', { class: 'sh-dev' }, el('span', { class: 'muted' }, 'Device'), devSel),
        ...rows,
        el('div', { class: 'sh-chan' },
          el('label', { class: 'sh-switch', title: 'For an amp that adds its two inputs together' }, check(cfg.mono, (v) => { cfg.mono = v; save(); }), 'Same signal on every channel'),
          sinkChannels > cfg.channels.length ? addCh : ''),
      );

      // Effects
      const fx = el('table', { class: 'sh-fx' },
        el('thead', {}, el('tr', {}, el('th', {}, ''), el('th', {}, 'Effect'), el('th', {}, 'Strength'), el('th', {}, 'Tone'), el('th', {}, 'Front / rear'), el('th', {}, ''), el('th', {}, 'Now'))),
        el('tbody', {}, ...cfg.effects.map((e) => {
          const info = EFFECTS[e.id];
          const gain = el('span', { class: 'sh-val' }, `${Math.round(e.gain)}%`);
          const hz = el('span', { class: 'sh-val' }, `${Math.round(e.freq)} Hz`);
          const mix = el('span', { class: 'sh-val sh-mix' }, mixLabel(e.front));
          const t = el('button', { class: 'sh-test', type: 'button' }, 'Test');
          t.onclick = () => void runTest({ effect: e.id });
          const bar = el('div', { class: 'sh-bar' });
          fxMeters.set(e.id, bar);
          const row = el('tr', { class: e.on ? '' : 'off' },
            el('td', {}, check(e.on, (v) => { e.on = v; row.className = v ? '' : 'off'; save(); })),
            el('td', {}, el('div', {}, info.name), el('div', { class: 'muted sh-hint' }, info.hint)),
            el('td', { class: 'sh-cell' }, slider(0, 100, 1, e.gain, (v) => { e.gain = v; gain.textContent = `${v}%`; save(); }), gain),
            el('td', { class: 'sh-cell' }, slider(20, 80, 1, e.freq, (v) => { e.freq = v; hz.textContent = `${v} Hz`; save(); }), hz),
            el('td', { class: 'sh-cell' }, el('span', { class: 'muted sh-end' }, 'R'), slider(0, 100, 5, e.front, (v) => { e.front = v; mix.textContent = mixLabel(v); save(); }), el('span', { class: 'muted sh-end' }, 'F'), mix),
            el('td', {}, t),
            el('td', { class: 'sh-now' }, el('div', { class: 'sh-track' }, bar)),
          );
          return row;
        })),
      );
      // Profiles
      const saveBtn = el('button', { class: 'sh-test', type: 'button' }, active ? 'Saved for this car' : 'Save for this car') as HTMLButtonElement;
      saveBtn.disabled = !car || active !== null;
      saveBtn.title = car ? `Keep these settings for ${carLabel(car)} and use them whenever it is loaded` : 'Load a car in the game first';
      saveBtn.onclick = () => void profileCall('/api/shaker/profiles', 'POST', {});
      const list = profiles.length
        ? el('ul', { class: 'sh-profiles' }, ...profiles.map((p) => {
            const del = el('button', { class: 'sh-link', type: 'button' }, 'Delete');
            del.onclick = () => {
              if (confirm(`Delete the shaker profile for ${carLabel(p.key)}?`)) void profileCall(`/api/shaker/profiles/${encodeURIComponent(p.key)}`, 'DELETE');
            };
            return el('li', { class: p.key === active ? 'on' : '' }, el('span', {}, carLabel(p.key)), p.key === active ? el('span', { class: 'sh-badge' }, 'playing') : '', del);
          }))
        : el('p', { class: 'muted sh-hint' }, 'No car has its own profile yet: every car plays the default.');
      const profilePanel = el('section', { class: 'sh-panel' },
        el('h3', {}, 'Profile'),
        el('p', { class: `sh-active${active ? ' on' : ''}` }, profileText({ car, profile: active })),
        saveBtn,
        el('p', { class: 'muted sh-hint' }, active
          ? 'Changes to volume and effects now save to this car. On/off, mute and outputs are shared by every car.'
          : 'Changes save to the default, used by every car without a profile.'),
        list,
      );

      const reset = el('button', { class: 'sh-link', type: 'button' }, 'Reset effects to the SimHub profile');
      reset.onclick = () => { cfg.effects = structuredClone(defaults.effects); save(true); };

      page.replaceChildren(
        pageHead({ title: 'Bass shakers', sub: note, actions: [statusChip] }),
        master,
        el('div', { class: 'sh-grid' },
          el('section', { class: 'sh-panel' }, el('h3', {}, 'Effects'), fx, el('div', { class: 'sh-foot' }, reset,
            el('span', { class: 'muted' }, 'Defaults come from your SimHub ShakeIt profile. Thresholds still need tuning by feel.'))),
          el('div', {}, profilePanel, outputs)),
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
        meters.forEach((m, i) => (m.style.width = `${meterPct(s.levels[i] ?? 0)}%`));
        for (const [id, m] of fxMeters) m.style.width = `${meterPct(s.effects[id] ?? 0)}%`;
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
