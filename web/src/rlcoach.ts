// Tips from the RL driver (#208): per corner, what the RL ghost does differently
// from your best lap where it is quicker, ranked by the time it gains there.
// Measured by the server (crates/server/src/rlcoach.rs); coach mode says the top
// one before its corner and checks the next pass. Shown on the compare page.

import './rlcoach.css';

export interface RlItem {
  measure: 'brake' | 'min_speed' | 'wide' | 'throttle' | 'exit';
  score: number;
  text: string;
  base: number;
  target: number;
}

export interface RlTip {
  n: number;
  dir: string;
  apex_m: number;
  from_m: number;
  to_m: number;
  gain_s: number;
  best_lap_id: number | null;
  best_gain_s: number | null;
  items: RlItem[];
  text: string;
  speech: string;
}

export interface RlReport {
  ghost_id: number;
  ghost_ms: number;
  pb_id: number;
  pb_ms: number;
  tips: RlTip[];
  off_track: number[];
  edges_approx: boolean;
  edges_known: boolean;
}

export interface RlLogged {
  at_ms: number;
  kind: 'call' | 'result';
  text: string;
}

export interface RlView {
  report: RlReport | null;
  live_on: boolean;
  live: boolean;
  said: RlLogged[];
}

export interface Combo {
  game: string;
  track: string;
  layout: string;
  car: string;
}

export async function rlTips(c: Combo): Promise<RlView | null> {
  const q = new URLSearchParams({ game: c.game, track: c.track, layout: c.layout, car: c.car });
  const r = await fetch(`/api/rlcoach?${q}`);
  return r.ok ? ((await r.json()) as RlView) : null;
}

export async function setLive(on: boolean): Promise<boolean> {
  const r = await fetch('/api/rlcoach', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ on }) });
  return r.ok;
}

/** "0.32 s" */
export function gainText(s: number): string {
  return `${s.toFixed(2)} s`;
}

/** What your quickest pass through the corner says against the ghost. */
export function bestText(t: Pick<RlTip, 'best_gain_s' | 'best_lap_id' | 'gain_s'>, lapName: (id: number) => string): string | null {
  if (t.best_gain_s == null || t.best_lap_id == null) return null;
  if (t.best_gain_s <= 0) return `You have been as quick here: ${lapName(t.best_lap_id)}`;
  if (t.gain_s - t.best_gain_s < 0.02) return null; // the PB lap is your best pass here
  return `Your best pass (${lapName(t.best_lap_id)}) is ${gainText(t.best_gain_s)} off it`;
}

/** Total of the tips' gains: what the ghost finds in the corners with a tip. */
export function totalGain(r: RlReport): number {
  return r.tips.reduce((s, t) => s + t.gain_s, 0);
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const fmt = (ms: number) => {
  const m = Math.floor(ms / 60000);
  const s = ((ms % 60000) / 1000).toFixed(3).padStart(6, '0');
  return `${m}:${s}`;
};

/**
 * The compare page's RL tips for lap B's car and track. Empty (hidden) when
 * there is no RL ghost for them. `zoomTo` zooms the charts to a corner (metres).
 */
export function rlTipsPanel(o: { combo: Combo; lapName: (id: number) => string; zoomTo: (from: number, to: number) => void }): HTMLElement {
  const section = el('section', { class: 'setup rlcoach' });
  void rlTips(o.combo)
    .catch(() => null)
    .then((v) => {
      if (!v?.report) return;
      const r = v.report;
      const toggle = el('input', { type: 'checkbox' }) as HTMLInputElement;
      toggle.checked = v.live_on;
      toggle.onchange = () => void setLive(toggle.checked).then((ok) => { if (!ok) toggle.checked = !toggle.checked; });
      section.append(
        el('div', { class: 'rl-head' },
          el('h3', {}, 'RL driver tips'),
          el('span', { class: 'muted' }, `RL ghost ${fmt(r.ghost_ms)} · your best ${fmt(r.pb_ms)}`),
          el('a', { href: `#/compare/${r.ghost_id}/${r.pb_id}` }, 'Compare ghost with your best →'),
          el('label', { class: 'rl-live' }, toggle, ' Coach mode says these'),
        ),
      );
      if (r.tips.length === 0) {
        section.append(el('p', { class: 'muted' }, 'The ghost is not quicker than your best in any corner it keeps on the track.'));
      } else {
        section.append(el('p', { class: 'muted hint' }, `Where the ghost is quicker than your best lap, biggest gain first: ${gainText(totalGain(r))} in all. Click a corner to zoom the charts to it.`));
        const list = el('ol', { class: 'rl-tips' });
        for (const t of r.tips) {
          const best = bestText(t, o.lapName);
          const li = el('li', { class: 'rl-tip', title: 'Zoom the charts to this corner' },
            el('span', { class: 'rl-gain' }, `−${gainText(t.gain_s)}`),
            el('span', { class: 'rl-text' }, t.text),
            ...(t.items.length > 2 ? [el('span', { class: 'muted rl-more' }, `also: ${t.items.slice(2).map((i) => i.text).join(', ')}`)] : []),
            ...(best ? [el('span', { class: 'muted rl-best' }, best)] : []),
          );
          li.onclick = () => o.zoomTo(t.from_m, t.to_m);
          list.append(li);
        }
        section.append(list);
      }
      const notes: string[] = [];
      if (r.off_track.length) notes.push(`No tips from ${r.off_track.map((n) => `T${n}`).join(', ')}: the ghost runs past the track edges there.`);
      if (!r.edges_known) notes.push('Track edges unknown: corners were not checked for the ghost running wide.');
      else if (r.edges_approx) notes.push('Edges checked against the road you have driven (this game gives no edges).');
      if (notes.length) section.append(el('p', { class: 'muted hint' }, notes.join(' ')));
      if (v.live && v.said.length) {
        section.append(el('div', { class: 'chart-title' }, 'Said this session'),
          el('ul', { class: 'rl-said' }, ...v.said.slice(0, 8).map((s) => el('li', { class: s.kind }, s.text))));
      }
    });
  return section;
}
