"""Sim-to-real system identification from RL shadow logs (#249).

A shadow log (shadow.py, #241) holds, 30 times a second, what the real car did
(position, speed, the game's own steer/gas/brake readings) beside what the
policy would have commanded. In shadow mode the car is driven by you, so
the car's motion answers YOUR inputs, the game's readings `gs/gg/gb`: those are
the inputs this fit replays. The policy's commands (`cs/cg/cb`) do not move the
car; finetune_real.py compares them with your inputs before and after training.

What is fitted, per combo, starting from the sim3 car the policy was trained in
(the dataset's `<combo>.dyn.json`, dynamics.py):

- the steering-to-yaw response: the wheel angle per steer reading G, its bias,
  front and rear cornering stiffness, the dead time, the column lag and the
  tyre relaxation length (sim3's limits hold: stiffness in a slick's range,
  dead time at most DELAY_MAX steps);
- the envelope's throttle, brake and coasting strength, and its grip (never
  above 1: a kinder car than the envelope is how a policy learns to go off,
  realtrain.py's rule).

The test is a replay: every 1.5 s window of the real driving is driven again
through the whole sim3 car (dynamics.substep, exactly as env.LapEnv steps it)
from the real state with the real steer, gas and brake, nothing held to the
real car on the way, and compared with what the real car did: where it ended
up (offset from the line), its yaw rate and its speed on the way. The
telemetry has no yaw angle, so "yaw rate" is the heading rate of the driven
path (path curvature x speed) and body slip is not observed: the offset after
1.5 s stands in for it, as in dynamics.py. The fit minimises the three errors,
each relative to the sim3 car's, by coordinate refinement.

The fit is kept only if it lowers the training error by 3 % or more, and the
scales are pulled toward 1 by how few windows support them (a live session is
short; a replay of all your laps is not).

Logs of the RL driver's own drives (mode "drive": the night loop's episodes,
#357) are weighted up: they hold the states the policy actually gets into on
the real car (a launch at 50 km/h, a drift toward the edge), which your laps
never visit. When both kinds are present the drive windows carry at least
NIGHT_SHARE of the fit's weight, are never dropped by the MAX_TRAIN_WINDOWS
sample, and their held-out error is reported on its own (`held_out_night`).

Errors are reported before (the sim3 car as trained) and after (corrected) on
**held-out laps**: by default the laps not in the policy's dataset (never seen
by the sim3 fit either), else every fourth lap. Output: `<out>/<combo>.sysid.json`.

    python -m laptrace_ml.sysid --logs DIR_OR_FILES --data <dataset dir> --db <COPY of laptrace.db> --out DIR [--combo C]
"""

from __future__ import annotations

import argparse
import copy
import dataclasses
import json
import math
import time
from pathlib import Path

import numpy as np
import torch

from . import dynamics as Y
from .data import RATE_HZ

W = int(Y.WINDOW_S * RATE_HZ)  # 45 steps
STRIDE = 10
V_MIN = 10.0  # m/s: windows start no slower (dynamics.windows)
GAP_S = 1.5 / RATE_HZ  # a longer gap splits a segment
MIN_WINDOWS = 60  # fewer and the lateral fit is not attempted
KEEP_GAIN = 0.97  # a fitted change must take the training error to <= 97 % of the sim3 car's
PRIOR_WIN = 30.0  # scales are pulled toward 1 by PRIOR_WIN / (PRIOR_WIN + windows)
SCALE_RANGE = (0.7, 1.3)
GRIP_RANGE = (0.85, 1.0)
MAX_TRAIN_WINDOWS = 3000
HOLDOUT_EVERY = 4
LIVE_LAP_BASE = 1_000_000  # live laps get keys above this (DB lap ids stay below)
NIGHT_SHARE = 0.3  # the RL driver's own drive windows carry at least this share of the fit's weight


# ---------------------------------------------------------------- the logs


def read_log(path: Path) -> dict:
    """A shadow log: its header, frames and lap lines."""
    head, frames, laps, end = {}, [], [], None
    for line in Path(path).read_text().splitlines():
        if not line.strip():
            continue
        try:
            d = json.loads(line)
        except ValueError:
            continue  # a log cut mid-line (killed session)
        k = d.get("kind")
        if k == "header":
            head = d
        elif k == "lap":
            laps.append(d)
        elif k == "end":
            end = d
        elif "gs" in d:
            frames.append(d)
    return dict(path=str(path), header=head, frames=frames, laps=laps, end=end)


