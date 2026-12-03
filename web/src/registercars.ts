// Register all EVO cars (#144), on #/evo: which cars EVO has given a GUID, and
// a run that picks each of the others once in EVO's car list, checking EVO's
// saves after each. Start, Stop, Try one car, the key sequence as text, and the
// settings to tune. Server side: crates/server/src/registercars.rs.

import './registercars.css';

export interface RegStep { key?: string; times?: number; wait?: string; log?: string; goto?: boolean; check?: boolean; delay_ms?: number; timeout_ms?: number; note?: string }
export interface RegConfig {
  settle_ms: number; press_ms: number; between_ms: number; car_timeout_s: number; timeout_s: number;
  columns: number; from: 'first' | 'current'; open: RegStep[]; car: RegStep[]; order: string[]; tuned: boolean;
}
export interface RegDone { id: string; name: string; guid: string }
export interface RegProgress {
  started_ms: number; total: number; done: RegDone[]; car: string | null; car_name: string | null; doing: string;
  keys_sent: number; stopped: string | null; finished: boolean; log: string | null; notes: string[];
}
export interface RegCar { id: string; name: string; registered: boolean }
export interface RegView { config: RegConfig; defaults: RegConfig; keys: string; cars: RegCar[]; places: number; progress: RegProgress | null }

export const going = (p: RegProgress | null): boolean => !!p && !p.finished;

/** Registered cars: the list's, plus those done in the run since it was read. */
export function registeredIds(cars: RegCar[], p: RegProgress | null): Set<string> {
  const s = new Set(cars.filter((c) => c.registered).map((c) => c.id));
  for (const d of p?.done ?? []) s.add(d.id);
  return s;
}

/** "5 of 71 cars registered · 66 to do". */
export function countLine(cars: RegCar[], p: RegProgress | null): string {
  const n = registeredIds(cars, p).size;
  const left = cars.length - n;
  return `${n} of ${cars.length} cars registered${left ? ` · ${left} to do` : ''}`;
}

/** What it is doing, or why it stopped. */
export function statusLine(p: RegProgress | null): string {
  if (!p) return '';
  const n = `${p.done.length} of ${p.total} done`;
  if (p.stopped) return `Stopped${p.car_name ? ` on ${p.car_name}` : ''}: ${p.stopped} ${n}; Start goes on from there.`;
  if (p.finished) return `Finished: ${n}, ${p.keys_sent} keys sent.`;
  return `${p.car_name ? `${p.done.length + 1} of ${p.total}: ${p.car_name}. ` : ''}${p.doing}…`;
}

/** Time left from the cars done so far; '' until two are done. */
export function etaLine(p: RegProgress | null, now: number): string {
  if (!going(p) || !p || p.done.length < 2) return '';
  const min = ((now - p.started_ms) / p.done.length) * (p.total - p.done.length) / 60_000;
  return min < 1 ? 'under a minute left' : `about ${Math.round(min)} min left`;
}

