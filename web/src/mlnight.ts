// RL driver night training (#357). The server runs the loop
// (crates/server/src/mlnight.rs): inside the hours, with the PC idle, it
// starts AC, lets the RL driver drive, recovers after each failure and drives
// again. One row per episode. Phase 2 (mlgen.rs): every attempt varies (seed,
// action noise, hand-over speed), and every N episodes it learns a new
// generation with AC closed; a candidate drives an A/B and is promoted only
// if it gets further.
//   GET /api/mlnight, PUT /api/mlnight/settings, POST /api/mlnight/stop,
//   POST /api/mlnight/champion {gen}                                     — the Setup card (real-car driving only)
//   GET /api/mlnight/episodes                                            — the Runs tab: chart by generation, tables
//   GET /api/mlnight/export[?format=csv]                                 — "Download data": everything the nights kept
// Milestones (mlmiles.rs): first 500 m / 1 km / half lap, first full lap, 10 laps, 10 in a row,
// within 5 % / 1 % of the player's PB, faster than it. On the card, marked on the Runs chart.
// Recovery (mlrespawn.rs): restart the session inside AC through the pad, relaunch AC as the
// fallback; each episode says which (`reset`) and how long it took (`reset_ms`).

import uPlot from 'uplot';
import './mlnight.css';
import { progressBox, type Progress } from './mlprogress';

export type EndKind = 'real_input' | 'stopped' | 'time' | 'off_track' | 'pit_exit' | 'no_telemetry' | 'no_take_over' | 'start_failed' | 'pad_not_read' | 'other';

export interface Episode {
  id: number;
  night_ms: number;
  model: string;
  combo: string;
  started_ms: number;
  ended_ms: number;
  end: EndKind;
  end_label: string;
  reason: string;
  engaged: boolean;
  distance_m: number | null;
  lap_ms: number | null;
  lap_valid: boolean | null;
  /** Phase 2: the generation that drove and how the attempt varied (null: before phase 2). */
  gen?: number | null;
  seed?: number | null;
  temp?: number | null;
  handover_kmh?: number | null;
  trial?: boolean;
  /** Timed laps completed in the episode (null: before they were counted). */
  laps?: number | null;
  lap_id?: number | null;
  /** The drive log, kept under <models>/night/<combo>/logs. */
  log_path?: string | null;
  /** How its start was reached (mlrespawn.rs Reset; null: before it was recorded) and how long that took. */
  reset?: ResetKind | null;
  reset_ms?: number | null;
}

export type ResetKind = 'launch' | 'relaunch' | 'fallback' | 'scheduled' | 'in_game' | 'drive_on';

const RESET_LABEL: Record<ResetKind, string> = {
  launch: 'AC started',
  relaunch: 'relaunch',
  fallback: 'relaunch (fallback)',
  scheduled: 'relaunch (every N)',
  in_game: 'in AC',
  drive_on: 'drove on',
};

/** "in AC · 4.2 s" — how the episode's start was reached. */
export function resetText(e: Episode): string {
  if (!e.reset) return '–';
  const label = RESET_LABEL[e.reset] ?? e.reset;
  return e.reset_ms != null ? `${label} · ${(e.reset_ms / 1000).toFixed(1)} s` : label;
}

/** Average time from one episode's end to the next one's start, in AC vs relaunching AC. */
export function resetStats(eps: Episode[]): { in_ac: { n: number; avg_s: number } | null; relaunch: { n: number; avg_s: number } | null } {
  const avg = (keys: ResetKind[]) => {
    const ms = eps.filter((e) => e.reset && keys.includes(e.reset) && e.reset_ms != null).map((e) => e.reset_ms as number);
    return ms.length ? { n: ms.length, avg_s: ms.reduce((a, b) => a + b, 0) / ms.length / 1000 } : null;
  };
  return { in_ac: avg(['in_game']), relaunch: avg(['relaunch', 'fallback', 'scheduled']) };
}

/** "Back on track: 4.2 s restarting in AC (12) · 46 s relaunching AC (3)", or ''. */
export function resetLine(eps: Episode[]): string {
  const r = resetStats(eps);
  const bits: string[] = [];
  if (r.in_ac) bits.push(`${r.in_ac.avg_s.toFixed(1)} s restarting in AC (${r.in_ac.n})`);
  if (r.relaunch) bits.push(`${r.relaunch.avg_s.toFixed(0)} s relaunching AC (${r.relaunch.n})`);
  return bits.length ? `Back on track: ${bits.join(' · ')}` : '';
}

export type MilestoneKind = 'dist_500' | 'dist_1k' | 'half_lap' | 'first_lap' | 'laps_10' | 'row_10' | 'pb_5' | 'pb_1' | 'pb_beat';