def find_logs(paths: list[Path]) -> list[Path]:
    out = []
    for p in paths:
        p = Path(p)
        out += sorted(p.rglob("*.jsonl")) if p.is_dir() else [p]
    return out


def _num(fr: list[dict], k: str) -> np.ndarray:
    return np.array([np.nan if f.get(k) is None else f[k] for f in fr], dtype=np.float64)


def heading_err(x, z, station, track) -> np.ndarray:
    """Heading against the line (+ = pointing left of it), from the centred difference of the path:
    drive.Observer looks one frame back (it runs live), which lags a frame in every corner -- about
    0.3 m of offset over a 1.5 s replay."""
    i = np.round(np.mod(station, track.length)).astype(int) % track.n
    dx, dz = np.gradient(x), np.gradient(z)
    nd = np.maximum(np.hypot(dx, dz), 1e-6)
    fx, fz = dx / nd, dz / nd
    tl, tt = track.left[i], track.t[i]
    return np.arctan2(fx * tl[:, 0] + fz * tl[:, 1], fx * tt[:, 0] + fz * tt[:, 1])


def segments(logs: list[dict], track) -> list[dict]:
    """Contiguous stretches of one combo's frames (no gap, no flagged frame), as arrays."""
    from .env import path_curvature

    segs = []
    for li, lg in enumerate(logs):
        if lg["header"].get("combo") not in (None, track.combo):
            continue
        fr = lg["frames"]
        if not fr:
            continue
        t = _num(fr, "t")
        lap = np.array([int(f.get("lap", -1)) for f in fr])
        if lg["header"].get("mode") != "replay":
            # live: `lap` is the game's lap count, the same 0, 1, 2... in every session -- make it unique
            lap = LIVE_LAP_BASE * (li + 1) + lap + 1  # a drive log has no lap (-1): its key must stay >= LIVE_LAP_BASE
        night = lg["header"].get("mode") == "drive"
        bad = np.array([bool(f.get("bad")) for f in fr])
        cut = np.r_[True, (np.diff(t) > GAP_S) | (np.diff(t) <= 0) | (lap[1:] != lap[:-1])]
        starts = np.nonzero(cut)[0].tolist() + [len(fr)]
        for a, b in zip(starts[:-1], starts[1:]):
            # split again at flagged frames (off, spin, stale): those are not the car's normal response
            idx = np.arange(a, b)
            ok = ~bad[a:b]
            runs = np.split(idx, np.nonzero(np.diff(ok.astype(int)))[0] + 1)
            for r in runs:
                if len(r) < W + Y.DELAY_MAX + 10 or bad[r[0]]:
                    continue
                g = lambda k: _num([fr[i] for i in r], k)
                x, z, v = g("x"), g("z"), g("v") / 3.6
                st = g("st")
                if not (np.isfinite(x).all() and np.isfinite(z).all() and np.isfinite(st).all() and np.isfinite(v).all()):
                    continue
                st = st + track.length * np.cumsum(np.r_[0, np.where(np.diff(st) < -track.length / 2, 1, np.where(np.diff(st) > track.length / 2, -1, 0))])
                kap = path_curvature(x, z)
                segs.append(dict(
                    lap=int(lap[r[0]]), t=g("t"), station=st, offset=g("off"), head=heading_err(x, z, st, track), v=v, x=x, z=z,
                    steer=np.nan_to_num(g("gs")), gas=np.clip(np.nan_to_num(g("gg")), 0, 1), brake=np.clip(np.nan_to_num(g("gb")), 0, 1),
                    cmd=np.stack([np.nan_to_num(g("cs")), np.nan_to_num(g("cg")), np.nan_to_num(g("cb"))], axis=1),
                    kappa=kap, yaw=kap * v, ay=np.abs(kap) * v * v, night=night,
                ))
    return segs


def windows(segs: list[dict]) -> dict:
    """1.5 s stretches: the start state, the inputs (with DELAY_MAX steps before the start, for the
    dead time) and what the real car did after each step: speed, yaw rate, and the offset at the end."""
    D = Y.DELAY_MAX
    out = {k: [] for k in ("s0", "n0", "p0", "k0", "v0", "steer", "gas", "brake", "v", "yaw", "off", "lap", "night")}
    for s in segs:
        v = s["v"]
        for a in range(D + 2, len(v) - W - 2, STRIDE):
            if v[a] < V_MIN:
                continue
            out["s0"].append(s["station"][a]), out["n0"].append(s["offset"][a]), out["p0"].append(s["head"][a])
            out["k0"].append(s["kappa"][a]), out["v0"].append(v[a])
            out["steer"].append(s["steer"][a - D : a + W]), out["gas"].append(s["gas"][a - D : a + W]), out["brake"].append(s["brake"][a - D : a + W])
            out["v"].append(v[a + 1 : a + W + 1]), out["yaw"].append(s["yaw"][a + 1 : a + W + 1])
            out["off"].append(s["offset"][a + W])
            out["lap"].append(s["lap"])
            out["night"].append(bool(s.get("night")))
    dt = {"lap": np.int64, "night": bool}
    return {k: np.array(x, dtype=dt.get(k, np.float64)) for k, x in out.items()}


