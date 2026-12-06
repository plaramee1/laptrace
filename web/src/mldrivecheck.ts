// RL driver page (#220): is the pad reaching the game, and which model drives.
// drive.py stops a drive the moment the game does not follow a steer, throttle
// or brake command (ml/laptrace_ml/respond.py) and prints the model it chose
// (ml/laptrace_ml/models.py: the live combo exactly, a finished run unless
// chosen by hand). This shows both on the page and says the stop out loud.

import './mldrivecheck.css';
import type { ArmView, Model } from './mldrive';

export const NOT_REACHING = 'is not reaching the game';
/** drive.py's stop when AC reads no input at all (#357, respond.py Standstill). */
export const NOT_READING = 'is not reading the laptrace virtual pad';

/** The stop reason when it is "X is not reaching the game" (or AC not reading the pad), else null. */
export function inputAlert(v: ArmView | null): string | null {
  const r = [v?.driver?.reason, v?.reason].find((x) => x && (x.includes(NOT_REACHING) || x.includes(NOT_READING)));
  return r ? r.replace(/^(driver: |the driver exited: )/, '') : null;
}

/** "Steering is not reaching the game" (+ what to check), without the numbers in brackets. */
export function alertTitle(reason: string): { title: string; check: string } {
  const plain = reason.replace(/\s*\([^)]*\)\s*$/, '');
  const [what, check = ''] = plain.split(/:\s*(.*)/s);
  return { title: what.charAt(0).toUpperCase() + what.slice(1), check: check ? check.charAt(0).toUpperCase() + check.slice(1) : '' };
}

/** What to say: the title and what to check, no numbers. */
export function spoken(reason: string): string {
  const { title, check } = alertTitle(reason);
  return check ? `${title}. ${check}.` : `${title}.`;
}

/** The model drive.py chose, from its "model <path> (why)" line. */
export function modelInUse(lines: string[]): string | null {
  const l = [...lines].reverse().find((x) => x.startsWith('model '));
  return l ? l.slice('model '.length).trim() : null;
}

export interface ModelOption {
  value: string;
  label: string;
  disabled: boolean;
}

/** The model list: "Automatic" first (drive.py picks the newest finished run
 * for the live combo); models for another combo are listed but cannot be
 * picked while a game is live (drive.py refuses them anyway). */
export function modelOptions(models: Model[], combo: string | null): ModelOption[] {
  const auto: ModelOption = {
    value: '',
    label: combo ? `Automatic: newest finished model for ${combo}` : 'Automatic: newest finished model for the live combo',
    disabled: false,
  };
  const rest = [...models]
    .sort((a, b) => Number(b.combo === combo) - Number(a.combo === combo) || b.mtime - a.mtime)
    .map((m) => ({
      value: m.path,
      label: m.label + (combo == null ? '' : m.combo === combo ? '  (live)' : '  (other car/track)'),
      disabled: combo != null && m.combo !== combo,
    }));
  return [auto, ...rest];
}

/** Which stop to show and when to say it: each new one once, not one from
 * before the page opened; a new drive clears it. */
export function alertTracker() {
  let last: string | null = null;
  let first = true;
  return (v: ArmView | null): { show: string | null; say: string | null } => {
    const r = inputAlert(v);
    if (first && v) {
      first = false;
      last = r;
    }
    if (!r) {
      if (v && v.phase !== 'off') last = null;
      return { show: null, say: null };
    }
    const say = r !== last ? spoken(r) : null;
    last = r;
    return { show: r, say };
  };
}

/** The red box on the Drive card. */
export function mountInputAlert(say: (text: string) => void = speak) {
  const title = document.createElement('div');
  title.className = 'mldc-title';
  const check = document.createElement('div');
  check.className = 'mldc-check';
  const detail = document.createElement('div');
  detail.className = 'mldc-detail';
  const el = document.createElement('div');
  el.className = 'mldc-alert';
  el.hidden = true;
  el.append(title, check, detail);
  const track = alertTracker();
  return {
    el,
    update(v: ArmView | null) {
      const { show, say: words } = track(v);
      el.hidden = !show;
      if (!show) return;
      const t = alertTitle(show);
      title.textContent = t.title;
      check.textContent = t.check;
      detail.textContent = show.match(/\(([^)]*)\)\s*$/)?.[1] ?? '';
      if (words) say(words);
    },
  };
}

/** The browser's voice, when there is one (as engineer.ts falls back to it). */
export function speak(text: string) {
  if (typeof window !== 'undefined' && 'speechSynthesis' in window) window.speechSynthesis.speak(new SpeechSynthesisUtterance(text));
}
