// Livery editor, ACC mode (#/livery/acc, docs/livery-editor.md "ACC"):
// paint an Assetto Corsa Competizione custom livery. ACC takes two RGBA
// pictures over the car's base colours — decals.png and sponsors.png, in the
// car's UV layout — plus a car file with the colours, materials, number and
// rims. The car models are encrypted in ACC's pak, so there is no 3D view and
// no UV layout to read: the user imports the car's official Kunos template as
// a guide, kept in laptrace's data folder, never in the game or the repo.
//
// Layers reuse the AC editor's model (liverymodel.ts: handles, undo) and
// drawing (liveryfill.ts: fonts, plates, fills), drawn flat in UV space.
// The server side is crates/server/src/accliv.rs.

import { pageHead } from './pagehead';
import { drag, grab, handles, History, layerLabel, newLayer, pick, type Handle, type Layer, type Pt } from './liverymodel';
import { drawDecalShape, FONTS, loadFonts, newFill } from './liveryfill';
import './livery.css';
import './accliv.css';

// ------------------------------------------------------------------ model (tested in accliv.test.ts)

export type Sheet = 'decals' | 'sponsors';
export type AccLayer = Layer & { target: Sheet };

/** ACC's paint materials (skinMaterialType / rimMaterialType). The ids are from community livery guides, not read from the game (its lists are in the encrypted pak). */
export const MATERIAL_TYPES: Array<[number, string]> = [[0, 'Glossy'], [1, 'Matte'], [2, 'Satin'], [3, 'Satin metallic'], [4, 'Metallic'], [5, 'Chrome'], [6, 'Clear chrome']];

/** The finish of decals.png / sponsors.png, written to decals.json / sponsors.json. Values approximate: ACC's own presets are not readable. */
export type StickerFinish = 'gloss' | 'satin' | 'matte' | 'metallic';
export const STICKER_FINISH: Record<StickerFinish, { label: string; baseRoughness: number; clearCoat: number; clearCoatRoughness: number; metallic: number }> = {
  gloss: { label: 'Gloss', baseRoughness: 0.4, clearCoat: 1, clearCoatRoughness: 0.04, metallic: 0 },
  satin: { label: 'Satin', baseRoughness: 0.55, clearCoat: 0.5, clearCoatRoughness: 0.35, metallic: 0 },
  matte: { label: 'Matte', baseRoughness: 0.9, clearCoat: 0, clearCoatRoughness: 0.9, metallic: 0 },
  metallic: { label: 'Metallic', baseRoughness: 0.35, clearCoat: 1, clearCoatRoughness: 0.04, metallic: 0.8 },
};

export interface AccCar {
  skinTemplateKey: number;
  skinColor1Id: number; skinColor2Id: number; skinColor3Id: number;
  skinMaterialType1: number; skinMaterialType2: number; skinMaterialType3: number;
  rimColor1Id: number; rimColor2Id: number; rimMaterialType1: number; rimMaterialType2: number;
  raceNumber: number; nationality: number; teamName: string; useEnduranceKit: number;
}

export interface AccProject {
  v: 1;
  model: number;
  name: string;
  car: AccCar;
  layers: AccLayer[];
  images: Record<string, string>;
  /** Preview colours for colour ids 1..3: ACC's palette is not readable, so these are the user's guess. */
  preview: [string, string, string];
  decalsFinish: StickerFinish;
  sponsorsFinish: StickerFinish;
  size: 2048 | 4096;
  guide: number;
  /** Our livery this was opened from or last installed as: Update writes over it. */
  livery?: string;
}

/** Defaults: the values of a custom car ACC itself wrote. */
export function newAccProject(model: number): AccProject {
  return {
    v: 1, model, name: 'My ACC livery',
    car: { skinTemplateKey: 100, skinColor1Id: 341, skinColor2Id: 1, skinColor3Id: 243, skinMaterialType1: 0, skinMaterialType2: 0, skinMaterialType3: 0, rimColor1Id: 1, rimColor2Id: 340, rimMaterialType1: 2, rimMaterialType2: 1, raceNumber: 7, nationality: 0, teamName: '', useEnduranceKit: 1 },
    layers: [], images: {}, preview: ['#e9edf2', '#111111', '#d22b2b'], decalsFinish: 'gloss', sponsorsFinish: 'gloss', size: 2048, guide: 0.6,
  };
}

