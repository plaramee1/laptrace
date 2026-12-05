// Pace notes on a stage's page (#76): the notes generated from the best run
// (server pacenotes.rs), on the route map and as an editable list, and the
// co-driver's switch (server codriver.rs) that reads them ahead in AC Rally.

import './pacenotes.css';
import { fmtLap } from './api';
import { VOICES } from './engineer';
import { CHIP_ROWS, applyChip, callKind, chipOn, parseCall } from './pacecall';
import { mountRecce } from './recce';
import './recce.css';

export interface Note {
  at_m: number;
  text: string;
  kind: string;
  detail?: {
    end_m: number;
    dir?: string;
    severity?: number;
    radius_m?: number;
    angle_deg: number;
    mods: string[];
    caution: boolean;
    into: boolean;
    dist_m?: number;
  };
}

export interface StageNotes {
  track: string;
  layout: string;
  length_m: number;
  run_id: number | null;
  run_ms: number | null;
  runs: number;
  edited: boolean;
  notes: Note[];
  generated: Note[];
  route: Array<[number, number]>;
}

export interface CodriverSettings { enabled: boolean; voice: string; speed: number; lead_s: number }

// ------------------------------------------------------------------ helpers (tested)

/** Route points are every this many metres (server ROUTE_STEP_M). */
export const ROUTE_STEP_M = 10;

export const fmtAt = (m: number) => `${(m / 1000).toFixed(2)} km`;

/** The list as it is saved: trimmed, empty ones dropped, by distance. */
export function cleanNotes(notes: Note[]): Note[] {
  return notes
    .map((n) => ({ at_m: Math.max(0, Math.round(n.at_m * 10) / 10), text: n.text.trim(), kind: n.kind || 'note' }))
    .filter((n) => n.text && Number.isFinite(n.at_m))
    .sort((a, b) => a.at_m - b.at_m);
}

/** Same notes (distance and text)? */
export function sameNotes(a: Note[], b: Note[]): boolean {
  const ca = cleanNotes(a), cb = cleanNotes(b);
  return ca.length === cb.length && ca.every((n, i) => n.at_m === cb[i].at_m && n.text === cb[i].text);
}

/** A new empty note after row `i` (halfway to the next, or 100 m on), or at the start for -1. */
export function addAfter(notes: Note[], i: number, length_m: number): { notes: Note[]; index: number } {
  const from = i >= 0 ? notes[i].at_m : 0;
  const to = notes[i + 1]?.at_m ?? Math.min(length_m, from + 200);
  const at = Math.round((from + to) / 2);
  const out = [...notes];
  out.splice(i + 1, 0, { at_m: at, text: '', kind: 'note' });
  return { notes: out, index: i + 1 };
}

/** Where a note is on the route (nearest route point). */
export function routeAt(route: Array<[number, number]>, at_m: number): [number, number] | null {
  if (!route.length) return null;
  return route[Math.max(0, Math.min(route.length - 1, Math.round(at_m / ROUTE_STEP_M)))];
}

/** A note's look on the map and in the list. */
export function noteClass(n: Pick<Note, 'text' | 'kind'>): string {
  const t = n.text.toLowerCase();
  if (/\bcaution\b/.test(t)) return 'caution';
  if (n.kind === 'jump' || /\bjump\b/.test(t)) return 'jump';
  if (n.kind === 'crest' || /\bcrest\b/.test(t)) return 'crest';
  if (/\bleft\b/.test(t)) return 'left';
  if (/\bright\b/.test(t)) return 'right';
  return 'other';
}

/** How a note was worked out, for its tooltip. */
export function noteWhy(n: Note): string {
  const d = n.detail;
  if (!d) return '';
  const parts: string[] = [];
  if (d.radius_m != null) parts.push(`tightest ${Math.round(d.radius_m)} m radius`);
  if (d.angle_deg) parts.push(`${Math.round(d.angle_deg)}°`);
  if (d.end_m > n.at_m) parts.push(`${Math.round(d.end_m - n.at_m)} m long`);
  if (d.caution) parts.push('you slowed far more than its radius needs on most runs');
  return parts.join(', ');
}

