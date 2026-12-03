// Liveries in the EVO launcher (#145). EVO's garage save holds one id per car,
// version and livery, so choosing a livery is choosing that id; the server
// sends it only when it could match EVO's ids to the liveries (evolivery.rs).

import './evolivery.css';
import type { EvoCar, LaunchStatus, Pick } from './evomods';

export interface EvoLivery {
  name: string;
  image: string;
  /** EVO's own name for it. */
  label?: string;
  /** The version of the car ("ABS TC"), when it has several. */
  version?: string | null;
  /** Race number on it; 0: none. */
  number?: number;
  /** null: display only. */
  guid?: string | null;
}

// ------------------------------------------------------------------ logic (tested)

/** Can this car's livery be chosen here, with something to choose from? */
export function choosable(c: EvoCar): boolean {
  return (c.liveries ?? []).filter((l) => l.guid).length > 1;
}

export function pickedCar(s: LaunchStatus, p: Pick): EvoCar | undefined {
  const guid = p.car ?? s.cars.find((c) => c.selected)?.guid;
  return guid ? s.cars.find((c) => c.guid === guid) : undefined;
}

/** The livery a car is on: the one picked, else the one EVO has or last had. */
export function currentLivery(c: EvoCar, picked: string | undefined): EvoLivery | undefined {
  const ls = c.liveries ?? [];
  return (picked && ls.find((l) => l.guid === picked)) || ls.find((l) => !!l.guid && l.guid === c.guid) || (ls.some((l) => l.guid) ? undefined : ls[0]);
}

/** The id to write for a pick: the livery's when it is one of the picked car's, else the car's. */
export function pickGuid(s: LaunchStatus, p: Pick): string | undefined {
  if (p.livery && pickedCar(s, p)?.liveries?.some((l) => l.guid === p.livery)) return p.livery;
  return p.car;
}

/** By version, in EVO's order; one group without a name when there is one version. */
export function liveryGroups(ls: EvoLivery[]): { version: string; list: EvoLivery[] }[] {
  const out: { version: string; list: EvoLivery[] }[] = [];
  for (const l of ls) {
    const version = l.version ?? '';
    const g = out.find((x) => x.version === version);
    if (g) g.list.push(l);
    else out.push({ version, list: [l] });
  }
  return out;
}

/** "Global Cup ND2 · Plain · no. 7" */
export function liveryLine(l: EvoLivery): string {
  return [l.version, l.label || `Livery ${l.name}`, l.number ? `no. ${l.number}` : ''].filter((x, i, a) => x && a.indexOf(x) === i).join(' · ');
}

/** "9 liveries · 3 versions" */
export function liveryCount(ls: EvoLivery[]): string {
  const v = liveryGroups(ls).length;
  return `${ls.length} liveries${v > 1 ? ` · ${v} versions` : ''}`;
}

// ------------------------------------------------------------------ page

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** Every livery as a picture, under its version's name. */
export function liveryTiles(c: EvoCar, now: EvoLivery | undefined, onPick: (l: EvoLivery) => void): HTMLElement {
  const host = el('div', { class: 'evl' });
  const ls = c.liveries ?? [];
  const choose = choosable(c);
  for (const g of liveryGroups(ls)) {
    const row = el('div', { class: 'evl-row' });
    for (const l of g.list) {
      const on = l === now;
      const off = choose && !l.guid;
      const text = liveryLine(l) + (off ? ' (EVO has no id for it yet: pick it once in EVO)' : '');
      const b = el('button', { type: 'button', class: `evo-livery evl-t${on ? ' on' : ''}`, title: text, 'aria-pressed': String(on), ...(off ? { disabled: '' } : {}) },
        l.image ? el('img', { src: l.image, alt: text, loading: 'lazy' }) : el('span', { class: 'evl-none' }, l.name));
      b.onclick = () => {
        host.querySelectorAll('.evl-t').forEach((x) => { x.classList.toggle('on', x === b); x.setAttribute('aria-pressed', String(x === b)); });
        onPick(l);
      };
      row.append(b);
    }
    host.append(...(g.version ? [el('div', { class: 'evl-v' }, g.version)] : []), row);
  }
  return host;
}

/** The Drive panel's Livery row; null when there is nothing to choose. */
export function liveryRow(c: EvoCar | undefined, picked: string | undefined, onPick: (guid: string) => void): HTMLElement | null {
  if (!c || !choosable(c)) return null;
  const now = currentLivery(c, picked);
  const line = el('div', { class: 'evl-line' }, now ? liveryLine(now) : 'As in EVO');
  return el('div', { class: 'evo-wrow evl-wrow' }, el('span', {}, 'Livery'),
    el('div', {}, line, liveryTiles(c, now, (l) => { line.textContent = liveryLine(l); if (l.guid) onPick(l.guid); })));
}
