// First-run setup (#256): which games laptrace found and where, folders to
// correct, and the optional Python parts (engineer voice, ML driver) installed
// into venvs with one click. Data from /api/firstrun (crates/server/src/firstrun.rs).
// Shown by itself on a fresh install (no setup saved, no lap yet); always at #/firstrun.

import './firstrun.css';
import { pageHead } from './pagehead';

export interface Game { id: string; name: string; var: string; install: string; found: boolean; from: 'set' | 'steam'; docs: string | null }
export interface Job { state: 'running' | 'ok' | 'failed'; step: string; tail: string[]; log: string }
export interface Env { id: string; name: string; what: string; dir: string; ready: boolean; requirements: string | null; job: Job | null }
export interface View {
  os: string;
  needed: boolean;
  done: boolean;
  data_dir: string;
  steam: string[];
  libraries: string[];
  games: Game[];
  saved: Record<string, string>;
  python: { cmd: string[]; version: string } | null;
  envs: Env[];
  restart: boolean;
}

export const HASH = '#/firstrun';
const POLL_MS = 2000;

/** Send a fresh install to the setup page, once, from the home page only. */
export function shouldRedirect(v: Pick<View, 'needed'>, hash: string): boolean {
  return v.needed && (hash === '' || hash === '#' || hash === '#/');
}

/** A game's status chip. */
export function gameChip(g: Game): { text: string; cls: string } {
  if (!g.found) return { text: 'Not found', cls: 'warn' };
  return g.from === 'set' ? { text: 'Found (your folder)', cls: 'gain' } : { text: 'Found', cls: 'gain' };
}

/** An install's state line and whether its button can be pressed. */
export function envState(e: Env, python: View['python']): { text: string; cls: string; button: string | null } {
  if (e.job?.state === 'running') return { text: e.job.step, cls: 'a', button: null };
  if (e.job?.state === 'failed') return { text: `Failed at: ${e.job.step}`, cls: 'loss', button: python ? 'Try again' : null };
  if (e.ready || e.job?.state === 'ok') return { text: 'Installed', cls: 'gain', button: 'Reinstall' };
  if (!e.requirements) return { text: 'Not in this package', cls: '', button: null };
  if (!python) return { text: 'Needs Python 3', cls: 'warn', button: null };
  return { text: 'Not installed', cls: '', button: 'Install' };
}

/** The folder variables whose input differs from what is saved ("" clears). */
export function changedFolders(v: Pick<View, 'saved'>, inputs: Record<string, string>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, raw] of Object.entries(inputs)) {
    const val = raw.trim();
    if (val !== (v.saved[k] ?? '')) out[k] = val;
  }
  return out;
}

/** Keep polling while any install runs. */
export function anyRunning(v: Pick<View, 'envs'>): boolean {
  return v.envs.some((e) => e.job?.state === 'running');
}

export async function fetchFirstRun(): Promise<View> {
  const r = await fetch('/api/firstrun');
  if (!r.ok) throw new Error(`${r.status}`);
  return r.json();
}

async function post(url: string, body?: unknown): Promise<Response> {
  const r = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.text()) || `${r.status}`);
  return r;
}

