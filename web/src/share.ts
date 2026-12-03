// Sharing laps with a friend (#22): export a lap as a .laptrace.json.gz file,
// import one from the laps page. Imported laps keep their driver's name and
// never count as your PB or ideal (the server stores them with source "import").
import './share.css';
import type { Lap } from './api';

export const exportUrl = (id: number) => `/api/laps/${id}/export`;

/** A download link for one lap. */
export function exportLink(l: Lap): HTMLAnchorElement {
  const a = document.createElement('a');
  a.href = exportUrl(l.id);
  a.className = 'export';
  a.title = 'Download this lap to share (samples, times, setup)';
  a.textContent = '⤓';
  a.setAttribute('download', '');
  return a;
}

export interface ImportResult { id: number; new: boolean }

export async function importLap(file: Blob): Promise<ImportResult> {
  const r = await fetch('/api/laps/import', { method: 'POST', headers: { 'content-type': 'application/octet-stream' }, body: file });
  const body = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(body.error ?? `HTTP ${r.status}`);
  return body as ImportResult;
}

/** "Import lap…" button + file picker; calls `done` with the stored lap ids. */
export function importButton(done: (ids: number[]) => void): HTMLElement {
  const input = document.createElement('input');
  input.type = 'file';
  input.accept = '.gz,.json,application/gzip,application/json';
  input.multiple = true;
  input.hidden = true;
  const button = document.createElement('button');
  button.className = 'button import';
  button.textContent = 'Import lap…';
  button.title = 'Add a friend\'s .laptrace.json.gz file';
  const note = document.createElement('span');
  note.className = 'import-note muted';
  button.onclick = () => input.click();
  input.onchange = async () => {
    const files = [...(input.files ?? [])];
    input.value = '';
    if (files.length === 0) return;
    button.disabled = true;
    note.textContent = 'Importing…';
    note.classList.remove('error');
    const ids: number[] = [];
    const errors: string[] = [];
    for (const f of files) {
      try {
        ids.push((await importLap(f)).id);
      } catch (e) {
        errors.push(`${f.name}: ${e instanceof Error ? e.message : e}`);
      }
    }
    button.disabled = false;
    if (errors.length) {
      note.textContent = errors.join('; ');
      note.classList.add('error');
    } else {
      note.textContent = '';
    }
    if (ids.length) done(ids);
  };
  const wrap = document.createElement('span');
  wrap.className = 'import-wrap';
  wrap.append(button, input, note);
  return wrap;
}

/** Badge for a lap someone shared with you. */
export function importBadge(): HTMLSpanElement {
  const s = document.createElement('span');
  s.className = 'badge imported';
  s.title = 'Imported from a lap file';
  s.textContent = 'shared';
  return s;
}

/** Per car/track: each imported driver's fastest valid lap (for "vs <driver>" links). */
export function importedBest(all: Lap[], comboKey: (l: Lap) => string): Map<string, Lap[]> {
  const best = new Map<string, Map<string, Lap>>();
  for (const l of all) {
    if (l.source !== 'import' || !l.valid || l.kind !== 'timed') continue;
    const k = comboKey(l);
    const byDriver = best.get(k) ?? new Map<string, Lap>();
    const cur = byDriver.get(l.driver);
    if (!cur || l.lap_ms < cur.lap_ms) byDriver.set(l.driver, l);
    best.set(k, byDriver);
  }
  return new Map([...best].map(([k, m]) => [k, [...m.values()].sort((a, b) => a.lap_ms - b.lap_ms)]));
}
