// Every session type in the launcher (#143): the session picker for AC and
// EVO, race length by laps or by time, practice and qualifying lengths of a
// race weekend, and the last type picked per game (kept on the server).
// Server: crates/server/src/sessiontypes.rs.

import './sessiontypes.css';
import type { EvoTrack, ModeState, Mode } from './evomods';
import type { FreeRoam, FreeRoamPick } from './evofreeroam';

// ------------------------------------------------------------------ AC

export type AcMode = 'practice' | 'hotlap' | 'qualify' | 'race' | 'weekend';

export const AC_TYPES: { key: AcMode; label: string }[] = [
  { key: 'practice', label: 'Practice' },
  { key: 'hotlap', label: 'Hotlap' },
  { key: 'qualify', label: 'Qualify' },
  { key: 'race', label: 'Race' },
  { key: 'weekend', label: 'Race weekend' },
];

/** The server's defaults (CM's WeekendProperties; a lone qualifying as long as its qualifying). */
export const WEEKEND_PRACTICE = 10;
export const WEEKEND_QUALIFY = 15;
export const QUALIFY = 15;
export const MINUTES_MAX = 600;

export const isAcMode = (m: unknown): m is AcMode => AC_TYPES.some((t) => t.key === m);
export const acLabel = (m: AcMode) => AC_TYPES.find((t) => t.key === m)?.label ?? m;
/** AI cars on track: a race, a qualifying, a race weekend. */
export const hasAi = (m: AcMode) => m === 'race' || m === 'qualify' || m === 'weekend';
/** Race length: laps, or minutes for a race by time. */
export const hasRace = (m: AcMode) => m === 'race' || m === 'weekend';

export interface AcLengths { minutes?: number; practice_minutes?: number; qualify_minutes?: number; laps?: number }

/** By time when minutes are set and above 0. */
export const byTime = (p: AcLengths) => (p.minutes ?? 0) > 0;

/** The session parts of AC's request: lengths the type uses, only when picked. */
export function acLengthRequest(mode: AcMode, p: AcLengths): AcLengths {
  const out: AcLengths = {};
  if (hasRace(mode) && p.minutes != null) out.minutes = p.minutes;
  if (mode === 'weekend' && p.practice_minutes != null) out.practice_minutes = p.practice_minutes;
  if ((mode === 'weekend' || mode === 'qualify') && p.qualify_minutes != null) out.qualify_minutes = p.qualify_minutes;
  return out;
}

/** "Race weekend · 10 + 15 min · 12 laps", for tiles and favourites. */
export function acSummary(mode: AcMode, p: AcLengths): string[] {
  const race = byTime(p) ? `${p.minutes} min race` : `${p.laps ?? 5} laps`;
  switch (mode) {
    case 'qualify': return ['Qualify', `${p.qualify_minutes || QUALIFY} min`];
    case 'race': return ['Race', race];
    case 'weekend': return ['Race weekend', `P ${p.practice_minutes ?? WEEKEND_PRACTICE} · Q ${p.qualify_minutes ?? WEEKEND_QUALIFY} min`, race];
    default: return [acLabel(mode)];
  }
}

type NumberRow = (label: string, value: number, min: number, max: number, change: (n: number) => void, hint?: string) => HTMLElement;

/** A row of AC's length fields: a number, or the laps/time switch. */
export type LengthRow =
  | { kind: 'number'; key: keyof AcLengths; label: string; value: number; min: number; max: number; hint: string }
  | { kind: 'by'; timed: boolean };

