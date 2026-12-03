"""Python port of crates/server/src/simlap.rs (#97): the simulated lap from the car's learned limits.

A line-by-line port, in float32 like the Rust, of: resample, the closed
smoothing, curvature, prepare_line, profile, learn (the envelope), corner_limit,
the friction ellipse, speed_profile, simulate and compute (which laps, which
line, the faster sim kept). `check_simlap.py` compares it with the Rust on the
same database: the envelope tables, the lap time and the speed at every point.

The RL environment (env.py) uses the envelope learnt here as the car's limits.
"""

from __future__ import annotations

import sqlite3
import zlib
from dataclasses import dataclass

import numpy as np

F = np.float32
STEP_M = F(2.0)
SMOOTH_PTS = 5
CHORD_PTS = 3
BIN_KMH = F(10.0)
BINS = 40
HOLD_S = F(0.5)
ENV_PCT = F(0.95)
MIN_BIN = 5
COMBINE = [F(2.0), F(2.5), F(3.0), F(3.5), F(4.0)]
COMBINE_OUT = F(0.03)
SKIP_LINE_M = F(30.0)
MAX_ACC = F(60.0)
OUTLIER = F(1.3)
OUTLIER_PCT = F(0.95)
OUTLIER_MIN = 20
MIN_CORNER_ACC = F(3.0)
MAX_JUMP_M = F(40.0)

FIELDS = ["t_ms", "pos", "speed_kmh", "gas", "brake", "steer", "gear", "rpm", "x", "y", "z", "tyres_out"]
COL = {f: i for i, f in enumerate(FIELDS)}


def rround(x) -> int:
    """Rust's f32::round: half away from zero."""
    x = float(x)
    return int(np.floor(x + 0.5)) if x >= 0 else -int(np.floor(-x + 0.5))


def decode_columns(blob: bytes) -> np.ndarray:
    """(12, n) float32 columns, as recorder::decode_columns."""
    raw = zlib.decompress(blob[4:], -15) if blob[:4] == b"LZ1\0" else blob
    n = len(raw) // 48
    return np.frombuffer(raw[: n * 48], dtype="<f4").reshape(n, 12).T.copy()


# ---------------------------------------------------------------- geometry


def resample(x, z, extra, step):
    x = np.asarray(x, F)
    z = np.asarray(z, F)
    m = min(len(x), len(z))
    keep = ~((x[:m] == 0) & (z[:m] == 0))
    e = np.asarray(extra, F)[:m] if extra is not None else np.zeros(m, F)
    px, pz, pe = x[:m][keep], z[:m][keep], e[keep]
    if len(px) < 4:
        return None
    px, pz, pe = np.append(px, px[0]), np.append(pz, pz[0]), np.append(pe, pe[0])
    dx, dz = px[1:] - px[:-1], pz[1:] - pz[:-1]
    d = np.sqrt(dx * dx + dz * dz).astype(F)
    if (d > MAX_JUMP_M).any():
        return None
    cum = np.concatenate([[F(0)], np.cumsum(d, dtype=F)]).astype(F)
    total = cum[-1]
    n = rround(total / F(step))
    if n < 10:
        return None
    h = F(total / F(n))
    ox, oz, oe = np.empty(n, F), np.empty(n, F), np.empty(n, F)
    j = 0
    for k in range(n):
        s = F(F(k) * h)
        while j + 2 < len(cum) and cum[j + 1] < s:
            j += 1
        seg = F(cum[j + 1] - cum[j])
        t = F(min(max(F((s - cum[j]) / seg), F(0)), F(1))) if seg > 0 else F(0)
        ox[k] = px[j] + (px[j + 1] - px[j]) * t
        oz[k] = pz[j] + (pz[j + 1] - pz[j]) * t
        oe[k] = pe[j] + (pe[j + 1] - pe[j]) * t
    return ox, oz, oe, h


