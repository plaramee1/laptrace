// Setup assistant (#104): the findings for a car and track turned into a
// concrete setup change, saved as a NEW AC (.ini) or ACC (.json, #118) setup
// file only when asked.

import './setupasst.css';
import { prettySetupKey } from './setup';

export interface Change {
  key: string;
  from: number;
  to: number;
  label: string;
  why: string;
  /** In the game's units when a click is not one (ACC pressures: "26.3 psi"). */
  from_text?: string;
  to_text?: string;
}

export interface Proposal {
  supported: boolean;
  note: string | null;
  base_lap: number | null;
  base_at: number | null;
  /** ACC: the setup file the changes start from, and the ones to pick from. */
  base_file?: string | null;
  bases?: string[];
  ext?: string;
  changes: Change[];
  notes: string[];
  balance_laps: number;
  has_pressure: boolean;
  name: string;
  folder: string | null;
  existing: string[];
}

export interface Combo {
  game: string;
  track: string;
  layout: string;
  car: string;
  /** ACC: the base setup file picked. */
  base?: string;
}

export const PREFIX = 'laptrace – ';

/** "laptrace – softer front ARB.ini" (".json" for ACC); the server adds " (2)" if it is taken. */
export function fileName(name: string, ext = 'ini'): string {
  const n = name.replace(/[/\\:*?"<>|]/g, '').trim();
  return `${PREFIX}${n || 'setup change'}.${ext}`;
}

/** "Anti-roll bar front 2 → 1 (−1)"; "Tyre pressure FL 26.3 → 25.2 psi (−11 clicks)". */
export function changeText(c: Change): string {
  const dir = c.to > c.from ? '+' : '−';
  const n = Math.abs(c.to - c.from);
  if (c.from_text && c.to_text) {
    const unit = c.to_text.replace(/^[\d.\-]+\s*/, '');
    const from = unit && c.from_text.endsWith(unit) ? c.from_text.slice(0, -unit.length).trim() : c.from_text;
    return `${prettySetupKey(c.key)} ${from} → ${c.to_text} (${dir}${n} click${n === 1 ? '' : 's'})`;
  }
  return `${prettySetupKey(c.key)} ${c.from} → ${c.to} (${dir}${n})`;
}

const gameName = (g: string) => (g === 'acc' ? 'ACC' : 'AC');

/** What was looked at, in one line. */
export function sourcesLine(p: Proposal): string {
  const bal = p.balance_laps ? `balance from the last ${p.balance_laps} lap${p.balance_laps === 1 ? '' : 's'}` : 'no balance readings yet';
  const psi = p.has_pressure ? 'tyre pressures from the latest stint' : 'no pressure advice yet';
  return `Based on ${bal}; ${psi}.`;
}

/** The save request for the changes kept. */
export function saveBody(c: Combo, p: Proposal, kept: Change[], name: string) {
  const base = p.base_file ? { base: p.base_file } : {};
  return { ...c, ...base, base_lap: p.base_lap, name, changes: kept.map((k) => ({ key: k.key, to: k.to })) };
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const when = (ms: number) => new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });

/** ACC: pick another saved setup as the base. */
function basePicker(p: Proposal, again: (base: string) => void): HTMLElement | string {
  const bases = p.bases ?? [];
  if (bases.length < 2) return '';
  const sel = el('select', {}, ...bases.map((b) => el('option', b === p.base_file ? { value: b, selected: '' } : { value: b }, b))) as HTMLSelectElement;
  sel.addEventListener('change', () => again(sel.value));
  return el('label', { class: 'sa-base muted' }, 'Start from ', sel);
}

function render(box: HTMLElement, c: Combo, p: Proposal, again: (base: string) => void) {
  if (!p.supported) {
    box.replaceChildren(el('p', { class: 'muted' }, p.note ?? 'Not available.'), p.folder ? el('p', { class: 'muted hint' }, `Setups folder: ${p.folder}`) : '');
    return;
  }
  const from = p.base_file
    ? `Starting from your ACC setup ${p.base_file} (saved ${p.base_at ? when(p.base_at) : '?'}).`
    : `Starting from the setup of your latest lap (${p.base_at ? when(p.base_at) : '?'}).`;
  const head = el('div', {}, el('p', { class: 'muted' }, `${from} ${sourcesLine(p)}`), basePicker(p, again));
  const notes = p.notes.length ? el('ul', { class: 'sa-notes muted' }, ...p.notes.map((n) => el('li', {}, n))) : '';
  if (p.changes.length === 0) {
    box.replaceChildren(head, el('p', {}, 'Nothing to change: no clear pattern in the findings.'), notes);
    return;
  }
  const boxes: Array<{ c: Change; input: HTMLInputElement }> = [];
  const list = el('ul', { class: 'sa-changes' });
  for (const ch of p.changes) {
    const input = el('input', { type: 'checkbox' }) as HTMLInputElement;
    input.checked = true;
    boxes.push({ c: ch, input });
    list.append(el('li', {}, el('label', {}, input, ' ', el('b', {}, changeText(ch))), el('div', { class: 'muted' }, ch.why)));
  }
  const name = el('input', { type: 'text', class: 'sa-name', value: p.name, maxlength: '80' }) as HTMLInputElement;
  const ext = p.ext ?? 'ini';
  const file = el('code', {}, fileName(p.name, ext));
  name.addEventListener('input', () => (file.textContent = fileName(name.value, ext)));
  const status = el('p', { class: 'muted sa-status' });
  const save = el('button', { type: 'button' }, 'Save as a new setup') as HTMLButtonElement;
  if (!p.folder) save.disabled = true;
  save.addEventListener('click', async () => {
    const kept = boxes.filter((b) => b.input.checked).map((b) => b.c);
    if (!kept.length) {
      status.textContent = 'Tick at least one change.';
      return;
    }
    save.disabled = true;
    status.textContent = 'Saving…';
    try {
      const r = await fetch('/api/setupasst/save', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(saveBody(c, p, kept, name.value)) });
      if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
      const s = (await r.json()) as { file: string };
      status.replaceChildren('Saved ', el('b', {}, s.file), `. In ${gameName(c.game)}, load it from the setup screen for this car and track.`);
    } catch (e) {
      status.textContent = `Not saved: ${e instanceof Error ? e.message : e}`;
      save.disabled = false;
    }
  });
  const where = p.folder
    ? el('p', { class: 'muted hint' }, `Goes to ${p.folder}. Existing setups there are never touched`, p.existing.length ? ` (${p.existing.join(', ')}).` : '.')
    : el('p', { class: 'error' }, p.note ?? `${gameName(c.game)} setups folder not found.`);
  box.replaceChildren(head, list, notes, el('div', { class: 'sa-save' }, el('label', {}, PREFIX, name), ' ', save), el('p', { class: 'muted hint' }, 'File: ', file), where, status);
}

