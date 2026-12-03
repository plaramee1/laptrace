// RL driver in Assetto Corsa (#281), behind the real-driver feature.
// The Setup tab's "AC controls" card writes the "laptrace RL" preset into AC's
// controls.ini (X360 input: the virtual pad, AC's gamepad helpers neutral) after
// a backup, and puts your own controls back (crates/server/src/acrl.rs). It also
// shows what the demo's Hotlap start would change in race.ini for the picked
// AC model. The Drive tab's phase chips get the AC launch ('launch' ->
// 'handover' -> 'rl', ml/laptrace_ml/ac_start.py), and the demo card AC's labels.

import './acrl.css';
import { phaseSteps } from './mlpitout';

export interface AcrlStatus {
  docs: string | null;
  input_method: string | null;
  applied: boolean;
  preset_saved: boolean;
  backup: number | null;
  ac_running: boolean;
  preset: [string, string][];
  hotlap: string[] | null;
  hotlap_error: string | null;
}

export interface Written {
  backup: number | null;
  changed: string[];
}

export const AC_PHASES: Record<string, string> = { launch: 'Launch', handover: 'Handing over', rl: 'RL' };

/** The combo of a model path (`…/<combo>.rl.pt`), or null. */
export function comboOfModel(path: string | null | undefined): string | null {
  const m = /([^/\\]+)\.rl\.pt$/.exec(path ?? '');
  return m ? m[1] : null;
}

export function isAc(combo: string | null | undefined): boolean {
  return !!combo && combo.startsWith('ac-');
}

/** Phase chips while the driver starts: the AC launch, or the pit exit. */
export function startSteps(p: string | null | undefined, launch: boolean): { label: string; state: 'done' | 'now' | 'next' }[] {
  if (!launch) return phaseSteps(p);
  const keys = Object.keys(AC_PHASES);
  const at = p ? keys.indexOf(p) : -1;
  if (at < 0) return [];
  return keys.map((k, i) => ({ label: AC_PHASES[k], state: i < at ? 'done' : i === at ? 'now' : 'next' }));
}

/** The demo card's chip labels for an AC combo; null for the others. */
export function acDemoLabel(p: string, v: { laps: number; launch_skipped: boolean; combo?: string }): string | null {
  if (!isAc(v.combo)) return null;
  if (p === 'launch') return v.launch_skipped ? 'Already in the session' : 'Start AC: Hotlap, alone';
  if (p === 'drive') return `Launch and drive, ${v.laps} lap${v.laps > 1 ? 's' : ''}`;
  return null;
}

/** The card's headline: which controls AC will load. */
export function controlsLine(s: AcrlStatus | null): { text: string; tone: 'on' | 'off' | 'warn' } {
  if (!s) return { text: 'Server not answering.', tone: 'warn' };
  if (!s.docs) return { text: "AC's Documents folder was not found: start AC once from Steam.", tone: 'warn' };
  if (s.input_method === null) return { text: 'No controls.ini yet: set up your controls in Content Manager once.', tone: 'warn' };
  if (s.applied) return { text: 'AC will load the laptrace RL controls (the virtual pad). Your wheel does nothing in AC until you go back.', tone: 'on' };
  return { text: `AC will load your own controls (${s.input_method.toLowerCase()}).`, tone: 'off' };
}

export function backupLine(s: AcrlStatus | null, now = Date.now()): string {
  if (!s?.backup || !s.applied) return ''; // only while there is something to go back from
  const min = Math.max(0, Math.round((now - s.backup) / 60000));
  const ago = min < 1 ? 'just now' : min < 120 ? `${min} min ago` : `${Math.round(min / 60)} h ago`;
  return `Your controls were saved ${ago}; "Back to my controls" puts them back exactly.`;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

async function post(url: string): Promise<string | null> {
  try {
    const r = await fetch(url, { method: 'POST' });
    return r.ok ? null : (await r.text()) || `HTTP ${r.status}`;
  } catch (e) {
    return String(e);
  }
}

const POLL_MS = 3000;

/** The Setup tab's card. `combo()`: the picked model's combo. */
export function acrlPanel(combo: () => string | null): { el: HTMLElement; stop: () => void } {
  const head = el('div', 'acrl-head');
  const apply = el('button', 'btn', 'Use laptrace RL controls');
  const restore = el('button', 'btn ghost', 'Back to my controls');
  const closeAc = el('p', 'mld-callout acrl-close', 'Close AC first: it reads its controls when it starts.');
  const backup = el('p', 'acrl-note muted');
  const keys = el('ul', 'acrl-keys');
  const hotlapH = el('div', 'acrl-sub');
  const hotlap = el('ul', 'acrl-keys');
  const err = el('div', 'acrl-err');
  const root = el('div', 'mld-card acrl',
    el('h2', 'mld-h', 'AC controls'),
    el('p', 'mld-note muted', 'AC drives the pad through its own gamepad input (X360): nothing to bind. This writes the preset into controls.ini after saving yours, and saves it as "laptrace RL" in Content Manager\'s list. Only these keys change:'),
    keys, head,
    el('div', 'mld-row', apply, restore),
    closeAc, backup, hotlapH, hotlap, err);

  let stopped = false;
  const render = (s: AcrlStatus | null) => {
    const h = controlsLine(s);
    head.textContent = h.text;
    head.className = `acrl-head ${h.tone}`;
    const ready = !!s?.docs && s.input_method !== null && !s.ac_running;
    apply.disabled = !ready || !!s?.applied;
    restore.disabled = !ready || !s?.applied || !s.backup;
    closeAc.hidden = !s?.ac_running;
    backup.textContent = backupLine(s);
    if (s && !keys.childElementCount) keys.replaceChildren(...s.preset.map(([k, v]) => el('li', '', el('code', '', `${k}=${v}`))));
    const c = combo();
    hotlapH.textContent = isAc(c) ? `Demo start for ${c!.replace(/^ac-/, '')}: a Hotlap, alone, from the track's hotlap spot. race.ini changes:` : '';
    hotlap.replaceChildren(...(isAc(c) ? (s?.hotlap_error ? [el('li', 'bad', s.hotlap_error)] : (s?.hotlap ?? []).length ? s!.hotlap!.map((l) => el('li', '', l)) : [el('li', 'muted', 'nothing: race.ini already has it')]) : []));
  };
  const poll = async () => {
    const c = combo();
    let s: AcrlStatus | null = null;
    try {
      const r = await fetch(`/api/acrl${isAc(c) ? `?combo=${encodeURIComponent(c!)}` : ''}`);
      s = r.ok ? ((await r.json()) as AcrlStatus) : null;
    } catch {
      s = null;
    }
    if (!stopped) render(s);
  };
  const act = async (url: string) => {
    apply.disabled = restore.disabled = true;
    err.textContent = (await post(url)) ?? '';
    void poll();
  };
  apply.addEventListener('click', () => void act('/api/acrl/controls/apply'));
  restore.addEventListener('click', () => void act('/api/acrl/controls/restore'));

  void poll();
  const t = setInterval(poll, POLL_MS);
  return {
    el: root,
    stop: () => {
      stopped = true;
      clearInterval(t);
    },
  };
}
