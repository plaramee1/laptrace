// RL driver page (#98): everything the RL driver needs, without a terminal.
// Tabs (#221): Setup (checklist #219, pad, bind, calibration), Drive (model,
// preview, pit start, arm), Runs (logs and charts), Learning (realtrain);
// deep links #/ml-driver/<tab>.
// The server runs ml/laptrace_ml/drive.py as child processes (mlproc.rs) and
// returns their output lines with the arm switch (mldrive.rs), polled from
// GET /api/mldrive:
//   1. the virtual pad (`drive pad`), on before the game starts;
//   2. binding: one axis sweeping through the pad while the game listens;
//   3. the model, 4. a preview (no control), 5. Arm: starts `drive live --arm`,
//      which waits until the car is ready, then takes over.

import { mountLiveMap } from './livemap'; // the car on the track, live
import './mldrive.css';
import { mountBusyLine } from './healthlog';
import { pageHead } from './pagehead';
import { mlrealPanel } from './mlreal';
import { mlrunsPanel } from './mlruns';
import { TABS, mlsetupPanel, openItems, summaryLine, tabHref, tabOf, type Tab } from './mlsetup';
import { inPits, mlpitoutPanel, phaseLabel } from './mlpitout'; // start from the pits
import { rldemoPanel } from './rldemo'; // one-button demo lap (#220)
import { modelInUse, modelOptions, mountInputAlert } from './mldrivecheck'; // pad reaching the game, model choice (#220)
import { loadFeatures, showMlDriveLite } from './realdriver'; // real-car driving off by default (#259)
import { acrlPanel, comboOfModel, startSteps } from './acrl'; // AC: controls preset, Hotlap launch (#281)
import { mlnightCard } from './mlnight'; // night training loop (#357)
import { mlexpCard } from './mlexp'; // training experiments (#405)

export interface DriverStatus {
  state: string;
  reason?: string | null;
  waiting?: string | null;
  combo?: string | null;
  speed_kmh?: number | null;
  steer?: number | null;
  gas?: number | null;
  brake?: number | null;
  station_m?: number | null;
  offset_m?: number | null;
  /** The calibration it applies (mlruns.ts), 'none' without. */
  calib?: string | null;
  /** While driving: 'pit exit', 'handover' or 'rl' (mlpitout.ts). */
  phase?: string | null;
}

export interface ProcView {
  running: boolean;
  pid: number | null;
  up_s: number | null;
  exit: string | null;
  label: string | null;
  lines: string[];
}

export interface PadView extends ProcView {
  wanted: boolean;
  device: boolean;
  autostart: boolean;
  note: string | null;
  restarts: number;
}

export interface Procs {
  pad: PadView;
  bind: ProcView;
  live: ProcView;
  python: string;
  python_found: boolean;
  ml_dir: string;
  models: string;
}

export interface ArmView {
  phase: 'off' | 'arming' | 'armed';
  engaged?: boolean;
  countdown_s: number | null;
  left_s: number | null;
  max_s: number;
  reason: string | null;
  driver: DriverStatus | null;
  driver_seen_ms: number | null;
  focused: boolean | null;
  window: string | null;
  procs?: Procs;
}

export interface Model {
  path: string;
  combo: string;
  dir: string;
  label: string;
  mtime: number;
}

const POLL_MS = 250;
export const SESSION_CHOICES = [60, 120, 300, 600];
export const BIND_SECONDS = 60;
export const AXES: Array<{ axis: 'steer' | 'throttle' | 'brake'; label: string }> = [
  { axis: 'steer', label: 'Steering' },
  { axis: 'throttle', label: 'Throttle' },
  { axis: 'brake', label: 'Brakes' },
];

/** data.py's combo_id: game-track-layout-car, each part slugged. */
export function slug(s: string): string {
  return Array.from(s, (c) => (/[\p{L}\p{N}]/u.test(c) ? c : '_')).join('').replace(/^_+|_+$/g, '').toLowerCase();
}

export function comboId(game: string, track: string, layout: string, car: string): string {
  return [game, track, layout || 'default', car].map(slug).join('-');
}

/** The live combo from a /api/live snapshot, or null when no game is sending. */
export function liveCombo(snap: { game?: string | null; connected?: boolean; statics?: { track?: string; track_config?: string; car?: string } | null } | null): string | null {
  const st = snap?.statics;
  if (!snap?.connected || !st?.car) return null;
  return comboId(snap.game || 'ac', st.track ?? '', st.track_config ?? '', st.car);
}