// ------------------------------------------------------------------ export / import (#344)

export const FILE_FORMAT = 'laptrace-pacenotes';

export interface NotesFile {
  format: string;
  version: number;
  track: string;
  layout: string;
  length_m: number;
  exported_at: string;
  notes: Note[];
}

/** A stage's notes as a small JSON file. */
export function notesFile(st: Pick<StageNotes, 'track' | 'layout' | 'length_m'>, notes: Note[], now = new Date()): NotesFile {
  return { format: FILE_FORMAT, version: 1, track: st.track, layout: st.layout, length_m: Math.round(st.length_m), exported_at: now.toISOString(), notes: cleanNotes(notes) };
}

export const fileName = (st: Pick<StageNotes, 'track' | 'layout'>) =>
  `${[st.track, st.layout].filter(Boolean).join('-').replace(/[^A-Za-z0-9_-]+/g, '_')}-pacenotes.json`;

/** Read an exported file back: the notes, and a warning when it is from another stage or runs past this one's end. */
export function readNotesFile(text: string, st: Pick<StageNotes, 'track' | 'layout' | 'length_m'>): { notes: Note[]; warning?: string } {
  let f: Partial<NotesFile>;
  try { f = JSON.parse(text) as Partial<NotesFile>; } catch { throw new Error('not a JSON file'); }
  if (f?.format !== FILE_FORMAT || !Array.isArray(f.notes)) throw new Error('not a laptrace pace-notes file');
  if (f.notes.length > 1000) throw new Error('too many notes');
  const notes = cleanNotes(f.notes
    .filter((n): n is Note => !!n && typeof n === 'object' && Number.isFinite(Number((n as Note).at_m)) && typeof (n as Note).text === 'string')
    .map((n) => ({ at_m: Number(n.at_m), text: n.text.slice(0, 80), kind: typeof n.kind === 'string' ? n.kind : callKind(parseCall(n.text)) })));
  if (!notes.length) throw new Error('no notes in the file');
  const warn: string[] = [];
  if (f.track !== st.track || (f.layout ?? '') !== st.layout) warn.push(`These notes are from ${[f.track, f.layout].filter(Boolean).join(' · ') || 'another stage'}.`);
  const past = notes.filter((n) => st.length_m > 0 && n.at_m > st.length_m + 50).length;
  if (past) warn.push(`${past} note${past === 1 ? '' : 's'} past the finish.`);
  return { notes, warning: warn.join(' ') || undefined };
}

