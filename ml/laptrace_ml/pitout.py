"""Drive out of the pits by itself (#98): the driver's own pit exits, followed.

The RL policy only ever learnt to drive a moving car on the racing line, so it
may only take over there (drive.start_check: out of the pits, >= 40 km/h,
within 3 m of the line). This module gets the car there from the pit box:

1. **The path** (`extract`). The driver's recorded laps that leave the pits —
   EVO laps with `invalid_reason='pit'`, AC out laps — joined into stints when
   one lap ends where the next starts, cut into *departures*: from the last
   standstill away from the racing line to where the car is on the line at
   40 km/h (or where it stops, jumps, or the recording ends). Several
   departures are averaged into one path: the longest is the base, the others
   extend it where they go further, every departure is projected onto it and
   the mean lateral offset and speed per metre become the path and its speed
   profile. Where no departure reaches the racing line, a smooth merge is
   added from the last demonstrated metre onto the line (marked `merge` in
   the file and on the map: it was never driven). Written per combo as
   `<models>/<date>-pitout/<combo>.pitout.json`.

2. **The follower** (`Follower`). Pure pursuit on the path (look-ahead grows
   with speed), the steering gain identified from the same laps (path
   curvature per unit of steer), and a speed PI towards the demonstrated
   speed, capped by the pit limit in the pit lane and by a gentle launch from
   0 km/h (gas rises at most 0.6/s, the target speed at 2.5 m/s^2).

3. **The hand-over** (`PitOut`). Once the car is on the racing line (within
   3 m), at 40 km/h or more, out of the pit lane, heading along the line and
   past the path's merge point, the RL policy starts and its steer, gas and
   brake are blended in over 1 s; then the policy drives alone and drive.py's
   own checks apply.

4. **Safety** while it follows the path: drive.py's global triggers (switch,
   focus, wheel or pedal touched, stale telemetry, time, Stop) plus: more than
   2 m off the path, faster than the profile + 15 km/h, any other car within
   20 m ahead, a spin or a crash. Each stops it: throttle off, full brake 1 s,
   release. It only starts from the pits when `drive live --arm --pit-start`
   runs (the page's "Start from the pits") and the switch is armed.

`python -m laptrace_ml.pitout extract --db <copy> --data <dataset dir>...`
writes the paths; `... check <combo>.pitout.json --db <copy>` replays every
departure through the follower (open loop) and drives a simulated car along
the path (closed loop) and hands it to the policy.
"""

from __future__ import annotations

import argparse
import json
import math
import sqlite3
import time
from dataclasses import dataclass, field
from pathlib import Path

import numpy as np

from .data import COL, RATE_HZ, combo_id, decode_samples

STOP_KMH = 2.0  # below this the car is standing
MOVE_KMH = 5.0  # a departure starts once it is faster than this
PIT_AWAY_M = 4.0  # standing this far from the racing line = in the pits, not on the grid
JUMP_M = 5.0  # between two samples: a teleport (back to the pits, a restart)
JOIN_M = 10.0  # one lap's end to the next lap's start: the same stint
MIN_DEMO_M = 10.0
MAX_DEMO_M = 2000.0
MERGE_KMH = 40.0  # drive.MIN_START_KMH
MERGE_M = 3.0  # drive.MAX_START_OFFSET_M
MERGE_HOLD_S = 0.5
NEAR_BASE_M = 3.0  # a demo point further than this from the base is another box or line
MERGE_LEN_M = 80.0  # a synthetic merge reaches the line this far on
LINE_AFTER_M = 60.0  # and follows it for this much more
MERGE_ACCEL = 1.5  # m/s^2 along a synthetic merge
MERGE_TARGET_KMH = 60.0
DEFAULT_PIT_LIMIT_KMH = 60.0
DEFAULT_STEER_PER_CURV = 8.0  # steer units per 1/m: wheelbase 2.7 m, full lock ~0.34 rad

HANDOVER_PATH_M = 1.0  # the path's hand-over point: this close to the racing line
PIT_OFF_M = 2.0
PIT_MARGIN_KMH = 3.0  # aim this much under the pit limit
OVERSPEED_KMH = 15.0
CAR_AHEAD_M = 20.0
HANDOVER_S = 1.0
HANDOVER_HEAD_RAD = 0.35
LAUNCH_ACCEL = 2.5  # m/s^2: the target speed's rise from where it started
GAS_RATE = 0.6  # per second
GAS_START = 0.2
STEER_RATE = 2.5  # per second
SPIN_RAD = 1.0
YAW_MAX = 2.5
SPEED_JUMP = 60.0


# ---------------------------------------------------------------- geometry


def arclen(xz: np.ndarray) -> np.ndarray:
    return np.concatenate([[0.0], np.cumsum(np.hypot(*np.diff(xz, axis=0).T))])


def resample_open(xz: np.ndarray, *cols: np.ndarray, step: float = 1.0) -> tuple[np.ndarray, ...]:
    """Open polyline (and values along it) -> every `step` metres by arc length."""
    d = arclen(xz)
    keep = np.concatenate([[True], np.diff(d) > 1e-4])
    xz, d = xz[keep], d[keep]
    cols = tuple(c[keep] for c in cols)
    if len(d) < 2:
        return (xz, *cols)
    s = np.arange(0.0, d[-1] + 1e-9, step)
    out = np.stack([np.interp(s, d, xz[:, 0]), np.interp(s, d, xz[:, 1])], axis=1)
    return (out, *(np.interp(s, d, c) for c in cols))


def smooth(v: np.ndarray, half: int) -> np.ndarray:
    """Moving average of an open series, the window shrinking at the ends."""
    if half <= 0 or len(v) < 3:
        return v.copy()
    c = np.concatenate([[0.0], np.cumsum(v)])
    i = np.arange(len(v))
    lo, hi = np.maximum(i - half, 0), np.minimum(i + half + 1, len(v))
    return (c[hi] - c[lo]) / (hi - lo)


def tangents(p: np.ndarray) -> np.ndarray:
    t = np.gradient(p, axis=0)
    n = np.linalg.norm(t, axis=1, keepdims=True)
    return t / np.maximum(n, 1e-9)


def left_of(t: np.ndarray) -> np.ndarray:
    """AC's world is left-handed: the driver's left of forward (fx, fz) is (fz, -fx)."""
    return np.stack([t[..., 1], -t[..., 0]], axis=-1)


def heading(t) -> float:
    return math.atan2(float(t[1]), float(t[0]))


def wrap(a: float) -> float:
    return (a + math.pi) % (2 * math.pi) - math.pi


def signed_curv(p: np.ndarray) -> np.ndarray:
    """d(heading)/ds, + = turning right (heading = atan2(z, x) grows to the right)."""
    t = tangents(p)
    h = np.unwrap(np.arctan2(t[:, 1], t[:, 0]))
    ds = np.maximum(np.hypot(*np.gradient(p, axis=0).T), 1e-6)
    return np.gradient(h) / ds


def nearest(p: np.ndarray, q: np.ndarray, chunk: int = 512) -> tuple[np.ndarray, np.ndarray]:
    """For each point of q: index of the nearest point of p, and the distance."""
    idx = np.empty(len(q), int)
    dist = np.empty(len(q))
    for a in range(0, len(q), chunk):
        d2 = ((q[a : a + chunk, None, :] - p[None, :, :]) ** 2).sum(-1)
        idx[a : a + chunk] = d2.argmin(1)
        dist[a : a + chunk] = np.sqrt(d2.min(1))
    return idx, dist


