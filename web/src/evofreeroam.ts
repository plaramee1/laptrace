import './evofreeroam.css';
import { worldMap, type MapBounds, type World } from './evoworld';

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
export interface FreeRoamSpawn { guid: string; name: string; kind: string; default: boolean; x: number; z: number }
export interface FreeRoamPlace { name: string; kind: string; x: number; z: number }
export interface FreeRoam { options: FreeRoamOptions; spawns: FreeRoamSpawn[]; places?: FreeRoamPlace[] }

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

/** World (x, z) to the map's box: z grows up the map, as on EVO's own map. */
export function mapBox(pts: { x: number; z: number }[], w: number, h: number, pad = 28): (p: { x: number; z: number }) => [number, number] {
  if (!pts.length) return () => [w / 2, h / 2];
  const xs = pts.map((p) => p.x), zs = pts.map((p) => p.z);
  const [x0, x1, z0, z1] = [Math.min(...xs), Math.max(...xs), Math.min(...zs), Math.max(...zs)];
  const k = Math.min((w - 2 * pad) / Math.max(x1 - x0, 1), (h - 2 * pad) / Math.max(z1 - z0, 1));
  const ox = (w - (x1 - x0) * k) / 2, oz = (h - (z1 - z0) * k) / 2;
  return (p) => [ox + (p.x - x0) * k, h - (oz + (p.z - z0) * k)];
}

const SVG = 'http://www.w3.org/2000/svg';
function svg<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string | number> = {}, text?: string): SVGElementTagNameMap[K] {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  if (text != null) e.textContent = text;
  return e;
}

const KIND: Record<string, string> = { Landmark: 'Landmark', CarGarage: 'Garage', GasStation: 'Fuel', Restaurant: 'Food', Hotel: 'Hotel', Statue: 'Statue' };

/** The Eifel map: the towns you can start at (click one), and EVO's other places for orientation. */
export function freeRoamMap(f: FreeRoam, now: () => string, choose: (guid: string) => void): HTMLElement {
  const W = 680, H = 400;
  const at = mapBox([...f.spawns, ...(f.places ?? [])], W, H);
  const box = el('div', { class: 'fr-map' });
  const caption = el('div', { class: 'fr-cap' });
  const draw = () => {
    const sel = now();
    const s = svg('svg', { viewBox: `0 0 ${W} ${H}`, role: 'group', 'aria-label': 'Free roam map: where to start' });
    for (const p of f.places ?? []) {
      const [x, y] = at(p);
      const c = svg('circle', { cx: x, cy: y, r: 2.5, class: `fr-place fr-${p.kind.toLowerCase()}` });
      c.append(svg('title', {}, `${p.name} · ${KIND[p.kind] ?? p.kind}`));
      s.append(c);
    }
    for (const sp of f.spawns) {
      const [x, y] = at(sp);
      const on = sp.guid === sel;
      const g = svg('g', { class: `fr-town${on ? ' on' : ''}${sp.default ? ' def' : ''}`, tabindex: 0, role: 'button', 'aria-pressed': String(on), 'aria-label': `Start at ${sp.name}` });
      // labels near the right edge go on the left of the dot
      const left = x > W - 110;
      g.append(svg('circle', { cx: x, cy: y, r: on ? 9 : 6 }), svg('text', { x: left ? x - 11 : x + 11, y: y + 4, 'text-anchor': left ? 'end' : 'start' }, sp.name), svg('title', {}, sp.default ? `${sp.name} (one of EVO's defaults)` : sp.name));
      const pick = () => { choose(sp.guid); draw(); };
      g.addEventListener('click', pick);
      g.addEventListener('keydown', (e) => { if ((e as KeyboardEvent).key === 'Enter' || (e as KeyboardEvent).key === ' ') { e.preventDefault(); pick(); } });
      s.append(g);
    }
    const asEvo = el('button', { type: 'button', class: `btn ghost fr-asevo${sel ? '' : ' on'}` }, 'As in EVO') as HTMLButtonElement;
    asEvo.onclick = () => { choose(''); draw(); };
    caption.replaceChildren(el('span', {}, 'Start at '), el('b', {}, spawnLabel(f, sel)), asEvo);
    box.replaceChildren(caption, s, el('p', { class: 'hint fr-legend' }, 'Click a town to start there. Small dots are landmarks, garages and fuel stations, for orientation.'));
  };
  draw();
  return box;
}

