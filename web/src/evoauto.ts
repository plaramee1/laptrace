// EVO auto-start (#134): after Launch EVO, laptrace waits for EVO's main menu,
// checks EVO is the active window, and presses Drive, then Start through a
// virtual keyboard, then tries the pit-lane keys until the car is on track (#142). Opt-in; the key steps are a guess until the player tunes them.
// Server side: crates/server/src/evoauto.rs.

import './evoauto.css';

export interface AutoStep { key?: string; wait?: string; delay_ms?: number; timeout_ms?: number; note?: string; session?: boolean; try?: string[][] }
export interface AutoConfig { enabled: boolean; settle_ms: number; menu_timeout_s: number; timeout_s: number; steps: AutoStep[]; tuned: boolean }
export interface Check { what: string; wanted: string; got: string; ok: boolean }
export interface Used { mode: string; event: string; length: string; time: string | null; car: string; car_name?: string; weather: string; opponents: number | null; car_guid: string | null; scene: string | null }
export type Stage = 'launched' | 'menu' | 'keys' | 'session';
export interface AutoProgress {
  started_ms: number;
  test: boolean;
  auto: boolean;
  stage: Stage;
  doing: string;
  step: number;
  steps: number;
  keys_sent: number;
  stopped: string | null;
  finished: boolean;
  log: string | null;
  used: Used | null;
  checks: Check[];
  notes: string[];
  /** The pit-lane keys that put the car on track (#142), how many were tried, and whether they were saved as first. */
  pit_key?: string[] | null;
  pit_tried?: number;
  pit_saved?: boolean;
}
export interface AutoView { config: AutoConfig; progress: AutoProgress | null; keys: string; defaults: AutoStep[] }
export interface LiveLite { connected: boolean; game: string | null; graphics: { status: number } | null }

export type ChipState = 'done' | 'now' | 'todo' | 'off' | 'stopped';
export interface Chip { label: string; state: ChipState }

/** The run that belongs to this launch (or a test run), if any. */
export function current(p: AutoProgress | null, launchedAt: number | null): AutoProgress | null {
  if (!p) return null;
  if (p.test || launchedAt == null) return p;
  return p.started_ms >= launchedAt - 1000 ? p : null;
}

/** Launched → Menu → Auto-start → In session, from the run and the live feed. */
export function strip(p: AutoProgress | null, enabled: boolean, launchedAt: number | null, running: boolean, live: LiveLite | null): Chip[] {
  const onTrack = !!live && live.connected && live.game === 'evo' && live.graphics?.status === 2;
  const launched = launchedAt != null || running || !!p;
  const atMenu = !!p && p.stage !== 'launched';
  const session = onTrack || p?.stage === 'session';
  const auto = p ? p.auto : enabled;
  const menu: ChipState = atMenu || session ? 'done' : p?.stopped ? 'stopped' : p && !p.finished ? 'now' : 'todo';
  let a: ChipState = 'todo';
  if (!auto) a = 'off';
  else if (p?.stage === 'keys') a = p.finished ? 'stopped' : 'now';
  else if (p?.stage === 'session') a = p.stopped ? 'stopped' : 'done';
  return [
    { label: 'Launched', state: launched ? 'done' : 'todo' },
    { label: 'Menu', state: menu },
    { label: auto ? 'Auto-start' : 'Auto-start off', state: a },
    { label: 'In session', state: session ? 'done' : 'todo' },
  ];
}

/** One line under the strip: what it is doing, or why it stopped. */
export function statusLine(p: AutoProgress | null): string {
  if (!p) return '';
  if (p.stopped) return `${p.auto ? 'Auto-start stopped' : 'Stopped'}: ${p.stopped}`;
  if (p.finished) return p.stage === 'session' ? (p.auto ? `In session: ${p.keys_sent} keys sent.` : 'In session.') : '';
  const step = p.stage === 'keys' && p.step ? `Step ${p.step}/${p.steps}: ` : '';
  return `${p.test ? 'Test: ' : ''}${step}${p.doing}…`;
}

const WEATHER: Record<string, string> = {
  CLEAR: 'Clear', SCATTERED_CLOUDS: 'Scattered clouds', BROKEN_CLOUDS: 'Broken clouds', OVERCAST: 'Overcast',
  DRIZZLE: 'Drizzle', RAIN: 'Rain', HEAVY_RAIN: 'Heavy rain', CUSTOM: 'Custom', DAMP: 'Damp',
};

/** What EVO used, in one line. */
export function usedLine(u: Used | null): string {
  if (!u) return '';
  const parts = [u.event, u.car_name || u.car, WEATHER[u.weather] ?? u.weather, u.time ?? '', u.length];
  if (u.opponents) parts.push(`${u.opponents} AI`);
  return parts.filter(Boolean).join(' · ');
}

