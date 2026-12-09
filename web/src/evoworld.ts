import './evoworld.css';
import type { FreeRoam, FreeRoamSpawn } from './evofreeroam';

// The free roam world (EVO 0.10) for #/evo/freeroam and the Drive panel: EVO's
// own Eifel map with the start towns, the time-attack roads and the places on
// it, the "things to do" cards and EVO's welcome tips. Server side:
// crates/server/src/evoworld.rs (/api/evo/freeroam/world).

export interface WorldPoint { name: string; x: number; z: number }
export interface WorldRoute { name: string; points: WorldPoint[]; kinds: string[] }
/** World (x, z) at the map picture's top-left (x0, z0) and bottom-right (x1, z1); z grows down the picture. */
export interface MapBounds { w: number; h: number; x0: number; z0: number; x1: number; z1: number }
export interface WorldTips { title: string; intro: string; sections: { title: string; text: string }[] }
export interface World {
  map: MapBounds | null; art: boolean; routes: WorldRoute[]; tips: WorldTips | null;
  map_url: string | null; art_url: string | null;
}

export async function loadWorld(): Promise<World | null> {
  try {
    const r = await fetch('/api/evo/freeroam/world');
    return r.ok ? ((await r.json()) as World) : null;
  } catch {
    return null;
  }
}

type Pt = { x: number; z: number };

/** World (x, z) to map-picture pixels. */
export function toImage(b: MapBounds, p: Pt): [number, number] {
  return [((p.x - b.x0) / (b.x1 - b.x0)) * b.w, ((p.z - b.z0) / (b.z1 - b.z0)) * b.h];
}

/** Picture-to-screen: screen = picture * s + (tx, ty). */
export interface View { s: number; tx: number; ty: number }

/** The view that shows these picture points in a vw x vh box, `pad` px from the edges, zoomed in at most `maxS`. */
export function fitView(pts: [number, number][], vw: number, vh: number, pad = 40, maxS = 1.5): View {
  if (!pts.length) return { s: 1, tx: 0, ty: 0 };
  const us = pts.map((p) => p[0]), vs = pts.map((p) => p[1]);
  const [u0, u1, v0, v1] = [Math.min(...us), Math.max(...us), Math.min(...vs), Math.max(...vs)];
  const s = Math.min(maxS, (vw - 2 * pad) / Math.max(u1 - u0, 1), (vh - 2 * pad) / Math.max(v1 - v0, 1));
  return { s, tx: vw / 2 - ((u0 + u1) / 2) * s, ty: vh / 2 - ((v0 + v1) / 2) * s };
}

/** Zoom by `f` keeping screen point (sx, sy) still; the scale stays in [lo, hi]. */
export function zoomAt(v: View, f: number, sx: number, sy: number, lo = 0.05, hi = 4): View {
  const s = Math.min(hi, Math.max(lo, v.s * f));
  const u = (sx - v.tx) / v.s, w = (sy - v.ty) / v.s;
  return { s, tx: sx - u * s, ty: sy - w * s };
}

const dist = (a: Pt, b: Pt) => Math.hypot(a.x - b.x, a.z - b.z);

/** The start town closest to a point. */
export function nearestSpawn(spawns: FreeRoamSpawn[], p: Pt): FreeRoamSpawn | null {
  let best: FreeRoamSpawn | null = null;
  for (const s of spawns) if (!best || dist(s, p) < dist(best, p)) best = s;
  return best;
}

/** Start to finish through the way points, in km (straight lines, so a little short of the road). */
export function routeKm(r: WorldRoute): number {
  let m = 0;
  for (let i = 1; i < r.points.length; i++) m += dist(r.points[i - 1], r.points[i]);
  return m / 1000;
}

export const PLACE_KINDS: [string, string][] = [['Landmark', 'Landmarks'], ['CarGarage', 'Garages'], ['GasStation', 'Fuel'], ['Restaurant', 'Food'], ['Hotel', 'Hotels'], ['Statue', 'Statues']];

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}
const SVG = 'http://www.w3.org/2000/svg';
function svg<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string | number> = {}, text?: string): SVGElementTagNameMap[K] {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  if (text != null) e.textContent = text;
  return e;
}

