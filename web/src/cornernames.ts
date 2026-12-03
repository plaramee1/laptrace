// Corners of a track from the game's AI line (fast_lane.ai) rather than from
// one lap's speed trace: the AI line's radius says where the road bends, its
// target speed where the apex is. Plus a small table of real corner names.

export interface AiLine {
  center: [number, number][];
  /** Distance along the line from its start (= the lap's start line), metres. */
  d: number[];
  /** AI target speed (the game's unit; only the shape matters). */
  speed: number[];
  /** Radius of the line, metres (large on straights). */
  radius: number[];
  /** Length of the closed line, metres. */
  length: number;
}

export interface TrackCorner {
  /** Turn number from the track's shared list (corners.ts); lap order when absent. */
  n?: number;
  /** Apex, start and end as fractions of the lap (0..1). */
  apex: number;
  start: number;
  end: number;
  /** Absent for corners from a speed trace. */
  dir?: 'L' | 'R';
  /** Tightest radius in the corner, metres. */
  minRadius: number;
  name?: string;
}

/** A bend is a run of the line tighter than this radius (metres). */
const MAX_RADIUS = 200;

/**
 * Corners in lap order. A corner is a run of points tighter than
 * `maxRadius`, split where the turn changes direction (an S is two corners),
 * with short gaps between same-direction runs bridged. The apex is the AI's
 * slowest point in the run, or the tightest one if the AI does not slow.
 */
export function trackCorners(line: AiLine, maxRadius = MAX_RADIUS): TrackCorner[] {
  const n = line.center.length;
  if (n < 10 || !(line.length > 0) || line.d.length !== n || line.radius.length !== n) return [];
  const step = line.length / n;
  const half = Math.max(1, Math.round(10 / step)); // ±10 m
  const at = (i: number) => ((i % n) + n) % n;
  // Signed turn per point: + = left. Driver's left in AC's world is (fz, -fx).
  const turn = new Array<number>(n);
  for (let i = 0; i < n; i++) {
    const [ax, az] = line.center[at(i - half)], [bx, bz] = line.center[i], [cx, cz] = line.center[at(i + half)];
    const fx = bx - ax, fz = bz - az, gx = cx - bx, gz = cz - bz;
    turn[i] = gx * fz - gz * fx;
  }
  const curv = line.radius.map((r) => (r > 0 ? 1 / r : 0));
  const sm = curv.map((_, i) => {
    let s = 0;
    for (let k = -half; k <= half; k++) s += curv[at(i + k)];
    return s / (2 * half + 1);
  });
  const bend = sm.map((c) => c > 1 / maxRadius);
  const dirOf = (i: number): 'L' | 'R' => (turn[i] >= 0 ? 'L' : 'R');

  // Runs of bending points with one direction. Start the scan on a straight so
  // a corner across the start line stays whole.
  let s0 = bend.findIndex((b) => !b);
  if (s0 < 0) return [];
  const runs: Array<{ from: number; to: number; dir: 'L' | 'R' }> = [];
  for (let k = 1; k <= n; k++) {
    const i = s0 + k;
    if (!bend[at(i)]) continue;
    const dir = dirOf(at(i));
    const cur = runs[runs.length - 1];
    if (cur && cur.to === i - 1 && cur.dir === dir) cur.to = i;
    else runs.push({ from: i, to: i, dir });
  }
  // Bridge short gaps (≤ 30 m) between runs turning the same way; drop slivers (< 12 m).
  const gap = Math.round(30 / step), sliver = Math.round(12 / step);
  const merged: typeof runs = [];
  for (const r of runs) {
    const prev = merged[merged.length - 1];
    if (prev && prev.dir === r.dir && r.from - prev.to <= gap) prev.to = r.to;
    else merged.push({ ...r });
  }
  const kept = merged.filter((r) => r.to - r.from >= sliver);

  const frac = (i: number) => {
    const j = at(i);
    return line.d[j] / line.length;
  };
  return kept.map((r) => {
    let slow = r.from, tight = r.from, minR = Infinity, lo = Infinity, hi = -Infinity;
    for (let i = r.from; i <= r.to; i++) {
      const j = at(i);
      const v = line.speed[j] ?? 0;
      if (v < (line.speed[at(slow)] ?? 0)) slow = i;
      lo = Math.min(lo, v); hi = Math.max(hi, v);
      if (sm[j] > sm[at(tight)]) tight = i;
      if (line.radius[j] > 0) minR = Math.min(minR, line.radius[j]);
    }
    // The AI slows by a few percent at least in a real corner; otherwise use the tightest point.
    // A flat stretch at the minimum speed puts the apex in its middle.
    let apex = tight;
    if (hi > 0 && (hi - lo) / hi > 0.02 && slow !== r.from && slow !== r.to) {
      let last = slow;
      for (let i = slow; i <= r.to && (line.speed[at(i)] ?? 0) <= lo + 0.005 * hi; i++) last = i;
      apex = Math.round((slow + last) / 2);
    }
    return { apex: frac(apex), start: frac(r.from), end: frac(r.to), dir: r.dir, minRadius: Math.round(minR) };
  }).sort((a, b) => a.apex - b.apex);
}

