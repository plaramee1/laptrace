"""Learn from laps the RL driver drives in the real game (#98).

A session runner around drive.py. Each *run* is one armed drive of drive.py's
Session — the same --arm flag, the same web switch, every safety stop
unchanged — with the current policy. After each run (whatever stopped it):

1. the run is logged: per step the policy's inputs (obs, 23 values), what it
   sent (steer, throttle, brake), what the game read back, where the car was
   and how far it got (`ds`), plus why it ended — to
   `~/laptrace-ml/models/real/<date>/<combo>/runs/run-NNN.{npz,json}`. The
   server records the lap itself, and stores every lap the RL driver drove any
   part of as `source = 'ghost'` (crates/server/src/mlreal.rs), so it never
   counts as the driver's PB, reference, ideal, progress or goals.
2. the run is judged. A *candidate* policy (one trained since the last run)
   replaces the *best* only if it drove better in the game: a faster full lap,
   or — with no full lap to compare — no incident where the best had none and
   a better pace (time over the metres driven against the driver's best lap at
   the same metres). Otherwise it is rejected and the best drives next.
   A policy that drove worse never replaces one that drove better.
3. a new candidate is trained on the GPU — between runs with --train-in-game
   and "keep training" on (the RL driver page), or else by `realtrain train`
   once the game is closed (the PC froze with GPU work beside a running game; the
   default keeps them apart):

   *the lap environment corrected with the real runs, then PPO from the best.*
   From every real step so far it fits a handful of corrections to env.py's
   car — steering gain and bias (env's own system identification: replay the
   policy's real steering from the real state over 1.5 s and match where the
   real car went), throttle and brake strength (real acceleration against what
   the model predicts, where the car is not cornering hard), and the grip (what the real car
   actually turned when the policy asked for more than the model's limit) —
   each shrunk toward 1 by how much data supports it; the grip is then set so
   that the corrected model sends the policy off where the real car went off
   (calibrate). Then rl.ppo fine-tunes
   the best policy in that corrected environment, anchored to it, and keeps
   the policy with the best lap there; a policy no faster in the corrected
   model than the best is not offered.

   Why this and not the alternatives: a few minutes of real driving is a few
   thousand transitions. That pins down five numbers well, but not a residual
   network over the dynamics (it would learn noise and PPO would exploit it),
   and model-free RL on so little data does not move a policy. Behaviour
   cloning its own successful real segments only teaches the policy what it
   already does; the PPO anchor already keeps it close to the policy that drove.

Between runs the car is wherever it stopped: on track, or off. Nothing here
drives it back or resets the session: the driver does (docs/ml-driver-realtrain.md).

Subcommands:
  session  the real thing: runs, judging and training in a loop (needs --arm and the web switch)
  fake     the same loop against the lap environment with a perturbed car as the "game"
  train    train the next candidate from a session's runs, with no game running
  status   print a session's policy versions and runs
"""

from __future__ import annotations

import argparse
import copy
import dataclasses
import datetime as dt
import json
import math
import os
import shutil
import signal
import threading
import time
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Optional

import numpy as np

from . import drive as D
from . import realdriver
from .data import RATE_HZ

DEFAULT_OUT = D.DEFAULT_MODELS / "real"
# Outside ml-models: drive.py takes the newest <combo>.rl.pt under ml-models, and a
# policy trained against the fake game's changed car must never be that.
FAKE_OUT = Path.home() / "laptrace-ml" / "mlreal-fake"
INCIDENT = ("off track", "spin", "yaw rate", "speed jumped", "from the line", "faster than any lap", "no telemetry")
MIN_RUN_STEPS = 30  # a drive shorter than a second is not a run
CONCLUSIVE_M = 200.0  # a candidate needs this many metres (or an incident) to be judged
PACE_SKIP_S = 5.0  # the start of a run (the driver's speed, not the policy's) is left out of the pace
STATUS_EVERY_S = 2.0
# How many samples count as much as the simulator's own car (the shrink toward 1):
# low, since the simulator's car is known to be wrong in the game.
PRIOR_STEER, PRIOR_LAT, PRIOR_LONG = 20, 20, 60
# Train in a car with a little less grip than the estimate: an off costs a run
# and the driver a walk to fetch the car, a few tenths of pace cost nothing.
GRIP_MARGIN = 0.97
TRAIN_THREADS = 2


def now_iso() -> str:
    return dt.datetime.now().isoformat(timespec="seconds")


def is_incident(reason: str | None) -> bool:
    return bool(reason) and any(w in reason for w in INCIDENT)


# ---------------------------------------------------------------- one run's log


class LoggedPolicy:
    """drive.Policy, recording every step's inputs and outputs."""

    def __init__(self, policy):
        self.p = policy
        self.rows: list[tuple[np.ndarray, tuple]] = []

    def __getattr__(self, k):
        return getattr(self.p, k)

    def step(self, raw, dt=1.0 / RATE_HZ, dyn=None, station=None):
        full = raw
        if getattr(self.p, "dyn", False) and dyn is not None:  # the model's whole input (#377)
            from .data import dyn_raw

            full = np.concatenate([raw, dyn_raw(*dyn, self.p.steer, float(raw[0]))])
        out = self.p.step(raw, dt, dyn=dyn, station=station)
        self.rows.append((np.asarray(full, np.float32).copy(), out))
        return out


class LoggedSource:
    """A telemetry source, keeping each frame's position and yaw by its time."""

    def __init__(self, source):
        self.s = source
        self.frames: dict[float, D.Frame] = {}

    def next(self, timeout):
        f = self.s.next(timeout)
        if f is not None:
            self.frames[f.t] = f
        return f


def run_arrays(session, lp: LoggedPolicy, ls: LoggedSource, length: float) -> dict:
    """The driven steps of a finished Session as arrays (one row per policy step)."""
    tr = np.array(session.trace, dtype=np.float64).reshape(-1, 9)
    n = min(len(tr), len(lp.rows))
    tr = tr[:n]
    obs = np.stack([r[0] for r in lp.rows[:n]]) if n else np.zeros((0, 23), np.float32)
    fr = [ls.frames.get(t) for t in tr[:, 0]]
    g = lambda k: np.array([getattr(f, k) if f else np.nan for f in fr], np.float64)
    st = tr[:, 1]
    ds = np.diff(st)
    ds = np.where(ds < -length / 2, ds + length, ds)
    return dict(
        t=tr[:, 0] - (tr[0, 0] if n else 0.0), station=st, offset=tr[:, 2], head=obs[:, 2].astype(np.float64) if n else np.zeros(0),
        speed=obs[:, 0].astype(np.float64) if n else np.zeros(0), obs=obs, act=tr[:, 3:6], game=tr[:, 6:9],
        x=g("x"), z=g("z"), yaw_rate=g("yaw_rate"), ds=np.r_[ds, 0.0] if n else np.zeros(0),
    )