export function loadAccProject(text: string | null, model: number): AccProject | null {
  if (!text) return null;
  try {
    const p = JSON.parse(text) as AccProject;
    if (p?.v !== 1 || p.model !== model || !Array.isArray(p.layers)) return null;
    const d = newAccProject(model);
    return { ...d, ...p, car: { ...d.car, ...p.car }, images: p.images ?? {} };
  } catch { return null; }
}

/** A colour id or number as ACC keeps it: a whole number in range. */
export const clampInt = (v: unknown, lo: number, hi: number, dflt: number) => {
  const n = Math.round(Number(v));
  return Number.isFinite(n) ? Math.max(lo, Math.min(hi, n)) : dflt;
};

/** The car file's fields the editor sets (the server fills the rest with ACC's defaults and customSkinName). */
export function carFields(p: AccProject): Record<string, number | string> {
  const c = p.car;
  const id = (v: number) => clampInt(v, 0, 999, 0);
  return {
    carModelType: p.model, raceNumber: clampInt(c.raceNumber, 0, 999, 0), skinTemplateKey: clampInt(c.skinTemplateKey, 0, 999, 100),
    skinColor1Id: id(c.skinColor1Id), skinColor2Id: id(c.skinColor2Id), skinColor3Id: id(c.skinColor3Id),
    skinMaterialType1: clampInt(c.skinMaterialType1, 0, 6, 0), skinMaterialType2: clampInt(c.skinMaterialType2, 0, 6, 0), skinMaterialType3: clampInt(c.skinMaterialType3, 0, 6, 0),
    rimColor1Id: id(c.rimColor1Id), rimColor2Id: id(c.rimColor2Id), rimMaterialType1: clampInt(c.rimMaterialType1, 0, 6, 2), rimMaterialType2: clampInt(c.rimMaterialType2, 0, 6, 1),
    nationality: clampInt(c.nationality, 0, 999, 0), teamName: String(c.teamName ?? '').slice(0, 64), useEnduranceKit: c.useEnduranceKit ? 1 : 0,
  };
}

export function material(f: StickerFinish) {
  const { baseRoughness, clearCoat, clearCoatRoughness, metallic } = STICKER_FINISH[f] ?? STICKER_FINISH.gloss;
  return { baseRoughness, clearCoat, clearCoatRoughness, metallic };
}

/** The install's meta (what accliv.rs reads). */
export function installMeta(p: AccProject, update: boolean) {
  return {
    name: p.name, car: carFields(p), decalsMaterial: material(p.decalsFinish), sponsorsMaterial: material(p.sponsorsFinish),
    project: { ...p, livery: undefined }, update: update && p.livery ? p.livery : null,
  };
}

/** `ACL1`, then meta JSON, decals.png and sponsors.png, each a u32 LE length and its bytes. */
export function accUpload(meta: unknown, decals: Uint8Array, sponsors: Uint8Array): Uint8Array {
  const m = new TextEncoder().encode(JSON.stringify(meta));
  const parts = [m, decals, sponsors];
  const out = new Uint8Array(4 + parts.reduce((s, x) => s + 4 + x.length, 0));
  out.set([0x41, 0x43, 0x4c, 0x31]);
  const dv = new DataView(out.buffer);
  let o = 4;
  for (const x of parts) {
    dv.setUint32(o, x.length, true);
    out.set(x, o + 4);
    o += 4 + x.length;
  }
  return out;
}

export type AccKind = 'stripe' | 'rect' | 'circle' | 'number' | 'plate' | 'text' | 'image';
export const ACC_KINDS: Array<[AccKind, string]> = [['stripe', 'Stripe'], ['rect', 'Shape'], ['circle', 'Circle'], ['number', 'Number'], ['plate', 'Number plate'], ['text', 'Text'], ['image', 'Picture']];

/** A new layer: logos and text default to the sponsors sheet, the rest to decals. */
export function newAccLayer(kind: AccKind, number: number, aspect = 1): AccLayer {
  const target: Sheet = kind === 'text' || kind === 'image' ? 'sponsors' : 'decals';
  if (kind === 'stripe') return { ...newLayer('rect'), color: '#1d4fd8', x: 0.5, y: 0.3, w: 1, h: 0.05, round: 0, target };
  if (kind === 'plate') return { ...newLayer('number'), text: String(number), plate: 'circle', plateColor: '#ffffff', w: 0.12, h: 0.12, outline: 0, target };
  if (kind === 'number') return { ...newLayer('number'), text: String(number), target };
  return { ...newLayer(kind, aspect), target };
}