export function parseEdit(text: string): RegConfig {
  let j: unknown;
  try {
    j = JSON.parse(text);
  } catch (e) {
    throw new Error(`Not JSON: ${(e as Error).message}`);
  }
  if (!j || typeof j !== 'object' || !Array.isArray((j as RegConfig).car)) throw new Error('Needs a "car" list of steps.');
  return j as RegConfig;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function send(method: string, url: string, body?: unknown): Promise<Response> {
  const r = await fetch(url, { method, headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || String(r.status));
  return r;
}

/** The section on #/evo. */
export function registerSection(): HTMLElement {
  const box = el('section', { class: 'evor' }, el('p', { class: 'hint' }, 'Reading which cars EVO has registered…'));
  let v: RegView | null = null;
  let p: RegProgress | null = null;
  let poll: number | undefined;

  const count = el('b');
  const tune = el('span', { class: 'evor-tune' }, 'needs tuning');
  const start = el('button', { class: 'btn', type: 'button' }, 'Start');
  const one = el('button', { class: 'btn ghost', type: 'button', title: 'Runs the steps for one car, to check them.' }, 'Try one car');
  const stop = el('button', { class: 'btn ghost', type: 'button' }, 'Stop');
  const bar = el('progress', { class: 'evor-bar', 'aria-label': 'Cars registered' });
  const status = el('p', { class: 'evor-status', role: 'status' });
  const err = el('p', { class: 'error evor-err' });
  const notes = el('div');
  const list = el('ul', { class: 'evor-cars' });
  const dryOut = el('pre', { class: 'evor-dry', tabindex: '0' });
  const dry = el('details', {}, el('summary', {}, 'Dry run: the keys it would send'), dryOut);
  const area = el('textarea', { rows: '16', spellcheck: 'false', 'aria-label': 'Register run settings' });
  const save = el('button', { class: 'btn', type: 'button' }, 'Save');
  const reset = el('button', { class: 'btn ghost', type: 'button' }, 'Defaults');
  const editMsg = el('p', { class: 'evor-err' });
  const keys = el('p', { class: 'hint' });
  const edit = el('details', {}, el('summary', {}, 'Edit steps'), keys, area, el('div', { class: 'evor-actions' }, save, reset), editMsg);

  const fail = (e: unknown) => { err.textContent = String((e as Error).message ?? e); };

  const draw = () => {
    if (!v) return;
    const done = registeredIds(v.cars, p);
    const on = going(p);
    const left = v.cars.length - done.size;
    count.textContent = countLine(v.cars, p);
    tune.hidden = v.config.tuned;
    start.disabled = on || !left;
    one.disabled = on || !left;
    stop.disabled = !on;
    save.disabled = on;
    bar.max = v.cars.length || 1;
    bar.value = done.size;
    const eta = etaLine(p, Date.now());
    status.textContent = `${statusLine(p)}${eta ? ` (${eta})` : ''}`;
    status.className = `evor-status${p?.stopped ? ' stopped' : ''}`;
    notes.replaceChildren(...(p?.notes ?? []).map((n) => el('p', { class: 'hint' }, n)));
    list.replaceChildren(...v.cars.map((c) => {
      const st = done.has(c.id) ? 'done' : p?.car === c.id ? (on ? 'now' : 'stopped') : 'todo';
      const mark = { done: '✓', now: '▸', stopped: '!', todo: '·' }[st];
      const says = { done: 'registered', now: 'being picked', stopped: 'stopped here', todo: 'to do' }[st];
      return el('li', { class: st }, el('span', { 'aria-hidden': 'true' }, mark), c.name, el('span', { class: 'sr-only' }, `, ${says}`));
    }));
    keys.textContent = `"open" goes from the main menu to the page with the car tile; "car" runs once per car. A step is one of {"key", "times"}, {"wait": "page.html"}, {"log": "text in EVO's log"}, {"goto": true} (arrows to the car), {"check": true} (EVO opened the right car), with "delay_ms" before it. "columns": cars per row; "from": "first" or "current"; "order": car ids in EVO's order. Keys: ${v.keys}. Set "tuned": true once it works.`;
  };

  const loadAll = async () => {
    const r = await fetch('/api/evo/register');
    if (!r.ok) throw new Error((await r.text()) || String(r.status));
    v = await r.json();
    p = v!.progress;
    if (!edit.open) area.value = JSON.stringify(v!.config, null, 2);
  };
  const loadDry = async () => {
    try {
      const r = await fetch('/api/evo/register/dry');
      dryOut.textContent = r.ok ? await r.text() : `Could not read it (${r.status}).`;
    } catch (e) { dryOut.textContent = String(e); }
  };
  const watch = () => {
    if (poll !== undefined) clearInterval(poll);
    poll = window.setInterval(async () => {
      if (!box.isConnected) { clearInterval(poll); return; }
      try {
        p = (await (await fetch('/api/evo/register?progress=1')).json()).progress;
        if (!going(p)) {
          clearInterval(poll);
          await loadAll();
          if (dry.open) await loadDry();
        }
        draw();
      } catch { /* keep polling */ }
    }, 1000);
  };
  const begin = async (limit?: number) => {
    err.textContent = '';
    start.disabled = one.disabled = true;
    try {
      v = await (await send('POST', '/api/evo/register/start', { limit: limit ?? null })).json();
      p = v!.progress;
      watch();
    } catch (e) { fail(e); }
    draw();
  };
  start.onclick = () => begin();
  one.onclick = () => begin(1);
  stop.onclick = async () => {
    try { await send('POST', '/api/evo/register/stop'); } catch (e) { fail(e); }
  };
  dry.addEventListener('toggle', () => { if (dry.open) void loadDry(); });
  save.onclick = async () => {
    try {
      v = await (await send('PUT', '/api/evo/register', parseEdit(area.value))).json();
      area.value = JSON.stringify(v!.config, null, 2);
      editMsg.className = 'evor-err';
      editMsg.textContent = 'Saved.';
      if (dry.open) await loadDry();
      draw();
    } catch (e) {
      editMsg.className = 'error evor-err';
      editMsg.textContent = String((e as Error).message ?? e);
    }
  };
  reset.onclick = () => { if (v) area.value = JSON.stringify(v.defaults, null, 2); };

  void (async () => {
    try {
      await loadAll();
      box.replaceChildren(
        el('h3', {}, 'Register all cars'),
        el('p', { class: 'hint' }, 'EVO tells laptrace a car\'s id only once the car is picked. This picks each missing car once in EVO\'s car list and checks EVO\'s saves after each. Open EVO on its main menu, press Start (best from the phone; you get 5 s to switch to EVO), and leave the wheel alone. It stops if you touch the wheel, switch window, a car does not match, or a step takes too long.'),
        el('div', { class: 'evor-head' }, count, tune),
        bar,
        el('div', { class: 'evor-actions' }, start, one, stop),
        status, err, notes,
        el('details', {}, el('summary', {}, 'Cars'), list),
        dry, edit);
      draw();
      if (going(p)) watch();
    } catch (e) {
      box.replaceChildren(el('p', { class: 'error' }, `Could not read the registered cars (${String((e as Error).message ?? e)}).`));
    }
  })();
  return box;
}