class Polyline:
    """An open path every ~1 m with projection (station, lateral offset + = left)."""

    def __init__(self, p: np.ndarray, closed: bool = False):
        self.p = np.asarray(p, float)
        self.closed = closed
        self.n = len(self.p)
        if closed:
            t = np.roll(self.p, -1, axis=0) - np.roll(self.p, 1, axis=0)
            self.t = t / np.maximum(np.linalg.norm(t, axis=1, keepdims=True), 1e-9)
        else:
            self.t = tangents(self.p)
        self.left = left_of(self.t)
        self.s = arclen(self.p)
        self.length = float(self.s[-1]) + (float(np.hypot(*(self.p[0] - self.p[-1]))) if closed else 0.0)

    def project(self, xz, guess: int | None = None, window: int = 60) -> tuple[int, float, float, float]:
        """(index, station, lateral offset + = left, distance) of the nearest point."""
        xz = np.asarray(xz, float)
        if guess is not None:
            idx = np.arange(guess - window, guess + window + 1)
            idx = idx % self.n if self.closed else idx[(idx >= 0) & (idx < self.n)]
        else:
            idx = np.arange(self.n)
        d2 = ((self.p[idx] - xz) ** 2).sum(1)
        i = int(idx[int(d2.argmin())])
        rel = xz - self.p[i]
        along = float(rel @ self.t[i])
        if not self.closed:  # between neighbours, except beyond either end
            along = min(along, 1.0) if i == 0 else max(along, -1.0) if i == self.n - 1 else float(np.clip(along, -1.0, 1.0))
        st = float(self.s[i]) + along
        if self.closed:
            st %= self.length
        return i, st, float(rel @ self.left[i]), float(math.sqrt(d2.min()))

    def at(self, station: float) -> np.ndarray:
        if self.closed:
            station %= self.length
        return np.array([np.interp(station, self.s, self.p[:, 0]), np.interp(station, self.s, self.p[:, 1])])

    def tangent_at(self, station: float) -> np.ndarray:
        i = int(np.clip(np.searchsorted(self.s, station % self.length if self.closed else station), 0, self.n - 1))
        return self.t[i]


# ---------------------------------------------------------------- demonstrations


@dataclass
class Demo:
    """One departure from the pits, as driven: samples from standstill on."""

    laps: list[int]
    t: np.ndarray  # s from the departure
    xz: np.ndarray
    v: np.ndarray  # km/h
    steer: np.ndarray
    gas: np.ndarray
    brake: np.ndarray
    end: str  # merged | stopped | jumped | ended | too long
    merged_at: int | None = None  # sample index where it was on the line at 40 km/h

    @property
    def length(self) -> float:
        return float(arclen(self.xz)[-1]) if len(self.xz) > 1 else 0.0

    def summary(self) -> dict:
        return dict(laps=self.laps, metres=round(self.length, 1), seconds=round(float(self.t[-1] - self.t[0]), 1) if len(self.t) else 0,
                    end=self.end, max_kmh=round(float(self.v.max()), 1) if len(self.v) else 0)


def stints(laps: list[tuple[int, np.ndarray]]) -> list[tuple[list[int], np.ndarray]]:
    """Laps in recording order -> continuous stints: a lap joins the previous one
    when it starts where that one ended. Sample times are made continuous."""
    out: list[tuple[list[int], list[np.ndarray]]] = []
    for lid, s in laps:
        if len(s) < 2:
            continue
        s = s.copy()
        if out:
            ids, parts = out[-1]
            last = parts[-1]
            gap = float(np.hypot(last[-1, COL["x"]] - s[0, COL["x"]], last[-1, COL["z"]] - s[0, COL["z"]]))
            if gap < JOIN_M:
                s[:, COL["t_ms"]] += last[-1, COL["t_ms"]] - s[0, COL["t_ms"]] + 1000.0 / RATE_HZ
                ids.append(lid)
                parts.append(s)
                continue
        out.append(([lid], [s]))
    return [(ids, np.concatenate(parts)) for ids, parts in out]


def _lap_of(ids: list[int], sizes: list[int], i: int) -> int:
    return ids[int(np.searchsorted(np.cumsum(sizes), i, side="right"))]


def departures(ids: list[int], s: np.ndarray, line: Polyline, sizes: list[int] | None = None, tail_s: float = 0.0) -> list[Demo]:
    """Every departure from a standstill in the pits within one stint.
    tail_s: keep that much more of a merged departure (replays: the policy's part)."""
    xz = s[:, [COL["x"], COL["z"]]]
    v = s[:, COL["speed_kmh"]]
    t = s[:, COL["t_ms"]] / 1000.0
    _, dist = nearest(line.p, xz)
    step = np.concatenate([[0.0], np.hypot(*np.diff(xz, axis=0).T)])
    sizes = sizes or [len(s)]
    demos: list[Demo] = []
    i, n = 0, len(s)
    while i < n:
        # A standstill away from the line, then moving off.
        if not (v[i] < STOP_KMH and dist[i] > PIT_AWAY_M):
            i += 1
            continue
        j = i
        while j + 1 < n and v[j + 1] < MOVE_KMH and step[j + 1] < JUMP_M:
            j += 1
        if j + 1 >= n or step[j + 1] >= JUMP_M:
            i = j + 1
            continue
        start = j
        while start > i and v[start] > STOP_KMH:  # the last standing sample
            start -= 1
        k, end, merged_at, hold_from = start + 1, "ended", None, None
        d0 = 0.0
        while k < n:
            if step[k] >= JUMP_M:
                end = "jumped"
                break
            d0 += step[k]
            if d0 > MAX_DEMO_M:
                end = "too long"
                break
            if v[k] < STOP_KMH:
                end = "stopped"
                break
            if dist[k] <= MERGE_M and v[k] >= MERGE_KMH:
                hold_from = k if hold_from is None else hold_from
                if t[k] - t[hold_from] >= MERGE_HOLD_S:
                    merged_at = hold_from
                    end = "merged"
                    k = settle(k, n, t, dist, step, v)
                    break
            else:
                hold_from = None
            k += 1
        stop = k
        if end == "stopped":
            stop = trim_stop(t[start:k], v[start:k]) + start
        if end == "merged" and tail_s > 0:
            while stop < n and t[stop] - t[k - 1] < tail_s and step[stop] < JUMP_M:
                stop += 1
        sl = slice(start, stop)
        if stop - start > 3:
            d = Demo(laps=sorted({_lap_of(ids, sizes, q) for q in (start, stop - 1)}), t=t[sl] - t[start], xz=xz[sl], v=v[sl],
                     steer=s[sl, COL["steer"]], gas=s[sl, COL["gas"]], brake=s[sl, COL["brake"]], end=end,
                     merged_at=None if merged_at is None else merged_at - start)
            if d.length >= MIN_DEMO_M:
                demos.append(d)
        i = max(k, i + 1)
    return demos


def settle(k: int, n: int, t: np.ndarray, dist: np.ndarray, step: np.ndarray, v: np.ndarray, within: float | None = None, max_m: float = 300.0) -> int:
    """After the merge: on until the car has been within `within` m of the line
    (HANDOVER_PATH_M) for MERGE_HOLD_S, so the demo shows how he got onto it."""
    within = HANDOVER_PATH_M if within is None else within
    hold, d = None, 0.0
    while k < n and step[k] < JUMP_M and v[k] >= STOP_KMH and d < max_m:
        d += step[k]
        if dist[k] <= within:
            hold = k if hold is None else hold
            if t[k] - t[hold] >= MERGE_HOLD_S:
                return k + 1
        else:
            hold = None
        k += 1
    return k