def line_laps(t: np.ndarray, station: np.ndarray, length: float) -> list[float]:
    """Full loops of the line while driven: times between consecutive passes of metre 0."""
    cross = []
    for i in range(1, len(station)):
        a, b = station[i - 1], station[i]
        if b - a < -length / 2:  # wrapped past the end of the line
            frac = (length - a) / max(b + length - a, 1e-6)
            cross.append(t[i - 1] + frac * (t[i] - t[i - 1]))
    # a lap faster than 90 m/s average is the seam jittering, not a lap
    return [float(b - a) for a, b in zip(cross, cross[1:]) if b - a > length / 90.0]


def pace_ratio(t: np.ndarray, station: np.ndarray, v_ref: np.ndarray, length: float, skip_s: float = PACE_SKIP_S) -> float | None:
    """Time taken over the metres driven / the driver's best lap's time over the same metres (1.0 = his pace)."""
    keep = t >= (t[0] + skip_s if len(t) else 0)
    if keep.sum() < 2:
        return None
    t, s = t[keep], station[keep]
    ds = np.diff(s)
    ds = np.where(ds < -length / 2, ds + length, ds)
    if ds.sum() < 100:
        return None
    i = np.round(np.mod(s[:-1], length)).astype(int) % len(v_ref)
    expect = (np.clip(ds, 0, None) / np.maximum(v_ref[i], 1.0)).sum()
    return float((t[-1] - t[0]) / max(expect, 1e-6))


def summarize(arr: dict, reason: str, length: float, v_ref: np.ndarray) -> dict:
    t = arr["t"]
    return dict(
        reason=reason,
        incident=is_incident(reason),
        steps=int(len(t)),
        seconds=round(float(t[-1]) if len(t) else 0.0, 2),
        metres=round(float(arr["ds"].sum()), 1),
        laps=[round(x, 3) for x in line_laps(t, arr["station"], length)],
        pace=None if (p := pace_ratio(t, arr["station"], v_ref, length)) is None else round(p, 4),
    )


# ---------------------------------------------------------------- judging


def version_stats(runs: list[dict]) -> dict:
    """What a policy did in the game, over its runs."""
    laps = [x for r in runs for x in r["laps"]]
    paces = [r["pace"] for r in runs if r["pace"] is not None]
    return dict(
        runs=len(runs),
        lap_s=min(laps) if laps else None,
        laps=laps,
        pace=float(np.median(paces)) if paces else None,
        incidents=sum(1 for r in runs if r["incident"]),
        metres=round(sum(r["metres"] for r in runs), 1),
    )


def conclusive(runs: list[dict]) -> bool:
    return any(r["incident"] or r["metres"] >= CONCLUSIVE_M or r["laps"] for r in runs)


def better(cand: dict, best: dict) -> tuple[bool, str]:
    """Did the candidate drive better in the game than the best? (stats from version_stats)."""
    if cand["lap_s"] is not None and best["lap_s"] is not None:
        if cand["lap_s"] < best["lap_s"]:
            return True, f"faster lap: {cand['lap_s']:.3f} s against {best['lap_s']:.3f} s"
        return False, f"slower lap: {cand['lap_s']:.3f} s against {best['lap_s']:.3f} s"
    if cand["lap_s"] is not None:
        return True, f"first full lap: {cand['lap_s']:.3f} s"
    if cand["incidents"] and not best["incidents"]:
        return False, "it had an incident, the best had none"
    if best["lap_s"] is not None and cand["incidents"]:
        return False, "no full lap and an incident"
    cp, bp = cand["pace"], best["pace"]
    if cp is None:
        return False, "too short to compare"
    if bp is None:
        return True, f"pace {cp:.3f} (the best has none)"
    if best["incidents"] and not cand["incidents"]:
        # no incident is worth a little pace
        ok = cp < bp * 1.03
        return ok, f"no incident, pace {cp:.3f} against {bp:.3f}" if ok else f"pace {cp:.3f} against {bp:.3f}, too slow"
    if cp < bp:
        return True, f"better pace: {cp:.3f} against {bp:.3f}"
    return False, f"pace {cp:.3f} against {bp:.3f}"


# ---------------------------------------------------------------- the book (state on disk)


