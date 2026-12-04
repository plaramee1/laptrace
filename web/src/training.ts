// Training (#307 steps 1 and 2): your skills for a car and track, this week's
// plan of drills built from the weakest ones, and how each drill scored on the
// laps the plan came from and on your latest session since. Live drill mode
// (HUD, voice, auto-launch) is step 3 and comes later.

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
export interface DrillView { key: string; before: DrillResult | null; last: DrillResult | null; last_session_ms: number | null }
export interface DrillKind { kind: string; skill: SkillId; name: string; what: string; scored: string }

export interface Training {
  combos: ComboRef[];
  who: Who | null;
  min_laps: number;
  model: Model | null;
  plan: Plan | null;
  results: DrillView[];
  library: DrillKind[];
}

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

function plan(p: Plan, results: DrillView[], pbLap: number, onRebuild: () => void): HTMLElement {
  const btn = el('button', { class: 'btn ghost sm', type: 'button' }, 'Rebuild from latest laps');
  btn.onclick = onRebuild;
  const box = el('section', { class: 'panel tr-plan' },
    el('div', { class: 'tr-plan-head' },
      el('div', { class: 'label' }, `This week's plan · week of ${day(p.week_ms)}`),
      btn),
    el('p', { class: 'muted hint' }, `Made ${day(p.created_ms)} from ${p.laps_used} laps; PB ${fmtLap(p.pb_ms)}. Each drill: ${p.drills[0]?.laps ?? 10} laps, ${p.drills[0]?.pass_laps ?? 7} must pass. Live scoring while you drive comes later.`));
  if (p.drills.length === 0) box.append(el('p', { class: 'muted' }, 'Nothing stands out against your PB lap: no corner loses enough to drill.'));
  p.drills.forEach((d, i) => {
    const r = results.find((x) => x.key === d.key);
    const last = r?.last ?? null;
    box.append(el('div', { class: `tr-drill${last?.done ? ' done' : ''}` },
      el('div', { class: 'tr-drill-n' }, String(i + 1)),
      el('div', { class: 'tr-drill-body' },
        el('div', { class: 'tr-drill-title' }, d.title, last?.done ? el('span', { class: 'chip gain' }, 'passed') : ''),
        el('div', {}, d.how),
        el('div', { class: 'muted hint' }, d.why),
        el('div', { class: 'tr-results' },
          resultCell('Before:', r?.before ?? null, d.laps),
          resultCell(r?.last_session_ms ? `Last session (${day(r.last_session_ms)}):` : 'Since the plan:', last, d.laps)),
        last ? lapChips(last, pbLap) : ''),
    ));
  });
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
  parts.push(plan(t.plan, t.results, t.model.pb_lap_id, rebuild), skills(t.model), corners(t.model), library(t.library));
  app.replaceChildren(...parts);
}
