// Simulated lap (#97): a minimum-time lap computed from what this car has
// shown it can do (lateral grip, braking and acceleration by speed, learned
// from every valid lap), run along the track's AI line or the best lap's path,
// whichever is faster. Corners are the track's shared list (corners.ts).
// Shown as lap A on the compare page (#/compare/sim/<lapId>), with the share of
// grip lap B used in each corner, and as a stat on the session page.

import './simlap.css';
import { fmtDelta, fmtLap, type Lap, type LapSamples } from './api';
import type { TrackCorner } from './cornernames';
import { nameOf } from './corners';

export interface CornerGrip {
  /** Turn number from the track's shared list. */
  n: number;
  pos: number;
  /** Slowest speed through the corner: the sim's, and lap B's. */
  sim_kmh: number;
  lap_kmh: number;
  /** Fraction of the car's lateral grip the lap reached around the apex. */
  grip_use: number;
}

export interface SimSummary {
  lap_ms: number;
  line: 'ai' | 'lap';
  laps_used: number;
  pb_ms: number | null;
  this_lap_ms: number;
  corners: CornerGrip[];
}

/** Id of the simulated lap when it stands in as lap A (the ideal lap is -1). */
export const SIM_ID = -2;

export const simSummary = (id: number) => getJson<SimSummary>(`/api/laps/${id}/sim`);
export const simSamples = (id: number) => getJson<LapSamples>(`/api/laps/${id}/sim/samples`);

async function getJson<T>(url: string): Promise<T> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${r.status} ${url}`);
  return r.json() as Promise<T>;
}

export const SIM_LIMITS = 'Not modelled: tyres, kerbs, balance, gear-shift time, and the tightest hairpins (the path is smoothed over a few metres, so they read a little wider).';

/** "82%", or "at the limit" from 98%. */
export function gripText(u: number): string {
  return u >= 0.98 ? 'at the limit' : `${Math.round(u * 100)}%`;
}

/** What the coach can say about one corner. */
export function gripLine(c: CornerGrip, name?: string): string {
  const t = name ?? `Turn ${c.n}`;
  return c.grip_use >= 0.98 ? `${t}: you use all the grip` : `${t}: you use ${Math.round(c.grip_use * 100)}% of the grip`;
}

/** Corners where lap B was faster than the sim (by more than rounding). */
export function slowerSim(corners: CornerGrip[]): CornerGrip[] {
  return corners.filter((c) => c.lap_kmh - c.sim_kmh >= 1);
}

/** Why the sim can be slower than lap B somewhere, or null when it never is. */
export function slowerNote(sim: SimSummary): string | null {
  const slow = slowerSim(sim.corners);
  if (!slow.length) return null;
  const which = slow.map((c) => `T${c.n}`).join(', ');
  return sim.line === 'ai'
    ? `${which}: the sim is slower than lap B here because it drives the game's AI line, which is tighter than yours there.`
    : `${which}: lap B went faster here than the car's limits from your valid laps, and than your best lap (invalid laps do not count).`;
}

/** More than this much faster than the PB, the sim is flagged as unreliable. */
export const SIM_SUSPECT = 0.05;

/** A warning when the sim is implausibly far under the PB, else null. */
export function simWarning(sim: SimSummary): string | null {
  if (sim.pb_ms == null || sim.pb_ms <= 0) return null;
  const gap = (sim.pb_ms - sim.lap_ms) / sim.pb_ms;
  if (gap <= SIM_SUSPECT) return null;
  return `The sim is ${(gap * 100).toFixed(1)}% faster than your best lap: probably too optimistic. With ${sim.laps_used} valid lap${sim.laps_used === 1 ? '' : 's'} the car's limits are not well known yet; treat it as a rough target.`;
}

/** Lap A as the compare page shows it: lap B's car and track, the simulated time. */
export function simLap(b: Lap, sim: SimSummary): Lap {
  return { ...b, id: SIM_ID, lap_number: 0, lap_ms: sim.lap_ms, sector_ms: [], valid: true, kind: 'timed', invalid_reason: null, personal_best: false, has_setup: false, source: 'player', tag: null };
}