class Book:
    """A session's versions and runs: <dir>/state.json, runs/, versions/, best/, data/."""

    def __init__(self, root: Path, combo: str, length: float, v_ref: np.ndarray):
        self.root, self.combo, self.length, self.v_ref = root, combo, length, v_ref
        self.path = root / "state.json"
        root.mkdir(parents=True, exist_ok=True)
        (root / "runs").mkdir(exist_ok=True)
        (root / "versions").mkdir(exist_ok=True)
        self.s = json.loads(self.path.read_text()) if self.path.exists() else dict(combo=combo, created=now_iso(), versions=[], runs=[], best=None, candidate=None)

    def save(self):
        tmp = self.path.with_suffix(".tmp")
        tmp.write_text(json.dumps(self.s, indent=1))
        tmp.replace(self.path)

    # versions
    def version(self, v: str) -> dict:
        return next(x for x in self.s["versions"] if x["v"] == v)

    def vdir(self, v: str) -> Path:
        return self.root / "versions" / v

    def policy_file(self, v: str) -> Path:
        return self.vdir(v) / f"{self.combo}.policy.pt"

    def new_version(self, parent: str | None, made: str, **info) -> str:
        v = f"v{len(self.s['versions'])}"
        self.vdir(v).mkdir(parents=True, exist_ok=True)
        self.s["versions"].append(dict(v=v, parent=parent, made=made, status="new", made_at=now_iso(), **info))
        return v

    def runs_of(self, v: str) -> list[dict]:
        return [r for r in self.s["runs"] if r["v"] == v]

    def stats(self, v: str) -> dict:
        return version_stats(self.runs_of(v))

    def next_to_drive(self) -> str:
        return self.s["candidate"] or self.s["best"]

    # runs
    def add_run(self, v: str, arr: dict, summary: dict) -> dict:
        n = len(self.s["runs"]) + 1
        f = self.root / "runs" / f"run-{n:03d}.npz"
        np.savez_compressed(f, **{k: np.asarray(a) for k, a in arr.items()})
        run = dict(n=n, v=v, at=now_iso(), file=str(f.relative_to(self.root)), **summary)
        (self.root / "runs" / f"run-{n:03d}.json").write_text(json.dumps(run, indent=1))
        self.s["runs"].append(run)
        self.save()
        return run

    def judge(self, v: str, promote: Callable[[str], None] | None = None) -> str | None:
        """After a run of v: settle a candidate. Returns the verdict line, or None when not a candidate."""
        if v != self.s["candidate"]:
            return None
        runs = self.runs_of(v)
        if not conclusive(runs):
            return f"{v}: run too short to judge, it drives again"
        ok, why = better(self.stats(v), self.stats(self.s["best"]))
        old = self.s["best"]
        if ok:
            self.version(old)["status"] = "retired"
            self.version(v)["status"] = "best"
            self.s["best"] = v
            if promote:
                promote(v)
        else:
            self.version(v)["status"] = "rejected"
        self.version(v)["verdict"] = why
        self.s["candidate"] = None
        self.save()
        return f"{v} {'replaces' if ok else 'does not replace'} {old}: {why}"

    def all_arrays(self) -> list[dict]:
        out = []
        for r in self.s["runs"]:
            with np.load(self.root / r["file"]) as z:
                out.append({k: z[k] for k in z.files})
        return out

    def panel(self) -> dict:
        """What the RL driver page shows."""
        vs = []
        for x in self.s["versions"]:
            st = self.stats(x["v"])
            vs.append(dict(v=x["v"], parent=x.get("parent"), made=x["made"], status=x["status"], sim_lap_s=x.get("sim_lap_s"),
                           verdict=x.get("verdict"), lap_s=st["lap_s"], laps=st["laps"], pace=None if st["pace"] is None else round(st["pace"], 4),
                           runs=st["runs"], incidents=st["incidents"], metres=st["metres"], correction=x.get("correction")))
        runs = [dict(n=r["n"], v=r["v"], at=r["at"], reason=r["reason"], incident=r["incident"], seconds=r["seconds"], metres=r["metres"],
                     laps=r["laps"], pace=r["pace"]) for r in self.s["runs"][-20:]]
        last = self.s["runs"][-1] if self.s["runs"] else None
        return dict(combo=self.combo, dir=str(self.root), run_count=len(self.s["runs"]), best=self.s["best"], candidate=self.s["candidate"],
                    last_stop=dict(reason=last["reason"], run=last["n"], v=last["v"], at=last["at"]) if last else None, versions=vs, runs=runs)


# ---------------------------------------------------------------- the model correction


@dataclass
class Correction:
    steer_gain: float = 1.0
    steer_bias: float = 0.0
    accel: float = 1.0
    brake: float = 1.0
    lat: float = 1.0
    windows: int = 0
    accel_n: int = 0
    brake_n: int = 0
    lat_n: int = 0
    replay_err_m: float | None = None
    replay_err_before_m: float | None = None
    # the estimates before shrinking toward 1 (calibrate() may use them)
    raw: dict = field(default_factory=dict)
    calibration: str | None = None

    def to_json(self):
        r = lambda v: round(float(v), 4) if isinstance(v, float) else v
        return {k: ({kk: r(vv) for kk, vv in v.items()} if isinstance(v, dict) else r(v)) for k, v in dataclasses.asdict(self).items()}


def _shrink(k: float, n: int, prior: float) -> float:
    return 1.0 + (k - 1.0) * n / (n + prior)


def _contig(t: np.ndarray) -> np.ndarray:
    """Per step: the step after it follows within a frame and a half."""
    return np.r_[np.diff(t) < 1.5 / RATE_HZ, False]


def _model_lat(track, station: np.ndarray, v: np.ndarray) -> np.ndarray:
    """env.LapEnv's lateral limit: the envelope, or the driver's grip floor where he was that fast."""
    from . import env as E

    i = np.round(np.mod(station, track.length)).astype(int) % track.n
    lat = np.maximum(track.env.lat_at(v.astype(np.float32)).astype(np.float64), 0.1)
    return np.maximum(lat, np.where(v <= track.floor_v[i] * E.FLOOR_V, track.floor_ay[i], 0.0))


