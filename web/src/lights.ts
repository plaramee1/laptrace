// The lights model (#347), shared by the Lights page (lightspage.ts) and its
// tests: the config's types (the same shape as lights_layout.rs), editing
// operations that return a new config, the server's validation rules, the
// LED mapping (so the preview shows what you will see), and small helpers.

export type Rgb = [number, number, number];
export type Kind = 'strip' | 'matrix';
export type Role = 'shift' | 'flags' | 'pit' | 'gear' | 'ambient' | 'off' | 'chequered';
export type Fill = 'start' | 'centre' | 'edges';
export type Flag = 'green' | 'yellow' | 'blue' | 'white' | 'chequered' | 'black' | 'black_white' | 'red' | 'orange';
export type AmbientMode = 'auto' | 'fixed' | 'lap' | 'speed' | 'pedals';
export type Protocol = 'ddp' | 'drgb';

export interface Stop { at: number; colour: Rgb }
export interface Device { name: string; host: string; protocol: Protocol; port: number }
export interface Segment {
  name: string;
  device: number;
  kind: Kind;
  start: number;
  length: number;
  reverse: boolean;
  width: number;
  height: number;
  serpentine: boolean;
  rotate: number;
  flip: boolean;
  /** What it shows, in order of priority: the first with something to show now wins, the last is the fallback. */
  roles: Role[];
  /** Keep a pit/flag/chequered role at least this long (ms) once it wins; 0 = no hold. */
  hold_ms: number;
  brightness: number;
  shift_start: number | null;
  shift_full: number | null;
  stops: Stop[];
  fill: Fill;
  limit_colour: Rgb;
  flags_hidden: Flag[];
  flag_colours: Partial<Record<Flag, Rgb>>;
  flag_blink: boolean;
  pit_colour: Rgb;
  pit_blink_ms: number;
  gear_colour: Rgb;
  gear_font: 'large' | 'small';
  ambient_mode: AmbientMode;
  ambient_colour: Rgb;
  ambient_level: number;
}
export interface LightsConfig {
  enabled: boolean;
  devices: Device[];
  fps: number;
  brightness: number;
  segments: Segment[];
  shift_start: number;
  shift_full: number;
}
export type TestKind = 'pattern' | 'lap';
export interface DeviceStatus { sending: boolean; address: string | null; error: string | null; leds: number }
export interface LightsStatus {
  sending: boolean;
  can_send: boolean;
  testing: TestKind | null;
  error: string | null;
  devices: DeviceStatus[];
  packets: number;
  frames_sent: number;
  fps: number;
  total_leds: number;
}
export interface LightsFrame { devices: string[]; segments: Segment[]; brightness: number; status: LightsStatus; showing?: Role[] }

export const MAX_LEDS = 4096;
export const MAX_SIDE = 64;
export const MAX_DEVICES = 8;
export const MAX_SEGMENTS = 32;
export const MAX_ROLES = 7;
export const MAX_HOLD_MS = 10000;

export const ROLES: [Role, string][] = [
  ['shift', 'Shift lights'], ['flags', 'Flags'], ['pit', 'Pit limiter'], ['gear', 'Gear'], ['ambient', 'Ambient'], ['chequered', 'Chequered flag'], ['off', 'Off'],
];
/** When a role has something to show (same as lights.rs `active`). */
export const ROLE_WHEN: Record<Role, string> = {
  pit: 'pit limiter on or in the pit lane', flags: 'a flag it shows is out', chequered: 'the chequered flag is out',
  shift: 'always', gear: 'always', ambient: 'always', off: 'always',
};
/** Roles with something to show only some of the time. */
export const conditional = (r: Role) => r === 'pit' || r === 'flags' || r === 'chequered';
export const roleName = (r: Role) => ROLES.find((x) => x[0] === r)?.[1] ?? r;
/** "Pit limiter → Flags → Gear". */
export const rolesText = (roles: Role[]) => roles.map(roleName).join(' → ');
export const FLAGS: [Flag, string][] = [
  ['yellow', 'Yellow'], ['blue', 'Blue'], ['green', 'Green'], ['white', 'White'], ['red', 'Red'],
  ['chequered', 'Chequered'], ['black', 'Black'], ['black_white', 'Black/white'], ['orange', 'Orange disc'],
];
/** Same as lights_layout.rs `Flag::default_colour`. */
export const FLAG_COLOURS: Record<Flag, Rgb> = {
  green: [0, 200, 0], yellow: [255, 190, 0], blue: [0, 70, 255], red: [255, 0, 0], orange: [255, 90, 0],
  white: [210, 210, 210], chequered: [210, 210, 210], black: [210, 210, 210], black_white: [210, 210, 210],
};
export const AMBIENT_MODES: [AmbientMode, string][] = [
  ['auto', 'Auto: drift when idle, flag colour while driving'], ['fixed', 'Fixed colour'], ['lap', 'Moves round the lap'],
  ['speed', 'By speed'], ['pedals', 'By throttle and brake'],
];