/** The layers that go into one picture, bottom first. */
export const sheetLayers = (p: AccProject, s: Sheet) => p.layers.filter((l) => l.visible && (l.target ?? 'decals') === s);

// ------------------------------------------------------------------ page

interface AccCarRow { model: number; id: string; name: string; class: string; year: number }
interface OurLivery { id: string; car_file: string | null; model: number | null; name: string }
interface Status { customs: string | null; cars: AccCarRow[]; liveries: OurLivery[]; templates: number[]; running: boolean }

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const store = (model: number) => `laptrace.accliv.v1.${model}`;
const crumbs = [{ label: 'Livery', href: '#/livery' }, { label: 'ACC' }];

async function json<T>(url: string, init?: RequestInit): Promise<T> {
  const r = await fetch(url, init);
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

const readFile = (f: File) => new Promise<string>((ok, bad) => {
  const r = new FileReader();
  r.onload = () => ok(String(r.result));
  r.onerror = () => bad(r.error);
  r.readAsDataURL(f);
});

export async function showAccLivery(app: HTMLElement) {
  app.replaceChildren(pageHead({ title: 'ACC livery', crumbs }), el('p', { class: 'muted' }, 'Loading…'));
  let st: Status;
  try {
    [st] = await Promise.all([json<Status>('/api/accliv'), loadFonts()]);
  } catch (e) {
    app.replaceChildren(pageHead({ title: 'ACC livery', crumbs }), el('p', { class: 'error' }, `${e instanceof Error ? e.message : e}`));
    return;
  }
  const m = location.hash.match(/^#\/livery\/acc\/(\d+)/);
  const model = m ? Number(m[1]) : (st.liveries[0]?.model ?? st.cars.find((c) => c.model === 35)?.model ?? st.cars[0]?.model ?? 0);
  showEditor(app, st, model);
}

function showEditor(app: HTMLElement, st: Status, model: number) {
  let p: AccProject = loadAccProject(localStorage.getItem(store(model)), model) ?? newAccProject(model);
  const pics = new Map<string, HTMLImageElement>();
  let guideImg: HTMLImageElement | null = null;
  let selected: string | null = null;
  const hist = new History(JSON.stringify({ ...p, images: undefined }));
  const S = () => p.size;

  const save = (record = true) => {
    try { localStorage.setItem(store(model), JSON.stringify(p)); } catch { /* full: kept in memory */ }
    if (record) hist.push(JSON.stringify({ ...p, images: undefined }));
  };
  const loadPics = async () => {
    await Promise.all(Object.entries(p.images).filter(([k]) => !pics.has(k)).map(async ([k, v]) => pics.set(k, await image(v).catch(() => new Image()))));
  };
  const loadGuide = async () => {
    guideImg = st.templates.includes(model) ? await image(`/api/accliv/template/${model}?t=${Date.now()}`).catch(() => null) : null;
  };

  // ---- drawing
  const drawLayer = (x: CanvasRenderingContext2D, l: AccLayer, s: number) => {
    x.save();
    x.globalAlpha = l.opacity;
    x.translate(l.x * s, l.y * s);
    x.rotate((l.rot * Math.PI) / 180);
    if (l.flip) x.scale(-1, 1);
    drawDecalShape(x, l, l.w * s, l.h * s, (id) => pics.get(id));
    x.restore();
  };
  /** One picture as ACC gets it: transparent where nothing is painted. */
  const sheetCanvas = (sheet: Sheet, s = S()) => {
    const c = el('canvas') as HTMLCanvasElement;
    c.width = c.height = s;
    const x = c.getContext('2d')!;
    for (const l of sheetLayers(p, sheet)) drawLayer(x, l, s);
    return c;
  };
  const pngBytes = (c: HTMLCanvasElement) => new Promise<Uint8Array>((ok, bad) => c.toBlob((b) => (b ? b.arrayBuffer().then((a) => ok(new Uint8Array(a))) : bad(new Error('PNG failed'))), 'image/png'));

  // ---- the view
  const view = el('canvas', { class: 'al-view' }) as HTMLCanvasElement;
  const VIEW = 1024;
  view.width = view.height = VIEW;
  const vx = view.getContext('2d')!;
  const showColour = el('input', { type: 'checkbox', checked: '' }) as HTMLInputElement;
  const showGuide = el('input', { type: 'checkbox', checked: '' }) as HTMLInputElement;
  const guideOver = el('input', { type: 'checkbox' }) as HTMLInputElement;
  const draw = () => {
    vx.clearRect(0, 0, VIEW, VIEW);
    if (showColour.checked) {
      vx.fillStyle = p.preview[0];
      vx.fillRect(0, 0, VIEW, VIEW);
    }
    const guide = () => {
      if (!guideImg || !showGuide.checked) return;
      vx.save();
      vx.globalAlpha = p.guide;
      vx.drawImage(guideImg, 0, 0, VIEW, VIEW);
      vx.restore();
    };
    if (!guideOver.checked) guide();
    for (const sheet of ['decals', 'sponsors'] as Sheet[]) for (const l of sheetLayers(p, sheet)) drawLayer(vx, l, VIEW);
    if (guideOver.checked) guide();
    const l = p.layers.find((q) => q.id === selected);
    if (l) {
      const h = handles(l, 1, 0.03);
      vx.save();
      vx.strokeStyle = '#4c9aff';
      vx.lineWidth = 2;
      vx.beginPath();
      h.corners.forEach((c, i) => (i ? vx.lineTo(c.x * VIEW, c.y * VIEW) : vx.moveTo(c.x * VIEW, c.y * VIEW)));
      vx.closePath();
      vx.stroke();
      vx.fillStyle = '#4c9aff';
      for (const c of [...h.corners, h.rotate]) vx.fillRect(c.x * VIEW - 6, c.y * VIEW - 6, 12, 12);
      vx.restore();
    }
  };

  const at = (e: PointerEvent): Pt => {
    const r = view.getBoundingClientRect();
    return { x: (e.clientX - r.left) / r.width, y: (e.clientY - r.top) / r.height };
  };
  let dragging: { h: Handle; from: Pt; start: AccLayer } | null = null;
  view.onpointerdown = (e) => {
    const pt = at(e);
    const cur = p.layers.find((q) => q.id === selected);
    const h = cur ? grab(cur, pt, 1, 0.015) : null;
    if (cur && h) dragging = { h, from: pt, start: cur };
    else {
      const hit = pick(p.layers.filter((q) => q.visible), pt) as AccLayer | undefined;
      selected = hit?.id ?? null;
      if (hit) dragging = { h: 'move', from: pt, start: hit };
      renderPanel();
    }
    view.setPointerCapture(e.pointerId);
    draw();
  };
  view.onpointermove = (e) => {
    if (!dragging) return;
    const nl = drag(dragging.start, dragging.h, dragging.from, at(e), 1, !e.shiftKey) as AccLayer;
    p.layers = p.layers.map((q) => (q.id === nl.id ? nl : q));
    draw();
  };
  view.onpointerup = () => {
    if (dragging) {
      dragging = null;
      save();
      renderPanel();
    }
  };

  // ---- panel
  const panel = el('div', { class: 'lv-panel al-panel' });
  const msg = el('p', { class: 'muted al-msg' });
  const say = (t: string, err = false) => {
    msg.textContent = t;
    msg.className = err ? 'error al-msg' : 'muted al-msg';
  };
  const field = (label: string, input: HTMLElement) => el('label', { class: 'al-field' }, el('span', {}, label), input);
  const num = (v: number, set: (n: number) => void, min = 0, max = 999) => {
    const i = el('input', { type: 'number', min: String(min), max: String(max), value: String(v) }) as HTMLInputElement;
    i.onchange = () => { set(clampInt(i.value, min, max, v)); save(); draw(); };
    return i;
  };
  const text = (v: string, set: (s: string) => void) => {
    const i = el('input', { type: 'text', value: v }) as HTMLInputElement;
    i.oninput = () => { set(i.value); save(false); draw(); };
    i.onchange = () => save();
    return i;
  };
  const colour = (v: string, set: (s: string) => void) => {
    const i = el('input', { type: 'color', value: v }) as HTMLInputElement;
    i.oninput = () => { set(i.value); draw(); };
    i.onchange = () => save();
    return i;
  };
  const select = <T extends string | number>(opts: Array<[T, string]>, v: T, set: (x: T) => void) => {
    const s = el('select') as HTMLSelectElement;
    for (const [k, t] of opts) s.append(el('option', { value: String(k), ...(k === v ? { selected: '' } : {}) }, t));
    s.onchange = () => { const o = opts.find(([k]) => String(k) === s.value); if (o) set(o[0]); save(); draw(); renderPanel(); };
    return s;
  };
  const btn = (t: string, f: () => void, cls = 'btn ghost') => {
    const b = el('button', { class: cls, type: 'button' }, t);
    b.onclick = f;
    return b;
  };
  const filePick = (accept: string, f: (file: File) => void) => {
    const i = el('input', { type: 'file', accept }) as HTMLInputElement;
    i.onchange = () => { if (i.files?.[0]) f(i.files[0]); i.value = ''; };
    i.click();
  };

  const addLayer = async (kind: AccKind) => {
    if (kind === 'image') {
      filePick('image/png,image/jpeg,image/webp,image/svg+xml', async (f) => {
        const url = await readFile(f);
        const img = await image(url);
        const id = `i${Date.now().toString(36)}`;
        p.images[id] = url;
        pics.set(id, img);
        const l = { ...newAccLayer('image', p.car.raceNumber, img.width / Math.max(1, img.height)), img: id };
        p.layers.push(l);
        selected = l.id;
        save(); draw(); renderPanel();
      });
      return;
    }
    const l = newAccLayer(kind, p.car.raceNumber);
    p.layers.push(l);
    selected = l.id;
    save(); draw(); renderPanel();
  };
  const update = (l: AccLayer, patch: Partial<AccLayer>) => {
    p.layers = p.layers.map((q) => (q.id === l.id ? { ...q, ...patch } : q));
  };

  const layerProps = (l: AccLayer): HTMLElement => {
    const sec = el('div', { class: 'lv-sec' }, el('h3', {}, layerLabel(l)));
    const set = (patch: Partial<AccLayer>) => { update(l, patch); Object.assign(l, patch); };
    sec.append(field('Picture', select<Sheet>([['decals', 'Decals'], ['sponsors', 'Sponsors (on top)']], l.target ?? 'decals', (s) => set({ target: s }))));
    if (l.kind === 'number' || l.kind === 'text') {
      sec.append(field('Text', text(l.text ?? '', (s) => set({ text: s }))));
      sec.append(field('Font', select(FONTS.map((f) => [f.id, f.label] as [string, string]), l.font ?? FONTS[0].id, (f) => set({ font: f }))));
      sec.append(field('Outline', colour(l.color2, (c) => set({ color2: c }))));
      const o = el('input', { type: 'range', min: '0', max: '0.2', step: '0.01', value: String(l.outline ?? 0) }) as HTMLInputElement;
      o.oninput = () => { set({ outline: Number(o.value) }); draw(); };
      o.onchange = () => save();
      sec.append(field('Outline width', o));
    }
    if (l.plate) {
      sec.append(field('Plate', colour(l.plateColor ?? '#ffffff', (c) => set({ plateColor: c }))));
      sec.append(field('Plate shape', select([['circle', 'Roundel'], ['square', 'Rounded square'], ['endurance', 'Endurance plate']], l.plate, (s) => set({ plate: s as Layer['plate'] }))));
    }
    if (l.kind !== 'image') sec.append(field('Colour', colour(l.color, (c) => set({ color: c, fill: l.fill ? { ...l.fill, colors: [c, ...l.fill.colors.slice(1)] } : undefined }))));
    if (l.kind === 'rect' || l.kind === 'circle') {
      sec.append(field('Fill', select([['solid', 'Solid'], ['linear', 'Gradient'], ['radial', 'Radial'], ['pattern', 'Pattern']], l.fill?.type ?? 'solid', (t) => set({ fill: t === 'solid' ? undefined : newFill(t as 'linear', l.color) }))));
      if (l.fill) sec.append(field('Colour 2', colour(l.fill.colors[1] ?? '#ffffff', (c) => set({ fill: { ...l.fill!, colors: [l.fill!.colors[0], c, ...l.fill!.colors.slice(2)] } }))));
      if (l.kind === 'rect') {
        const r = el('input', { type: 'range', min: '0', max: '0.5', step: '0.01', value: String(l.round ?? 0) }) as HTMLInputElement;
        r.oninput = () => { set({ round: Number(r.value) }); draw(); };
        r.onchange = () => save();
        sec.append(field('Corners', r));
      }
    }
    const op = el('input', { type: 'range', min: '0.05', max: '1', step: '0.05', value: String(l.opacity) }) as HTMLInputElement;
    op.oninput = () => { set({ opacity: Number(op.value) }); draw(); };
    op.onchange = () => save();
    sec.append(field('Opacity', op));
    sec.append(field('Turn (°)', num(Math.round(l.rot), (n) => set({ rot: n }), -180, 180)));
    const fl = el('input', { type: 'checkbox', ...(l.flip ? { checked: '' } : {}) }) as HTMLInputElement;
    fl.onchange = () => { set({ flip: fl.checked }); save(); draw(); };
    sec.append(field('Mirror', fl));
    return sec;
  };

  const ourList = el('div', { class: 'al-ours' });
  const renderOurs = () => {
    const mine = st.liveries;
    ourList.replaceChildren(...(mine.length ? mine.map((o) => el('div', { class: 'al-our' + (o.id === p.livery ? ' on' : '') },
      el('span', {}, o.name, el('span', { class: 'muted' }, ` ${o.id}`)),
      btn('Open', () => void reopen(o.id), 'btn sm ghost'),
      btn('Delete', () => void del(o.id), 'btn sm danger'),
    )) : [el('p', { class: 'muted' }, 'None yet.')]));
  };

  const renderPanel = () => {
    const c = p.car;
    const carSel = select(st.cars.map((r) => [r.model, `${r.name} (${r.class})`] as [number, string]), model, (mdl) => { location.hash = `#/livery/acc/${mdl}`; });
    const matSel = (v: number, set: (n: number) => void) => select(MATERIAL_TYPES, v, set);
    const tplSec = el('div', { class: 'lv-sec' }, el('h3', {}, 'UV template'),
      el('p', { class: 'muted' }, guideImg ? 'Your template for this car, shown as a guide. It is never installed.' : 'Import this car\'s template from Kunos\' official ACC livery templates (PNG/JPEG export of the PSD). It stays in laptrace\'s data folder as a guide.'),
      el('div', { class: 'lv-bar' },
        btn(guideImg ? 'Replace template' : 'Import template', () => filePick('image/png,image/jpeg,image/webp', async (f) => {
          try {
            say('Saving template…');
            await json(`/api/accliv/template/${model}`, { method: 'PUT', body: f });
            if (!st.templates.includes(model)) st.templates.push(model);
            await loadGuide();
            say('Template saved for this car.');
          } catch (e) { say(`${e instanceof Error ? e.message : e}`, true); }
          draw(); renderPanel();
        })),
        ...(guideImg ? [btn('Remove', async () => {
          await json(`/api/accliv/template/${model}`, { method: 'DELETE' }).catch(() => null);
          st.templates = st.templates.filter((x) => x !== model);
          guideImg = null;
          draw(); renderPanel();
        })] : []),
      ),
    );
    if (guideImg) {
      const g = el('input', { type: 'range', min: '0.05', max: '1', step: '0.05', value: String(p.guide) }) as HTMLInputElement;
      g.oninput = () => { p.guide = Number(g.value); draw(); };
      g.onchange = () => save(false);
      tplSec.append(field('Guide strength', g), field('Show guide', showGuide), field('Guide over the paint', guideOver));
    }

    const carSec = el('div', { class: 'lv-sec' }, el('h3', {}, 'Car'),
      field('Car', carSel),
      field('Livery name', text(p.name, (s) => { p.name = s; })),
      field('Race number', num(c.raceNumber, (n) => { c.raceNumber = n; })),
      field('Team name', text(c.teamName, (s) => { c.teamName = s; })),
      field('Design (skinTemplateKey)', num(c.skinTemplateKey, (n) => { c.skinTemplateKey = n; })),
      el('p', { class: 'muted al-note' }, 'Colour ids are ACC\'s own numbers (pick them in ACC\'s livery menu and copy the number); the swatch is only a preview, as ACC\'s palette cannot be read.'),
    );
    for (const i of [1, 2, 3] as const) {
      const k = `skinColor${i}Id` as const, mk = `skinMaterialType${i}` as const;
      carSec.append(el('div', { class: 'al-row' }, el('span', { class: 'al-rl' }, `Colour ${i}`), num(c[k], (n) => { c[k] = n; }), colour(p.preview[i - 1], (v) => { p.preview[i - 1] = v; }), matSel(c[mk], (n) => { c[mk] = n; })));
    }
    for (const i of [1, 2] as const) {
      const k = `rimColor${i}Id` as const, mk = `rimMaterialType${i}` as const;
      carSec.append(el('div', { class: 'al-row' }, el('span', { class: 'al-rl' }, `Rim ${i}`), num(c[k], (n) => { c[k] = n; }), matSel(c[mk], (n) => { c[mk] = n; })));
    }
    const kit = el('input', { type: 'checkbox', ...(c.useEnduranceKit ? { checked: '' } : {}) }) as HTMLInputElement;
    kit.onchange = () => { c.useEnduranceKit = kit.checked ? 1 : 0; save(); };
    carSec.append(field('Nationality (id)', num(c.nationality, (n) => { c.nationality = n; })), field('Endurance kit', kit), field('Colour 1 under the paint', showColour));

    const fin = (v: StickerFinish, set: (f: StickerFinish) => void) => select(Object.entries(STICKER_FINISH).map(([k, f]) => [k as StickerFinish, f.label] as [StickerFinish, string]), v, set);
    const outSec = el('div', { class: 'lv-sec' }, el('h3', {}, 'Pictures'),
      field('Decals finish', fin(p.decalsFinish, (f) => { p.decalsFinish = f; })),
      field('Sponsors finish', fin(p.sponsorsFinish, (f) => { p.sponsorsFinish = f; })),
      field('Size', select<number>([[2048, '2048 × 2048'], [4096, '4096 × 4096']], p.size, (n) => { p.size = n as 2048 | 4096; })),
      el('div', { class: 'lv-bar' },
        btn('Save decals.png', () => void download('decals')),
        btn('Save sponsors.png', () => void download('sponsors')),
      ),
    );

    const layerSec = el('div', { class: 'lv-sec' }, el('h3', {}, 'Layers'),
      el('div', { class: 'al-add' }, ...ACC_KINDS.map(([k, t]) => btn(`+ ${t}`, () => void addLayer(k), 'btn sm ghost'))),
    );
    const list = el('div', { class: 'al-layers' });
    [...p.layers].reverse().forEach((l) => {
      const row = el('div', { class: 'al-layer' + (l.id === selected ? ' on' : '') });
      const vis = el('input', { type: 'checkbox', ...(l.visible ? { checked: '' } : {}), title: 'Show' }) as HTMLInputElement;
      vis.onclick = (e) => e.stopPropagation();
      vis.onchange = () => { update(l, { visible: vis.checked }); save(); draw(); };
      const i = p.layers.indexOf(l);
      const move = (d: number) => (e: Event) => {
        e.stopPropagation();
        const j = i + d;
        if (j < 0 || j >= p.layers.length) return;
        [p.layers[i], p.layers[j]] = [p.layers[j], p.layers[i]];
        save(); draw(); renderPanel();
      };
      const up = btn('↑', () => undefined, 'btn sm ghost'); up.onclick = move(1);
      const dn = btn('↓', () => undefined, 'btn sm ghost'); dn.onclick = move(-1);
      const rm = btn('✕', () => undefined, 'btn sm ghost');
      rm.onclick = (e) => { e.stopPropagation(); p.layers = p.layers.filter((q) => q.id !== l.id); if (selected === l.id) selected = null; save(); draw(); renderPanel(); };
      row.append(vis, el('span', { class: 'al-ln' }, layerLabel(l)), el('span', { class: 'al-tag' }, l.target === 'sponsors' ? 'sponsors' : 'decals'), up, dn, rm);
      row.onclick = () => { selected = l.id; draw(); renderPanel(); };
      list.append(row);
    });
    if (!p.layers.length) list.append(el('p', { class: 'muted' }, 'Add a stripe, a number or your own logo.'));
    layerSec.append(list);
    const cur = p.layers.find((q) => q.id === selected);

    const installSec = el('div', { class: 'lv-sec' }, el('h3', {}, 'Install in ACC'),
      el('p', { class: 'muted al-note' }, st.customs ? `Writes Customs/Liveries/lt_<name>/ and a new Customs/Cars/lt_<name>.json. Nothing else in ACC's folder is changed.` : 'ACC\'s Documents folder was not found: start ACC once.'),
      ...(st.running ? [el('p', { class: 'al-warn' }, 'ACC is running: it reads liveries when the car is loaded, so pick the car again after installing.')] : []),
      el('div', { class: 'lv-bar' },
        btn('Install as new', () => void install(false), 'btn'),
        ...(p.livery ? [btn(`Update ${p.livery}`, () => void install(true))] : []),
      ),
      el('h3', {}, 'Your ACC liveries'), ourList,
    );
    renderOurs();
    panel.replaceChildren(msg, carSec, tplSec, layerSec, ...(cur ? [layerProps(cur)] : []), outSec, installSec);
  };

  const download = async (sheet: Sheet) => {
    const a = el('a', { download: `${sheet}.png`, href: URL.createObjectURL(new Blob([(await pngBytes(sheetCanvas(sheet))) as BlobPart], { type: 'image/png' })) });
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 5000);
  };

  const refresh = async () => {
    st = await json<Status>('/api/accliv');
  };
  const install = async (upd: boolean) => {
    try {
      say('Writing the pictures…');
      const [d, s] = await Promise.all([pngBytes(sheetCanvas('decals')), pngBytes(sheetCanvas('sponsors'))]);
      say('Installing…');
      const r = await json<{ id: string; files: string[]; backup: string | null }>('/api/accliv/install', { method: 'POST', body: accUpload(installMeta(p, upd), d, s) as BlobPart });
      p.livery = r.id;
      save(false);
      await refresh();
      say(`Installed ${r.id}: ${r.files.join(', ')}${r.backup ? `. The old one is in laptrace's backups.` : ''} In ACC: Single player → Choose car → your custom cars.`);
    } catch (e) { say(`${e instanceof Error ? e.message : e}`, true); }
    renderPanel();
  };
  const reopen = async (id: string) => {
    try {
      const r = await json<{ project: AccProject | null }>(`/api/accliv/livery/${encodeURIComponent(id)}`);
      if (!r.project) throw new Error(`${id} has no saved layers.`);
      if (r.project.model !== model) {
        localStorage.setItem(store(r.project.model), JSON.stringify({ ...r.project, livery: id }));
        location.hash = `#/livery/acc/${r.project.model}`;
        return;
      }
      p = { ...newAccProject(model), ...r.project, livery: id };
      await loadPics();
      selected = null;
      save();
      say(`Opened ${id}.`);
    } catch (e) { say(`${e instanceof Error ? e.message : e}`, true); }
    draw(); renderPanel();
  };
  const del = async (id: string) => {
    if (!confirm(`Delete ${id}? It is moved to laptrace's backups, with its car file.`)) return;
    try {
      await json(`/api/accliv/livery/${encodeURIComponent(id)}`, { method: 'DELETE' });
      if (p.livery === id) p.livery = undefined;
      await refresh();
      say(`${id} moved to the backups.`);
    } catch (e) { say(`${e instanceof Error ? e.message : e}`, true); }
    renderPanel();
  };

  // undo / delete / nudge
  const onKey = (e: KeyboardEvent) => {
    if (!document.body.contains(view)) { window.removeEventListener('keydown', onKey); return; }
    if ((e.target as HTMLElement)?.closest('input, select, textarea')) return;
    const z = (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'z';
    if (z) {
      const s = e.shiftKey ? hist.redo() : hist.undo();
      if (s) { p = { ...(JSON.parse(s) as AccProject), images: p.images }; save(false); draw(); renderPanel(); }
      e.preventDefault();
      return;
    }
    const cur = p.layers.find((q) => q.id === selected);
    if (!cur) return;
    if (e.key === 'Delete' || e.key === 'Backspace') {
      p.layers = p.layers.filter((q) => q.id !== cur.id);
      selected = null;
    } else {
      const d = (e.shiftKey ? 10 : 1) / S();
      const dx = e.key === 'ArrowLeft' ? -d : e.key === 'ArrowRight' ? d : 0, dy = e.key === 'ArrowUp' ? -d : e.key === 'ArrowDown' ? d : 0;
      if (!dx && !dy) return;
      update(cur, { x: cur.x + dx, y: cur.y + dy });
    }
    e.preventDefault();
    save(); draw(); renderPanel();
  };
  window.addEventListener('keydown', onKey);

  const head = pageHead({
    title: 'ACC livery',
    crumbs,
    sub: 'Paint decals.png and sponsors.png for an Assetto Corsa Competizione custom car, on the car\'s UV template.',
    actions: [el('a', { class: 'btn ghost', href: '#/livery' }, 'AC livery editor')],
  });
  const note = el('p', { class: 'al-no3d' }, 'No 3D view for ACC: its car models are encrypted inside the game, so laptrace cannot show the car or its UV layout. Paint flat on the template; check the result in ACC\'s showroom.');
  const main = el('div', { class: 'lv-main' }, note, el('div', { class: 'al-stage' }, view));
  app.replaceChildren(head, el('div', { class: 'lv-edit al-edit' }, main, panel));
  void Promise.all([loadPics(), loadGuide()]).then(() => { draw(); renderPanel(); });
  draw();
  renderPanel();
}
