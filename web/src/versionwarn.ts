// A banner on every page when the bridge or the in-game CSP app running in the
// game is out of step with the server (from /api/live `warnings`). Both only
// reload when the game restarts, so after a deploy this tells the player to restart.
import './versionwarn.css';

const POLL_MS = 5000;

/** The warnings in a /api/live body, ignoring anything malformed. */
export function liveWarnings(body: unknown): string[] {
  const w = (body as { warnings?: unknown } | null)?.warnings;
  return Array.isArray(w) ? w.filter((x): x is string => typeof x === 'string' && x.length > 0) : [];
}

export function startVersionWarnings(): void {
  const bar = document.createElement('div');
  bar.className = 'version-warn';
  bar.setAttribute('role', 'alert');
  bar.hidden = true;
  document.body.append(bar);
  const poll = async () => {
    try {
      const r = await fetch('/api/live');
      const w = r.ok ? liveWarnings(await r.json()) : [];
      bar.replaceChildren(...w.map((t) => Object.assign(document.createElement('div'), { textContent: t })));
      bar.hidden = w.length === 0;
    } catch {
      // Server unreachable: the pages already say so; keep the last state.
    }
  };
  void poll();
  setInterval(poll, POLL_MS);
}
