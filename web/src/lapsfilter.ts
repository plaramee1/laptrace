// Laps list filter chips (#224): pit/out laps, RL driver laps and invalid laps
// are hidden by default on every laps list, behind three chips that show how
// many laps each one hides. A chip turns its laps back on; the choice is kept
// in localStorage and shared by every list. Filtering is client-side: the
// lists already load every lap (GET /api/laps?limit=1000, /api/sessions/{key}).

import './lapsfilter.css';

export type LapClass = 'pit' | 'rl' | 'invalid';

/** The fields a lap needs to be classified; session laps have no source/tag/driver. */
export interface Classifiable {
  kind: string;
  valid: boolean;
  invalid_reason: string | null;
  source?: string;
  tag?: string | null;
  driver?: string;
}

/** true = shown. */
export type LapsShow = Record<LapClass, boolean>;

export const LAPS_SHOW_KEY = 'laptrace.lapsShow';
export const DEFAULT_SHOW: LapsShow = { pit: false, rl: false, invalid: false };

export const CLASSES: Array<{ key: LapClass; label: string; title: string }> = [
  { key: 'pit', label: 'Pit/out', title: 'Out laps, laps through the pit lane and laps recorded from mid-lap' },
  { key: 'rl', label: 'RL driver', title: 'Laps the RL driver drove' },
  { key: 'invalid', label: 'Invalid', title: 'Laps cut, off track or invalidated by the game' },
];

/** Driven by the RL driver: a ghost lap, an rl / rl-real tag, or the driver named "RL driver". */
export function isRl(l: Classifiable): boolean {
  if (l.source === 'ghost' || l.driver === 'RL driver') return true;
  return (l.tag ?? '').split(' ').some((t) => t === 'rl' || t === 'rl-real');
}

/** Out lap, recording started mid-lap, or a lap that touched the pit lane. */
export function isPitOut(l: Classifiable): boolean {
  return l.kind === 'outlap' || l.kind === 'partial' || l.invalid_reason === 'pit' || l.invalid_reason === 'out lap';
}

/** Invalid for any other reason (off track, game, DNF). */
export function isInvalid(l: Classifiable): boolean {
  return !l.valid && !isPitOut(l);
}

/** Every class a lap is in; a lap is shown only when all of them are. */
export function classesOf(l: Classifiable): LapClass[] {
  const out: LapClass[] = [];
  if (isPitOut(l)) out.push('pit');
  if (isRl(l)) out.push('rl');
  if (isInvalid(l)) out.push('invalid');
  return out;
}

export function countClasses(laps: Classifiable[]): Record<LapClass, number> {
  const n: Record<LapClass, number> = { pit: 0, rl: 0, invalid: 0 };
  for (const l of laps) for (const c of classesOf(l)) n[c]++;
  return n;
}

export function applyShow<T extends Classifiable>(laps: T[], show: LapsShow): T[] {
  return laps.filter((l) => classesOf(l).every((c) => show[c]));
}

export function loadShow(): LapsShow {
  try {
    const v = JSON.parse(localStorage.getItem(LAPS_SHOW_KEY) ?? '{}') as Partial<Record<LapClass, unknown>>;
    const out = { ...DEFAULT_SHOW };
    for (const { key } of CLASSES) if (typeof v?.[key] === 'boolean') out[key] = v[key] as boolean;
    return out;
  } catch {
    return { ...DEFAULT_SHOW };
  }
}

export function saveShow(show: LapsShow) {
  try { localStorage.setItem(LAPS_SHOW_KEY, JSON.stringify(show)); } catch { /* private mode */ }
}

/** The chips to draw: every class with laps in it, or already switched on. */
export function chipsFor(counts: Record<LapClass, number>, show: LapsShow) {
  return CLASSES.filter((c) => counts[c.key] > 0 || show[c.key]).map((c) => ({ ...c, count: counts[c.key], on: show[c.key] }));
}

/**
 * The chip row for a laps list. `laps` = the list before this filter (after any
 * other filter), so the counts say how many each chip hides here. Clicking a
 * chip saves the choice and calls onChange to redraw the list.
 */
export function lapsChips(laps: Classifiable[], onChange: (show: LapsShow) => void): HTMLElement {
  const show = loadShow();
  const row = document.createElement('div');
  row.className = 'lf-chips';
  const chips = chipsFor(countClasses(laps), show);
  if (!chips.length) return row;
  const lead = document.createElement('span');
  lead.className = 'muted';
  lead.textContent = 'Show';
  row.append(lead);
  for (const c of chips) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'lf-chip' + (c.on ? ' on' : '');
    b.setAttribute('aria-pressed', String(c.on));
    b.title = `${c.title}: ${c.on ? 'shown, click to hide' : 'hidden, click to show'}`;
    const n = document.createElement('span');
    n.className = 'lf-n';
    n.textContent = String(c.count);
    b.append(c.label + ' ', n);
    b.onclick = () => {
      const next = { ...show, [c.key]: !c.on };
      saveShow(next);
      onChange(next);
    };
    row.append(b);
  }
  return row;
}

/**
 * Chips for a table already drawn with one row per lap after `headerRows`
 * header rows: hides the rows in place, so a click redraws nothing else.
 */
export function tableChips(laps: Classifiable[], table: HTMLTableElement | HTMLElement, headerRows = 1): HTMLElement {
  const box = document.createElement('div');
  const draw = (show: LapsShow) => {
    const rows = (table as HTMLTableElement).rows;
    laps.forEach((l, i) => {
      const r = rows[i + headerRows];
      if (r) r.hidden = !classesOf(l).every((c) => show[c]);
    });
    box.replaceChildren(lapsChips(laps, draw));
  };
  draw(loadShow());
  return box;
}