/** The length rows a type shows, in order. */
export function acLengthRows(mode: AcMode, p: AcLengths): LengthRow[] {
  const out: LengthRow[] = [];
  const n = (key: keyof AcLengths, label: string, value: number, min: number, max: number, hint = ''): LengthRow => ({ kind: 'number', key, label, value, min, max, hint });
  if (mode === 'weekend') {
    out.push(n('practice_minutes', 'Practice', p.practice_minutes ?? WEEKEND_PRACTICE, 0, MINUTES_MAX, ' min, 0 = none'));
    out.push(n('qualify_minutes', 'Qualify', p.qualify_minutes ?? WEEKEND_QUALIFY, 0, MINUTES_MAX, ' min, 0 = none'));
  }
  if (mode === 'qualify') out.push(n('qualify_minutes', 'Length', p.qualify_minutes || QUALIFY, 1, MINUTES_MAX, ' min'));
  if (hasRace(mode)) {
    out.push({ kind: 'by', timed: byTime(p) });
    out.push(byTime(p) ? n('minutes', 'Race', p.minutes!, 1, MINUTES_MAX, ' min') : n('laps', 'Laps', p.laps ?? 5, 1, 500));
  }
  return out;
}

/** What the laps/time switch sets. */
export const switchTo = (timed: boolean, p: AcLengths): AcLengths => ({ minutes: timed ? (p.minutes || 20) : 0 });

/** The length rows for AC's Drive panel. */
export function acLengthFields(mode: AcMode, p: AcLengths, set: (p: AcLengths) => void, number: NumberRow): HTMLElement[] {
  return acLengthRows(mode, p).map((r) => {
    if (r.kind === 'number') return number(r.label, r.value, r.min, r.max, (v) => set({ [r.key]: v }), r.hint);
    const seg = el('div', { class: 'evo-seg st-len' });
    for (const [t, label] of [[false, 'Laps'], [true, 'Time']] as const) {
      const b = el('button', { class: `btn ghost sm${r.timed === t ? ' on' : ''}`, type: 'button' }, label);
      b.onclick = () => set(switchTo(t, p));
      seg.append(b);
    }
    return el('div', { class: 'evo-wrow' }, el('span', {}, 'Race by'), seg);
  });
}

// ------------------------------------------------------------------ EVO

export interface EvoCurrent { track: string | null; laps: number | null; opponents: number | null; time: [number, number] | null }
export interface EvoType {
  name: string; label: string; num: number | null;
  /** Practice or Race: the launcher's own writer. */
  base: Mode | null;
  found: boolean; ready: boolean; note: string | null;
  sessions: number;
  tracks: EvoTrack[];
  current: EvoCurrent | null;
  /** Free roam only (evofreeroam.ts). */
  free_roam?: FreeRoam | null;
}
export interface EvoTypes { types: EvoType[]; last: string | null; remembered: string | null }

/** The GameModeType name a pick stands for. */
export const evoTypeOf = (p: { mode: Mode; game_mode?: string }) => p.game_mode ?? (p.mode === 'race' ? 'INSTANT_RACE' : 'PRACTICE');

/** The mode panel for a pick: Practice and Race from /api/evo/launch, any other type from its template. */
export function evoModeOf(modes: ModeState[], types: EvoTypes | null, p: { mode: Mode; game_mode?: string }): ModeState {
  const t = p.game_mode ? types?.types.find((x) => x.name === p.game_mode) : undefined;
  if (t && !t.base) {
    // a start time only where the template has one session
    const current = t.current ? { ...t.current, time: t.sessions === 1 ? t.current.time : null } : null;
    return { mode: p.mode, found: t.found, byte_exact: t.ready, tracks: t.tracks, current, max_drivers: null };
  }
  return modes.find((x) => x.mode === p.mode) ?? { mode: p.mode, found: false, byte_exact: false, tracks: [], current: null, max_drivers: null };
}

/** The type to open on: the one last picked here, else the one EVO's menu opens on, else Practice. */
export function firstEvoType(types: EvoTypes | null, lastMode: Mode | null): { mode: Mode; game_mode?: string } {
  const ok = (n: string | null | undefined) => types?.types.find((t) => t.name === n && t.ready);
  const t = ok(types?.remembered) ?? ok(types?.last);
  if (t) return t.base ? { mode: t.base } : { mode: 'practice', game_mode: t.name };
  return { mode: lastMode ?? 'practice' };
}

