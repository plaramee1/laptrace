// Training (#307): your skills for a car and track, this week's plan of drills
// built from the weakest ones, and how each drill scored on the laps the plan
// came from and on your latest session since. "Drive this drill" starts live
// drill mode (server: drillmode.rs; HUD: drillhud.ts): every lap is scored as it
// is stored and the engineer gives the target, pass or miss, and the count. A
// passed drill moves the plan on. "Drive it in AC" fills the AC launcher with
// the car and track. Below the plan: the skills week by week, and where the
// car/track stands for mastery and this week's challenge.

import './training.css';
import { fmtLap, pretty } from './api';
import { pageHead } from './pagehead';

export interface Who { game: string; track: string; layout: string; car: string }
export interface ComboRef extends Who { laps: number; last_driven: number }

export type SkillId = 'braking' | 'trail' | 'min_speed' | 'throttle' | 'corners' | 'consistency';

export interface SkillScore { skill: SkillId; name: string; score: number | null; loss_s: number; corners: number[] }

export interface CornerSkill {
  n: number;
  passes: number;
  loss_s: number;
  spread_s: number;
  cause: SkillId;
  text: string;
}

export interface Model {
  laps: number;
  pb_lap_id: number;
  pb_ms: number;
  median_ms: number;
  best_recent_ms: number;
  corners: CornerSkill[];
  skills: SkillScore[];
}

export interface PlanDrill {
  key: string;
  drill: { kind: string; n?: number };
  skill: SkillId;
  title: string;
  how: string;
  why: string;
  loss_s: number;
  laps: number;
  pass_laps: number;
}

export interface Plan { id: number; created_ms: number; week_ms: number; who: Who; pb_ms: number; laps_used: number; drills: PlanDrill[] }

export interface LapScore { lap_id: number; score: number; pass: boolean; note: string }
export interface DrillResult { laps: number; passed: number; avg_score: number; best_score: number; done: boolean; scores: LapScore[] }
export interface RunSummary { runs: number; laps: number; passed: number; missed: number; outcome: 'passed' | 'missed' | 'stopped' | null; ended_ms: number | null }
export interface DrillView {
  key: string; before: DrillResult | null; last: DrillResult | null; last_session_ms: number | null;
  live: RunSummary | null; passed: boolean;
}
export type Level = 'rookie' | 'club' | 'pro' | 'alien';
export interface MasteryLink { level: Level | null; next: { level: Level; target_ms: number; gap_ms: number } | null; pb_ms: number; valid_laps: number; min_laps: number }
export interface ChallengeLink { target_ms: number; goal: string; week_end: number; best_ms: number | null; met: boolean }
export interface DrillKind { kind: string; skill: SkillId; name: string; what: string; scored: string }

export interface Training {
  combos: ComboRef[];
  who: Who | null;
  min_laps: number;
  model: Model | null;
  plan: Plan | null;
  results: DrillView[];
  next_key: string | null;
  active_key: string | null;
  mastery: MasteryLink | null;
  challenge: ChallengeLink | null;
  library: DrillKind[];
}

export interface SkillPoint { skill: SkillId; score: number | null; loss_s: number }
export interface WeekSkills { week_ms: number; laps: number; pb_ms: number; best_ms: number; skills: SkillPoint[]; drills_passed: number }
export interface Progress { who: Who | null; weeks: WeekSkills[]; skills: [SkillId, string][] }

// ------------------------------------------------------------------ helpers (tested)

export function trainingHash(c: Who): string {
  const q = new URLSearchParams({ game: c.game, track: c.track, layout: c.layout, car: c.car });
  return `#/training?${q}`;
}

export function parseTrainingHash(hash: string): Who | null {
  const i = hash.indexOf('?');
  if (i < 0) return null;
  const q = new URLSearchParams(hash.slice(i + 1));
  const game = q.get('game'), track = q.get('track'), car = q.get('car');
  if (!game || !track || !car) return null;
  return { game, track, layout: q.get('layout') ?? '', car };
}

/** good ≥ 80, ok ≥ 50, else weak. */
export function scoreClass(score: number): 'good' | 'ok' | 'weak' {
  return score >= 80 ? 'good' : score >= 50 ? 'ok' : 'weak';
}

