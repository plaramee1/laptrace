// AC EVO mods (#109 phase 3): install, turn on and off, remove. Server side and
// the rules: crates/server/src/evomodmgr.rs.

import './evomodmgr.css';
import { fmtBytes } from './evomods';

export interface ModFile { root: string; path: string; bytes: number; sha256: string }
export interface Conflict { with: string; files: string[] }
export interface Mod {
  id: string; name: string; source: string; added_ms: number; state: 'off' | 'on' | 'moving';
  files: ModFile[]; left_out: string[]; bytes: number; conflicts: Conflict[]; problems: string[];
}
export interface ByHand { name: string; root: string; path: string; bytes: number; track: boolean }
export interface Removed { key: string; name: string; at_ms: number; bytes: number }
export interface ModsView {
  mods_dir: string; liveries_dir: string; store_dir: string; removed_dir: string;
  blocked: string | null; busy: string | null;
  mods: Mod[]; by_hand: ByHand[]; removed: Removed[];
}

// ------------------------------------------------------------------ logic (tested)

/** Is this path (from the content list) one the manager lists itself? */
export function shownByManager(path: string, savedDir: string): boolean {
  return ['mods', 'ExternalLiveries'].some((d) => path.startsWith(`${savedDir}/${d}/`));
}

export function stateText(m: Mod): string {
  return m.state === 'on' ? 'On' : m.state === 'off' ? 'Off' : 'Cut short';
}

export function kindText(m: Mod): string {
  const cars = m.files.filter((f) => f.path.toLowerCase().endsWith('.kspkg')).length;
  const livery = m.files.some((f) => f.root === 'ExternalLiveries');
  const parts = [cars === 1 ? '1 package' : cars ? `${cars} packages` : '', livery ? 'livery' : ''].filter(Boolean);
  return parts.join(' and ') || 'mod';
}

export function conflictText(c: Conflict): string {
  const shown = c.files.slice(0, 3).join(', ');
  const more = c.files.length > 3 ? ` and ${c.files.length - 3} more` : '';
  return `Same file as ${c.with}: ${shown}${more}`;
}

export function handText(h: ByHand): string {
  const where = h.root === 'game' ? 'in the game folder' : `in ${h.root}`;
  return `${h.track ? 'Track, ' : ''}${where}, ${fmtBytes(h.bytes)}`;
}

export function totals(v: ModsView): string {
  if (!v.mods.length) return '';
  const on = v.mods.filter((m) => m.state === 'on').length;
  return `${v.mods.length} installed · ${on} on · ${fmtBytes(v.mods.reduce((s, m) => s + m.bytes, 0))}`;
}

export interface Upload { name: string; files: { path: string; file: File }[] }

/** Each picked file is a mod of its own; a picked folder is one mod. */
export function uploads(files: File[]): Upload[] {
  const out = new Map<string, Upload>();
  files.forEach((file, i) => {
    const rel = file.webkitRelativePath || '';
    const top = rel.split('/')[0];
    const key = top ? `d:${top}` : `f:${i}`;
    if (!out.has(key)) out.set(key, { name: top || file.name, files: [] });
    out.get(key)!.files.push({ path: rel || file.name, file });
  });
  // Files the computer adds by itself
  return [...out.values()]
    .map((u) => ({ ...u, files: u.files.filter((f) => !/(^|\/)(\._[^/]*|\.DS_Store|Thumbs\.db)$/i.test(f.path)) }))
    .filter((u) => u.files.length);
}

// ------------------------------------------------------------------ page

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function getView(): Promise<ModsView> {
  const r = await fetch('/api/evo/mods');
  if (!r.ok) throw new Error((await r.text()) || String(r.status));
  return r.json();
}

