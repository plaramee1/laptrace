// Exclude, restore or delete a session (#90). Excluded laps stay stored but
// count nowhere; the sessions list and the laps list hide them unless asked.

import './exclude.css';

/** Anything the server may mark as excluded (a session or a lap; the flag is absent on older servers). */
export type MaybeExcluded = object;

export const SHOW_EXCLUDED_KEY = 'laptrace.showExcluded';

export const isExcluded = (x: MaybeExcluded) => (x as { excluded?: boolean }).excluded === true;

/** The rows to show: excluded ones only when asked. */
export function visible<T extends MaybeExcluded>(rows: T[], showExcluded: boolean): T[] {
  return showExcluded ? rows : rows.filter((r) => !isExcluded(r));
}

export function loadShowExcluded(): boolean {
  try {
    return localStorage.getItem(SHOW_EXCLUDED_KEY) === '1';
  } catch {
    return false;
  }
}

/** What the delete confirm says. */
export function deleteQuestion(lapCount: number): string {
  const laps = `${lapCount} lap${lapCount === 1 ? '' : 's'}`;
  return `Delete this session for good?\n\nIts ${laps}, its race log entry and its goals are removed. The nightly backup keeps a copy for 14 days.`;
}

async function call(method: 'POST' | 'DELETE', url: string): Promise<unknown> {
  const r = await fetch(url, { method });
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return r.json();
}

export const excludeSession = (key: number) => call('POST', `/api/sessions/${key}/exclude`);
export const restoreSession = (key: number) => call('POST', `/api/sessions/${key}/restore`);
export const deleteSession = (key: number) => call('DELETE', `/api/sessions/${key}`);

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

/** "Show excluded" checkbox; remembers the choice and calls `onChange`. */
export function showExcludedToggle(count: number, onChange: () => void): HTMLElement {
  const box = el('input', { type: 'checkbox' }) as HTMLInputElement;
  box.checked = loadShowExcluded();
  box.onchange = () => {
    try { localStorage.setItem(SHOW_EXCLUDED_KEY, box.checked ? '1' : '0'); } catch { /* private mode */ }
    onChange();
  };
  return el('label', { class: 'filter show-excluded', title: 'Excluded sessions do not count in any stat' }, box, `Show excluded${count ? ` (${count})` : ''}`);
}

/** Small exclude / restore link for a row of the sessions list. */
export function rowAction(s: { key: number } & MaybeExcluded, onDone: () => void): HTMLElement {
  const b = el('button', { class: 'mini excl', title: isExcluded(s) ? 'Count this session in stats again' : 'Leave this session out of every stat' },
    isExcluded(s) ? 'restore' : 'exclude');
  b.onclick = async (ev) => {
    ev.stopPropagation();
    b.setAttribute('disabled', '');
    try {
      await (isExcluded(s) ? restoreSession(s.key) : excludeSession(s.key));
      onDone();
    } catch (e) {
      b.removeAttribute('disabled');
      b.title = `Failed: ${e}`;
    }
  };
  return b;
}

/** The session page's buttons: exclude / restore, and delete with a confirm naming the lap count. */
export function sessionActions(s: { key: number; lap_count: number } & MaybeExcluded, onChange: () => void): HTMLElement {
  const err = el('span', { class: 'error' });
  const toggle = el('button', { class: 'excl-btn' }, isExcluded(s) ? 'Restore' : 'Exclude from stats');
  toggle.title = isExcluded(s) ? 'Count this session in PB, progress and every stat again' : 'Keep the laps but leave them out of PB, ideal lap, progress and every stat';
  toggle.onclick = async () => {
    toggle.setAttribute('disabled', '');
    try {
      await (isExcluded(s) ? restoreSession(s.key) : excludeSession(s.key));
      onChange();
    } catch (e) {
      toggle.removeAttribute('disabled');
      err.textContent = ` ${e}`;
    }
  };
  const del = el('button', { class: 'excl-btn danger' }, 'Delete…');
  del.onclick = async () => {
    if (!confirm(deleteQuestion(s.lap_count))) return;
    del.setAttribute('disabled', '');
    try {
      await deleteSession(s.key);
      location.hash = '#/sessions';
    } catch (e) {
      del.removeAttribute('disabled');
      err.textContent = ` ${e}`;
    }
  };
  return el('div', { class: 'excl-actions' }, toggle, del, err);
}

/** The note at the top of an excluded session's page. */
export function excludedBanner(): HTMLElement {
  return el('p', { class: 'excl-banner' }, 'Excluded: these laps do not count in your best, ideal lap, progress, goals or any other stat.');
}