/** "6 of 10 passed · avg 72"; "done: 8 of 10 passed"; "not driven yet". */
export function resultText(r: DrillResult | null, need: number): string {
  if (!r) return 'not driven yet';
  const base = `${r.passed} of ${r.laps} passed · avg ${r.avg_score}`;
  if (r.done) return `done: ${base}`;
  return r.laps < need ? `${base} · ${need - r.laps} lap${need - r.laps === 1 ? '' : 's'} to go` : base;
}

/** Skills worst first, the ones costing time ahead of equal scores; unmeasured last. */
export function weakestFirst(s: SkillScore[]): SkillScore[] {
  return [...s].sort((a, b) => (a.score ?? 101) - (b.score ?? 101) || b.loss_s - a.loss_s);
}

/** The live runs of a drill: "Live: 3 of 7 passed · 1 missed"; a finished run says how it ended. */
export function liveText(r: RunSummary | null, need: number): string {
  if (!r) return '';
  const tally = `${r.passed} of ${need} passed · ${r.missed} missed`;
  const runs = r.runs > 1 ? ` (run ${r.runs})` : '';
  if (r.outcome === 'passed') return `Live: passed, ${r.passed} of ${r.laps}${runs}`;
  if (r.outcome == null) return `Live: ${tally}${runs}`;
  return `Live: ${r.outcome === 'missed' ? 'count restarted' : 'stopped'} at ${tally}${runs}`;
}

const LEVEL: Record<Level, string> = { rookie: 'Rookie', club: 'Club', pro: 'Pro', alien: 'Alien' };

/** "Club · Pro at 0:57.900, 0.40 s to go"; "Alien: top level". */
export function masteryText(m: MasteryLink): string {
  const more = m.min_laps - m.valid_laps;
  const now = m.level ? LEVEL[m.level] : more > 0 ? `No level yet: ${more} more valid lap${more === 1 ? '' : 's'}` : 'No level yet';
  if (!m.next) return m.level ? `${now}: top level` : now;
  const to = m.next.gap_ms > 0 ? `${(m.next.gap_ms / 1000).toFixed(2)} s to go` : 'pace is there, consistency is not';
  return `${now} · ${LEVEL[m.next.level]} at ${fmtLap(m.next.target_ms)}, ${to}`;
}

/** "Target 0:58.100 · best 0:58.400 this week"; met. */
export function challengeText(c: ChallengeLink): string {
  if (c.met) return `Met: ${c.best_ms != null ? fmtLap(c.best_ms) : ''} against ${fmtLap(c.target_ms)}`;
  return `Target ${fmtLap(c.target_ms)} · ${c.best_ms != null ? `best ${fmtLap(c.best_ms)} this week` : 'no lap this week yet'}`;
}

/** A skill's change from the first week shown to the last: +12, −5, or '' when not measured both times. */
export function trend(weeks: WeekSkills[], skill: SkillId): string {
  const pts = weeks.map((w) => w.skills.find((s) => s.skill === skill)?.score).filter((v): v is number => v != null);
  if (pts.length < 2) return '';
  const d = pts[pts.length - 1] - pts[0];
  return d === 0 ? '±0' : d > 0 ? `+${d}` : `−${-d}`;
}

const FILL = 'laptrace-drill-fill';

/** Ask the AC launcher to fill this car and track (practice) when it opens. */
export function askDrillFill(w: Who): void {
  try { sessionStorage.setItem(FILL, JSON.stringify({ game: w.game, mode: 'practice', car: w.car, track: `${w.track}|${w.layout}` })); } catch { /* private mode */ }
}

/** Once: the pick Training asked the launcher of `game` to fill. */
export function takeDrillFill(game: string): { game: string; mode: 'practice'; car: string; track: string } | null {
  try {
    const v = sessionStorage.getItem(FILL);
    if (!v) return null;
    const p = JSON.parse(v);
    if (p.game !== game) return null;
    sessionStorage.removeItem(FILL);
    return p;
  } catch { return null; }
}

export const sameWho = (a: Who, b: Who) => a.game === b.game && a.track === b.track && a.layout === b.layout && a.car === b.car;

