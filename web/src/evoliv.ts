// Livery editor, EVO mode (#/livery/evo, docs/livery-editor.md "EVO"):
// change the colours, finish values and race number of a car saved in EVO's
// paint shop. EVO keeps no pictures for a livery, only these values, in a
// protobuf file per saved car; the server side (crates/server/src/evoliv.rs)
// edits that file in place after a backup, and only while EVO is closed.
//
// Colours are linear floats in the file; the picker shows sRGB. That EVO stores
// linear values follows from the 296 test: green 0.787412 = sRGB 0.9.

import { pageHead } from './pagehead';
import './evoliv.css';

// ------------------------------------------------------------------ model (tested in evoliv.test.ts)

export interface Channel { slot: number; rgb: [number, number, number] | null; preset: string | null; finish: Array<[number, number]> }
export interface Material { group: number; at: number; name: string; material: string; channels: Channel[] }
export interface SavedCar { id: string; car: string; name: string; number: number | null; visual: string | null; thumb: boolean; materials: Material[] }
export interface Status { saved: string; cars: SavedCar[]; running: boolean }

export interface ChannelEdit { group: number; at: number; name: string; slot: number; rgb?: [number, number, number]; finish: Array<[number, number]> }
export interface Edit { id: string; number?: number; channels: ChannelEdit[] }

export const srgbToLinear = (s: number) => (s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4);
export const linearToSrgb = (l: number) => (l <= 0.0031308 ? l * 12.92 : 1.055 * l ** (1 / 2.4) - 0.055);

/** Linear RGB from the file -> '#rrggbb' for the picker. */
export function toHex(rgb: readonly number[]): string {
  return '#' + rgb.map((v) => Math.round(Math.min(1, Math.max(0, linearToSrgb(v))) * 255).toString(16).padStart(2, '0')).join('');
}

/** '#rrggbb' -> linear RGB, rounded to f32 precision so a value read back compares equal. */
export function fromHex(hex: string): [number, number, number] {
  const n = parseInt(hex.replace('#', ''), 16);
  return [16, 8, 0].map((s) => Math.fround(srgbToLinear(((n >> s) & 255) / 255))) as [number, number, number];
}

export const key = (m: Pick<Material, 'group' | 'at'>, slot: number) => `${m.group}:${m.at}:${slot}`;

/** What the user changed, by channel key: picked colour as hex, finish values by field. */
export interface Draft { number: number | null; colours: Record<string, string>; finish: Record<string, Record<number, number>> }
export const emptyDraft = (c: SavedCar): Draft => ({ number: c.number, colours: {}, finish: {} });

/** The label of a channel: EVO's paint shop calls slot 2 the main colour; 3 and 4 are unnamed. */
export const channelLabel = (slot: number) => (slot === 2 ? 'Main colour' : `Colour ${slot - 1}`);
export const groupLabel = (g: number) => (g === 20 ? 'Rims' : 'Body');

/** The edit to send: only what differs from the file. */
export function buildEdit(c: SavedCar, d: Draft): Edit {
  const e: Edit = { id: c.id, channels: [] };
  if (d.number != null && d.number !== (c.number ?? 0)) e.number = Math.round(d.number);
  for (const m of c.materials) {
    for (const ch of m.channels) {
      const k = key(m, ch.slot);
      const ce: ChannelEdit = { group: m.group, at: m.at, name: m.name, slot: ch.slot, finish: [] };
      const hex = d.colours[k];
      if (hex && ch.rgb && hex.toLowerCase() !== toHex(ch.rgb)) ce.rgb = fromHex(hex);
      for (const [f, v] of ch.finish) {
        const nv = d.finish[k]?.[f];
        if (nv != null && Math.fround(nv) !== Math.fround(v)) ce.finish.push([f, Math.min(1, Math.max(0, nv))]);
      }
      if (ce.rgb || ce.finish.length) e.channels.push(ce);
    }
  }
  return e;
}

export const changes = (e: Edit) => (e.number != null ? 1 : 0) + e.channels.reduce((n, c) => n + (c.rgb ? 1 : 0) + c.finish.length, 0);

/** The main paint of a car: the first body material's slot 2 colour (EXT SKIN…). */
export function mainColour(c: SavedCar): string | null {
  const ms = c.materials.filter((m) => m.group === 10);
  const m = ms.find((x) => /SKIN/i.test(x.name) && x.channels[0]?.rgb) ?? ms.find((x) => x.channels[0]?.rgb);
  const rgb = m?.channels.find((x) => x.slot === 2)?.rgb;
  return rgb ? toHex(rgb) : null;
}