def trim_stop(t: np.ndarray, v: np.ndarray, decel: float = 1.5) -> int:
    """Index where the final braking to a halt began (the stop is not part of the exit)."""
    j = len(v) - 1
    while j > 0:
        a = j
        while a > 0 and t[j] - t[a] < 0.5:
            a -= 1
        if a == j or (v[a] - v[j]) / 3.6 / max(t[j] - t[a], 1e-3) < decel:
            break
        j = a
    return max(j, 2)


# ---------------------------------------------------------------- averaging


@dataclass
class PitPath:
    """The averaged pit exit with its speed profile, as stored in <combo>.pitout.json."""

    combo: str
    p: np.ndarray  # (n, 2) every metre
    v: np.ndarray  # km/h, the demonstrated speed (merge: a gentle ramp)
    src: np.ndarray  # 0 = averaged demos, 1 = synthetic merge, 2 = the racing line
    count: np.ndarray  # demos covering each metre
    spread: np.ndarray  # std of their lateral offsets (m)
    handover_from: float  # station from which the car may be handed to the policy
    steer_per_curv: float = DEFAULT_STEER_PER_CURV
    pit_limit_kmh: float = DEFAULT_PIT_LIMIT_KMH
    meta: dict = field(default_factory=dict)

    def __post_init__(self):
        self.poly = Polyline(self.p)

    @property
    def length(self) -> float:
        return self.poly.length

    def speed_at(self, station: float) -> float:
        return float(np.interp(station, self.poly.s, self.v))

    def to_json(self, extra: dict | None = None) -> dict:
        r = lambda a, n=2: [round(float(x), n) for x in a]
        return dict(version=1, combo=self.combo, x=r(self.p[:, 0]), z=r(self.p[:, 1]), v=r(self.v, 1), src=[int(x) for x in self.src],
                    count=[int(x) for x in self.count], spread=r(self.spread), handover_from=round(self.handover_from, 1),
                    steer_per_curv=round(self.steer_per_curv, 3), pit_limit_kmh=self.pit_limit_kmh, length_m=round(self.length, 1),
                    **self.meta, **(extra or {}))

    @classmethod
    def from_json(cls, d: dict) -> "PitPath":
        p = np.stack([np.asarray(d["x"], float), np.asarray(d["z"], float)], axis=1)
        known = {"version", "combo", "x", "z", "v", "src", "count", "spread", "handover_from", "steer_per_curv", "pit_limit_kmh", "length_m"}
        return cls(combo=d["combo"], p=p, v=np.asarray(d["v"], float), src=np.asarray(d["src"], int), count=np.asarray(d.get("count", [1] * len(p)), int),
                   spread=np.asarray(d.get("spread", [0.0] * len(p)), float), handover_from=float(d["handover_from"]),
                   steer_per_curv=float(d.get("steer_per_curv", DEFAULT_STEER_PER_CURV)), pit_limit_kmh=float(d.get("pit_limit_kmh", DEFAULT_PIT_LIMIT_KMH)),
                   meta={k: v for k, v in d.items() if k not in known})

    @classmethod
    def load(cls, path: Path) -> "PitPath":
        return cls.from_json(json.loads(Path(path).read_text()))


def chain(demos: list[Demo]) -> np.ndarray:
    """The base polyline: the longest departure, extended by any other that goes on
    from near its end."""
    order = sorted(demos, key=lambda d: -d.length)
    base = resample_open(order[0].xz)[0]
    used = {0}
    grown = True
    while grown:
        grown = False
        for k, d in enumerate(order):
            if k in used:
                continue
            q = resample_open(d.xz)[0]
            dd = np.hypot(*(q - base[-1]).T)
            j = int(dd.argmin())
            if dd[j] < NEAR_BASE_M and len(q) - j > MIN_DEMO_M:
                base = np.vstack([base, q[j + 1 :]])
                used.add(k)
                grown = True
                continue
            # ... or one that started further back (another departure from the box)
            dd = np.hypot(*(q - base[0]).T)
            j = int(dd.argmin())
            if dd[j] < NEAR_BASE_M and j > MIN_DEMO_M:
                base = np.vstack([q[:j], base])
                used.add(k)
                grown = True
    return resample_open(base)[0]


def average(demos: list[Demo], smooth_m: int = 4) -> tuple[np.ndarray, np.ndarray, np.ndarray, np.ndarray]:
    """Demos -> (path every metre, mean speed km/h, demos per metre, lateral spread)."""
    base = Polyline(chain(demos))
    n = base.n
    lat_sum, lat_sq, v_sum, cnt = np.zeros(n), np.zeros(n), np.zeros(n), np.zeros(n)
    for d in demos:
        q, v = resample_open(d.xz, d.v)
        idx, _ = nearest(base.p, q)
        rel = q - base.p[idx]
        lat = (rel * base.left[idx]).sum(1)
        ok = np.abs(lat) <= NEAR_BASE_M
        # One vote per demo per metre of the base.
        seen = np.zeros(n, bool)
        for i, l, vv, good in zip(idx, lat, v, ok):
            if good and not seen[i]:
                seen[i] = True
                lat_sum[i] += l
                lat_sq[i] += l * l
                v_sum[i] += vv
                cnt[i] += 1
    has = cnt > 0
    s = np.arange(n, dtype=float)
    lat = np.interp(s, s[has], lat_sum[has] / cnt[has]) if has.any() else np.zeros(n)
    vel = np.interp(s, s[has], v_sum[has] / cnt[has]) if has.any() else np.zeros(n)
    spread = np.zeros(n)
    spread[has] = np.sqrt(np.maximum(lat_sq[has] / cnt[has] - (lat_sum[has] / cnt[has]) ** 2, 0.0))
    p = base.p + smooth(lat, smooth_m)[:, None] * base.left
    p = np.stack([smooth(p[:, 0], 2), smooth(p[:, 1], 2)], axis=1)
    p, vel, cnt, spread = resample_open(p, smooth(vel, 3), cnt.astype(float), spread)
    return p, vel, np.round(cnt).astype(int), spread


def merge_onto(p: np.ndarray, v: np.ndarray, line: Polyline, length: float = MERGE_LEN_M) -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    """From the path's last metre onto the racing line `length` m further on (a
    cubic Hermite curve, tangent to both), then LINE_AFTER_M along the line.
    Returns the added points, their speeds and their src (1 merge, 2 line)."""
    e, te = p[-1], tangents(p)[-1]
    _, st, _, _ = line.project(e)
    # Along the line in the direction the path goes.
    sign = 1.0 if float(te @ line.tangent_at(st)) >= 0 else -1.0
    s1 = st + sign * length
    b, tb = line.at(s1), sign * line.tangent_at(s1)
    chord = float(np.hypot(*(b - e)))
    u = np.linspace(0.0, 1.0, max(int(chord * 4), 8))[1:, None]
    h00, h10, h01, h11 = 2 * u**3 - 3 * u**2 + 1, u**3 - 2 * u**2 + u, -2 * u**3 + 3 * u**2, u**3 - u**2
    curve = h00 * e + h10 * chord * te + h01 * b + h11 * chord * tb
    after = np.array([line.at(s1 + sign * k) for k in np.arange(1.0, LINE_AFTER_M + 1.0)])
    pts = np.vstack([curve, after])
    pts = resample_open(np.vstack([e, pts]))[0][1:]
    v0 = max(float(v[-1]), 15.0)  # on from the last driven speed, no step
    d = np.arange(1, len(pts) + 1, dtype=float)
    speed = np.minimum(np.sqrt((v0 / 3.6) ** 2 + 2 * MERGE_ACCEL * d) * 3.6, max(MERGE_TARGET_KMH, v0))
    src = np.where(np.arange(len(pts)) < len(pts) - int(LINE_AFTER_M), 1, 2)
    return pts, speed, src


