// Pictures for the ACC and AC Rally launcher cards.
// ACC's own pictures cannot be read (encrypted pak index; laptrace does not decrypt).
// AC Rally's car pictures can (carpics.rs: unencrypted IoStore). A card shows, in order:
//   1. the user's own picture (upload, or a frame from their screen recording),
//   1b. the game's own car picture, else the user's newest screenshot of it (idx.pics),
//   2. a Wikimedia Commons photo of the real car or place, with its credit
//      (web/public/launchpics: map.json is the hand-made id → file map,
//      content.json what tools/launchpics-fetch.py fetched),
//   3. the line the user drove there, from their recorded laps,
//   4. a plain tinted card with initials.
// Server: crates/server/src/launchpics.rs.

import './launchpics.css';

export type PicGame = 'acc' | 'rally';
export interface LpCredit { image: string; file: string; author: string; licence: string; licence_url?: string; title?: string }
export interface LpIndex { routes: Record<string, string>; own: Record<string, number>; frames: string[]; /** key → the game's own car picture or a matched screenshot (carpics.rs) */ pics?: Record<string, string> }
export type LpContent = Partial<Record<PicGame, Record<string, LpCredit>>>;

/** What a card asks for. */
export interface PicSpec {
  /** `track:<id>`, `car:<id>`, `stage:<id>`. */
  key: string;
  /** Name, for initials and alt text. */
  label: string;
  /** Other keys to look up when `key` has no photo or route (a stage's location). */
  also?: string[];
  /** Extra class on the picture box (tint). */
  cls?: string;
}

export type Choice =
  | { kind: 'own'; src: string; route?: string }
  | { kind: 'photo'; src: string; credit: LpCredit; route?: string }
  | { kind: 'route'; route: string }
  | { kind: 'plain' };

// ------------------------------------------------------------------ logic (tested)

const first = <T>(keys: string[], get: (k: string) => T | undefined): T | undefined => {
  for (const k of keys) { const v = get(k); if (v !== undefined) return v; }
  return undefined;
};

export const ownUrl = (game: PicGame, key: string, v: number) => `/api/launchpics/${game}/own?key=${encodeURIComponent(key)}&v=${v}`;

/** Own picture, then photo, then the driven line, then a plain card. */
export function choose(game: PicGame, spec: PicSpec, idx: LpIndex, content: LpContent): Choice {
  const keys = [spec.key, ...(spec.also ?? [])];
  const route = first(keys, (k) => idx.routes[k]);
  const own = idx.own[spec.key];
  if (own !== undefined) return { kind: 'own', src: ownUrl(game, spec.key, own), route };
  const pic = idx.pics?.[spec.key]; // the game's own car picture, else your screenshot (carpics.ts)
  if (pic) return { kind: 'own', src: pic, route };
  const photo = first(keys, (k) => content[game]?.[k]);
  if (photo) return { kind: 'photo', src: photo.image, credit: photo, route };
  if (route) return { kind: 'route', route };
  return { kind: 'plain' };
}

/** "Photo: Jane Doe · CC BY-SA 4.0". */
export const creditLine = (c: LpCredit) => `Photo: ${c.author || 'unknown'} · ${c.licence}`;

/** Up to three capitals/digits from a name. */
export const initials = (name: string) => name.split(/[\s·,/-]+/).filter((w) => /^[A-Z0-9À-Þ]/.test(w)).map((w) => w[0]).join('').slice(0, 3) || name.slice(0, 2).toUpperCase();

/** A stable hue (0-359) for a key, so a plain card keeps its colour. */
export function hue(key: string): number {
  let h = 2166136261;
  for (let i = 0; i < key.length; i++) { h ^= key.charCodeAt(i); h = Math.imul(h, 16777619); }
  return (h >>> 0) % 360;
}

/** The first point of a route path ("M12.3 45.6L…"), for the start dot. */
export function startOf(path: string): [number, number] | null {
  const m = /^M(-?[\d.]+) (-?[\d.]+)/.exec(path);
  return m ? [Number(m[1]), Number(m[2])] : null;
}

/** Credits of every photo shown, once each, by file. */
export function usedCredits(game: PicGame, specs: PicSpec[], idx: LpIndex, content: LpContent): LpCredit[] {
  const seen = new Map<string, LpCredit>();
  for (const s of specs) {
    const c = choose(game, s, idx, content);
    if (c.kind === 'photo' && !seen.has(c.credit.file)) seen.set(c.credit.file, c.credit);
  }
  return [...seen.values()];
}

// ------------------------------------------------------------------ elements

const SVG = 'http://www.w3.org/2000/svg';

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function svg(tag: string, attrs: Record<string, string>): SVGElement {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  return e;
}

/** The driven line in a 160×90 box. */
function routeSvg(path: string, cls: string): SVGElement {
  const s = svg('svg', { viewBox: '0 0 160 90', class: cls, 'aria-hidden': 'true', preserveAspectRatio: 'xMidYMid meet' });
  s.append(svg('path', { d: path, class: 'lp-line-under' }), svg('path', { d: path, class: 'lp-line' }));
  const st = startOf(path);
  if (st) s.append(svg('circle', { cx: String(st[0]), cy: String(st[1]), r: '2.6', class: 'lp-start' }));
  return s;
}

export class Pics {
  constructor(public game: PicGame, public idx: LpIndex, public content: LpContent, private shown = new Map<string, PicSpec>()) {}

