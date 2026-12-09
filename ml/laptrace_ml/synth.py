"""Made-up tracks for the generic driver (generic.py, 2026-12-08).

Three real MX-5 tracks with good edges are not enough to learn to read a track
rather than remember one. A synthetic track is a random closed curve: control
points round a circle (random angles and radii), joined by a periodic
Catmull-Rom spline, resampled every metre; then a random width (3.5-7 m each
side, varying along the lap) and gentle hills (a closed height profile). It is
rejected when a corner is tighter than MIN_RADIUS_M or the road crosses itself.

The car is a real track's: its envelope, steering fit and dynamic car (the
donor). The sim drives it like any other env.Track; the TrackingDriver teaches
on it from simlap's speeds, so no laps of the driver are needed.
"""

from __future__ import annotations

import copy

import numpy as np

from .env import Track, path_curvature

MIN_RADIUS_M = 18.0
MIN_GAP_M = 25.0  # parts of the road further apart along the lap must stay this far apart


def _catmull(pts: np.ndarray, per: int = 40) -> np.ndarray:
    n = len(pts)
    out = []
    for i in range(n):
        p0, p1, p2, p3 = pts[(i - 1) % n], pts[i], pts[(i + 1) % n], pts[(i + 2) % n]
        t = np.linspace(0, 1, per, endpoint=False)[:, None]
        out.append(0.5 * ((2 * p1) + (-p0 + p2) * t + (2 * p0 - 5 * p1 + 4 * p2 - p3) * t**2 + (-p0 + 3 * p1 - 3 * p2 + p3) * t**3))
    return np.concatenate(out)


def _resample(c: np.ndarray, step=1.0) -> np.ndarray:
    seg = np.hypot(*np.diff(np.vstack([c, c[:1]]), axis=0).T)
    s = np.concatenate([[0], np.cumsum(seg)])
    L = s[-1]
    q = np.arange(0, L - step / 2, step)
    cc = np.vstack([c, c[:1]])
    return np.stack([np.interp(q, s, cc[:, 0]), np.interp(q, s, cc[:, 1])], 1)


def _smooth_periodic(n: int, rng, k: int, amp: float) -> np.ndarray:
    """A smooth closed profile: a few random Fourier terms."""
    t = np.arange(n) / n * 2 * np.pi
    y = np.zeros(n)
    for j in range(1, k + 1):
        y += rng.normal(0, amp / j) * np.cos(j * t + rng.uniform(0, 2 * np.pi))
    return y


def curvature_closed(p: np.ndarray) -> np.ndarray:
    """path_curvature on a closed line (wrapped so the ends are right)."""
    w = 20
    q = np.vstack([p[-w:], p, p[:w]])
    return path_curvature(q[:, 0], q[:, 1])[w:-w]


def geometry(seed: int):
    """(p (n, 2), curv) of a random closed track, or None when rejected."""
    rng = np.random.default_rng(seed)
    k = int(rng.integers(7, 15))
    R = rng.uniform(220, 520)
    ang = np.sort(rng.uniform(0, 2 * np.pi, k))
    ang = ang + np.linspace(0, 2 * np.pi, k, endpoint=False) * 0.5 - ang * 0.5  # keep them spread out
    rad = R * (1 + rng.uniform(-0.45, 0.35, k))
    pts = np.stack([np.cos(ang) * rad, np.sin(ang) * rad], 1)
    p = _resample(_catmull(pts))
    n = len(p)
    if not 1500 <= n <= 5000:
        return None
    curv = curvature_closed(p)
    if np.abs(curv).max() > 1 / MIN_RADIUS_M:
        return None
    # The road must not come back near itself (crossings, hairpins folding over).
    sub = p[::5]
    d = np.hypot(sub[:, None, 0] - sub[None, :, 0], sub[:, None, 1] - sub[None, :, 1])
    i = np.arange(len(sub))
    along = np.abs(i[:, None] - i[None, :]) * 5
    along = np.minimum(along, n - along)
    if (d[along > 4 * MIN_GAP_M] < MIN_GAP_M).any():
        return None
    return p, curv


def make(seed: int, donor: Track, tries: int = 200) -> Track:
    """A synthetic env.Track (combo "synth-<seed>") with the donor's car."""
    for t in range(tries):
        g = geometry(seed * 1000 + t)
        if g is not None:
            break
    else:
        raise RuntimeError(f"no valid synthetic track for seed {seed}")
    from .data import RefLine

    ref = RefLine(g[0], "synthetic")  # the same resampling, smoothing and curvature as a real track's line
    p, curv = ref.p, ref.curv
    rng = np.random.default_rng(seed)
    n = len(p)
    tr = object.__new__(Track)
    tr.combo = f"synth-{seed}"
    tr.info = dict(game="synth", track=f"synth-{seed}", layout="", car=donor.info["car"], laps=[])
    tr.p, tr.curv, tr.n, tr.length = p, curv, n, float(n)
    tg = np.roll(p, -1, 0) - np.roll(p, 1, 0)
    tg /= np.linalg.norm(tg, axis=1, keepdims=True)
    tr.t = tg
    tr.left = np.stack([tg[:, 1], -tg[:, 0]], 1)
    base = rng.uniform(4.0, 6.0)
    tr.wl = np.clip(base + _smooth_periodic(n, rng, 6, 0.8), 3.5, 7.0)
    tr.wr = np.clip(base + _smooth_periodic(n, rng, 6, 0.8), 3.5, 7.0)
    tr.edges_approx, tr.edges_source = False, "synthetic"
    h = _smooth_periodic(n, rng, 5, rng.uniform(0.0, 6.0))  # heights (m)
    tr.grade = np.clip((np.roll(h, -1) - np.roll(h, 1)) / 2.0, -0.12, 0.12)
    tr.env, tr.fit, tr.dyn = donor.env, donor.fit, copy.deepcopy(donor.dyn)
    tr.floor_ay, tr.floor_v = np.zeros(n), np.zeros(n)
    from .env import simlap_speed

    v = simlap_speed(tr)
    lap_s = float(np.sum(1.0 / np.maximum(v, 1.0)))
    tr.laps = {0: dict(meta=dict(k=0, lap_ms=int(lap_s * 1000), valid=True))}
    tr.best_k = 0
    st = np.arange(0, n, 5, dtype=float)
    vv = v[st.astype(int)] * 0.85
    tr.starts = np.stack([st, np.zeros_like(st), np.zeros_like(st), vv, np.zeros_like(st)], 1)
    tr.starts = tr.starts[tr.starts[:, 3] > 5]
    i0 = int(np.argmin(np.abs(curv)))  # start the evaluation lap on the straightest metre
    tr.eval_start = lambda: [float(i0), 0.0, 0.0, float(v[i0] * 0.85), 0.0]
    return tr
