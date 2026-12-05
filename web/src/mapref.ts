// The live maps' outline (pit wall, dash, overlay): the reference lap's line,
// or the player's own trail while there is none.
//
// Bug it fixes: after an AC Rally stage, an AC session at Croft (no valid lap
// yet) still showed the rally stage. The maps loaded the reference once and
// never let go: a null ref_lap_id, or another game, track or car, left the old
// outline up and stopped the trail. Now a new combo (game, track, layout, car)
// or a null reference drops the outline and the trail starts again.

import { lapSamples } from './api';

export type Pt = [number, number];

export interface MapSnap {
  game?: string | null;
  statics?: { track?: string; track_config?: string; car?: string } | null;
  ref_lap_id: number | null;
}

/** What the outline belongs to: game | track | layout | car ('' until the static page arrives). */
export function comboKey(s: MapSnap): string {
  const st = s.statics;
  return st ? `${s.game ?? ''}|${st.track ?? ''}|${st.track_config ?? ''}|${st.car ?? ''}` : '';
}

type Fetch = (id: number) => Promise<{ x: number[]; z: number[] }>;

export class LiveOutline {
  outline: Pt[] = [];
  /** The lap the outline came from (null: drawing the trail). */
  outlineId: number | null = null;
  trail: Pt[] = [];
  /** Bumps on every reset or load, for callers that cache a drawing. */
  version = 0;
  private combo = '';
  private wanted: number | null = null;

  constructor(private fetch: Fetch = lapSamples, private minStep = 5) {}

  /** Call with every snapshot and the player's position (null when unknown). */
  update(s: MapSnap, pos: Pt | null): void {
    const key = comboKey(s);
    if (key && key !== this.combo) {
      this.combo = key;
      this.reset(true);
    }
    const ref = s.ref_lap_id ?? null;
    if (ref == null && (this.outlineId != null || this.wanted != null)) this.reset(true);
    if (ref != null && ref !== this.outlineId && ref !== this.wanted) this.load(ref);
    if (pos && (pos[0] !== 0 || pos[1] !== 0) && this.outlineId == null) {
      const l = this.trail[this.trail.length - 1];
      if (!l || Math.hypot(pos[0] - l[0], pos[1] - l[1]) > this.minStep) this.trail.push(pos);
    }
  }

  /** The line to draw. */
  line(): Pt[] {
    return this.outline.length ? this.outline : this.trail;
  }

  private reset(trail: boolean) {
    this.outline = [];
    this.outlineId = null;
    this.wanted = null;
    if (trail) this.trail = [];
    this.version++;
  }

  private load(id: number) {
    this.wanted = id;
    this.fetch(id).then((d) => {
      if (this.wanted !== id) return; // the reference changed while it loaded
      this.outline = d.x.map((x, i) => [x, d.z[i]] as Pt).filter(([x, z]) => x !== 0 || z !== 0).filter((_, i) => i % 3 === 0);
      this.outlineId = id;
      this.version++;
    }).catch(() => { if (this.wanted === id) this.wanted = null; });
  }
}
