import type { Lap } from './api';

export interface LapFilter {
  track: string; // '' = all
  car: string;
  validOnly: boolean;
  hideOutLaps: boolean;
  /** Show laps kept from other drivers (fastest, winner, whole race). */
  others: boolean;
  when: 'today' | 'week' | 'all';
}

export const FILTER_KEY = 'laptrace.lapFilter';

export function loadFilter(): LapFilter {
  const d: LapFilter = { track: '', car: '', validOnly: false, hideOutLaps: true, when: 'all', others: true };
  try {
    return { ...d, ...JSON.parse(localStorage.getItem(FILTER_KEY) ?? '{}') };
  } catch {
    return d;
  }
}

export function applyFilter(laps: Lap[], f: LapFilter, now = Date.now()): Lap[] {
  const since = f.when === 'today' ? new Date(now).setHours(0, 0, 0, 0) : f.when === 'week' ? now - 7 * 86_400_000 : 0;
  return laps.filter((l) =>
    (!f.track || `${l.track}|${l.layout}` === f.track) &&
    (!f.car || l.car === f.car) &&
    (!f.validOnly || l.valid) &&
    (!f.hideOutLaps || (l.kind !== 'outlap' && l.kind !== 'partial') || l.source === 'ghost') &&
    (f.others !== false || l.source === 'player') &&
    l.recorded_at >= since);
}