/** The default model: the newest for the live combo, else the newest of all. */
export function pickModel(models: Model[], combo: string | null): Model | null {
  const newest = [...models].sort((a, b) => b.mtime - a.mtime);
  return newest.find((m) => combo != null && m.combo === combo) ?? newest[0] ?? null;
}

/** The big line at the top of the drive panel. */
export function headline(v: ArmView): { text: string; tone: 'off' | 'arming' | 'armed' | 'waiting' } {
  if (v.phase === 'arming') return { text: `Arming in ${Math.ceil(v.countdown_s ?? 0)}… click into the game`, tone: 'arming' };
  if (v.phase === 'armed' && v.engaged === false) return { text: `Armed · waiting to take over · ${fmtS(v.left_s ?? 0)} left`, tone: 'waiting' };
  const ph = v.driver?.phase && v.driver.phase !== 'rl' ? phaseLabel(v.driver.phase) : null;
  if (v.phase === 'armed') return { text: `Driving${ph ? ` · ${ph}` : ''} · ${fmtS(v.left_s ?? 0)} left`, tone: 'armed' };
  return { text: 'Off', tone: 'off' };
}

/** Why it has not taken over yet, while armed. */
export function waitingLine(v: ArmView): string | null {
  if (v.phase !== 'armed' || v.engaged) return null;
  const w = v.driver?.waiting;
  if (w) return `Waiting: ${w}`;
  return v.driver ? 'Waiting for the driver…' : 'Waiting for the driver to start…';
}

export function fmtS(s: number): string {
  const t = Math.max(0, Math.ceil(s));
  return t >= 60 ? `${Math.floor(t / 60)}:${String(t % 60).padStart(2, '0')}` : `${t} s`;
}

/** What the driver process is doing, from its heartbeats. */
export function driverLine(v: ArmView): string {
  const d = v.driver;
  if (!d) {
    if (v.procs?.live.running && v.procs.live.label === 'drive') return 'Driver starting…';
    return v.driver_seen_ms == null ? 'Driver not running. Arm starts it.' : 'Driver not running (no heartbeat).';
  }
  if (d.state === 'waiting') return `Driver ready${d.combo ? ` for ${d.combo}` : ''}${v.phase === 'armed' ? '' : ', waiting for the switch'}.`;
  if (d.state === 'driving') {
    const n = (x: number | null | undefined, f = 2) => (x == null ? '–' : x.toFixed(f));
    const ph = d.phase ? `${phaseLabel(d.phase)}: ` : '';
    return `Driving: ${ph}${n(d.speed_kmh, 0)} km/h · steer ${n(d.steer)} · gas ${n(d.gas)} · brake ${n(d.brake)} · ${n(d.offset_m, 1)} m off the line`;
  }
  return `Driver disarmed: ${d.reason ?? 'stopped'}`;
}

export function focusLine(v: ArmView): string | null {
  if (v.phase === 'off') return null;
  if (v.focused == null) return 'Game window: checking…';
  const w = v.window ? ` (${v.window})` : '';
  if (v.focused) return `Game window focused${w}`;
  return v.phase === 'arming' ? `Not in the game yet${w}` : `Game window not focused${w}`;
}

/** The pad's status line. */
export function padLine(p: PadView): { text: string; tone: 'on' | 'off' | 'warn' } {
  if (p.running && p.device) return { text: 'On · the game can see "laptrace RL driver"', tone: 'on' };
  if (p.device && !p.running) return { text: 'On (started outside laptrace)', tone: 'on' };
  if (p.running) return { text: 'Starting…', tone: 'warn' };
  if (p.wanted) return { text: p.note ? `Not running: ${p.note}` : 'Starting…', tone: 'warn' };
  if (p.note) return { text: `Off: ${p.note}`, tone: 'warn' };
  return { text: 'Off · no virtual pad', tone: 'off' };
}