export function lineText(sim: SimSummary): string {
  return `${sim.line === 'ai' ? 'on the AI line' : 'on your best lap\'s line'}, from ${sim.laps_used} valid lap${sim.laps_used === 1 ? '' : 's'}`;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

function stat(label: string, value: string, sub: string): HTMLElement {
  return el('div', { class: 'stat' }, el('div', { class: 'lbl' }, label), el('div', { class: 'v' }, value), el('div', { class: 'muted sub' }, sub));
}

/** Compare page, when lap A is the simulated lap: times and lap B's grip use per corner. */
export function simSection(sim: SimSummary, b: Lap, idealMs: number | null, len: number, zoomTo: (from: number, to: number) => void, corners: TrackCorner[] = []): HTMLElement {
  const box = el('section', { class: 'simlap' }, el('h3', {}, 'Simulated lap'));
  box.append(
    el('div', { class: 'sim-row' },
      stat('Sim lap', fmtLap(sim.lap_ms), lineText(sim)),
      stat('Personal best', sim.pb_ms != null ? fmtLap(sim.pb_ms) : '–', sim.pb_ms != null ? `${fmtDelta(sim.pb_ms - sim.lap_ms)} s vs sim` : ''),
      stat('Ideal lap', idealMs != null ? fmtLap(idealMs) : '–', idealMs != null ? `${fmtDelta(idealMs - sim.lap_ms)} s vs sim` : ''),
      stat('This lap (B) vs sim', fmtDelta(b.lap_ms - sim.lap_ms), `lap #${b.lap_number}`),
    ),
  );
  const warn = simWarning(sim);
  if (warn) box.append(el('p', { class: 'sim-warn' }, warn));
  if (sim.corners.length) {
    const table = el('table', { class: 'sim-grip' });
    table.append(el('tr', {}, ...['Corner', 'Grip used', 'Lap B', 'Sim'].map((h) => el('th', {}, h))));
    for (const c of sim.corners) {
      const u = Math.min(1, c.grip_use);
      const bar = el('div', { class: 'sim-bar' }, el('div', { class: 'sim-fill' + (c.grip_use >= 0.98 ? ' full' : ''), style: `width:${(u * 100).toFixed(0)}%` }));
      const name = nameOf(corners, c.n);
      const slower = c.lap_kmh - c.sim_kmh >= 1;
      const row = el('tr', { title: gripLine(c, name), ...(slower ? { class: 'sim-slower' } : {}) },
        el('td', {}, `T${c.n}`, el('span', { class: 'muted' }, `${name ? ` ${name} ·` : ''} ${(c.pos * len / 1000).toFixed(2)} km`)),
        el('td', {}, bar, el('span', { class: 'sim-pct' }, gripText(c.grip_use))),
        el('td', { class: 'num' }, `${Math.round(c.lap_kmh)} km/h`),
        el('td', { class: 'num muted' }, `${Math.round(c.sim_kmh)} km/h`));
      row.onclick = () => zoomTo(Math.max(0, c.pos * len - 150), Math.min(len, c.pos * len + 150));
      table.append(row);
    }
    box.append(el('div', { class: 'muted hint' }, 'Grip used: how much of the car\'s cornering grip lap B reached at each apex. Speeds: the slowest point of the corner; click a corner to zoom the charts there. Turn numbers match the corner cards below.'), table);
    const note = slowerNote(sim);
    if (note) box.append(el('p', { class: 'muted hint sim-note' }, note));
  }
  box.append(el('p', { class: 'muted hint' }, `A minimum-time lap from what this car has done: at each speed, the cornering grip, braking and acceleration your valid laps held for half a second or more (the top 5% is left out as bumps, kerbs and slides), with grip shared between cornering and braking or accelerating as your laps have shared it. On your best lap's line it is never slower than that lap anywhere. ${SIM_LIMITS}`));
  return box;
}

/** Session page stat: the simulated lap time for the session's best lap, filled in when it arrives. */
export function simStat(bestLapId: number | null, bestMs: number | null): HTMLElement {
  const v = el('div', { class: 'big' }, '…');
  const sub = el('div', { class: 'muted hint' }, '');
  const box = el('div', { class: 'stat' }, el('div', { class: 'muted' }, 'Sim lap'), v, sub);
  if (bestLapId == null) {
    v.textContent = '—';
    return box;
  }
  simSummary(bestLapId)
    .then((s) => {
      v.replaceChildren(el('a', { href: `#/compare/sim/${bestLapId}`, title: `Your best lap against the simulated lap. ${SIM_LIMITS}` }, fmtLap(s.lap_ms)));
      sub.textContent = bestMs != null ? `best is ${fmtDelta(bestMs - s.lap_ms)} s off` : '';
      const warn = simWarning(s);
      if (warn) {
        sub.textContent += ' · may be optimistic';
        sub.title = warn;
      }
    })
    .catch(() => { v.textContent = '—'; });
  return box;
}