export interface WorldMap {
  box: HTMLElement;
  /** Redraw the markers (after the start town changed). */
  redraw(): void;
  /** Light up one route (null: none). */
  highlight(route: string | null): void;
  /** Bring a route into view and light it up. */
  show(route: string): void;
}

export interface WorldMapOpts {
  /** The chosen start town's guid, '' for EVO's default. */
  now(): string;
  choose(guid: string): void;
  /** `big` on the free roam page, `panel` in the Drive panel. */
  size: 'big' | 'panel';
}

/** EVO's Eifel map, draggable and zoomable, with the start towns (click one), the routes and the places. */
export function worldMap(f: FreeRoam, world: World & { map: MapBounds; map_url: string }, o: WorldMapOpts): WorldMap {
  const b = world.map;
  const places = f.places ?? [];
  const img = el('img', { src: world.map_url, alt: 'EVO\'s map of the Eifel', class: 'fw-img', draggable: 'false', width: String(b.w), height: String(b.h) }) as HTMLImageElement;
  const over = svg('svg', { class: 'fw-over', role: 'group', 'aria-label': 'Free roam map: start towns, routes and places' });
  const stage = el('div', { class: 'fw-stage' }, img, over);
  const box = el('div', { class: `fw fw-${o.size}` }, stage);
  const layers: Record<string, boolean> = { routes: true };
  for (const [k] of PLACE_KINDS) layers[k] = k === 'Landmark' || k === 'CarGarage';
  let lit: string | null = null;
  let v: View = { s: 0.3, tx: 0, ty: 0 };
  let moved = false; // the user panned or zoomed: no refit on resize
  const size = () => [stage.clientWidth || 800, stage.clientHeight || (o.size === 'big' ? 620 : 360)] as const;
  const at = (p: Pt) => { const [u, w] = toImage(b, p); return [u * v.s + v.tx, w * v.s + v.ty] as const; };
  const fit = () => {
    const pts = [...f.spawns, ...places.filter((p) => p.kind === 'Landmark'), ...world.routes.flatMap((r) => r.points)].map((p) => toImage(b, p));
    const [w, h] = size();
    v = fitView(pts, w, h, o.size === 'big' ? 60 : 30);
  };

  const draw = () => {
    img.style.transform = `translate(${v.tx}px, ${v.ty}px) scale(${v.s})`;
    const [w, h] = size();
    over.setAttribute('viewBox', `0 0 ${w} ${h}`);
    const sel = o.now();
    const kids: SVGElement[] = [];
    if (layers.routes) {
      for (const r of world.routes) {
        const pts = r.points.map(at);
        const g = svg('g', { class: `fw-route${r.name === lit ? ' lit' : ''}` });
        g.append(svg('polyline', { points: pts.map((p) => p.join(',')).join(' ') }));
        const [sx, sy] = pts[0], [ex, ey] = pts[pts.length - 1];
        g.append(svg('circle', { cx: sx, cy: sy, r: 5, class: 'fw-start' }), svg('circle', { cx: ex, cy: ey, r: 4, class: 'fw-finish' }));
        if (r.name === lit || v.s > 0.9) g.append(svg('text', { x: sx + 8, y: sy - 8 }, r.name));
        g.append(svg('title', {}, `${r.name} · ${r.kinds.join(', ')} · ≈ ${routeKm(r).toFixed(1)} km`));
        kids.push(g);
      }
    }
    for (const p of places) {
      if (!layers[p.kind]) continue;
      const [x, y] = at(p);
      if (x < -10 || y < -10 || x > w + 10 || y > h + 10) continue;
      const c = svg('circle', { cx: x, cy: y, r: p.kind === 'Landmark' ? 4 : 3, class: `fw-place fw-${p.kind.toLowerCase()}` });
      c.append(svg('title', {}, `${p.name} · ${PLACE_KINDS.find((k) => k[0] === p.kind)?.[1] ?? p.kind}`));
      kids.push(c);
    }
    for (const sp of f.spawns) {
      const [x, y] = at(sp);
      const on = sp.guid === sel;
      const g = svg('g', { class: `fw-town${on ? ' on' : ''}${sp.default ? ' def' : ''}`, tabindex: 0, role: 'button', 'aria-pressed': String(on), 'aria-label': `Start at ${sp.name}` });
      const left = x > w - 120;
      g.append(svg('circle', { cx: x, cy: y, r: on ? 9 : 6 }), svg('text', { x: left ? x - 12 : x + 12, y: y + 4, 'text-anchor': left ? 'end' : 'start' }, sp.name), svg('title', {}, sp.default ? `${sp.name} (one of EVO's defaults)` : sp.name));
      const pick = () => { if (!dragged) { o.choose(sp.guid); draw(); } };
      g.addEventListener('click', pick);
      g.addEventListener('keydown', (e) => { if ((e as KeyboardEvent).key === 'Enter' || (e as KeyboardEvent).key === ' ') { e.preventDefault(); o.choose(sp.guid); draw(); } });
      kids.push(g);
    }
    over.replaceChildren(...kids);
  };
  let frame = 0;
  const later = () => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; draw(); }); };

  // drag to pan (a click on a town is not a drag), wheel or buttons to zoom
  let down: { x: number; y: number; tx: number; ty: number } | null = null;
  let dragged = false;
  stage.addEventListener('pointerdown', (e) => { down = { x: e.clientX, y: e.clientY, tx: v.tx, ty: v.ty }; dragged = false; });
  stage.addEventListener('pointermove', (e) => {
    if (!down) return;
    const dx = e.clientX - down.x, dy = e.clientY - down.y;
    if (!dragged && Math.hypot(dx, dy) < 4) return;
    if (!dragged) { dragged = true; stage.setPointerCapture?.(e.pointerId); stage.classList.add('dragging'); }
    v = { ...v, tx: down.tx + dx, ty: down.ty + dy };
    moved = true;
    later();
  });
  const up = () => { down = null; stage.classList.remove('dragging'); setTimeout(() => { dragged = false; }, 0); };
  stage.addEventListener('pointerup', up);
  stage.addEventListener('pointercancel', up);
  stage.addEventListener('wheel', (e) => {
    e.preventDefault();
    const r = stage.getBoundingClientRect();
    v = zoomAt(v, Math.exp(-e.deltaY * 0.0015), e.clientX - r.left, e.clientY - r.top);
    moved = true;
    later();
  }, { passive: false });
  const zoom = (k: number) => { const [w, h] = size(); v = zoomAt(v, k, w / 2, h / 2); moved = true; draw(); };
  const btn = (label: string, title: string, fn: () => void) => { const x = el('button', { type: 'button', class: 'fw-btn', title, 'aria-label': title }, label) as HTMLButtonElement; x.onclick = fn; return x; };
  const tools = el('div', { class: 'fw-zoom' }, btn('+', 'Zoom in', () => zoom(1.5)), btn('−', 'Zoom out', () => zoom(1 / 1.5)), btn('⤢', 'Fit the towns', () => { moved = false; fit(); draw(); }));

  // layers: the routes and each kind of place, with how many there are
  const chip = (key: string, label: string, n: number) => {
    const c = el('button', { type: 'button', class: `fw-chip fw-c-${key.toLowerCase()}${layers[key] ? ' on' : ''}`, 'aria-pressed': String(layers[key]) }, el('i'), `${label} `, el('span', {}, String(n))) as HTMLButtonElement;
    c.onclick = () => { layers[key] = !layers[key]; c.classList.toggle('on', layers[key]); c.setAttribute('aria-pressed', String(layers[key])); draw(); };
    return c;
  };
  const chips = el('div', { class: 'fw-layers' },
    ...(world.routes.length ? [chip('routes', 'Routes', world.routes.length)] : []),
    ...PLACE_KINDS.map(([k, label]) => [k, label, places.filter((p) => p.kind === k).length] as const).filter(([, , n]) => n > 0).map(([k, label, n]) => chip(k, label, n)));
  box.append(chips, tools);

  fit();
  draw();
  // the real size is known once the box is on the page
  requestAnimationFrame(() => { if (!moved) fit(); draw(); });
  if (typeof ResizeObserver !== 'undefined') new ResizeObserver(() => { if (!moved) fit(); later(); }).observe(stage);

  return {
    box,
    redraw: draw,
    highlight: (r) => { lit = r; draw(); },
    show: (name) => {
      const r = world.routes.find((x) => x.name === name);
      if (!r) return;
      lit = name;
      layers.routes = true;
      const [w, h] = size();
      v = fitView(r.points.map((p) => toImage(b, p)), w, h, 90, 1.2);
      moved = true;
      draw();
    },
  };
}

