// Car pictures for AC Rally and ACC on the Cars page (server: crates/server/src/carpics.rs).
// A car shows, first that has one:
//   1. your own pick (a cropped screenshot or an upload; stored by launchpics.rs as car:<id>,
//      so the launcher cards show the same picture),
//   2. the game's own car picture (AC Rally: read from its unencrypted game files),
//   3. your newest screenshot taken while laptrace recorded that car,
//   4. the Wikimedia Commons photo the launcher uses (web/public/launchpics), with its credit.
// The panel under the hero lists the screenshots that match the car by time and lets you
// crop one (or any picture you upload) to the 16:9 card.

import './carpics.css';
import { creditLine, type LpContent, type LpCredit } from './launchpics';

export interface Shot { id: string; at: number; label: string }
export interface CarPics {
  key: string | null;
  id: string | null;
  image: string | null;
  from: 'own' | 'game' | 'screenshot' | null;
  shots: Shot[];
  game_art: boolean;
}
export interface Box { x: number; y: number; w: number; h: number }

/** Games whose cars get pictures from here (AC and EVO cars have the game's own). */
export const PIC_GAMES = ['rally', 'acc'];
const RATIO = 16 / 9;
const MIN_W = 48;
/** Size of the picture saved (launchpics stores at most 960 wide). */
export const OUT_W = 960;
export const OUT_H = 540;

// ------------------------------------------------------------------ logic (tested)

/** The largest 16:9 box in a W×H picture, centred. */
export function fitBox(W: number, H: number): Box {
  const w = Math.min(W, H * RATIO);
  const h = w / RATIO;
  return { x: (W - w) / 2, y: (H - h) / 2, w, h };
}

/** Keep a box inside the picture. */
export function clampBox(b: Box, W: number, H: number): Box {
  const max = fitBox(W, H);
  const w = Math.max(Math.min(b.w, max.w), Math.min(MIN_W, max.w));
  const h = w / RATIO;
  return { x: Math.min(Math.max(0, b.x), W - w), y: Math.min(Math.max(0, b.y), H - h), w, h };
}

export const moveBox = (b: Box, dx: number, dy: number, W: number, H: number): Box => clampBox({ ...b, x: b.x + dx, y: b.y + dy }, W, H);

/** Resize from the top-left corner to width `w`, 16:9, inside the picture. */
export function resizeBox(b: Box, w: number, W: number, H: number): Box {
  const room = Math.min(W - b.x, (H - b.y) * RATIO);
  const nw = Math.max(Math.min(w, room), Math.min(MIN_W, room));
  return { x: b.x, y: b.y, w: nw, h: nw / RATIO };
}

/** The box in the picture's own pixels, from the box on screen. */
export const scaleBox = (b: Box, s: number): Box => ({ x: b.x * s, y: b.y * s, w: b.w * s, h: b.h * s });

/** The Commons photo of a car, as the launcher cards use it. */
export function photoFor(content: LpContent, game: string, id: string | null | undefined): LpCredit | undefined {
  if (!id || (game !== 'rally' && game !== 'acc')) return undefined;
  return content[game]?.[`car:${id}`];
}

export function fromText(p: Pick<CarPics, 'from' | 'game_art'>, hasPhoto: boolean): string {
  switch (p.from) {
    case 'own': return 'Showing your own picture.';
    case 'game': return 'Showing the game\'s own picture of this car.';
    case 'screenshot': return 'Showing your newest screenshot of this car (centre crop).';
    default: return hasPhoto ? 'Showing a Wikimedia Commons photo of the real car.' : 'No picture of this car yet.';
  }
}

const when = (ms: number) => new Date(ms).toLocaleString(undefined, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });

// ------------------------------------------------------------------ elements

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

let contentP: Promise<LpContent> | null = null;
const content = () => (contentP ??= fetch('/launchpics/content.json').then((r) => (r.ok ? r.json() : {})).catch(() => ({})));

/**
 * The car's picture, or the Commons photo with its credit when the server has none
 * (hook in carpage.ts). `plain` is what shows until then, and if there is no photo.
 */