/** Same as lights_layout.rs `Segment::default()`. */
export const SEGMENT_DEFAULTS: Segment = {
  name: '', device: 0, kind: 'strip', start: 0, length: 16, reverse: false, width: 8, height: 8, serpentine: true, rotate: 0, flip: false,
  roles: ['shift'], hold_ms: 0, brightness: 255, shift_start: null, shift_full: null,
  stops: [{ at: 0, colour: [0, 200, 0] }, { at: 0.5, colour: [255, 140, 0] }, { at: 0.8, colour: [255, 0, 0] }],
  fill: 'start', limit_colour: [0, 70, 255], flags_hidden: [], flag_colours: {}, flag_blink: false,
  pit_colour: [255, 90, 0], pit_blink_ms: 500, gear_colour: [210, 210, 210], gear_font: 'large',
  ambient_mode: 'auto', ambient_colour: [170, 140, 255], ambient_level: 0.35,
};
export const DEVICE_DEFAULTS: Device = { name: 'WLED', host: '', protocol: 'ddp', port: 0 };

const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v)) as T;

export function newSegment(kind: Kind, start: number, p: Partial<Segment> = {}): Segment {
  return { ...clone(SEGMENT_DEFAULTS), kind, start, roles: [kind === 'strip' ? 'shift' : 'flags'], ...p };
}

/** A segment as saved by any version: one `role` (before #347) becomes a one-entry list. */
function migrateSegment(s: Partial<Segment> & { role?: Role }): Segment {
  const { role, ...rest } = s;
  const roles = rest.roles?.length ? rest.roles : role ? [role] : SEGMENT_DEFAULTS.roles;
  return { ...clone(SEGMENT_DEFAULTS), ...rest, roles: [...roles] };
}

/** Fill in fields an older or partial config leaves out. */
export function withDefaults(c: Partial<LightsConfig>): LightsConfig {
  const devices = (c.devices?.length ? c.devices : [DEVICE_DEFAULTS]).map((d) => ({ ...DEVICE_DEFAULTS, ...d }));
  return {
    enabled: c.enabled ?? false, fps: c.fps ?? 40, brightness: c.brightness ?? 96,
    shift_start: c.shift_start ?? 0.8, shift_full: c.shift_full ?? 0.97, devices,
    segments: (c.segments ?? []).map(migrateSegment),
  };
}

export function segCount(s: Pick<Segment, 'kind' | 'length' | 'width' | 'height'>): number {
  return s.kind === 'strip' ? s.length : s.width * s.height;
}

/** LEDs in one controller's chain: up to the end of its last segment. */
export function deviceLeds(c: Pick<LightsConfig, 'segments'>, device: number): number {
  return c.segments.filter((s) => s.device === device).reduce((m, s) => Math.max(m, s.start + segCount(s)), 0);
}

export function totalLeds(c: Pick<LightsConfig, 'segments' | 'devices'>): number {
  return c.devices.reduce((n, _, d) => n + deviceLeds(c, d), 0);
}

export const segLabel = (s: Segment, i: number) => s.name.trim() || `Segment ${i + 1}`;

/** Same rules as the server (lights_layout.rs `Config::normalized`); null when fine. */
export function layoutProblem(c: Pick<LightsConfig, 'segments' | 'devices' | 'enabled'>): string | null {
  if (c.devices.length > MAX_DEVICES) return `At most ${MAX_DEVICES} controllers.`;
  if (c.enabled && c.devices.every((d) => !d.host.trim())) return 'Enter a controller’s address first.';
  if (c.segments.length > MAX_SEGMENTS) return `At most ${MAX_SEGMENTS} segments.`;
  for (const [i, s] of c.segments.entries()) {
    const n = segLabel(s, i);
    if (!(s.device >= 0 && s.device < Math.max(1, c.devices.length))) return `${n}: no controller ${s.device + 1}.`;
    if (s.kind === 'strip' && !(s.length >= 1)) return `${n}: a strip needs at least one LED.`;
    if (s.kind === 'matrix' && !(s.width >= 1 && s.width <= MAX_SIDE && s.height >= 1 && s.height <= MAX_SIDE)) return `${n}: a matrix is 1 to ${MAX_SIDE} LEDs on each side.`;
    if (!(s.start >= 0) || s.start + segCount(s) > MAX_LEDS) return `${n}: past the ${MAX_LEDS}-LED limit.`;
  }
  const order = c.segments.map((s, i) => ({ s, i })).sort((a, b) => a.s.device - b.s.device || a.s.start - b.s.start);
  for (let k = 1; k < order.length; k++) {
    const a = order[k - 1], b = order[k];
    if (a.s.device === b.s.device && a.s.start + segCount(a.s) > b.s.start) {
      return `${segLabel(a.s, a.i)} and ${segLabel(b.s, b.i)} overlap (LEDs ${a.s.start}..${a.s.start + segCount(a.s) - 1} and ${b.s.start}..${b.s.start + segCount(b.s) - 1}).`;
    }
  }
  return null;
}