// ------------------------------------------------------------------ DOM

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const SVG = 'http://www.w3.org/2000/svg';
function svg<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string | number> = {}, ...kids: (Node | string)[]): SVGElementTagNameMap[K] {
  const e = document.createElementNS(SVG, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  e.append(...kids);
  return e;
}

/** Fit [x, z] points into w×h (AC: x right, z down). */
function fitter(pts: Array<[number, number]>, w: number, h: number, pad = 18): (p: [number, number]) => [number, number] {
  if (!pts.length) return () => [w / 2, h / 2];
  const xs = pts.map((p) => p[0]), zs = pts.map((p) => p[1]);
  const [x0, x1, z0, z1] = [Math.min(...xs), Math.max(...xs), Math.min(...zs), Math.max(...zs)];
  const k = Math.min((w - 2 * pad) / Math.max(x1 - x0, 1), (h - 2 * pad) / Math.max(z1 - z0, 1));
  const ox = (w - (x1 - x0) * k) / 2, oz = (h - (z1 - z0) * k) / 2;
  return ([x, z]) => [ox + (x - x0) * k, oz + (z - z0) * k];
}

/** The pace notes panel of one stage, filled into `host` (a section). */
export function mountPaceNotes(host: HTMLElement, track: string, layout: string): void {
  host.classList.add('pn');
  host.replaceChildren(el('div', { class: 'label' }, 'Pace notes'), el('p', { class: 'muted' }, 'Loading pace notes…'));
  const q = new URLSearchParams({ track, layout });
  let st: StageNotes;
  let notes: Note[] = [];
  let sel = -1;

  const load = async (method = 'GET', body?: unknown) => {
    const r = await fetch(`/api/pacenotes?${method === 'PUT' ? '' : q}`, body ? { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) } : { method });
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    st = (await r.json()) as StageNotes;
    notes = st.notes.map((n) => ({ ...n }));
    sel = -1;
    render();
  };

  const status = el('span', { class: 'muted pn-status' });
  const mapBox = el('div', { class: 'pn-map-box' });
  const list = el('div', { class: 'pn-list' });
  const save = el('button', { class: 'btn sm', type: 'button' }, 'Save');
  const discard = el('button', { class: 'btn sm ghost', type: 'button' }, 'Discard changes');
  const reset = el('button', { class: 'btn sm ghost', type: 'button', title: 'Throw your edits away and use the notes made from the best run' }, 'Back to generated');
  const add = el('button', { class: 'btn sm ghost', type: 'button' }, '+ Note');
  const exportBtn = el('button', { class: 'btn sm ghost', type: 'button', title: 'Download these notes as a small JSON file' }, 'Export');
  const importBtn = el('button', { class: 'btn sm ghost', type: 'button', title: 'Load notes from an exported file (you still Save them)' }, 'Import');
  const importFile = el('input', { type: 'file', accept: '.json,application/json', hidden: '' });
  const chips = el('div', { class: 'pn-chips' });
  const cd = el('div', { class: 'pn-cd' });
  const recceBox = el('div', { class: 'pn-recce' });

  const dirty = () => !sameNotes(notes, st.notes);
  const showButtons = () => {
    const d = dirty();
    save.disabled = !d;
    discard.hidden = !d;
    reset.hidden = !st.edited || d;
    status.textContent = [
      st.run_ms != null ? `From your best run (${fmtLap(st.run_ms)})` : 'No run of yours yet',
      `${notes.length} note${notes.length === 1 ? '' : 's'}`,
      d ? 'not saved' : st.edited ? 'edited by you' : '',
    ].filter(Boolean).join(' · ');
  };

  save.onclick = () => void load('PUT', { track, layout, notes: cleanNotes(notes), run_id: st.run_id }).catch((e) => { status.textContent = `Could not save: ${e}`; });
  discard.onclick = () => { notes = st.notes.map((n) => ({ ...n })); sel = -1; render(); };
  reset.onclick = () => { if (confirm('Throw your edits away and use the generated notes?')) void load('DELETE'); };
  exportBtn.onclick = () => {
    const blob = new Blob([JSON.stringify(notesFile(st, notes), null, 1)], { type: 'application/json' });
    const a = el('a', { href: URL.createObjectURL(blob), download: fileName(st) });
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
  };
  importBtn.onclick = () => importFile.click();
  importFile.onchange = async () => {
    const f = importFile.files?.[0];
    importFile.value = '';
    if (!f) return;
    try {
      const r = readNotesFile(await f.text(), st);
      if (r.warning && !confirm(`${r.warning} Load them anyway?`)) return;
      notes = r.notes; sel = -1; render();
      status.textContent += ' · imported, Save to keep';
    } catch (e) { status.textContent = `Could not import ${f.name}: ${(e as Error).message}`; }
  };
  add.onclick = () => { const r = addAfter(notes, sel >= 0 ? sel : notes.length - 1, st.length_m); notes = r.notes; sel = r.index; render(true); };

  const mapMarks: SVGGElement[] = [];
  const select = (i: number) => {
    sel = i;
    mapMarks.forEach((m, k) => m.classList.toggle('on', k === i));
    list.querySelectorAll('.pn-row').forEach((r, k) => r.classList.toggle('on', k === i));
    drawChips();
  };

  /** Quick picks for the selected note's call. */
  function drawChips() {
    const n = notes[sel];
    const c = n ? parseCall(n.text) : null;
    chips.replaceChildren(...CHIP_ROWS.map((row) => el('div', { class: 'pn-chip-row' }, ...row.map((ch) => {
      const b = el('button', { class: `pn-chip${c && chipOn(c, ch.id) ? ' on' : ''}`, type: 'button', ...(ch.title ? { title: ch.title } : {}) }, ch.label);
      b.disabled = !n;
      b.onmousedown = (e) => e.preventDefault(); // keep the text box focused
      b.onclick = () => {
        if (!notes[sel]) return;
        const text = applyChip(notes[sel].text, ch.id);
        notes[sel] = { ...notes[sel], text, kind: callKind(parseCall(text)) };
        const input = list.querySelectorAll<HTMLInputElement>('.pn-text')[sel];
        if (input) input.value = text;
        list.querySelectorAll('.pn-row')[sel]?.setAttribute('class', `pn-row ${noteClass(notes[sel])} on`);
        mapMarks[sel]?.setAttribute('class', `pn-mark ${noteClass(notes[sel])} on`);
        showButtons();
        drawChips();
      };
      return b;
    }))), el('p', { class: 'muted hint' }, n ? `Building note ${sel + 1}. Click again to take a word out.` : 'Pick a note to build its call with these.'));
  }

  function drawMap() {
    const W = 520, H = 440;
    const map = svg('svg', { class: 'pn-map', viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': 'Route with pace notes' });
    const fit = fitter(st.route, W, H);
    if (st.route.length > 1) map.append(svg('polyline', { class: 'pn-route', points: st.route.map((p) => fit(p).map((v) => v.toFixed(1)).join(',')).join(' ') }));
    const start = st.route[0], finish = st.route[st.route.length - 1];
    if (start) { const [x, y] = fit(start); map.append(svg('circle', { class: 'pn-flag start', cx: x, cy: y, r: 6 }), svg('text', { class: 'pn-flag-lbl', x: x + 9, y: y + 4 }, 'Start')); }
    if (finish) { const [x, y] = fit(finish); map.append(svg('circle', { class: 'pn-flag finish', cx: x, cy: y, r: 6 }), svg('text', { class: 'pn-flag-lbl', x: x + 9, y: y + 4 }, 'Finish')); }
    mapMarks.length = 0;
    notes.forEach((n, i) => {
      const p = routeAt(st.route, n.at_m);
      const g = svg('g', { class: `pn-mark ${noteClass(n)}${i === sel ? ' on' : ''}` });
      if (p) {
        const [x, y] = fit(p);
        g.append(svg('circle', { cx: x, cy: y, r: 8 }), svg('text', { x, y: y + 3.5, 'text-anchor': 'middle' }, String(i + 1)),
          svg('title', {}, `${i + 1}. ${n.text}`));
        g.addEventListener('click', () => { select(i); list.querySelectorAll<HTMLInputElement>('.pn-text')[i]?.focus(); });
      }
      mapMarks.push(g);
      map.append(g);
    });
    mapBox.replaceChildren(map, el('p', { class: 'muted hint' }, 'Your best run\'s line. Click a number to edit its note.'));
  }

  function drawList(focusSel: boolean) {
    list.replaceChildren();
    if (!notes.length) list.append(el('p', { class: 'muted' }, 'No notes. Add one with + Note.'));
    notes.forEach((n, i) => {
      const at = el('input', { class: 'pn-at', type: 'number', min: '0', step: '10', value: String(Math.round(n.at_m)), title: 'Metres from the start' });
      const text = el('input', { class: 'pn-text', type: 'text', value: n.text, maxlength: '80', placeholder: 'left 4, 100', title: noteWhy(n) });
      const del = el('button', { class: 'mini pn-del', type: 'button', title: 'Delete this note' }, '×');
      at.oninput = () => { const v = Number(at.value); if (Number.isFinite(v)) { notes[i] = { ...notes[i], at_m: v }; showButtons(); } };
      at.onchange = () => { drawMap(); };
      text.oninput = () => { notes[i] = { ...notes[i], text: text.value }; showButtons(); drawChips(); mapMarks[i]?.setAttribute('class', `pn-mark ${noteClass(notes[i])}${i === sel ? ' on' : ''}`); };
      const focus = () => select(i);
      at.onfocus = focus; text.onfocus = focus;
      del.onclick = () => { notes.splice(i, 1); sel = -1; render(); };
      list.append(el('div', { class: `pn-row ${noteClass(n)}${i === sel ? ' on' : ''}` },
        el('span', { class: 'pn-n num' }, String(i + 1)), at, el('span', { class: 'muted pn-m' }, 'm'), text, del));
    });
    if (focusSel && sel >= 0) list.querySelectorAll<HTMLInputElement>('.pn-text')[sel]?.focus();
  }

  function render(focusSel = false) {
    drawMap();
    drawList(focusSel);
    drawChips();
    showButtons();
  }

  host.replaceChildren(
    el('div', { class: 'pn-head' }, el('div', { class: 'label' }, 'Pace notes'), status, cd),
    el('div', { class: 'pn-grid' }, mapBox,
      el('div', {}, list, chips, el('div', { class: 'pn-actions' }, add, save, discard, reset, el('span', { class: 'pn-gap' }), exportBtn, importBtn, importFile),
        el('p', { class: 'muted hint' }, 'Corners: direction and 1 (slowest) to 6 (nearly flat), from the tightest radius: 1 under 20 m, 2 under 35, 3 under 55, 4 under 85, 5 under 130, 6 under 200. ',
          '"into" when the next note is under 30 m on, otherwise the distance to it. Caution where you slowed much more than the radius needs on most runs.'))),
    recceBox);
  mountCodriver(cd);
  mountRecce(recceBox, track, layout, () => void load());
  load().catch((e) => host.replaceChildren(el('div', { class: 'label' }, 'Pace notes'),
    el('p', { class: 'muted' }, String(e).includes('404') ? 'No run of yours on this stage yet.' : `Could not load the pace notes: ${e}`)));
}

/** The co-driver's switch, voice and lead. */
function mountCodriver(host: HTMLElement) {
  let s: CodriverSettings | null = null;
  const toggle = el('button', { class: 'btn sm ghost pn-cd-toggle', type: 'button', title: 'Reads these notes ahead of you in AC Rally, through the pit wall\'s radio (keep the pit wall open)' }, 'Co-driver');
  const voice = el('select', { title: 'Co-driver voice' }, ...VOICES.map(([v, l]) => el('option', { value: v }, l)));
  const lead = el('select', { title: 'How far ahead the co-driver calls, in seconds at your speed' },
    ...[1.5, 2, 2.5, 3, 3.5, 4].map((v) => el('option', { value: String(v) }, `${v} s ahead`)));
  const show = () => {
    if (!s) return;
    toggle.textContent = s.enabled ? 'Co-driver ON' : 'Co-driver OFF';
    toggle.classList.toggle('on', s.enabled);
    voice.value = s.voice;
    lead.value = String(s.lead_s);
  };
  const put = async (patch: Partial<CodriverSettings>) => {
    if (!s) return;
    const r = await fetch('/api/codriver/settings', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ ...s, ...patch }) });
    if (r.ok) s = (await r.json()) as CodriverSettings;
    show();
  };
  toggle.onclick = () => void put({ enabled: !s?.enabled });
  voice.onchange = () => void put({ voice: voice.value });
  lead.onchange = () => void put({ lead_s: Number(lead.value) });
  host.append(toggle, voice, lead);
  fetch('/api/codriver/settings').then((r) => r.json()).then((v: CodriverSettings) => { s = v; show(); }).catch(() => { host.hidden = true; });
}
