// Is the bridge wired into ACC and AC Rally? (server: crates/server/src/bridgecheck.rs)
// The launcher's ACC and AC Rally tabs show a warning with the exact launch
// options line and a Copy button when Steam's launch options lack the bridge;
// the pit wall shows "game running, no telemetry: bridge not started".
// laptrace only READS Steam's config: pasting the line is yours to do.

import './bridgecheck.css';

export interface BridgeGame {
  game: 'acc' | 'rally'; label: string; app: string; prefix: boolean; bridge_installed: boolean;
  options: string | null; steam_read: boolean; bridge: boolean; line: string; warning: string | null; link: string;
}
export interface NoTelemetry { game: string; label: string; seconds: number; message: string; link: string }
export interface BridgeAnswer { games: BridgeGame[]; running: string | null; packet_age_s: number | null; no_telemetry: NoTelemetry | null }

const POLL_MS = 5000;

/** The warning for one game, or null when nothing is wrong. */
export function gameWarning(a: BridgeAnswer | null, game: string): { text: string; line: string } | null {
  const g = a?.games.find((x) => x.game === game);
  return g?.warning ? { text: g.warning, line: g.line } : null;
}

/** The pit wall notice: the text and where the fix is, or null. */
export function noTelemetryNotice(a: BridgeAnswer | null): { text: string; href: string; label: string } | null {
  const n = a?.no_telemetry;
  if (!n) return null;
  return { text: `${n.label}: ${n.message}`, href: n.link, label: 'How to fix' };
}

async function getAnswer(): Promise<BridgeAnswer | null> {
  try {
    const r = await fetch('/api/bridge-check');
    return r.ok ? ((await r.json()) as BridgeAnswer) : null;
  } catch {
    return null;
  }
}

/** Copy text; plain http on the LAN has no clipboard API, so fall back to a selection. */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch { /* fall through */ }
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.style.cssText = 'position:fixed;opacity:0';
  document.body.append(ta);
  ta.select();
  let ok = false;
  try { ok = document.execCommand('copy'); } catch { ok = false; }
  ta.remove();
  return ok;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

/** The launcher warning for `game`, kept current while the page is open. */
export function mountBridgeWarning(host: HTMLElement, game: 'acc' | 'rally'): void {
  const box = el('section', 'bc-warn');
  box.hidden = true;
  host.prepend(box);
  const draw = (a: BridgeAnswer | null) => {
    const w = gameWarning(a, game);
    box.hidden = !w;
    if (!w) return;
    const copy = el('button', 'btn ghost bc-copy', 'Copy');
    copy.type = 'button';
    copy.onclick = async () => {
      copy.textContent = (await copyText(w.line)) ? 'Copied' : 'Select the line and copy it';
      setTimeout(() => (copy.textContent = 'Copy'), 2500);
    };
    box.replaceChildren(
      el('h3', 'bc-title', 'No telemetry will reach laptrace'),
      el('p', 'bc-text', w.text),
      el('p', 'bc-where', 'Steam › ', el('b', '', game === 'acc' ? 'Assetto Corsa Competizione' : 'Assetto Corsa Rally'), ' › Properties › Launch options (replace the text with this line; it keeps your current options):'),
      el('div', 'bc-line', el('code', '', w.line), copy));
  };
  const tick = async () => {
    if (!host.isConnected) { clearInterval(t); return; }
    draw(await getAnswer());
  };
  const t = window.setInterval(tick, POLL_MS);
  void tick();
}

/** The pit wall notice; returns the stop function. */
export function mountNoTelemetry(host: HTMLElement): () => void {
  const box = el('div', 'bc-notice');
  box.hidden = true;
  host.append(box);
  const draw = (a: BridgeAnswer | null) => {
    const n = noTelemetryNotice(a);
    box.hidden = !n;
    if (!n) return;
    const link = el('a', '', n.label);
    link.href = n.href;
    box.replaceChildren(el('span', '', n.text), link);
  };
  let stopped = false;
  const tick = async () => { const a = await getAnswer(); if (!stopped) draw(a); };
  const t = window.setInterval(tick, POLL_MS);
  void tick();
  return () => { stopped = true; clearInterval(t); };
}