def take(win: dict, m: np.ndarray) -> dict:
    return {k: v[m] for k, v in win.items()}


# ---------------------------------------------------------------- the replay: the whole sim3 car


UNIT = dict(accel=1.0, brake=1.0, coast=1.0, lat=1.0)


class WinEnv:
    """The parts of env.LapEnv that dynamics.substep reads, one car per window, with the
    envelope scaled (throttle, brakes, grip)."""

    def __init__(self, track, sc: dict, dev="cpu"):
        from .env import FLOOR_V

        T = lambda a: torch.as_tensor(np.asarray(a), dtype=torch.float32, device=dev)
        e = track.env
        self.lat, self.acc, self.brk = T(e.lat * sc["lat"]), T(e.accel * sc["accel"]), T(e.brake * sc["brake"])
        # The floor is what the driver's best lap held at each metre: proven grip, never scaled down
        # with the envelope (a 0.9 grip took 10 % off his own corner speeds and the policy learnt to lift).
        self.floor_ay, self.floor_v, self.floor_k = T(track.floor_ay), T(track.floor_v), FLOOR_V
        self.vmax, self.p_exp, self.bin = float(e.vmax), float(e.combine), float(e.bin_kmh)
        self.curv, self.L = T(track.curv), track.length
        g = getattr(track, "grade", None)  # grade.py: the slope, as env.LapEnv has it
        self.grade = T(g) if g is not None else None

    def slope_acc(self):
        from .data import G_ACC

        return G_ACC * self.grade[torch.round(torch.remainder(self.s, self.L)).long() % len(self.grade)]

    def curv_at(self, s):
        x = torch.remainder(s, self.L)
        i0 = x.floor().long() % len(self.curv)
        w = x - x.floor()
        return self.curv[i0] * (1 - w) + self.curv[(i0 + 1) % len(self.curv)] * w


def car_with(P: Y.DynFit, sc: dict) -> Y.DynFit:
    return dataclasses.replace(P, coast0=P.coast0 * sc["coast"], coast2=P.coast2 * sc["coast"])


class Replay:
    """Each window replayed through the sim3 car (dynamics.substep, as env.LapEnv steps it) from the
    real start state with the real steer, gas and brake (shifted by the car's dead time). Nothing is
    held to the real car on the way: speed, yaw rate and position are the model's."""

    def __init__(self, win: dict, track, dev="cpu", weight: np.ndarray | None = None):
        self.w = {k: torch.as_tensor(v, dtype=torch.float32, device=dev) for k, v in win.items() if k not in ("lap", "night")}
        self.track, self.dev = track, dev
        self.n = len(win["s0"])
        wt = np.ones(self.n) if weight is None else np.asarray(weight, np.float64)
        self.wt = torch.as_tensor(wt / max(float(wt.mean()) if len(wt) else 1.0, 1e-12), dtype=torch.float32, device=dev)  # mean 1

    def run(self, P: Y.DynFit, sc: dict = UNIT):
        w, n_ = self.w, self.n
        env = WinEnv(self.track, sc, self.dev)
        Pc = car_with(P, sc)
        env.s, env.n_, env.psi, env.v = w["s0"].clone(), w["n0"].clone(), w["p0"].clone(), w["v0"].clone()
        D = Y.DELAY_MAX - int(P.delay)
        ds = Y.DynState(n_, self.dev, Pc)
        ds.reset(torch.arange(n_), w["k0"], w["v0"], w["p0"], w["steer"][:, D], Pc)
        rand = dict(grip=torch.ones(n_, device=self.dev), gain=torch.ones(n_, device=self.dev))
        h = 1.0 / RATE_HZ / Y.SUBSTEPS
        Wn = w["v"].shape[1]
        v, yaw = torch.zeros(n_, Wn), torch.zeros(n_, Wn)
        for j in range(Wn):
            st, g, b = w["steer"][:, D + j], w["gas"][:, D + j], w["brake"][:, D + j]
            s0, psi0 = env.s.clone(), env.psi.clone()
            for _ in range(Y.SUBSTEPS):
                Y.substep(env, Pc, ds, st, g, b, h, rand)
            # the heading rate of the path, as the real channel measures it (not the body's yaw rate)
            v[:, j] = env.v
            yaw[:, j] = ((env.psi - psi0) + env.curv_at(0.5 * (s0 + env.s)) * (env.s - s0)) * RATE_HZ
        return env.n_, yaw, v

    def errors(self, P: Y.DynFit, sc: dict = UNIT) -> dict:
        if self.n == 0:
            return dict(offset_m=0.0, yaw_dps=0.0, speed_kmh=0.0, speed_end_kmh=0.0)
        n, yaw, v = self.run(P, sc)
        e_off = torch.nan_to_num((n - self.w["off"]).abs(), nan=50.0).clamp(max=50.0)
        e_yaw = torch.nan_to_num(yaw - self.w["yaw"], nan=3.0).clamp(-3.0, 3.0)
        e_v = torch.nan_to_num((v - self.w["v"]).abs() * 3.6, nan=50.0).clamp(max=50.0)
        wt = self.wt
        return dict(offset_m=float((e_off * wt).mean()), yaw_dps=math.degrees(float((e_yaw.pow(2) * wt[:, None]).mean().sqrt())),
                    speed_kmh=float((e_v * wt[:, None]).mean()), speed_end_kmh=float((e_v[:, -1] * wt).mean()))


