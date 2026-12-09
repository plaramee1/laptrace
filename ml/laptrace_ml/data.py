"""Dataset builder: laptrace laps -> per-combo training arrays.

Reads a COPY of the laptrace SQLite database (never the live one), decodes each
lap's samples (recorder::FIELDS, 12 little-endian f32 per sample, deflate after
the "LZ1\\0" prefix), puts every sample on the track's reference line and writes
one .npz per track/car combo.

Reference line: the centre of GET /api/track-edges from the laptrace server
(AC: the game's fast_lane.ai; EVO/ACC: built from driven laps), cached as JSON
next to the dataset. With --no-edges, or when the server has none, the mean of
the training laps' own paths is used instead.

Per sample (resampled to a uniform RATE_HZ on lap time):
  state    speed (m/s), offset from the line (m, + = driver's left),
           heading error vs the line (rad, + = pointing left of it)
  ahead    line curvature (1/m, + = left turn) at N_AHEAD points every
           STEP_AHEAD_M metres from the car's station
  target   steer, gas, brake (as the game reports them)
  station  metres along the line (for per-corner and braking-point evaluation)
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import urllib.parse
import urllib.request
import zlib
from pathlib import Path

import numpy as np

FIELDS = ["t_ms", "pos", "speed_kmh", "gas", "brake", "steer", "gear", "rpm", "x", "y", "z", "tyres_out"]
COL = {f: i for i, f in enumerate(FIELDS)}
MAGIC = b"LZ1\0"
RATE_HZ = 30
N_AHEAD = 20
STEP_AHEAD_M = 10.0  # 20 x 10 m = the next 200 m

# What the car is doing, not only where it is (#377): yaw rate (rad/s, + = left), lateral and
# longitudinal acceleration (m/s^2, body frame, + = left / forward), the steering applied, and
# the slide = yaw rate - lateral acceleration / speed (the nose turning faster than the path:
# + = rotating left past the path). AC sends these as physics.angular_vel[1], acc_g[0] * g and
# acc_g[2] * g (signs checked against the path on a live drive, 2026-12-07). A model whose
# input is BASE_OBS + len(DYN_OBS) wide gets them after the base inputs.
BASE_OBS = 3 + N_AHEAD
DYN_OBS = ("yaw", "ay", "ax", "steer", "slide")
DYN_SD = (0.5, 8.0, 6.0, None, 0.1)  # input scales; steer uses the model's own steer_mu / steer_sd
DYN_NOISE = (0.02, 0.3, 0.3)  # yaw rad/s, ay, ax m/s^2 (1 sd)
G_ACC = 9.81


def dyn_raw(yaw: float, ay: float, ax: float, steer: float, v: float) -> np.ndarray:
    """The DYN_OBS values, unnormalised (env.dyn_raw is the sim's torch twin)."""
    return np.array([yaw, ay, ax, steer, yaw - ay / max(v, 5.0)], dtype=np.float64)


def widen_norm(norm: dict) -> dict:
    """A 23-input model's norm extended with DYN_OBS's scales."""
    mu, sd = list(norm["mu"])[:BASE_OBS], list(norm["sd"])[:BASE_OBS]
    for name, scale in zip(DYN_OBS, DYN_SD):
        if name == "steer":
            mu.append(float(norm["steer_mu"]))
            sd.append(float(norm["steer_sd"]))
        else:
            mu.append(0.0)
            sd.append(float(scale))
    return dict(norm, mu=mu, sd=sd)


def has_dyn(norm_or_d) -> bool:
    """Does a model with this norm (or this many inputs) read DYN_OBS after the base inputs?"""
    d = norm_or_d if isinstance(norm_or_d, int) else len(norm_or_d["mu"])
    return d in (BASE_OBS + len(DYN_OBS), V2_BASE + len(DYN_OBS))


# Inputs v2, for a driver that is not tied to one track (generic.py, 2026-12-08): after the
# v1 inputs (speed, offset, heading error, curvature every 10 m for 200 m) come the road's
# width left and right of the line at WIDTH_AHEAD_M, and the curvature further on (FAR_N
# points every FAR_STEP_M from FAR_FROM_M: 230-500 m, enough to see a braking zone at
# 200+ km/h), then DYN_OBS. A v2 model's norm says obs="v2"; every v1 model is unchanged.
WIDTH_AHEAD_M = (0.0, 25.0, 50.0, 100.0)
FAR_N, FAR_STEP_M = 10, 30.0
FAR_FROM_M = N_AHEAD * STEP_AHEAD_M + FAR_STEP_M
V2_BASE = BASE_OBS + 2 * len(WIDTH_AHEAD_M) + FAR_N  # 41


def is_v2(norm: dict) -> bool:
    return norm.get("obs") == "v2"


def v2_norm(steer_mu: float, steer_sd: float) -> dict:
    """Fixed input scales for a v2 model: one norm for every track (a per-track norm would tell
    the model which track it is on)."""
    mu = [30.0, 0.0, 0.0] + [0.0] * N_AHEAD + [5.0] * (2 * len(WIDTH_AHEAD_M)) + [0.0] * FAR_N
    sd = [12.0, 2.0, 0.1] + [0.02] * N_AHEAD + [2.5] * (2 * len(WIDTH_AHEAD_M)) + [0.02] * FAR_N
    for name, scale in zip(DYN_OBS, DYN_SD):
        mu.append(float(steer_mu) if name == "steer" else 0.0)
        sd.append(float(steer_sd) if name == "steer" else float(scale))
    return dict(obs="v2", mu=mu, sd=sd, steer_mu=float(steer_mu), steer_sd=float(steer_sd))


def v2_extra(curv_at, width_at, station, xp=np):
    """The v2 inputs after the v1 ones, for stations (N,): widths (N, 8: left, right at each
    WIDTH_AHEAD_M) and far curvature (N, FAR_N). `curv_at(s)` / `width_at(s)` -> (wl, wr) take arrays."""
    w = xp.asarray(WIDTH_AHEAD_M) if xp is np else None
    s = station[:, None]
    if xp is np:
        wl, wr = width_at(s + w[None, :])
        far = curv_at(s + (FAR_FROM_M + np.arange(FAR_N) * FAR_STEP_M)[None, :])
        return np.concatenate([np.stack([wl, wr], 2).reshape(len(station), -1), far], 1)
    import torch

    wo = torch.tensor(WIDTH_AHEAD_M, device=station.device, dtype=station.dtype)
    fo = FAR_FROM_M + torch.arange(FAR_N, device=station.device, dtype=station.dtype) * FAR_STEP_M
    wl, wr = width_at(s + wo[None, :])
    far = curv_at(s + fo[None, :])
    return torch.cat([torch.stack([wl, wr], 2).reshape(len(station), -1), far], 1)


REF_STEP_M = 1.0


def decode_samples(blob: bytes) -> np.ndarray:
    """(n, 12) float32 array in FIELDS order, as recorder::decode_columns."""
    raw = zlib.decompress(blob[4:], -15) if blob[:4] == MAGIC else blob
    n = len(raw) // 48
    return np.frombuffer(raw[: n * 48], dtype="<f4").reshape(n, 12).astype(np.float64)


def slug(s: str) -> str:
    return "".join(c if c.isalnum() else "_" for c in s).strip("_").lower()


def combo_id(game: str, track: str, layout: str, car: str) -> str:
    return "-".join(slug(p) for p in (game, track, layout or "default", car))


def top_combos(conn: sqlite3.Connection, n: int) -> list[tuple[str, str, str, str, int]]:
    q = """select game, track, layout, car, count(*) from laps
           where source='player' and kind='timed' and excluded=0
           group by 1,2,3,4 order by 5 desc limit ?"""
    return [tuple(r) for r in conn.execute(q, (n,))]


def load_laps(conn, game, track, layout, car):
    """Timed player laps of one combo, junk laps (aborted, joined late) dropped."""
    rows = conn.execute(
        """select id, lap_ms, valid, recorded_at, samples from laps
           where source='player' and kind='timed' and excluded=0
             and game=? and track=? and layout=? and car=? order by recorded_at""",
        (game, track, layout, car),
    ).fetchall()
    laps = [dict(id=r[0], lap_ms=r[1], valid=bool(r[2]), recorded_at=r[3], s=decode_samples(r[4])) for r in rows]
    if not laps:
        return []
    med = float(np.median([l["lap_ms"] for l in laps]))
    keep = []
    for l in laps:
        # A real lap: within a sane band of the median time and covering the lap.
        if not 0.85 * med <= l["lap_ms"] <= 1.25 * med or len(l["s"]) < 200:
            continue
        keep.append(l)
    return keep


# ---------------------------------------------------------------- reference line


def fetch_edges(server: str, game: str, track: str, layout: str) -> dict | None:
    url = f"{server}/api/track-edges?" + urllib.parse.urlencode(dict(game=game, track=track, layout=layout))
    try:
        with urllib.request.urlopen(url, timeout=15) as r:
            return json.load(r)
    except Exception:
        return None


def resample_closed(xz: np.ndarray, step: float) -> np.ndarray:
    """Closed polyline -> points every `step` metres along it."""
    pts = np.vstack([xz, xz[:1]])
    seg = np.hypot(*np.diff(pts, axis=0).T)
    keep = np.concatenate([[True], seg > 1e-3])
    pts = pts[keep]
    d = np.concatenate([[0.0], np.cumsum(np.hypot(*np.diff(pts, axis=0).T))])
    total = d[-1]
    s = np.arange(0.0, total, step)
    return np.stack([np.interp(s, d, pts[:, 0]), np.interp(s, d, pts[:, 1])], axis=1)


def smooth_circ(v: np.ndarray, half: int) -> np.ndarray:
    if half <= 0:
        return v
    k = np.ones(2 * half + 1) / (2 * half + 1)
    ext = np.concatenate([v[-half:], v, v[:half]])
    return np.convolve(ext, k, mode="valid")


class RefLine:
    """Closed reference line every REF_STEP_M metres with tangent, left normal, curvature."""

    def __init__(self, xz: np.ndarray, source: str):
        self.source = source
        p = resample_closed(np.asarray(xz, dtype=np.float64), REF_STEP_M)
        # A light smoothing of the points themselves; edge files are already smooth.
        p = np.stack([smooth_circ(p[:, 0], 3), smooth_circ(p[:, 1], 3)], axis=1)
        self.p = p
        self.n = len(p)
        self.length = self.n * REF_STEP_M
        t = np.roll(p, -1, axis=0) - np.roll(p, 1, axis=0)
        t /= np.linalg.norm(t, axis=1, keepdims=True)
        self.t = t
        # AC's world is left-handed: driver's left of forward (fx, fz) is (fz, -fx).
        self.left = np.stack([t[:, 1], -t[:, 0]], axis=1)
        heading = np.unwrap(np.arctan2(t[:, 1], t[:, 0]))
        dh = np.gradient(heading) / REF_STEP_M
        # Turning toward the driver's left decreases atan2(z, x) in this world,
        # so flip the sign: + curvature = left-hand corner.
        self.curv = -smooth_circ(dh, 10)

    def project(self, xz: np.ndarray, guess: np.ndarray | None = None) -> np.ndarray:
        """Index of the nearest line point for each (x, z); brute force in chunks."""
        out = np.empty(len(xz), dtype=np.int64)
        for a in range(0, len(xz), 512):
            q = xz[a : a + 512]
            d2 = ((q[:, None, :] - self.p[None, :, :]) ** 2).sum(-1)
            out[a : a + 512] = d2.argmin(1)
        return out

    def curv_at(self, station: np.ndarray) -> np.ndarray:
        idx = np.round(station / REF_STEP_M).astype(np.int64) % self.n
        return self.curv[idx]


def mean_path(laps: list[dict]) -> np.ndarray:
    """Average driven path: every lap resampled on normalized lap position."""
    grid = np.linspace(0, 1, 2000, endpoint=False)
    xs, zs = [], []
    for l in laps:
        s = l["s"]
        pos = np.unwrap(s[:, COL["pos"]] * 2 * np.pi) / (2 * np.pi)
        pos -= pos[0]
        order = np.argsort(pos)
        xs.append(np.interp(grid, pos[order], s[order, COL["x"]], period=1))
        zs.append(np.interp(grid, pos[order], s[order, COL["z"]], period=1))
    return np.stack([np.mean(xs, 0), np.mean(zs, 0)], axis=1)


# ---------------------------------------------------------------- features


def lap_features(lap: dict, ref: RefLine) -> dict:
    s = lap["s"]
    t = s[:, COL["t_ms"]] / 1000.0
    # Drop repeated/backward timestamps before resampling on time.
    ok = np.concatenate([[True], np.diff(t) > 0])
    s, t = s[ok], t[ok]
    tu = np.arange(t[0], t[-1], 1.0 / RATE_HZ)
    col = lambda name: np.interp(tu, t, s[:, COL[name]])
    x, z = col("x"), col("z")
    speed = col("speed_kmh") / 3.6
    gas, brake, steer = col("gas"), col("brake"), col("steer")
    xz = np.stack([x, z], axis=1)
    idx = ref.project(xz)
    rel = xz - ref.p[idx]
    offset = (rel * ref.left[idx]).sum(1)
    # Station: along-line distance, unwrapped so it rises through the lap.
    st = idx * REF_STEP_M + (rel * ref.t[idx]).sum(1)
    st = np.unwrap(st / ref.length * 2 * np.pi) / (2 * np.pi) * ref.length
    if st[0] > ref.length / 2:  # started just before the line's origin
        st = st - ref.length
    # Direction of travel from the path itself (the stored samples carry no yaw).
    vx, vz = np.gradient(x), np.gradient(z)
    vn = np.hypot(vx, vz) + 1e-9
    fx, fz = vx / vn, vz / vn
    tx, tz = ref.t[idx, 0], ref.t[idx, 1]
    lx, lz = ref.left[idx, 0], ref.left[idx, 1]
    head_err = np.arctan2(fx * lx + fz * lz, fx * tx + fz * tz)
    head_err = np.where(speed > 3, head_err, 0.0)
    ahead = np.stack([ref.curv_at(st + k * STEP_AHEAD_M) for k in range(N_AHEAD)], axis=1)
    state = np.stack([speed, offset, head_err], axis=1)
    target = np.stack([steer, gas, brake], axis=1)
    return dict(state=state, ahead=ahead, target=target, station=st, t=tu - tu[0], x=x, z=z)


def build(db: Path, out: Path, n_combos: int, server: str | None) -> list[dict]:
    out.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    manifest = []
    for game, track, layout, car, count in top_combos(conn, n_combos):
        laps = load_laps(conn, game, track, layout, car)
        cid = combo_id(game, track, layout, car)
        if len(laps) < 4:
            print(f"skip {cid}: only {len(laps)} usable laps")
            continue
        edges_path = out / f"{cid}.edges.json"
        edges = None
        if edges_path.exists():
            edges = json.loads(edges_path.read_text())
        elif server:
            edges = fetch_edges(server, game, track, layout)
            if edges:
                edges_path.write_text(json.dumps(edges))
        if edges and len(edges.get("center", [])) > 50:
            ref = RefLine(np.array(edges["center"]), "ai line" if not edges.get("approx") else "driven laps (server)")
        else:
            ref = RefLine(mean_path(laps), "mean of these laps")
        arrays, meta = {}, []
        for k, lap in enumerate(laps):
            f = lap_features(lap, ref)
            for name, v in f.items():
                arrays[f"lap{k}_{name}"] = v.astype(np.float32)
            meta.append(dict(k=k, id=lap["id"], lap_ms=lap["lap_ms"], valid=lap["valid"], recorded_at=lap["recorded_at"], n=len(f["t"])))
        arrays["ref_p"] = ref.p.astype(np.float32)
        arrays["ref_curv"] = ref.curv.astype(np.float32)
        np.savez_compressed(out / f"{cid}.npz", **arrays)
        info = dict(combo=cid, game=game, track=track, layout=layout, car=car, laps=meta, ref_source=ref.source, ref_length_m=ref.length, rate_hz=RATE_HZ, n_ahead=N_AHEAD, step_ahead_m=STEP_AHEAD_M)
        (out / f"{cid}.json").write_text(json.dumps(info, indent=1))
        manifest.append(info)
        print(f"{cid}: {len(laps)} laps, line {ref.length:.0f} m from {ref.source}")
    (out / "manifest.json").write_text(json.dumps([m["combo"] for m in manifest], indent=1))
    return manifest


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db")
    ap.add_argument("--out", type=Path, default=Path("data"))
    ap.add_argument("--combos", type=int, default=3)
    ap.add_argument("--server", default="http://localhost:8420", help="laptrace server for /api/track-edges (GET only)")
    ap.add_argument("--no-edges", action="store_true")
    a = ap.parse_args()
    if "/.local/share/laptrace/" in str(a.db.resolve()):
        raise SystemExit("refusing to read the live database: copy it to /tmp first (see README)")
    build(a.db, a.out, a.combos, None if a.no_edges else a.server)


if __name__ == "__main__":
    main()


GAS_FLOOR_BRAKE = 0.1  # the gas floor applies only while the brake asked for is under this


def pedals(gas, brake, floor=None):
    """One pedal at a time: what is left after each cancels the other (gas 0.98 + brake 0.01
    -> 0.97 + 0; 0.3 + 0.25 -> 0.05 + 0), so the driver never brakes against the throttle.
    Continuous at the crossover. Works on floats and tensors; the sim and the live driver
    (drive.Policy) both use it, so a policy trains with what it drives.

    `floor` (a model's `gas_floor`, see train_settings): gas asked above it with the brake
    under GAS_FLOOR_BRAKE becomes full gas. PPO left the MX-5 at ~72 % gas on Lime Rock's
    straight, where flooring is worth only ~0.2 s: too little for the reward to find, and
    0.6 took gen 7 from 60.92 to 60.56 s untrained (60.4 s trained with it, 2026-12-08)."""
    if hasattr(gas, "clamp"):  # a torch tensor
        if floor is not None:
            gas = gas.masked_fill((gas > floor) & (brake < GAS_FLOOR_BRAKE), 1.0)
        return (gas - brake).clamp(min=0), (brake - gas).clamp(min=0)
    if floor is not None and gas > floor and brake < GAS_FLOOR_BRAKE:
        gas = 1.0
    return max(gas - brake, 0.0), max(brake - gas, 0.0)


REWARDS = ("progress", "ideal")


def train_settings(norm: dict, gas_floor: float | None = None, reward: str | None = None, off_penalty: float | None = None) -> dict:
    """`norm` with the training settings a model is trained and driven with, stored in its
    norm so the sim and the live driver read the same: `gas_floor` (pedals), `reward`
    ("progress": metres gained; "ideal": metres gained beyond what the sim's ideal lap
    covers in the same step) and `off_penalty` (env.OFF_PENALTY when absent). A setting
    left None keeps the norm's own, so a model without them drives as before."""
    if reward is not None and reward not in REWARDS:
        raise ValueError(f"reward {reward!r}: one of {REWARDS}")
    out = dict(norm)
    for k, v in (("gas_floor", gas_floor), ("reward", reward), ("off_penalty", off_penalty)):
        if v is not None:
            out[k] = v
    return out