def fit_correction(track, runs: list[dict], log: Callable[[str], None] = lambda m: None) -> Correction:
    """Corrections to env.py's car from real driven steps (run_arrays dicts)."""
    from . import env as E

    f, en = track.fit, track.env
    c = Correction()
    runs = [r for r in runs if len(r["t"]) > 10]
    if not runs:
        return c

    # -- steering: env's replay of 1.5 s windows, the gain multiplier and a bias shift
    W = int(E.WINDOW_S * RATE_HZ)
    S0, N0, P0, ST, V, OFF = [], [], [], [], [], []
    for r in runs:
        ok = _contig(r["t"])
        v, steer = r["speed"], r["act"][:, 0]
        demand = np.abs(v * v * f.gain * (steer - f.bias) / (1 + f.u * v * v)) / _model_lat(track, r["station"], v)
        for a in range(0, len(v) - W - 1, 10):
            # windows past the model's grip are the grip's to explain, not the steering's
            if not ok[a : a + W].all() or v[a] < 10 or demand[a : a + W].max() > 1.0:
                continue
            S0.append(r["station"][a]), N0.append(r["offset"][a]), P0.append(r["head"][a])
            ST.append(steer[a : a + W]), V.append(v[a : a + W]), OFF.append(r["offset"][a + W])
    c.windows = len(S0)
    if c.windows >= 10:
        win = tuple(np.array(x, np.float64) for x in (S0, N0, P0, ST, V, OFF))
        err = lambda m, db: float(np.mean(np.abs(E._replay(win, track.curv_at, f.gain * m, f.u, f.tau, f.bias + db) - win[5])))
        base = err(1.0, 0.0)
        best = (base, 1.0, 0.0)
        span = max(float(np.percentile(np.abs(win[3]), 90)), 0.01)
        for m in np.linspace(0.6, 1.5, 19):
            for db in np.linspace(-0.08, 0.08, 9) * span:
                e = err(m, db)
                if e < best[0]:
                    best = (e, m, db)
        c.replay_err_before_m, c.replay_err_m = round(base, 3), round(best[0], 3)
        if best[0] < base * 0.95:
            c.raw["steer_gain"] = float(best[1])
            c.steer_gain = _shrink(best[1], c.windows, PRIOR_STEER)
            c.steer_bias = best[2] * c.windows / (c.windows + PRIOR_STEER)
    g = f.gain * c.steer_gain
    b = f.bias + c.steer_bias

    # -- throttle and brake: real acceleration against the model's, where the car
    # is not using most of its grip sideways (the friction ellipse, as LapEnv, with
    # the lateral acceleration the real car had)
    ka, kb = [], []
    p = float(en.combine)
    for r in runs:
        t, v = r["t"], r["speed"]
        if len(t) < 9 or not (np.isfinite(r["x"]).all() and np.isfinite(r["z"]).all()):
            continue
        a_obs = np.gradient(E._sm(v, 3), t)
        ay = np.abs(E.path_curvature(r["x"], r["z"])) * v * v
        rl = np.clip(ay / _model_lat(track, r["station"], v), 0, 0.999)
        room = (1 - rl**p) ** (1 / p)  # share of the longitudinal limit left
        gas, brk = r["act"][:, 1], r["act"][:, 2]
        vf = v.astype(np.float32)
        A, B = en.accel_at(vf).astype(np.float64), np.maximum(en.brake_at(vf).astype(np.float64), 0.1)
        ok = _contig(t) & (v > 8) & (rl < 0.8)
        pred = np.minimum(gas * A - (1 - gas) * f.coast, room * A)
        m = ok & (gas > 0.8) & (brk < 0.05) & (pred > 0.3)
        ka += list((a_obs / np.where(m, pred, 1.0))[m])
        pred = -np.minimum((1 - gas) * f.coast + brk * B, room * B)
        m = ok & (brk > 0.3) & (gas < 0.1)
        kb += list((a_obs / pred)[m])
    ka, kb = np.array([x for x in ka if np.isfinite(x)]), np.array([x for x in kb if np.isfinite(x)])
    c.accel_n, c.brake_n = len(ka), len(kb)
    if len(ka) >= 30:
        c.raw["accel"] = float(np.clip(np.median(ka), 0.6, 1.3))
        c.accel = _shrink(c.raw["accel"], len(ka), PRIOR_LONG)
    if len(kb) >= 30:
        c.raw["brake"] = float(np.clip(np.median(kb), 0.6, 1.3))
        c.brake = _shrink(c.raw["brake"], len(kb), PRIOR_LONG)

    # -- grip: what the real car turned where the policy asked for more than the model's limit
    ratio = []
    for r in runs:
        t, v = r["t"], r["speed"]
        ok = _contig(t) & (v > 10) & np.isfinite(r["x"]) & np.isfinite(r["z"])
        if ok.sum() < 30:
            continue
        x, z = np.nan_to_num(r["x"]), np.nan_to_num(r["z"])
        ay_obs = np.abs(E.path_curvature(x, z)) * v * v
        lat = _model_lat(track, r["station"], v)
        ay_cmd = np.abs(v * v * g * (r["act"][:, 0] - b) / (1 + f.u * v * v))
        sat = ok & (ay_cmd > 1.1 * lat)
        ratio += list((ay_obs / lat)[sat])
    c.lat_n = len(ratio)
    if len(ratio) >= 30:
        c.raw["lat"] = float(np.clip(np.percentile(ratio, 75), 0.7, 1.15))
        c.lat = _shrink(c.raw["lat"], len(ratio), PRIOR_LAT)
    log(f"  correction from {sum(len(r['t']) for r in runs)} real steps: {c.to_json()}")
    return c


def scaled_track(track, steer_gain=1.0, steer_bias=0.0, accel=1.0, brake=1.0, lat=1.0):
    """A copy of an env.Track whose car is changed: the corrected model, or the fake game's 'real' car."""
    from .simlap import Envelope

    t = copy.copy(track)
    e = track.env
    t.env = Envelope(e.bin_kmh, (e.lat * lat).astype(e.lat.dtype), (e.brake * brake).astype(e.brake.dtype), (e.accel * accel).astype(e.accel.dtype), e.vmax, e.combine)
    t.fit = dataclasses.replace(track.fit, gain=track.fit.gain * steer_gain, bias=track.fit.bias + steer_bias)
    t.floor_ay = track.floor_ay * lat
    return t


def corrected_track(track, c: Correction):
    return scaled_track(track, c.steer_gain, c.steer_bias, c.accel, c.brake, c.lat)


# ---------------------------------------------------------------- policies on disk, and training


def load_version(book: Book, v: str, data: Path) -> "D.Policy":
    return D.load_policy(book.policy_file(v), data, book.combo)