# ---------------------------------------------------------------- the fit


def _shrink(k: float, n: int) -> float:
    return 1.0 + (k - 1.0) * n / (n + PRIOR_WIN)


def fit(P0: Y.DynFit, rep: Replay, log=print) -> tuple[Y.DynFit, dict, dict]:
    """Coordinate refinement from the sim3 car over the steering response (G, bias, cf, cr, delay,
    tau_s, sigma) and the envelope scales (throttle, brakes, coasting, grip <= 1), minimising
    offset, yaw-rate and speed error, each relative to the sim3 car's."""
    e0 = rep.errors(P0)
    norm = {k: max(e0[k], 1e-3) for k in ("offset_m", "yaw_dps", "speed_kmh")}
    loss = lambda e: sum(e[k] / norm[k] for k in norm) / len(norm)
    best = [1.0, P0, dict(UNIT), e0]

    def tryp(sc=None, **kw):
        Q = dataclasses.replace(best[1], **kw)
        sc = dict(best[2], **(sc or {}))
        e = rep.errors(Q, sc)
        if loss(e) < best[0]:
            best[:] = [loss(e), Q, sc, e]

    cmin = Y.C_MIN_SIM3
    for rnd in range(3):
        for x in best[1].G * np.linspace(0.8, 1.2, 9):
            tryp(G=float(x))
        for k in ("accel", "brake"):
            for x in best[2][k] * np.linspace(0.85, 1.15, 7):
                tryp(sc={k: float(np.clip(x, *SCALE_RANGE))})
        for x in best[2]["coast"] * np.linspace(0.7, 1.3, 7):
            tryp(sc={"coast": float(np.clip(x, 0.5, 1.6))})
        for x in (0.85, 0.9, 0.94, 0.97, 1.0):
            tryp(sc={"lat": float(np.clip(best[2]["lat"] * x if rnd else x, *GRIP_RANGE))})
        for x in best[1].cf * np.array([0.8, 0.9, 1.1, 1.25]):
            tryp(cf=float(np.clip(x, cmin, Y.C_MAX)))
        for x in best[1].cr * np.array([0.8, 0.9, 1.1, 1.25]):
            tryp(cr=float(np.clip(x, cmin, Y.C_MAX * 1.6)))
        for x in range(Y.DELAY_MAX + 1):
            tryp(delay=int(x))
        for x in (0.0, 0.03, 0.06, 0.1, 0.15):
            tryp(tau_s=float(x))
        for x in Y.SIGMAS:
            tryp(sigma=float(x))
        span = 0.02 / max(abs(best[1].G), 1e-3)
        for x in best[1].bias + np.linspace(-1, 1, 9) * span:
            tryp(bias=float(x))
        Q, e = best[1], best[3]
        log(f"    round {rnd + 1}: offset {e['offset_m']:.3f} m, yaw {e['yaw_dps']:.2f} deg/s, speed {e['speed_kmh']:.2f} km/h "
            f"(sim3 car {e0['offset_m']:.3f}, {e0['yaw_dps']:.2f}, {e0['speed_kmh']:.2f}): G {Q.G:.4f} cf {Q.cf:.1f} cr {Q.cr:.1f} delay {Q.delay} "
            f"tau {Q.tau_s} sigma {Q.sigma} bias {Q.bias:.4f}, scales { {k: round(v, 3) for k, v in best[2].items()} }")
    return best[1], best[2], dict(before=e0, after=best[3], loss_ratio=best[0])