def handover_station(p: np.ndarray, line: Polyline, within: float = None) -> float:
    """First metre from which the path stays within `within` m of the line
    (HANDOVER_PATH_M: the policy starts close to its line) and runs along it."""
    within = HANDOVER_PATH_M if within is None else within
    idx, dist = nearest(line.p, p)
    t = tangents(p)
    along = (t * line.t[idx]).sum(1)
    ok = (dist <= within) & (np.abs(along) >= math.cos(HANDOVER_HEAD_RAD))
    bad = np.nonzero(~ok)[0]
    first = 0 if not len(bad) else int(bad[-1]) + 1
    return float(min(first, len(p) - 1))


def fit_steer(demos: list[Demo], lo_kmh: float = 8.0, hi_kmh: float = 80.0) -> tuple[float | None, int]:
    """Steer units per 1/m of path curvature, through the origin, from the demos'
    low-speed samples (where the car goes where its wheels point)."""
    num = den = 0.0
    n = 0
    for d in demos:
        if len(d.xz) < 10:
            continue
        q, st, vv = resample_open(d.xz, d.steer, d.v)
        if len(q) < 10:
            continue
        k = smooth(signed_curv(np.stack([smooth(q[:, 0], 3), smooth(q[:, 1], 3)], axis=1)), 3)
        st = smooth(st, 3)
        m = (vv >= lo_kmh) & (vv <= hi_kmh) & (np.abs(st) > 0.03)
        num += float((st[m] * k[m]).sum())
        den += float((k[m] * k[m]).sum())
        n += int(m.sum())
    if n < 20 or den <= 0:
        return None, n
    g = num / den
    return g, n


def build_path(combo: str, demos: list[Demo], line: Polyline, pit_limit_kmh: float = DEFAULT_PIT_LIMIT_KMH, steer_demos: list[Demo] | None = None) -> PitPath:
    """steer_demos: every low-speed departure of the car (rejoins too) for the steering fit."""
    p, v, cnt, spread = average(demos)
    src = np.zeros(len(p), int)
    h = handover_station(p, line)
    merged = h < len(p) - 1 - 5
    if not merged:
        mp, mv, ms = merge_onto(p, v, line)
        p = np.vstack([p, mp])
        v = np.concatenate([v, mv])
        src = np.concatenate([src, ms])
        cnt = np.concatenate([cnt, np.zeros(len(mp), int)])
        spread = np.concatenate([spread, np.zeros(len(mp))])
        h = handover_station(p, line)
    g, n = fit_steer(steer_demos or demos)
    spc = DEFAULT_STEER_PER_CURV if g is None or not 2.0 <= g <= 60.0 else g
    return PitPath(combo=combo, p=p, v=v, src=src, count=cnt, spread=spread, handover_from=h, steer_per_curv=float(spc), pit_limit_kmh=pit_limit_kmh,
                   meta=dict(steer_fit=dict(value=None if g is None else round(g, 3), samples=n, used="fit" if spc == g else "default"),
                             merge="driven" if merged else "synthetic"))


# ---------------------------------------------------------------- extraction from a DB copy


def pit_laps(conn) -> dict[tuple, list[int]]:
    """Combos with laps that start in the pits: EVO 'pit' laps, AC out laps."""
    rows = conn.execute(
        """select game, track, layout, car, id from laps where source='player' and coalesce(driver,'') != 'RL driver' and coalesce(tag,'') not in ('rl','rl-real')
           and (invalid_reason='pit' or kind='outlap') order by recorded_at""").fetchall()
    out: dict[tuple, list[int]] = {}
    for g, t, l, c, i in rows:
        out.setdefault((g, t, l, c), []).append(i)
    return out


def combo_laps(conn, game: str, track: str, layout: str, car: str) -> list[tuple[int, np.ndarray]]:
    rows = conn.execute("select id, samples from laps where source='player' and coalesce(driver,'') != 'RL driver' and coalesce(tag,'') not in ('rl','rl-real') and game=? and track=? and layout=? and car=? order by recorded_at, id",
                        (game, track, layout, car)).fetchall()
    return [(r[0], decode_samples(r[1])) for r in rows]


def combo_laps_ids(conn, key: tuple) -> list[tuple[int, None]]:
    return [(r[0], None) for r in conn.execute("select id from laps where source='player' and coalesce(driver,'') != 'RL driver' and coalesce(tag,'') not in ('rl','rl-real') and game=? and track=? and layout=? and car=?", tuple(key))]


def combo_demos(conn, key: tuple, line: Polyline, pit_ids: set[int] | None = None, tail_s: float = 0.0) -> list[Demo]:
    """Departures that start in a lap that left the pits (`pit_ids`, default
    pit_laps'): a car stopped after an off and rejoining is not a pit exit."""
    if pit_ids is None:
        pit_ids = set(pit_laps(conn).get(tuple(key), []))
    demos: list[Demo] = []
    laps = combo_laps(conn, *key)
    sizes = {lid: len(s) for lid, s in laps}
    for ids, s in stints(laps):
        demos.extend(d for d in departures(ids, s, line, [sizes[i] for i in ids], tail_s=tail_s) if d.laps[0] in pit_ids)
    return demos


def find_line(data_dirs: list[Path], combo: str, server: str | None, key: tuple) -> tuple[Polyline | None, dict | None, str]:
    """The racing line the policy uses (the dataset's ref_p), with its edges;
    else the centre of /api/track-edges (read only)."""
    for d in data_dirs:
        f = d / f"{combo}.npz"
        if f.exists():
            e = d / f"{combo}.edges.json"
            return Polyline(np.load(f)["ref_p"], closed=True), (json.loads(e.read_text()) if e.exists() else None), str(f)
    if server:
        from .data import fetch_edges

        e = fetch_edges(server, key[0], key[1], key[2])
        if e and e.get("center"):
            return Polyline(np.asarray(e["center"], float), closed=True), e, f"{server}/api/track-edges"
    return None, None, ""


def near_box(pts: np.ndarray, box: tuple[np.ndarray, np.ndarray]) -> np.ndarray:
    lo, hi = box
    return np.all((pts >= lo) & (pts <= hi), axis=1)


def map_extras(path: PitPath, line: Polyline, edges: dict | None, demos: list[Demo], margin: float = 60.0) -> dict:
    """What the page's map draws around the pit exit: the racing line and the
    edges near it, and each demo (thinned to 2 m)."""
    lo, hi = path.p.min(0) - margin, path.p.max(0) + margin
    box = (lo, hi)
    r = lambda a: [[round(float(x), 1), round(float(z), 1)] for x, z in a]

    def clip(pts: np.ndarray, step: int = 2) -> list:
        pts = np.asarray(pts, float)
        m = near_box(pts, box)
        if not m.any():
            return []
        return r(pts[m][::step])

    out = dict(line=clip(line.p), departures=[dict(**d.summary(), xz=r(resample_open(d.xz)[0][::2])) for d in demos])
    if edges:
        for k in ("left", "right"):
            if edges.get(k):
                out[k] = clip(np.asarray(edges[k], float), 1)
    return out