/** One milestone, stored once per combo (mlmiles.rs Milestone). */
export interface Milestone {
  id: number;
  combo: string;
  kind: MilestoneKind;
  label: string;
  text: string;
  episode_id: number;
  gen: number | null;
  model: string;
  at_ms: number;
  value: number;
  pb_ms: number | null;
  lap_id: number | null;
  log_path: string | null;
  video_id: number | null;
}

export interface NightSettings {
  enabled: boolean;
  start: string;
  end: string;
  give_up_after: number;
  model: string | null;
  /** Variation per attempt (0: none, every attempt the same). */
  explore: number;
  /** Learn after this many driven episodes (0: never). */
  learn_every: number;
  /** A candidate's A/B: episodes. */
  ab_episodes: number;
  learn_minutes: number;
  gpu: string;
  /** Recover by restarting the session in AC (else always relaunch it). */
  respawn?: boolean;
  /** Relaunch AC anyway after this many in-game restarts (0: never). */
  relaunch_every?: number;
}

export type GenStatus = 'base' | 'training' | 'trial' | 'promoted' | 'rejected' | 'no_candidate' | 'failed';

export interface GenResult {
  var: { seed: number; temp: number; handover_kmh: number | null };
  distance_m: number;
  lap_ms: number | null;
}

export interface Gen {
  n: number;
  model: string;
  dir: string;
  parent: number | null;
  created_ms: number;
  status: GenStatus;
  why: string;
  ab_champion: GenResult[];
  ab_self: GenResult[];
}

export interface GenView {
  champion: number;
  champion_model: string;
  /** [gen, episodes driven, of k] */
  trial: [number, number, number] | null;
  training: number | null;
  learn_in: number | null;
  cannot_learn: string | null;
  last: string | null;
  gens: Gen[];
}

export interface NightView {
  state: 'off' | 'waiting' | 'starting' | 'driving' | 'recovering' | 'stopping' | 'learning';
  doing: string;
  night_ms: number | null;
  episodes: number;
  fails: number;
  stopped_until_ms: number | null;
  stopped_reason: string | null;
  last_end: string | null;
  /** The loop has AC's controls on the laptrace RL preset (put back when the night ends). */
  controls_switched: boolean;
  /** The cycle's progress bar: collecting, learning, A/B (mlprogress.rs); null when none. */
  progress?: Progress | null;
}

/** The last finished night (mlnight.rs LastNight). */
export interface LastNight {
  night_ms: number;
  started_ms: number | null;
  ended_ms: number;
  episodes: number;
  why: string;
  text: string;
  /** Milestones hit that night. */
  milestones?: string[];
}

export interface NightPage {
  settings: NightSettings;
  night: NightView;
  models: [string, string][];
  plan: string | null;
  runs_here: boolean;
  last_night: LastNight | null;
  gens?: GenView | null;
  /** The milestones of the combo it drives. */
  milestones?: Milestone[];
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = '', ...kids: (Node | string)[]): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

async function getJson<T>(url: string): Promise<T | null> {
  try {
    const r = await fetch(url);
    return r.ok ? ((await r.json()) as T) : null;
  } catch {
    return null;
  }
}