/** The page's top: EVO's free roam picture, the title and what there is. */
export function worldHero(f: FreeRoam | null, world: World | null): HTMLElement {
  const km = world?.map ? `${Math.round((world.map.x1 - world.map.x0) / 1000)} × ${Math.round((world.map.z1 - world.map.z0) / 1000)} km` : null;
  const n = (k: string) => (f?.places ?? []).filter((p) => p.kind === k).length;
  const facts = [
    f ? `${f.spawns.length} start towns` : null,
    world?.routes.length ? `${world.routes.length} timed roads` : null,
    n('Landmark') ? `${n('Landmark')} landmarks` : null,
    km ? `${km} of Eifel` : null,
  ].filter((x): x is string => !!x);
  const hero = el('section', { class: `fw-hero${world?.art_url ? '' : ' plain'}` },
    el('div', { class: 'fw-hero-text' },
      el('p', { class: 'fw-kicker' }, 'AC EVO 0.10 · Free roam'),
      el('h1', {}, 'The Eifel, open road'),
      el('p', { class: 'fw-lede' }, 'Pick a town to start from, a car, the weather and the traffic, then drive anywhere around the Nürburgring: the Nordschleife, the villages, the B-roads in between.'),
      el('ul', { class: 'fw-facts' }, ...facts.map((x) => el('li', {}, x)))));
  if (world?.art_url) hero.style.backgroundImage = `url("${world.art_url}")`;
  return hero;
}