  /** The picture box for a card (replaces the initials band). */
  picture(spec: PicSpec, extra = ''): HTMLElement {
    this.shown.set(spec.key, spec);
    const c = choose(this.game, spec, this.idx, this.content);
    const inset = (c.kind === 'own' || c.kind === 'photo') && !!c.route;
    const box = el('div', { class: `evo-pic lp-pic lp-${c.kind}${inset ? ' lp-with-inset' : ''} ${spec.cls ?? ''} ${extra}`.trim() });
    if (c.kind === 'own' || c.kind === 'photo') {
      box.append(el('img', { src: c.src, alt: spec.label, loading: 'lazy' }));
      if (c.route) box.append(el('span', { class: 'lp-inset' }, routeSvg(c.route, 'lp-svg')));
      if (c.kind === 'photo') box.append(el('span', { class: 'lp-credit', title: `${creditLine(c.credit)} (Wikimedia Commons)` }, creditLine(c.credit)));
    } else if (c.kind === 'route') {
      box.append(routeSvg(c.route, 'lp-svg lp-svg-big'), el('span', { class: 'lp-tag' }, 'Your line'));
    } else {
      box.style.setProperty('--lp-h', String(hue(spec.key)));
      box.append(el('span', { class: 'lp-initials' }, initials(spec.label)));
    }
    return box;
  }

  /** "Photo credits" with a link to every photo's Commons page. */
  credits(): HTMLElement {
    const list = usedCredits(this.game, [...this.shown.values()], this.idx, this.content);
    const ul = el('ul', {});
    for (const c of list) {
      const lic = c.licence_url ? el('a', { href: c.licence_url, target: '_blank', rel: 'noopener' }, c.licence) : c.licence;
      ul.append(el('li', {}, el('a', { href: c.file, target: '_blank', rel: 'noopener' }, c.title || decodeURIComponent(c.file.split('File:')[1] ?? c.file).replace(/_/g, ' ')), ` · ${c.author || 'unknown'} · `, lic));
    }
    return el('details', { class: 'lp-credits' },
      el('summary', {}, `Photo credits (${list.length})`),
      el('p', { class: 'hint' }, 'Photos of the real cars and places, from Wikimedia Commons, under their authors\' licences. The games\' own pictures are locked in their packages, so laptrace does not show them.'),
      ul);
  }

  /** Upload / recording frame / reset for one card, for the Drive panel. */
  tools(spec: PicSpec, changed: () => void): HTMLElement {
    const own = this.idx.own[spec.key] !== undefined;
    const say = el('span', { class: 'lp-say' });
    const file = el('input', { type: 'file', accept: 'image/jpeg,image/png', hidden: '' }) as HTMLInputElement;
    const up = el('button', { type: 'button', class: 'btn ghost lp-btn' }, own ? 'Change' : 'Use my picture');
    up.onclick = () => file.click();
    file.onchange = async () => {
      const f = file.files?.[0];
      if (!f) return;
      say.textContent = 'Saving…';
      try { await this.send('PUT', spec.key, f); changed(); } catch (e) { say.textContent = (e as Error).message; }
    };
    const kids: (Node | string)[] = [el('span', { class: 'lp-what' }, spec.label), up, file];
    if (this.idx.frames.includes(spec.key)) {
      const fr = el('button', { type: 'button', class: 'btn ghost lp-btn' }, 'Frame from my recording');
      fr.onclick = async () => {
        say.textContent = 'Taking a frame…';
        try { await this.send('POST', spec.key); changed(); } catch (e) { say.textContent = (e as Error).message; }
      };
      kids.push(fr);
    }
    if (own) {
      const rm = el('button', { type: 'button', class: 'btn ghost lp-btn' }, 'Reset');
      rm.onclick = async () => { try { await this.send('DELETE', spec.key); changed(); } catch (e) { say.textContent = (e as Error).message; } };
      kids.push(rm);
    }
    kids.push(say);
    return el('div', { class: 'lp-tools' }, ...kids);
  }

  private toolsOpen = false;

  /** "Card pictures": tools for the picked car and place; stays open across redraws. */
  toolbox(specs: PicSpec[], changed: () => void): HTMLElement {
    const d = el('details', { class: 'lp-pictools' }, el('summary', {}, 'Card pictures'),
      ...(specs.length ? specs.map((s) => this.tools(s, changed)) : [el('p', { class: 'hint' }, 'Pick a car or a place to change its picture.')])) as HTMLDetailsElement;
    d.open = this.toolsOpen;
    d.ontoggle = () => { this.toolsOpen = d.open; };
    return d;
  }

  private async send(method: 'PUT' | 'POST' | 'DELETE', key: string, body?: Blob) {
    const url = `/api/launchpics/${this.game}/${method === 'POST' ? 'frame' : 'own'}?key=${encodeURIComponent(key)}`;
    const r = await fetch(url, { method, body });
    if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
    this.idx = await getIndex(this.game);
  }
}

async function getIndex(game: PicGame): Promise<LpIndex> {
  const r = await fetch(`/api/launchpics/${game}`);
  if (!r.ok) throw new Error(String(r.status));
  return r.json();
}

/** Never fails: without the server's index or the credits file the cards fall back to plain. */
export async function loadPics(game: PicGame): Promise<Pics> {
  const [idx, content] = await Promise.all([
    getIndex(game).catch(() => ({ routes: {}, own: {}, frames: [] } as LpIndex)),
    fetch('/launchpics/content.json').then((r) => (r.ok ? r.json() : {})).catch(() => ({})) as Promise<LpContent>,
  ]);
  return new Pics(game, idx, content);
}
