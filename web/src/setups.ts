// Setup lab (#19): the setups you used per car and track, how each went, and
// what changed from one to the next.

import './sessions.css';
import { fmtDelta, fmtLap, listSetups, pretty, type ComboSetups, type SetupGroup } from './api';
import { diffSetups, type SetupDiff } from './setup';
import { balanceHints } from './handling';
import { accSetupSection, setupAssistant } from './setupasst';
import { pageHead } from './pagehead';
import { fxHash } from './setupfx';
import { simHash } from './setupsim';

/** Each setup with what changed from the one used before it (first use order). */
export function setupSteps(setups: SetupGroup[]): Array<{ setup: SetupGroup; diff: SetupDiff | null }> {
  return setups.map((s, i) => ({ setup: s, diff: i > 0 ? diffSetups(setups[i - 1].values, s.values) : null }));
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}

const when = (ms: number) => new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });

function comboSection(c: ComboSetups): HTMLElement {
  const bestOverall = Math.min(...c.setups.map((s) => s.best_ms ?? Infinity));
  const table = el('table', { class: 'setups' },
    el('tr', {}, ...['Setup', 'Used', 'Laps', 'Best', 'Average', 'Changes from the setup before', ''].map((h) => el('th', {}, h))));
  const steps = setupSteps(c.setups);
  steps.forEach(({ setup: s, diff }, i) => {
    const changes = el('div', { class: 'changes' });
    if (!diff) changes.append(el('span', { class: 'muted' }, 'first setup used'));
    else if (diff.changed.length === 0) changes.append(el('span', { class: 'muted' }, 'no difference in parsed values'));
    else for (const ch of diff.changed)
      changes.append(el('span', { class: 'change' }, `${ch.name} `, el('span', { class: 'muted' }, ch.a ?? '—'), ' → ', el('b', {}, ch.b ?? '—')));
    const prev = i > 0 ? c.setups[i - 1] : null;
    const links = el('span', { class: 'links' });
    if (prev?.best_lap_id != null && s.best_lap_id != null)
      links.append(el('a', { href: `#/compare/${prev.best_lap_id}/${s.best_lap_id}`, title: `Best lap on setup #${prev.n} vs best on #${s.n}` }, `compare best laps #${prev.n} vs #${s.n}`));
    const vsPrev = prev?.best_ms != null && s.best_ms != null ? fmtDelta(s.best_ms - prev.best_ms) : '';
    table.append(el('tr', {},
      el('td', {}, `#${s.n}`),
      el('td', { class: 'muted' }, when(s.first_used), s.last_used !== s.first_used ? ` – ${when(s.last_used)}` : ''),
      el('td', { class: 'num' }, `${s.valid_laps}`, el('span', { class: 'muted' }, ` / ${s.laps}`)),
      el('td', { class: 'num' }, s.best_ms != null ? fmtLap(s.best_ms) : '—',
        s.best_ms === bestOverall && c.setups.length > 1 ? el('span', { class: 'pb' }, ' fastest') : '',
        vsPrev ? el('div', { class: `muted hint ${s.best_ms! < prev!.best_ms! ? 'faster' : 'slower'}` }, `${vsPrev} vs #${prev!.n}`) : ''),
      el('td', { class: 'num' }, s.avg_ms != null ? fmtLap(Math.round(s.avg_ms)) : '—'),
      el('td', {}, changes),
      el('td', {}, links),
    ));
  });
  return el('section', { class: 'combo' },
    el('h2', {}, `${pretty(c.track)}${c.layout ? ' · ' + pretty(c.layout) : ''}`,
      el('span', { class: 'muted' }, ` — ${pretty(c.car)} · ${c.game.toUpperCase()} · ${c.setups.length} setup${c.setups.length === 1 ? '' : 's'}`)),
    c.setups.length > 1 ? el('p', {}, el('a', { href: fxHash(c) }, 'What each setup change did →')) : '',
    table,
    balanceHints(c),
    setupAssistant(c),
    c.laps_without_setup ? el('p', { class: 'muted hint' }, `${c.laps_without_setup} more lap${c.laps_without_setup === 1 ? '' : 's'} with no setup recorded.`) : '');
}

export async function showSetups(app: HTMLElement) {
  app.replaceChildren(el('p', { class: 'muted' }, 'Loading setups…'));
  let combos: ComboSetups[];
  try {
    combos = await listSetups();
  } catch (e) {
    app.replaceChildren(el('p', { class: 'error' }, `Could not load setups: ${e}`));
    return;
  }
  const intro = pageHead({ title: 'Setups', sub: 'Setups you drove per car and track, in the order you first used them, with the setup assistant. Laps = valid / all; best and average use valid timed laps.', actions: [el('a', { href: simHash }, 'Ideas from the simulated car →')] });
  if (combos.length === 0) {
    app.replaceChildren(intro, el('p', { class: 'muted' }, 'No setups recorded yet. They are saved with each lap while the laptrace CSP app is running.'), accSetupSection());
    return;
  }
  app.replaceChildren(intro, ...combos.map(comboSection), accSetupSection());
}