// ------------------------------------------------------------------ page

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const crumbs = [{ label: 'Livery', href: '#/livery' }, { label: 'EVO' }];
const SUB = 'Colours, finish and race number of the cars you saved in EVO\'s paint shop. A change is written into that saved car, after a backup; EVO must be closed.';

async function json<T>(url: string, init?: RequestInit): Promise<T> {
  const r = await fetch(url, init);
  if (!r.ok) throw new Error((await r.text()) || `${url}: HTTP ${r.status}`);
  return r.json() as Promise<T>;
}

export async function showEvoLivery(app: HTMLElement) {
  app.replaceChildren(pageHead({ title: 'EVO liveries', crumbs, sub: SUB }), el('p', { class: 'muted' }, 'Loading…'));
  let st: Status;
  try {
    st = await json<Status>('/api/evoliv');
  } catch (e) {
    app.replaceChildren(pageHead({ title: 'EVO liveries', crumbs }), el('p', { class: 'error' }, `${e instanceof Error ? e.message : e}`));
    return;
  }
  const m = location.hash.match(/^#\/livery\/evo\/(.+)$/);
  const id = m ? decodeURIComponent(m[1]) : st.cars[0]?.id;
  render(app, st, st.cars.find((c) => c.id === id) ?? st.cars[0] ?? null);
}

function render(app: HTMLElement, st: Status, car: SavedCar | null) {
  const head = pageHead({ title: 'EVO liveries', crumbs, sub: SUB, actions: [el('a', { class: 'btn ghost', href: '#/livery' }, 'AC liveries'), el('a', { class: 'btn ghost', href: '#/livery/acc' }, 'ACC liveries')] });
  const notes: HTMLElement[] = [];
  if (st.running) notes.push(el('p', { class: 'el-warn' }, 'EVO is running. Close it to save: it keeps saved cars in memory and would write over the change.'));
  if (!st.cars.length) {
    app.replaceChildren(head, ...notes, el('p', { class: 'muted' }, `No saved cars yet. In EVO, open a car in the paint shop and save it; it then shows here. (Looked in ${st.saved}.)`));
    return;
  }
  const list = el('div', { class: 'el-cars' });
  for (const c of st.cars) {
    const pic = c.thumb && c.visual ? el('img', { src: `/api/evoliv/thumb/${c.visual}`, alt: '', loading: 'lazy' }) : el('div', { class: 'el-nopic' }, 'no picture');
    const sw = mainColour(c);
    const a = el('a', { class: `el-car${c === car ? ' on' : ''}`, href: `#/livery/evo/${encodeURIComponent(c.id)}` }, el('div', { class: 'el-pic' }, pic),
      el('div', { class: 'el-ct' }, c.name), el('div', { class: 'el-cs muted' }, sw ? el('span', { class: 'el-sw', style: `background:${sw}` }) : '', c.number != null ? `#${c.number}` : 'no number'));
    list.append(a);
  }
  app.replaceChildren(head, ...notes, el('div', { class: 'el-layout' }, list, car ? editor(st, car) : el('div')));
}

function editor(st: Status, car: SavedCar): HTMLElement {
  let d = emptyDraft(car);
  const box = el('div', { class: 'el-edit' });
  const msg = el('p', { class: 'el-msg' });
  const saveBtn = el('button', { class: 'btn primary' }, 'Save to EVO') as HTMLButtonElement;
  const resetBtn = el('button', { class: 'btn ghost' }, 'Undo changes') as HTMLButtonElement;
  const status = () => {
    const n = changes(buildEdit(car, d));
    saveBtn.disabled = st.running || n === 0;
    resetBtn.disabled = n === 0;
    saveBtn.title = st.running ? 'Close EVO first' : '';
    if (!msg.dataset.keep) msg.textContent = n ? `${n} change${n === 1 ? '' : 's'} not saved yet.` : '';
  };

  const draw = () => {
    const big = car.thumb && car.visual ? el('img', { src: `/api/evoliv/thumb/${car.visual}?t=${Date.now()}`, alt: car.name }) : el('div', { class: 'el-nopic' }, 'no picture');
    const numIn = el('input', { type: 'number', min: '0', max: '999', step: '1', value: d.number == null ? '' : String(d.number), placeholder: 'none' }) as HTMLInputElement;
    numIn.oninput = () => { d.number = numIn.value === '' ? null : Math.min(999, Math.max(0, Math.round(Number(numIn.value)))); markNum(); status(); };
    const numRow = el('label', { class: 'el-row' }, el('span', { class: 'el-rl' }, 'Race number'), numIn);
    const markNum = () => numRow.classList.toggle('changed', d.number != null && d.number !== (car.number ?? 0));
    markNum();

    const groups: HTMLElement[] = [];
    for (const g of [10, 20]) {
      const ms = car.materials.filter((m) => m.group === g);
      if (!ms.length) continue;
      const sec = el('section', { class: 'el-sec' }, el('h3', {}, groupLabel(g)));
      for (const m of ms) {
        const mat = el('div', { class: 'el-mat' }, el('div', { class: 'el-mn' }, m.name));
        for (const ch of m.channels) {
          const k = key(m, ch.slot);
          const row = el('div', { class: 'el-ch' }, el('span', { class: 'el-rl' }, channelLabel(ch.slot)));
          if (ch.rgb) {
            const orig = toHex(ch.rgb);
            const pick = el('input', { type: 'color', value: d.colours[k] ?? orig }) as HTMLInputElement;
            const hex = el('code', { class: 'el-hex' }, pick.value);
            const mark = () => row.classList.toggle('changed', pick.value.toLowerCase() !== orig);
            pick.oninput = () => { d.colours[k] = pick.value; hex.textContent = pick.value; mark(); status(); };
            mark();
            row.append(pick, hex);
          } else {
            row.append(el('span', { class: 'muted' }, `preset ${ch.preset ?? '?'} (not editable)`));
          }
          for (const [f, v] of ch.finish) {
            const cur = d.finish[k]?.[f] ?? v;
            const inp = el('input', { type: 'number', min: '0', max: '1', step: '0.01', value: String(Math.round(cur * 1000) / 1000), title: `Field ${f} of this colour. Its meaning is not known yet.` }) as HTMLInputElement;
            const lab = el('label', { class: 'el-fin' }, el('span', { class: 'muted' }, `finish ${f}`), inp);
            const mark = () => lab.classList.toggle('changed', Math.fround(d.finish[k]?.[f] ?? v) !== Math.fround(v));
            inp.oninput = () => { const x = Number(inp.value); if (inp.value !== '' && Number.isFinite(x)) { (d.finish[k] ??= {})[f] = Math.min(1, Math.max(0, x)); } mark(); status(); };
            mark();
            row.append(lab);
          }
          mat.append(row);
        }
        sec.append(mat);
      }
      groups.push(sec);
    }
    const note = el('p', { class: 'el-note muted' }, 'Colours are stored by EVO as linear values; the picker shows them as screen (sRGB) colours. What the "finish" values do is not known yet (the paint shop wrote 0.3 and 0.6 for a plain gloss paint): change them only to experiment. Preset colours (rims, glass, calipers) stay as EVO set them.');
    box.replaceChildren(
      el('div', { class: 'el-top' }, el('div', { class: 'el-big' }, big), el('div', { class: 'el-meta' }, el('h2', {}, car.name), el('div', { class: 'muted el-file' }, car.id), numRow,
        el('p', { class: 'muted el-note' }, 'The picture is EVO\'s own and only changes when you save the car in EVO again.'))),
      ...groups, note, el('div', { class: 'el-actions' }, saveBtn, resetBtn), msg);
    status();
  };

  resetBtn.onclick = () => { d = emptyDraft(car); delete msg.dataset.keep; draw(); };
  saveBtn.onclick = async () => {
    const e = buildEdit(car, d);
    saveBtn.disabled = true;
    msg.dataset.keep = '1';
    msg.textContent = 'Saving…';
    try {
      const r = await json<{ backup: string; car: SavedCar }>('/api/evoliv/save', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(e) });
      Object.assign(car, r.car);
      d = emptyDraft(car);
      draw();
      msg.textContent = `Saved. Backup of the old file: ${r.backup}`;
    } catch (err) {
      msg.textContent = `Not saved: ${err instanceof Error ? err.message : err}`;
      msg.classList.add('error');
      status();
    }
  };
  box.addEventListener('input', () => { delete msg.dataset.keep; msg.classList.remove('error'); }, true);
  draw();
  return box;
}
