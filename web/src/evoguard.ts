// EVO update guard (#150): laptrace changes EVO's saves only on a build its
// checks passed on. This shows the build and its state, and on a build that did
// not pass: why, what failed, and a way to launch EVO without changes.
// Server side: crates/server/src/evoguard.rs (which refuses the writes itself).

import './evoguard.css';

export interface GuardCheck { what: string; ok: boolean; detail: string }
export interface GuardView {
  build: string | null;
  state: 'verified' | 'failed' | 'running' | 'updating' | 'unknown';
  writes: boolean;
  why: string | null;
  /** Unix ms the checks passed on this build; 0: the build laptrace was made on. */
  verified_at: number | null;
  verified: { build: string; at_ms: number }[];
  checks: GuardCheck[];
}

/** May the launcher change EVO's saves? Yes when the server has not said (it refuses by itself). */
export function writesOk(v: GuardView | null): boolean {
  return v?.writes ?? true;
}

/** Free roam writes no track item, so a failed Track data check alone does not stop it (evoguard.rs). */
export function freeRoamOk(v: GuardView | null): boolean {
  if (!v || v.writes) return true;
  return v.state === 'failed' && v.checks.length > 0 && v.checks.every((c) => c.ok || c.what === 'Track data');
}

export function stateLabel(v: GuardView): string {
  switch (v.state) {
    case 'verified': return 'Verified';
    case 'failed': return 'Not verified';
    case 'running': return 'Not checked yet';
    case 'updating': return 'Updating';
    case 'unknown': return 'Unknown';
  }
}

/** How this build came to be verified, or why it is not. */
export function stateDetail(v: GuardView, fmtDay: (ms: number) => string = (ms) => new Date(ms).toLocaleDateString()): string {
  if (v.state !== 'verified') return v.why ?? '';
  const how = v.verified_at ? `laptrace's checks passed on it on ${fmtDay(v.verified_at)}` : 'This is the build laptrace was made on';
  const bad = v.checks.filter((c) => !c.ok).length;
  return bad ? `${how}; ${bad} of ${v.checks.length} checks fail now` : how;
}

/** Failed checks first. */
export function sortChecks(c: GuardCheck[]): GuardCheck[] {
  return [...c.filter((x) => !x.ok), ...c.filter((x) => x.ok)];
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function fetchGuard(check: boolean): Promise<GuardView> {
  const r = await fetch(check ? '/api/evo/guard/check' : '/api/evo/guard', check ? { method: 'POST' } : {});
  if (!r.ok) throw new Error((await r.text()) || String(r.status));
  return r.json();
}

function checkList(checks: GuardCheck[]): HTMLElement {
  const ul = el('ul', { class: 'evog-checks' });
  for (const c of sortChecks(checks)) {
    ul.append(el('li', { class: c.ok ? 'ok' : 'bad' }, el('span', { class: 'evog-mark', 'aria-label': c.ok ? 'passed' : 'failed' }, c.ok ? '✓' : '✗'), el('b', {}, c.what), el('span', { class: 'evog-detail' }, c.detail)));
  }
  return ul;
}

function badge(v: GuardView): HTMLElement {
  return el('span', { class: `evog-badge ${v.writes ? 'ok' : 'bad'}` }, stateLabel(v));
}

/** The button that runs the checks; `done` gets the new view. */
function checkButton(label: string, done: (v: GuardView) => void, fail: (m: string) => void): HTMLButtonElement {
  const b = el('button', { class: 'btn ghost', type: 'button' }, label);
  b.onclick = async () => {
    b.disabled = true;
    b.textContent = 'Checking…';
    try {
      done(await fetchGuard(true));
    } catch (e) {
      fail(String((e as Error).message ?? e));
    }
    b.disabled = false;
    b.textContent = label;
  };
  return b;
}

/** #/evo: the installed build and whether laptrace's checks passed on it. */
export function guardSection(): HTMLElement {
  const box = el('section', { class: 'evog' }, el('p', { class: 'hint' }, 'Checking EVO\'s build…'));
  const fail = (m: string) => box.append(el('p', { class: 'error' }, `Could not check EVO's build (${m}).`));
  const draw = (v: GuardView) => {
    const older = v.verified.filter((x) => x.build !== v.build).map((x) => x.build);
    box.replaceChildren(
      el('div', { class: 'evog-head' }, el('b', {}, `EVO build ${v.build ?? '?'}`), badge(v), checkButton('Check now', draw, fail)),
      el('p', { class: v.writes ? 'hint' : 'evo-warn' }, stateDetail(v)),
      ...(older.length ? [el('p', { class: 'hint' }, `Also verified: ${older.join(', ')}.`)] : []),
      ...(v.checks.length ? [checkList(v.checks)] : []));
  };
  fetchGuard(false).then(draw, (e) => { box.replaceChildren(); fail(String((e as Error).message ?? e)); });
  return box;
}

export interface GuardUi {
  /** Empty while laptrace may write; else why not, what failed, and 'Launch EVO without changes'. */
  panel: HTMLElement;
  ok(): boolean;
  /** May free roam be written (Track data may fail). */
  freeRoamOk(): boolean;
  refresh(): Promise<void>;
  /** Redraw; `running`: EVO is open, so it cannot be launched. */
  draw(running: boolean): void;
}

/** The launcher page's part. `launchPlain` starts EVO writing nothing; `changed` is called after a new check. */
export function evoGuard(launchPlain: () => Promise<void>, changed: () => void): GuardUi {
  let v: GuardView | null = null;
  const panel = el('div', { class: 'evog-slot' });
  const ui: GuardUi = {
    panel,
    ok: () => writesOk(v),
    freeRoamOk: () => freeRoamOk(v),
    async refresh() {
      try { v = await fetchGuard(false); } catch { /* the server still refuses the write */ }
    },
    draw(running) {
      if (!v || v.writes) { panel.replaceChildren(); return; }
      const msg = el('p', { class: 'error evog-msg' });
      const plain = el('button', { class: 'btn', type: 'button' }, 'Launch EVO without changes');
      plain.disabled = running;
      plain.onclick = async () => {
        plain.disabled = true;
        try { await launchPlain(); } catch (e) {
          msg.textContent = String((e as Error).message ?? e);
          plain.disabled = false;
        }
      };
      const again = checkButton('Check again', (n) => { v = n; changed(); }, (m) => { msg.textContent = m; });
      panel.replaceChildren(el('div', { class: 'evog evog-block', role: 'alert' },
        el('div', { class: 'evog-head' }, el('b', {}, `EVO build ${v.build ?? '?'}`), badge(v)),
        el('p', { class: 'evo-warn' }, stateDetail(v)),
        ...(v.checks.length ? [checkList(v.checks)] : []),
        el('div', { class: 'evo-actions' }, plain, again),
        msg));
    },
  };
  return ui;
}
