// Ratings in the EVO launcher (#152): race, pace and safety in one strip, and
// for the picked car and track the pace there and the race rating of the car's
// class. Numbers from /api/ratings; the class from the server's own classifier.

import './launchratings.css';
import { change, fmtChange, getRatings, per10Text, sameCar, type ComboPace, type Ratings } from './ratings';

export interface PickedCar { name: string }
export interface PickedTrack { name: string; layout: string }

const low = (s: string) => s.trim().toLowerCase();

/** The pace rating for this car on this layout; an exact car name wins over a longer or shorter one. */
export function comboPace(r: Ratings, car: PickedCar, track: PickedTrack): ComboPace | null {
  const at = r.pace.combos.filter((c) => c.game === 'evo' && low(c.track) === low(track.name) && (!c.layout || low(c.layout) === low(track.layout)));
  return at.find((c) => low(c.car) === low(car.name)) ?? at.find((c) => sameCar(c.car, car.name)) ?? null;
}

export interface Item { label: string; value: string; note: string }

/** What the strip says about the pick: pace there, then the class race rating. */
export function pickItems(r: Ratings, car: PickedCar | undefined, track: PickedTrack | undefined, cls: string | null): Item[] {
  const out: Item[] = [];
  if (car && track) {
    const c = comboPace(r, car, track);
    out.push({ label: 'Pace here', value: c ? String(Math.round(c.rating)) : '—', note: c ? `${c.sessions} session${c.sessions === 1 ? '' : 's'}, ${c.km.toFixed(0)} km` : 'no pace in this car here yet' });
  }
  if (car && cls) {
    const k = r.race.classes.find((x) => x.class === cls);
    const last = k?.history[k.history.length - 1]?.delta;
    out.push({ label: `${cls} races`, value: k ? String(Math.round(k.rating)) : '—', note: k ? `${k.races} rated race${k.races === 1 ? '' : 's'}, last ${fmtChange(last)}` : `no rated ${cls} race yet` });
  }
  return out;
}

// ------------------------------------------------------------------ DOM

function el(tag: string, cls: string, ...kids: (Node | string)[]): HTMLElement {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...kids);
  return e;
}

const item = (label: string, value: string, note: string, extra: Node | string = '', cls = '') =>
  el('div', `lr-item ${cls}`, el('span', 'lr-l', label), el('span', 'lr-v', value, ' ', extra), el('span', 'lr-n', note));

function overall(r: Ratings): HTMLElement[] {
  const { race, pace, safety } = r;
  return [
    item('Race', race.races ? String(Math.round(race.rating)) : '—', race.races ? `${race.races} rated race${race.races === 1 ? '' : 's'}${race.provisional ? ', provisional' : ''}` : 'no rated race yet', race.races ? change(race.delta) : ''),
    item('Pace', pace.rating != null ? String(Math.round(pace.rating)) : '—', pace.rating != null ? 'of 3000' : 'no pace rating yet', change(pace.delta)),
    item('Safety', safety.grade ?? '—', safety.grade ? per10Text(safety.per10) : `${safety.km} of ${r.formula.min_km} km`, '', safety.grade ? `grade-${safety.grade}` : ''),
  ];
}

const known = new Map<string, Promise<string | null>>();
function classOf(car: string): Promise<string | null> {
  let p = known.get(car);
  if (!p) {
    p = fetch(`/api/ratings/class?car=${encodeURIComponent(car)}`)
      .then(async (res) => (res.ok ? ((await res.json()).class as string) : null))
      .catch(() => null);
    known.set(car, p);
    void p.then((c) => { if (c == null) known.delete(car); });
  }
  return p;
}

/** The launcher's strip. `update` on every pick; hidden until the ratings arrive. */
export function launchRatings(): { box: HTMLElement; update: (car?: PickedCar, track?: PickedTrack) => void } {
  const mine = el('div', 'lr-group');
  const picked = el('div', 'lr-group lr-pick');
  const name = el('div', 'lr-name');
  const link = el('a', 'lr-more', 'Ratings →');
  link.setAttribute('href', '#/ratings');
  const box = el('section', 'lr-strip', mine, el('div', 'lr-pickbox', name, picked), link);
  box.hidden = true;
  let car: PickedCar | undefined, track: PickedTrack | undefined;
  let turn = 0;
  const data = getRatings().catch(() => null);
  void data.then((r) => {
    if (!r) return;
    mine.replaceChildren(...overall(r));
    box.hidden = false;
  });
  const draw = async () => {
    const t = ++turn;
    const [r, cls] = await Promise.all([data, car ? classOf(car.name) : null]);
    if (!r || t !== turn) return; // a newer pick is on its way
    const items = pickItems(r, car, track, cls);
    name.textContent = [car?.name, track ? `${track.name} ${track.layout}`.trim() : ''].filter(Boolean).join(' · ');
    picked.replaceChildren(...items.map((i) => item(i.label, i.value, i.note)));
    picked.parentElement!.hidden = !items.length;
  };
  return { box, update: (c, t) => { car = c; track = t; void draw(); } };
}