// ---- editing: each returns a new config

export function addSegment(c: LightsConfig, kind: Kind, device = 0): LightsConfig {
  const has = (r: Role) => c.segments.some((s) => s.roles.includes(r));
  const role: Role = kind === 'strip' ? (has('shift') ? 'ambient' : 'shift') : (has('flags') ? (has('shift') ? 'gear' : 'shift') : 'flags');
  return { ...c, segments: [...c.segments, newSegment(kind, deviceLeds(c, device), { device, roles: [role] })] };
}

export function removeSegment(c: LightsConfig, i: number): LightsConfig {
  return { ...c, segments: c.segments.filter((_, k) => k !== i) };
}

export function moveSegment(c: LightsConfig, i: number, by: -1 | 1): LightsConfig {
  const j = i + by;
  if (j < 0 || j >= c.segments.length) return c;
  const segments = [...c.segments];
  [segments[i], segments[j]] = [segments[j], segments[i]];
  return { ...c, segments };
}

export function updateSegment(c: LightsConfig, i: number, patch: Partial<Segment>): LightsConfig {
  return { ...c, segments: c.segments.map((s, k) => (k === i ? { ...s, ...patch } : s)) };
}

export function addDevice(c: LightsConfig): LightsConfig {
  if (c.devices.length >= MAX_DEVICES) return c;
  return { ...c, devices: [...c.devices, { ...DEVICE_DEFAULTS, name: `WLED ${c.devices.length + 1}` }] };
}

/** Remove a controller: refused (unchanged) while a segment is on it or it is the last one; later segments' device numbers shift down. */
export function removeDevice(c: LightsConfig, d: number): LightsConfig {
  if (c.devices.length <= 1 || c.segments.some((s) => s.device === d)) return c;
  return {
    ...c,
    devices: c.devices.filter((_, k) => k !== d),
    segments: c.segments.map((s) => (s.device > d ? { ...s, device: s.device - 1 } : s)),
  };
}

export function updateDevice(c: LightsConfig, d: number, patch: Partial<Device>): LightsConfig {
  return { ...c, devices: c.devices.map((x, k) => (k === d ? { ...x, ...patch } : x)) };
}

// ---- a segment's priority list: each returns the patch

/** Add a role: conditional ones go in front of the fallback, so it stays last; refused (unchanged) when listed or full. */
export function addRole(s: Segment, r: Role): Partial<Segment> {
  if (s.roles.includes(r) || s.roles.length >= MAX_ROLES) return { roles: s.roles };
  const at = conditional(r) ? s.roles.findIndex((x) => !conditional(x)) : -1;
  const roles = at < 0 ? [...s.roles, r] : [...s.roles.slice(0, at), r, ...s.roles.slice(at)];
  return { roles };
}

/** Remove the k-th role; the last one left stays (a segment always shows something, even if it is Off). */
export function removeRole(s: Segment, k: number): Partial<Segment> {
  if (s.roles.length <= 1) return { roles: s.roles };
  return { roles: s.roles.filter((_, i) => i !== k) };
}

/** Move the k-th role up (-1, higher priority) or down (+1). */
export function moveRole(s: Segment, k: number, by: -1 | 1): Partial<Segment> {
  const j = k + by;
  if (j < 0 || j >= s.roles.length) return { roles: s.roles };
  const roles = [...s.roles];
  [roles[k], roles[j]] = [roles[j], roles[k]];
  return { roles };
}

/** Flags shown by a segment toggled on or off. */
export function toggleFlag(s: Segment, f: Flag, shown: boolean): Partial<Segment> {
  const hidden = s.flags_hidden.filter((x) => x !== f);
  return { flags_hidden: shown ? hidden : [...hidden, f] };
}

export function addStop(s: Segment): Partial<Segment> {
  const last = s.stops[s.stops.length - 1];
  const at = Math.min(1, (last?.at ?? 0) + 0.1);
  return { stops: [...s.stops, { at, colour: last?.colour ?? [255, 255, 255] }].slice(0, 8) };
}