/** One card per timed road: how long, nearest start town, start there. */
export function thingsToDo(f: FreeRoam, world: World, map: WorldMap | null, startAt: (guid: string) => void): HTMLElement | null {
  if (!world.routes.length) return null;
  const cards = world.routes.map((r) => {
    const near = nearestSpawn(f.spawns, r.points[0]);
    const go = el('button', { type: 'button', class: 'btn ghost' }, near ? `Start in ${near.name}` : 'Show') as HTMLButtonElement;
    go.onclick = () => { if (near) startAt(near.guid); map?.show(r.name); };
    const c = el('article', { class: 'fw-todo', tabindex: '0' },
      el('h4', {}, r.name),
      el('p', { class: 'fw-kinds' }, ...r.kinds.map((k) => el('span', {}, k))),
      el('p', { class: 'hint' }, `≈ ${routeKm(r).toFixed(1)} km start to finish, straight line.`, near ? ` Nearest start: ${near.name}.` : ''),
      go);
    c.addEventListener('mouseenter', () => map?.highlight(r.name));
    c.addEventListener('mouseleave', () => map?.highlight(null));
    c.addEventListener('focus', () => map?.highlight(r.name));
    return c;
  });
  return el('section', { class: 'fw-todos' },
    el('h3', {}, 'Timed roads'),
    el('p', { class: 'hint' }, 'EVO\'s free roam time attacks. Drive to the start line in the game to run one; hover a card to see it on the map.'),
    el('div', { class: 'fw-todo-grid' }, ...cards));
}

/** EVO's own welcome tips. */
export function worldTips(world: World | null): HTMLElement | null {
  const t = world?.tips;
  if (!t || !t.sections.length) return null;
  const nice = (s: string) => s.charAt(0) + s.slice(1).toLowerCase();
  return el('section', { class: 'fw-tips' },
    el('h3', {}, 'Before you set off'),
    el('div', { class: 'fw-tip-grid' }, ...t.sections.map((x) => el('article', { class: 'fw-tip' }, el('h4', {}, nice(x.title)), el('p', {}, x.text)))),
    el('p', { class: 'hint' }, 'From EVO\'s own free roam welcome screen.'));
}

