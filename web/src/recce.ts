// Recce mode on a stage's pace notes (#344): drive the stage slowly and say
// the calls on push-to-talk; the server (recce.rs) pins each to where you
// started speaking. Stop to review the recorded set; it replaces the stage's
// notes only on "Use these notes".

import './recce.css';
import { cleanNotes, fmtAt, noteClass, type Note } from './pacenotes';

export interface Pin { at_m: number; text: string; kind: string; heard: string }
export interface Recce { track: string; layout: string; active: boolean; started_ms: number; pins: Pin[] }
export interface RecceStatus { recce: Recce | null; live_track: string | null; live_m: number | null }

export type RecceView = 'idle' | 'other' | 'recording' | 'review';

/** What the panel shows for this stage. */
export function recceView(s: RecceStatus | null, track: string, layout: string): RecceView {
  const r = s?.recce;
  if (!r) return 'idle';
  if (r.track !== track || r.layout !== layout) return 'other';
  return r.active ? 'recording' : 'review';
}

/** The reviewed pins as the stage's notes. */
export const pinsToNotes = (pins: Pin[]): Note[] => cleanNotes(pins.map((p) => ({ at_m: p.at_m, text: p.text, kind: p.kind })));

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function api<T>(path: string, method = 'GET', body?: unknown): Promise<T> {
  const r = await fetch(path, body !== undefined ? { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) } : { method });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
  return (await r.json()) as T;
}