def cmd_extract(a):
    if "/.local/share/laptrace/" in str(Path(a.db).resolve()):
        raise SystemExit("refusing to read the live database: copy it first (see ml/README.md)")
    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    report = []
    for key, ids in pit_laps(conn).items():
        cid = combo_id(*key)
        if a.combo and cid not in a.combo:
            continue
        line, edges, line_src = find_line([Path(d) for d in a.data], cid, a.server, key)
        if line is None:
            report.append(dict(combo=cid, skipped="no racing line (no dataset, no track edges)"))
            continue
        demos = combo_demos(conn, key, line, set(ids))
        if not demos:
            report.append(dict(combo=cid, pit_laps=ids, skipped="no departure from a standstill in the pits"))
            continue
        every = combo_demos(conn, key, line, {i for i, _ in combo_laps_ids(conn, key)})
        path = build_path(cid, demos, line, a.pit_limit_kmh, steer_demos=every)
        extra = dict(game=key[0], track=key[1], layout=key[2], car=key[3], line_source=line_src, made=time.strftime("%Y-%m-%d %H:%M"),
                     pit_laps=ids, **map_extras(path, line, edges, demos))
        f = out / f"{cid}.pitout.json"
        f.write_text(json.dumps(path.to_json(extra)))
        report.append(dict(combo=cid, file=str(f), departures=len(demos), metres=round(path.length, 1), merge=path.meta["merge"],
                           handover_from=round(path.handover_from, 1), steer_per_curv=round(path.steer_per_curv, 2),
                           spread_max=round(float(path.spread.max()), 2), demo_metres=int((path.src == 0).sum())))
    print(json.dumps(report, indent=1))


def find_pitout(models: Path, combo: str) -> Path | None:
    hits = sorted(Path(models).rglob(f"{combo}.pitout.json"), key=lambda p: p.stat().st_mtime)
    return hits[-1] if hits else None


# ---------------------------------------------------------------- the follower


@dataclass
class Cmd:
    steer: float
    gas: float
    brake: float
    station: float
    lateral: float  # + = left of the path
    target_kmh: float


class Follower:
    """Pure pursuit on the path, speed PI to its profile, a gentle launch."""

    def __init__(self, path: PitPath, pit_limit_kmh: float | None = None, steer_per_curv: float | None = None, understeer: float = 0.0):
        self.path = path
        self.pit_limit = path.pit_limit_kmh if pit_limit_kmh is None else pit_limit_kmh
        self.gain = path.steer_per_curv if steer_per_curv is None else steer_per_curv
        self.u = understeer  # the gain falls with v^2 (env.CarFit.u)
        self.reset()

    def reset(self, steer: float = 0.0, v_kmh: float = 0.0):
        self.idx: int | None = None
        self.steer = steer
        self.gas = 0.0
        self.integ = 0.0
        self.t = 0.0
        self.v0 = v_kmh / 3.6
        self.last_xz: np.ndarray | None = None
        self.yaw: float | None = None

    def locate(self, x: float, z: float) -> tuple[int, float, float, float]:
        i, st, lat, dist = self.path.poly.project((x, z), self.idx)
        self.idx = i
        return i, st, lat, dist

    def car_heading(self, f, i: int) -> float:
        """From the velocity when moving, else from the last positions, else along the path."""
        vx, vz = getattr(f, "vx", 0.0), getattr(f, "vz", 0.0)
        xz = np.array([f.x, f.z])
        if math.hypot(vx, vz) > 0.7:
            self.yaw = math.atan2(vz, vx)
        elif self.last_xz is not None and np.hypot(*(xz - self.last_xz)) > 0.05 and f.speed_kmh > 2:
            d = xz - self.last_xz
            self.yaw = math.atan2(d[1], d[0])
        elif self.yaw is None or f.speed_kmh < 1:
            self.yaw = heading(self.path.poly.t[i])
        if self.last_xz is None or np.hypot(*(xz - self.last_xz)) > 0.05:
            self.last_xz = xz
        return self.yaw

    def target_kmh(self, station: float, v_ms: float, in_pit: bool) -> float:
        P = self.path
        # The lowest demonstrated speed over the next second (+ 5 m): brake in time.
        ahead = np.arange(station, station + max(v_ms * 1.5, 0.0) + 5.0, 1.0)
        vt = float(np.min(np.interp(ahead, P.poly.s, P.v)))
        vt = max(vt, 8.0) if station < P.length - 1 else vt
        if in_pit:
            vt = min(vt, self.pit_limit - PIT_MARGIN_KMH)
        launch = (self.v0 + LAUNCH_ACCEL * self.t) * 3.6 + 6.0
        return min(vt, launch)

    def command(self, f, dt: float = 1.0 / RATE_HZ) -> Cmd:
        P = self.path
        self.t += dt
        i, st, lat, _ = self.locate(f.x, f.z)
        v = f.speed_kmh / 3.6
        yaw = self.car_heading(f, i)
        # Pure pursuit: the point Ld ahead on the path, its angle from the heading.
        ld = float(np.clip(3.0 + 0.35 * v, 4.0, 15.0))
        tgt = P.poly.at(min(st + ld, P.length))
        d = tgt - np.array([f.x, f.z])
        dist = max(float(np.hypot(*d)), 1e-3)
        alpha = wrap(math.atan2(d[1], d[0]) - yaw)
        kappa = 2.0 * math.sin(alpha) / dist  # + = turn right (heading grows)
        want = float(np.clip(kappa * self.gain * (1.0 + self.u * v * v), -1.0, 1.0))
        lim = STEER_RATE * dt
        self.steer = float(np.clip(self.steer + np.clip(want - self.steer, -lim, lim), -1.0, 1.0))
        # Speed PI.
        vt = self.target_kmh(st, v, bool(f.in_pit))
        e = vt / 3.6 - v
        self.integ = float(np.clip(self.integ + e * dt, -4.0, 4.0))
        u = 0.30 * e + 0.10 * self.integ
        if u > 0:
            cap = min(1.0, GAS_START + GAS_RATE * self.t)
            g = float(np.clip(u, 0.0, cap))
            b = 0.0
        else:
            g = 0.0
            b = float(np.clip(-u * 0.5 - 0.03, 0.0, 0.6))
            self.integ = min(self.integ, 0.0) if e < -1.0 else self.integ
        lim_g = GAS_RATE * dt * 3
        self.gas = g if g < self.gas else min(g, self.gas + lim_g)
        return Cmd(self.steer, self.gas, b, st, lat, vt)


# ---------------------------------------------------------------- the pit-out phase in a drive


def steer_from_fit(fit: dict | None) -> tuple[float | None, float]:
    """env.CarFit (in <combo>.rl.json, identified from the driver's laps by replaying
    his steering): steer per 1/m of curvature at walking pace, and the understeer
    term. Its gain is negative because + steer = right in the env's frame."""
    if not fit or not fit.get("gain"):
        return None, 0.0
    return 1.0 / abs(float(fit["gain"])), float(fit.get("u", 0.0))


def model_fit(model: Path | None, combo: str) -> dict | None:
    if not model:
        return None
    rj = Path(model).with_name(f"{combo}.rl.json")
    return json.loads(rj.read_text()).get("fit") if rj.exists() else None


def car_ahead(f, yaw: float, within: float = CAR_AHEAD_M) -> float | None:
    """Distance to the nearest other car within `within` m in front (or alongside)."""
    best = None
    h = np.array([math.cos(yaw), math.sin(yaw)])
    for o in getattr(f, "others", ()) or ():
        d = np.array([o[0] - f.x, o[1] - f.z])
        dist = float(np.hypot(*d))
        if dist <= within and float(d @ h) > -2.0:
            best = dist if best is None else min(best, dist)
    return best


