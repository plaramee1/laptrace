// Race tools for the pit wall and the phone dash (#14): the gain/lose arrow on
// the track relative, the ideal lap next to the predicted one, and the fuel
// laps-left / litres-to-add line. The numbers come from the server (gaptrend.rs,
// /api/strategy); this file only words them.

import './racetools.css';
import { fmtLap } from './api';
import type { StrategyStatus } from './strategy';

export interface Neighbour { index: number; gap_s: number; gain_per_lap_s: number | null; span_s: number }
export interface GapTrend { ahead: Neighbour | null; behind: Neighbour | null; session_ideal_ms: number | null }

/** Under this a gap is "holding": the trend is noise. */
const HOLD_S = 0.05;

/** Arrow, colour class and text for one neighbour; null when nobody is there. */
export function trendView(n: Neighbour | null | undefined): { arrow: string; cls: string; text: string } | null {
  if (!n) return null;
  const g = n.gain_per_lap_s;
  if (g == null) return { arrow: '…', cls: 'rt-wait', text: 'measuring' };
  if (Math.abs(g) < HOLD_S) return { arrow: '→', cls: 'rt-hold', text: 'holding' };
  const sign = g > 0 ? '+' : '−';
  return { arrow: g > 0 ? '▲' : '▼', cls: g > 0 ? 'rt-gain' : 'rt-lose', text: `${sign}${Math.abs(g).toFixed(2)} s/lap` };
}

/** The chip appended to a relative row, only if `n` is the car shown there. */
export function trendChip(n: Neighbour | null | undefined, shownIndex: number): string {
  if (!n || n.index !== shownIndex) return '';
  const v = trendView(n);
  return v ? `<span class="rt-chip ${v.cls}" title="gaining (▲) or losing (▼) on this car, per lap">${v.arrow} ${v.text}</span>` : '';
}

/** Session and all-time ideal lap. */
export function idealHtml(sessionMs: number | null | undefined, allTimeMs: number | null | undefined): string {
  const f = (v: number | null | undefined) => (v ? fmtLap(v) : '–');
  return `<span class="rt-ideal"><b>${f(sessionMs)}</b><small>ideal · session</small></span><span class="rt-ideal"><b>${f(allTimeMs)}</b><small>ideal · all time</small></span>`;
}

/** Laps of fuel left and litres to add at the next stop, from /api/strategy. */
export function fuelAddView(s: StrategyStatus | null): { laps: string; add: string; addCls: string; note: string } | null {
  const p = s?.plan;
  if (!p) return null;
  const laps = p.per_lap_l > 0 ? p.fuel_l / p.per_lap_l : null;
  const lapsTxt = laps == null ? '–' : laps.toFixed(1);
  if (p.finishes) return { laps: lapsTxt, add: 'no stop', addCls: 'rt-gain', note: `${p.spare_l.toFixed(1)} L spare` };
  const add = p.add_l != null ? `${p.add_l.toFixed(0)} L` : '–';
  const when = p.laps_to_box == null ? '' : p.laps_to_box <= 1 ? 'box this lap' : `box in ${p.laps_to_box} laps`;
  return { laps: lapsTxt, add, addCls: 'rt-add', note: when };
}

export function fuelAddHtml(s: StrategyStatus | null): string {
  const v = fuelAddView(s);
  if (!v) return `<div class="rt-fuel muted">${s?.why ?? '–'}</div>`;
  return `<div class="rt-fuel"><div><b>${v.laps}</b><small>laps of fuel</small></div><div><b class="${v.addCls}">${v.add}</b><small>to add${v.note ? ` · ${v.note}` : ''}</small></div></div>`;
}

/** Polls /api/strategy into `el` (fuel laps + litres to add); returns the cleanup. */
export function mountFuelAdd(el: HTMLElement, every = 2000): () => void {
  let stopped = false;
  const poll = async () => {
    try {
      const s = (await (await fetch('/api/strategy')).json()) as StrategyStatus;
      if (!stopped) el.innerHTML = fuelAddHtml(s);
    } catch { /* server restarting */ }
  };
  void poll();
  const timer = setInterval(poll, every);
  return () => { stopped = true; clearInterval(timer); };
}
