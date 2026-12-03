// Pit wall "Strategy" panel (#55): the server's stint plan (GET /api/strategy) —
// can the car finish on this fuel, and if not the lap to box on, the fuel to
// add and the stints. The fuel margin is the engineer's fuel_margin_laps setting.

import './strategy.css';

export interface Plan {
  per_lap_l: number; fuel_l: number; tank_l: number; laps_to_go: number; lap_ms: number | null;
  fuel_to_finish_l: number; finishes: boolean; spare_l: number; spare_laps: number;
  stops: number; stints: number[]; box_lap: number | null; laps_to_box: number | null; add_l: number | null; margin_laps: number;
}
export interface StrategyStatus { plan: Plan | null; measured: boolean; why: string | null }

const cell = (v: string, label: string, cls = '') => `<div><b class="${cls}">${v}</b><small>${label}</small></div>`;
const laps = (n: number) => `${n} ${n === 1 ? 'lap' : 'laps'}`;

/** The panel's body for one status. */
export function renderStrategy(s: StrategyStatus): string {
  const p = s.plan;
  if (!p) return `<div class="st-none muted">${s.why ?? '–'}</div>`;
  const src = `${p.per_lap_l.toFixed(2)} L/lap ${s.measured ? 'measured' : 'from the game'}`;
  if (p.finishes) {
    const tight = p.spare_laps < p.margin_laps;
    return `<div class="st-grid">
      ${cell('No stop', 'to the flag', tight ? 'yellow' : 'faster')}
      ${cell(`+${p.spare_l.toFixed(1)}`, 'litres spare', tight ? 'yellow' : '')}
      ${cell(p.spare_laps.toFixed(1), tight ? 'laps spare — tight' : 'laps spare')}
      ${cell(p.laps_to_go.toFixed(1), 'laps to go')}
    </div><div class="st-foot muted">${src}</div>`;
  }
  const now = p.laps_to_box != null && p.laps_to_box <= 1;
  const when = p.laps_to_box == null ? '' : now ? 'box this lap' : `in ${laps(p.laps_to_box)}`;
  return `<div class="st-grid${now ? ' st-now' : ''}">
    ${cell(p.box_lap != null ? `L${p.box_lap}` : '–', when, now ? 'st-box' : 'yellow')}
    ${cell(p.add_l != null ? `${p.add_l.toFixed(0)} L` : '–', 'to add')}
    ${cell(String(p.stops), p.stops === 1 ? 'stop' : 'stops')}
    ${cell(p.stints.join('·'), 'stint laps')}
  </div><div class="st-foot muted">${src} · short ${(-p.spare_l).toFixed(1)} L</div>`;
}

/** Polls the plan into `el`; returns the cleanup. */
export function mountStrategy(el: HTMLElement): () => void {
  el.innerHTML = `<div class="st-body"></div><label class="st-margin muted">margin <select>
    ${[0, 0.5, 1, 2, 3].map((m) => `<option value="${m}">${m} ${m === 1 ? 'lap' : 'laps'}</option>`).join('')}</select></label>`;
  const body = el.querySelector<HTMLElement>('.st-body')!;
  const sel = el.querySelector<HTMLSelectElement>('select')!;
  let stopped = false;
  const poll = async () => {
    try {
      const s = (await (await fetch('/api/strategy')).json()) as StrategyStatus;
      if (!stopped) body.innerHTML = renderStrategy(s);
    } catch { /* server restarting */ }
  };
  fetch('/api/engineer/settings').then((r) => r.json()).then((s: { fuel_margin_laps?: number }) => { sel.value = String(s.fuel_margin_laps ?? 1); }).catch(() => {});
  sel.addEventListener('change', async () => {
    const cur = await (await fetch('/api/engineer/settings')).json();
    await fetch('/api/engineer/settings', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ ...cur, fuel_margin_laps: Number(sel.value) }) });
    void poll();
  });
  void poll();
  const timer = setInterval(poll, 1000);
  return () => { stopped = true; clearInterval(timer); };
}
