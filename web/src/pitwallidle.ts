// Idle screen on the pit wall (#/pitwall): the same roundel, name and clock as
// the phone dash (idlescreen.ts), shown when no telemetry has arrived for a
// while and gone the moment it does. "Game running, no telemetry" (bridgecheck)
// is not idle: while that warning is up the idle screen stays away.

import { mountIdleScreen } from './idlescreen';

const KEY = 'laptrace.pitwall.idle';
/** No live message for this long counts as "no telemetry" (server down, socket stuck). */
export const STALE_MS = 5000;

export function idleOnPitwall(store: Pick<Storage, 'getItem'> = localStorage): boolean {
  try { return store.getItem(KEY) !== '0'; } catch { return true; }
}
export function setIdleOnPitwall(on: boolean, store: Pick<Storage, 'setItem'> = localStorage): void {
  try { store.setItem(KEY, on ? '1' : '0'); } catch { /* private mode: the toggle just does not stick */ }
}

/**
 * What the idle gate is told. `true` keeps the idle screen away: telemetry is
 * flowing, the "no telemetry" warning is showing, or the toggle is off.
 */
export function gateInput(o: { connected: boolean; lastMsgAt: number | null; now: number; warning: boolean; enabled: boolean }): boolean {
  if (!o.enabled || o.warning) return true;
  const fresh = o.lastMsgAt !== null && o.now - o.lastMsgAt <= STALE_MS;
  return o.connected && fresh;
}

/** Mount over the pit wall; call `update` with each live message. `host` holds the game-running warning (.bc-notice). */
export function mountPitwallIdle(host: HTMLElement): { update(connected: boolean): void; destroy(): void } {
  const idle = mountIdleScreen();
  idle.update(true); // start live: the screen comes after GONE_MS without data, not as a flash at load
  let connected = false;
  let lastMsgAt: number | null = null;
  const warning = () => { const n = host.querySelector<HTMLElement>('.bc-notice'); return !!n && !n.hidden; };
  const tick = () => idle.update(gateInput({ connected, lastMsgAt, now: Date.now(), warning: warning(), enabled: idleOnPitwall() }));
  const timer = setInterval(tick, 1000);
  return {
    update(c) { connected = c; lastMsgAt = Date.now(); tick(); },
    destroy() { clearInterval(timer); idle.destroy(); },
  };
}

/** Settings ▸ Pit wall idle screen. */
export function pitwallIdleSettings(): HTMLElement {
  const on = document.createElement('input');
  on.type = 'checkbox';
  on.checked = idleOnPitwall();
  on.onchange = () => setIdleOnPitwall(on.checked);
  const label = document.createElement('label');
  label.className = 'nt-row nt-on';
  label.append(on, ' Idle screen on the pit wall');
  const p = document.createElement('p');
  p.className = 'muted';
  p.textContent = 'When no telemetry has arrived for a minute, the pit wall shows your idle screen (set up under Driver) and returns to the live pit wall as soon as the game sends data. It stays away while the "game running, no telemetry" warning is showing. Saved in this browser.';
  const sec = document.createElement('section');
  sec.className = 'combo';
  const h = document.createElement('h3');
  h.textContent = 'Pit wall';
  sec.append(h, p, label);
  return sec;
}