export interface EvoExtraPick { mode: Mode; game_mode?: string; track?: string; car?: string; weather?: number; time?: string; free_roam?: FreeRoamPick }

/** What /api/evo/session-prepare gets for a type other than Practice and Race. */
export function evoExtraRequest(p: EvoExtraPick, car: string | undefined, assists?: Record<string, number>) {
  const out: Record<string, unknown> = { game_mode: p.game_mode };
  if (p.track) out.track = p.track;
  if (car) out.car = car;
  if (p.weather != null) out.weather = p.weather;
  if (p.time) out.time = p.time;
  if (assists && Object.keys(assists).length) out.assists = assists;
  if (p.free_roam && Object.keys(p.free_roam).length) out.free_roam = p.free_roam;
  return out;
}

export interface EvoChoice { name: string; label: string; enabled: boolean; missing: boolean; note: string | null; pick: { mode: Mode; game_mode?: string } }

/** The picker's buttons: every type, those without a usable template disabled. */
export function evoChoices(types: EvoTypes | null, fallback: [Mode, string][]): EvoChoice[] {
  if (!types) return fallback.map(([m, label]) => ({ name: m === 'race' ? 'INSTANT_RACE' : 'PRACTICE', label, enabled: true, missing: false, note: null, pick: { mode: m } }));
  return types.types.map((t) => ({ name: t.name, label: t.label, enabled: t.ready, missing: !t.found, note: t.note, pick: t.base ? { mode: t.base } : { mode: 'practice', game_mode: t.name } }));
}

/** "Hotstint, Race weekend: start this mode once in EVO, then it appears here." */
export function missingHint(c: EvoChoice[]): string {
  const m = c.filter((x) => x.missing).map((x) => x.label);
  return m.length ? `${m.join(', ')}: start this mode once in EVO, then it appears here.` : '';
}

/** EVO's session picker: every type, the ones without a template greyed with the hint. */
export function evoTypePicker(types: EvoTypes | null, fallback: [Mode, string][], now: string, choose: (t: { mode: Mode; game_mode?: string }, name: string) => void): HTMLElement {
  const box = el('div', { class: 'evo-seg st-types' });
  const choices = evoChoices(types, fallback);
  for (const c of choices) {
    const b = el('button', { class: `btn ghost${c.name === now ? ' on' : ''}${c.enabled ? '' : ' st-off'}`, type: 'button', title: c.note ?? '' }, c.label) as HTMLButtonElement;
    b.disabled = !c.enabled;
    b.onclick = () => choose(c.pick, c.name);
    box.append(b);
  }
  const hint = missingHint(choices);
  return hint ? el('div', { class: 'st-wrap' }, box, el('p', { class: 'hint st-hint' }, hint)) : box;
}

export async function loadEvoTypes(): Promise<EvoTypes | null> {
  try {
    const r = await fetch('/api/evo/session-types');
    return r.ok ? await r.json() : null;
  } catch { return null; }
}

// ------------------------------------------------------------------ remembered

export async function rememberedTypes(): Promise<Record<string, string>> {
  try {
    const r = await fetch('/api/launcher/session-types');
    return r.ok ? await r.json() : {};
  } catch { return {}; }
}

export function rememberType(game: 'ac' | 'evo', type: string): void {
  void fetch('/api/launcher/session-types', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ game, type }) }).catch(() => {});
}

// ------------------------------------------------------------------ dom

/** The AC picker: one button per type. */
export function acTypePicker(now: AcMode, choose: (m: AcMode) => void): HTMLElement {
  const box = el('div', { class: 'evo-seg st-types' });
  for (const t of AC_TYPES) {
    const b = el('button', { class: `btn ghost${t.key === now ? ' on' : ''}`, type: 'button' }, t.label);
    b.onclick = () => choose(t.key);
    box.append(b);
  }
  return box;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, attrs: Record<string, string> = {}, ...kids: (Node | string)[]) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
}
