// Remote backup (#203): the panel under the Health checks. Sets where the
// nightly backup is copied (rsync over ssh, or a mounted folder), shows the
// last run, and runs one now. The server side is crates/server/src/backup.rs.

import './backup.css';

export interface Remote { target: string; ok: boolean; error: string }
export interface Status {
  at_ms: number;
  file: string;
  bytes: number;
  error: string;
  removed: string[];
  remote: Remote | null;
}
export interface Info { remote: string; dir: string; status: Status | null; running: boolean }

const SAFE = /^[A-Za-z0-9._\-/~+@]+$/;

/** Same rules as the server (backup.rs `remote_problem`); "" = local only. */
export function remoteProblem(t: string): string | null {
  const s = t.trim();
  if (!s) return null;
  if (s.startsWith('/')) return SAFE.test(s) && !s.includes('..') ? null : 'Folder: letters, digits and . _ - / only';
  const i = s.indexOf(':');
  const host = s.slice(0, i);
  const dir = s.slice(i + 1);
  if (i > 0 && SAFE.test(host) && !host.startsWith('-') && !host.includes('/') && SAFE.test(dir) && !dir.includes(':')) return null;
  return 'Use host:folder (an ssh host, e.g. nas:laptrace-backups) or an absolute folder';
}

function size(n: number): string {
  if (n >= 1 << 30) return `${(n / (1 << 30)).toFixed(1)} GB`;
  if (n >= 1 << 20) return `${Math.round(n / (1 << 20))} MB`;
  return `${Math.round(n / 1024)} KB`;
}

/** One line about the last run. */
export function lastRun(s: Status | null, now = Date.now()): string {
  if (!s) return 'No run recorded yet.';
  const mins = Math.max(0, Math.round((now - s.at_ms) / 60000));
  const when = mins < 1 ? 'just now' : mins < 90 ? `${mins} min ago` : mins < 48 * 60 ? `${Math.round(mins / 60)} h ago` : `${Math.floor(mins / 1440)} days ago`;
  if (s.error) return `Last run ${when} failed: ${s.error}`;
  let t = `Last run ${when}: ${s.file}, ${size(s.bytes)}`;
  if (!s.remote) t += ', local only';
  else if (s.remote.ok) t += `, copied to ${s.remote.target}`;
  else t += `, copy to ${s.remote.target} failed: ${s.remote.error}`;
  return t;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

async function text(r: Response): Promise<string> {
  return (await r.text()).trim() || `HTTP ${r.status}`;
}

/** The panel; `onRun` is called after a run so the checks refresh. */
export function backupPanel(onRun: () => void = () => {}): HTMLElement {
  const input = el('input', 'bk-in');
  input.type = 'text';
  input.spellcheck = false;
  input.placeholder = 'nas:laptrace-backups (empty = local only)';
  const save = el('button', 'btn ghost', 'Save');
  const now = el('button', 'btn', 'Back up now');
  const say = el('span', 'bk-say');
  const last = el('div', 'bk-last muted', 'Loading…');
  const where = el('div', 'bk-where muted');
  const box = el(
    'div',
    'bk',
    el('div', 'bk-title', 'Remote copy'),
    el('div', 'bk-row', input, save, now, say),
    last,
    where,
    el('div', 'bk-help muted', 'An ssh host:folder this PC can reach without a password, or an absolute folder (a NAS mount). Restore and setup: docs/backup.md.'),
  );
  const tell = (t: string, cls = '') => { say.textContent = t; say.className = `bk-say ${cls}`; };
  let saved = '';
  const draw = (i: Info) => {
    last.textContent = lastRun(i.status);
    where.textContent = `Backups on this PC: ${i.dir}`;
    now.disabled = i.running;
  };
  void (async () => {
    try {
      const r = await fetch('/api/backup');
      if (!r.ok) throw new Error(await text(r));
      const i: Info = await r.json();
      input.value = saved = i.remote;
      draw(i);
    } catch (e) {
      last.textContent = `Could not read the backup settings: ${e}`;
    }
  })();
  input.addEventListener('input', () => tell(remoteProblem(input.value) ?? '', 'bad'));
  /** Store the target in the box; false when it was refused. */
  const doSave = async (): Promise<boolean> => {
    const p = remoteProblem(input.value);
    if (p) { tell(p, 'bad'); return false; }
    const r = await fetch('/api/backup', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ remote: input.value.trim() }) });
    if (!r.ok) { tell(await text(r), 'bad'); return false; }
    const i: Info = await r.json();
    saved = i.remote;
    draw(i);
    tell(saved ? 'Saved' : 'Saved: local only', 'ok');
    onRun();
    return true;
  };
  let saving: Promise<boolean> = Promise.resolve(true);
  save.addEventListener('click', () => { saving = doSave(); });
  now.addEventListener('click', async () => {
    now.disabled = true;
    try {
      // A changed target is saved first, so the run uses what the box says.
      await saving;
      if (input.value.trim() !== saved && !(await (saving = doSave()))) return;
      tell('Backing up…');
      const r = await fetch('/api/backup/run', { method: 'POST' });
      if (!r.ok) return tell(await text(r), 'bad');
      const s: Status = await r.json();
      last.textContent = lastRun(s);
      tell(s.error || (s.remote && !s.remote.ok) ? 'Done, with a problem' : 'Done', s.error || (s.remote && !s.remote.ok) ? 'bad' : 'ok');
      onRun();
    } finally {
      now.disabled = false;
    }
  });
  return box;
}
