// Race pace against the car ahead (#54): your last lap's sectors against the
// last lap of the car directly ahead in the race order, shown under the pit
// wall's track relatives. Green where you are faster. Needs every car's splits
// (AC with the laptrace CSP app); EVO publishes none, so nothing shows there.
import './rival.css';

export interface RivalCar {
  index: number; name: string; race_position: number; last_splits: number[];
}
export interface RivalCars { player: number; session_type: number; cars: RivalCar[] }

/** The car directly ahead in the race order (the feed is sorted by position in races). */
export function carAhead(c: RivalCars | null): { me: RivalCar; ahead: RivalCar } | null {
  if (!c || c.session_type !== 3) return null;
  const i = c.cars.findIndex((x) => x.index === c.player);
  if (i <= 0) return null;
  return { me: c.cars[i], ahead: c.cars[i - 1] };
}

/** Per-sector difference, mine minus theirs, ms (negative = you are faster); null when either has no time. */
export function sectorDiffs(me: number[], ahead: number[]): Array<number | null> {
  return [0, 1, 2].map((k) => (me[k] > 0 && ahead[k] > 0 ? me[k] - ahead[k] : null));
}

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

/** The pit wall row; '' outside races or when you lead. */
export function rivalHtml(c: RivalCars | null): string {
  const r = carAhead(c);
  if (!r) return '';
  const d = sectorDiffs(r.me.last_splits, r.ahead.last_splits);
  const cell = (v: number | null, k: number) =>
    `<div class="rv-sec ${v == null ? 'muted' : v < 0 ? 'faster' : v > 0 ? 'slower' : ''}"><span class="muted">S${k + 1}</span> <b>${
      v == null ? '–' : (v > 0 ? '+' : v < 0 ? '−' : '±') + (Math.abs(v) / 1000).toFixed(2)}</b></div>`;
  return `<div class="rv"><div class="rv-who">last lap vs <b>${esc(r.ahead.name)}</b> <span class="muted">P${r.ahead.race_position || ''}</span></div>${d.map(cell).join('')}</div>`;
}