// ------------------------------------------------------------------ page

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const where = (c: Who) => `${pretty(c.track)}${c.layout ? ' · ' + pretty(c.layout) : ''} — ${pretty(c.car)}`;
const day = (ms: number) => new Date(ms).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });

function skills(m: Model): HTMLElement {
  const box = el('section', { class: 'panel tr-skills' }, el('div', { class: 'label' }, `Skills · ${m.laps} recent laps against your PB lap`));
  for (const s of weakestFirst(m.skills)) {
    if (s.score == null) {
      box.append(el('div', { class: 'tr-skill' },
        el('span', { class: 'tr-skill-name' }, s.name), el('span', { class: 'tr-bar' }), el('span', { class: 'tr-score num muted' }, '—'),
        el('span', { class: 'muted hint tr-skill-sub' }, 'not measured: no braking matched to a corner')));
      continue;
    }
    const cls = scoreClass(s.score);
    box.append(el('div', { class: 'tr-skill' },
      el('span', { class: 'tr-skill-name' }, s.name),
      el('span', { class: 'tr-bar' }, el('span', { class: `tr-fill ${cls}`, style: `width:${s.score}%` })),
      el('span', { class: `tr-score num ${cls}` }, String(s.score)),
      el('span', { class: 'muted hint tr-skill-sub' },
        s.loss_s >= 0.05 ? `${s.loss_s.toFixed(2)} s a lap` : '',
        s.corners.length && s.skill !== 'consistency' ? ` · ${s.corners.map((n) => `T${n}`).join(', ')}` : ''),
    ));
  }
  return box;
}

function corners(m: Model): HTMLElement {
  const rows = [...m.corners].sort((a, b) => b.loss_s - a.loss_s);
  const name = (id: SkillId) => m.skills.find((s) => s.skill === id)?.name ?? id;
  const t = el('table', { class: 'tr-corners' }, el('tr', {}, ...['Corner', 'Loss a lap', 'Spread', 'Why'].map((h) => el('th', {}, h))));
  for (const c of rows) {
    t.append(el('tr', {},
      el('td', {}, `T${c.n}`),
      el('td', { class: `num ${c.loss_s >= 0.05 ? 'slower' : c.loss_s < 0 ? 'faster' : ''}` }, `${c.loss_s >= 0 ? '+' : '−'}${Math.abs(c.loss_s).toFixed(2)} s`),
      el('td', { class: 'num muted' }, `${c.spread_s.toFixed(2)} s`),
      el('td', {}, c.cause === 'corners' ? c.text : `${name(c.cause)}: ${c.text}`),
    ));
  }
  return el('section', { class: 'panel' }, el('div', { class: 'label' }, 'Corners'), t);
}

function resultCell(label: string, r: DrillResult | null, need: number): HTMLElement {
  const cls = r ? (r.done ? 'good' : scoreClass(r.avg_score)) : 'none';
  return el('div', { class: `tr-result ${cls}` }, el('span', { class: 'muted' }, label), ' ', resultText(r, need));
}

function lapChips(r: DrillResult, pbLap: number): HTMLElement {
  return el('div', { class: 'tr-laps' }, ...r.scores.map((s) =>
    el('a', { class: `chip ${s.pass ? 'gain' : s.score >= 50 ? 'warn' : 'loss'}`, href: `#/compare/${pbLap}/${s.lap_id}`, title: `${s.note} — compare with your PB lap` }, String(s.score))));
}

async function send(method: 'PUT' | 'DELETE', body?: unknown): Promise<void> {
  const r = await fetch('/api/training/drill', { method, headers: { 'content-type': 'application/json' }, body: body ? JSON.stringify(body) : undefined });
  if (!r.ok) throw new Error((await r.text()) || `HTTP ${r.status}`);
}

