"""The track's slope for the simulator (2026-12-08).

The sim's track was flat. Lime Rock is not: 16 m from top to bottom, -7 % down
the hill onto the main straight (about +0.7 m/s^2 for free) and +6 % up the
climb (st 1150-1350). Without it the sim car reached the straight 35 km/h
slower than the real one, the policy learnt to lift early for turn 1, and
sysid made up the hills with 1.6x engine braking and 1.3x brakes.

`profile` is the grade (rise per metre, + = uphill) at each metre of the
reference line, from the height (`y`) of the driver's valid laps in the DB:
each sample goes to its nearest metre of the line, the heights are averaged
per metre, gaps are filled, then smoothed over SMOOTH_M. The sim subtracts
G_ACC * grade from the car's acceleration along the path (env.LapEnv, both
cars; dynamics.substep; sysid's replay).
"""

from __future__ import annotations

import numpy as np

from .data import COL, G_ACC, decode_samples

SMOOTH_M = 15  # half-width of the box smoothing of the heights (m)
MAX_GRADE = 0.2
MAX_LAPS = 12


def from_points(ref_p: np.ndarray, pts: list[np.ndarray]) -> np.ndarray | None:
    """Grade per metre of a closed line `ref_p` (n, 2: x, z) from (k, 3) arrays of x, y, z."""
    n = len(ref_p)
    tot, cnt = np.zeros(n), np.zeros(n)
    for p in pts:
        for a in range(0, len(p), 512):
            c = p[a : a + 512]
            d2 = ((c[:, None, [0, 2]] - ref_p[None, :, :]) ** 2).sum(-1)
            i = d2.argmin(1)
            near = d2[np.arange(len(c)), i] < 15.0**2
            np.add.at(tot, i[near], c[near, 1])
            np.add.at(cnt, i[near], 1)
    got = cnt > 0
    if got.sum() < n * 0.5:
        return None
    idx = np.arange(n)
    y = np.interp(idx, idx[got], tot[got] / cnt[got], period=n)
    k = 2 * SMOOTH_M + 1
    y = np.convolve(np.r_[y[-SMOOTH_M:], y, y[:SMOOTH_M]], np.ones(k) / k, "valid")
    g = (np.roll(y, -1) - np.roll(y, 1)) / 2.0  # REF_STEP_M = 1
    return np.clip(g, -MAX_GRADE, MAX_GRADE)


def profile(conn, track) -> np.ndarray | None:
    """The grade at each metre of the track's line from the DB's valid player laps (None: not enough)."""
    i = track.info
    rows = conn.execute(
        "select samples from laps where game=? and track=? and layout=? and car=? and valid=1 and kind='timed' "
        "and source='player' order by lap_ms limit ?",
        (i["game"], i["track"], i.get("layout", ""), i["car"], MAX_LAPS),
    ).fetchall()
    pts = []
    for (blob,) in rows:
        s = decode_samples(blob)
        pts.append(s[:, [COL["x"], COL["y"], COL["z"]]])
    return from_points(track.p, pts) if pts else None


def apply(track, conn, log=print):
    """Give `track` its slope (flat when the DB has too little)."""
    g = profile(conn, track)
    track.grade = g if g is not None else np.zeros(track.n)
    if g is not None:
        log(f"  {track.combo}: slope from the DB laps: {100 * g.min():+.1f} % to {100 * g.max():+.1f} %, "
            f"most push {G_ACC * max(-g.min(), g.max()):.2f} m/s^2")
    else:
        log(f"  {track.combo}: no slope (too few DB laps cover the line): flat")
    return track