/** The bind sweep's status line. */
export function bindLine(b: ProcView): string {
  const name = AXES.find((a) => a.axis === b.label)?.label ?? b.label ?? '';
  if (b.running) return `${name} moving · ${fmtS(BIND_SECONDS - (b.up_s ?? 0))} left. Click the ${name} box in the game now.`;
  if (!b.label) return '';
  const last = [...b.lines].reverse().find((l) => l.trim() && !l.startsWith('$'));
  return last ?? `${name}: ${b.exit ?? 'stopped'}`;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

async function getJson<T>(url: string): Promise<T | null> {
  try {
    const r = await fetch(url);
    return r.ok ? ((await r.json()) as T) : null;
  } catch {
    return null;
  }
}

/** POST/PUT; the error text on failure, else null. */
async function send(url: string, body?: unknown, method = 'POST'): Promise<string | null> {
  try {
    const r = await fetch(url, {
      method,
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    return r.ok ? null : (await r.text()) || `HTTP ${r.status}`;
  } catch (e) {
    return String(e);
  }
}

function card(title: string, ...kids: (Node | string)[]): HTMLElement {
  return el('div', 'mld-card', el('h2', 'mld-h', title), ...kids);
}

/** A log box that only redraws when its lines change. */
function logBox(cls: string, max: number) {
  const box = el('pre', `mld-log ${cls}`);
  let last = '';
  return {
    box,
    set(lines: string[]) {
      const text = lines.slice(-max).join('\n');
      if (text === last) return;
      last = text;
      box.textContent = text;
      box.scrollTop = box.scrollHeight;
    },
  };
}

/** The full page with real-car driving on, else Learning and Runs only (#259). */
export function showMlDrive(app: HTMLElement): () => void {
  let leave: (() => void) | null = null;
  let left = false;
  void loadFeatures().then((f) => {
    if (!left) leave = f.real_driver ? showMlDriveFull(app) : showMlDriveLite(app);
  });
  return () => {
    left = true;
    leave?.();
  };
}

function showMlDriveFull(app: HTMLElement): () => void {
  const head = pageHead({
    title: 'RL driver',
    sub: 'Lets the trained policy drive the car through a virtual gamepad. Everything runs from here: no terminal.',
  });
  const err = el('div', 'mld-err');
  const rigBusy = mountBusyLine(); // the game lock (#202)
  const flash = (e: string | null) => {
    err.textContent = e ?? '';
  };

  // 1. The pad.
  const padBtn = el('button', 'btn mld-pad-btn', 'Virtual pad: off');
  const padState = el('span', 'mld-pad-state');
  const auto = el('input') as HTMLInputElement;
  auto.type = 'checkbox';
  const autoLabel = el('label', 'mld-auto', auto, ' Start the pad with laptrace');
  const padLog = logBox('short', 4);
  const padCard = card('Virtual pad',
    el('div', 'mld-row', padBtn, padState),
    el('p', 'mld-callout', 'Turn it on BEFORE starting the game: games only see controllers present at launch.'),
    autoLabel,
    padLog.box);

  // 2. Bind.
  const bindBtns = AXES.map(({ axis, label }) => {
    const b = el('button', 'btn ghost', label);
    b.dataset.axis = axis;
    return b;
  });
  const bindStop = el('button', 'btn danger', 'Stop');
  const bindState = el('div', 'mld-bind-state');
  const bindCard = card('Bind it in the game (once)',
    el('ol', 'mld-steps',
      el('li', '', 'Steam → EVO → Properties → Controller → Disable Steam Input.'),
      el('li', '', 'EVO: Options → Controls → GAMEPAD tab (not WHEEL). The pad shows as an XInput Controller.'),
      el('li', '', 'Press Steering here, then click the Steering box in EVO: the axis keeps moving for a minute, so take your time. Stop, then the same for Throttle and Brakes.'),
      el('li', '', 'Steering Assist off, Speed Sensitivity 0 %, Steering Filter 0 %, Vibrations 0. Save as the preset "laptrace RL".')),
    el('div', 'mld-row', ...bindBtns, bindStop),
    bindState);

  // 3 + 4. Model and preview.
  const modelSel = el('select', 'mld-sel mld-model');
  const modelNote = el('span', 'mld-model-note muted');
  const prevBtn = el('button', 'btn ghost', 'Preview (no control)');
  const prevStop = el('button', 'btn danger', 'Stop preview');
  const prevLog = logBox('tall', 14);
  const modelCard = card('1 · Model and preview',
    el('div', 'mld-row', modelSel, modelNote),
    el('p', 'mld-note muted', 'Preview reads the live car and prints where it is on the line (metres, offset) and what the policy would do next to what you do. Nothing is sent to the game.'),
    el('div', 'mld-row', prevBtn, prevStop),
    prevLog.box);

  // 5. Drive.
  const big = el('div', 'mld-big off', 'Off');
  const waiting = el('div', 'mld-waiting');
  const sel = el('select', 'mld-sel mld-len');
  for (const s of SESSION_CHOICES) {
    const o = el('option', '', `${fmtS(s)} session`);
    o.value = String(s);
    sel.append(o);
  }
  sel.value = '120';
  const pits = el('input') as HTMLInputElement;
  pits.type = 'checkbox';
  const pitsLabel = el('label', 'mld-pits', pits, ' Start from the pits');
  let pitsTouched = false;
  let fromPits = false;
  let fromLaunch = false;
  const phaseRow = el('div', 'mld-phase');
  const armBtn = el('button', 'btn mld-arm', 'Arm RL driver');
  const stopBtn = el('button', 'btn danger mld-stop', 'Stop');
  const why = el('div', 'mld-why');
  const focus = el('div', 'mld-focus');
  const driver = el('div', 'mld-driver');
  const driveLog = logBox('short', 6);
  const inputAlert = mountInputAlert();
  const modelUsed = el('div', 'mldc-model');
  const panel = el('div', 'mld-card mld-panel',
    el('h2', 'mld-h', '2 · Drive'),
    el('ol', 'mld-steps',
      el('li', '', 'Practice session, alone, on a combo with a model.'),
      el('li', '', 'Press Arm, then click into the game within 5 s.'),
      el('li', '', 'Load the "laptrace RL" controls preset (EVO: automatic gearbox on). With Start from the pits it drives out of the pit box along your own pit exit and hands over to the policy on the racing line. Without it, roll onto the racing line at 40 km/h or more yourself. Hands off.'),
      el('li', '', 'It takes over by itself. Grab the wheel or press Stop to take back control.')),
    big, inputAlert.el, waiting, phaseRow,
    el('div', 'mld-row', sel, pitsLabel, armBtn, stopBtn),
    why, focus, driver, modelUsed, driveLog.box,
    el('p', 'mld-note muted',
      'It stops by itself on any wheel or pedal input once driving, stale telemetry, going off track, a spin, the game losing focus, Stop, or the time running out: throttle off, full brake for 1 s, then everything released. Leaving the pits it also stops more than 2 m off the path, 15 km/h over your speed there, or with another car within 20 m ahead.'));
  const pitMap = mlpitoutPanel(); // the pit-exit path on the map
  const trackMap = mountLiveMap('Where the car is'); // live, as on the dashboard
  const paths = el('p', 'mld-paths muted');

  const learn = mlrealPanel(); // realtrain.py: runs, versions, keep training
  const runs = mlrunsPanel(); // run logs, charts, calibration
  const demo = rldemoPanel(() => modelSel.value || null); // one-button demo lap (#220)
  const acrl = acrlPanel(() => comboOfModel(modelSel.value)); // AC controls (#281)
  const night = mlnightCard(); // night training (#357)
  const exps = mlexpCard(); // sweeps and other runs outside the night loop (#405)

  // Tabs (#221): every pane stays mounted (they keep polling); a tab only shows one.
  let tab: Tab = tabOf(location.hash);
  const badge = el('span', 'mls-badge');
  const tabLinks = TABS.map((t) => {
    const a = el('a', 'mls-tab', t.label);
    a.href = tabHref(t.id);
    a.dataset.tab = t.id;
    if (t.id === 'setup') a.append(badge);
    a.addEventListener('click', (e) => {
      e.preventDefault();
      if (t.id !== tab) history.pushState(null, '', tabHref(t.id)); // no hashchange: the page is not rebuilt
      show(t.id);
    });
    return a;
  });
  const summary = el('div', 'mls-summary');
  const summaryText = el('span');
  const toSetup = el('a', '', 'Setup');
  toSetup.href = tabHref('setup');
  toSetup.addEventListener('click', (e) => {
    e.preventDefault();
    history.pushState(null, '', tabHref('setup'));
    show('setup');
  });
  summary.append(summaryText, toSetup);
  const highlight = (card: HTMLElement) => {
    card.scrollIntoView({ behavior: 'smooth', block: 'start' });
    card.classList.add('mls-flash');
    setTimeout(() => card.classList.remove('mls-flash'), 1200);
  };
  const setup = mlsetupPanel({
    jump: (key) => highlight(key === 'bound' ? bindCard : (runs.calEl.querySelector('.mld-card') as HTMLElement | null) ?? runs.calEl),
    changed: () => {
      const v = setup.last();
      const open = openItems(v, setup.asked);
      badge.textContent = v ? (open.length ? String(open.length) : '✓') : '';
      badge.className = `mls-badge ${v && !open.length ? 'ok' : ''}`;
      const s = summaryLine(v, setup.asked);
      summaryText.textContent = s.text;
      summary.className = `mls-summary ${s.tone}`;
    },
  });
  const panes: Record<Tab, HTMLElement> = {
    setup: el('div', 'mls-pane', setup.el, padCard, bindCard, acrl.el, runs.calEl, night.el),
    drive: el('div', 'mls-pane', summary, modelCard, demo.el, panel, trackMap.el, pitMap.el, paths),
    runs: el('div', 'mls-pane', runs.runsEl),
    learning: el('div', 'mls-pane', exps.el, learn.el),
  };
  const show = (t: Tab) => {
    tab = t;
    for (const a of tabLinks) a.classList.toggle('on', a.dataset.tab === t);
    for (const [id, p] of Object.entries(panes)) p.hidden = id !== t;
    // Runs holds wide tables (night episodes, run logs): use the page's full width there.
    page.classList.toggle('mld-wide', t === 'runs');
  };
  const page = el('section', 'mldrive');
  show(tab);
  app.replaceChildren(page);
  page.append(head, el('nav', 'mls-tabs', ...tabLinks), rigBusy.el, err, ...Object.values(panes));

  let stopped = false;
  let models: Model[] = [];
  let userPicked = false;
  let lastView: ArmView | null = null;

  const loadModels = async () => {
    const [m, live] = await Promise.all([
      getJson<{ root: string; models: Model[] }>('/api/mldrive/models'),
      getJson<Parameters<typeof liveCombo>[0]>('/api/live'),
    ]);
    if (stopped || !m) return;
    models = m.models;
    const combo = liveCombo(live);
    const keep = userPicked ? modelSel.value : '';
    modelSel.replaceChildren(...modelOptions(models, combo).map((x) => {
      const o = el('option', '', x.label);
      o.value = x.value;
      o.disabled = x.disabled;
      return o;
    }));
    modelSel.value = keep && models.some((x) => x.path === keep && (combo == null || x.combo === combo)) ? keep : '';
    pitMap.setCombo(models.find((x) => x.path === modelSel.value)?.combo ?? combo ?? pickModel(models, combo)?.combo ?? null);
    if (!pitsTouched && lastView?.phase !== 'armed') pits.checked = inPits(live as Parameters<typeof inPits>[0]); // default on in the pits
    modelNote.textContent = !models.length ? `No models under ${m.root}.`
      : combo == null ? 'No game live: newest model picked.'
      : models.some((x) => x.combo === combo) ? '' : `No model for ${combo}.`;
  };

  const render = (v: ArmView | null) => {
    lastView = v;
    runs.update(v);
    if (!v) {
      big.textContent = 'Server not answering';
      big.className = 'mld-big off';
      return;
    }
    const p = v.procs;
    if (p) {
      const pl = padLine(p.pad);
      const on = p.pad.wanted || p.pad.running || p.pad.device;
      padBtn.textContent = `Virtual pad: ${on ? 'on' : 'off'}`;
      padBtn.className = `btn mld-pad-btn ${on ? 'on' : 'ghost'}`;
      padBtn.disabled = !p.pad.wanted && !p.pad.running && p.pad.device; // someone else's pad
      padState.textContent = pl.text;
      padState.className = `mld-pad-state ${pl.tone}`;
      if (document.activeElement !== auto) auto.checked = p.pad.autostart;
      padLog.set(p.pad.lines);
      const driving = p.live.running && p.live.label === 'drive';
      for (const b of bindBtns) {
        b.disabled = !p.pad.device || p.bind.running || driving;
        b.classList.toggle('active', p.bind.running && b.dataset.axis === p.bind.label);
      }
      bindStop.disabled = !p.bind.running;
      bindState.textContent = !p.pad.device && !p.bind.running ? 'Turn the virtual pad on first.' : bindLine(p.bind);
      const previewing = p.live.running && p.live.label === 'preview';
      prevBtn.disabled = p.live.running;
      prevStop.disabled = !previewing;
      prevLog.set(p.live.label === 'preview' ? p.live.lines : []);
      prevLog.box.classList.toggle('empty', p.live.label !== 'preview');
      driveLog.set(p.live.label === 'drive' ? p.live.lines : []);
      const used = p.live.label ? modelInUse(p.live.lines) : null;
      modelUsed.textContent = used ? `Model: ${used}` : '';
      driveLog.box.classList.toggle('empty', p.live.label !== 'drive');
      paths.textContent = `Python ${p.python}${p.python_found ? '' : ' (not found)'} · ml ${p.ml_dir} · models ${p.models}`;
    }
    inputAlert.update(v);
    const h = headline(v);
    big.textContent = h.text;
    big.className = `mld-big ${h.tone}`;
    const w = waitingLine(v);
    waiting.textContent = w ?? '';
    armBtn.disabled = v.phase !== 'off';
    sel.disabled = v.phase !== 'off';
    stopBtn.disabled = v.phase === 'off' && !(p?.live.running && p.live.label === 'drive');
    why.textContent = v.phase === 'off' && v.reason ? `Last stop: ${v.reason}` : '';
    const f = focusLine(v);
    focus.textContent = f ?? '';
    focus.className = `mld-focus ${v.focused === false ? (v.phase === 'arming' ? 'wait' : 'bad') : v.focused ? 'ok' : ''}`;
    // Pit exit -> handing over -> RL, once this drive started from the pits.
    const ph = v.phase === 'armed' && v.engaged ? v.driver?.phase : null;
    if (v.phase === 'off') fromPits = fromLaunch = false;
    else if (ph === 'pit exit' || ph === 'handover') fromPits = true;
    else if (ph === 'launch') fromLaunch = true; // AC: from the Hotlap spot (#281)
    phaseRow.replaceChildren(...(fromPits || fromLaunch ? startSteps(ph, fromLaunch).map((x) => el('span', `mld-ph ${x.state}`, x.label)) : []));
    pits.disabled = v.phase !== 'off';
    driver.textContent = driverLine(v);
    driver.className = `mld-driver ${v.driver?.state ?? 'none'}`;
  };
  const poll = async () => {
    const v = await getJson<ArmView>('/api/mldrive');
    if (!stopped) render(v);
  };
  const act = async (url: string, body?: unknown, method = 'POST') => {
    flash(await send(url, body, method));
    void poll();
  };

  padBtn.addEventListener('click', () => {
    const p = lastView?.procs?.pad;
    void act('/api/mldrive/pad', { on: !(p?.wanted || p?.running) });
  });
  auto.addEventListener('change', () => void act('/api/mldrive/pad/autostart', { on: auto.checked }, 'PUT'));
  for (const b of bindBtns) b.addEventListener('click', () => void act('/api/mldrive/bind', { axis: b.dataset.axis, seconds: BIND_SECONDS }));
  bindStop.addEventListener('click', () => void act('/api/mldrive/bind/stop'));
  modelSel.addEventListener('change', () => {
    userPicked = true;
    pitMap.setCombo(models.find((x) => x.path === modelSel.value)?.combo ?? null);
  });
  pits.addEventListener('change', () => {
    pitsTouched = true;
  });
  prevBtn.addEventListener('click', () => void act('/api/mldrive/preview', { model: modelSel.value || null }));
  prevStop.addEventListener('click', () => void act('/api/mldrive/preview/stop'));
  armBtn.addEventListener('click', async () => {
    armBtn.disabled = true;
    await act('/api/mldrive/arm', { max_s: Number(sel.value), model: modelSel.value || null, pit_start: pits.checked });
  });
  stopBtn.addEventListener('click', () => void act('/api/mldrive/stop'));

  void loadModels();
  void poll();
  const t = setInterval(poll, POLL_MS);
  const tm = setInterval(() => {
    if (!userPicked) void loadModels();
  }, 10_000);
  return () => {
    stopped = true;
    clearInterval(t);
    clearInterval(tm);
    learn.stop();
    setup.stop();
    runs.stop();
    pitMap.stop();
    trackMap.stop();
    demo.stop();
    acrl.stop();
    night.stop();
    exps.stop();
    rigBusy.stop();
  };
}