/** Buttons for a few choices, like the session picker. */
function segs(names: string[], now: number, set: (v: number) => void): HTMLElement {
  const box = el('div', { class: 'evo-seg fr-seg' });
  names.forEach((n, i) => {
    const b = el('button', { type: 'button', class: `btn ghost${i === now ? ' on' : ''}` }, n) as HTMLButtonElement;
    b.onclick = () => { set(i); box.querySelectorAll('button').forEach((x) => x.classList.toggle('on', x === b)); };
    box.append(b);
  });
  return box;
}



/** EVO's own map when the content cache has it, else the dot map; with the chosen town and "As in EVO". */
function startMap(f: FreeRoam, world: World | null, now: () => string, choose: (guid: string) => void): HTMLElement {
  if (!world?.map || !world.map_url) return freeRoamMap(f, now, choose);
  const cap = el('p', { class: 'fw-mapcap' });
  const asEvo = el('button', { type: 'button', class: 'btn ghost fr-asevo' }, 'As in EVO') as HTMLButtonElement;
  const caption = () => {
    asEvo.classList.toggle('on', !now());
    cap.replaceChildren(el('span', {}, 'Start at '), el('b', {}, spawnLabel(f, now())), asEvo, el('a', { href: '#/evo/freeroam', class: 'btn ghost' }, 'Free roam page'));
  };
  const m = worldMap(f, world as World & { map: MapBounds; map_url: string }, { now, choose: (g) => { choose(g); caption(); }, size: 'panel' });
  asEvo.onclick = () => { choose(''); caption(); m.redraw(); };
  caption();
  return el('div', {}, m.box, cap);
}

/**
 * The free roam rows; `p` is changed in place. On the free roam page (`page`)
 * the big map picks the town, so here it is only named.
 */
export function freeRoamFields(f: FreeRoam, p: FreeRoamPick, world: World | null = null, page = false): HTMLElement[] {
  const o = f.options;
  const onOff = ['Off', 'On'];
  return [
    page
      ? el('div', { class: 'fr-row' }, el('span', {}, 'Start at'), el('div', { class: 'fw-start-row' }, el('b', {}, spawnLabel(f, p.spawn ?? o.spawn)), el('span', { class: 'hint' }, 'click a town on the map')))
      : el('div', { class: 'fr-row fr-maprow' }, startMap(f, world, () => p.spawn ?? o.spawn ?? '', (g) => { p.spawn = g; })),
    el('div', { class: 'fr-row' }, el('span', {}, 'Traffic'), segs(TRAFFIC, p.traffic ?? o.traffic, (v) => { p.traffic = v; })),
    el('div', { class: 'fr-row' }, el('span', {}, 'Drivers'), segs(TRAFFIC_MODES, p.traffic_mode ?? o.traffic_mode, (v) => { p.traffic_mode = v; })),
    el('div', { class: 'fr-row' }, el('span', {}, 'Collisions'), segs(onOff, Number(p.collisions ?? o.collisions), (v) => { p.collisions = v === 1; })),
    el('div', { class: 'fr-row' }, el('span', {}, 'Experience'), segs(EXPERIENCES, p.experience ?? o.experience, (v) => { p.experience = v; })),
    el('div', { class: 'fr-row' }, el('span', {}, 'Navigation line'), segs(onOff, Number(p.nav_line ?? o.nav_line), (v) => { p.nav_line = v === 1; })),
  ];
}