class Trainer:
    """Fine-tunes the best policy with PPO in the corrected lap environment (GPU)."""

    def __init__(self, track, data: Path, base_json: Path, dev, updates=150, minutes=8.0, envs=512, seed=0, log=print):
        self.track, self.data, self.base_json, self.dev = track, data, base_json, dev
        self.updates, self.minutes, self.envs, self.seed, self.log = updates, minutes, envs, seed, log

    def _actor(self, book: Book, v: str):
        import torch

        from .rl import Actor
        from .train import GRU

        ck = torch.load(book.policy_file(v), map_location="cpu", weights_only=False)
        a = Actor(GRU(ck["d_in"]))
        a.load_state_dict(ck["actor"])
        return a, ck

    def sim_lap(self, track, actor, norm) -> tuple[float | None, float]:
        import torch

        from .env import drive_lap

        actor = actor.to(self.dev).eval()
        with torch.no_grad():
            traj, lap_s = drive_lap(track, norm, lambda x: actor(x), self.dev)
        return lap_s, float(traj["station"][-1])

    def replays_off(self, track, book: Book, run: dict, arr: dict, norm) -> tuple[bool, float]:
        """Does `track` send the policy that drove `run` off where the real car went off?
        Drives it from the run's first state for the metres it drove plus 150."""
        actor, _ = self._actor(book, run["v"])
        actor = actor.to(self.dev).eval()
        from .env import drive_lap
        import torch

        start = [float(arr["station"][0]), float(arr["offset"][0]), float(arr["head"][0]), float(arr["speed"][0]), float(arr["game"][0, 0])]
        with torch.no_grad():
            traj, _ = drive_lap(track, norm, lambda x: actor(x), self.dev, start=start, distance=run["metres"] + 150, max_factor=4.0)
        at = float(traj["station"][-1])
        return bool(traj["off"]) and abs(at - run["metres"]) < 150, at

    def calibrate(self, book: Book, arrays: list[dict], c: Correction, norm) -> Correction:
        """The grip is the least certain number, and an off is the most telling fact:
        scale the estimated grip (from 12 % more to 15 % less) and keep the most grip
        with which the policy that went off, driven from the same state, goes off
        within 150 m of where the real car did. A model kinder than that is wrong, and
        a harsher one would only teach the policy to crawl. If none matches, the one
        whose off is nearest the real one."""
        inc = [(r, a) for r, a in zip(book.s["runs"], arrays) if r["incident"] and ("off track" in r["reason"] or "spin" in r["reason"])]
        if not inc:
            return c
        run, arr = inc[-1]
        near = None
        for k in (1.12, 1.09, 1.06, 1.03, 1.0, 0.97, 0.94, 0.91, 0.88, 0.85):
            t = dataclasses.replace(c, lat=c.lat * k)
            ok, at = self.replays_off(corrected_track(self.track, t), book, run, arr, norm)
            if ok:
                t.calibration = f"grip x{k:.2f}: reproduces run {run['n']}'s off at {run['metres']:.0f} m"
                self.log(f"  calibrated, {t.calibration}: lat {t.lat:.3f}")
                return t
            if near is None or abs(at - run["metres"]) < near[0]:
                near = (abs(at - run["metres"]), t, k, at)
        _, t, k, at = near
        t.calibration = f"grip x{k:.2f}: nearest to run {run['n']}'s off at {run['metres']:.0f} m (went off at {at:.0f} m)"
        self.log(f"  calibrated, {t.calibration}: lat {t.lat:.3f}")
        return t

    def train(self, book: Book, status: Callable[[str], None]) -> str | None:
        """A new candidate from the best, or None when PPO found nothing faster in the corrected model."""
        import torch

        from .rl import ppo

        # The game is running beside it: keep the CPU side light (the GPU work is on the 3070 Ti).
        torch.set_num_threads(TRAIN_THREADS)
        best = book.s["best"]
        arrays = book.all_arrays()
        corr = fit_correction(self.track, arrays, self.log)
        actor, ck = self._actor(book, best)
        norm, d_in = ck["norm"], ck["d_in"]
        status(f"Checking the corrected model against run {book.s['runs'][-1]['n']}…")
        corr = self.calibrate(book, arrays, corr, norm)
        tr = corrected_track(self.track, dataclasses.replace(corr, lat=corr.lat * GRIP_MARGIN))
        a = argparse.Namespace(envs=self.envs, rollout=64, stint=450, updates=self.updates, minutes=self.minutes, warmup=10, epochs=4, minibatch=4096,
                               lr=1e-4, lr_critic=5e-4, gamma=0.995, lam=0.95, clip=0.2, anchor=0.02, eval_every=10, focus_offs=0.5,
                               seed=self.seed + len(book.s["versions"]))
        t0 = time.time()

        def log(m):
            self.log(m)
            if "update" in m:
                status(f"Training from {best}: {m.strip()}")

        new, critic, hist, res = ppo(tr, actor.gru.to(self.dev), norm, d_in, self.dev, a, log=log)
        start_lap = hist[0]["lap_s"]
        self.log(f"  trained {round(time.time() - t0)} s: corrected-model lap {start_lap} -> {res['lap_s']} (update {res['update']})")
        book.version(best)["sim_lap_s"] = start_lap
        book.save()
        if res["update"] == 0:
            return None
        v = book.new_version(best, "trained", sim_lap_s=res["lap_s"], sim_lap_from_s=start_lap, correction=corr.to_json(),
                             updates=a.updates, train_s=round(time.time() - t0, 1))
        torch.save(dict(actor={k: x.cpu() for k, x in new.state_dict().items()}, critic={k: x.cpu() for k, x in critic.state_dict().items()},
                        norm=norm, d_in=d_in, best_update=res["update"], parent=best, correction=corr.to_json()), book.policy_file(v))
        shutil.copy(self.base_json, book.vdir(v) / f"{book.combo}.rl.json")
        book.version(v)["status"] = "candidate"
        book.s["candidate"] = v
        book.save()
        return v


def start_book(root: Path, combo: str, base_model: Path, data: Path, track_length: float, v_ref: np.ndarray) -> Book:
    """Open (or create) a session's book; v0 is a copy of the base model, and the dataset is copied
    beside it so drive.py's find_data() finds it for the promoted best/<combo>.rl.pt."""
    book = Book(root, combo, track_length, v_ref)
    if not book.s["versions"]:
        v = book.new_version(None, "base", source=str(base_model))
        shutil.copy(base_model, book.policy_file(v))
        rj = base_model.with_name(f"{combo}.rl.json")
        if rj.exists():
            shutil.copy(rj, book.vdir(v) / f"{combo}.rl.json")
        book.version(v)["status"] = "best"
        book.s["best"] = v
        book.s["data"] = str(data)
        book.save()
    dd = root / "data"
    if not (dd / f"{combo}.npz").exists():
        dd.mkdir(exist_ok=True)
        for suf in (".npz", ".json", ".edges.json"):
            if (data / f"{combo}{suf}").exists():
                shutil.copy(data / f"{combo}{suf}", dd / f"{combo}{suf}")
    return book


def promote_to_best(book: Book, v: str):
    """The promoted policy as best/<combo>.rl.pt, the name drive.py looks for (newest wins)."""
    d = book.root / "best"
    d.mkdir(exist_ok=True)
    shutil.copy(book.policy_file(v), d / f"{book.combo}.rl.pt.tmp")
    (d / f"{book.combo}.rl.pt.tmp").replace(d / f"{book.combo}.rl.pt")
    rj = book.vdir(v) / f"{book.combo}.rl.json"
    if rj.exists():
        shutil.copy(rj, d / f"{book.combo}.rl.json")
    (d / "VERSION").write_text(f"{v}\n")


# ---------------------------------------------------------------- the loop


