// Sessions that look like tests (#107): the server spots them (GET /api/junk),
// the sessions list asks "looks like a test, exclude?" under the row. One click
// excludes it through #90; "Keep" hides the question for that session for good.
// Nothing is excluded without that click.

import './junk.css';
import { excludeSession } from './exclude';

export interface Suspect {
  /** Session key (id of its first lap). */
  key: number;
  /** Why, in words: "only 1 timed lap, no valid lap". */
  text: string;
}

export const KEPT_KEY = 'laptrace.junkKept';

export function loadKept(): Set<number> {
  try {
    const v = JSON.parse(localStorage.getItem(KEPT_KEY) ?? '[]');
    return new Set(Array.isArray(v) ? v.filter((x): x is number => typeof x === 'number') : []);
  } catch {
    return new Set();
  }
}

export function saveKept(kept: Set<number>) {
  try { localStorage.setItem(KEPT_KEY, JSON.stringify([...kept])); } catch { /* private mode */ }
}

/** The suspects to ask about: shown on the list and not kept before. */
export function toAsk(suspects: Suspect[], shown: Set<number>, kept: Set<number>): Suspect[] {
  return suspects.filter((s) => shown.has(s.key) && !kept.has(s.key));
}

/** The question under a row. */
export function question(s: Suspect): string {
  return `Looks like a test: ${s.text}. Exclude it from stats?`;
}

export async function listSuspects(): Promise<Suspect[]> {
  const r = await fetch('/api/junk');
  if (!r.ok) throw new Error(`/api/junk: HTTP ${r.status}`);
  return r.json();
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function promptRow(s: Suspect, cols: number, onExcluded: () => void): HTMLTableRowElement {
  const row = el('tr', { class: 'junk-row' });
  const yes = el('button', { class: 'junk-btn', title: 'Keep the laps but leave them out of every stat (can be restored)' }, 'Exclude');
  const no = el('button', { class: 'junk-btn quiet', title: 'It was a real session: stop asking' }, 'Keep');
  const err = el('span', { class: 'error' });
  yes.onclick = async () => {
    yes.setAttribute('disabled', '');
    try {
      await excludeSession(s.key);
      onExcluded();
    } catch (e) {
      yes.removeAttribute('disabled');
      err.textContent = ` ${e}`;
    }
  };
  no.onclick = () => {
    const kept = loadKept();
    kept.add(s.key);
    saveKept(kept);
    row.previousElementSibling?.classList.remove('junk-suspect');
    row.remove();
  };
  row.append(el('td', { colspan: String(cols) }, el('span', { class: 'junk-q' }, question(s)), yes, no, err));
  return row;
}

/**
 * Put the question under each suspect row of the sessions table (rows carry
 * `data-key`). Quietly does nothing if the server cannot say.
 */
export async function addJunkPrompts(table: HTMLTableElement, onChange: () => void): Promise<void> {
  let suspects: Suspect[];
  try {
    suspects = await listSuspects();
  } catch {
    return;
  }
  const rows = new Map<number, HTMLTableRowElement>();
  for (const tr of table.querySelectorAll<HTMLTableRowElement>('tr[data-key]')) rows.set(Number(tr.dataset.key), tr);
  for (const s of toAsk(suspects, new Set(rows.keys()), loadKept())) {
    const tr = rows.get(s.key)!;
    tr.classList.add('junk-suspect');
    tr.after(promptRow(s, tr.cells.length, onChange));
  }
}
