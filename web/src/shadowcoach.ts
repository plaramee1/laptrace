// Coach mode speaks the RL shadow's tips (#246, crates/server/src/shadowcoach.rs):
//   GET /api/shadowcoach        on/off, the tips for the car/track being driven, what was said
//   PUT /api/shadowcoach {on}   the switch
// Shown on the RL shadow page (rlshadow.ts).

import './shadowcoach.css';

export interface ShadowCoachView {
  on: boolean;
  plan: { combo: string; run: string | null; laps: number; tips: { n: number; text: string }[]; note: string | null } | null;
  said: { at_ms: number; kind: 'call' | 'result'; text: string }[];
}

/** "bmw_m3 at ks_nurburgring (gp)" from the server's "game|track|layout|car". */
export function comboText(combo: string): string {
  const [, track = '', layout = '', car = ''] = combo.split('|');
  return `${car} at ${track}${layout ? ` (${layout})` : ''}`;
}

/** The line under the switch: which run the tips come from, or why there are none. */
export function planText(v: ShadowCoachView): string {
  const p = v.plan;
  if (!p) return 'Tips load with the first lap of a session.';
  const from = p.run ? `From shadow run ${p.run} (${p.laps} laps) for ${comboText(p.combo)}.` : `${comboText(p.combo)}:`;
  if (p.note) return `${from} ${p.note}`;
  return `${from} Biggest difference first, one tip at a time.`;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

async function load(): Promise<ShadowCoachView | null> {
  const r = await fetch('/api/shadowcoach').catch(() => null);
  return r && r.ok ? ((await r.json()) as ShadowCoachView) : null;
}

/** The switch, the tips coach mode works through, and what it said. Refreshes itself while on the page. */
export function shadowCoachCard(): HTMLElement {
  const toggle = el('input', { type: 'checkbox' }) as HTMLInputElement;
  const line = el('p', { class: 'muted sc-line' });
  const tips = el('ol', { class: 'sc-tips' });
  const said = el('ul', { class: 'sc-said' });
  const card = el('section', { class: 'setup shadowcoach' },
    el('div', { class: 'sc-head' }, el('h3', {}, 'Coach mode'), el('label', { class: 'sc-live' }, toggle, ' Says the shadow\'s tips before each corner')),
    line, tips, said);
  toggle.onchange = async () => {
    const r = await fetch('/api/shadowcoach', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ on: toggle.checked }) }).catch(() => null);
    if (!r?.ok) toggle.checked = !toggle.checked;
  };
  const refresh = async () => {
    const v = await load();
    if (!v) return;
    toggle.checked = v.on;
    line.textContent = planText(v);
    tips.replaceChildren(...(v.plan?.tips ?? []).map((t) => el('li', {}, t.text)));
    said.replaceChildren(...v.said.slice(0, 6).map((s) => el('li', { class: s.kind }, s.text)));
  };
  void refresh();
  const timer = window.setInterval(() => (card.isConnected ? void refresh() : window.clearInterval(timer)), 5000);
  return card;
}