@dataclass
class Runner:
    book: Book
    world: object  # .begin_run() -> (source, sink, arm, watch); .idle(status); .clock; .sleep
    load: Callable[[str], object]  # version -> drive.Policy
    trainer: object | None  # .train(book, status) -> new version | None
    keep_training: Callable[[], bool] = lambda: True
    publish: Callable[[dict], None] = lambda s: None
    max_s: float = 180.0
    wait_s: float = 1800.0
    max_runs: int = 50
    log: Callable[[str], None] = print
    interrupt: D.Interrupt = field(default_factory=D.Interrupt)
    promote: Callable[[Book, str], None] = promote_to_best
    state: str = "starting"
    detail: str = ""
    note: str = ""  # added to the Ready line (e.g. how to train when training is off)

    def status(self, state: str | None = None, detail: str | None = None, driving: str | None = None):
        if state:
            self.state = state
        if detail is not None:
            self.detail = detail
        p = self.book.panel()
        p.update(state=self.state, detail=self.detail, driving=driving, keep_training=self.keep_training(), updated_at=now_iso())
        self.publish(p)
        return p

    def one_run(self) -> tuple[str, dict | None]:
        v = self.book.next_to_drive()
        policy = self.load(v)
        n = len(self.book.s["runs"]) + 1
        source, sink, arm, watch = self.world.begin_run()
        self.world.idle(dict(state="waiting", combo=self.book.combo))
        role = "candidate" if v == self.book.s["candidate"] else "best"
        self.status("ready", f"Run {n}: {v} ({role}) is ready. Roll on the racing line at 40+ km/h, then Arm.{(' ' + self.note) if self.note else ''}", driving=v)
        self.log(f"run {n}: {v} ({role}), waiting for the switch")
        lp, ls = LoggedPolicy(policy), LoggedSource(source)
        s = D.Session(lp, ls, sink, arm, watch, max_s=self.max_s, wait_s=self.wait_s, clock=self.world.clock, sleep=self.world.sleep,
                      interrupt=self.interrupt, log=self.log)
        self._publish_while(lambda: s.state, v)
        try:
            reason = s.run()
        finally:
            self._publishing = False
            if hasattr(watch, "close"):
                watch.close()
        if s.driven < MIN_RUN_STEPS:
            return reason, None
        arr = run_arrays(s, lp, ls, self.book.length)
        summ = summarize(arr, reason, self.book.length, self.book.v_ref)
        run = self.book.add_run(v, arr, summ)
        laps = ", ".join(f"{x:.3f}" for x in run["laps"]) or "none"
        self.log(f"run {n} ({v}): {reason}; {run['seconds']} s, {run['metres']} m, full laps {laps}, pace {run['pace']}")
        return reason, run

    def _publish_while(self, state_fn, v):
        """Keep the page's status fresh during a drive (state ready -> driving)."""
        self._publishing = True

        def loop():
            while self._publishing:
                if state_fn() == "driving" and self.state != "driving":
                    self.status("driving", f"Run {len(self.book.s['runs']) + 1}: {v} driving.", driving=v)
                self.world.sleep_real(0.25)

        if getattr(self.world, "threads", True):
            threading.Thread(target=loop, daemon=True).start()

    def run(self) -> str:
        why = "done"
        try:
            while len(self.book.s["runs"]) < self.max_runs:
                reason, run = self.one_run()
                if self.interrupt.why:
                    why = self.interrupt.why
                    break
                if run is None:
                    self.status("ready", f"No run: {reason}")
                    if reason.startswith("not armed within") or reason.startswith("this model is for"):
                        why = reason
                        break
                    continue
                verdict = self.book.judge(run["v"], lambda v: self.promote(self.book, v))
                if verdict:
                    self.log("  " + verdict)
                if self.trainer is None or not self.keep_training():
                    self.world.idle(dict(state="waiting", combo=self.book.combo))
                    continue
                if self.book.s["candidate"]:
                    continue  # a candidate whose run was too short drives again
                self.world.idle(dict(state="disarmed", reason="training a new policy, wait for Ready", combo=self.book.combo))
                self.status("training", f"Training from {self.book.s['best']}…")
                v = self.trainer.train(self.book, lambda m: self.status(detail=m))
                if v is None:
                    self.log("  nothing faster in the corrected model: the best drives again")
        except KeyboardInterrupt:
            why = "Ctrl-C"
        self.world.idle(dict(state="disarmed", reason=f"realtrain stopped: {why}", combo=self.book.combo))
        self.status("stopped", f"Stopped: {why}")
        return why


# ---------------------------------------------------------------- the real world


class RealArm(D.ArmClient):
    """drive.ArmClient that also knows when the countdown has started."""

    def __init__(self, server, clock=time.monotonic):
        self.arming = False
        super().__init__(server, clock)

    def post(self, status):
        req = urllib.request.Request(self.url, data=json.dumps(status).encode(), headers={"Content-Type": "application/json"}, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=0.5) as r:
                b = json.load(r)
        except Exception:  # noqa: BLE001 - as drive.ArmClient
            return None
        self.arming = b.get("arming_in_s") is not None or bool(b.get("armed"))
        return D.ArmReply(bool(b.get("armed")), b.get("reason"), b.get("focused"), self.clock())


class LazyWatch:
    """drive.InputWatch, opened when the countdown starts: between runs the driver
    drives the car with his wheel, so the rest position is read once his hands
    are off (during the 5 s countdown), not when the run was set up."""

    def __init__(self, arm: RealArm, pct: float):
        self.arm, self.pct, self.w = arm, pct, None

    def hit(self):
        if self.w is None:
            if not self.arm.arming:
                return None
            self.w = D.InputWatch(self.pct)
            if not self.w.watched:
                return "no wheel or pedals readable"
        return self.w.hit()

    def close(self):
        if self.w:
            self.w.close()


class LiveWorld:
    threads = True

    def __init__(self, server: str, pct: float, steer_scale: float):
        self.server, self.pct = server, pct
        self.source = D.WsSource(server)
        self.sink = D.open_sink(steer_scale)  # the `drive pad` daemon's pad when it runs
        self.arm = RealArm(server)
        self.clock, self.sleep, self.sleep_real = time.monotonic, time.sleep, time.sleep

    def begin_run(self):
        self.arm.arming = False  # the last run's countdown; the next heartbeat says again
        return self.source, self.sink, self.arm, LazyWatch(self.arm, self.pct)

    def idle(self, status: dict):
        self.arm.report(status)

    def close(self, final: dict):
        self.arm.close(final)
        self.sink.close()
        self.source.close()


class Server:
    """POST /api/mlreal/status (the page's panel) and GET /api/mlreal (the keep-training toggle)."""

    def __init__(self, url: str, default_keep: bool = True):
        self.url = url.rstrip("/")
        self.keep_default = default_keep
        self.latest: dict | None = None
        self.stop = threading.Event()
        threading.Thread(target=self._loop, daemon=True).start()

    def publish(self, status: dict):
        self.latest = status
        self._post(status)

    def _post(self, status):
        req = urllib.request.Request(self.url + "/api/mlreal/status", data=json.dumps(status).encode(), headers={"Content-Type": "application/json"}, method="POST")
        try:
            urllib.request.urlopen(req, timeout=1).close()
        except Exception:  # noqa: BLE001 - the page is only a view
            pass

    def _loop(self):
        while not self.stop.wait(STATUS_EVERY_S):
            if self.latest:
                self._post(self.latest)

    def keep(self) -> bool:
        try:
            with urllib.request.urlopen(self.url + "/api/mlreal", timeout=1) as r:
                return bool(json.load(r).get("keep_training", self.keep_default))
        except Exception:  # noqa: BLE001
            return self.keep_default


# ---------------------------------------------------------------- the fake game (tests, and `fake`)