function plan(t: Training, p: Plan, pbLap: number, onRebuild: () => void, reload: () => void): HTMLElement {
  const results = t.results;
  const btn = el('button', { class: 'btn ghost sm', type: 'button' }, 'Rebuild from latest laps');
  btn.onclick = onRebuild;
  const actions = el('div', { class: 'tr-plan-actions' });
  if (p.who.game === 'ac') {
    const drive = el('a', { class: 'btn sm', href: '#/ac/launch', title: 'Open the AC launcher with this car and track in practice' }, 'Drive it in AC');
    drive.onclick = () => askDrillFill(p.who);
    actions.append(drive);
  }
  actions.append(btn);
  const passed = results.filter((r) => r.passed).length;
  const box = el('section', { class: 'panel tr-plan' },
    el('div', { class: 'tr-plan-head' },
      el('div', { class: 'label' }, `This week's plan · week of ${day(p.week_ms)} · ${passed} of ${p.drills.length} passed`),
      actions),
    el('p', { class: 'muted hint' }, `Made ${day(p.created_ms)} from ${p.laps_used} laps; PB ${fmtLap(p.pb_ms)}. Each drill: ${p.drills[0]?.laps ?? 10} laps, ${p.drills[0]?.pass_laps ?? 7} must pass. Drive one and every lap is scored as you go; the engineer says the target and each result, and a passed drill moves you to the next.`));
  if (p.drills.length === 0) box.append(el('p', { class: 'muted' }, 'Nothing stands out against your PB lap: no corner loses enough to drill.'));
  const act = async (b: HTMLButtonElement, f: () => Promise<void>) => {
    b.disabled = true;
    try { await f(); reload(); } catch (e) { alert(`Could not change the drill: ${(e as Error).message}`); b.disabled = false; }
  };
  p.drills.forEach((d, i) => {
    const r = results.find((x) => x.key === d.key);
    const last = r?.last ?? null;
    const driving = t.active_key === d.key;
    const next = !driving && t.next_key === d.key;
    const go = el('button', { class: `btn sm ${driving ? 'ghost' : next ? '' : 'ghost'}`, type: 'button' }, driving ? 'Stop' : 'Drive this drill') as HTMLButtonElement;
    go.onclick = () => act(go, () => (driving ? send('DELETE') : send('PUT', { ...p.who, key: d.key })));
    const live = liveText(r?.live ?? null, d.pass_laps);
    box.append(el('div', { class: `tr-drill${r?.passed ? ' done' : ''}${driving ? ' driving' : ''}` },
      el('div', { class: 'tr-drill-n' }, r?.passed ? '✓' : String(i + 1)),
      el('div', { class: 'tr-drill-body' },
        el('div', { class: 'tr-drill-title' }, d.title,
          r?.passed ? el('span', { class: 'chip gain' }, 'passed') : '',
          driving ? el('span', { class: 'chip a' }, 'driving now') : next ? el('span', { class: 'chip' }, 'next up') : ''),
        el('div', {}, d.how),
        el('div', { class: 'muted hint' }, d.why),
        el('div', { class: 'tr-results' },
          resultCell('Before:', r?.before ?? null, d.laps),
          resultCell(r?.last_session_ms ? `Last session (${day(r.last_session_ms)}):` : 'Since the plan:', last, d.laps),
          live ? el('div', { class: `tr-result ${r?.live?.outcome === 'passed' ? 'good' : 'live'}` }, live) : ''),
        last ? lapChips(last, pbLap) : ''),
      el('div', { class: 'tr-drill-go' }, go),
    ));
  });
  return box;
}

function standing(t: Training): HTMLElement[] {
  if (!t.mastery && !t.challenge) return [];
  const box = el('section', { class: 'panel tr-standing' });
  if (t.mastery) box.append(el('div', {}, el('span', { class: 'label' }, 'Mastery'), ' ', el('a', { href: '#/mastery' }, masteryText(t.mastery))));
  if (t.challenge) box.append(el('div', {}, el('span', { class: 'label' }, 'Weekly challenge'), ' ', el('a', { href: '#/challenge' }, challengeText(t.challenge)),
    el('span', { class: 'muted' }, ` · ${t.challenge.goal}`)));
  return [box];
}

