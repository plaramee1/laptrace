// Livery editor for Assetto Corsa (#/livery, docs/livery-editor.md): pick an
// AC car, paint it in layers — base colour, stripes and side bands painted in
// the car's own space, shapes, a number, text, your own pictures — see it on
// the 3D car and on the texture's UV layout, and install it as a NEW skin
// that the AC launcher then lists. Loaded lazily from main.ts; three.js comes
// in with livery3d.ts.
//
// Decals are painted through the car (liverydecal.ts), so they carry on over
// UV seams. Each layer has a finish (gloss/matte/metallic) sent as a mask.
// Our own skins can be reopened, updated (with a backup), duplicated and
// deleted. The UV layout exports as a template PNG; a finished PNG imports
// as the paint.
//
// The maths is liverymodel.ts; the server side crates/server/src/livery.rs.

import { pageHead } from './pagehead';
import {
  drag, FINISH_COLOR, FINISH_LABEL, finishLook, finishOf, grab, handles, History, isProjected, KIND_LABEL, layerLabel, loadProject, newId, newLayer, newProject, paintParts, parseMesh, pick,
  projKey, prune, restore, skinId, snapshot, uploadBytes, uvEdges, type CarInfo, type Finish, type Handle, type Kind, type Layer, type MeshPart, type Project, type Pt,
} from './liverymodel';
import { applyBleed, bleedMap, bleedRadius, decalExt, decalFrame, decalKey, isDecal, mirrorFrame, twinLayer } from './liverydecal';
import { baseFillKey, drawDecalShape, FONTS, loadFonts, newFill } from './liveryfill';
import { blendTexel, BrushIndex, dabsBetween, mirrorDab, rasterStrokes, roundDab, type Dab } from './liverybrush';
import { bounds, PATTERN_LABEL, PATTERNS, PLATE_ASPECT, PLATE_LABEL, rgb, type Fill, type FillType, type Pair, type Pattern, type Plate, type Stroke } from './liverymodel';
import type { CarHit, Livery3d } from './livery3d';
import { loadDetail, weightCanvas, type DetailLook } from './liverydetail';
import './livery.css';
import './liveryphase4.css';

interface AcCarLite { id: string; name: string; brand: string; class: string; skin: string; skins: number }

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}


/** Quick class colours for an endurance plate (plain colours, no series' marks). */
const CLASS_COLOURS: Array<[string, string]> = [['Red', '#e0262b'], ['Blue', '#1d5fd8'], ['Orange', '#f08a1c'], ['Green', '#1f9d55'], ['White', '#f2f2f2']];

/** A layer with a box on the texture to move, scale and turn (decals, not stripes, brush or an imported paint). */
const boxed = (l: Layer) => !isProjected(l.kind) && l.kind !== 'brush' && !l.sheet;

const store = (car: string) => `laptrace.livery.v1.${car}`;
const carImage = (car: string, skin: string) => `/api/ac/image/car/${encodeURIComponent(car)}/${encodeURIComponent(skin)}`;

async function json<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error((await r.text()) || `${url}: HTTP ${r.status}`);
  return r.json() as Promise<T>;
}

function image(src: string): Promise<HTMLImageElement> {
  return new Promise((ok, bad) => {
    const i = new Image();
    i.onload = () => ok(i);
    i.onerror = () => bad(new Error('could not load a picture'));
    i.src = src;
  });
}