class FakeGame:
    """The lap environment with a (perturbed) car as the game: a telemetry source
    and a gamepad in one. Before the first input the car holds its start state;
    each frame applies the last input for 1/30 s."""

    def __init__(self, track, norm: dict, clock: D.FakeClock):
        import torch

        from .env import LapEnv

        self.torch = torch
        self.track, self.norm, self.clock = track, norm, clock
        self.env = LapEnv(track, norm, 1, torch.device("cpu"), max_steps=10**9)
        self.writes: list = []
        self.reset_car()

    def reset_car(self, start=None):
        """The driver putting the car back on track at the start point."""
        self.env.reset(state=start or self.track.eval_start())
        self.act = None
        self.yaw = 0.0

    def next(self, timeout: float) -> D.Frame:
        self.clock.sleep(1.0 / RATE_HZ)
        e = self.env
        if self.act is not None:
            e.step(self.act)
            v = float(e.v[0])
            self.yaw = float(e.last[0][0]) / max(v, 1.0)
        s, n = float(e.s[0]), float(e.n_[0])
        # the line between its metres (Track.world rounds to the nearest metre: a jagged path)
        tr = self.track
        u = s % tr.length
        i0 = int(math.floor(u)) % tr.n
        i1, w = (i0 + 1) % tr.n, u - math.floor(u)
        left = tr.left[i0] * (1 - w) + tr.left[i1] * w
        x, z = tr.p[i0] * (1 - w) + tr.p[i1] * w + n * left / np.linalg.norm(left)
        return D.Frame(t=self.clock(), age_ms=12.0, status=2, in_pit=False, x=float(x), z=float(z), speed_kmh=float(e.v[0]) * 3.6,
                       yaw_rate=self.yaw, tyres_out=0, combo=self.track.combo, steer=float(e.steer[0]), gas=0.0, brake=0.0)

    def write(self, steer: float, gas: float, brake: float):
        self.writes.append((self.clock(), steer, gas, brake))
        lg = lambda p: math.log(min(max(p, 1e-4), 1 - 1e-4) / (1 - min(max(p, 1e-4), 1 - 1e-4)))
        z = (steer - self.norm["steer_mu"]) / self.norm["steer_sd"]
        self.act = self.torch.tensor([[z, lg(gas), lg(brake)]], dtype=self.torch.float32)

    def close(self):
        pass


class FakeWorld:
    """Each run: the car back at the start, the switch armed half a second later, hands off."""

    threads = False

    def __init__(self, game, clock: D.FakeClock, arm_after: float = 0.5):
        self.game, self.clock, self.arm_after = game, clock, arm_after
        self.sleep = clock.sleep
        self.idles: list[dict] = []

    def sleep_real(self, s):
        pass

    def begin_run(self):
        if hasattr(self.game, "reset_car"):
            self.game.reset_car()
        c = self.clock
        return self.game, self.game, D.FakeArm(c, c() + self.arm_after), D.FakeWatch(c)

    def idle(self, status):
        self.idles.append(status)


# ---------------------------------------------------------------- entry points


def resolve(a, combo: str):
    """The base model and its dataset: --model, else the newest <combo>.rl.pt (drive.find_model)."""
    model = a.model or D.find_model(a.models, combo)
    data = a.data or D.find_data(model, combo, a.models)
    return model, data


def base_track(model: Path, data: Path, combo: str):
    from . import simlap
    from .env import Track

    rj = json.loads(model.with_name(f"{combo}.rl.json").read_text())
    return Track(data, combo, simlap.Envelope.from_json(rj["envelope"]))


def session_dir(out: Path, combo: str, day: str | None = None) -> Path:
    return out / (day or dt.date.today().isoformat()) / combo


def make_trainer(a, track, data, model, combo, log):
    from .train import pick_device

    dev = pick_device(a.gpu)
    return Trainer(track, data, model.with_name(f"{combo}.rl.json"), dev, updates=a.updates, minutes=a.minutes, envs=a.envs, log=log)


def cmd_session(a):
    realdriver.require()  # it drives the car in the game (#259)
    if not a.arm:
        raise SystemExit("realtrain drives the car: start it with --arm (and arm the RL driver page). For a dry run use: python -m laptrace_ml.drive live")
    snap = json.load(urllib.request.urlopen(a.server.rstrip("/") + "/api/live", timeout=3))
    f = D.frame_from_snapshot(snap, 0.0)
    combo = a.combo or (f.combo if f else None)
    if not combo:
        raise SystemExit("the game is not sending telemetry (connected: false): start a practice session first, or pass --combo")
    root = session_dir(a.out, combo)
    if (root / "state.json").exists():
        st = json.loads((root / "state.json").read_text())
        model, data = Path(st["versions"][0]["source"]), Path(st["data"])
        print(f"resuming {root}")
    else:
        model, data = resolve(a, combo)
    print(f"base model {model}\ndata       {data}")
    track = base_track(model, data, combo)
    book = start_book(root, combo, model, data, track.length, track.floor_v)
    watch = D.InputWatch(a.touch_pct)
    if not watch.watched:
        raise SystemExit(f"no wheel or pedals readable under /dev/input/by-id ({watch.unreadable or 'none found'}): refusing to drive without them")
    watch.close()
    print("watching " + ", ".join(watch.watched))
    train = a.train_in_game and not a.no_train
    srv = Server(a.server, default_keep=train)
    trainer = make_trainer(a, track, data, model, combo, print) if train else None
    world = LiveWorld(a.server, a.touch_pct, a.steer_scale)
    print(f"gamepad '{D.DEVICE_NAME}' via {world.sink.device}; the same pad for every run.")
    r = Runner(book, world, lambda v: load_version(book, v, data), trainer, keep_training=lambda: train and srv.keep(),
               publish=srv.publish, max_s=a.max_s, wait_s=a.wait_s, max_runs=a.max_runs,
               note="" if train else "No training while the game runs: afterwards close the game and run realtrain train.")

    def on_sig(*_):
        r.interrupt.set("Ctrl-C")
        if r.state != "driving" and r.state != "ready":
            raise KeyboardInterrupt

    signal.signal(signal.SIGINT, on_sig)
    signal.signal(signal.SIGTERM, on_sig)
    try:
        why = r.run()
    finally:
        world.close(dict(state="disarmed", reason="realtrain ended", combo=combo))
        srv.stop.set()
    print(f"{why}. Session: {root}")


