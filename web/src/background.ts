// Page background (#271): a random picture from the user's own game
// screenshots behind every page, a new one on each navigation, under a dark
// overlay with a slight blur so text and charts stay readable. Pictures are
// served by the server (crates/server/src/backgrounds.rs) as resized JPEGs;
// none are bundled. The next one is fetched and decoded ahead of time so a
// navigation swaps instantly. No picture = the plain background.
// Settings → Appearance is backgroundSettingsCard().
// Sources (#294): the user's screenshots, the bundled Wikimedia Commons car
// and track photos (always shown with their credit line, as their licences
// ask), and AC EVO's own pictures from the content cache. Each can be off.

import './background.css';

export interface Look {
  enabled: boolean;
  /** Overlay opacity 0.3–0.95. */
  darkness: number;
  /** px */
  blur: number;
}

/** Author and licence of a Commons photo (web/public/evo/content.json). */
export interface Credit {
  author: string;
  licence: string;
  licence_url: string;
  /** The file's page on Wikimedia Commons. */
  file: string;
}

export type Source = 'screenshot' | 'photo' | 'evo';

export interface Pick {
  look: Look;
  id: string | null;
  url: string | null;
  source?: Source | null;
  /** Only for a Commons photo; null for screenshots and EVO pictures. */
  credit?: Credit | null;
}

export interface BgSettings extends Look {
  game_folders: boolean;
  folders: string[];
  favour_current: boolean;
  screenshots: boolean;
  photos: boolean;
  evo_pictures: boolean;
}

export interface BgFolder {
  label: string;
  path: string;
  custom: boolean;
  exists: boolean;
  count: number;
}

export interface BgStatus {
  settings: BgSettings;
  folders: BgFolder[];
  count: number;
  /** Pictures per source (with the source on). */
  sources?: { screenshots: number; photos: number; evo: number };
}

/** Pages that paint their own full-screen background (dash, pit wall, phone). */
export function ownBackground(body: { classList: { contains(c: string): boolean } }): boolean {
  return body.classList.contains('dash-mode');
}

/** The CSS variables for a look (theme.css has the defaults). */
export function lookVars(look: Look): Record<string, string> {
  const d = Math.min(0.95, Math.max(0.3, Number.isFinite(look.darkness) ? look.darkness : 0.78));
  const b = Math.min(20, Math.max(0, Number.isFinite(look.blur) ? look.blur : 6));
  return { '--bg-shade': d.toFixed(2), '--bg-blur': `${b}px` };
}

/** One folder per line; blank lines and repeats dropped. */
export function parseFolders(text: string): string[] {
  const out: string[] = [];
  for (const l of text.split(/\r?\n/)) {
    const t = l.trim();
    if (t && !out.includes(t)) out.push(t);
  }
  return out;
}

export function folderLine(f: BgFolder): string {
  if (!f.exists) return 'not found';
  return f.count === 1 ? '1 picture' : `${f.count} pictures`;
}

export interface Ready {
  look: Look;
  id: string | null;
  url: string | null;
  credit: Credit | null;
}