/** On a fresh install, open the setup page instead of the empty home page. */
export function firstRunRedirect(): void {
  fetchFirstRun().then((v) => { if (shouldRedirect(v, location.hash)) location.hash = HASH; }).catch(() => {});
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

function chip(text: string, cls: string): HTMLElement {
  return el('span', `chip ${cls}`.trim(), text);
}

/** The page. Returns its cleanup (stops polling). */
export function showFirstRun(app: HTMLElement): () => void {
  let timer = 0;
  let alive = true;
  const inputs: Record<string, HTMLInputElement> = {};
  const msg = el('p', 'fr-msg');
  const body = el('div', 'fr');
  app.replaceChildren(
    pageHead({ title: 'Set up laptrace', sub: 'What laptrace found on this PC. Fix a folder if it is wrong, add the optional parts, then save.' }),
    body,
  );

  const games = el('section', 'panel');
  const extras = el('section', 'panel');
  const footer = el('div', 'fr-foot');
  body.append(games, extras, footer);

  const renderGames = (v: View) => {
    const rows = v.games.map((g) => {
      const c = gameChip(g);
      const input = inputs[g.var] ?? Object.assign(el('input', 'fr-path'), { type: 'text', spellcheck: false });
      if (!inputs[g.var]) {
        input.value = v.saved[g.var] ?? '';
        inputs[g.var] = input;
      }
      input.placeholder = g.install;
      return el('tr', '',
        el('td', 'fr-name', g.name),
        el('td', '', chip(c.text, c.cls)),
        el('td', 'fr-cell', input, g.docs ? el('div', 'muted hint', `Setups and saves: ${g.docs}`) : el('div', 'muted hint', g.found ? 'Start the game once to make its documents folder.' : 'Paste the game folder if it is in another place.')));
    });
    const steamIn = inputs.LAPTRACE_STEAM_DIR ?? Object.assign(el('input', 'fr-path'), { type: 'text', spellcheck: false });
    if (!inputs.LAPTRACE_STEAM_DIR) {
      steamIn.value = v.saved.LAPTRACE_STEAM_DIR ?? '';
      inputs.LAPTRACE_STEAM_DIR = steamIn;
    }
    steamIn.placeholder = v.steam[0] ?? 'Steam folder';
    const steamFound = v.libraries.length > 0;
    games.replaceChildren(
      el('div', 'label', 'Games'),
      el('table', 'fr-table',
        el('tr', '', el('td', 'fr-name', 'Steam'), el('td', '', chip(steamFound ? `${v.libraries.length} ${v.libraries.length === 1 ? 'library' : 'libraries'}` : 'Not found', steamFound ? 'gain' : 'warn')),
          el('td', 'fr-cell', steamIn, el('div', 'muted hint', v.libraries.join(' · ') || 'Paste the Steam folder.'))),
        ...rows),
      el('p', 'muted hint', 'Leave a box empty to use the folder shown in grey.'),
    );
  };

  const renderExtras = (v: View) => {
    const py = v.python
      ? el('p', 'muted hint', `Python ${v.python.version} (${v.python.cmd.join(' ')}) makes the venvs in ${v.data_dir}.`)
      : el('p', 'hint fr-warn', 'Python 3 was not found. Install Python 3.12 from python.org (tick "Add to PATH"), then reload this page.');
    const rows = v.envs.map((e) => {
      const st = envState(e, v.python);
      const btn = st.button ? el('button', 'btn sm', st.button) : null;
      if (btn) btn.onclick = () => {
        btn.disabled = true;
        post(`/api/firstrun/venv/${e.id}`).then(() => void load()).catch((err) => { msg.textContent = String(err.message ?? err); msg.className = 'fr-msg error'; btn.disabled = false; });
      };
      const log = e.job && e.job.state !== 'ok' && e.job.tail.length ? el('pre', 'fr-log', e.job.tail.join('\n')) : null;
      return el('div', 'fr-env',
        el('div', 'fr-env-head', el('span', 'fr-name', e.name), chip(st.text, st.cls), ...(btn ? [btn] : [])),
        el('div', 'muted hint', e.what),
        ...(log ? [log, el('div', 'muted hint', `Full log: ${e.job!.log}`)] : []));
    });
    extras.replaceChildren(el('div', 'label', 'Optional'), py, ...rows);
  };

  const save = el('button', 'btn', 'Save');
  const skip = el('button', 'btn ghost', 'Skip for now');
  const restart = el('p', 'hint fr-warn');
  footer.append(save, skip, msg);
  body.append(restart);

  const done = (v: View, text: string) => {
    msg.textContent = text;
    msg.className = 'fr-msg';
    render(v);
  };
  save.onclick = () => {
    const vals = Object.fromEntries(Object.entries(inputs).map(([k, i]) => [k, i.value]));
    save.disabled = true;
    post('/api/firstrun', { done: true, env: changedFolders(current!, vals) })
      .then((r) => r.json())
      .then((v: View) => done(v, 'Saved.'))
      .catch((err) => { msg.textContent = String(err.message ?? err); msg.className = 'fr-msg error'; })
      .finally(() => { save.disabled = false; });
  };
  skip.onclick = () => {
    post('/api/firstrun', { done: true }).then(() => { location.hash = '#/'; }).catch(() => { location.hash = '#/'; });
  };

  let current: View | null = null;
  const render = (v: View) => {
    current = v;
    renderGames(v);
    renderExtras(v);
    restart.textContent = v.restart ? 'Restart laptrace to use the saved folders and installs.' : '';
    skip.style.display = v.done ? 'none' : '';
  };
  const load = async () => {
    window.clearTimeout(timer);
    try {
      const v = await fetchFirstRun();
      if (!alive) return;
      render(v);
      if (anyRunning(v)) timer = window.setTimeout(() => void load(), POLL_MS);
    } catch (e) {
      if (alive) body.replaceChildren(el('p', 'error', `Could not load the setup: ${e}`));
    }
  };
  void load();
  return () => { alive = false; window.clearTimeout(timer); };
}