def path_check(f, prev, fo: Follower, cmd: Cmd, v_profile_kmh: float) -> str | None:
    """Why it must stop while following the pit path, or None."""
    if f.age_ms is not None and f.age_ms > 200:
        return f"telemetry stale ({f.age_ms:.0f} ms old)"
    if f.status != 2:
        return {1: "the game is in a replay", 3: "the game is paused"}.get(f.status, "the game is not live")
    if abs(cmd.lateral) > PIT_OFF_M:
        return f"pit exit: {abs(cmd.lateral):.1f} m off the path (at most {PIT_OFF_M:.0f} m)"
    if f.speed_kmh > v_profile_kmh + OVERSPEED_KMH:
        return f"pit exit: {f.speed_kmh:.0f} km/h, the path says {v_profile_kmh:.0f}"
    ahead = car_ahead(f, fo.yaw if fo.yaw is not None else 0.0)
    if ahead is not None:
        return f"pit exit: a car {ahead:.0f} m ahead"
    if f.speed_kmh > 10 and fo.yaw is not None:
        i = fo.idx or 0
        off = abs(wrap(fo.yaw - heading(fo.path.poly.t[i])))
        if off > SPIN_RAD:
            return f"pit exit: heading {math.degrees(off):.0f} deg off the path"
    if abs(f.yaw_rate) > YAW_MAX:
        return f"yaw rate {f.yaw_rate:.1f} rad/s"
    if prev is not None and f.t > prev.t:
        a = abs(f.speed_kmh - prev.speed_kmh) / 3.6 / max(f.t - prev.t, 1.0 / RATE_HZ)
        if a > SPEED_JUMP:
            return f"speed jumped {abs(f.speed_kmh - prev.speed_kmh):.0f} km/h in one frame"
    return None


class PitOut:
    """The pit exit and the hand-over inside drive.Session: phases
    'pit exit' -> 'handover' -> 'rl'. `start_check` decides whether it may
    start; `step` gives the command for one frame or a stop reason."""

    PHASES = ("pit exit", "handover", "rl")

    def __init__(self, path: PitPath, pit_limit_kmh: float | None = None, steer_per_curv: float | None = None, log=print, car_fit: dict | None = None):
        self.path = path
        spc, u = steer_from_fit(car_fit)
        self.fo = Follower(path, pit_limit_kmh, steer_per_curv or spc, u)
        self.steer_source = "the RL model's car fit" if spc and not steer_per_curv else "the pit laps"
        self.phase: str | None = None
        self.blend_t = 0.0
        self.log = log
        self.handover_at: float | None = None  # path station
        self.events: list[tuple[str, float]] = []  # (phase, driver clock)
        self.merge_kmh = MERGE_KMH  # the hand-over speed (explore.set_handover varies it per night episode, #357)

    @property
    def active(self) -> bool:
        return self.phase in ("pit exit", "handover")

    def where(self, f) -> tuple[int, float, float, float]:
        return self.path.poly.project((f.x, f.z))

    def start_check(self, f, watch=None) -> str | None:
        """Armed with --pit-start: why the pit exit must not start yet, or None."""
        if f.age_ms is not None and f.age_ms > 200:
            return f"telemetry stale ({f.age_ms:.0f} ms old)"
        if f.status != 2:
            return {1: "the game is in a replay", 3: "the game is paused"}.get(f.status, "the game is not live")
        _, st, lat, dist = self.where(f)
        if dist > PIT_OFF_M:
            return f"the car is {dist:.1f} m from the pit-exit path (at most {PIT_OFF_M:.0f} m): put it in the pit box or the pit lane"
        if st >= self.path.handover_from:
            return "the car is past the pit exit: get onto the racing line at 40 km/h for the normal start"
        if f.speed_kmh > self.fo.pit_limit + 5:
            return f"the car is at {f.speed_kmh:.0f} km/h: slower than {self.fo.pit_limit:.0f} km/h in the pits"
        yaw = math.atan2(f.vz, f.vx) if math.hypot(getattr(f, "vx", 0.0), getattr(f, "vz", 0.0)) > 1.5 else None
        ahead = car_ahead(f, yaw if yaw is not None else heading(self.path.poly.tangent_at(st)))
        if ahead is not None:
            return f"a car {ahead:.0f} m ahead in the pit lane"
        touching = getattr(watch, "touching", None) if watch is not None else None
        hand = touching() if touching else None
        if hand:
            return f"hands off the wheel and pedals ({hand})"
        return None

    def begin(self, f, now: float):
        self.fo.reset(steer=f.steer, v_kmh=f.speed_kmh)
        self.phase = "pit exit"
        self.events.append(("pit exit", now))
        self.log(f"pit exit: following the path ({self.path.length:.0f} m, hand-over from {self.path.handover_from:.0f} m)")

    def skip(self, now: float):
        """Already on the racing line: straight to the policy."""
        self.phase = "rl"
        self.events.append(("rl", now))

    def handover_ok(self, f, o, cmd: Cmd) -> bool:
        if f.in_pit or f.speed_kmh < self.merge_kmh or cmd.station < self.path.handover_from - 2.0:
            return False
        if abs(o.offset) > MERGE_M or abs(o.head_err) > HANDOVER_HEAD_RAD:
            return False
        return True

    def step(self, f, prev, o, policy, now: float, frame_check=None) -> tuple[tuple[float, float, float] | None, tuple | None, str | None]:
        """One frame: (command to send, (pit cmd, policy cmd) for the log, stop reason)."""
        dt = 1.0 / RATE_HZ if prev is None or f.t <= prev.t else min(f.t - prev.t, 0.2)
        cmd = self.fo.command(f, dt)
        prof = self.path.speed_at(cmd.station)
        if self.phase == "pit exit":
            bad = path_check(f, prev, self.fo, cmd, prof)
            if bad:
                return None, None, bad
            if cmd.station >= self.path.length - 1.0 and not self.handover_ok(f, o, cmd):
                return None, None, "pit exit: the end of the path without reaching the racing line"
            if self.handover_ok(f, o, cmd):
                self.phase = "handover"
                self.blend_t = 0.0
                self.handover_at = cmd.station
                self.events.append(("handover", now))
                policy.reset(steer=cmd.steer)
                self.log(f"handover at {cmd.station:.0f} m of the path, {f.speed_kmh:.0f} km/h, {abs(o.offset):.1f} m from the line")
            else:
                return (cmd.steer, cmd.gas, cmd.brake), ((cmd.steer, cmd.gas, cmd.brake), None), None
        # Handover: the policy runs and is blended in over HANDOVER_S.
        bad = frame_check(f, prev, o, policy.top_speed_ms) if frame_check else None
        if bad:
            return None, None, bad
        pol = policy.step(o.raw, dyn=o.dyn)
        self.blend_t += dt
        w = float(np.clip(self.blend_t / HANDOVER_S, 0.0, 1.0))
        mix = tuple((1 - w) * a + w * b for a, b in zip((cmd.steer, cmd.gas, cmd.brake), pol))
        if w >= 1.0:
            self.phase = "rl"
            self.events.append(("rl", now))
            self.log("RL policy driving")
        return mix, ((cmd.steer, cmd.gas, cmd.brake), pol), None


# ---------------------------------------------------------------- a simulated car (closed-loop checks)