/** The setup page's assistant for one car and track: nothing is looked up or written until asked. */
export function setupAssistant(c: Combo): HTMLElement {
  const box = el('div', { class: 'sa-body' });
  const go = el('button', { type: 'button' }, 'Suggest a setup change') as HTMLButtonElement;
  const look = async (base?: string) => {
    go.disabled = true;
    box.replaceChildren(el('p', { class: 'muted' }, 'Looking at the findings…'));
    const combo: Combo = { game: c.game, track: c.track, layout: c.layout, car: c.car, ...(base ? { base } : {}) };
    try {
      const r = await fetch(`/api/setupasst?${new URLSearchParams(combo as unknown as Record<string, string>)}`);
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      render(box, combo, (await r.json()) as Proposal, (b) => void look(b));
    } catch (e) {
      box.replaceChildren(el('p', { class: 'error' }, `Could not make a suggestion: ${e}`));
    }
    go.disabled = false;
    go.textContent = 'Look again';
  };
  go.addEventListener('click', () => void look());
  return el('div', { class: 'setupasst' }, el('h3', {}, 'Setup assistant ', go), box);
}

export interface AccCombo extends Combo {
  laps: number;
  last_driven: number;
}

const pretty = (s: string) => s.replace(/_/g, ' ').replace(/\b\w/g, (m) => m.toUpperCase());

/** ACC cars and tracks driven, each with the assistant (ACC laps carry no
 *  setup, so they are not among the setup page's groups). Empty if none. */
export function accSetupSection(): HTMLElement {
  const box = el('div', { class: 'sa-acc' });
  void (async () => {
    try {
      const r = await fetch('/api/setupasst/acc');
      if (!r.ok) return;
      const combos = (await r.json()) as AccCombo[];
      if (!combos.length) return;
      box.replaceChildren(...combos.map((c) => el('section', { class: 'combo' },
        el('h2', {}, `${pretty(c.track)}${c.layout ? ' · ' + pretty(c.layout) : ''}`,
          el('span', { class: 'muted' }, ` — ${pretty(c.car)} · ACC · ${c.laps} lap${c.laps === 1 ? '' : 's'}, starts from a setup saved in ACC`)),
        setupAssistant(c))));
    } catch {
      /* no ACC section */
    }
  })();
  return box;
}
