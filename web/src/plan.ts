// Session plan (#103): 2–3 things to work on, picked before a session from
// what the last session's findings say (sim grip gaps, the coach's focus
// corner, balance, braking, track limits, pressures). Shown on the pit wall,
// the phone and the dashboard; the coach reads it on the out lap; the session
// page says for each whether it improved. Server: crates/server/src/plan.rs.

import './plan.css';

export type Kind = 'grip' | 'focus' | 'balance' | 'braking' | 'limits' | 'pressure';

export interface Item {
  kind: Kind;
  key: string;
  corner: number | null;
  label: string;
  why: string;
  todo: string;
  speech: string;
  before: number;
  unit: string;
}

export interface Plan { id: number; combo: string; created_ms: number; from_session: number | null; items: Item[] }
export interface LivePlan { combo: string | null; live: boolean; plan: Plan | null }
export interface Candidates {
  combo: string | null;
  live: boolean;
  from_session: number | null;
  session_end_ms: number | null;
  items: Item[];
  suggested: string[];
}
export interface Reviewed extends Item {
  after: number | null;
  auto: boolean | null;
  mark: boolean | null;
  improved: boolean | null;
  result: string;
}
export interface Review { id: number; created_ms: number; from_session: number | null; items: Reviewed[] }

export const MAX_ITEMS = 3;

export const KIND_NAME: Record<Kind, string> = {
  grip: 'Grip vs the sim',
  focus: "Coach's focus",
  balance: 'Balance',
  braking: 'Braking',
  limits: 'Track limits',
  pressure: 'Pressures',
};

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

/** "Kyalami GP · Ferrari 296 GT3" from "evo|Kyalami|GP|Ferrari 296 GT3". */
export function comboName(combo: string | null): string {
  if (!combo) return '';
  const [, track, layout, car] = combo.split('|');
  return `${[track, layout].filter(Boolean).join(' ')} · ${car ?? ''}`;
}

/** Toggle `key` in the picks, keeping at most `max` (the oldest pick drops out). */
export function togglePick(picks: string[], key: string, max = MAX_ITEMS): string[] {
  if (picks.includes(key)) return picks.filter((k) => k !== key);
  const next = [...picks, key];
  return next.slice(Math.max(0, next.length - max));
}

/** The plan as numbered chips. */
export function chipsHtml(items: Item[]): string {
  return items.map((i, k) => `<span class="plan-chip" title="${esc(i.todo)}"><b>${k + 1}</b> ${esc(i.label)}</span>`).join('');
}

/** ✓ / ✗ / – for a verdict. */
export function verdictMark(v: boolean | null): string {
  return v === true ? '✓' : v === false ? '✗' : '–';
}

/** "2 of 3 improved", "1 of 3 improved, 1 not measured". */
export function reviewSummary(items: Reviewed[]): string {
  const ok = items.filter((i) => i.improved === true).length;
  const none = items.filter((i) => i.improved == null).length;
  return `${ok} of ${items.length} improved` + (none ? `, ${none} not measured` : '');
}

