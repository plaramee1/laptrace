// Kilometres driven (#125): from /api/distance, which measures every lap of
// yours along its own samples (out laps and partial laps too). Laps of excluded
// sessions are counted apart.

export interface Km {
  km: number;
  excluded_km: number;
  laps: number;
}
export interface CarKm extends Km { car: string }
export interface TrackKm extends Km { game: string; track: string; layout: string }
export interface ComboKm extends TrackKm { car: string }
export interface Distance {
  total: Km;
  cars: CarKm[];
  tracks: TrackKm[];
  combos: ComboKm[];
}

export function getDistance(from?: number, to?: number): Promise<Distance> {
  const q = new URLSearchParams();
  if (from != null) q.set('from', String(from));
  if (to != null) q.set('to', String(to));
  const qs = q.toString();
  return fetch(`/api/distance${qs ? '?' + qs : ''}`).then((r) => {
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    return r.json() as Promise<Distance>;
  });
}

/** "1,234 km" (one decimal under 100). */
export function fmtKm(km: number): string {
  return km < 100 ? `${km.toFixed(1)} km` : `${Math.round(km).toLocaleString('en-US')} km`;
}

/** All kilometres, with the excluded part said when there is one. */
export function kmLine(k: Km): string {
  const all = k.km + k.excluded_km;
  return k.excluded_km >= 0.05 ? `${fmtKm(all)} (${fmtKm(k.excluded_km)} in excluded sessions)` : fmtKm(all);
}

/** A span that fills in with the km driven between `from` and `to` (empty on failure). */
export function kmText(from?: number, to?: number, suffix = ''): HTMLSpanElement {
  const s = document.createElement('span');
  s.className = 'km-text';
  getDistance(from, to).then((d) => { s.textContent = `${fmtKm(d.total.km + d.total.excluded_km)}${suffix}`; s.title = kmLine(d.total); }).catch(() => {});
  return s;
}

/** A `.stat` box with the km driven between `from` and `to` (weekly page). */
export function kmStat(from: number, to: number): HTMLElement {
  const box = document.createElement('div');
  box.className = 'stat';
  const lbl = document.createElement('div');
  lbl.className = 'muted';
  lbl.textContent = 'Distance';
  const v = kmText(from, to);
  v.classList.add('big');
  v.style.display = 'block';
  v.textContent = '…';
  box.append(lbl, v);
  return box;
}