class SimCar:
    """A kinematic bicycle answering the pad: steer -> path curvature (with a
    first-order lag and a gain that need not match the follower's), gas and
    brake -> acceleration. Enough to show the follower converges; no tyres."""

    def __init__(self, x: float, z: float, yaw: float, steer_per_curv: float = DEFAULT_STEER_PER_CURV, lag_s: float = 0.08,
                 accel: float = 6.0, decel: float = 12.0, v_kmh: float = 0.0, understeer: float = 0.0):
        self.x, self.z, self.yaw = x, z, yaw
        self.v = v_kmh / 3.6
        self.gain = steer_per_curv
        self.u = understeer
        self.lag = lag_s
        self.accel, self.decel = accel, decel
        self.steer = self.gas = self.brake = 0.0
        self.cmd = (0.0, 0.0, 0.0)
        self.yaw_rate = 0.0

    def write(self, steer: float, gas: float, brake: float):
        self.cmd = (float(steer), float(gas), float(brake))

    def step(self, dt: float):
        s, g, b = self.cmd
        a = min(dt / max(self.lag, 1e-3), 1.0)
        self.steer += (s - self.steer) * a
        self.gas, self.brake = g, b
        acc = g * self.accel * max(0.3, 1.0 - self.v / 90.0) - b * self.decel - 0.002 * self.v * self.v
        self.v = max(0.0, self.v + acc * dt)
        k = self.steer / self.gain / (1.0 + self.u * self.v * self.v)
        self.yaw_rate = self.v * k
        self.yaw += self.yaw_rate * dt
        self.x += self.v * math.cos(self.yaw) * dt
        self.z += self.v * math.sin(self.yaw) * dt


class SimSource:
    """drive.Session's source and sink at once: frames from a SimCar that the
    commands drive. `in_pit(x, z)` says whether a point is in the pit lane;
    `others` other cars as (x, z)."""

    def __init__(self, car: SimCar, clock, combo: str | None, in_pit=lambda x, z: False, others=(), limit_s: float = 120.0, noise_m: float = 0.0, seed: int = 0):
        self.car, self.clock, self.combo, self.in_pit = car, clock, combo, in_pit
        self.others = others
        self.limit_s = limit_s
        self.t0 = clock()
        self.noise = noise_m
        self.rng = np.random.default_rng(seed)
        self.writes: list[tuple] = []
        self.path: list[tuple] = []
        self.closed = False

    def write(self, steer: float, gas: float, brake: float):
        self.writes.append((self.clock(), steer, gas, brake))
        self.car.write(steer, gas, brake)

    def close(self):
        self.closed = True

    def next(self, timeout: float):
        from .drive import Frame

        if self.clock() - self.t0 > self.limit_s:
            self.clock.sleep(timeout)
            return None
        dt = 1.0 / RATE_HZ
        self.car.step(dt)
        self.clock.sleep(dt)
        c = self.car
        nx, nz = (self.rng.normal(0, self.noise, 2) if self.noise else (0.0, 0.0))
        others = self.others(self.clock()) if callable(self.others) else self.others
        self.path.append((self.clock(), c.x, c.z, c.v * 3.6))
        return Frame(t=self.clock(), age_ms=12, status=2, in_pit=bool(self.in_pit(c.x, c.z)), x=c.x + nx, z=c.z + nz, speed_kmh=c.v * 3.6,
                     yaw_rate=c.yaw_rate, tyres_out=0, combo=self.combo, steer=c.steer, gas=c.gas, brake=c.brake,
                     vx=c.v * math.cos(c.yaw), vz=c.v * math.sin(c.yaw), others=tuple(others))


def sim_drive(path: PitPath, policy, *, start_station: float = 0.0, start_lateral: float = 0.0, start_yaw_err: float = 0.0, true_gain: float | None = None,
              in_pit=None, others=(), max_s: float = 60.0, arm_after: float = 0.5, touch_after: float = math.inf, noise_m: float = 0.0, log=lambda m: None,
              lag_s: float = 0.08, car_fit: dict | None = None):
    """car_fit: env.CarFit of the model; the sim car steers like it (times true_gain), and so does the follower."""
    """Arm -> pit exit -> handover -> RL on a SimCar; returns (session, source, pitout)."""
    from . import drive as D

    clock = D.FakeClock()
    st = start_station
    p0 = path.poly.at(st) + start_lateral * left_of(path.poly.tangent_at(st))
    yaw = heading(path.poly.tangent_at(st)) + start_yaw_err
    spc, u = steer_from_fit(car_fit)
    base = spc or path.steer_per_curv
    car = SimCar(float(p0[0]), float(p0[1]), yaw, steer_per_curv=base * (true_gain or 1.0), lag_s=float(car_fit.get("tau", lag_s)) if car_fit else lag_s, understeer=u)
    if in_pit is None:
        pit_end = path.handover_from - 20.0
        in_pit = lambda x, z: (lambda q: q[1] < pit_end and q[3] < 5.0)(path.poly.project((x, z)))
    src = SimSource(car, clock, policy.combo, in_pit, others, limit_s=max_s + 10, noise_m=noise_m)
    po = PitOut(path, log=log, car_fit=car_fit)
    t0 = clock()
    s = D.Session(policy, src, src, D.FakeArm(clock, t0 + arm_after), D.FakeWatch(clock, t0 + touch_after), max_s=max_s,
                  clock=clock, sleep=clock.sleep, log=log, pitout=po)
    s.run()
    return s, src, po


def sim_report(s, src: SimSource, po: PitOut) -> dict:
    """Tracking error on the path until the hand-over, and how it ended."""
    P = po.path
    pts = np.array([(x, z) for (_, x, z, _) in src.path]) if src.path else np.zeros((0, 2))
    t = np.array([q[0] for q in src.path]) if src.path else np.zeros(0)
    ev = dict(po.events)
    t_hand = ev.get("handover", math.inf)
    t_pit = ev.get("pit exit", math.inf)
    m = (t >= t_pit) & (t < t_hand)
    err = []
    idx = None
    for q in pts[m]:
        i, _, lat, _ = P.poly.project(q, idx)
        idx = i
        err.append(abs(lat))
    err = np.array(err) if err else np.zeros(1)
    # Ignore the first 2 s from a standstill (the car may start off the path).
    settled = err[int(2 * RATE_HZ):] if len(err) > 2 * RATE_HZ else err
    # The hand-over: offset from the racing line and steering steps from the
    # blend's start until 3 s after it.
    tr = np.array(s.trace) if s.trace else np.zeros((0, 9))
    t_rl = ev.get("rl", math.inf)
    hm = (tr[:, 0] >= t_hand - 1.0 / RATE_HZ) & (tr[:, 0] <= t_hand + HANDOVER_S + 3.0) if len(tr) else np.zeros(0, bool)
    hand = dict(rl_s=round(float(tr[-1, 0] - t_rl), 1) if t_rl < math.inf and len(tr) else None,
                max_line_off_m=round(float(np.abs(tr[hm, 2]).max()), 2) if hm.any() else None,
                max_steer_step=round(float(np.abs(np.diff(tr[hm, 3])).max()), 3) if hm.sum() > 1 else None)
    return dict(reason=s.reason, phases=[p for p, _ in po.events], handover=hand, pit_exit_s=round(float(min(t_hand, t[-1] if len(t) else 0) - t_pit), 1) if t_pit < math.inf else None,
                handover_at_m=None if po.handover_at is None else round(po.handover_at, 1), max_err_m=round(float(err.max()), 3),
                max_err_settled_m=round(float(settled.max()), 3), mean_err_m=round(float(err.mean()), 3), driven=s.driven,
                speed_at_handover=round(float(np.interp(t_hand, t, [q[3] for q in src.path])), 1) if t_hand < math.inf and len(t) else None)


# ---------------------------------------------------------------- replaying recorded departures (open loop)