/** A device's chain, in LED order, with the gaps: what the chain bar draws. */
export interface ChainPart { start: number; end: number; seg: number | null }
export function chain(c: Pick<LightsConfig, 'segments'>, device: number): ChainPart[] {
  const segs = c.segments.map((s, i) => ({ s, i })).filter((x) => x.s.device === device).sort((a, b) => a.s.start - b.s.start);
  const out: ChainPart[] = [];
  let at = 0;
  for (const { s, i } of segs) {
    if (s.start > at) out.push({ start: at, end: s.start, seg: null });
    out.push({ start: s.start, end: s.start + segCount(s), seg: i });
    at = Math.max(at, s.start + segCount(s));
  }
  return out;
}

/** The body PUT to /api/lights/config. */
export function toSave(c: LightsConfig): string {
  return JSON.stringify(c);
}

// ---- mapping and preview

/** LED index within a w×h matrix (size as seen) for the pixel seen at (x, y). Same as lights_layout.rs. */
export function matrixIndex(w: number, h: number, serpentine: boolean, rotate: number, flip: boolean, x: number, y: number): number {
  const fx = flip ? w - 1 - x : x;
  let px = fx, py = y, pw = w;
  if (rotate === 90) { px = y; py = w - 1 - fx; pw = h; }
  else if (rotate === 180) { px = w - 1 - fx; py = h - 1 - y; }
  else if (rotate === 270) { px = h - 1 - y; py = fx; pw = h; }
  return py * pw + (serpentine && py % 2 === 1 ? pw - 1 - px : px);
}

/** LED index within a segment for the pixel seen at (x, y). */
export function segIndex(s: Segment, x: number, y: number): number {
  if (s.kind === 'strip') return s.reverse ? s.length - 1 - x : x;
  return matrixIndex(s.width, s.height, s.serpentine, s.rotate, s.flip, x, y);
}

/** Hex RGB per LED → colours. */
export function decodeLeds(hex: string): Rgb[] {
  const out: Rgb[] = [];
  for (let i = 0; i + 6 <= hex.length; i += 6) {
    out.push([parseInt(hex.slice(i, i + 2), 16), parseInt(hex.slice(i + 2, i + 4), 16), parseInt(hex.slice(i + 4, i + 6), 16)]);
  }
  return out;
}

/** A segment as seen: rows of colours, from its device's frame in LED order (a strip is one row). */
export function segmentGrid(leds: Rgb[], s: Segment): Rgb[][] {
  const [w, h] = s.kind === 'strip' ? [s.length, 1] : [s.width, s.height];
  return Array.from({ length: h }, (_, y) => Array.from({ length: w }, (_, x) => leds[s.start + segIndex(s, x, y)] ?? [0, 0, 0]));
}

/** LEDs are dim on screen at a low brightness cap; lift them so the preview stays readable. */
export function previewColour(c: Rgb, cap: number): string {
  const k = cap > 0 ? Math.min(4, 255 / cap) : 1;
  const [r, g, b] = c.map((v) => Math.min(255, Math.round(v * k)));
  return `rgb(${r},${g},${b})`;
}

export function rgbHex(c: Rgb): string {
  return '#' + c.map((v) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0')).join('');
}

export function hexRgb(h: string): Rgb {
  const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(h.trim());
  return m ? [parseInt(m[1], 16), parseInt(m[2], 16), parseInt(m[3], 16)] : [0, 0, 0];
}

/** One line on what the lights are doing. */
export function statusText(s: LightsStatus, c: Pick<LightsConfig, 'devices' | 'segments'>): { text: string; kind: 'ok' | 'off' | 'bad' } {
  if (!s.can_send) return { text: 'Test server: preview only, nothing is sent (LAPTRACE_LIGHTS=on to send).', kind: 'off' };
  if (s.error) return { text: s.error, kind: 'bad' };
  const test = s.testing === 'lap' ? 'Simulated lap' : s.testing === 'pattern' ? 'Test pattern' : null;
  const to = s.devices.filter((d) => d.sending).map((d) => d.address).join(', ');
  if (test) return { text: s.sending ? `${test} → ${to}` : `${test} in the preview`, kind: 'ok' };
  if (s.sending) return { text: `Sending ${s.total_leds} LEDs at ${s.fps} fps → ${to}`, kind: 'ok' };
  if (!c.segments.length) return { text: 'Off. Add a strip or a matrix below.', kind: 'off' };
  if (c.devices.every((d) => !d.host)) return { text: 'Off. Enter your controller’s address under Controllers.', kind: 'off' };
  return { text: 'Off. Nothing is sent.', kind: 'off' };
}
