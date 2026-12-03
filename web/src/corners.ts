// One corner list per track/layout, from the server (crates/server/src/corners.rs
// is the one place the turn numbers come from: the game's AI line, else the line
// built from driven laps, else the fastest lap's speed trace). Every card on the
// compare page and the engineer use these numbers; real names come from
// cornernames.ts, matched by apex position.

import { nameCorners, namesFor, type TrackCorner } from './cornernames';

export interface ServerCorner {
  n: number;
  apex: number;
  start: number;
  end: number;
  dir: 'L' | 'R' | '';
  min_radius: number;
}

export interface ServerCorners {
  source: 'ai' | 'driven' | 'lap' | '';
  corners: ServerCorner[];
}

/** The server's list as the coach takes it, named where the track is known. */
export function toTrackCorners(s: ServerCorners, track: string, layout: string): TrackCorner[] {
  const list: TrackCorner[] = s.corners.map((c) => ({
    n: c.n,
    apex: c.apex,
    start: c.start,
    end: c.end,
    dir: c.dir || undefined,
    minRadius: c.min_radius,
  }));
  return nameCorners(list, namesFor(track, layout));
}

const cache = new Map<string, Promise<TrackCorner[]>>();

/** The track's shared corner list (empty when the server has none). */
export function trackCornerList(game: string, track: string, layout: string): Promise<TrackCorner[]> {
  const key = `${game}\u0001${track}\u0001${layout}`;
  if (!cache.has(key)) {
    const q = `game=${encodeURIComponent(game)}&track=${encodeURIComponent(track)}&layout=${encodeURIComponent(layout)}`;
    cache.set(key, fetch(`/api/corners?${q}`)
      .then((r) => (r.ok ? (r.json() as Promise<ServerCorners>) : { source: '' as const, corners: [] }))
      .then((s) => toTrackCorners(s, track, layout))
      .catch(() => []));
  }
  return cache.get(key)!;
}

/** "Big Bend" or "Turn 7": a corner's label everywhere on the page. */
export function turnLabel(n: number, name?: string | null): string {
  return name ?? `Turn ${n}`;
}

/** The name of corner `n` in a list, if it has one. */
export function nameOf(list: TrackCorner[], n: number): string | undefined {
  return list.find((c) => c.n === n)?.name;
}
