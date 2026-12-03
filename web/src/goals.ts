// Session goals (#70): a lap time, consistency (N laps within X s) or a corner
// (turn N under X s lost), set from the pit wall for the session in progress.
// Shown with their progress on the pit wall and the phone; the session page
// lists them and whether they were met. Scoring and the engineer's calls are
// on the server (crates/server/src/goals.rs).

import './goals.css';

export type Target =
  | { kind: 'lap'; ms: number }
  | { kind: 'consistency'; laps: number; within_ms: number }
  | { kind: 'corner'; turn: number; loss_ms: number };

export interface Goal {
  id: number;
  target: Target;
  best: number | null;
  last: number | null;
  met_ms: number | null;
  met_value: number | null;
  label: string;
  progress: string;
  met: boolean;
}

export interface LiveGoals { combo: string | null; goals: Goal[] }

/** "1:52.5", "1:52.412", "112.5" or "52.4" → ms; null when it is not a lap time. */
export function parseLapTime(s: string): number | null {
  const m = s.trim().match(/^(?:(\d+):)?(\d{1,3}(?:[.,]\d{1,3})?)$/);
  if (!m) return null;
  const min = m[1] ? Number(m[1]) : 0;
  const sec = Number(m[2].replace(',', '.'));
  if (m[1] && sec >= 60) return null;
  const ms = Math.round((min * 60 + sec) * 1000);
  return ms >= 10_000 && ms < 3_600_000 ? ms : null;
}

/** "0.3", "0,25", "0.3 s" → ms. */
export function parseSeconds(s: string): number | null {
  const m = s.trim().match(/^(\d+(?:[.,]\d+)?)\s*s?$/);
  if (!m) return null;
  const ms = Math.round(Number(m[1].replace(',', '.')) * 1000);
  return ms >= 0 && ms <= 10_000 ? ms : null;
}

/** The pit wall form's fields → a goal, or a short reason it is not one. */
export function targetFrom(kind: Target['kind'], a: string, b: string): Target | string {
  if (kind === 'lap') {
    const ms = parseLapTime(a);
    return ms == null ? 'Lap time like 1:52.5' : { kind, ms };
  }
  if (kind === 'consistency') {
    const laps = Number(a.trim());
    const within = parseSeconds(b);
    if (!Number.isInteger(laps) || laps < 2 || laps > 50) return 'Laps: 2 to 50';
    return within == null || within < 1 ? 'Spread in seconds, like 0.3' : { kind, laps, within_ms: within };
  }
  const turn = Number(a.trim().replace(/^t(urn)?\s*/i, ''));
  const loss = parseSeconds(b);
  if (!Number.isInteger(turn) || turn < 1 || turn > 60) return 'Turn number, like 7';
  return loss == null ? 'Time lost in seconds, like 0.1' : { kind, turn, loss_ms: loss };
}

/** Placeholders of the form's two fields per kind ('' = field hidden). */
export const FIELDS: Record<Target['kind'], [string, string]> = {
  lap: ['1:52.5', ''],
  consistency: ['laps (5)', 'within s (0.3)'],
  corner: ['turn (7)', 'lost under s (0.1)'],
};

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

/** One goal as a chip: label, progress, done tick. */
export function goalHtml(g: Goal, removable = false): string {
  return `<span class="goal ${g.met ? 'goal-met' : ''}" data-id="${g.id}">`
    + `<b>${g.met ? '✓ ' : ''}${esc(g.label)}</b> <span class="goal-prog">${esc(g.progress)}</span>`
    + (removable ? `<button class="goal-x" title="Remove this goal" data-del="${g.id}">×</button>` : '')
    + '</span>';
}