def smooth_closed(v, half):
    v = np.asarray(v, F)
    n = len(v)
    if n == 0 or half == 0:
        return v.copy()
    acc = np.zeros(n, F)
    idx = np.arange(n)
    for k in range(2 * half + 1):
        acc = (acc + v[(idx + n + k - half) % n]).astype(F)
    return (acc / F(2 * half + 1)).astype(F)


def curvature(x, z):
    n = len(x)
    k = max(min(CHORD_PTS, n // 3), 1)
    i = np.arange(n)
    a, c = (i + n - k) % n, (i + k) % n
    ax, az, bx, bz, cx, cz = x[a], z[a], x, z, x[c], z[c]
    ab = np.sqrt((bx - ax) ** 2 + (bz - az) ** 2)
    bc = np.sqrt((cx - bx) ** 2 + (cz - bz) ** 2)
    ca = np.sqrt((ax - cx) ** 2 + (az - cz) ** 2)
    cross = np.abs((bx - ax) * (cz - az) - (bz - az) * (cx - ax))
    den = ab * bc * ca
    with np.errstate(divide="ignore", invalid="ignore"):
        out = np.where(den < F(1e-6), F(0), F(2) * cross / den)
    return out.astype(F)


@dataclass
class Line:
    step: np.float32
    x: np.ndarray
    z: np.ndarray
    kappa: np.ndarray


def smoothed(rx, rz, step) -> Line:
    sx = smooth_closed(smooth_closed(rx, SMOOTH_PTS), SMOOTH_PTS)
    sz = smooth_closed(smooth_closed(rz, SMOOTH_PTS), SMOOTH_PTS)
    return Line(step, sx, sz, smooth_closed(curvature(sx, sz), CHORD_PTS))


def prepare_line(x, z) -> Line | None:
    r = resample(x, z, None, STEP_M)
    return None if r is None else smoothed(r[0], r[1], r[3])


@dataclass
class Profile:
    step: np.float32
    x: np.ndarray
    z: np.ndarray
    v: np.ndarray
    ay: np.ndarray
    ax: np.ndarray


def profile(x, z, speed_kmh) -> Profile | None:
    r = resample(x, z, speed_kmh, STEP_M)
    if r is None:
        return None
    rx, rz, rs, h = r
    line = smoothed(rx, rz, h)
    n = len(rs)
    raw = (rs / F(3.6)).astype(F)
    v = np.empty(n, F)
    for i in range(n):
        lo, hi = max(i - 3, 0), min(i + 3, n - 1)
        s = F(0)
        for j in range(lo, hi + 1):
            s = F(s + raw[j])
        v[i] = s / F(hi - lo + 1)
    ax = np.empty(n, F)
    for i in range(n):
        lo, hi = max(i - 1, 0), min(i + 1, n - 1)
        ax[i] = F(0) if hi == lo else (v[hi] * v[hi] - v[lo] * v[lo]) / (F(2) * h * F(hi - lo))
    ay = (v * v * line.kappa).astype(F)
    return Profile(h, line.x, line.z, v, ay, ax)


# ---------------------------------------------------------------- envelope


@dataclass
class Envelope:
    bin_kmh: np.float32
    lat: np.ndarray
    brake: np.ndarray
    accel: np.ndarray
    vmax: np.float32
    combine: np.float32

    def _idx(self, v):
        i = (np.maximum(np.asarray(v, F), F(0)) * F(3.6) / self.bin_kmh).astype(np.int64)
        return np.minimum(i, len(self.lat) - 1)

    def lat_at(self, v):
        return self.lat[self._idx(v)]

    def brake_at(self, v):
        return self.brake[self._idx(v)]

    def accel_at(self, v):
        a = self.accel[self._idx(v)]
        return np.where(np.asarray(v) >= self.vmax, F(0), a).astype(F) if np.ndim(v) else (F(0) if v >= self.vmax else a)

    def to_json(self):
        return dict(bin_kmh=float(self.bin_kmh), lat=self.lat.tolist(), brake=self.brake.tolist(), accel=self.accel.tolist(), vmax=float(self.vmax), combine=float(self.combine))

    @staticmethod
    def from_json(d):
        return Envelope(F(d["bin_kmh"]), np.array(d["lat"], F), np.array(d["brake"], F), np.array(d["accel"], F), F(d["vmax"]), F(d["combine"]))


def held(v, speed, step):
    n = len(v)
    out = np.empty(n, F)
    for i in range(n):
        half = max(int(np.ceil(F(HOLD_S / F(2) * speed[i] / step))), 1)
        out[i] = v[max(i - half, 0) : min(i + half, n - 1) + 1].min()
    return out


def fill(vals):
    known = [i for i, v in enumerate(vals) if v is not None]
    if not known:
        return None
    first, last = known[0], known[-1]
    out = []
    for i, v in enumerate(vals):
        if v is not None:
            out.append(F(v))
        elif i < first:
            out.append(F(vals[first]))
        elif i > last:
            out.append(F(vals[last]))
        else:
            lo = max(k for k in known if k < i)
            hi = min(k for k in known if k > i)
            k = F(F(i - lo) / F(hi - lo))
            out.append(F(F(vals[lo]) * (F(1) - k) + F(vals[hi]) * k))
    return np.array(out, F)


def smooth_bins(v):
    n = len(v)
    return np.array([(v[max(i - 1, 0)] + F(2) * v[i] + v[min(i + 1, n - 1)]) / F(4) for i in range(n)], F)


def non_increasing(v, w):
    blocks = []
    for x, wx in zip(v, w):
        blocks.append([F(x), F(max(wx, F(1e-3))), 1])
        while len(blocks) > 1 and blocks[-2][0] < blocks[-1][0]:
            b, a = blocks.pop(), blocks.pop()
            wt = F(a[1] + b[1])
            blocks.append([F((a[0] * a[1] + b[0] * b[1]) / wt), wt, a[2] + b[2]])
    return np.array([m for m, _, k in blocks for _ in range(k)], F)


def non_decreasing(v, w):
    return non_increasing(np.asarray(v)[::-1], np.asarray(w)[::-1])[::-1].copy()


def pct_index(n, p):
    return rround(F(F(n - 1) * p))


def learn(laps: list[Profile]) -> Envelope | None:
    lat = [[] for _ in range(BINS)]
    brk = [[] for _ in range(BINS)]
    acc = [[] for _ in range(BINS)]
    vmax = F(0)
    count = 0
    held_laps = []
    for p in laps:
        dec = np.maximum(-p.ax, F(0)).astype(F)
        fwd = np.maximum(p.ax, F(0)).astype(F)
        held_laps.append((held(p.ay, p.v, p.step), held(dec, p.v, p.step), held(fwd, p.v, p.step)))

    def skip(p, i):
        edge = int(SKIP_LINE_M / p.step)
        return i < edge or i + edge >= len(p.v)

    for p, (ay, dec, fwd) in zip(laps, held_laps):
        for i in range(len(p.v)):
            v = p.v[i]
            if v < 5.0 or skip(p, i) or ay[i] > MAX_ACC or dec[i] > MAX_ACC or fwd[i] > MAX_ACC:
                continue
            count += 1
            vmax = max(vmax, v)
            b = min(int(v * F(3.6) / BIN_KMH), BINS - 1)
            if ay[i] > MIN_CORNER_ACC:
                lat[b].append(ay[i])
            if dec[i] > 1.0:
                brk[b].append(dec[i])
            elif fwd[i] > F(0.2):
                acc[b].append(fwd[i])
    if count < 100:
        return None

    def pick(bins, trend):
        caps = []
        for b in range(BINS):
            pool = sorted(x for bb in bins[max(b - 1, 0) : min(b + 1, BINS - 1) + 1] for x in bb)
            caps.append(F(pool[pct_index(len(pool), OUTLIER_PCT)] * OUTLIER) if len(pool) >= OUTLIER_MIN else None)
        caps = fill(caps)
        if caps is None:
            return None
        weight, top = [], []
        for b, cap in zip(bins, caps):
            ok = sorted(x for x in b if x <= cap)
            weight.append(F(len(ok)))
            top.append(ok[pct_index(len(ok), ENV_PCT)] if len(ok) >= MIN_BIN else None)
        v = fill(top)
        if v is None:
            return None
        if trend == "rising":
            v = non_decreasing(v, weight)
        elif trend == "falling":
            v = non_increasing(v, weight)
        return smooth_bins(v)

    lat_t = pick(lat, "free")
    brake_t = pick(brk, "rising")
    accel_t = pick(acc, "falling")
    if lat_t is None or brake_t is None or accel_t is None:
        return None
    for b in range(BINS):
        if F(b) * BIN_KMH / F(3.6) > vmax:
            accel_t[b] = F(0)
    env = Envelope(BIN_KMH, lat_t, brake_t, accel_t, F(vmax), F(2.0))
    used = []
    for p, (ay, dec, fwd) in zip(laps, held_laps):
        for i in range(len(p.v)):
            v = p.v[i]
            if v < 5.0 or skip(p, i):
                continue
            rl = min(ay[i] / max(env.lat_at(v), F(0.1)), F(1))
            rx = min(dec[i] / max(env.brake_at(v), F(0.1)) if dec[i] > 0 else fwd[i] / max(env.accel_at(v), F(0.1)), F(1))
            if rl > F(0.2) and rx > F(0.2):
                used.append((rl, rx))
    used = np.array(used, F).reshape(-1, 2)
    env.combine = COMBINE[-1]
    for q in COMBINE:
        out = int(((used[:, 0] ** q + used[:, 1] ** q) > F(1.01)).sum())
        if out <= COMBINE_OUT * F(len(used)):
            env.combine = q
            break
    return env


# ---------------------------------------------------------------- simulation


def corner_limit(env: Envelope, kappa: float) -> np.float32:
    kappa = F(kappa)
    if kappa < F(1e-6):
        return env.vmax

    def ok(v):
        return F(v * v * kappa) <= env.lat_at(v)

    if ok(env.vmax):
        return env.vmax
    v = env.vmax
    while v > 1.0 and not ok(v):
        v = F(v - F(0.25))
    if v <= 1.0:
        return F(1.0)
    lo, hi = v, F(min(F(v + F(0.25)), env.vmax))
    for _ in range(12):
        m = F((lo + hi) / F(2))
        if ok(m):
            lo = m
        else:
            hi = m
    return lo


def ellipse(env: Envelope, v, kappa):
    lat = max(env.lat_at(v), F(0.1))
    p = env.combine
    used = min(F(v * v * kappa / lat), F(1))
    return F(F(max(F(1) - F(used**p), F(0))) ** F(F(1) / p))


def speed_profile(kappa, step, env, closed, v0, floor=None):
    n = len(kappa)
    if n == 0:
        return np.zeros(0, F)
    if floor is not None and len(floor) != n:
        floor = None
    low = (lambda i: floor[i]) if floor is not None else (lambda i: F(0))
    cache = {}

    def climit(k):
        if k not in cache:
            cache[k] = corner_limit(env, k)
        return cache[k]

    vlim = np.array([max(climit(float(kappa[i])), low(i)) for i in range(n)], F)
    start = int(np.argmin(vlim)) if closed else 0
    m = n + 1 if closed else n
    at = lambda i: (start + i) % n
    step = F(step)
    back = np.zeros(m, F)
    back[m - 1] = vlim[at(m - 1)]
    for i in range(m - 2, -1, -1):
        v = back[i + 1]
        dec = F(env.brake_at(v) * ellipse(env, v, kappa[at(i + 1)]))
        back[i] = max(min(vlim[at(i)], F(np.sqrt(F(v * v + F(2) * step * dec)))), low(at(i)))
    fwd = np.zeros(m, F)
    fwd[0] = vlim[at(0)] if closed else min(F(v0), back[0])
    for i in range(m - 1):
        v = fwd[i]
        a = F(env.accel_at(v) * ellipse(env, v, kappa[at(i)]))
        fwd[i + 1] = max(min(back[i + 1], F(np.sqrt(F(v * v + F(2) * step * a)))), low(at(i + 1)))
    out = np.zeros(n, F)
    for i in range(n):
        out[at(i)] = fwd[i]
    return out


@dataclass
class SimLap:
    line: Line
    v: np.ndarray
    t: np.ndarray
    lap_s: float
    gas: np.ndarray
    brake: np.ndarray


def simulate(line: Line, env: Envelope, floor=None) -> SimLap:
    n = len(line.kappa)
    h = line.step
    v = speed_profile(line.kappa, h, env, True, 0.0, floor)
    t = np.zeros(n, F)
    gas, brake = np.zeros(n, F), np.zeros(n, F)
    for i in range(n):
        j = (i + 1) % n
        dt = F(F(2) * h / max(F(v[i] + v[j]), F(0.1)))
        if j != 0:
            t[j] = F(t[i] + dt)
        a = F((v[j] * v[j] - v[i] * v[i]) / (F(2) * h))
        if a < -0.5:
            brake[i] = min(max(-a / max(env.brake_at(v[i]), F(0.1)), 0.0), 1.0)
        elif v[i] >= F(0.99) * env.vmax:
            gas[i] = 1.0
        else:
            gas[i] = min(max(max(a, F(0)) / max(env.accel_at(v[i]), F(0.1)), 0.3), 1.0)
    last = n - 1
    lap_s = float(F(t[last] + F(2) * h / max(F(v[last] + v[0]), F(0.1))))
    return SimLap(line, v, t, lap_s, gas, brake)


# ---------------------------------------------------------------- compute (as simlap::compute)


def valid_laps(conn: sqlite3.Connection, game, track, layout, car):
    return conn.execute(
        """SELECT id, lap_ms, samples FROM laps
           WHERE game = ? AND track = ? AND layout = ? AND car = ? AND valid = 1 AND kind = 'timed' AND source = 'player' AND excluded = 0""",
        (game, track, layout, car),
    ).fetchall()


def xyz(cols):
    return cols[COL["x"]], cols[COL["z"]], cols[COL["speed_kmh"]]


@dataclass
class Result:
    env: Envelope
    sim: SimLap
    line_kind: str
    laps_used: int
    pb_ms: int | None
    pb_id: int | None
    sims: dict  # kind -> SimLap (both candidates)


def compute(conn, game, track, layout, car, ai_center=None) -> Result | None:
    """As simlap::compute. `ai_center`: the game's AI line ([[x, z], ...], AC's
    fast_lane.ai — the `center` of /api/track-edges when it is not approx), or None."""
    profiles, best = [], None
    for lid, ms, blob in valid_laps(conn, game, track, layout, car):
        cols = decode_columns(blob)
        p = profile(*xyz(cols))
        if p is not None:
            profiles.append(p)
        if best is None or ms < best[0]:
            best = (ms, cols, lid)
    env = learn(profiles)
    if env is None:
        return None
    sims = {}
    if game == "ac" and ai_center is not None:
        c = np.asarray(ai_center, F)
        line = prepare_line(c[:, 0], c[:, 1])
        if line is not None:
            sims["ai"] = simulate(line, env, None)
    if best is not None:
        x, z, s = xyz(best[1])
        line, prof = prepare_line(x, z), profile(x, z, s)
        if line is not None and prof is not None:
            sims["lap"] = simulate(line, env, prof.v)
    if not sims:
        return None
    kind = min(sims, key=lambda k: sims[k].lap_s)  # Rust's min_by keeps the first of equals: "ai"
    return Result(env, sims[kind], kind, len(profiles), best[0] if best else None, best[2] if best else None, sims)