async function getJson<T>(url: string, init?: RequestInit): Promise<T> {
  const r = await fetch(url, init);
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

/** Keep `draw` fed with the live plan; returns a stop function. */
function poll(draw: (p: LivePlan) => void, everyMs = 3000): () => void {
  let stopped = false;
  const tick = () => getJson<LivePlan>('/api/plan').then((p) => { if (!stopped) draw(p); }).catch(() => {});
  tick();
  const t = setInterval(tick, everyMs);
  return () => { stopped = true; clearInterval(t); };
}

/** The picker's list: candidates grouped by kind, the picks ticked. */
export function pickerHtml(c: Candidates, picks: string[]): string {
  if (!c.items.length) {
    return `<p class="muted">${c.from_session == null ? 'No session on this car and track yet: drive one first.' : 'Nothing stands out from the last session.'}</p>`;
  }
  const kinds = [...new Set(c.items.map((i) => i.kind))];
  return kinds.map((k) => `<div class="plan-kind">${esc(KIND_NAME[k])}</div>`
    + c.items.filter((i) => i.kind === k).map((i) => {
      const n = picks.indexOf(i.key);
      return `<label class="plan-cand${n >= 0 ? ' on' : ''}"><input type="checkbox" data-key="${esc(i.key)}"${n >= 0 ? ' checked' : ''}>`
        + `<span class="plan-n">${n >= 0 ? n + 1 : ''}</span><span><b>${esc(i.label)}</b> <span class="muted">${esc(i.why)}</span><br><span class="plan-todo">${esc(i.todo)}</span></span></label>`;
    }).join('')).join('');
}

/** Pit wall: the plan row under the timing head, with the picker. */
export function mountPlan(board: HTMLElement): () => void {
  const row = document.createElement('div');
  row.className = 'pw-plan';
  row.innerHTML = `<span class="plan-title">Plan</span><span class="plan-chips"></span>
    <button class="plan-edit" title="Pick 2–3 things to work on this session">Pick</button>
    <div class="plan-picker" hidden>
      <div class="plan-head"></div>
      <div class="plan-list"></div>
      <div class="plan-actions"><button class="plan-save">Save plan</button><button class="plan-clear">Clear</button><button class="plan-cancel">Cancel</button><span class="plan-err"></span></div>
    </div>`;
  const after = board.querySelector('.pw-goals') ?? board.querySelector('.pw-head');
  if (after) after.after(row); else board.prepend(row);
  const chips = row.querySelector<HTMLElement>('.plan-chips')!;
  const edit = row.querySelector<HTMLButtonElement>('.plan-edit')!;
  const picker = row.querySelector<HTMLElement>('.plan-picker')!;
  const head = row.querySelector<HTMLElement>('.plan-head')!;
  const list = row.querySelector<HTMLElement>('.plan-list')!;
  const err = row.querySelector<HTMLElement>('.plan-err')!;
  let current: LivePlan | null = null;
  let cands: Candidates | null = null;
  let picks: string[] = [];
  let last = '';
  const draw = (p: LivePlan) => {
    current = p;
    const html = p.plan?.items.length ? chipsHtml(p.plan.items) : '<span class="muted">none yet</span>';
    if (html !== last) { last = html; chips.innerHTML = html; }
    edit.textContent = p.plan ? 'Change' : 'Pick';
  };
  const drawList = () => { if (cands) list.innerHTML = pickerHtml(cands, picks); };
  const open = async (on: boolean) => {
    picker.hidden = !on;
    edit.hidden = on;
    err.textContent = '';
    if (!on) return;
    head.textContent = 'Reading the last session…';
    list.innerHTML = '';
    try {
      cands = await getJson<Candidates>('/api/plan/candidates');
    } catch (e) {
      head.textContent = `Could not read the findings (${(e as Error).message})`;
      return;
    }
    const ago = cands.session_end_ms ? new Date(cands.session_end_ms).toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) : '';
    head.innerHTML = `Pick up to ${MAX_ITEMS} from your last session${ago ? ` (${esc(ago)})` : ''} on ${esc(comboName(cands.combo))}`
      + (cands.live ? '' : ' <span class="muted">· the last car and track you drove</span>');
    const have = current?.plan?.items.map((i) => i.key).filter((k) => cands!.items.some((i) => i.key === k)) ?? [];
    picks = have.length ? have : cands.suggested;
    drawList();
  };
  edit.onclick = () => { void open(true); };
  row.querySelector<HTMLButtonElement>('.plan-cancel')!.onclick = () => { void open(false); };
  list.onchange = (e) => {
    const key = (e.target as HTMLInputElement).dataset.key;
    if (!key) return;
    picks = togglePick(picks, key);
    drawList();
  };
  row.querySelector<HTMLButtonElement>('.plan-save')!.onclick = async () => {
    if (!picks.length) { err.textContent = 'Pick at least one.'; return; }
    const r = await fetch('/api/plan', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ keys: picks }) });
    if (!r.ok) { err.textContent = `Not saved (HTTP ${r.status})`; return; }
    draw(await r.json());
    void open(false);
  };
  row.querySelector<HTMLButtonElement>('.plan-clear')!.onclick = async () => {
    const r = await fetch('/api/plan', { method: 'DELETE' });
    if (r.ok) draw(await r.json());
    void open(false);
  };
  const stop = poll(draw);
  return () => { stop(); row.remove(); };
}

/** Phone and dashboard: a compact line of the plan (nothing when there is none). */
export function mountPlanLine(root: HTMLElement, cls: 'ph-plan' | 'dash-plan'): () => void {
  const line = document.createElement('div');
  line.className = `plan-line ${cls}`;
  root.append(line);
  let last = '';
  const stop = poll((p) => {
    const html = p.plan?.items.length ? chipsHtml(p.plan.items) : '';
    if (html !== last) { last = html; line.innerHTML = html; }
  });
  return () => { stop(); line.remove(); };
}

/** One reviewed item on the session page. */
export function reviewItemHtml(i: Reviewed, k: number): string {
  const cls = i.improved === true ? 'plan-ok' : i.improved === false ? 'plan-no' : 'plan-none';
  const by = i.mark != null ? ' <span class="muted">(your call)</span>' : '';
  return `<li class="${cls}"><span class="plan-v">${verdictMark(i.improved)}</span> <b>${k + 1}. ${esc(i.label)}</b>${by} <span class="muted">${esc(i.result)}</span>`
    + ` <span class="plan-marks" data-key="${esc(i.key)}"><button data-v="1" class="${i.mark === true ? 'on' : ''}">Improved</button><button data-v="0" class="${i.mark === false ? 'on' : ''}">Not</button></span></li>`;
}

/** Session page: the plan the session was driven to, improved or not (hidden when none). */
export function sessionPlan(key: number): HTMLElement {
  const box = document.createElement('section');
  box.className = 'combo session-plan';
  box.hidden = true;
  const load = () => getJson<Review | null>(`/api/sessions/${key}/plan`).then((r) => {
    if (!r || !r.items.length) { box.hidden = true; return; }
    box.innerHTML = `<div class="chart-title">Plan <span class="muted">${esc(reviewSummary(r.items))}</span></div>`
      + `<ul>${r.items.map(reviewItemHtml).join('')}</ul>`;
    box.hidden = false;
    box.querySelectorAll<HTMLElement>('.plan-marks').forEach((m) => {
      m.onclick = async (e) => {
        const b = (e.target as HTMLElement).closest('button');
        if (!b) return;
        const item = r.items.find((i) => i.key === m.dataset.key);
        const v = b.dataset.v === '1';
        // Clicking the verdict already set clears it (back to the measured one).
        const improved = item?.mark === v ? null : v;
        await fetch(`/api/plans/${r.id}/mark`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ key: m.dataset.key, improved }) });
        void load();
      };
    });
  }).catch(() => {});
  void load();
  return box;
}