/** Pre-selected values EVO did not use. */
export function mismatches(checks: Check[]): string[] {
  return checks.filter((c) => !c.ok).map((c) => `${c.what}: picked ${c.wanted}, EVO used ${c.got || 'nothing'}`);
}

const keys = (c: string[]) => c.join(' + ');

export function describeStep(s: AutoStep): string {
  const what = s.key ? `press ${s.key}` : s.wait ? `wait for ${s.wait}` : s.try?.length ? `try ${s.try.map(keys).join(', then ')} until the car is on track` : '?';
  const delay = s.delay_ms ? ` after ${(s.delay_ms / 1000).toFixed(1)} s` : '';
  return `${s.note ? `${s.note}: ` : ''}${what}${delay}`;
}

/** Which pit-lane key worked, for the panel; '' if none was tried or none worked. */
export function pitLine(p: AutoProgress | null, tuned: boolean): string {
  if (!p?.pit_key) return '';
  const what = `Pit-lane key that worked: ${keys(p.pit_key)} (${p.pit_tried ?? 1} tried).`;
  const saved = p.pit_saved ? ' Saved as the first to try next time.' : '';
  return `${what}${saved}${tuned ? '' : ' Set "tuned": true in the steps once you are happy with it.'}`;
}

/** The editable part of the settings (everything but on/off), as JSON. */
export function editable(c: AutoConfig): string {
  const rest: Partial<AutoConfig> = { ...c };
  delete rest.enabled;
  return JSON.stringify(rest, null, 2);
}

