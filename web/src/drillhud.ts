// Live drill HUD (#307 step 3): the drill being driven (picked on the Training
// page; server: crates/server/src/drillmode.rs) as a strip on the pit wall and
// the dashboard: its target, a dot per lap (pass / miss / to go) and the count,
// and the engineer's latest drill cue. Hidden when no drill is picked.

import './drillhud.css';

export interface LapScore { lap_id: number; score: number; pass: boolean; note: string }
export interface ActiveDrill {
  who: { game: string; track: string; layout: string; car: string };
  plan_id: number; key: string; run_id: number; started_ms: number;
  title: string; how: string; target: string;
  pass_laps: number; drill_laps: number; laps: number; passed: number; missed: number;
  scores: LapScore[]; here: boolean | null;
}
export interface Logged { at_ms: number; text: string; speech: string }
export interface DrillState { active: ActiveDrill | null; said: Logged[] }

export type Dot = 'pass' | 'miss' | 'todo';

export interface Hud { title: string; target: string; count: string; dots: Dot[]; elsewhere: boolean; cue: string }

/** What the strip shows; null when no drill is picked. The latest cue only when it is about this run. */
export function hud(s: DrillState): Hud | null {
  const a = s.active;
  if (!a) return null;
  const dots: Dot[] = a.scores.map((x) => (x.pass ? 'pass' : 'miss'));
  while (dots.length < a.drill_laps) dots.push('todo');
  const lap = a.laps < a.drill_laps ? ` · lap ${a.laps + 1} of ${a.drill_laps}` : '';
  const last = s.said[0];
  return {
    title: a.title,
    target: a.target,
    count: `${a.passed}/${a.pass_laps} passed · ${a.missed} missed${lap}`,
    dots: dots.slice(0, Math.max(a.drill_laps, dots.length)),
    elsewhere: a.here === false,
    cue: last && last.at_ms >= a.started_ms - 1000 ? last.text : '',
  };
}

function esc(s: string): string {
  return s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);
}

export function hudHtml(h: Hud, stop: boolean): string {
  return `<span class="dh-tag">Drill</span><span class="dh-title">${esc(h.title)}</span>`
    + `<span class="dh-target">${esc(h.target)}</span>`
    + `<span class="dh-dots">${h.dots.map((d) => `<i class="dh-dot ${d}"></i>`).join('')}</span>`
    + `<span class="dh-count">${esc(h.count)}</span>`
    + (h.elsewhere ? '<span class="dh-else">not the car/track being driven</span>' : '')
    + (stop ? '<button class="dh-stop" type="button" title="Stop the drill">Stop</button>' : '')
    + (h.cue ? `<div class="dh-cue">${esc(h.cue)}</div>` : '');
}

/** Poll the drill and draw the strip into `root` (after `after` when given). */
export function mountDrillHud(root: HTMLElement, where: 'pitwall' | 'dash', after?: Element | null): () => void {
  const box = document.createElement('div');
  box.className = `drill-hud dh-${where}`;
  box.hidden = true;
  if (after) after.after(box); else root.append(box);
  let last = '';
  let stopped = false;
  const tick = () => fetch('/api/training/drill').then((r) => (r.ok ? (r.json() as Promise<DrillState>) : null)).then((s) => {
    if (stopped || !s) return;
    const h = hud(s);
    const html = h ? hudHtml(h, where === 'pitwall') : '';
    box.hidden = !h;
    if (html !== last) { last = html; box.innerHTML = html; }
  }).catch(() => {});
  box.addEventListener('click', (e) => {
    if (!(e.target as HTMLElement).closest('.dh-stop')) return;
    void fetch('/api/training/drill', { method: 'DELETE' }).then(tick);
  });
  void tick();
  const t = window.setInterval(tick, 2000);
  return () => { stopped = true; window.clearInterval(t); box.remove(); };
}