export function withPhoto(game: string, id: string | null | undefined, cls: string, plain: HTMLElement): HTMLElement {
  if (!PIC_GAMES.includes(game) || !id) return plain;
  const box = el('div', { class: `cpx-photo ${cls}-wrap` }, plain);
  void content().then((c) => {
    const p = photoFor(c, game, id);
    if (!p) return;
    const img = el('img', { src: p.image, alt: '', loading: 'lazy', class: cls });
    img.onerror = () => img.replaceWith(plain);
    box.replaceChildren(img, el('a', { class: 'cpx-credit', href: p.file, target: '_blank', rel: 'noopener', title: 'Wikimedia Commons' }, creditLine(p)));
  });
  return box;
}

async function putOwn(game: string, key: string, blob: Blob): Promise<void> {
  const r = await fetch(`/api/launchpics/${game}/own?key=${encodeURIComponent(key)}`, { method: 'PUT', body: blob, headers: { 'Content-Type': blob.type || 'image/jpeg' } });
  if (!r.ok) throw new Error(await r.text().catch(() => `HTTP ${r.status}`));
}

/** Crop editor: drag a 16:9 box over `src`, resize it from its corner, save 960×540. */
export function openCropper(src: string, title: string, save: (b: Blob) => Promise<void>): void {
  const img = el('img', { src, alt: '', class: 'cpx-crop-img', draggable: 'false' });
  const box = el('div', { class: 'cpx-box' }, el('span', { class: 'cpx-handle', title: 'Drag to resize' }));
  const stage = el('div', { class: 'cpx-stage' }, img, box);
  const msg = el('span', { class: 'muted' }, 'Drag the box over the car; drag its corner to resize.');
  const ok = el('button', { class: 'button primary', disabled: '' }, 'Use this picture');
  const cancel = el('button', { class: 'button' }, 'Cancel');
  const dlg = el('div', { class: 'cpx-modal', role: 'dialog', 'aria-label': title },
    el('div', { class: 'cpx-dialog' }, el('h3', {}, title), stage, el('div', { class: 'cpx-actions' }, msg, cancel, ok)));
  let b: Box = { x: 0, y: 0, w: 0, h: 0 };
  const W = () => img.clientWidth;
  const H = () => img.clientHeight;
  const draw = () => Object.assign(box.style, { left: `${b.x}px`, top: `${b.y}px`, width: `${b.w}px`, height: `${b.h}px` });
  const close = () => { dlg.remove(); document.removeEventListener('keydown', onKey); };
  const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') close(); };
  document.addEventListener('keydown', onKey);
  img.onload = () => { b = fitBox(W(), H()); draw(); ok.removeAttribute('disabled'); };
  img.onerror = () => { msg.textContent = 'Could not open that picture.'; msg.className = 'error'; };
  let drag: { mode: 'move' | 'size'; x: number; y: number; start: Box } | null = null;
  box.addEventListener('pointerdown', (e) => {
    drag = { mode: (e.target as HTMLElement).classList.contains('cpx-handle') ? 'size' : 'move', x: e.clientX, y: e.clientY, start: b };
    box.setPointerCapture(e.pointerId);
    e.preventDefault();
  });
  box.addEventListener('pointermove', (e) => {
    if (!drag) return;
    const dx = e.clientX - drag.x;
    const dy = e.clientY - drag.y;
    b = drag.mode === 'move' ? moveBox(drag.start, dx, dy, W(), H()) : resizeBox(drag.start, drag.start.w + Math.max(dx, dy * RATIO), W(), H());
    draw();
  });
  box.addEventListener('pointerup', () => { drag = null; });
  cancel.onclick = close;
  dlg.addEventListener('click', (e) => { if (e.target === dlg) close(); });
  ok.onclick = async () => {
    const s = img.naturalWidth / W();
    const r = scaleBox(b, s);
    const cv = el('canvas', { width: String(OUT_W), height: String(OUT_H) });
    cv.getContext('2d')?.drawImage(img, r.x, r.y, r.w, r.h, 0, 0, OUT_W, OUT_H);
    ok.setAttribute('disabled', '');
    msg.textContent = 'Saving…';
    try {
      const blob = await new Promise<Blob>((res, rej) => cv.toBlob((x) => (x ? res(x) : rej(new Error('could not encode'))), 'image/jpeg', 0.9));
      await save(blob);
      close();
    } catch (e) {
      msg.textContent = `Could not save: ${e instanceof Error ? e.message : e}`;
      msg.className = 'error';
      ok.removeAttribute('disabled');
    }
  };
  document.body.append(dlg);
}