def split_laps(laps: list[int], seen: set[int]) -> tuple[list[int], list[int], str]:
    """Held-out laps: those the policy's dataset never saw (when there are 2+), else every fourth."""
    new = [l for l in laps if l not in seen and l < LIVE_LAP_BASE]
    if len(new) >= 2 and len(new) < len(laps):
        return [l for l in laps if l in seen or l >= LIVE_LAP_BASE], new, "laps not in the policy's dataset"
    ho = [l for i, l in enumerate(laps) if i % HOLDOUT_EVERY == 1]
    return [l for l in laps if l not in ho], ho, f"every {HOLDOUT_EVERY}th lap"


def night_weights(night: np.ndarray, share: float = NIGHT_SHARE) -> np.ndarray:
    """Per-window weights: the RL driver's own drive windows carry at least `share` of the total
    (more if they are more of the windows already); 1 for everything when only one kind is present."""
    night = np.asarray(night, bool)
    k, n = int(night.sum()), len(night)
    w = np.ones(n)
    if 0 < k < n and k / n < share:
        w[night] = share / (1 - share) * (n - k) / k
    return w


def identify(track, logs: list[dict], seen: set[int] | None = None, log=print, night_share: float = NIGHT_SHARE) -> dict:
    """The whole fit for one combo; `track.dyn` is the sim3 car the policy was trained in."""
    if track.dyn is None:
        raise SystemExit(f"{track.combo}: the dataset has no <combo>.dyn.json (sim3 car) to correct")
    P0 = copy.deepcopy(track.dyn)
    segs = segments(logs, track)
    win = windows(segs)
    laps = sorted({int(s["lap"]) for s in segs})
    with_win = sorted(set(win["lap"].tolist()))
    tr_laps, ho_laps, how = split_laps(with_win, seen or set())
    res = dict(combo=track.combo, created=time.strftime("%Y-%m-%dT%H:%M:%S"), logs=[lg["path"] for lg in logs],
               frames=int(sum(len(s["t"]) for s in segs)), segments=len(segs), laps=laps, laps_train=tr_laps, laps_held_out=ho_laps,
               held_out_rule=how, inputs="the game's steer/gas/brake readings (gs/gg/gb): in shadow mode they drive the car",
               base_dyn=P0.to_json(), dyn=P0.to_json(), scales=dict(UNIT), kept=dict(fit=False), notes=[])
    w_tr, w_ho = take(win, np.isin(win["lap"], tr_laps)), take(win, np.isin(win["lap"], ho_laps))
    if len(w_tr["s0"]) > MAX_TRAIN_WINDOWS:
        # the sample drops only windows of your laps: the RL driver's own drives are few and all kept
        nt = np.nonzero(w_tr["night"])[0]
        rest = np.nonzero(~w_tr["night"])[0]
        keep = max(MAX_TRAIN_WINDOWS - len(nt), 0)
        pick = np.random.default_rng(0).choice(rest, min(keep, len(rest)), replace=False) if keep else np.array([], int)
        w_tr = take(w_tr, np.sort(np.r_[nt, pick].astype(int)))
    res["windows_train"], res["windows_held_out"] = int(len(w_tr["s0"])), int(len(w_ho["s0"]))
    res["windows_night_train"], res["windows_night_held_out"] = int(w_tr["night"].sum()), int(w_ho["night"].sum())
    n = res["windows_train"]
    wt_tr = night_weights(w_tr["night"], night_share)
    res["night_weight"] = round(float(wt_tr[w_tr["night"]].max()), 2) if res["windows_night_train"] else None
    nw = f", weight x{res['night_weight']}" if res["night_weight"] else ""
    log(f"  {track.combo}: {res['frames']} frames, {len(segs)} segments, laps {len(tr_laps)} train / {len(ho_laps)} held out ({how}), "
        f"windows {n} / {res['windows_held_out']} (the RL driver's own: {res['windows_night_train']} / {res['windows_night_held_out']}{nw})")
    if n < MIN_WINDOWS or res["windows_held_out"] < 5:
        res["notes"].append(f"too little data ({n} training / {res['windows_held_out']} held-out windows, need {MIN_WINDOWS} / 5): no correction")
        return res
    P1, sc, info = fit(P0, Replay(w_tr, track, weight=wt_tr), log)
    res["fit_train"] = info
    if info["loss_ratio"] <= KEEP_GAIN:
        res["kept"]["fit"] = True
        sc = {k: _shrink(v, n) for k, v in sc.items()}
    else:
        P1, sc = copy.deepcopy(P0), dict(UNIT)
        res["notes"].append(f"the fit lowered the training error by only {1 - info['loss_ratio']:.1%}: sim3 car kept")
    res["scales"] = {k: round(float(v), 4) for k, v in sc.items()}
    res["dyn"] = P1.to_json()

    # held out: the sim3 car as trained against the corrected one
    rep_ho = Replay(w_ho, track)
    before, after = rep_ho.errors(P0), rep_ho.errors(P1, res["scales"])
    res["held_out"] = dict(before=before, after=after)
    if 0 < res["windows_night_held_out"]:
        rep_n = Replay(take(w_ho, w_ho["night"]), track)
        res["held_out_night"] = dict(before=rep_n.errors(P0), after=rep_n.errors(P1, res["scales"]))
    log(f"  {track.combo} held out: offset {before['offset_m']:.3f} -> {after['offset_m']:.3f} m, yaw {before['yaw_dps']:.2f} -> {after['yaw_dps']:.2f} deg/s, "
        f"speed {before['speed_kmh']:.2f} -> {after['speed_kmh']:.2f} km/h; scales {res['scales']}")
    return res