async function post(what: string, body: unknown): Promise<{ note: string | null; view: ModsView }> {
  const r = await fetch(`/api/evo/mods/${what}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || String(r.status));
  return r.json();
}

function newId(): string {
  // randomUUID needs https; this page is plain http on the home network.
  return [...crypto.getRandomValues(new Uint8Array(12))].map((b) => b.toString(16).padStart(2, '0')).join('');
}

/** fetch cannot report upload progress. */
function send(upload: string, path: string, file: File, sent: (bytes: number) => void): Promise<void> {
  return new Promise((done, fail) => {
    const x = new XMLHttpRequest();
    x.open('POST', `/api/evo/mods/upload?${new URLSearchParams({ upload, path })}`);
    x.upload.onprogress = (e) => sent(e.loaded);
    x.onload = () => (x.status < 300 ? done() : fail(new Error(x.responseText || String(x.status))));
    x.onerror = () => fail(new Error('the upload stopped'));
    x.send(file);
  });
}

/** #/evo: mods laptrace installed, what else is there, and the install box. */
export function modManager(): HTMLElement {
  const box = el('section', { class: 'evomm' });
  const status = el('p', { class: 'evomm-status', role: 'status' });
  let view: ModsView | null = null;
  let working = false;

  const say = (text: string, kind: '' | 'error' | 'evo-warn' = '') => {
    status.className = `evomm-status ${kind}`;
    status.textContent = text;
  };
  const locked = () => working || !!view?.blocked;

  async function run(text: string, f: () => Promise<{ note: string | null; view: ModsView } | null>, after = '') {
    working = true;
    say(text);
    draw();
    // What the server is at (downloading, unpacking…)
    const timer = setInterval(() => {
      getView().then((v) => { if (working && v.busy) say(v.busy); }, () => {});
    }, 1500);
    try {
      const r = await f();
      if (r) view = r.view;
      if (r?.note) say(`Installed, but left off: ${r.note}`, 'evo-warn');
      else say(after);
    } catch (e) {
      say(String((e as Error).message ?? e), 'error');
      view = await getView().catch(() => view);
    }
    clearInterval(timer);
    working = false;
    draw();
  }

  async function installFiles(files: File[]) {
    const ups = uploads(files);
    const failed: string[] = [];
    const left: string[] = [];
    if (!ups.length || locked()) return;
    await run('Uploading…', async () => {
      let last: { note: string | null; view: ModsView } | null = null;
      for (const u of ups) {
        const id = newId();
        const total = u.files.reduce((s, f) => s + f.file.size, 0);
        let before = 0;
        try {
          for (const f of u.files) {
            await send(id, f.path, f.file, (n) => say(`Uploading ${u.name}: ${total ? Math.min(100, Math.floor(((before + n) / total) * 100)) : 100}%`));
            before += f.file.size;
          }
          last = await post('install', { upload: id, name: u.name });
          if (last.note) left.push(ups.length > 1 ? `${u.name}: ${last.note}` : last.note);
        } catch (e) {
          failed.push(ups.length > 1 ? `${u.name}: ${(e as Error).message ?? e}` : String((e as Error).message ?? e));
        }
      }
      if (failed.length) throw new Error(failed.join(' '));
      return last && { ...last, note: left.join(' ') || null };
    }, ups.length > 1 ? `${ups.length} mods installed.` : `${ups[0].name} installed.`);
  }

  function installBox(): HTMLElement {
    const off = locked();
    const file = el('input', { type: 'file', multiple: '', accept: '.zip,.7z,.rar,.kspkg', hidden: '' });
    const folder = el('input', { type: 'file', webkitdirectory: '', hidden: '' });
    for (const i of [file, folder]) i.onchange = () => { void installFiles([...(i.files ?? [])]); };
    const pick = (label: string, i: HTMLInputElement) => {
      const b = el('button', { class: 'btn ghost', type: 'button' }, label);
      b.disabled = off;
      b.onclick = () => i.click();
      return b;
    };
    const url = el('input', { type: 'url', placeholder: 'or a direct link to the file', 'aria-label': 'Link to a mod' });
    const go = el('button', { class: 'btn', type: 'submit' }, 'Install');
    url.disabled = go.disabled = off;
    const form = el('form', { class: 'evomm-url' }, url, go);
    form.onsubmit = (e) => {
      e.preventDefault();
      const u = url.value.trim();
      if (u) void run('Downloading…', () => post('install', { url: u }), 'Installed.');
    };
    const drop = el('div', { class: 'evomm-drop' },
      el('span', {}, 'Drop a mod here (zip, 7z, rar or .kspkg)'), pick('Choose file…', file), pick('Choose folder…', folder), form, file, folder);
    drop.ondragover = (e) => { e.preventDefault(); if (!off) drop.classList.add('over'); };
    drop.ondragleave = () => drop.classList.remove('over');
    drop.ondrop = (e) => {
      e.preventDefault();
      drop.classList.remove('over');
      if (off) return;
      const items = [...(e.dataTransfer?.items ?? [])];
      if (items.some((i) => i.webkitGetAsEntry?.()?.isDirectory)) { say('For a folder, use Choose folder.', 'evo-warn'); return; }
      void installFiles([...(e.dataTransfer?.files ?? [])]);
    };
    return drop;
  }

  function button(label: string, cls: string, act: () => void): HTMLButtonElement {
    const b = el('button', { class: `btn sm ${cls}`, type: 'button' }, label);
    b.disabled = locked();
    b.onclick = act;
    return b;
  }

  function row(m: Mod): HTMLElement {
    const set = (on: boolean) => () => void run(on ? 'Turning it on…' : 'Turning it off…', () => post('set', { id: m.id, on }), `${m.name} is ${on ? 'on' : 'off'}.`);
    const files = el('details', { class: 'evomm-files' }, el('summary', {}, `${m.files.length} file${m.files.length === 1 ? '' : 's'}`));
    for (const f of m.files) files.append(el('div', {}, `${f.root}/${f.path} · ${fmtBytes(f.bytes)}`, el('span', { class: 'evomm-sha' }, `sha256 ${f.sha256}`)));
    if (m.left_out.length) files.append(el('div', { class: 'evomm-left' }, `Not installed: ${m.left_out.join(', ')}`));
    if (m.source) files.append(el('div', { class: 'evomm-left' }, `From ${m.source}, ${new Date(m.added_ms).toLocaleDateString()}`));
    return el('li', { class: `evomm-row ${m.state}` },
      el('div', { class: 'evomm-name' }, el('b', {}, m.name), el('span', { class: 'muted' }, `${kindText(m)} · ${fmtBytes(m.bytes)}`)),
      el('span', { class: `chip ${m.state === 'on' ? 'gain' : m.state === 'moving' ? 'warn' : ''}` }, stateText(m)),
      el('div', { class: 'evomm-acts' },
        ...(m.state !== 'on' ? [button('Turn on', 'ghost', set(true))] : []),
        ...(m.state !== 'off' ? [button('Turn off', 'ghost', set(false))] : []),
        button('Remove', 'danger', () => {
          if (confirm(`Remove "${m.name}"? A copy is kept and can be put back.`)) void run('Removing…', () => post('remove', { id: m.id }), `${m.name} removed.`);
        })),
      el('div', { class: 'evomm-more' },
        ...m.problems.map((p) => el('div', { class: 'evomm-bad' }, p)),
        ...m.conflicts.map((c) => el('div', { class: 'evomm-bad' }, conflictText(c))),
        files));
  }

  function draw() {
    const v = view;
    if (!v) return;
    const hand = v.by_hand.length
      ? [el('h4', {}, 'Added by hand'), el('p', { class: 'hint' }, 'laptrace did not install these and leaves them alone.'),
        el('ul', { class: 'evomm-list' }, ...v.by_hand.map((h) => el('li', { class: 'evomm-row', title: h.path }, el('div', { class: 'evomm-name' }, el('b', {}, h.name), el('span', { class: 'muted' }, handText(h))))))]
      : [];
    const removed = v.removed.length
      ? [el('details', { class: 'evomm-removed' },
        el('summary', {}, `Removed mods (${v.removed.length}, ${fmtBytes(v.removed.reduce((s, r) => s + r.bytes, 0))})`),
        el('ul', { class: 'evomm-list' }, ...v.removed.map((r) => el('li', { class: 'evomm-row' },
          el('div', { class: 'evomm-name' }, el('b', {}, r.name), el('span', { class: 'muted' }, `removed ${new Date(r.at_ms).toLocaleString()} · ${fmtBytes(r.bytes)}`)),
          el('div', { class: 'evomm-acts' }, button('Put back', 'ghost', () => void run('Putting it back…', () => post('put-back', { id: r.key }), `${r.name} is back, turned off.`)))))),
        el('p', { class: 'hint' }, `Kept in ${v.removed_dir}`))]
      : [];
    box.replaceChildren(
      el('div', { class: 'evomm-head' }, el('h3', {}, 'Mods'), el('span', { class: 'muted' }, totals(v))),
      ...(v.blocked ? [el('p', { class: 'evo-warn' }, v.blocked)] : []),
      installBox(), status,
      v.mods.length ? el('ul', { class: 'evomm-list' }, ...v.mods.map(row)) : el('p', { class: 'hint' }, 'No mods installed. Cars and liveries only: laptrace does not install tracks.'),
      ...hand, ...removed);
  }

  box.append(el('p', { class: 'hint' }, 'Looking for mods…'));
  const load = () => getView().then((v) => { view = v; draw(); }, (e) => box.replaceChildren(el('p', { class: 'error' }, `Could not read EVO's mods (${(e as Error).message ?? e}).`)));
  void load();
  // EVO may have been closed since
  const timer = setInterval(() => {
    if (!box.isConnected) { clearInterval(timer); return; }
    if (view?.blocked && !working && !document.hidden) void load();
  }, 5000);
  return box;
}