async function send<T>(url: string, body?: unknown, method = 'POST'): Promise<{ err: string | null; json: T | null }> {
  try {
    const r = await fetch(url, {
      method,
      headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (!r.ok) return { err: (await r.text()) || `HTTP ${r.status}`, json: null };
    return { err: null, json: (await r.json().catch(() => null)) as T | null };
  } catch (e) {
    return { err: String(e), json: null };
  }
}

// ---------------------------------------------------------------- pure helpers (tested)

/** 92_345 -> "1:32.345". */
export function fmtLap(ms: number | null): string {
  if (ms == null || ms <= 0) return '–';
  const m = Math.floor(ms / 60000);
  const s = (ms % 60000) / 1000;
  return `${m}:${s.toFixed(3).padStart(6, '0')}`;
}

export function fmtDist(m: number | null): string {
  if (m == null) return '–';
  return m >= 1000 ? `${(m / 1000).toFixed(2)} km` : `${Math.round(m)} m`;
}

/** Local "Dec 5 01:23" (date only when not today). */
export function fmtWhen(ms: number, now = new Date()): string {
  const d = new Date(ms);
  const hm = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
  if (d.toDateString() === now.toDateString()) return hm;
  return `${d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })} ${hm}`;
}

export function fmtSecs(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} s` : `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** The end kinds that are failures of the driving (they drive the chart's colours). */
export function endTone(e: EndKind): 'bad' | 'ok' | 'stop' | 'muted' {
  if (e === 'time') return 'ok';
  if (e === 'real_input' || e === 'stopped') return 'stop';
  if (e === 'start_failed' || e === 'no_take_over') return 'muted';
  return 'bad';
}

/** The model file's folder and name, short: "2026-12-04 · ac-road_america-…". */
export function modelLabel(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  const file = (parts.pop() ?? path).replace(/\.rl\.pt$/, '');
  // A night model (models/night/<combo>/<gen-NNN or other folder>/work/rl/…): that folder says it all.
  const n = parts.indexOf('night');
  if (n >= 0 && parts[n + 2]) return `night ${parts[n + 2]}`;
  // The training folder (models/<date…>/work/rl/<combo>.rl.pt): the first dated one, else the parent.
  const dir = parts.find((p) => /^\d{4}-\d{2}-\d{2}/.test(p)) ?? parts.pop();
  return dir ? `${dir} · ${file}` : file;
}

/** "off track: 1.2 m past the left edge" — the reason, with the kind in front when it does not say it. */
export function endText(e: Episode): string {
  const r = e.reason.replace(/^driver: /, '');
  if (!r) return e.end_label;
  return r.toLowerCase().startsWith(e.end_label) ? r : `${e.end_label}: ${r}`;
}

export function episodeRow(e: Episode, now = new Date()): { when: string; model: string; end: string; dist: string; lap: string; len: string } {
  return {
    when: fmtWhen(e.started_ms, now),
    model: modelLabel(e.model),
    end: endText(e),
    dist: e.engaged ? fmtDist(e.distance_m) : 'did not drive',
    lap: e.lap_ms ? `${fmtLap(e.lap_ms)}${e.lap_valid === false ? ' (invalid)' : ''}` : '–',
    len: fmtSecs(e.ended_ms - e.started_ms),
  };
}

/** Totals for the card's line. */
export function summary(eps: Episode[]): { episodes: number; drove: number; best_m: number | null; laps: number; best_lap: number | null } {
  const drove = eps.filter((e) => e.engaged);
  const dists = drove.map((e) => e.distance_m).filter((d): d is number => d != null);
  const laps = eps.map((e) => e.lap_ms).filter((l): l is number => l != null && l > 0);
  return {
    episodes: eps.length,
    drove: drove.length,
    best_m: dists.length ? Math.max(...dists) : null,
    laps: eps.reduce((a, e) => a + lapsOf(e), 0),
    best_lap: laps.length ? Math.min(...laps) : null,
  };
}

export function summaryLine(eps: Episode[]): string {
  if (!eps.length) return 'No episodes yet.';
  const s = summary(eps);
  const parts = [`${s.episodes} episode${s.episodes === 1 ? '' : 's'}`, `${s.drove} drove`];
  if (s.best_m != null) parts.push(`furthest ${fmtDist(s.best_m)}`);
  parts.push(s.laps ? `${s.laps} lap${s.laps === 1 ? '' : 's'}, best ${fmtLap(s.best_lap)}` : 'no lap yet');
  return parts.join(' · ');
}

export function stateLine(v: NightView, s: NightSettings): { text: string; tone: 'off' | 'wait' | 'on' | 'warn' } {
  if (!s.enabled) return { text: 'Off', tone: 'off' };
  if (v.state === 'off') return { text: 'On · not started yet', tone: 'wait' };
  const head = { off: 'Off', waiting: 'Waiting', starting: 'Starting', driving: 'Driving', recovering: 'Recovering', stopping: 'Stopping', learning: 'Learning' }[v.state] ?? v.state;
  const tone = v.state === 'driving' || v.state === 'starting' || v.state === 'learning' ? 'on' : v.state === 'recovering' || v.state === 'stopping' ? 'warn' : 'wait';
  return { text: v.doing ? `${head} · ${v.doing}` : head, tone };
}

/** "Last night: never started — …", with the date when it was not last night. */
export function lastNightLine(l: LastNight | null, now = new Date()): string {
  if (!l) return '';
  const ageH = (now.getTime() - l.ended_ms) / 3_600_000;
  const head = ageH < 24 ? 'Last night' : `Night of ${new Date(l.night_ms).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}`;
  return `${head}: ${l.text}`;
}

/** Laps completed in an episode: the count, or one when only a lap time is known (older rows). */
export function lapsOf(e: Episode): number {
  return e.laps ?? (e.lap_ms != null && e.lap_ms > 0 ? 1 : 0);
}

// ---------------------------------------------------------------- milestones

/** Every milestone, in the order the card lists them. */
export const MILESTONES: { kind: MilestoneKind; label: string; short: string }[] = [
  { kind: 'dist_500', label: 'First 500 m', short: '500 m' },
  { kind: 'dist_1k', label: 'First 1 km', short: '1 km' },
  { kind: 'half_lap', label: 'First half lap', short: '½ lap' },
  { kind: 'first_lap', label: 'First full lap', short: 'lap' },
  { kind: 'laps_10', label: '10 laps', short: '10 laps' },
  { kind: 'row_10', label: '10 laps in a row', short: '10 in a row' },
  { kind: 'pb_5', label: 'Within 5% of your PB', short: 'PB +5%' },
  { kind: 'pb_1', label: 'Within 1% of your PB', short: 'PB +1%' },
  { kind: 'pb_beat', label: 'Faster than your PB', short: 'PB!' },
];

/** The card's list: every milestone, reached (with when and which generation) or not yet. */
export function milestoneRows(miles: Milestone[], now = new Date()): { kind: MilestoneKind; label: string; done: boolean; detail: string }[] {
  return MILESTONES.map((k) => {
    const m = miles.find((x) => x.kind === k.kind);
    if (!m) return { kind: k.kind, label: k.label, done: false, detail: 'not yet' };
    const what = m.kind.startsWith('pb_') ? fmtLap(m.value) : m.kind.startsWith('dist_') || m.kind === 'half_lap' ? fmtDist(m.value) : m.kind === 'first_lap' ? '' : `${Math.round(m.value)} laps`;
    return { kind: k.kind, label: k.label, done: true, detail: [what, fmtWhen(m.at_ms, now), m.gen == null ? '' : `gen ${m.gen}`].filter(Boolean).join(' · ') };
  });
}

/** Chart markers: the episodes (1-based, as on the chart) where milestones were reached, with their short names. */
export function milestoneMarks(eps: Episode[], miles: Milestone[]): { x: number; y: number; label: string; text: string }[] {
  const at = new Map(eps.map((e, i) => [e.id, i] as const));
  const byEp = new Map<number, Milestone[]>();
  for (const m of miles) {
    if (!at.has(m.episode_id)) continue;
    byEp.set(m.episode_id, [...(byEp.get(m.episode_id) ?? []), m]);
  }
  const order = (k: MilestoneKind) => MILESTONES.findIndex((x) => x.kind === k);
  return [...byEp.entries()]
    .map(([id, ms]) => {
      const i = at.get(id)!;
      const e = eps[i];
      ms.sort((a, b) => order(a.kind) - order(b.kind));
      return {
        x: i + 1,
        y: e.engaged ? e.distance_m ?? 0 : 0,
        label: ms.map((m) => MILESTONES[order(m.kind)]?.short ?? m.label).join(', '),
        text: ms.map((m) => m.text).join('\n'),
      };
    })
    .sort((a, b) => a.x - b.x);
}

// ---------------------------------------------------------------- generations (phase 2)

const GEN_COLORS = ['--a', '--b', '--gain', '--purple', '--pb', '--loss', '--link', '--warn'];

/** The colour variable of generation `n` (the chart's and the tables'). */
export function genColor(n: number | null | undefined): string {
  return n == null ? '--muted' : GEN_COLORS[n % GEN_COLORS.length];
}

export const GEN_LABEL: Record<GenStatus, string> = {
  base: 'base', training: 'training', trial: 'on trial', promoted: 'promoted', rejected: 'lost in the game', no_candidate: 'no candidate', failed: 'failed',
};

/** "Gen 2 drives · gen 3 on trial: 1/5 · learns again in 4 episodes". */
export function genLine(g: GenView | null | undefined): string {
  if (!g) return '';
  const parts = [`Gen ${g.champion} drives`];
  if (g.training != null) parts.push(`learning gen ${g.training}`);
  if (g.trial) parts.push(`gen ${g.trial[0]} on trial: ${g.trial[1]}/${g.trial[2]}`);
  else if (g.learn_in != null && g.training == null) parts.push(g.learn_in === 0 ? 'learns after this episode' : `learns again in ${g.learn_in} episode${g.learn_in === 1 ? '' : 's'}`);
  if (g.cannot_learn) parts.push(`no learning: ${g.cannot_learn}`);
  return parts.join(' · ');
}

const mean = (r: GenResult[]) => (r.length ? r.reduce((a, x) => a + x.distance_m, 0) / r.length : null);

/** A generation's A/B: "70 m → 355 m (2 episodes)". */
export function abText(g: Gen): string {
  if (!g.ab_champion.length) return '–';
  const a = mean(g.ab_champion);
  const b = mean(g.ab_self);
  return `${fmtDist(a)} → ${g.ab_self.length ? fmtDist(b) : '…'} (${g.ab_self.length}/${g.ab_champion.length})`;
}

/** "seed 12345 · ×1.0 · 47 km/h" — how one attempt varied. */
export function variationText(e: Episode): string {
  if (e.gen == null) return '–';
  const bits: string[] = [];
  if (e.temp && e.seed != null) bits.push(`seed ${e.seed}`, `×${e.temp.toFixed(1)}`);
  if (e.handover_kmh != null) bits.push(`${Math.round(e.handover_kmh)} km/h`);
  return bits.length ? bits.join(' · ') : 'none';
}

/** Chart data by generation: one series per generation (and "no gen" for phase-1 episodes). */
export function chartByGen(eps: Episode[]): { x: number[]; gens: (number | null)[]; ys: (number | null)[][] } {
  const gens = [...new Set(eps.map((e) => e.gen ?? null))].sort((a, b) => (a ?? -1) - (b ?? -1));
  const x = eps.map((_, i) => i + 1);
  const ys = gens.map((g) => eps.map((e) => ((e.gen ?? null) === g ? (e.engaged ? e.distance_m ?? 0 : 0) : null)));
  return { x, gens, ys };
}

// ---------------------------------------------------------------- the Setup card

/** Night training settings and state (real-car driving only). */
export function mlnightCard(): { el: HTMLElement; stop(): void } {
  const enabled = el('input') as HTMLInputElement;
  enabled.type = 'checkbox';
  const start = el('input', 'mln-time') as HTMLInputElement;
  start.type = 'time';
  const end = el('input', 'mln-time') as HTMLInputElement;
  end.type = 'time';
  const giveUp = el('input', 'mln-num') as HTMLInputElement;
  giveUp.type = 'number';
  giveUp.min = '1';
  giveUp.max = '20';
  const model = el('select', 'mld-sel mln-model');
  const num = (min: number, max: number, step = 1) => {
    const i = el('input', 'mln-num') as HTMLInputElement;
    i.type = 'number';
    i.min = String(min);
    i.max = String(max);
    i.step = String(step);
    return i;
  };
  const explore = num(0, 3, 0.1);
  const learnEvery = num(0, 100);
  const abEps = num(1, 20);
  const learnMin = num(3, 60);
  const gpu = el('input', 'mln-num mln-gpu') as HTMLInputElement;
  const respawn = el('input') as HTMLInputElement;
  respawn.type = 'checkbox';
  const relaunchEvery = num(0, 1000);
  const genNow = el('div', 'mln-gen');
  const genList = el('div', 'mln-gens');
  const miles = el('div', 'mln-miles');
  const state = el('div', 'mln-state off');
  const prog = el('div', 'mln-prog');
  const stats = el('div', 'mln-stats muted');
  const last = el('div', 'mln-last');
  const stopBtn = el('button', 'btn danger', 'Stop for tonight');
  const err = el('div', 'mln-err');
  const note = el('p', 'mld-note muted mln-here');
  const card = el('div', 'mld-card mln-card',
    el('h2', 'mld-h', 'Night training'),
    el('p', 'mld-note muted', 'While nobody uses the PC, laptrace starts AC by itself, lets the RL driver drive, and after every off-track, missed launch or lost telemetry restarts the session and drives again. AC models only (Hotlap start).'),
    el('label', 'mln-on', enabled, ' Train at night'),
    el('div', 'mld-row mln-row',
      el('label', 'mln-lab', 'From ', start), el('label', 'mln-lab', 'to ', end),
      el('label', 'mln-lab', 'give up after ', giveUp, ' failed restarts')),
    el('div', 'mld-row mln-row', el('label', 'mln-lab', 'Model ', model)),
    el('div', 'mld-row mln-row',
      el('label', 'mln-lab', respawn, ' Restart in AC after an off (faster than relaunching it)'),
      el('label', 'mln-lab', 'relaunch AC anyway every ', relaunchEvery, ' restarts')),
    el('div', 'mld-row mln-row',
      el('label', 'mln-lab', 'Vary each attempt ×', explore),
      el('label', 'mln-lab', 'learn every ', learnEvery, ' episodes'),
      el('label', 'mln-lab', 'a new model drives ', abEps, ' to prove itself'),
      el('label', 'mln-lab', 'train ', learnMin, ' min on GPU ', gpu)),
    state, prog, genNow, stats, last, miles, genList,
    el('div', 'mld-row', stopBtn),
    el('p', 'mld-note muted', 'After an off, a spin or a missed launch it presses Restart session in AC through the pad (the right stick, in the laptrace RL controls) and drives again from the start. It relaunches AC when the car is not back within 15 s, when telemetry was lost, and every N restarts.'),
    el('p', 'mld-note muted', 'It starts only inside the hours, with no game running that it did not start. It switches AC to the laptrace RL controls itself and puts yours back when the night ends. Any wheel or pedal input, Stop, or the game losing focus ends the night and quits its AC.'),
    el('p', 'mld-note muted', 'Each attempt varies a little (steering and pedal noise, hand-over speed: ×0 = every attempt the same). Every N driven episodes it quits AC and learns: it corrects the simulated car with what the real one did, trains from the current model, and if that is faster in the simulator the new model drives the same attempts again. It takes over only if it gets further. Every generation is kept; Drive puts an earlier one back.'),
    note, err);

  let page: NightPage | null = null;
  let editing = false;
  let stopped = false;

  const render = () => {
    if (!page) return;
    const s = page.settings;
    if (!editing) {
      enabled.checked = s.enabled;
      start.value = s.start;
      end.value = s.end;
      giveUp.value = String(s.give_up_after);
      explore.value = String(s.explore ?? 1);
      learnEvery.value = String(s.learn_every ?? 10);
      abEps.value = String(s.ab_episodes ?? 5);
      learnMin.value = String(s.learn_minutes ?? 15);
      gpu.value = s.gpu ?? '3070';
      respawn.checked = s.respawn ?? true;
      relaunchEvery.value = String(s.relaunch_every ?? 20);
      const opts = [['', `Newest AC model${page.plan && !s.model ? ` (${modelLabel(page.plan)})` : ''}`], ...page.models];
      model.replaceChildren(...opts.map(([v, l]) => {
        const o = el('option', '', l);
        o.value = v;
        return o;
      }));
      model.value = s.model ?? '';
    }
    const st = stateLine(page.night, s);
    state.textContent = st.text;
    state.className = `mln-state ${st.tone}`;
    prog.replaceChildren(...progressBox(page.night.progress, s.start, s.end, (page.gens?.gens ?? []).filter((g) => g.n > 0).map((g) => g.created_ms)));
    const n = page.night;
    const bits: string[] = [];
    if (n.night_ms) bits.push(`tonight: ${n.episodes} episode${n.episodes === 1 ? '' : 's'}`);
    if (n.fails) bits.push(`${n.fails} failed restart${n.fails === 1 ? '' : 's'} in a row`);
    if (n.last_end) bits.push(`last: ${n.last_end}`);
    if (n.controls_switched) bits.push('AC controls: laptrace RL (yours come back when the night ends)');
    stats.textContent = bits.join(' · ');
    last.textContent = lastNightLine(page.last_night);
    last.className = `mln-last${page.last_night && page.last_night.started_ms == null ? ' warn' : ''}`;
    stopBtn.disabled = !s.enabled || (n.state === 'off' || (n.stopped_until_ms != null && n.state === 'waiting'));
    genNow.textContent = genLine(page.gens);
    renderGens(page.gens);
    renderMiles(page.milestones ?? []);
    note.textContent = page.runs_here ? '' : 'This server does not run the loop (only the main laptrace server on port 8420 does).';
    if (!page.plan) note.textContent = 'No AC model yet: train one first.';
  };

  const renderMiles = (ms: Milestone[]) => {
    miles.replaceChildren();
    if (!page?.plan) return;
    const now = new Date();
    miles.append(el('div', 'mln-miles-h', 'Milestones'), el('ul', 'mln-miles-list', ...milestoneRows(ms, now).map((r) =>
      el('li', `mln-mile${r.done ? ' done' : ''}`, el('span', 'mln-mile-mark', r.done ? '◆' : '◇'), el('span', 'mln-mile-l', r.label), el('span', 'mln-mile-d', r.detail)))));
  };

  const renderGens = (g: GenView | null | undefined) => {
    genList.replaceChildren();
    if (!g || g.gens.length < 2) return;
    const t = el('table', 'mlr-table mln-gen-table');
    t.append(el('tr', '', ...['Gen', 'From', 'Status', 'A/B distance', 'Why', ''].map((h) => el('th', '', h))));
    for (const x of [...g.gens].reverse()) {
      const dot = el('span', 'mln-dot');
      dot.style.setProperty('--c', `var(${genColor(x.n)})`);
      const btn = el('button', 'btn ghost mln-drive', 'Drive');
      btn.disabled = x.n === g.champion || !(x.status === 'base' || x.status === 'promoted');
      btn.title = x.n === g.champion ? 'It drives now' : btn.disabled ? 'Only the base or a promoted generation drives' : `Drive gen ${x.n} from the next episode on`;
      btn.addEventListener('click', async () => {
        const r = await send<NightPage>('/api/mlnight/champion', { gen: x.n });
        err.textContent = r.err ?? '';
        if (r.json) {
          page = r.json;
          render();
        }
      });
      t.append(el('tr', x.n === g.champion ? 'mln-champ' : '',
        el('td', 'mono', dot, ` ${x.n}${x.n === g.champion ? ' ★' : ''}`), el('td', 'mono', x.parent == null ? '–' : String(x.parent)),
        el('td', `mln-st ${x.status}`, GEN_LABEL[x.status] ?? x.status), el('td', 'mono', abText(x)), el('td', 'mln-why', x.why), el('td', '', btn)));
    }
    genList.append(t);
  };

  const load = async () => {
    const p = await getJson<NightPage>('/api/mlnight');
    if (stopped || !p) return;
    page = p;
    render();
  };

  const save = async () => {
    if (!page) return;
    const body: NightSettings = {
      enabled: enabled.checked,
      start: start.value || page.settings.start,
      end: end.value || page.settings.end,
      give_up_after: Number(giveUp.value) || page.settings.give_up_after,
      model: model.value || null,
      explore: explore.value === '' ? page.settings.explore : Number(explore.value),
      learn_every: learnEvery.value === '' ? page.settings.learn_every : Number(learnEvery.value),
      ab_episodes: Number(abEps.value) || page.settings.ab_episodes,
      learn_minutes: Number(learnMin.value) || page.settings.learn_minutes,
      gpu: gpu.value.trim() || page.settings.gpu,
      respawn: respawn.checked,
      relaunch_every: relaunchEvery.value === '' ? (page.settings.relaunch_every ?? 20) : Number(relaunchEvery.value),
    };
    const r = await send<NightPage>('/api/mlnight/settings', body, 'PUT');
    err.textContent = r.err ?? '';
    editing = false;
    if (r.json) {
      page = r.json;
      render();
    } else void load();
  };
  for (const i of [enabled, start, end, giveUp, model, explore, learnEvery, abEps, learnMin, gpu, respawn, relaunchEvery]) {
    i.addEventListener('focus', () => { editing = true; });
    i.addEventListener('change', () => void save());
  }
  stopBtn.addEventListener('click', async () => {
    const r = await send<NightPage>('/api/mlnight/stop');
    err.textContent = r.err ?? '';
    if (r.json) {
      page = r.json;
      render();
    }
  });

  void load();
  const t = setInterval(load, 3000);
  return {
    el: card,
    stop() {
      stopped = true;
      clearInterval(t);
    },
  };
}

// ---------------------------------------------------------------- the Runs tab

/** Episodes of the night loop: a distance-per-episode chart and a table. */
export function episodesCard(): { el: HTMLElement; stop(): void } {
  const line = el('div', 'mln-sum');
  const resets = el('div', 'mln-resets muted');
  const chartBox = el('div', 'mln-chart');
  const table = el('div', 'mln-table-wrap');
  const gensBox = el('div', 'mln-gens');
  const dl = el('a', 'mln-dl', 'Download data');
  dl.href = '/api/mlnight/export';
  dl.title = 'Every episode, generation, learning cycle and milestone, one JSON object per line';
  dl.setAttribute('download', '');
  const dlCsv = el('a', 'mln-dl', 'CSV');
  dlCsv.href = '/api/mlnight/export?format=csv';
  dlCsv.title = 'The same as one CSV file';
  dlCsv.setAttribute('download', '');
  const card = el('div', 'mld-card mln-card mln-episodes',
    el('div', 'mln-head', el('h2', 'mld-h', 'Night training episodes'), el('span', 'mln-dls', dl, ' · ', dlCsv)),
    el('p', 'mld-note muted', 'One row per episode: how far the policy drove before it ended, and why. Coloured by generation (★ = the A/B episodes of a new one, ◆ = a milestone). Nothing is deleted: Download data has every night.'),
    line, resets, chartBox, gensBox, table);
  let eps: Episode[] = [];
  let miles: Milestone[] = [];
  let gens: Gen[] = [];
  let key = '';
  let plot: uPlot | null = null;
  let stopped = false;

  const draw = () => {
    plot?.destroy();
    plot = null;
    chartBox.replaceChildren();
    if (eps.length < 1) return;
    const d = chartByGen(eps);
    const marks = milestoneMarks(eps, miles);
    const legend = el('div', 'mlrun-legend', el('span', 'mlrun-ct', 'Distance before the end, per episode'),
      ...d.gens.map((g) => {
        const k = el('span', 'mlrun-key', g == null ? 'before generations' : `gen ${g}`);
        k.style.setProperty('--c', `var(${genColor(g)})`);
        return k;
      }),
      ...(marks.length ? [el('span', 'mln-key-mile', '◆ milestone')] : []));
    const host = el('div', '');
    chartBox.append(legend, host);
    const css = getComputedStyle(document.documentElement);
    const c = (v: string, f: string) => css.getPropertyValue(v).trim() || f;
    const pts = (color: string) => ({ show: true, size: 8, fill: color, stroke: color });
    plot = new uPlot({
      width: Math.max(320, chartBox.clientWidth || 760),
      height: 200,
      legend: { show: false },
      scales: { x: { time: false, range: [0.5, Math.max(2, d.x.length) + 0.5] }, y: { range: (_u, _min, max) => [0, Math.max(100, max * 1.1)] } },
      axes: [
        { stroke: c('--muted', '#8b93a3'), grid: { stroke: c('--line', '#232a35') }, label: 'episode', labelSize: 18, size: 36, incrs: [1, 2, 5, 10, 20, 50, 100] },
        { stroke: c('--muted', '#8b93a3'), grid: { stroke: c('--line', '#232a35') }, size: 64, values: (_u, v) => v.map((m) => (m >= 1000 ? `${+(m / 1000).toFixed(1)} km` : `${Math.round(m)} m`)) },
      ],
      series: [
        {},
        ...d.gens.map((g) => ({ label: g == null ? '–' : `gen ${g}`, stroke: 'transparent', points: pts(c(genColor(g), '#8b93a3')), paths: () => null })),
      ],
      hooks: {
        // Milestones: a diamond over the episode and its short name.
        draw: [(u: uPlot) => {
          if (!marks.length) return;
          const ctx = u.ctx;
          const ink = c('--pb', '#f5c542');
          const px = devicePixelRatio || 1;
          ctx.save();
          ctx.font = `${11 * px}px ${c('--font', 'system-ui')}`;
          ctx.textAlign = 'center';
          marks.forEach((m, i) => {
            const x = u.valToPos(m.x, 'x', true);
            const y = u.valToPos(m.y, 'y', true);
            const r = 6 * px;
            ctx.strokeStyle = ink;
            ctx.lineWidth = 2 * px;
            ctx.beginPath();
            ctx.moveTo(x, y - r - 2 * px); ctx.lineTo(x + r, y - 2 * px); ctx.lineTo(x, y + r - 2 * px); ctx.lineTo(x - r, y - 2 * px); ctx.closePath();
            ctx.stroke();
            ctx.fillStyle = ink;
            // Neighbours' names alternate in height so they do not run into each other.
            const lift = i % 2 ? 14 * px : 0;
            ctx.fillText(m.label, x, Math.max(12 * px, y - r - 6 * px - lift));
          });
          ctx.restore();
        }],
      },
    }, [d.x, ...d.ys] as uPlot.AlignedData, host);
  };

  const render = () => {
    line.textContent = summaryLine(eps);
    resets.textContent = resetLine(eps);
    table.replaceChildren();
    if (!eps.length) {
      table.append(el('p', 'muted mlrun-small', 'Turn on Night training (Setup tab): each episode shows here.'));
    } else {
      const t = el('table', 'mlr-table mln-table');
      t.append(el('tr', '', ...['#', 'Started', 'Gen', 'Model', 'Variation', 'Back on track', 'Length', 'Distance', 'Laps', 'Best lap', 'Ended'].map((h) => el('th', '', h))));
      const now = new Date();
      const mileOf = new Map<number, Milestone[]>();
      for (const m of miles) mileOf.set(m.episode_id, [...(mileOf.get(m.episode_id) ?? []), m]);
      eps.map((e, i) => [e, i] as const).reverse().slice(0, 100).forEach(([e, i]) => {
        const r = episodeRow(e, now);
        const dot = el('span', 'mln-dot');
        dot.style.setProperty('--c', `var(${genColor(e.gen)})`);
        const ms = mileOf.get(e.id);
        const end = el('td', 'mln-end', r.end);
        if (ms) {
          const tag = el('span', 'mln-mile-tag', `◆ ${ms.map((m) => m.label).join(', ')}`);
          tag.title = ms.map((m) => m.text).join('\n');
          end.append(tag);
        }
        t.append(el('tr', `mln-row ${endTone(e.end)}${ms ? ' mile' : ''}`,
          el('td', 'mono', String(i + 1)), el('td', 'mono', r.when), el('td', 'mono', dot, e.gen == null ? '' : ` ${e.gen}${e.trial ? ' ★' : ''}`),
          el('td', 'mln-model-cell', r.model), el('td', 'mono mln-var', variationText(e)), el('td', `mln-reset ${e.reset ?? ''}`, resetText(e)), el('td', 'mono', r.len),
          el('td', 'mono', r.dist), el('td', 'mono', e.engaged ? String(lapsOf(e)) : '–'), el('td', 'mono', r.lap), end));
      });
      table.append(t);
    }
    gensBox.replaceChildren();
    if (gens.length > 1) {
      const t = el('table', 'mlr-table mln-gen-table');
      t.append(el('tr', '', ...['Gen', 'From', 'Status', 'A/B distance', 'Why'].map((h) => el('th', '', h))));
      for (const x of [...gens].reverse()) {
        const dot = el('span', 'mln-dot');
        dot.style.setProperty('--c', `var(${genColor(x.n)})`);
        t.append(el('tr', '', el('td', 'mono', dot, ` ${x.n}`), el('td', 'mono', x.parent == null ? '–' : String(x.parent)),
          el('td', `mln-st ${x.status}`, GEN_LABEL[x.status] ?? x.status), el('td', 'mono', abText(x)), el('td', 'mln-why', x.why)));
      }
      gensBox.append(t);
    }
    draw();
  };

  const load = async () => {
    const r = await getJson<{ episodes: Episode[]; gens?: Gen[]; milestones?: Milestone[] }>('/api/mlnight/episodes');
    if (stopped || !r) return;
    const k = JSON.stringify([r.episodes.map((e) => [e.id, e.ended_ms]), (r.gens ?? []).map((g) => [g.n, g.status, g.ab_self.length]), (r.milestones ?? []).map((m) => m.id)]);
    if (k === key) return;
    key = k;
    eps = r.episodes;
    gens = r.gens ?? [];
    miles = r.milestones ?? [];
    render();
  };
  void load();
  const t = setInterval(load, 10_000);
  return {
    el: card,
    stop() {
      stopped = true;
      clearInterval(t);
      plot?.destroy();
    },
  };
}
