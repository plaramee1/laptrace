// Chatty engineer (#161): the Settings preview of the short encouragement and
// awareness lines the engineer adds at Chattiness "Chatty". Server: banter.rs.

import './banter.css';

export type BanterMode = 'race' | 'practice' | 'qualifying' | 'any';
export interface BanterGroup { mode: BanterMode; lines: string[] }

export const MODE_LABEL: Record<BanterMode, string> = {
  race: 'Race',
  practice: 'Practice',
  qualifying: 'Qualifying / hotlap',
  any: 'Any session',
};

/** Groups in a fixed order, empty ones dropped, each line once. */
export function tidyGroups(groups: BanterGroup[]): BanterGroup[] {
  const order: BanterMode[] = ['race', 'practice', 'qualifying', 'any'];
  return order
    .map((mode) => ({ mode, lines: [...new Set(groups.filter((g) => g.mode === mode).flatMap((g) => g.lines))] }))
    .filter((g) => g.lines.length > 0);
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

/** Settings card: a button that lists sample lines per session type. */
export function banterPreview(): HTMLElement {
  const list = el('div', 'bt-groups');
  const button = el('button', '', 'Show sample lines');
  button.type = 'button';
  let open = false;
  button.onclick = async () => {
    open = !open;
    button.textContent = open ? 'Hide sample lines' : 'Show sample lines';
    if (!open) return list.replaceChildren();
    try {
      const r = await fetch('/api/engineer/banter');
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const groups = tidyGroups(await r.json());
      list.replaceChildren(...groups.map((g) => el('div', 'bt-group',
        el('div', 'bt-mode', MODE_LABEL[g.mode]),
        el('ul', '', ...g.lines.map((l) => el('li', '', l))))));
    } catch (e) {
      list.replaceChildren(el('p', 'error', `Could not load the lines: ${e}`));
    }
  };
  return el('section', 'combo bt',
    el('h3', '', 'Chatty engineer'),
    el('p', 'muted', 'At chattiness "Chatty" the engineer adds short lines of encouragement and awareness: passes, the car behind, PBs, clean laps, the flag. At most one every 30 s, never next to a spotter, flag, fuel or pit call. Normal and Minimal never say them.'),
    el('div', 'bt-actions', button),
    list,
  );
}