def run_fake(model: Path, data: Path, combo: str, out: Path, iterations: int, perturb: dict, updates: int, minutes: float, envs: int, gpu: str,
             max_s: float | None = None, log=print) -> Book:
    """The loop end to end with the lap environment as the game, its car changed by `perturb`."""
    import torch

    track = base_track(model, data, combo)
    real = scaled_track(track, **perturb)
    book = start_book(out, combo, model, data, track.length, track.floor_v)
    clock = D.FakeClock()
    ck = torch.load(model, map_location="cpu", weights_only=False)
    world = FakeWorld(FakeGame(real, ck["norm"], clock), clock)
    lap_s = track.laps[track.best_k]["meta"]["lap_ms"] / 1000
    from .train import pick_device

    trainer = Trainer(track, data, model.with_name(f"{combo}.rl.json"), pick_device(gpu), updates=updates, minutes=minutes, envs=envs, log=log)
    r = Runner(book, world, lambda v: load_version(book, v, data), trainer, max_s=max_s or 2.5 * lap_s, wait_s=10, max_runs=iterations, log=log,
               promote=promote_to_best)
    r.run()
    return book


def cmd_fake(a):
    model, data = resolve(a, a.combo)
    perturb = dict(steer_gain=a.steer_gain, lat=a.lat, brake=a.brake, accel=a.accel)
    out = a.out / dt.datetime.now().strftime("%Y-%m-%dT%H%M%S") / a.combo
    book = run_fake(model, data, a.combo, out, a.iterations, perturb, a.updates, a.minutes, a.envs, a.gpu)
    print(json.dumps(book.panel(), indent=1))


def game_running() -> str | None:
    """A running AC / EVO / AC Rally / ACC, or None — from process names, never
    `pgrep -f`, which matched its own shell (#202, laptrace_ml/rigbusy.py)."""
    from .rigbusy import running

    g = running()
    return g[0] if g else None


class GameStarted(Exception):
    pass


def cmd_train(a):
    """One new candidate from a session's runs, with every game closed; it stops if one starts."""
    if game_running():
        raise SystemExit("a game is running: close it first (training beside a game froze the PC)")
    st = json.loads((a.dir / "state.json").read_text())
    combo, model, data = st["combo"], Path(st["versions"][0]["source"]), Path(st["data"])
    track = base_track(model, data, combo)
    book = Book(a.dir, combo, track.length, track.floor_v)
    if book.s["candidate"]:
        print(f"{book.s['candidate']} is already waiting for its run: drive it first (realtrain session --arm)")
        return
    if not book.s["runs"]:
        raise SystemExit("no runs yet: drive one first")

    def log(m):
        print(m, flush=True)
        if game_running():
            raise GameStarted()

    tr = make_trainer(a, track, data, model, combo, log)
    try:
        v = tr.train(book, lambda m: None)
    except GameStarted:
        raise SystemExit("a game started: training stopped, nothing saved")
    print(f"new candidate {v}: the next session drives it" if v else f"nothing faster in the corrected model: {book.s['best']} stays")


def cmd_status(a):
    st = json.loads((a.dir / "state.json").read_text())
    for v in st["versions"]:
        runs = [r for r in st["runs"] if r["v"] == v["v"]]
        s = version_stats(runs)
        print(f"{v['v']:>4} {v['status']:<9} from {v.get('parent') or '-':<4} sim {v.get('sim_lap_s')}  real lap {s['lap_s']}  pace {s['pace']}  runs {s['runs']}  incidents {s['incidents']}  {v.get('verdict') or ''}")
    for r in st["runs"]:
        print(f"  run {r['n']:>3} {r['v']:>4}  {r['seconds']:6.1f} s {r['metres']:7.0f} m  laps {r['laps']}  pace {r['pace']}  {r['reason']}")


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0], formatter_class=argparse.RawDescriptionHelpFormatter, epilog=__doc__.split("Subcommands:")[1])
    sub = ap.add_subparsers(dest="cmd", required=True)

    def common(p):
        p.add_argument("--server", default="http://localhost:8420")
        p.add_argument("--models", type=Path, default=D.DEFAULT_MODELS, help="where to look for <combo>.rl.pt (newest wins)")
        p.add_argument("--model", type=Path, help="the policy to start from, a <combo>.rl.pt")
        p.add_argument("--data", type=Path, help="the dataset dir with <combo>.npz/.json/.edges.json")
        p.add_argument("--out", type=Path, default=DEFAULT_OUT, help="sessions go to <out>/<date>/<combo>/")
        p.add_argument("--gpu", default="3070")
        p.add_argument("--updates", type=int, default=150, help="PPO updates per new policy")
        p.add_argument("--minutes", type=float, default=8.0, help="at most this long training each new policy")
        p.add_argument("--envs", type=int, default=512)

    p = sub.add_parser("session", help="drive, judge and train in a loop (needs --arm and the web switch)")
    common(p)
    p.add_argument("--combo", help="combo id (default: the game's)")
    p.add_argument("--arm", action="store_true", help="create the gamepad and drive once the web switch is armed")
    p.add_argument("--max-s", type=float, default=180.0, help="hard limit of one run (s)")
    p.add_argument("--wait-s", type=float, default=1800.0, help="give up when not armed for this long")
    p.add_argument("--max-runs", type=int, default=50)
    p.add_argument("--no-train", action="store_true", help="never train (also not with --train-in-game)")
    p.add_argument("--train-in-game", action="store_true",
                   help="train between runs while the game runs (off by default: the PC froze with GPU work beside a game; "
                        "otherwise close the game and run `realtrain train`)")
    p.add_argument("--touch-pct", type=float, default=D.TOUCH_PCT)
    p.add_argument("--steer-scale", type=float, default=1.0)
    p.set_defaults(fn=cmd_session)
    p = sub.add_parser("fake", help="the loop against the lap environment with a perturbed car")
    common(p)
    p.add_argument("--combo", required=True)
    p.add_argument("--iterations", type=int, default=4, help="runs")
    p.add_argument("--steer-gain", type=float, default=0.9)
    p.add_argument("--lat", type=float, default=0.92)
    p.add_argument("--brake", type=float, default=0.9)
    p.add_argument("--accel", type=float, default=1.0)
    p.set_defaults(fn=cmd_fake, out=FAKE_OUT)
    p = sub.add_parser("train", help="train the next policy from a session's runs (with no game running)")
    common(p)
    p.add_argument("dir", type=Path, help="<out>/<date>/<combo>")
    p.set_defaults(fn=cmd_train)
    p = sub.add_parser("status", help="print a session's versions and runs")
    p.add_argument("dir", type=Path, help="<out>/<date>/<combo>")
    p.set_defaults(fn=cmd_status)
    a = ap.parse_args(argv)
    a.fn(a)


if __name__ == "__main__":
    main()