/**
 * "Picture" panel for an AC Rally or ACC car (hook in carpage.ts): where the picture comes
 * from, your matched screenshots with "Use this screenshot", upload, and back to automatic.
 * `changed` re-renders the page.
 */
export function picsPanel(game: string, car: string, changed: () => void): HTMLElement {
  const sec = el('section', { class: 'combo cpx-panel' });
  if (!PIC_GAMES.includes(game)) return sec;
  sec.append(el('h3', {}, 'Picture'), el('p', { class: 'muted' }, 'Loading…'));
  void (async () => {
    let p: CarPics;
    try {
      const r = await fetch(`/api/carpics/car?${new URLSearchParams({ game, car })}`);
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      p = await r.json();
    } catch (e) {
      sec.replaceChildren(el('h3', {}, 'Picture'), el('p', { class: 'error' }, `Could not load: ${e}`));
      return;
    }
    const key = p.key;
    const photo = photoFor(await content(), game, p.id);
    const save = async (blob: Blob) => { if (key) { await putOwn(game, key, blob); changed(); } };
    const file = el('input', { type: 'file', accept: 'image/jpeg,image/png,image/webp', hidden: '' });
    file.onchange = () => {
      const f = file.files?.[0];
      if (f) openCropper(URL.createObjectURL(f), 'Your own picture', save);
      file.value = '';
    };
    const actions = el('div', { class: 'cpx-row' });
    if (key) {
      const up = el('button', { class: 'button' }, 'Upload a picture…');
      up.onclick = () => file.click();
      actions.append(up, file);
      if (p.from === 'own') {
        const back = el('button', { class: 'button', title: p.game_art ? 'Show the game\'s picture again' : 'Show the automatic picture again' }, p.game_art ? 'Use the game\'s picture' : 'Remove my picture');
        back.onclick = async () => {
          back.setAttribute('disabled', '');
          await fetch(`/api/launchpics/${game}/own?key=${encodeURIComponent(key)}`, { method: 'DELETE' }).catch(() => {});
          changed();
        };
        actions.append(back);
      }
    } else {
      actions.append(el('span', { class: 'muted' }, 'This car is not in the game\'s list, so a picture cannot be kept for it.'));
    }
    const shots = el('div', { class: 'cpx-shots' });
    for (const s of p.shots) {
      const use = el('button', { class: 'button' }, 'Use this screenshot');
      use.onclick = () => openCropper(`/api/carpics/shot/${s.id}`, `Screenshot of ${when(s.at)}`, save);
      if (!key) use.setAttribute('disabled', '');
      shots.append(el('figure', { class: 'cpx-shot' },
        el('img', { src: `/api/carpics/shot/${s.id}?crop=1`, alt: '', loading: 'lazy' }),
        el('figcaption', {}, el('span', { class: 'muted' }, `${when(s.at)} · ${s.label}`), use)));
    }
    sec.replaceChildren(
      el('h3', {}, 'Picture'),
      el('p', { class: 'muted' }, fromText(p, !!photo), ' The launcher cards show the same picture.'),
      actions,
      p.shots.length
        ? el('div', {}, el('p', { class: 'muted hint' }, `Your screenshots taken while laptrace recorded this car (${p.shots.length}):`), shots)
        : el('p', { class: 'muted hint' }, 'No screenshots of yours match this car yet. Screenshots taken while you drive it (Steam F12, the game\'s own, or the desktop\'s Screenshots folder) show up here.'));
  })();
  return sec;
}