# ---------------------------------------------------------------- the corrected car


def corrected(track, sj: dict):
    """A copy of an env.Track whose sim3 car is the identified one."""
    from .simlap import Envelope

    s = sj["scales"]
    t = copy.copy(track)
    e = track.env
    t.env = Envelope(e.bin_kmh, (e.lat * s["lat"]).astype(e.lat.dtype), (e.brake * s["brake"]).astype(e.brake.dtype),
                     (e.accel * s["accel"]).astype(e.accel.dtype), e.vmax, e.combine)
    P = Y.DynFit(**sj["dyn"])
    P.coast0, P.coast2 = P.coast0 * s["coast"], P.coast2 * s["coast"]
    t.dyn = P
    t.floor_ay = track.floor_ay  # proven grip: not scaled (WinEnv)
    return t


def load_track(data: Path, combo: str, conn):
    """The dataset's Track with simlap's envelope from the DB copy (as rl.py builds it)."""
    from . import simlap
    from .env import Track

    info = json.loads((data / f"{combo}.json").read_text())
    ep = data / f"{combo}.edges.json"
    edges = json.loads(ep.read_text()) if ep.exists() else None
    res = simlap.compute(conn, info["game"], info["track"], info["layout"], info["car"], edges["center"] if edges and not edges.get("approx") else None)
    from . import grade

    return grade.apply(Track(data, combo, res.env), conn), info


def main(argv=None):
    import sqlite3

    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--logs", type=Path, nargs="+", required=True, help="shadow logs (.jsonl) or directories of them")
    ap.add_argument("--data", type=Path, required=True, help="the policy's dataset dir (with <combo>.dyn.json)")
    ap.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db (for simlap's envelope)")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--combo", action="append", help="default: every combo the logs name that the dataset has")
    a = ap.parse_args(argv)
    if "/.local/share/laptrace/" in str(a.db.resolve()):
        raise SystemExit("refusing to read the live database: copy it first (see ml/README.md)")
    torch.set_num_threads(4)
    logs = [read_log(p) for p in find_logs(a.logs)]
    have = set(json.loads((a.data / "manifest.json").read_text()))
    combos = a.combo or sorted({lg["header"].get("combo") for lg in logs} & have)
    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    a.out.mkdir(parents=True, exist_ok=True)
    for c in combos:
        track, info = load_track(a.data, c, conn)
        seen = {int(m["id"]) for m in info["laps"] if "id" in m}
        res = identify(track, [lg for lg in logs if lg["header"].get("combo") == c], seen)
        (a.out / f"{c}.sysid.json").write_text(json.dumps(res, indent=1))
        print(f"{c}: wrote {a.out / f'{c}.sysid.json'}")


if __name__ == "__main__":
    main()
