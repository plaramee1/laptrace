// Live grip meter (#105): after each corner, how much of the car's grip the
// driver used, against the simulated lap (#97, /api/laps/{ref}/sim), shown as
// a % beside the corner flash on #/dash and #/phone ('T4 +0.12  77%').
//
// The sim takes each corner at the car's lateral limit: at its apex
// v_sim² · κ is all the grip there is. Through the same corner at the live
// apex speed the car pulls v² · κ, so the share used is (v / v_sim)². The
// learned envelope's grip-by-speed is not applied: it steps from one 10 km/h
// bin to the next (17 → 15 → 9 m/s² around 210 km/h on a real car), which
// would let a faster apex read lower. The live apex speed is the slowest
// speed in the corner's zone, which livecoach.ts's CornerTracker measures.

import './gripmeter.css';

export interface SimCorner {
  n: number;
  /** Apex, as a fraction of the lap. */
  pos: number;
  /** The sim's slowest speed through the corner. */
  sim_kmh: number;
}

export interface SimGrip {
  corners: SimCorner[];
}

/** A corner zone of the reference lap, in metres from the line. */
export interface Zone {
  startD: number;
  endD: number;
}

/** Share of the grip used at `liveKmh` where the sim's apex speed is `simKmh` (1 = all of it). */
export function gripUse(liveKmh: number, simKmh: number): number | null {
  if (!(simKmh > 0) || !(liveKmh > 0)) return null;
  return (liveKmh / simKmh) ** 2;
}

/**
 * The sim corner inside a reference zone: the slowest one when a zone holds
 * several (a chicane), as the live apex speed is the zone's slowest too. The
 * zone `last` also covers the stretch before the first zone, like zoneAt().
 */
export function simCornerIn(corners: SimCorner[], zone: Zone, trackLen: number, firstStartD: number, last: boolean): SimCorner | null {
  let best: SimCorner | null = null;
  for (const c of corners) {
    const d = c.pos * trackLen;
    const inside = (d >= zone.startD && d < zone.endD) || (last && (d >= zone.startD || d < firstStartD));
    if (inside && (!best || c.sim_kmh < best.sim_kmh)) best = c;
  }
  return best;
}

/** '77%'; more than the sim reads as 100%. */
export function gripPct(u: number): string {
  return `${Math.round(Math.min(1, Math.max(0, u)) * 100)}%`;
}

/** Red at 70 % and below, green at 100 %. */
export function gripColor(u: number): string {
  const t = Math.min(1, Math.max(0, (u - 0.7) / 0.3));
  return `hsl(${Math.round(t * 120)}, 85%, 55%)`;
}

async function fetchSim(refLapId: number): Promise<SimGrip> {
  const r = await fetch(`/api/laps/${refLapId}/sim`);
  if (!r.ok) throw new Error(`${r.status}`);
  return r.json() as Promise<SimGrip>;
}

/** Loads the sim for the reference lap and rates each finished corner. */
export class GripMeter {
  private sim: SimGrip | null = null;
  private loadingId: number | null = null;

  constructor(private fetcher: (id: number) => Promise<SimGrip> = fetchSim) {}

  /** Call when the reference lap changes (null = none). */
  setRef(id: number | null) {
    if (id === this.loadingId) return;
    this.loadingId = id;
    this.sim = null;
    if (id == null) return;
    this.fetcher(id).then(
      (s) => { if (this.loadingId === id) this.sim = s; },
      () => { /* no sim yet for this car/track: no meter */ },
    );
  }

  /** Grip used in reference zone `k` of `zones` at the live apex speed, or null. */
  rate(zones: Zone[], k: number, trackLen: number, liveKmh: number): number | null {
    const s = this.sim;
    if (!s || !zones[k] || !Number.isFinite(liveKmh)) return null;
    const c = simCornerIn(s.corners, zones[k], trackLen, zones[0].startD, k === zones.length - 1);
    return c ? gripUse(liveKmh, c.sim_kmh) : null;
  }

  /** The chip shown beside the corner flash. */
  static chip(u: number): HTMLElement {
    const el = document.createElement('span');
    el.className = 'gm-chip';
    el.textContent = gripPct(u);
    el.style.setProperty('--gm-color', gripColor(u));
    el.title = 'Grip used vs the simulated lap';
    return el;
  }
}