/** The recce panel of one stage; `applied` reloads the pace notes after "Use these notes". */
export function mountRecce(host: HTMLElement, track: string, layout: string, applied: () => void): void {
  host.classList.add('rc');
  let st: RecceStatus | null = null;
  let review: Pin[] = [];
  let shown: RecceView | null = null;
  let timer = 0;

  const msg = el('span', { class: 'muted rc-msg' });
  const say = (t: string) => { msg.textContent = t; };

  const refresh = async () => {
    try {
      st = await api<RecceStatus>('/api/recce');
    } catch (e) { say(`Recce unavailable: ${(e as Error).message}`); return; }
    const v = recceView(st, track, layout);
    if (v !== shown || v === 'recording') {
      if (v === 'review' && shown !== 'review') review = (st.recce?.pins ?? []).map((p) => ({ ...p }));
      shown = v;
      draw();
    }
    clearTimeout(timer);
    if (v === 'recording' && host.isConnected) timer = window.setTimeout(() => void refresh(), 1000);
  };

  const act = (f: () => Promise<unknown>) => () => void f().then(refresh).catch((e) => say(`Failed: ${(e as Error).message}`));
  const start = (resume: boolean) => act(() => api('/api/recce/start', 'POST', { track, layout, resume }));

  function pinsList(pins: Pin[], edit: boolean) {
    const list = el('div', { class: 'rc-list' });
    if (!pins.length) list.append(el('p', { class: 'muted' }, edit ? 'Nothing recorded.' : 'No calls yet. Hold push-to-talk and say one: "left 4 long, 100".'));
    pins.forEach((p, i) => {
      const row = el('div', { class: `rc-row ${noteClass(p)}` }, el('span', { class: 'rc-n num' }, String(i + 1)));
      if (edit) {
        const at = el('input', { class: 'rc-at', type: 'number', min: '0', step: '10', value: String(Math.round(p.at_m)), title: 'Metres from the start' });
        const text = el('input', { class: 'rc-text', type: 'text', value: p.text, maxlength: '80' });
        const del = el('button', { class: 'mini rc-del', type: 'button', title: 'Leave this one out' }, '×');
        at.oninput = () => { const v = Number(at.value); if (Number.isFinite(v)) review[i] = { ...review[i], at_m: v }; };
        text.oninput = () => { review[i] = { ...review[i], text: text.value }; };
        del.onclick = () => { review.splice(i, 1); draw(); };
        row.append(at, text, el('span', { class: 'muted rc-heard', title: 'What was heard' }, p.heard ? `“${p.heard}”` : ''), del);
      } else {
        row.append(el('span', { class: 'rc-at num' }, fmtAt(p.at_m)), el('span', { class: 'rc-text' }, p.text), el('span', { class: 'muted rc-heard' }, p.heard ? `“${p.heard}”` : ''));
      }
      list.append(row);
    });
    return list;
  }

  function draw() {
    const r = st?.recce;
    const head = el('div', { class: 'rc-head' }, el('div', { class: 'label' }, 'Recce'), msg);
    const body: Node[] = [];
    switch (shown) {
      case 'idle':
      case 'other': {
        const b = el('button', { class: 'btn sm', type: 'button' }, 'Start recce');
        b.onclick = () => {
          if (shown === 'other' && r && !confirm(`Throw away the open recce of ${r.track} (${r.pins.length} calls)?`)) return;
          start(false)();
        };
        body.push(el('p', { class: 'muted hint' }, 'Drive the stage slowly and say each call on push-to-talk, as it comes: "left 4 long, 100", "caution right 2 don\'t cut", "over crest". ',
          'Each call is pinned where you started speaking. Say "scratch" to take the last one out. Your notes change only when you use the recording.'));
        if (shown === 'other' && r) body.push(el('p', { class: 'muted' }, `A recce of ${r.track}${r.layout ? ' · ' + r.layout : ''} is open (${r.pins.length} calls).`));
        body.push(el('div', { class: 'rc-actions' }, b));
        break;
      }
      case 'recording': {
        const here = st?.live_track === track && st.live_m != null;
        say(`Recording · ${r!.pins.length} call${r!.pins.length === 1 ? '' : 's'} · ${here ? `car at ${fmtAt(st!.live_m!)}` : 'not on this stage in AC Rally'}`);
        const typed = el('input', { class: 'rc-type', type: 'text', placeholder: here ? 'Or type a call: left 4, 100' : 'Type a call (needs the car on this stage)', maxlength: '80' });
        typed.disabled = !here;
        typed.onkeydown = (e) => {
          if (e.key !== 'Enter' || !typed.value.trim()) return;
          const text = typed.value;
          typed.value = '';
          void api<{ caption: string }>('/api/recce/call', 'POST', { text }).then((c) => { say(c.caption); return refresh(); }).catch((err) => say(`Failed: ${(err as Error).message}`));
        };
        const stop = el('button', { class: 'btn sm', type: 'button' }, 'Stop and review');
        stop.onclick = act(() => api('/api/recce/stop', 'POST', {}));
        body.push(el('div', { class: 'rc-live' }, el('span', { class: 'rc-dot' }), typed, stop), pinsList(r!.pins, false));
        break;
      }
      case 'review': {
        say(`Recorded ${review.length} call${review.length === 1 ? '' : 's'}: check them before they replace your notes.`);
        const use = el('button', { class: 'btn sm', type: 'button' }, 'Use these notes');
        use.disabled = !review.length;
        use.onclick = () => {
          if (!confirm(`Replace this stage's notes with these ${review.length}? The generated notes stay there to go back to.`)) return;
          void api('/api/recce/apply', 'POST', { notes: pinsToNotes(review) }).then(() => { shown = null; applied(); return refresh(); }).catch((e) => say(`Failed: ${(e as Error).message}`));
        };
        const more = el('button', { class: 'btn sm ghost', type: 'button' }, 'Keep recording');
        more.onclick = start(true);
        const drop = el('button', { class: 'btn sm ghost', type: 'button' }, 'Discard');
        drop.onclick = () => { if (confirm('Throw this recording away?')) act(() => api('/api/recce', 'DELETE'))(); };
        body.push(pinsList(review, true), el('div', { class: 'rc-actions' }, use, more, drop));
        break;
      }
    }
    host.replaceChildren(head, ...body);
  }

  void refresh();
}