/** The credit line's pieces: "Photo: <author> · <licence>", each linked when it has a link. */
export function creditParts(c: Credit): { author: string; authorHref: string; licence: string; licenceHref: string } {
  const http = (u: string) => (/^https?:\/\//.test(u) ? u : '');
  return { author: c.author.trim() || 'unknown', authorHref: http(c.file), licence: c.licence.trim() || 'see source', licenceHref: http(c.licence_url) };
}

/** "3 pictures" / "none" for a source's line in the settings. */
export function countLine(n: number | undefined, on: boolean): string {
  if (!on) return 'off';
  if (!n) return 'none';
  return n === 1 ? '1 picture' : `${n} pictures`;
}

/** Fetches and preloads pictures: `next()` gives the one decoded ahead of
 * time when there is one (and starts on the one after), else asks now. */
export class Rotator {
  private ahead: Promise<Ready> | null = null;
  private shown: string | null = null;

  constructor(
    private pickFn: (not: string[]) => Promise<Pick>,
    private preload: (url: string) => Promise<void>,
  ) {}

  private fetchOne(not: string[]): Promise<Ready> {
    return this.pickFn(not).then(async (p) => {
      if (p.url) await this.preload(p.url);
      return { look: p.look, id: p.id, url: p.url, credit: (p.source ?? 'photo') === 'photo' ? p.credit ?? null : null };
    });
  }

  /** The picture to show now. */
  async next(): Promise<Ready> {
    const ready = await (this.ahead ?? this.fetchOne(this.shown ? [this.shown] : [])).catch(() => this.fetchOne([]));
    this.ahead = null;
    this.shown = ready.id;
    if (ready.url && ready.look.enabled) {
      const not = [ready.id].filter((x): x is string => !!x);
      this.ahead = this.fetchOne(not);
      this.ahead.catch(() => { this.ahead = null; });
    }
    return ready;
  }

  /** Forget the preloaded one (the settings changed). */
  reset(): void {
    this.ahead = null;
  }
}

function pickHttp(not: string[]): Promise<Pick> {
  const q = not.length ? `?not=${encodeURIComponent(not.join(','))}` : '';
  return fetch(`/api/backgrounds/pick${q}`).then((r) => {
    if (!r.ok) throw new Error(`${r.status}`);
    return r.json() as Promise<Pick>;
  });
}

function preloadImg(url: string): Promise<void> {
  const img = new Image();
  img.src = url;
  return img.decode().catch(() => undefined);
}

let rotator: Rotator | null = null;
let layers: HTMLElement | null = null;
let creditEl: HTMLElement | null = null;

function a(text: string, href: string): Node {
  if (!href) return document.createTextNode(text);
  const l = document.createElement('a');
  l.href = href;
  l.target = '_blank';
  l.rel = 'noopener';
  l.textContent = text;
  return l;
}

function setCredit(c: Credit | null): void {
  if (!creditEl) return;
  creditEl.hidden = !c;
  if (!c) { creditEl.replaceChildren(); return; }
  const p = creditParts(c);
  creditEl.replaceChildren('Photo: ', a(p.author, p.authorHref), ' · ', a(p.licence, p.licenceHref), ' · Wikimedia Commons');
}
let turn = 0;

function applyLook(look: Look): void {
  for (const [k, v] of Object.entries(lookVars(look))) document.documentElement.style.setProperty(k, v);
}

async function show(): Promise<void> {
  if (!rotator || !layers) return;
  const mine = ++turn;
  if (ownBackground(document.body)) { layers.hidden = true; setCredit(null); document.body.classList.remove('has-bg'); return; }
  let r: Ready;
  try {
    r = await rotator.next();
  } catch {
    return; // server unreachable: keep what is there
  }
  if (mine !== turn) return;
  applyLook(r.look);
  const on = r.look.enabled && !!r.url;
  layers.hidden = !on || ownBackground(document.body);
  document.body.classList.toggle('has-bg', !layers.hidden);
  setCredit(layers.hidden ? null : r.credit);
  if (!on || !r.url) return;
  // Two picture layers: the new one fades in over the old (no fade with reduced motion, in CSS).
  const [a, b] = Array.from(layers.querySelectorAll<HTMLElement>('.bg-photo'));
  const front = a.classList.contains('on') ? a : b;
  const back = front === a ? b : a;
  if (front.dataset.id === r.id) return;
  back.style.backgroundImage = `url("${r.url}")`;
  back.dataset.id = r.id ?? '';
  back.classList.add('on');
  front.classList.remove('on');
}

/** Mount once: the layers behind <main>, and a new picture on every navigation. */
export function mountBackground(): void {
  if (layers) return;
  layers = document.createElement('div');
  layers.className = 'bg-layers';
  layers.hidden = true;
  layers.setAttribute('aria-hidden', 'true');
  layers.append(Object.assign(document.createElement('div'), { className: 'bg-photo' }), Object.assign(document.createElement('div'), { className: 'bg-photo' }), Object.assign(document.createElement('div'), { className: 'bg-shade' }));
  document.body.prepend(layers);
  // The credit sits outside the layers: they ignore the pointer, its links must not.
  creditEl = Object.assign(document.createElement('div'), { className: 'bg-credit', hidden: true });
  document.body.append(creditEl);
  rotator = new Rotator(pickHttp, preloadImg);
  // After the router's own hashchange handler, so the page's mode class is set.
  window.addEventListener('hashchange', () => queueMicrotask(() => void show()));
  queueMicrotask(() => void show());
}

/** Settings changed: drop the preloaded picture and pick again. */
export function refreshBackground(): void {
  rotator?.reset();
  void show();
}

// ---------------------------------------------------------------- Settings → Appearance

function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function srcRow(input: HTMLInputElement, label: string, hint: string, count: string): HTMLElement {
  return h('label', { class: 'bgset-row bgset-on bgset-src' }, input, h('span', { class: 'bgset-src-l' }, label), h('span', { class: 'bgset-src-h' }, hint), h('span', { class: 'bgset-n' }, count));
}

/** The Appearance card on the Settings page; `#/settings/appearance` scrolls to it. */
export function backgroundSettingsCard(): HTMLElement {
  const card = h('section', { class: 'combo bgset', id: 'appearance' }, h('h3', {}, 'Appearance'), h('p', { class: 'muted' }, 'Loading…'));
  void fillCard(card);
  return card;
}

async function fillCard(card: HTMLElement): Promise<void> {
  let st: BgStatus;
  try {
    const r = await fetch('/api/backgrounds');
    if (!r.ok) throw new Error(await r.text());
    st = (await r.json()) as BgStatus;
  } catch (e) {
    card.replaceChildren(h('h3', {}, 'Appearance'), h('p', { class: 'error' }, `Could not load: ${e}`));
    return;
  }
  const s = st.settings;
  const box = (on: boolean) => { const i = h('input', { type: 'checkbox' }); i.checked = on; return i; };
  const range = (min: string, max: string, step: string, v: number) => { const i = h('input', { type: 'range', min, max, step }); i.value = String(v); return i; };
  const enabled = box(s.enabled);
  const darkness = range('0.3', '0.95', '0.01', s.darkness);
  const blur = range('0', '20', '1', s.blur);
  const games = box(s.game_folders);
  const favour = box(s.favour_current);
  const shots = box(s.screenshots ?? true);
  const photos = box(s.photos ?? true);
  const evo = box(s.evo_pictures ?? true);
  const src = st.sources;
  const custom = h('textarea', { class: 'bgset-folders', rows: '3', spellcheck: 'false', placeholder: 'One folder per line' });
  custom.value = s.folders.join('\n');
  const dVal = h('span', { class: 'bgset-val' });
  const bVal = h('span', { class: 'bgset-val' });
  const msg = h('span', { class: 'bgset-msg' });
  const current = (): BgSettings => ({ enabled: enabled.checked, darkness: Number(darkness.value), blur: Number(blur.value), game_folders: games.checked, favour_current: favour.checked, folders: parseFolders(custom.value), screenshots: shots.checked, photos: photos.checked, evo_pictures: evo.checked });
  // Darkness and blur show on the page as they move; Save keeps them.
  const preview = () => {
    const c = current();
    dVal.textContent = `${Math.round(c.darkness * 100)}%`;
    bVal.textContent = `${c.blur} px`;
    applyLook(c);
  };
  darkness.oninput = preview;
  blur.oninput = preview;
  preview();
  const save = h('button', { class: 'btn', type: 'button' }, 'Save');
  save.onclick = async () => {
    const r = await fetch('/api/backgrounds/settings', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(current()) });
    if (!r.ok) { msg.textContent = await r.text(); msg.className = 'bgset-msg bad'; return; }
    refreshBackground();
    await fillCard(card);
    const m = card.querySelector('.bgset-msg');
    if (m) { m.textContent = 'Saved.'; m.className = 'bgset-msg ok'; }
  };
  const next = h('button', { class: 'btn ghost', type: 'button' }, 'Another picture');
  next.onclick = () => void show();
  const row = (label: string, ...kids: (Node | string)[]) => h('label', { class: 'bgset-row' }, h('span', { class: 'bgset-l' }, label), ...kids);
  const list = h('ul', { class: 'bgset-list' }, ...st.folders.map((f) =>
    h('li', { class: f.exists ? '' : 'missing' }, h('span', { class: 'bgset-lbl' }, f.label), h('span', { class: 'bgset-path' }, f.path), h('span', { class: 'bgset-n' }, folderLine(f)))));
  card.replaceChildren(
    h('h3', {}, 'Appearance'),
    h('p', { class: 'muted' }, 'A random picture behind every page, a new one each time you change page. Nothing is copied into laptrace; resized copies of your screenshots are kept next to the database.'),
    h('label', { class: 'bgset-row bgset-on' }, enabled, ' Background picture'),
    row('Darkness', darkness, dVal),
    row('Blur', blur, bVal),
    h('label', { class: 'bgset-row bgset-on' }, favour, ' Prefer pictures of the car or track you drove last'),
    h('h4', { class: 'bgset-h' }, 'Pictures from'),
    srcRow(photos, 'Car and track photos', 'Wikimedia Commons, shipped with laptrace; each one shows its author and licence', countLine(src?.photos, photos.checked)),
    srcRow(evo, 'AC EVO’s own pictures', 'read from your EVO install when you open the EVO page; never copied out', countLine(src?.evo, evo.checked)),
    srcRow(shots, 'Your screenshots', 'the folders below', countLine(src?.screenshots, shots.checked)),
    h('div', { class: 'bgset-shots' },
      h('label', { class: 'bgset-row bgset-on' }, games, ' Look in the games’ and Steam’s screenshot folders'),
      st.folders.length ? list : h('p', { class: 'muted' }, 'No folders.'),
      row('Your folders', custom)),
    h('p', { class: 'muted bgset-total' }, st.count === 1 ? '1 picture in all.' : `${st.count} pictures in all.`),
    h('div', { class: 'bgset-actions' }, save, next, msg),
  );
  if (location.hash.startsWith('#/settings/appearance')) card.scrollIntoView({ block: 'start' });
}