function progressPanel(pr: Progress): HTMLElement {
  const box = el('section', { class: 'panel tr-progress' }, el('div', { class: 'label' }, 'Skills week by week'));
  if (pr.weeks.length === 0) {
    box.append(el('p', { class: 'muted' }, 'No week with enough laps here yet.'));
    return box;
  }
  const weeks = [...pr.weeks].reverse(); // newest first
  const t = el('table', { class: 'tr-weeks' }, el('tr', {}, el('th', {}, 'Week'),
    ...pr.skills.map(([id, name]) => el('th', { class: 'num' }, name, el('div', { class: 'muted tr-trend' }, trend(pr.weeks, id)))),
    el('th', { class: 'num' }, 'Laps'), el('th', { class: 'num' }, 'Best'), el('th', { class: 'num' }, 'Drills passed')));
  for (const w of weeks) {
    t.append(el('tr', {}, el('td', {}, day(w.week_ms)),
      ...pr.skills.map(([id]) => {
        const v = w.skills.find((s) => s.skill === id)?.score;
        return v == null ? el('td', { class: 'num muted' }, '—') : el('td', { class: `num tr-cell ${scoreClass(v)}` }, String(v));
      }),
      el('td', { class: 'num muted' }, String(w.laps)),
      el('td', { class: 'num' }, fmtLap(w.best_ms)),
      el('td', { class: 'num' }, w.drills_passed ? String(w.drills_passed) : '')));
  }
  box.append(el('p', { class: 'muted hint' }, 'Each week\'s laps against your PB as it stood that week; the change since the first week shown is under each skill.'), t);
  return box;
}

function library(lib: DrillKind[]): HTMLElement {
  const box = el('section', { class: 'panel' }, el('div', { class: 'label' }, 'Drill library'));
  const t = el('table', {}, el('tr', {}, ...['Drill', 'What', 'Passes when'].map((h) => el('th', {}, h))));
  for (const k of lib) t.append(el('tr', {}, el('td', {}, k.name), el('td', {}, k.what), el('td', { class: 'muted' }, k.scored)));
  box.append(t);
  return box;
}

async function load(url: string, init?: RequestInit): Promise<Training> {
  const r = await fetch(url, init);
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
}

export async function showTraining(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Reading your laps…'));
  const want = parseTrainingHash(location.hash);
  let t: Training;
  try {
    t = await load(`/api/training${want ? `?${new URLSearchParams({ ...want })}` : ''}`);
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load training: ${e}`));
    return;
  }
  render(app, t);
}

function render(app: HTMLElement, t: Training) {
  const head = pageHead({ title: 'Training', sub: 'Drills built from where you lose time, scored against your PB lap.' });
  if (!t.who) {
    app.replaceChildren(head, el('p', { class: 'muted' }, `No car and track with ${t.min_laps} valid laps yet. Drive some and a plan shows here.`));
    return;
  }
  const who = t.who;
  const picker = el('select', { class: 'tr-picker' });
  t.combos.forEach((c, i) => {
    const o = el('option', { value: String(i) }, `${where(c)} · ${c.game.toUpperCase()} (${c.laps} laps)`);
    if (sameWho(c, who)) o.selected = true;
    picker.append(o);
  });
  picker.onchange = () => { location.hash = trainingHash(t.combos[Number(picker.value)]); };
  const parts: Node[] = [head, el('div', { class: 'tr-pick' }, picker)];
  if (!t.model || !t.plan) {
    parts.push(el('p', { class: 'muted' }, `Not enough laps with telemetry here yet (${t.min_laps} needed through each corner).`), library(t.library));
    app.replaceChildren(...parts);
    return;
  }
  const rebuild = async () => {
    try {
      render(app, await load('/api/training/plan', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(who) }));
    } catch (e) {
      alert(`Could not rebuild the plan: ${e}`);
    }
  };
  const reload = async () => {
    try { render(app, await load(`/api/training?${new URLSearchParams({ ...who })}`)); } catch { /* keep the page */ }
  };
  const prog = el('section', { class: 'panel tr-progress' }, el('div', { class: 'label' }, 'Skills week by week'), el('p', { class: 'muted' }, 'Reading…'));
  parts.push(plan(t, t.plan, t.model.pb_lap_id, rebuild, reload), ...standing(t), skills(t.model), prog, corners(t.model), library(t.library));
  app.replaceChildren(...parts);
  fetch(`/api/training/progress?${new URLSearchParams({ ...who })}`)
    .then((r) => (r.ok ? (r.json() as Promise<Progress>) : Promise.reject(new Error(`HTTP ${r.status}`))))
    .then((pr) => prog.replaceWith(progressPanel(pr)))
    .catch((e) => prog.replaceWith(el('p', { class: 'error' }, `Could not load the weeks: ${e}`)));
}