/**
 * Real corner names, by where the apex falls on the lap (fraction 0..1, from
 * the AI line's apexes on that track). Keys are "track/layout" or "track".
 * Sources: Lime Rock — limerock.com's "A Lap of Classic Lime Rock, Turn-by-Turn"
 * (Big Bend = turns 1–2, the Lefthander, the Righthander, No-Name Straight,
 * the Uphill, West Bend, the Downhill). Laguna Seca — Wikipedia's turn numbers
 * and names; turn 1 and turn 7 are flat kinks the AI line does not count.
 */
export const CORNER_NAMES: Record<string, Array<{ at: number; name: string }>> = {
  'rt_lime_rock_park/no_chicane': [
    { at: 0.199, name: 'Big Bend' },
    { at: 0.296, name: 'Lefthander' },
    { at: 0.335, name: 'Righthander' },
    { at: 0.507, name: 'Uphill' },
    { at: 0.675, name: 'West Bend' },
    { at: 0.824, name: 'Downhill' },
  ],
  ks_laguna_seca: [
    { at: 0.145, name: 'Andretti Hairpin (T2)' },
    { at: 0.233, name: 'Turn 3' },
    { at: 0.293, name: 'Turn 4' },
    { at: 0.43, name: 'Turn 5' },
    { at: 0.547, name: 'Turn 6' },
    { at: 0.689, name: 'Corkscrew (T8)' },
    { at: 0.7, name: 'Corkscrew (T8A)' },
    { at: 0.76, name: 'Rainey Curve (T9)' },
    { at: 0.81, name: 'Turn 10' },
    { at: 0.909, name: 'Turn 11' },
  ],
};

export function namesFor(track: string, layout: string): Array<{ at: number; name: string }> {
  return CORNER_NAMES[`${track}/${layout}`] ?? CORNER_NAMES[track] ?? [];
}

/** Give each corner the nearest name within `tol` of the lap (each name used once). */
export function nameCorners<T extends { apex: number; name?: string }>(corners: T[], names: Array<{ at: number; name: string }>, tol = 0.035): T[] {
  const pairs: Array<[dist: number, c: number, n: number]> = [];
  corners.forEach((c, ci) => names.forEach((nm, ni) => {
    const d = Math.min(Math.abs(c.apex - nm.at), 1 - Math.abs(c.apex - nm.at));
    if (d <= tol) pairs.push([d, ci, ni]);
  }));
  pairs.sort((a, b) => a[0] - b[0]);
  const usedC = new Set<number>(), usedN = new Set<number>();
  const out = corners.map((c) => ({ ...c }));
  for (const [, ci, ni] of pairs) {
    if (usedC.has(ci) || usedN.has(ni)) continue;
    usedC.add(ci); usedN.add(ni);
    out[ci].name = names[ni].name;
  }
  return out;
}