async function getLive(): Promise<LiveGoals> {
  const r = await fetch('/api/goals');
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

/** Keep `draw` fed with the live goals; returns a stop function. */
function poll(draw: (g: LiveGoals) => void, everyMs = 2000): () => void {
  let stopped = false;
  const tick = () => getLive().then((g) => { if (!stopped) draw(g); }).catch(() => {});
  tick();
  const t = setInterval(tick, everyMs);
  return () => { stopped = true; clearInterval(t); };
}

/** Pit wall: the goals row under the timing head, with the 'Goal' control. */
export function mountGoals(board: HTMLElement): () => void {
  const row = document.createElement('div');
  row.className = 'pw-goals';
  row.innerHTML = `<span class="goal-list"></span>
    <button class="goal-add" title="Set a goal for this session">+ Goal</button>
    <form class="goal-form" hidden>
      <select name="kind"><option value="lap">Lap time</option><option value="consistency">Consistency</option><option value="corner">Corner</option></select>
      <input name="a" autocomplete="off"><input name="b" autocomplete="off">
      <button type="submit">Set</button><button type="button" class="goal-cancel">Cancel</button>
      <span class="goal-err"></span>
    </form>`;
  const head = board.querySelector('.pw-head');
  if (head) head.after(row); else board.prepend(row);
  const list = row.querySelector<HTMLElement>('.goal-list')!;
  const form = row.querySelector<HTMLFormElement>('.goal-form')!;
  const add = row.querySelector<HTMLButtonElement>('.goal-add')!;
  const kind = form.querySelector<HTMLSelectElement>('select')!;
  const [a, b] = [...form.querySelectorAll<HTMLInputElement>('input')];
  const err = form.querySelector<HTMLElement>('.goal-err')!;
  let last = '';
  const draw = (g: LiveGoals) => {
    const html = g.goals.map((x) => goalHtml(x, true)).join('');
    if (html !== last) { last = html; list.innerHTML = html; }
  };
  const fields = () => {
    const [pa, pb] = FIELDS[kind.value as Target['kind']];
    a.placeholder = pa;
    b.placeholder = pb;
    b.hidden = !pb;
    err.textContent = '';
  };
  const open = (on: boolean) => { form.hidden = !on; add.hidden = on; if (on) { fields(); a.value = ''; b.value = ''; a.focus(); } };
  kind.onchange = fields;
  add.onclick = () => open(true);
  form.querySelector<HTMLButtonElement>('.goal-cancel')!.onclick = () => open(false);
  form.onsubmit = async (e) => {
    e.preventDefault();
    const t = targetFrom(kind.value as Target['kind'], a.value, b.value);
    if (typeof t === 'string') { err.textContent = t; return; }
    const r = await fetch('/api/goals', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(t) });
    if (!r.ok) { err.textContent = r.status === 409 ? 'Start driving first: goals are per car and track.' : `Not saved (HTTP ${r.status})`; return; }
    draw(await r.json());
    open(false);
  };
  list.onclick = async (e) => {
    const id = (e.target as HTMLElement).dataset.del;
    if (!id) return;
    const r = await fetch(`/api/goals/${id}`, { method: 'DELETE' });
    if (r.ok) draw(await r.json());
  };
  const stop = poll(draw);
  return () => { stop(); row.remove(); };
}

/** The phone's line: goals still open, and the met ones folded into a count. */
export function phoneHtml(goals: Goal[]): string {
  const open = goals.filter((g) => !g.met);
  const met = goals.length - open.length;
  const done = met ? `<span class="goal goal-met"><b>✓ ${open.length ? `${met} done` : `all ${met} goal${met > 1 ? 's' : ''} done`}</b></span>` : '';
  return open.map((g) => goalHtml(g)).join('') + done;
}

/** Phone view: a compact line of the live goals. */
export function mountPhoneGoals(root: HTMLElement): () => void {
  const line = document.createElement('div');
  line.className = 'ph-goals';
  root.append(line);
  let last = '';
  const stop = poll((g) => {
    const html = phoneHtml(g.goals);
    if (html !== last) { last = html; line.innerHTML = html; }
  });
  return () => { stop(); line.remove(); };
}

/** Session page: the goals set in the session and whether they were met (hidden when none). */
export function sessionGoals(key: number): HTMLElement {
  const box = document.createElement('section');
  box.className = 'combo session-goals';
  box.hidden = true;
  fetch(`/api/sessions/${key}/goals`).then((r) => (r.ok ? r.json() : [])).then((goals: Goal[]) => {
    if (!goals.length) return;
    const met = goals.filter((g) => g.met).length;
    box.innerHTML = `<div class="chart-title">Goals <span class="muted">${met} of ${goals.length} met</span></div>`
      + `<ul>${goals.map((g) => `<li class="${g.met ? 'goal-met' : 'goal-missed'}">${g.met ? '✓' : '✗'} <b>${esc(g.label)}</b> <span class="muted">${esc(g.progress)}</span></li>`).join('')}</ul>`;
    box.hidden = false;
  }).catch(() => {});
  return box;
}