/** Parse the edited JSON back into a config; throws with a short message. */
export function parseEdit(text: string, enabled: boolean): AutoConfig {
  let j: unknown;
  try {
    j = JSON.parse(text);
  } catch (e) {
    throw new Error(`Not JSON: ${(e as Error).message}`);
  }
  if (!j || typeof j !== 'object' || !Array.isArray((j as AutoConfig).steps)) throw new Error('Needs a "steps" list.');
  return { ...(j as AutoConfig), enabled };
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function send<T>(method: string, url: string, body?: unknown): Promise<T> {
  const res = await fetch(url, { method, headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!res.ok) throw new Error((await res.text()) || String(res.status));
  return res.json();
}

export interface AutoUi {
  /** The checkbox row, for the Drive panel. */
  checkbox: HTMLElement;
  /** Launched → Menu → Auto-start → In session. */
  strip: HTMLElement;
  /** Status, what EVO used, the steps, Test and Stop. */
  panel: HTMLElement;
  draw(launchedAt: number | null, running: boolean, live: LiveLite | null): void;
  refresh(): Promise<void>;
  /** A run is going on. */
  busy(): boolean;
}

/** The auto-start controls; `onRun` is called when a test starts, so the page polls. */
export function autoStart(onRun: () => void): AutoUi {
  let v: AutoView | null = null;
  let last: [number | null, boolean, LiveLite | null] = [null, false, null];
  let err = '';
  let editing = false;
  let more = false;
  const box = el('input', { type: 'checkbox' }) as HTMLInputElement;
  const tune = el('span', { class: 'evo-auto-tune' });
  const checkbox = el('label', { class: 'evo-check' }, box, ' Auto-start the session (press Drive, Start, then Drive in the pit lane for me) ', tune);
  const strip_ = el('div', { class: 'evo-steps' });
  const panel = el('div', { class: 'evo-auto' });

  box.onchange = async () => {
    if (!v) return;
    try {
      v = await send<AutoView>('PUT', '/api/evo/autostart', { ...v.config, enabled: box.checked });
      err = '';
    } catch (e) {
      err = String((e as Error).message ?? e);
      box.checked = !box.checked;
    }
    ui.draw(...last);
  };

  // the step editor is made once, so polling does not wipe what is being typed
  const area = el('textarea', { rows: '12', spellcheck: 'false' }) as HTMLTextAreaElement;
  const save = el('button', { class: 'btn', type: 'button' }, 'Save steps') as HTMLButtonElement;
  const reset = el('button', { class: 'btn ghost', type: 'button' }, 'Default steps') as HTMLButtonElement;
  const editMsg = el('p', { class: 'evo-msg' });
  const keysHint = el('p', { class: 'hint' });
  const edit = el('details', { class: 'evo-auto-edit' }, el('summary', {}, 'Edit steps'), keysHint, area, el('div', { class: 'evo-actions' }, save, reset), editMsg) as HTMLDetailsElement;
  edit.addEventListener('toggle', () => { editing = edit.open; if (!editing) ui.draw(...last); });
  save.onclick = async () => {
    if (!v) return;
    try {
      v = await send<AutoView>('PUT', '/api/evo/autostart', parseEdit(area.value, v.config.enabled));
      editMsg.textContent = 'Saved.';
      editMsg.className = 'evo-msg';
      area.value = editable(v.config);
      ui.draw(...last);
    } catch (e) {
      editMsg.textContent = String((e as Error).message ?? e);
      editMsg.className = 'evo-msg error';
    }
  };
  reset.onclick = () => { if (v) area.value = editable({ ...v.config, steps: v.defaults, tuned: false }); };

  const drawPanel = (p: AutoProgress | null) => {
    if (!v) return;
    const c = v.config;
    const kids: (Node | string)[] = [];
    const line = statusLine(p);
    if (line) kids.push(el('p', { class: `evo-auto-status${p?.stopped ? ' stopped' : ''}` }, line));
    if (p?.used) {
      kids.push(el('p', { class: 'evo-used' }, el('span', {}, 'EVO used: '), usedLine(p.used)));
      const bad = mismatches(p.checks);
      for (const b of bad) kids.push(el('p', { class: 'evo-warn' }, b));
      if (!bad.length && p.checks.length) kids.push(el('p', { class: 'evo-used ok' }, `Pre-selection honoured (${p.checks.map((x) => x.what).join(', ')}).`));
    }
    const pit = pitLine(p, c.tuned);
    if (pit) kids.push(el('p', { class: 'evo-used ok' }, pit));
    for (const n of p?.notes ?? []) kids.push(el('p', { class: 'hint' }, n));
    if (err) kids.push(el('p', { class: 'error' }, err));

    const test = el('button', { class: 'btn ghost', type: 'button', title: 'Runs the steps now. Only with EVO open on its main menu; you get 5 s to switch to EVO.' }, 'Test sequence') as HTMLButtonElement;
    const stop = el('button', { class: 'btn ghost', type: 'button' }, 'Stop') as HTMLButtonElement;
    const going = !!p && !p.finished;
    test.disabled = going;
    stop.disabled = !going;
    test.onclick = async () => {
      try {
        v = await send<AutoView>('POST', '/api/evo/autostart/test');
        err = '';
        onRun();
      } catch (e) {
        err = String((e as Error).message ?? e);
      }
      ui.draw(...last);
    };
    stop.onclick = async () => {
      try { v = await send<AutoView>('POST', '/api/evo/autostart/stop'); } catch { /* the next poll shows it */ }
      ui.draw(...last);
    };

    const list = el('ol', { class: 'evo-auto-steps' }, ...c.steps.map((s, i) => el('li', { class: going && p?.stage === 'keys' && p.step === i + 1 ? 'on' : '' }, describeStep(s))));
    if (!editing) area.value = editable(c);
    keysHint.textContent = `Each step is {"key": …} or {"wait": "page.html"}, with "delay_ms" before it; "session": true marks the steps run in the pit lane once the session has loaded (they come last). A pit-lane step can be {"try": [["enter"], ["up", "enter"]]}: each in turn, 3 s apart, until the car is on track; the one that works moves first. Keys: ${v.keys} (no esc in the pit lane). Set "tuned": true once it works.`;
    const moreBox = el('details', { class: 'evo-auto-more', ...(more ? { open: '' } : {}) },
      el('summary', {}, `Auto-start steps${c.tuned ? '' : ' · needs tuning'}`),
      el('p', { class: 'hint' }, `Waits for EVO's main menu, then ${(c.settle_ms / 1000).toFixed(1)} s; before each key checks EVO is the active window. In the pit lane it tries each listed key in turn until the car is on track. Stops if you touch the wheel, if a session starts before the pit-lane steps, or after ${c.timeout_s} s.`),
      list,
      el('div', { class: 'evo-actions' }, test, stop),
      edit);
    moreBox.addEventListener('toggle', () => { more = (moreBox as HTMLDetailsElement).open; });
    kids.push(moreBox);
    panel.replaceChildren(...kids);
  };

  const ui: AutoUi = {
    checkbox,
    strip: strip_,
    panel,
    draw(launchedAt, running, live) {
      last = [launchedAt, running, live];
      if (!v) { strip_.replaceChildren(); return; }
      box.checked = v.config.enabled;
      tune.textContent = v.config.tuned ? '' : 'needs tuning';
      const p = current(v.progress, launchedAt);
      strip_.replaceChildren(...strip(p, v.config.enabled, launchedAt, running, live).map((c) => el('span', { class: `evo-step ${c.state}` }, c.label)));
      drawPanel(p);
    },
    async refresh() {
      try {
        const r = await fetch('/api/evo/autostart');
        if (r.ok) v = await r.json();
      } catch { /* keep the last view */ }
    },
    busy: () => !!v?.progress && !v.progress.finished,
  };
  return ui;
}
