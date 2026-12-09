// EVO free roam (EVO 0.10) in the Drive panel of #/evo/launch: where to start,
// traffic, collisions, experience and the navigation line. Weather and start
// time use the panel's own rows. Server side: crates/server/src/evofreeroam.rs
// (the options come with /api/evo/session-types, the pick goes to
// /api/evo/session-prepare as `free_roam`).

export const FREEROAM = 'FREEROAM';

export interface FreeRoamOptions {
  /** A spawn group's guid (u64 as a string); null = EVO's default. */
  spawn: string | null;
  traffic: number; traffic_mode: number; collisions: boolean; experience: number;
  nav_line: boolean; nav_turns: boolean;
  time: [number, number] | null; weather: number;
}
export interface FreeRoamSpawn { guid: string; name: string; kind: string; default: boolean }
export interface FreeRoam { options: FreeRoamOptions; spawns: FreeRoamSpawn[] }

/** A change; only what differs from the file is sent. `spawn: ''` = EVO's default. */
export interface FreeRoamPick { spawn?: string; traffic?: number; traffic_mode?: number; collisions?: boolean; experience?: number; nav_line?: boolean }

export const TRAFFIC = ['Off', 'Low', 'Medium', 'High'];
export const TRAFFIC_MODES = ['Standard', 'Realistic'];
export const EXPERIENCES = ['Easy', 'Realistic'];

/** The pick without the values the file already has. */
export function freeRoamChanges(o: FreeRoamOptions, p: FreeRoamPick): FreeRoamPick {
  const out: FreeRoamPick = {};
  if (p.spawn != null && p.spawn !== (o.spawn ?? '')) out.spawn = p.spawn;
  if (p.traffic != null && p.traffic !== o.traffic) out.traffic = p.traffic;
  if (p.traffic_mode != null && p.traffic_mode !== o.traffic_mode) out.traffic_mode = p.traffic_mode;
  if (p.collisions != null && p.collisions !== o.collisions) out.collisions = p.collisions;
  if (p.experience != null && p.experience !== o.experience) out.experience = p.experience;
  if (p.nav_line != null && p.nav_line !== o.nav_line) out.nav_line = p.nav_line;
  return out;
}

/** "Adenau" for a guid, "as in EVO" for none. */
export function spawnLabel(f: FreeRoam, guid: string | null | undefined): string {
  if (!guid) return 'as in EVO';
  return f.spawns.find((s) => s.guid === guid)?.name ?? 'a place laptrace does not know';
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function select(names: string[], now: number, set: (v: number) => void): HTMLSelectElement {
  const s = el('select') as HTMLSelectElement;
  names.forEach((n, i) => s.append(el('option', { value: String(i) }, n)));
  s.value = String(now);
  s.onchange = () => set(Number(s.value));
  return s;
}

function check(now: boolean, set: (v: boolean) => void): HTMLInputElement {
  const c = el('input', { type: 'checkbox' }) as HTMLInputElement;
  c.checked = now;
  c.onchange = () => set(c.checked);
  return c;
}

/** The free roam rows; `p` is changed in place. */
export function freeRoamFields(f: FreeRoam, p: FreeRoamPick): HTMLElement[] {
  const o = f.options;
  const start = el('select') as HTMLSelectElement;
  start.append(el('option', { value: '' }, 'As in EVO'));
  for (const s of f.spawns) start.append(el('option', { value: s.guid }, s.default ? `${s.name} (EVO's default)` : s.name));
  if (o.spawn && !f.spawns.some((s) => s.guid === o.spawn)) start.append(el('option', { value: o.spawn }, spawnLabel(f, o.spawn)));
  start.value = p.spawn ?? o.spawn ?? '';
  start.onchange = () => { p.spawn = start.value; };
  return [
    el('label', {}, el('span', {}, 'Start at'), start),
    el('label', {}, el('span', {}, 'Traffic'), select(TRAFFIC, p.traffic ?? o.traffic, (v) => { p.traffic = v; })),
    el('label', {}, el('span', {}, 'Drivers'), select(TRAFFIC_MODES, p.traffic_mode ?? o.traffic_mode, (v) => { p.traffic_mode = v; })),
    el('label', {}, el('span', {}, 'Collisions'), el('span', {}, check(p.collisions ?? o.collisions, (v) => { p.collisions = v; }), ' with traffic')),
    el('label', {}, el('span', {}, 'Experience'), select(EXPERIENCES, p.experience ?? o.experience, (v) => { p.experience = v; })),
    el('label', {}, el('span', {}, 'Navigation'), el('span', {}, check(p.nav_line ?? o.nav_line, (v) => { p.nav_line = v; }), ' show the line')),
  ];
}