export async function showLivery(app: HTMLElement) {
  const m = location.hash.match(/^#\/livery\/([^/?]+)/);
  if (!m) return showCars(app);
  if (m[1] === 'acc') return import('./accliv').then((a) => a.showAccLivery(app)); // ACC mode (accliv.ts)
  if (m[1] === 'evo') return import('./evoliv').then((a) => a.showEvoLivery(app)); // EVO mode (evoliv.ts)
  return showEditor(app, decodeURIComponent(m[1]));
}

// ------------------------------------------------------------------ car picker

async function showCars(app: HTMLElement) {
  const head = pageHead({ title: 'Livery editor', sub: 'Paint a skin for an Assetto Corsa car. It is installed as a new skin; existing skins are never changed.', actions: [el('a', { class: 'btn ghost', href: '#/livery/acc' }, 'ACC liveries'), el('a', { class: 'btn ghost', href: '#/livery/evo' }, 'EVO liveries')] });
  app.replaceChildren(head, el('p', { class: 'muted' }, 'Loading AC cars…'));
  let cars: AcCarLite[];
  try {
    cars = (await json<{ cars: AcCarLite[] }>('/api/ac/launch')).cars;
  } catch (e) {
    app.replaceChildren(head, el('p', { class: 'error' }, `${e instanceof Error ? e.message : e}`));
    return;
  }
  const q = el('input', { type: 'search', placeholder: 'Find a car', class: 'lv-find' }) as HTMLInputElement;
  const grid = el('div', { class: 'lv-cars' });
  const draw = () => {
    const s = q.value.trim().toLowerCase();
    const list = cars.filter((c) => !s || `${c.name} ${c.brand} ${c.class} ${c.id}`.toLowerCase().includes(s));
    // Kunos cars first: their models always read
    list.sort((a, b) => Number(!a.id.startsWith('ks_')) - Number(!b.id.startsWith('ks_')) || a.name.localeCompare(b.name));
    grid.replaceChildren(...list.slice(0, 120).map((c) => {
      const img = el('img', { src: carImage(c.id, c.skin), alt: '', loading: 'lazy' });
      img.onerror = () => img.remove();
      return el('a', { class: 'lv-car', href: `#/livery/${encodeURIComponent(c.id)}` }, el('div', { class: 'lv-car-pic' }, img), el('div', { class: 'lv-car-t' }, c.name), el('div', { class: 'muted' }, `${c.skins} skin${c.skins === 1 ? '' : 's'}`));
    }));
    if (!list.length) grid.append(el('p', { class: 'muted' }, 'No car matches.'));
  };
  q.oninput = draw;
  draw();
  app.replaceChildren(head, el('div', { class: 'lv-pick' }, q, grid));
  q.focus();
}

// ------------------------------------------------------------------ editor

async function showEditor(app: HTMLElement, car: string) {
  const crumbs = [{ label: 'Livery', href: '#/livery' }, { label: car }];
  app.replaceChildren(pageHead({ title: 'Livery editor', crumbs }), el('p', { class: 'muted' }, 'Reading the car…'));
  let info: CarInfo;
  try {
    info = await json<CarInfo>(`/api/livery/car/${encodeURIComponent(car)}`);
  } catch (e) {
    app.replaceChildren(pageHead({ title: 'Livery editor', crumbs }), el('p', { class: 'error' }, `${e instanceof Error ? e.message : e}`), el('a', { href: '#/livery' }, 'Pick another car'));
    return;
  }
  if (!info.livery) {
    app.replaceChildren(pageHead({ title: 'Livery editor', crumbs }), el('p', { class: 'error' }, 'This car has no paint texture a skin can replace.'), el('a', { href: '#/livery' }, 'Pick another car'));
    return;
  }
  const firstBase = info.skins.find((s) => !s.ours)?.id ?? info.skins[0]?.id ?? '';
  let p: Project = loadProject(localStorage.getItem(store(car)), car) ?? newProject(car, info.livery, firstBase);
  if (!info.textures.some((t) => t.name === p.texture)) p.texture = info.livery;
  if (!info.skins.some((s) => s.id === p.base)) p.base = firstBase;

  const [meshBuf, mod] = await Promise.all([
    fetch(`/api/livery/mesh/${encodeURIComponent(car)}?model=${encodeURIComponent(info.preview)}`).then((r) => (r.ok ? r.arrayBuffer() : Promise.reject(new Error(`mesh: HTTP ${r.status}`)))),
    import('./livery3d'),
    loadFonts(),
  ]).catch((e) => { app.append(el('p', { class: 'error' }, `${e instanceof Error ? e.message : e}`)); throw e; });
  const parts: MeshPart[] = parseMesh(meshBuf);
  const paintPartsList = paintParts(parts, p.texture);

  const texInfo = () => info.textures.find((t) => t.name === p.texture) ?? info.textures[0];
  const W = Math.min(4096, texInfo().w || 2048), H = Math.min(4096, texInfo().h || 2048);
  const aspect = W / H;

  // ---- the paint canvas and what it is made of
  const paint = el('canvas') as HTMLCanvasElement;
  paint.width = W;
  paint.height = H;
  const pctx = paint.getContext('2d', { willReadFrequently: false })!;
  let orig: HTMLImageElement | null = null;
  let shade: HTMLCanvasElement | null = null;
  let detail: DetailLook | null = null;
  const pics = new Map<string, HTMLImageElement>();
  const projCache = new Map<string, { key: string; canvas: HTMLCanvasElement }>();
  let view3d: Livery3d | null = null;

  /** The base skin's shading: its brightness, stretched so the median (the body colour) is white. */
  const makeShade = (img: HTMLImageElement): HTMLCanvasElement => {
    const c = el('canvas') as HTMLCanvasElement;
    c.width = W;
    c.height = H;
    const x = c.getContext('2d', { willReadFrequently: true })!;
    x.drawImage(img, 0, 0, W, H);
    const d = x.getImageData(0, 0, W, H);
    const hist = new Uint32Array(256);
    const lum = new Uint8Array(W * H);
    for (let i = 0; i < W * H; i++) {
      const l = (d.data[i * 4] * 0.299 + d.data[i * 4 + 1] * 0.587 + d.data[i * 4 + 2] * 0.114) | 0;
      lum[i] = l;
      hist[l]++;
    }
    let acc = 0, top = 255;
    for (let v = 255; v >= 0; v--) { acc += hist[v]; if (acc > W * H * 0.5) { top = Math.max(16, v); break; } }
    for (let i = 0; i < W * H; i++) {
      const v = Math.min(255, (lum[i] * 255) / top);
      d.data[i * 4] = d.data[i * 4 + 1] = d.data[i * 4 + 2] = v;
      d.data[i * 4 + 3] = 255;
    }
    x.putImageData(d, 0, 0);
    return c;
  };

  const loadBase = async () => {
    orig = null;
    shade = null;
    try {
      orig = await image(`/api/livery/texture/${encodeURIComponent(car)}/${encodeURIComponent(p.base)}/${encodeURIComponent(p.texture)}`);
      shade = makeShade(orig);
    } catch { say('Could not read the base skin’s paint: painting on a plain colour.', true); }
    detail = await loadDetail(car, p.base, p.texture);
  };

  const projected = (l: Layer): HTMLCanvasElement | null => {
    if (!view3d) return null;
    const key = projKey(l);
    const c = projCache.get(l.id);
    if (c && c.key === key) return c.canvas;
    const canvas = c?.canvas ?? (el('canvas') as HTMLCanvasElement);
    canvas.width = W;
    canvas.height = H;
    canvas.getContext('2d')!.putImageData(new ImageData(view3d.project(l, W, H) as Uint8ClampedArray<ArrayBuffer>, W, H), 0, 0);
    projCache.set(l.id, { key, canvas });
    return canvas;
  };

  /** A decal's shape, centred on the origin, w x h pixels (rotation and mirror are the caller's). */
  const drawShape = (x: CanvasRenderingContext2D, l: Layer, w: number, h: number) => drawDecalShape(x, l, w, h, (id) => pics.get(id));

  /** A decal's picture, upright and unmirrored, covering its box times decalExt. */
  const decalPicture = (l: Layer): HTMLCanvasElement => {
    const ext = decalExt(l);
    const pw = l.w * W * ext, ph = l.h * H * ext;
    const k = Math.min(4, 2048 / Math.max(pw, ph), Math.max(1, 96 / Math.min(pw, ph)));
    const c = el('canvas') as HTMLCanvasElement;
    c.width = Math.max(1, Math.round(pw * k));
    c.height = Math.max(1, Math.round(ph * k));
    const x = c.getContext('2d')!;
    x.translate(c.width / 2, c.height / 2);
    drawShape(x, l, (c.width / ext), (c.height / ext));
    return c;
  };

  // a decal is painted through the car unless it is being dragged (then flat, fast) or has no plane
  let liveId: string | null = null;
  let dragging = false;
  const frames = new Map<string, { key: string; f: ReturnType<typeof decalFrame> }>();
  const frameOf = (l: Layer) => {
    const key = JSON.stringify([l.x, l.y, l.w, l.h, l.kind, l.outline]);
    const c = frames.get(l.id);
    if (c && c.key === key) return c.f;
    const f = decalFrame(paintPartsList, l);
    frames.set(l.id, { key, f });
    return f;
  };
  const decalCanvas = (l: Layer): HTMLCanvasElement | null => {
    if (!view3d || liveId === l.id || !isDecal(l)) return null;
    const key = decalKey(l, W, H);
    const c = projCache.get(l.id);
    if (c && c.key === key) return c.canvas;
    const f = frameOf(l);
    if (!f) return null;
    const canvas = c?.canvas ?? (el('canvas') as HTMLCanvasElement);
    canvas.width = W;
    canvas.height = H;
    // a pair: also from the frame mirrored across the car's centre plane
    const twin = l.pair ? { l: twinLayer(l), f: mirrorFrame(f, centreX) } : undefined;
    canvas.getContext('2d')!.putImageData(new ImageData(view3d.projectDecal(l, f, decalPicture(l), W, H, twin) as Uint8ClampedArray<ArrayBuffer>, W, H), 0, 0);
    projCache.set(l.id, { key, canvas });
    return canvas;
  };

  // ---- brush layers: their strokes rastered on the CPU (liverybrush.ts), kept per layer
  const paintB = bounds(paintPartsList);
  /** The car's centre plane, for mirrored pairs and symmetric strokes. */
  const centreX = Number.isFinite(paintB[0][0]) ? (paintB[0][0] + paintB[0][1]) / 2 : 0;
  let brushIx: BrushIndex | null = null;
  const brushIndex = () => (brushIx ??= new BrushIndex(paintPartsList, W, H, centreX));
  let brushCov: Uint8Array | null = null;
  interface BrushRaster { strokes: Stroke[]; rgba: Uint8ClampedArray; img: ImageData; canvas: HTMLCanvasElement }
  const brushCache = new Map<string, BrushRaster>();
  /** A brush layer's raster, re-rastered when its strokes changed (undo, redo, reopen). */
  const brushRaster = (l: Layer): BrushRaster => {
    const strokes = l.strokes ?? [];
    let c = brushCache.get(l.id);
    if (c && c.strokes === strokes) return c;
    if (!c) {
      const canvas = el('canvas') as HTMLCanvasElement;
      canvas.width = W;
      canvas.height = H;
      const rgba = new Uint8ClampedArray(W * H * 4);
      c = { strokes, rgba, img: new ImageData(rgba as Uint8ClampedArray<ArrayBuffer>, W, H), canvas };
      brushCache.set(l.id, c);
    }
    brushCov ??= new Uint8Array(W * H);
    rasterStrokes(brushIndex(), strokes, c.rgba, brushCov);
    c.strokes = strokes;
    c.canvas.getContext('2d')!.putImageData(c.img, 0, 0);
    return c;
  };
  const brushCanvas = (l: Layer) => brushRaster(l).canvas;

  // a stroke being painted: its dabs go straight into the layer's raster, over what was there when it began
  let stroke: { layer: string; s: Stroke; before: Uint8ClampedArray; last: Dab | null; touched: number[]; color: [number, number, number] } | null = null;
  const brushAt = (hit: CarHit) => {
    if (!stroke) return;
    const l = p.layers.find((x) => x.id === stroke!.layer);
    if (!l) return;
    const r = brushRaster(l), ix = brushIndex(), cov = brushCov!;
    const changed: number[] = [];
    for (const d0 of dabsBetween(stroke.last, roundDab([...hit.p, ...hit.n] as Dab), Math.max(0.002, stroke.s.r * 0.25))) {
      const d = roundDab(d0);
      stroke.s.p.push(...d);
      ix.dab(d, stroke.s.r, stroke.s.h, cov, changed);
      if (stroke.s.s) ix.dab(mirrorDab(d, centreX), stroke.s.r, stroke.s.h, cov, changed);
      stroke.last = d;
    }
    if (!changed.length) return;
    let x0 = W, y0 = H, x1 = -1, y1 = -1;
    for (const i of changed) {
      blendTexel(r.rgba, stroke.before, i, cov[i], stroke.s, stroke.color);
      const x = i % W, y = (i / W) | 0;
      if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y;
    }
    stroke.touched.push(...changed);
    r.canvas.getContext('2d')!.putImageData(r.img, 0, 0, x0, y0, x1 - x0 + 1, y1 - y0 + 1);
    dragging = true;
    redraw();
  };
  const brushEvent = (phase: 'down' | 'move' | 'up', hit: CarHit | null) => {
    const l = selected();
    if (phase === 'down') {
      if (!l || l.kind !== 'brush') return;
      const r = brushRaster(l);
      stroke = { layer: l.id, s: { c: l.color, r: l.size ?? 0.04, h: l.hard ?? 0.7, ...(l.erase ? { e: true } : {}), ...(l.sym ? { s: true } : {}), p: [] }, before: r.rgba.slice(), last: null, touched: [], color: rgb(l.color) };
      if (hit) brushAt(hit);
      return;
    }
    if (phase === 'move') { if (hit) brushAt(hit); else if (stroke) stroke.last = null; return; }
    // up: the stroke becomes part of the layer (one undo step)
    const done = stroke;
    stroke = null;
    if (!done) return;
    for (const i of done.touched) brushCov![i] = 0;
    if (!done.s.p.length) return;
    const lay = p.layers.find((x) => x.id === done.layer);
    if (!lay) return;
    const strokes = [...(lay.strokes ?? []), done.s];
    const r = brushCache.get(lay.id);
    if (r) r.strokes = strokes;
    setLayer(lay.id, (x) => ({ ...x, strokes }));
  };

  const drawLayer = (x: CanvasRenderingContext2D, l: Layer) => {
    if (!l.visible) return;
    x.save();
    x.globalAlpha = l.opacity;
    if (l.kind === 'brush') {
      x.drawImage(brushCanvas(l), 0, 0);
      x.restore();
      return;
    }
    const pc = isProjected(l.kind) ? projected(l) : decalCanvas(l);
    if (pc || isProjected(l.kind)) {
      if (pc) x.drawImage(pc, 0, 0);
      x.restore();
      return;
    }
    x.translate(l.x * W, l.y * H);
    x.rotate((l.rot * Math.PI) / 180);
    if (l.flip) x.scale(-1, 1);
    drawShape(x, l, l.w * W, l.h * H);
    x.restore();
  };

  // ---- finish: the mask the server reads (R gloss, G matte, B metallic), and the 3D look from it
  /** The finish mask at `scale` of the paint's size. */
  const finishMask = (scale: number): HTMLCanvasElement => {
    const c = el('canvas') as HTMLCanvasElement;
    c.width = Math.max(1, Math.round(W * scale));
    c.height = Math.max(1, Math.round(H * scale));
    const x = c.getContext('2d')!;
    x.fillStyle = FINISH_COLOR[p.finish];
    x.fillRect(0, 0, c.width, c.height);
    const scratch = el('canvas') as HTMLCanvasElement;
    scratch.width = c.width;
    scratch.height = c.height;
    const sx = scratch.getContext('2d')!;
    for (const l of p.layers) {
      if (!l.visible) continue;
      sx.setTransform(1, 0, 0, 1, 0, 0);
      sx.globalCompositeOperation = 'source-over';
      sx.clearRect(0, 0, c.width, c.height);
      sx.setTransform(scale, 0, 0, scale, 0, 0);
      drawLayer(sx, l);
      // its shape in the finish's colour
      sx.setTransform(1, 0, 0, 1, 0, 0);
      sx.globalCompositeOperation = 'source-in';
      sx.fillStyle = FINISH_COLOR[finishOf(l, p)];
      sx.fillRect(0, 0, c.width, c.height);
      x.drawImage(scratch, 0, 0);
    }
    // the finish bleeds over the seams as the paint does, so the edges keep their shine
    if (scale === 1 && bleed) {
      const d = x.getImageData(0, 0, c.width, c.height);
      applyBleed(d.data, bleed);
      x.putImageData(d, 0, 0);
    }
    return c;
  };
  const usesFinish = () => p.finish !== 'base' || p.layers.some((l) => l.visible && l.finish && l.finish !== 'base');
  const finishPreview = () => {
    if (!view3d) return;
    const mask = usesFinish() ? finishMask(Math.min(1, 1024 / Math.max(W, H))) : null;
    view3d.setDetail(detail ? { img: detail.img, mult: detail.mult, weight: weightCanvas(mask, detail.alpha) } : null);
    if (!mask) { view3d.setFinish(null); return; }
    const c = mask;
    const x = c.getContext('2d', { willReadFrequently: true })!;
    const d = x.getImageData(0, 0, c.width, c.height);
    for (let i = 0; i < d.data.length; i += 4) {
      const [r, m] = finishLook(d.data[i], d.data[i + 1], d.data[i + 2]);
      d.data[i] = 0; d.data[i + 1] = Math.round(r * 255); d.data[i + 2] = Math.round(m * 255); d.data[i + 3] = 255;
    }
    x.putImageData(d, 0, 0);
    view3d.setFinish(c);
  };

  // ---- seam bleed: texels just outside the islands copy the island's edge
  let bleed: Int32Array | null = null;
  const makeBleed = () => {
    if (!view3d) return;
    const cov = view3d.coverage(W, H);
    const m = new Uint8Array(W * H);
    for (let i = 0; i < W * H; i++) m[i] = cov[i * 4 + 3] > 127 ? 1 : 0;
    bleed = bleedMap(m, W, H, bleedRadius(W, H));
  };

  // the base's gradient or pattern, painted in the car's space by the GPU
  let baseFill: { key: string; canvas: HTMLCanvasElement } | null = null;
  const baseFillCanvas = (): HTMLCanvasElement | null => {
    const f = p.baseFill;
    if (!view3d || !f || f.type === 'solid') return null;
    const key = baseFillKey(f);
    if (baseFill?.key === key) return baseFill.canvas;
    const canvas = baseFill?.canvas ?? (el('canvas') as HTMLCanvasElement);
    canvas.width = W;
    canvas.height = H;
    canvas.getContext('2d')!.putImageData(new ImageData(view3d.projectFill(f, W, H) as Uint8ClampedArray<ArrayBuffer>, W, H), 0, 0);
    baseFill = { key, canvas };
    return canvas;
  };

  const compose = () => {
    pctx.save();
    pctx.globalAlpha = 1;
    pctx.globalCompositeOperation = 'source-over';
    pctx.fillStyle = p.baseColor;
    pctx.fillRect(0, 0, W, H);
    const bf = baseFillCanvas();
    if (bf) pctx.drawImage(bf, 0, 0);
    if (orig && p.keep > 0) {
      pctx.globalAlpha = p.keep;
      pctx.drawImage(orig, 0, 0, W, H);
    }
    pctx.restore();
    for (const l of p.layers) drawLayer(pctx, l);
    if (shade && p.details > 0) {
      pctx.save();
      pctx.globalCompositeOperation = 'multiply';
      pctx.globalAlpha = p.details;
      pctx.drawImage(shade, 0, 0);
      pctx.restore();
    }
    if (bleed && !dragging) {
      const d = pctx.getImageData(0, 0, W, H);
      applyBleed(d.data, bleed);
      pctx.putImageData(d, 0, 0);
    }
    view3d?.paintChanged();
    drawUv();
  };
  let queued = false;
  const redraw = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => { queued = false; compose(); });
  };

  // ---- state, undo, saving
  let sel: string | null = null;
  const hist = new History(snapshot(p));
  const selected = () => p.layers.find((l) => l.id === sel) ?? null;
  let saveT: number | undefined;
  const save = () => {
    clearTimeout(saveT);
    saveT = window.setTimeout(() => {
      try { localStorage.setItem(store(car), JSON.stringify(prune(p))); keepNote.textContent = ''; } catch { keepNote.textContent = 'Too big to keep in this browser (pictures): install it to keep it.'; }
    }, 300);
  };
  /** A finished change: undo point, save, redraw, panel. */
  const commit = () => {
    dragging = false;
    liveId = null;
    finishPreview();
    hist.push(snapshot(p));
    save();
    redraw();
    drawPanel();
  };
  const undo = () => { const s = hist.undo(); if (s) { p = restore(p, s); after(); } };
  const redo = () => { const s = hist.redo(); if (s) { p = restore(p, s); after(); } };
  const after = () => { dragging = false; liveId = null; finishPreview(); save(); redraw(); drawPanel(); };
  const setLayer = (id: string, f: (l: Layer) => Layer, done = true) => {
    p = { ...p, layers: p.layers.map((l) => (l.id === id ? f(l) : l)) };
    if (done) commit(); else { dragging = true; liveId = id; redraw(); }
  };

  // ---- views
  const views = el('div', { class: 'lv-views' });
  const uvBox = el('div', { class: 'lv-uv' });
  const uvc = el('canvas', { class: 'lv-uvc' }) as HTMLCanvasElement;
  uvBox.append(uvc);
  const edges = uvEdges(paintPartsList);
  const wire = new Path2D();
  for (let i = 0; i < edges.length; i += 4) {
    wire.moveTo(edges[i], edges[i + 1]);
    wire.lineTo(edges[i + 2], edges[i + 3]);
  }
  let zoom = 1, pan: Pt = { x: 0, y: 0 };
  let showWire = true;
  const uvRect = () => {
    const r = uvc.getBoundingClientRect();
    const s = Math.min(r.width / aspect, r.height) * zoom; // pixels per texture unit of height
    return { r, sx: s * aspect, sy: s, ox: (r.width - s * aspect) / 2 + pan.x, oy: (r.height - s) / 2 + pan.y };
  };
  const toTex = (e: { clientX: number; clientY: number }): Pt => {
    const { r, sx, sy, ox, oy } = uvRect();
    return { x: (e.clientX - r.left - ox) / sx, y: (e.clientY - r.top - oy) / sy };
  };
  function drawUv() {
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const { r, sx, sy, ox, oy } = uvRect();
    if (!r.width) return;
    if (uvc.width !== Math.round(r.width * dpr) || uvc.height !== Math.round(r.height * dpr)) {
      uvc.width = Math.round(r.width * dpr);
      uvc.height = Math.round(r.height * dpr);
    }
    const x = uvc.getContext('2d')!;
    x.setTransform(dpr, 0, 0, dpr, 0, 0);
    x.clearRect(0, 0, r.width, r.height);
    x.imageSmoothingQuality = 'high';
    x.drawImage(paint, ox, oy, sx, sy);
    x.setTransform(dpr * sx, 0, 0, dpr * sy, dpr * ox, dpr * oy);
    if (showWire) {
      x.lineWidth = 1 / sy;
      x.strokeStyle = 'rgba(0, 200, 255, 0.35)';
      x.stroke(wire);
    }
    x.lineWidth = 1 / sy;
    x.strokeStyle = 'rgba(255,255,255,0.25)';
    x.strokeRect(0, 0, 1, 1);
    const l = selected();
    if (l && boxed(l)) {
      const h = handles(l, aspect, 14 / sy);
      x.setTransform(dpr, 0, 0, dpr, 0, 0);
      const P = (q: Pt): [number, number] => [ox + q.x * sx, oy + q.y * sy];
      x.strokeStyle = '#4c9aff';
      x.lineWidth = 1.5;
      x.beginPath();
      h.corners.forEach((c, i) => (i ? x.lineTo(...P(c)) : x.moveTo(...P(c))));
      x.closePath();
      const top = P({ x: (h.corners[0].x + h.corners[1].x) / 2, y: (h.corners[0].y + h.corners[1].y) / 2 });
      x.moveTo(...top);
      x.lineTo(...P(h.rotate));
      x.stroke();
      x.fillStyle = '#ffffff';
      for (const c of [...h.corners, h.rotate]) {
        x.beginPath();
        x.arc(...P(c), 5, 0, Math.PI * 2);
        x.fill();
        x.stroke();
      }
    }
  }

  // pointer: grab a handle of the selected decal, else pick a decal, else pan
  let action: { h: Handle | 'pan'; from: Pt; start: Layer | null; client: Pt; pan: Pt } | null = null;
  uvc.addEventListener('pointerdown', (e) => {
    const t = toTex(e);
    const { sy } = uvRect();
    const r = 12 / sy;
    let l = selected();
    let h: Handle | null = l && boxed(l) ? grab(l, t, aspect, r) : null;
    if (!h) {
      const hit = pick(p.layers, t, aspect);
      if (hit) { sel = hit.id; l = hit; h = 'move'; drawPanel(); }
    }
    uvc.setPointerCapture(e.pointerId);
    action = h && l ? { h, from: t, start: l, client: { x: e.clientX, y: e.clientY }, pan } : { h: 'pan', from: t, start: null, client: { x: e.clientX, y: e.clientY }, pan };
    drawUv();
  });
  uvc.addEventListener('pointermove', (e) => {
    if (!action) return;
    if (action.h === 'pan') {
      if (zoom <= 1) return;
      pan = { x: action.pan.x + e.clientX - action.client.x, y: action.pan.y + e.clientY - action.client.y };
      drawUv();
      return;
    }
    const start = action.start!, h = action.h;
    setLayer(start.id, () => drag(start, h, action!.from, toTex(e), aspect, !e.shiftKey), false);
  });
  const endDrag = () => {
    if (action && action.h !== 'pan') commit();
    action = null;
  };
  uvc.addEventListener('pointerup', endDrag);
  uvc.addEventListener('pointercancel', endDrag);
  uvc.addEventListener('wheel', (e) => {
    e.preventDefault();
    const before = toTex(e);
    zoom = Math.max(1, Math.min(12, zoom * Math.exp(-e.deltaY * 0.0015)));
    if (zoom === 1) pan = { x: 0, y: 0 };
    else {
      const after = toTex(e);
      const { sx, sy } = uvRect();
      pan = { x: pan.x + (after.x - before.x) * sx, y: pan.y + (after.y - before.y) * sy };
    }
    drawUv();
  }, { passive: false });
  new ResizeObserver(() => drawUv()).observe(uvBox);

  const zoomBtn = (label: string, f: number) => {
    const b = el('button', { type: 'button', class: 'btn ghost sm' }, label);
    b.onclick = () => { zoom = f ? Math.max(1, Math.min(12, zoom * f)) : 1; if (zoom === 1) pan = { x: 0, y: 0 }; drawUv(); };
    return b;
  };
  const wireBtn = el('button', { type: 'button', class: 'btn ghost sm on' }, 'UV lines');
  wireBtn.onclick = () => { showWire = !showWire; wireBtn.classList.toggle('on', showWire); drawUv(); };
  const uvBar = el('div', { class: 'lv-bar' }, el('span', { class: 'lv-cap' }, `Paint · ${p.texture} · ${W}×${H}`), zoomBtn('−', 1 / 1.5), zoomBtn('Fit', 0), zoomBtn('+', 1.5), wireBtn);

  view3d = mod.createLivery3d(parts, p.texture, paint);
  view3d.onTap = ({ u, v, rot, flip }) => {
    const l = selected();
    if (l && boxed(l)) setLayer(l.id, (x) => ({ ...x, x: u, y: v, ...(rot == null ? {} : { rot, flip }) }));
    else say('Pick a shape, number, text or picture, then tap the car to put it there.');
  };
  view3d.onBrush = brushEvent;
  // a brush layer selected: the pointer paints the car, unless "Turn" is on
  let turning = false;
  const carHint = el('span', { class: 'hint' }, 'Drag to turn · tap to place the selected decal');
  const turnBtn = el('button', { type: 'button', class: 'btn ghost sm' }, 'Turn the car');
  turnBtn.onclick = () => { turning = !turning; brushMode(); };
  const brushMode = () => {
    const l = selected();
    const on = !!l && l.kind === 'brush' && l.visible;
    turnBtn.style.display = on ? '' : 'none';
    turnBtn.classList.toggle('on', turning);
    view3d!.setBrush(on && !turning ? Math.max(0.002, l!.size ?? 0.04) : null);
    carHint.textContent = on ? (turning ? 'Drag to turn · switch Turn off to paint' : `Painting${l!.erase ? ' (eraser)' : ''}${l!.sym ? ', both sides' : ''} · Turn to move the car`) : 'Drag to turn · tap to place the selected decal';
  };
  const looks = el('span', { class: 'lv-looks' }, ...([['home', '¾'], ['side', 'Side'], ['other', 'Other side'], ['top', 'Top'], ['front', 'Front']] as const).map(([v, t]) => {
    const b = el('button', { type: 'button', class: 'btn ghost sm', title: 'Look at the car from here' }, t);
    b.onclick = () => view3d!.look(v);
    return b;
  }));
  const carBox = el('div', { class: 'lv-carview' }, el('div', { class: 'lv-bar' }, el('span', { class: 'lv-cap' }, `3D · ${info.preview}`), carHint, turnBtn), view3d.stage, el('div', { class: 'lv-bar' }, looks));
  const uvView = el('div', { class: 'lv-uvview' }, uvBar, uvBox);

  // phones: one view at a time
  const tabs = el('div', { class: 'lv-tabs' });
  const showTab = (t: '3d' | 'uv') => {
    views.dataset.tab = t;
    tabs.querySelectorAll('button').forEach((b) => b.classList.toggle('on', (b as HTMLElement).dataset.t === t));
    drawUv();
  };
  for (const [t, label] of [['3d', '3D car'], ['uv', 'UV layout']] as const) {
    const b = el('button', { type: 'button', class: 'btn ghost sm', 'data-t': t }, label);
    b.onclick = () => showTab(t);
    tabs.append(b);
  }
  views.append(carBox, uvView);
  showTab('3d');

  // ---- panel
  const panel = el('aside', { class: 'lv-panel' });
  const msg = el('p', { class: 'lv-msg' });
  const keepNote = el('p', { class: 'hint' });
  const say = (t: string, bad = false) => { msg.textContent = t; msg.className = bad ? 'lv-msg error' : 'lv-msg'; };

  const field = (label: string, input: HTMLElement, note?: string) => el('label', { class: 'lv-f' }, el('span', {}, label), input, ...(note ? [el('span', { class: 'hint' }, note)] : []));
  const color = (v: string, set: (v: string) => void) => {
    const i = el('input', { type: 'color', value: v }) as HTMLInputElement;
    i.oninput = () => set(i.value);
    i.onchange = () => commit();
    return i;
  };
  /** A slider that redraws while dragged and records one undo step when let go. */
  const slider = (v: number, min: number, max: number, step: number, live: (v: number) => void, fmt: (v: number) => string = (x) => `${x}`) => {
    const i = el('input', { type: 'range', min: `${min}`, max: `${max}`, step: `${step}`, value: `${v}` }) as HTMLInputElement;
    const out = el('output', {}, fmt(v));
    i.oninput = () => { live(Number(i.value)); out.textContent = fmt(Number(i.value)); };
    i.onchange = () => commit();
    return el('span', { class: 'lv-sl' }, i, out);
  };
  const text = (v: string, set: (v: string) => void, attrs: Record<string, string> = {}) => {
    const i = el('input', { type: 'text', value: v, ...attrs }) as HTMLInputElement;
    i.oninput = () => set(i.value);
    i.onchange = () => commit();
    return i;
  };
  const btn = (label: string, f: () => void, cls = 'btn ghost sm', title = '') => {
    const b = el('button', { type: 'button', class: cls, ...(title ? { title } : {}) }, label);
    b.onclick = f;
    return b;
  };
  const live = (f: (l: Layer) => Layer) => { const l = selected(); if (l) setLayer(l.id, f, false); };
  const setP = (f: (p: Project) => Project, done = false) => { p = f(p); if (done) commit(); else { dragging = true; redraw(); } };
  const pct = (v: number) => `${Math.round(v * 100)}%`;
  const m = (v: number) => `${v.toFixed(2)} m`;

  /** A number on a plate: its box set to the plate's shape (in pixels), keeping its width. */
  const withPlate = (l: Layer, plate: Plate | undefined): Layer => {
    if (!plate) return { ...l, plate: undefined, outline: l.outline || 0.06 };
    return { ...l, plate, h: (l.w * W) / (H * PLATE_ASPECT[plate]), plateColor: l.plateColor ?? '#ffffff', classColor: l.classColor ?? '#e0262b', ...(l.plate ? {} : { color: '#111111', outline: 0 }) };
  };
  const addLayer = (kind: Kind, img?: { id: string; aspect: number }, plate?: Plate) => {
    let l = { ...newLayer(kind, img?.aspect ?? 1), ...(img ? { img: img.id } : {}) };
    if (kind === 'number' && p.number) l.text = p.number;
    if (plate) l = withPlate(l, plate);
    p = { ...p, layers: [...p.layers, l] };
    sel = l.id;
    turning = false;
    commit();
    if (kind === 'brush') say('Paint on the 3D car. Size, hardness, eraser and both sides are below.');
    else if (!isProjected(kind)) say('Drag it on the UV layout, or tap the car to put it there.');
  };
  const file = el('input', { type: 'file', accept: 'image/png,image/jpeg,image/webp,image/svg+xml', hidden: '' }) as HTMLInputElement;
  file.onchange = async () => {
    const f = file.files?.[0];
    file.value = '';
    if (!f) return;
    try {
      const src = await new Promise<string>((ok, bad) => { const r = new FileReader(); r.onload = () => ok(String(r.result)); r.onerror = () => bad(r.error); r.readAsDataURL(f); });
      let img = await image(src);
      // keep pictures to 2048 px: they are stored with the project
      let url = src;
      const big = Math.max(img.naturalWidth, img.naturalHeight);
      if (big > 2048 || f.type === 'image/svg+xml') {
        const s = Math.min(1, 2048 / Math.max(1, big));
        const c = el('canvas') as HTMLCanvasElement;
        c.width = Math.max(1, Math.round((img.naturalWidth || 1024) * s));
        c.height = Math.max(1, Math.round((img.naturalHeight || 1024) * s));
        c.getContext('2d')!.drawImage(img, 0, 0, c.width, c.height);
        url = c.toDataURL('image/png');
        img = await image(url);
      }
      const id = newId();
      p.images[id] = url;
      pics.set(id, img);
      addLayer('image', { id, aspect: (img.naturalWidth || 1) / (img.naturalHeight || 1) });
    } catch (e) { say(`${e instanceof Error ? e.message : e}`, true); }
  };

  const move = (id: string, d: number) => {
    const i = p.layers.findIndex((l) => l.id === id), j = i + d;
    if (i < 0 || j < 0 || j >= p.layers.length) return;
    const layers = [...p.layers];
    [layers[i], layers[j]] = [layers[j], layers[i]];
    p = { ...p, layers };
    commit();
  };
  const remove = (id: string) => { p = { ...p, layers: p.layers.filter((l) => l.id !== id) }; projCache.delete(id); brushCache.delete(id); if (sel === id) sel = null; commit(); };
  const duplicate = (id: string) => {
    const l = p.layers.find((x) => x.id === id);
    if (!l) return;
    const c = { ...l, id: newId(), x: Math.min(0.98, l.x + 0.03), y: Math.min(0.98, l.y + 0.03) };
    const i = p.layers.indexOf(l);
    p = { ...p, layers: [...p.layers.slice(0, i + 1), c, ...p.layers.slice(i + 1)] };
    sel = c.id;
    commit();
  };

  const props = (l: Layer): HTMLElement[] => {
    const out: HTMLElement[] = [];
    if (l.kind === 'brush') return brushProps(l);
    const shaped = l.kind === 'rect' || l.kind === 'circle';
    if (l.kind !== 'image' && !(shaped && l.fill && l.fill.type !== 'solid')) out.push(field(l.kind === 'number' && l.plate ? 'Number colour' : 'Colour', color(l.color, (v) => live((x) => ({ ...x, color: v }))), ''));
    if (shaped) out.push(...fillEditor(l.fill, l.color, false, (f, done) => setLayer(l.id, (x) => ({ ...x, fill: f }), done)));
    if (l.kind === 'number' || l.kind === 'text') {
      out.push(field(l.kind === 'number' ? 'Number' : 'Text', text(l.text ?? '', (v) => live((x) => ({ ...x, text: v })), l.kind === 'number' ? { inputmode: 'numeric', maxlength: '4' } : { maxlength: '40' })));
      const fs = el('select') as HTMLSelectElement;
      for (const f of FONTS) fs.append(el('option', { value: f.id }, f.label));
      fs.value = l.font ?? FONTS[0].id;
      fs.onchange = () => setLayer(l.id, (x) => ({ ...x, font: fs.value }));
      out.push(field('Font', fs));
      if (l.kind === 'number') {
        const ps = el('select') as HTMLSelectElement;
        ps.append(el('option', { value: '' }, 'None'));
        for (const k of Object.keys(PLATE_LABEL) as Plate[]) ps.append(el('option', { value: k }, PLATE_LABEL[k]));
        ps.value = l.plate ?? '';
        ps.onchange = () => setLayer(l.id, (x) => withPlate(x, (ps.value || undefined) as Plate | undefined));
        out.push(field('Plate', ps));
        if (l.plate) out.push(field('Plate colour', color(l.plateColor ?? '#ffffff', (v) => live((x) => ({ ...x, plateColor: v })))));
        if (l.plate === 'endurance') {
          const cc = color(l.classColor ?? '#e0262b', (v) => live((x) => ({ ...x, classColor: v })));
          const chips = el('span', { class: 'lv-chips' }, ...CLASS_COLOURS.map(([name, c]) => {
            const b = btn('', () => setLayer(l.id, (x) => ({ ...x, classColor: c })), 'lv-chip', name);
            b.style.background = c;
            return b;
          }));
          out.push(field('Class colour', el('span', { class: 'lv-row' }, cc, chips)));
        }
      }
      out.push(field('Outline', color(l.color2, (v) => live((x) => ({ ...x, color2: v })))));
      out.push(field('Outline width', slider(l.outline ?? 0, 0, 0.2, 0.01, (v) => live((x) => ({ ...x, outline: v })), pct)));
    }
    if (l.kind === 'stripes') {
      out.push(field('Stripes', slider(l.count ?? 1, 1, 5, 1, (v) => live((x) => ({ ...x, count: v })))));
      out.push(field('Width', slider(l.width ?? 0.2, 0.02, 0.8, 0.01, (v) => live((x) => ({ ...x, width: v })), m)));
      out.push(field('Gap', slider(l.gap ?? 0, 0, 0.5, 0.01, (v) => live((x) => ({ ...x, gap: v })), m)));
      out.push(field('Off centre', slider(l.offset ?? 0, -1, 1, 0.01, (v) => live((x) => ({ ...x, offset: v })), m)));
    }
    if (l.kind === 'band') {
      out.push(field('Bottom', slider(l.y0 ?? 0.3, 0, 1, 0.01, (v) => live((x) => ({ ...x, y0: Math.min(v, x.y1 ?? 1) })), pct)));
      out.push(field('Top', slider(l.y1 ?? 0.5, 0, 1, 0.01, (v) => live((x) => ({ ...x, y1: Math.max(v, x.y0 ?? 0) })), pct)));
      const s = el('select') as HTMLSelectElement;
      for (const [v, t] of [['0', 'Both sides'], ['1', 'One side'], ['-1', 'Other side']]) s.append(el('option', { value: v }, t));
      s.value = `${l.side ?? 0}`;
      s.onchange = () => setLayer(l.id, (x) => ({ ...x, side: Number(s.value) }));
      out.push(field('Sides', s));
    }
    if (!isProjected(l.kind) && !l.sheet) {
      out.push(field('Size', slider(Math.max(l.w, l.h), 0.005, 1, 0.005, (v) => live((x) => { const k = v / Math.max(x.w, x.h); return { ...x, w: x.w * k, h: x.h * k }; }), pct)));
      if (l.kind === 'rect' || l.kind === 'circle' || l.kind === 'text') out.push(field('Stretch', slider(l.w / l.h, 0.1, 12, 0.05, (v) => live((x) => { const a = Math.sqrt(x.w * x.h); return { ...x, w: a * Math.sqrt(v), h: a / Math.sqrt(v) }; }), (x) => `${x.toFixed(2)}:1`)));
      out.push(field('Angle', slider(l.rot, -180, 180, 1, (v) => live((x) => ({ ...x, rot: v })), (x) => `${x}°`)));
      const mir = el('input', { type: 'checkbox' }) as HTMLInputElement;
      mir.checked = !!l.flip;
      mir.onchange = () => setLayer(l.id, (x) => ({ ...x, flip: mir.checked }));
      out.push(field('Mirror', mir, 'Set by a tap on the car where that side of the body is mapped mirrored.'));
      const pr = el('select') as HTMLSelectElement;
      for (const [v, t] of [['', 'This side only'], ['readable', 'Both sides, readable'], ['mirror', 'Both sides, mirrored']]) pr.append(el('option', { value: v }, t));
      pr.value = l.pair ?? '';
      pr.onchange = () => setLayer(l.id, (x) => ({ ...x, pair: (pr.value || undefined) as Pair | undefined }));
      out.push(field('Both sides', pr, 'Also painted on the other side of the car. Readable keeps text the right way round; mirrored is its exact reflection.'));
      if (l.kind === 'rect') out.push(field('Corners', slider(l.round ?? 0, 0, 0.5, 0.01, (v) => live((x) => ({ ...x, round: v })), pct)));
    }
    out.push(field('Opacity', slider(l.opacity, 0, 1, 0.01, (v) => live((x) => ({ ...x, opacity: v })), pct)));
    out.push(field('Finish', finishSel(l.finish ?? 'base', (v) => setLayer(l.id, (x) => ({ ...x, finish: v })), p.finish === 'base' ? FINISH_LABEL.base : `As the base (${FINISH_LABEL[p.finish].toLowerCase()})`), 'How it shines in the game.'));
    return out;
  };

  /** Brush: colour, size, hardness, eraser, both sides; strokes are painted on the 3D car. */
  const brushProps = (l: Layer): HTMLElement[] => {
    const chk = (v: boolean, set: (v: boolean) => void) => {
      const i = el('input', { type: 'checkbox' }) as HTMLInputElement;
      i.checked = v;
      i.onchange = () => set(i.checked);
      return i;
    };
    const n = l.strokes?.length ?? 0;
    return [
      field('Colour', color(l.color, (v) => { const x = selected(); if (x) x.color = v; }), ''),
      field('Size', slider((l.size ?? 0.04) * 200, 0.5, 60, 0.5, (v) => { const x = selected(); if (x) { x.size = v / 200; brushMode(); } }, (v) => `${v} cm`), 'Brush width on the car.'),
      field('Hardness', slider(l.hard ?? 0.7, 0, 1, 0.05, (v) => { const x = selected(); if (x) x.hard = v; }, pct)),
      field('Eraser', chk(!!l.erase, (v) => setLayer(l.id, (x) => ({ ...x, erase: v }))), 'Takes this layer’s paint away.'),
      field('Both sides', chk(!!l.sym, (v) => setLayer(l.id, (x) => ({ ...x, sym: v }))), 'Each stroke is painted mirrored on the other side too.'),
      field('Opacity', slider(l.opacity, 0, 1, 0.01, (v) => live((x) => ({ ...x, opacity: v })), pct)),
      field('Finish', finishSel(l.finish ?? 'base', (v) => setLayer(l.id, (x) => ({ ...x, finish: v }))), 'How it shines in the game.'),
      el('div', { class: 'lv-adds' }, el('span', { class: 'hint' }, `${n} stroke${n === 1 ? '' : 's'} · undo takes the last one back`),
        ...(n ? [btn('Clear strokes', () => setLayer(l.id, (x) => ({ ...x, strokes: [] })))] : [])),
    ];
  };

  /** Solid, gradient or pattern: for a shape (in its box) or the base (in the car's space). */
  const fillEditor = (f: Fill | undefined, solid: string, base: boolean, set: (f: Fill | undefined, done: boolean) => void): HTMLElement[] => {
    const ts = el('select') as HTMLSelectElement;
    for (const [v, t] of [['solid', 'Solid'], ['linear', 'Gradient'], ['radial', 'Radial gradient'], ['pattern', 'Pattern']]) ts.append(el('option', { value: v }, t));
    const type = f?.type ?? 'solid';
    ts.value = type;
    ts.onchange = () => {
      const t = ts.value as FillType;
      set(t === 'solid' ? undefined : { ...newFill(t, solid), ...(f && f.type !== 'solid' ? { colors: f.colors.slice(0, t === 'pattern' ? 2 : 3), angle: f.angle, scale: f.scale } : {}), ...(t === 'pattern' && base ? { scale: 0.08 } : t === 'pattern' ? { scale: 0.12 } : {}), ...(t === 'linear' && base ? { angle: 0 } : {}) }, true);
    };
    const out = [field('Fill', ts, base && type !== 'solid' ? 'Painted on the car, not the texture: it runs across the panels.' : undefined)];
    if (!f || f.type === 'solid') return out;
    const liveF = (g: (f: Fill) => Fill) => set(g(f), false);
    const cols = el('span', { class: 'lv-row' }, ...f.colors.map((c, i) => color(c, (v) => { f.colors[i] = v; liveF((x) => ({ ...x, colors: [...x.colors] })); })));
    if (f.type !== 'pattern') {
      if (f.colors.length < 3) cols.append(btn('+', () => set({ ...f, colors: [...f.colors, '#ffffff'] }, true), 'btn ghost sm', 'A third colour'));
      else cols.append(btn('−', () => set({ ...f, colors: f.colors.slice(0, 2) }, true), 'btn ghost sm', 'Two colours'));
    }
    out.push(field(f.type === 'pattern' ? 'Colours' : 'Stops', cols));
    if (f.type === 'pattern') {
      const ps = el('select') as HTMLSelectElement;
      for (const k of PATTERNS) ps.append(el('option', { value: k }, PATTERN_LABEL[k]));
      ps.value = f.pattern ?? 'chequer';
      ps.onchange = () => set({ ...f, pattern: ps.value as Pattern, ...(ps.value === 'carbon' && f.pattern !== 'carbon' ? { colors: ['#141518', '#3b3f46'] } : {}) }, true);
      out.push(field('Pattern', ps));
      out.push(base
        ? field('Cell', slider(f.scale, 0.01, 0.5, 0.005, (v) => liveF((x) => ({ ...x, scale: v })), (v) => `${Math.round(v * 100)} cm`))
        : field('Cell', slider(f.scale, 0.02, 1, 0.01, (v) => liveF((x) => ({ ...x, scale: v })), pct), 'Of the shape’s height.'));
    }
    if (f.type !== 'radial') out.push(field(base ? 'Direction' : 'Angle', slider(f.angle, -180, 180, 5, (v) => liveF((x) => ({ ...x, angle: v })), (v) => `${v}°`), base && f.type === 'linear' ? '0° front to back, 90° bottom to top.' : undefined));
    return out;
  };

  const finishSel = (v: Finish, set: (v: Finish) => void, baseLabel = FINISH_LABEL.base) => {
    const s = el('select') as HTMLSelectElement;
    for (const f of ['base', 'gloss', 'matte', 'metallic'] as Finish[]) s.append(el('option', { value: f }, f === 'base' ? baseLabel : FINISH_LABEL[f]));
    s.value = v;
    s.onchange = () => set(s.value as Finish);
    return s;
  };

  const download = (c: HTMLCanvasElement, name: string) => c.toBlob((b) => {
    if (!b) return;
    const a = el('a', { href: URL.createObjectURL(b), download: name });
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 5000);
  }, 'image/png');
  const stem = () => `${car}_${p.texture.replace(/\.dds$/i, '')}`;

  /** The UV layout over the base skin's shading, at the paint's size: to paint in another program. */
  const template = () => {
    const c = el('canvas') as HTMLCanvasElement;
    c.width = W;
    c.height = H;
    const x = c.getContext('2d')!;
    x.fillStyle = '#ffffff';
    x.fillRect(0, 0, W, H);
    if (shade) x.drawImage(shade, 0, 0);
    x.setTransform(W, 0, 0, H, 0, 0);
    x.lineWidth = Math.max(1, W / 2048) / H;
    x.strokeStyle = 'rgba(0, 0, 0, 0.55)';
    x.stroke(wire);
    return c;
  };

  // a finished paint, painted elsewhere: one layer over the whole texture
  const sheetFile = el('input', { type: 'file', accept: 'image/png,image/jpeg', hidden: '' }) as HTMLInputElement;
  sheetFile.onchange = async () => {
    const f = sheetFile.files?.[0];
    sheetFile.value = '';
    if (!f) return;
    try {
      const src = await new Promise<string>((ok, bad) => { const r = new FileReader(); r.onload = () => ok(String(r.result)); r.onerror = () => bad(r.error); r.readAsDataURL(f); });
      let img = await image(src);
      let url = src;
      if (img.naturalWidth !== W || img.naturalHeight !== H) {
        const c = el('canvas') as HTMLCanvasElement;
        c.width = W;
        c.height = H;
        c.getContext('2d')!.drawImage(img, 0, 0, W, H);
        url = c.toDataURL('image/png');
        img = await image(url);
        say(`The picture was ${img.naturalWidth === W ? '' : 'resized '}to the paint's ${W}×${H}.`);
      }
      const id = newId();
      p.images[id] = url;
      pics.set(id, img);
      const l: Layer = { ...newLayer('image'), img: id, sheet: true, x: 0.5, y: 0.5, w: 1, h: 1 };
      p = { ...p, layers: [l, ...p.layers] };
      sel = l.id;
      commit();
      say('Imported as the bottom layer: layers above it still paint over it.');
    } catch (e) { say(`${e instanceof Error ? e.message : e}`, true); }
  };

  // ---- our skins: reopen, duplicate, delete
  const refresh = async () => { info = await json<CarInfo>(`/api/livery/car/${encodeURIComponent(car)}`); };
  const openSkin = async (id: string) => {
    try {
      const mark = await json<{ base?: string; texture?: string; project?: unknown }>(`/api/livery/skin/${encodeURIComponent(car)}/${encodeURIComponent(id)}`);
      const q = loadProject(JSON.stringify(mark.project ?? null), car);
      if (!q) throw new Error('This skin keeps no layers to open.');
      q.skin = id;
      if (mark.base && info.skins.some((x) => x.id === mark.base)) q.base = mark.base;
      if (q.texture !== p.texture) {
        // another texture: the editor starts again on it
        localStorage.setItem(store(car), JSON.stringify(prune(q)));
        await showEditor(app, car);
        return;
      }
      for (const [k, v] of Object.entries(q.images)) {
        if (!pics.has(k)) { try { pics.set(k, await image(v)); } catch { /* dropped */ } }
      }
      p = { ...q, images: { ...p.images, ...q.images } };
      projCache.clear();
      sel = null;
      await loadBase();
      commit();
      say(`Opened “${q.name}”. Undo brings back what was here.`);
    } catch (e) { say(`Not opened: ${e instanceof Error ? e.message : e}`, true); }
  };
  const duplicateSkin = async (id: string, name: string) => {
    const n = window.prompt('Name of the copy', `${name} copy`);
    if (!n?.trim()) return;
    try {
      const r = await fetch(`/api/livery/duplicate/${encodeURIComponent(car)}/${encodeURIComponent(id)}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ name: n.trim() }) });
      if (!r.ok) throw new Error(await r.text());
      const d = (await r.json()) as { id: string };
      await refresh();
      say(`Copied as “${n.trim()}” (${d.id}).`);
      drawPanel();
    } catch (e) { say(`Not copied: ${e instanceof Error ? e.message : e}`, true); }
  };
  const deleteSkin = async (id: string, name: string) => {
    if (!window.confirm(`Delete the skin “${name}” (${id})? It is moved to laptrace's backups, not erased.`)) return;
    try {
      const r = await fetch(`/api/livery/skin/${encodeURIComponent(car)}/${encodeURIComponent(id)}`, { method: 'DELETE' });
      if (!r.ok) throw new Error(await r.text());
      await refresh();
      if (p.skin === id) { p = { ...p, skin: undefined }; save(); }
      if (p.base === id) { p = { ...p, base: firstBase }; await loadBase(); finishPreview(); redraw(); }
      say(`Deleted “${name}”.`);
      drawPanel();
    } catch (e) { say(`Not deleted: ${e instanceof Error ? e.message : e}`, true); }
  };

  const install = async (b: HTMLButtonElement, replace?: string) => {
    if (!p.name.trim()) { say('Give the skin a name.', true); return; }
    b.disabled = true;
    say(replace ? 'Updating…' : 'Installing…');
    try {
      compose();
      const blob = (c: HTMLCanvasElement, type: string, q?: number) => new Promise<Blob>((ok, bad) => c.toBlob((x) => (x ? ok(x) : bad(new Error('could not encode'))), type, q));
      const bytes = async (x: Blob) => new Uint8Array(await x.arrayBuffer());
      const badge = el('canvas') as HTMLCanvasElement;
      badge.width = badge.height = 48;
      const bx = badge.getContext('2d')!;
      const accent = p.layers.find((l) => l.visible && l.kind !== 'image')?.color ?? p.baseColor;
      bx.fillStyle = p.baseColor;
      bx.beginPath(); bx.arc(24, 24, 22, 0, Math.PI * 2); bx.fill();
      bx.fillStyle = accent;
      bx.beginPath(); bx.arc(24, 24, 22, -Math.PI / 4, (Math.PI * 3) / 4); bx.fill();
      bx.strokeStyle = 'rgba(0,0,0,0.6)'; bx.lineWidth = 2;
      bx.beginPath(); bx.arc(24, 24, 22, 0, Math.PI * 2); bx.stroke();
      const fin = usesFinish() ? finishMask(1) : null;
      const [png, jpg, badgePng, finPng] = await Promise.all([
        blob(paint, 'image/png').then(bytes), view3d!.preview(1020, 574).then(bytes), blob(badge, 'image/png').then(bytes), fin ? blob(fin, 'image/png').then(bytes) : Promise.resolve(undefined),
      ]);
      const body = uploadBytes({ base: p.base, texture: p.texture, name: p.name.trim(), number: p.number, driver: p.driver, team: '', country: '', compress: p.compress, replace, project: { ...prune(p), skin: undefined } }, png, jpg, badgePng, finPng);
      const r = await fetch(`/api/livery/install/${encodeURIComponent(car)}`, { method: 'POST', body: body as Uint8Array<ArrayBuffer>, headers: { 'content-type': 'application/octet-stream' } });
      if (!r.ok) throw new Error(await r.text());
      const done = (await r.json()) as { id: string; path: string; backup?: string | null };
      await refresh();
      p = { ...p, skin: done.id };
      save();
      msg.className = 'lv-msg ok';
      msg.replaceChildren(`${replace ? 'Updated' : 'Installed as'} skin “${p.name.trim()}” (${done.id})${done.backup ? '; the old one is in the backups' : ''}. `, el('a', { href: '#/ac/launch' }, 'Pick it on Drive → AC'), '.');
      drawPanel();
    } catch (e) {
      say(`Not installed: ${e instanceof Error ? e.message : e}`, true);
    } finally { b.disabled = false; }
  };

  // a field's change (on blur) rebuilds the panel; while a button is being pressed that would
  // swap it between mousedown and mouseup and lose the click: rebuild after the press instead
  let pressing = false, panelLate = false;
  panel.addEventListener('pointerdown', () => { pressing = true; });
  const released = () => { if (!pressing) return; pressing = false; if (panelLate) { panelLate = false; setTimeout(drawPanel, 0); } };
  window.addEventListener('pointerup', released);
  window.addEventListener('pointercancel', released);
  function drawPanel() {
    if (pressing) { panelLate = true; return; }
    const l = selected();
    // base
    const baseSel = el('select') as HTMLSelectElement;
    for (const s of info.skins) baseSel.append(el('option', { value: s.id }, `${s.name}${s.ours ? ' (yours)' : ''}`));
    baseSel.value = p.base;
    baseSel.onchange = async () => { p = { ...p, base: baseSel.value }; await loadBase(); commit(); };
    const texSel = el('select') as HTMLSelectElement;
    for (const t of info.textures) texSel.append(el('option', { value: t.name }, `${t.name}${t.name === info.livery ? ' (likely)' : ''}`));
    texSel.value = p.texture;
    texSel.onchange = async () => {
      localStorage.setItem(store(car), JSON.stringify(prune({ ...p, texture: texSel.value })));
      await showEditor(app, car);
    };
    const baseSec = el('section', { class: 'lv-sec' }, el('h3', {}, 'Base'),
      ...(info.textures.length > 1 ? [field('Paint texture', texSel, 'The texture painted. Change it if the car shows the paint somewhere else.')] : []),
      field('Start from skin', baseSel, 'Its other textures (glass, plates, interior) are copied.'),
      ...(p.baseFill ? [] : [field('Colour', color(p.baseColor, (v) => setP((x) => ({ ...x, baseColor: v }))), '')]),
      ...fillEditor(p.baseFill, p.baseColor, true, (f, done) => setP((x) => ({ ...x, baseFill: f }), done)),
      field('Original paint', slider(p.keep, 0, 1, 0.01, (v) => setP((x) => ({ ...x, keep: v })), pct)),
      field('Shading', slider(p.details, 0, 1, 0.01, (v) => setP((x) => ({ ...x, details: v })), pct), 'Panel lines and shadows of the base skin, over everything.'),
      field('Finish', finishSel(p.finish, (v) => setP((x) => ({ ...x, finish: v }), true)), 'Gloss, matte or metallic flake in the game.'),
      el('div', { class: 'lv-adds' }, btn('Template PNG', () => download(template(), `${stem()}_template.png`), 'btn ghost sm', 'The UV layout over the shading, to paint in another program'),
        btn('Import paint PNG…', () => sheetFile.click(), 'btn ghost sm', 'A finished paint at the texture’s layout'),
        btn('Save paint PNG', () => { compose(); download(paint, `${stem()}_paint.png`); }, 'btn ghost sm', 'The paint as it is now')));

    // add
    const adds = el('div', { class: 'lv-adds' }, ...(['stripes', 'band', 'rect', 'circle', 'number', 'text'] as Kind[]).map((k) => btn(`+ ${KIND_LABEL[k]}`, () => addLayer(k))),
      btn('+ Number plate', () => addLayer('number', undefined, 'circle'), 'btn ghost sm', 'A number on a roundel; change it to a rounded square or an endurance plate'),
      btn('+ Brush', () => addLayer('brush'), 'btn ghost sm', 'Paint free-hand on the 3D car'), btn('+ Picture…', () => file.click()));

    // layers, top first
    const list = el('ol', { class: 'lv-layers' });
    for (const x of [...p.layers].reverse()) {
      const eye = btn(x.visible ? '●' : '○', () => setLayer(x.id, (y) => ({ ...y, visible: !y.visible })), 'lv-eye', x.visible ? 'Hide' : 'Show');
      const sw = el('span', { class: 'lv-sw', style: `background:${x.kind === 'image' ? '#888' : x.color}` });
      const name = el('button', { type: 'button', class: 'lv-name' }, layerLabel(x));
      name.onclick = () => { sel = sel === x.id ? null : x.id; drawPanel(); drawUv(); };
      const tools = el('span', { class: 'lv-tools' }, btn('↑', () => move(x.id, 1), 'lv-t', 'Up'), btn('↓', () => move(x.id, -1), 'lv-t', 'Down'), btn('⧉', () => duplicate(x.id), 'lv-t', 'Duplicate'), btn('✕', () => remove(x.id), 'lv-t', 'Delete'));
      list.append(el('li', { class: x.id === sel ? 'on' : '' }, eye, sw, name, tools));
    }
    if (!p.layers.length) list.append(el('li', { class: 'muted' }, 'No layers yet: add stripes, a number…'));
    const undoB = btn('Undo', undo, 'btn ghost sm', 'Ctrl/Cmd+Z');
    const redoB = btn('Redo', redo, 'btn ghost sm', 'Shift+Ctrl/Cmd+Z');
    undoB.toggleAttribute('disabled', !hist.canUndo);
    redoB.toggleAttribute('disabled', !hist.canRedo);
    const layersSec = el('section', { class: 'lv-sec' }, el('div', { class: 'lv-h' }, el('h3', {}, 'Layers'), el('span', {}, undoB, redoB)), adds, list);

    const selSec = l ? el('section', { class: 'lv-sec' }, el('h3', {}, layerLabel(l)), ...props(l)) : el('section', { class: 'lv-sec muted' }, 'Select a layer to change it.');

    // install
    const editing = p.skin && info.skins.some((x) => x.id === p.skin && x.ours) ? p.skin : undefined;
    const inst = el('button', { type: 'button', class: editing ? 'btn ghost' : 'btn' }, editing ? 'Install as new' : 'Install skin') as HTMLButtonElement;
    inst.onclick = () => install(inst);
    const upd = el('button', { type: 'button', class: 'btn' }, `Update “${info.skins.find((x) => x.id === editing)?.name ?? editing ?? ''}”`) as HTMLButtonElement;
    upd.onclick = () => install(upd, editing);
    upd.title = 'Write over this skin of yours; the old one is kept in laptrace’s backups';
    const cmp = el('input', { type: 'checkbox' }) as HTMLInputElement;
    cmp.checked = p.compress !== false;
    cmp.onchange = () => { p.compress = cmp.checked; save(); };
    const instSec = el('section', { class: 'lv-sec' }, el('h3', {}, 'Install'),
      field('Skin name', text(p.name, (v) => { p.name = v; idLine.textContent = idText(editing); })),
      field('Number', text(p.number, (v) => { p.number = v; }, { inputmode: 'numeric', maxlength: '4' })),
      field('Driver', text(p.driver, (v) => { p.driver = v; })),
      field('Compress (DXT5)', cmp, 'About a quarter of the size; slightly soft on very small text.'),
      el('p', { class: 'hint' }, idLine),
      el('div', { class: 'lv-adds' }, ...(editing ? [upd] : []), inst), msg, keepNote);
    idLine.textContent = idText(editing);
    // our skins
    const mine = info.skins.filter((x) => x.ours);
    const mineSec = el('section', { class: 'lv-sec' }, el('h3', {}, 'Your skins'),
      ...(mine.length ? [el('ul', { class: 'lv-mine' }, ...mine.map((x) => el('li', { class: x.id === editing ? 'on' : '' },
        el('span', { class: 'lv-mine-n', title: x.id }, x.name),
        btn('Open', () => openSkin(x.id), 'btn ghost sm', 'Edit its layers'),
        btn('Duplicate', () => duplicateSkin(x.id, x.name), 'btn ghost sm', 'A copy under a new name'),
        btn('Delete', () => deleteSkin(x.id, x.name), 'btn ghost sm', 'Moved to laptrace’s backups'))))]
        : [el('p', { class: 'hint' }, 'Skins you install show here, to open again, copy or delete. Other skins are never changed.')]));
    panel.replaceChildren(layersSec, selSec, baseSec, instSec, mineSec, file, sheetFile);
    brushMode();
  }
  const idLine = el('span');
  const idText = (editing?: string) => (editing
    ? `Update writes over skins/${editing}; the old one goes to laptrace’s backups. Install as new makes another folder.`
    : `Folder: skins/${skinId(p.name)} (a new one; nothing is overwritten)`);

  const onKey = (e: KeyboardEvent) => {
    if (!panel.isConnected) { window.removeEventListener('keydown', onKey); return; }
    const t = e.target as HTMLElement;
    if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT')) return;
    const mod = e.metaKey || e.ctrlKey;
    if (mod && e.key.toLowerCase() === 'z') { e.preventDefault(); if (e.shiftKey) redo(); else undo(); return; }
    if (mod && e.key.toLowerCase() === 'y') { e.preventDefault(); redo(); return; }
    const l = selected();
    if (!l) return;
    if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); remove(l.id); return; }
    const nudge: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
    if (nudge[e.key] && boxed(l)) {
      e.preventDefault();
      const s = (e.shiftKey ? 10 : 1) / W;
      setLayer(l.id, (x) => ({ ...x, x: x.x + nudge[e.key][0] * s, y: x.y + nudge[e.key][1] * s * aspect }));
    }
  };
  window.addEventListener('keydown', onKey);

  const head = pageHead({
    title: 'Livery editor', crumbs,
    sub: [`${car} · ${info.skins.length} skins · paint ${p.texture}`],
    actions: [el('a', { class: 'btn ghost sm', href: '#/livery' }, 'Other car'), el('a', { class: 'btn ghost sm', href: '#/ac/launch' }, 'Drive → AC')],
  });
  app.replaceChildren(head, el('div', { class: 'lv-edit' }, el('div', { class: 'lv-main' }, tabs, views), panel));
  // pictures of a saved project
  await Promise.all(Object.entries(p.images).map(async ([id, src]) => { try { pics.set(id, await image(src)); } catch { /* dropped */ } }));
  await loadBase();
  makeBleed();
  finishPreview();
  drawPanel();
  compose();
  (window as unknown as { __livery?: unknown }).__livery = { fps: () => view3d?.fps() ?? 0, project: () => p };
}