def demo_snapshots(d: Demo, game: str, track: str, layout: str, car: str, in_pit=lambda x, z: False, rate: float = RATE_HZ) -> list[dict]:
    """One recorded departure as the /api/live snapshots the game would have sent."""
    tu = np.arange(d.t[0], d.t[-1], 1.0 / rate)
    ok = np.concatenate([[True], np.diff(d.t) > 0])
    col = lambda a: np.interp(tu, d.t[ok], a[ok])
    x, z, v = col(d.xz[:, 0]), col(d.xz[:, 1]), col(d.v)
    vx, vz = np.gradient(x) * rate, np.gradient(z) * rate
    hd = np.unwrap(np.arctan2(vz, vx))
    yaw = np.where(v > 5, np.gradient(hd) * rate, 0.0)
    out = []
    for i in range(len(tu)):
        pit = bool(in_pit(x[i], z[i]))
        out.append(dict(game=game, connected=True, age_ms=12, statics=dict(track=track, track_config=layout, car=car),
                        physics=dict(speed_kmh=float(v[i]), gas=float(col(d.gas)[i]), brake=float(col(d.brake)[i]), steer=float(col(d.steer)[i]),
                                     tyres_out=0, angular_vel=[0.0, float(yaw[i]), 0.0], velocity=[float(vx[i]), 0.0, float(vz[i])]),
                        graphics=dict(status=2, is_in_pit=0, coords=[float(x[i]), 0.0, float(z[i])]),
                        cars=dict(player=0, cars=[dict(index=0, ai=False, in_pitlane=pit, x=float(x[i]), z=float(z[i]))])))
    return out


def replay_follow(path: PitPath, d: Demo) -> dict:
    """The follower fed one recorded departure frame by frame (its commands go
    nowhere): how far the driver's car was from the path, and whether the follower
    steers the way he did."""
    from .drive import Frame

    fo = Follower(path)
    fo.reset()
    tu = np.arange(d.t[0], d.t[-1], 1.0 / RATE_HZ)
    ok = np.concatenate([[True], np.diff(d.t) > 0])
    col = lambda a: np.interp(tu, d.t[ok], a[ok])
    x, z, v, st = col(d.xz[:, 0]), col(d.xz[:, 1]), col(d.v), col(d.steer)
    vx, vz = np.gradient(x) * RATE_HZ, np.gradient(z) * RATE_HZ
    lat, mine, his = [], [], []
    for i in range(len(tu)):
        f = Frame(t=float(tu[i]), age_ms=12, status=2, in_pit=True, x=float(x[i]), z=float(z[i]), speed_kmh=float(v[i]), yaw_rate=0.0, tyres_out=0,
                  combo=path.combo, steer=float(st[i]), vx=float(vx[i]), vz=float(vz[i]))
        c = fo.command(f)
        if c.station >= path.length - 1 or path.src[int(np.clip(c.station, 0, len(path.src) - 1))] != 0:
            break
        lat.append(c.lateral)
        mine.append(c.steer)
        his.append(st[i])
    lat, mine, his = np.array(lat), np.array(mine), np.array(his)
    moving = np.abs(his) > 0.05
    return dict(laps=d.laps, frames=len(lat), max_off_m=round(float(np.abs(lat).max()), 3) if len(lat) else None,
                mean_off_m=round(float(np.abs(lat).mean()), 3) if len(lat) else None,
                steer_same_side=round(float((np.sign(mine[moving]) == np.sign(his[moving])).mean()), 3) if moving.any() else None)


def replay_session(path: PitPath, d: Demo, policy, key: tuple, max_s: float = 60.0, car_fit: dict | None = None):
    """One recorded departure played as live telemetry through drive.Session
    with --pit-start, into a fake pad: (session, sink, pitout). The car does
    what the driver did, not what the pad says (open loop)."""
    from . import drive as D

    pit_end = path.handover_from - 20.0
    snaps = demo_snapshots(d, *key, in_pit=lambda x, z: (lambda q: q[1] < pit_end and q[3] < 5.0)(path.poly.project((x, z))))
    clock = D.FakeClock()
    sink = D.FakeSink(clock)
    po = PitOut(path, log=lambda m: None, car_fit=car_fit)
    t0 = clock()
    s = D.Session(policy, D.ReplaySource(snaps, clock), sink, D.FakeArm(clock, t0 + 0.2), D.FakeWatch(clock), max_s=max_s,
                  clock=clock, sleep=clock.sleep, log=lambda m: None, pitout=po)
    s.run()
    return s, sink, po


def cmd_check(a):
    """Replay every departure (open loop) and drive the sim car along the path
    into the policy (closed loop)."""
    path = PitPath.load(a.pitout)
    out = dict(combo=path.combo, metres=round(path.length, 1), handover_from=path.handover_from, merge=path.meta.get("merge"))
    demos: list[Demo] = []
    if a.db:
        conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
        key = (path.meta["game"], path.meta["track"], path.meta["layout"], path.meta["car"])
        line = Polyline(np.asarray(path.meta["line"], float)) if path.meta.get("line") else None
        if a.data:
            line = find_line([Path(x) for x in a.data], path.combo, None, key)[0] or line
        demos = combo_demos(conn, key, line) if line is not None else []
        out["open_loop"] = [replay_follow(path, d) for d in demos]
    from . import drive as D

    fit = model_fit(a.model, path.combo)
    if a.model:
        data = a.data[0] if a.data else D.find_data(Path(a.model), path.combo, Path(a.model).parent)
        policy = D.load_policy(Path(a.model), Path(data), path.combo)
    else:
        policy = _line_keeper(path)
    if a.db and demos:
        out["replay"] = []
        for d in combo_demos(conn, key, line, tail_s=10.0):
            s, sink, po = replay_session(path, d, policy, key, car_fit=fit)
            out["replay"].append(dict(laps=d.laps, reason=s.reason, phases=[p for p, _ in po.events], driven=s.driven,
                                      handover_at_m=None if po.handover_at is None else round(po.handover_at, 1)))
    out["closed_loop"] = []
    for gain in (1.0, 0.8, 1.25):
        s, src, po = sim_drive(path, policy, true_gain=gain, max_s=a.max_s, car_fit=fit)
        out["closed_loop"].append(dict(true_gain_x=gain, **sim_report(s, src, po)))
    print(json.dumps(out, indent=1))


def _line_keeper(path: PitPath):
    """A stand-in for the policy when no model is given: holds speed and steers
    against the offset (enough to see the hand-over)."""
    from . import drive as D

    line = D.Line(np.asarray(path.meta.get("line") or path.p, float), np.zeros(len(path.meta.get("line") or path.p)))
    norm = dict(mu=[0.0] * 23, sd=[1.0] * 23, steer_mu=0.0, steer_sd=0.1)
    return D.Policy(lambda h: np.array([-h[-1, 1] * 2.0, 0.5, -3.0]), norm, path.combo, line)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("extract", help="the driver's pit exits -> <out>/<combo>.pitout.json")
    p.add_argument("--db", required=True, help="a COPY of laptrace.db")
    p.add_argument("--data", nargs="*", default=[], help="dataset dirs with <combo>.npz (the policy's line) and .edges.json")
    p.add_argument("--server", help="read /api/track-edges here for combos without a dataset (read only)")
    p.add_argument("--out", required=True, help="e.g. ~/laptrace-ml/models/2026-12-02-pitout")
    p.add_argument("--combo", nargs="*", help="only these combo ids")
    p.add_argument("--pit-limit-kmh", type=float, default=DEFAULT_PIT_LIMIT_KMH)
    p.set_defaults(fn=cmd_extract)
    p = sub.add_parser("check", help="replay the departures and drive a simulated car along the path")
    p.add_argument("pitout", type=Path)
    p.add_argument("--db", help="a COPY of laptrace.db (open-loop replay of each departure)")
    p.add_argument("--data", nargs="*", default=[])
    p.add_argument("--model", help="a <combo>.rl.pt to hand over to (default: a line keeper)")
    p.add_argument("--max-s", type=float, default=40.0)
    p.set_defaults(fn=cmd_check)
    a = ap.parse_args(argv)
    a.fn(a)


if __name__ == "__main__":
    main()
