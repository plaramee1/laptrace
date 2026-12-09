"""A drivable lap environment on the car's learned limits (#98 phase 3).

simlap.rs answers "how fast could this car go round this line"; it does not
take inputs. To train a driver against it, this module turns the same limits
into a car that is *driven*: a point mass on the track's reference line,
stepped at the dataset's 30 Hz, with steering, throttle and brake in, and the
car's envelope from simlap (lateral, braking and forward acceleration per speed
bin, combined through the friction ellipse with its learnt exponent) as the
hard limit of what the tyres give.

Per substep (two per 1/30 s step), batched over many cars on the GPU:

- steering -> path curvature: kappa = g * steer / (1 + u v^2), fitted per
  combo from the driver's laps,
  reached through a first-order lag tau, with a steer bias; (g, u, tau,
  bias) identified by replaying his steering from his own state over 1.5 s
  stretches of his laps and matching where his car went; the steering wheel turns no faster
  than the driver ever turned it (99.5th percentile rate, +25 %).
- pedals -> longitudinal: gas * accel(v) - (1 - gas) * coast - brake * brake(v),
  never more than the envelope's accel(v) or brake(v); coast is the median
  deceleration of the driver's laps with both pedals up.
- simlap's floor, as grip: where the driver's best lap held more lateral
  acceleration than the envelope gives (lat(v) is a 95th percentile, and thin
  at high speed), what he held at that metre is allowed there, up to his speed
  there +2 % — as simlap allows the speed he reached at that point.
- the limit: (a_y/lat)^p + (a_x/long(v))^p above 1 is scaled back to
  the ellipse, and a little below it the further past it the demand is (a tyre
  past its peak slides: -SLIDE_LOSS per 100 % over, down to SLIDE_FLOOR of the
  limit) — in a corner taken too fast the car runs wide, braking too hard in a
  corner brakes less. No gain can come from exceeding the limits, and riding
  past them costs time; `over` logs how much of a lap a driver asks for more.
- the track: off when the car's centre is more than OFF_M past an edge
  (/api/track-edges), or it turns more than 1 rad from the line (a spin).

Observations are the phase-1 inputs exactly (data.py): speed, offset from the
line (+ = left), heading against it, and the line's curvature every 10 m over
the next 200 m; the policy sees the last SEQ of them like the phase-1 GRU.

sim2 (kind "dynamic", dynamics.py): the same environment with a body -- a
bicycle model with yaw inertia, weight transfer, gears and a steering response
fitted to the driver's laps -- used when the dataset has `<combo>.dyn.json`. The
envelope stays the cap. Domain randomisation (`rand`, per car, drawn at each
reset): grip x U(1 - GRIP_RAND, 1 + GRIP_RAND), steering gain x
U(1 - GAIN_RAND, 1 + GAIN_RAND), input lag of 0..LAG_MAX steps (0-100 ms) and
a little telemetry noise on what the policy sees; `car` fixes one such car
for an evaluation.
"""

from __future__ import annotations

import json
import os
from dataclasses import dataclass
from pathlib import Path

import numpy as np
import torch

from . import simlap

RATE_HZ = 30
DT = 1.0 / RATE_HZ
SUBSTEPS = 2
FLOOR_HOLD_S = 0.5
FLOOR_V = 1.02
SLIDE_LOSS = 0.3
SLIDE_FLOOR = 0.85
# Off when the car's centre crosses an edge (#379). It was 0.75 m past (about two wheels
# out), which made the kerbs free, flat track in the sim; in AC they throw the car, and the
# RL car went off at Lime Rock's ~460 m and ~1957 m with its centre 0.6-0.75 m past the edge
# where the driver's own laps keep it 0.15-0.24 m inside. The last EDGE_SOFT_M before the edge
# costs up to EDGE_PENALTY a step, so the policy keeps a margin instead of learning from crashes.
OFF_M = 0.0
EDGE_SOFT_M = 0.4
EDGE_PENALTY = 0.1  # per step at the edge (at 120 km/h a step is worth ~0.11 in progress)
SPIN_RAD = 1.0
SEQ = 30
N_AHEAD = 20
STEP_AHEAD_M = 10.0
REWARD_PER_M = 0.1
OFF_PENALTY = 10.0
SPIN_BETA = 0.35  # dynamic car: sliding more than 20 degrees is a spin
GRIP_RAND = 0.07
GAIN_RAND = 0.15
LAG_MAX = 2  # steps of 1/30 s: 0-67 ms on top of the car's own dead time (sim2: 3 steps, with no dead time)
NOISE = (0.15, 0.05, 0.005)  # speed m/s, offset m, heading rad (1 sd)

from .data import BASE_OBS, DYN_NOISE, DYN_OBS, DYN_SD, G_ACC, REWARDS, has_dyn, is_v2, pedals, v2_extra, widen_norm  # noqa: E402,F401 (#377)



def dyn_raw(yaw, ay, ax, steer, v, xp=None):
    """DYN_OBS for the sim's cars (torch)."""
    slide = yaw - ay / v.clamp(min=5.0)
    return torch.stack([yaw, ay, ax, steer, slide], dim=1)


def _sm(v, h):
    k = np.ones(2 * h + 1) / (2 * h + 1)
    return np.convolve(np.pad(v, h, mode="edge"), k, mode="valid")


def path_curvature(x, z):
    """Signed curvature of a driven path at 30 Hz (+ = left, as data.RefLine)."""
    x, z = _sm(np.asarray(x, float), 3), _sm(np.asarray(z, float), 3)
    vx, vz = np.gradient(x), np.gradient(z)
    h = np.unwrap(np.arctan2(vz, vx))
    return -np.gradient(h) / np.maximum(np.hypot(vx, vz), 1e-3)


@dataclass
class CarFit:
    """How the driver's steering moves the car, identified from his laps."""

    gain: float  # curvature per unit steer at walking pace (negative: + steer = right)
    u: float  # fall of the gain with v^2 (understeer-like)
    tau: float  # lag from steering to curvature, s
    bias: float  # steer reading that drives straight
    steer_rate: float  # max |d steer / dt|, per second
    steer_lock: float  # max |steer|
    coast: float  # m/s^2, both pedals up
    regression_gain: float  # the plain least-squares gain, for comparison
    replay_err_m: float  # offset error after WINDOW_S replaying his steering, mean abs
    replay_err_naive_m: float  # the same, steering ignored (car keeps its heading relative to the line)

    def to_json(self):
        return self.__dict__.copy()


# The steering lock the policy may use: twice the most the driver ever steered on
# these laps, at most full lock. It was the 99.9th percentile x 1.1 (0.24 at Lime
# Rock in the MX5), which left no room to correct: the RL car went off the kink at
# ~460 m pinned at 0.24 where the driver's own corrections reached 0.32 (#375).
STEER_LOCK_MARGIN = 2.0


def steer_lock(targets) -> float:
    """The lock for a combo from its laps' steering targets (any iterable of arrays)."""
    a = np.abs(np.concatenate([np.asarray(t, dtype=np.float64).ravel() for t in targets]))
    return float(min(1.0, a.max() * STEER_LOCK_MARGIN)) if a.size else 1.0


WINDOW_S = 1.5


def _windows(laps, curv_at, length):
    """1.5 s stretches of the driver's valid laps: start state, his steer and speed along them."""
    W = int(WINDOW_S * RATE_HZ)
    S0, N0, P0, ST, V, OFF = [], [], [], [], [], []
    for l in laps:
        st, tg, stn = l["state"], l["target"], l["station"]
        for a in range(30, len(st) - W - 30, 10):
            if st[a, 0] < 10:
                continue
            S0.append(stn[a]), N0.append(st[a, 1]), P0.append(st[a, 2])
            ST.append(tg[a : a + W, 0]), V.append(st[a : a + W, 0]), OFF.append(st[a + W, 1])
    return tuple(np.array(x) for x in (S0, N0, P0, ST, V, OFF))


def _replay(win, curv_at, gain, u, tau, bias):
    s, n, psi, steer, v, _ = win
    s, n, psi = s.copy(), n.copy(), psi.copy()
    k = curv_at(s)
    h = DT / SUBSTEPS
    for j in range(steer.shape[1]):
        for _ in range(SUBSTEPS):
            vv = np.maximum(v[:, j], 0.5)
            kc = gain * (steer[:, j] - bias) / (1 + u * vv * vv)
            k = k + (kc - k) * min(h / tau, 1.0) if tau > 0 else kc
            kr = curv_at(s)
            sdot = vv * np.cos(psi) / np.maximum(1 - n * kr, 0.2)
            s = s + sdot * h
            n = n + vv * np.sin(psi) * h
            psi = psi + (k * vv - kr * sdot) * h
    return n


def fit_car(laps: list[dict], curv_at, length) -> CarFit:
    S, K, V, G, B, A, R = [], [], [], [], [], [], []
    for l in laps:
        st, tg = l["state"], l["target"]
        kap = path_curvature(l["x"], l["z"])
        v = st[:, 0]
        a = np.gradient(_sm(v, 3)) * RATE_HZ
        ok = v > 8
        S.append(tg[ok, 0]), K.append(kap[ok]), V.append(v[ok]), G.append(tg[ok, 1]), B.append(tg[ok, 2]), A.append(a[ok])
        R.append(np.abs(np.diff(tg[:, 0])) * RATE_HZ)
    S, K, V, G, B, A, R = map(np.concatenate, (S, K, V, G, B, A, R))
    X = S / (1 + 0.0005 * V**2)
    g0 = float(X @ K / (X @ X))
    # System identification: replay his steering from his state for WINDOW_S and
    # keep the (gain, u, tau, bias) whose path ends nearest his. Plain regression
    # of curvature on a noisy steer reading underestimates the gain.
    win = _windows(laps, curv_at, length)
    rng = np.random.default_rng(0)
    if len(win[0]) > 3000:
        pick = rng.choice(len(win[0]), 3000, replace=False)
        win = tuple(w[pick] for w in win)
    err = lambda g, u, tau, b: float(np.mean(np.abs(_replay(win, curv_at, g, u, tau, b) - win[5])))
    best = None
    for m in np.linspace(0.6, 3.0, 13):
        for u in (0.0, 0.0003, 0.0006, 0.001, 0.0015, 0.002, 0.003):
            e = err(g0 * m, u, 0.1, 0.0)
            if best is None or e < best[0]:
                best = (e, g0 * m, u, 0.1, 0.0)
    _, g, u, tau, b = best
    span = float(np.percentile(np.abs(S), 90))
    for _ in range(2):  # coordinate refinement
        for gg in g * np.linspace(0.85, 1.15, 7):
            e = err(gg, u, tau, b)
            if e < best[0]:
                best = (e, gg, u, tau, b)
        _, g, u, tau, b = best
        for uu in u + np.linspace(-0.0003, 0.0003, 5):
            if uu >= 0 and (e := err(g, uu, tau, b)) < best[0]:
                best = (e, g, uu, tau, b)
        _, g, u, tau, b = best
        for tt in (0.03, 0.06, 0.1, 0.15, 0.2, 0.3):
            if (e := err(g, u, tt, b)) < best[0]:
                best = (e, g, u, tt, b)
        _, g, u, tau, b = best
        for bb in np.linspace(-0.1, 0.1, 9) * span:
            if (e := err(g, u, tau, bb)) < best[0]:
                best = (e, g, u, tau, bb)
        _, g, u, tau, b = best
    naive = float(np.mean(np.abs(_replay(win, curv_at, 0.0, 0.0, 1e9, 0.0) - win[5])))
    coast_mask = (G < 0.05) & (B < 0.05) & (V > 15)
    coast = float(-np.median(A[coast_mask])) if coast_mask.sum() > 50 else 2.0
    return CarFit(gain=float(g), u=float(u), tau=float(tau), bias=float(b), steer_rate=float(np.percentile(R, 99.5) * 1.25), steer_lock=steer_lock(l["target"][:, 0] for l in laps), coast=max(coast, 0.5),
                  regression_gain=g0, replay_err_m=float(best[0]), replay_err_naive_m=naive)


class Track:
    """One combo's line, edges, car limits and the driver's laps, from the dataset."""

    def __init__(self, data: Path, combo: str, env: simlap.Envelope, dyn="auto"):
        self.combo = combo
        self.info = json.loads((data / f"{combo}.json").read_text())
        z = np.load(data / f"{combo}.npz")
        self.p = z["ref_p"].astype(np.float64)
        self.curv = z["ref_curv"].astype(np.float64)
        self.n = len(self.p)
        self.length = float(self.n)  # REF_STEP_M = 1
        t = np.roll(self.p, -1, axis=0) - np.roll(self.p, 1, axis=0)
        t /= np.linalg.norm(t, axis=1, keepdims=True)
        self.t = t
        self.left = np.stack([t[:, 1], -t[:, 0]], axis=1)
        self.laps = {}
        for m in self.info["laps"]:
            k = m["k"]
            self.laps[k] = {n: z[f"lap{k}_{n}"].astype(np.float64) for n in ("state", "ahead", "target", "station", "t", "x", "z")}
            self.laps[k]["meta"] = m
        ep = data / f"{combo}.edges.json"
        self.edges_approx = True
        self.wl = np.full(self.n, 5.0)
        self.wr = np.full(self.n, 5.0)
        if ep.exists():
            e = json.loads(ep.read_text())
            c, L, R = (np.array(e[k], float) for k in ("center", "left", "right"))
            self.edges_approx = bool(e.get("approx"))
            idx = np.empty(self.n, int)
            for a in range(0, self.n, 512):
                d2 = ((self.p[a : a + 512, None, :] - c[None, :, :]) ** 2).sum(-1)
                idx[a : a + 512] = d2.argmin(1)
            self.wl = np.maximum(((L[idx] - self.p) * self.left).sum(1), 0.5)
            self.wr = np.maximum(((self.p - R[idx]) * self.left).sum(1), 0.5)
        valid = [l for l in self.laps.values() if l["meta"]["valid"]]
        self.fit = fit_car(valid, self.curv_at, self.length)
        from .dynamics import DynFit

        dp = data / f"{combo}.dyn.json"
        self.dyn = DynFit.load(dp) if dyn == "auto" and dp.exists() else (dyn if isinstance(dyn, DynFit) else None)
        self.edges_source = json.loads(ep.read_text()).get("source", "server") if ep.exists() else "none (+-5 m)"
        self.env = env
        self.best_k = min(valid, key=lambda l: l["meta"]["lap_ms"])["meta"]["k"]
        self.floor_ay, self.floor_v = self._grip_floor(self.laps[self.best_k])
        # Start states for training: every sample of every valid lap.
        self.starts = np.concatenate(
            [np.stack([l["station"] % self.length, l["state"][:, 1], l["state"][:, 2], l["state"][:, 0], l["target"][:, 0]], axis=1) for l in valid]
        )
        self.starts = self.starts[self.starts[:, 3] > 5]

    def _grip_floor(self, lap):
        """simlap's floor, as grip: the lateral acceleration the driver's best lap
        held (least over FLOOR_HOLD_S) at each metre of the line, and his speed there."""
        ay = np.abs(path_curvature(lap["x"], lap["z"])) * lap["state"][:, 0] ** 2
        h = max(int(FLOOR_HOLD_S / 2 * RATE_HZ), 1)
        held = np.array([ay[max(i - h, 0) : i + h + 1].min() for i in range(len(ay))])
        i = np.round(lap["station"]).astype(int) % self.n
        fa, fv = np.zeros(self.n), np.zeros(self.n)
        np.maximum.at(fa, i, held)
        np.maximum.at(fv, i, lap["state"][:, 0])
        # Metres no sample fell on take their neighbours'.
        got = np.zeros(self.n, bool)
        got[i] = True
        idx = np.arange(self.n)
        fa = np.interp(idx, idx[got], fa[got], period=self.n)
        fv = np.interp(idx, idx[got], fv[got], period=self.n)
        return fa, fv

    def curv_at(self, s):
        x = np.mod(s, self.length)
        i0 = np.floor(x).astype(int) % self.n
        w = x - np.floor(x)
        return self.curv[i0] * (1 - w) + self.curv[(i0 + 1) % self.n] * w

    def eval_start(self) -> list:
        """Where the evaluation lap starts: the point of the driver's best lap on a
        straight where he is closest to the line and parallel to it (the EVO
        line's start-line seam makes the lap's own first sample a poor start)."""
        b = self.laps[self.best_k]
        st, stn = b["state"], b["station"]
        straight = np.abs(self.curv_at(stn)) < 1 / 1000
        score = np.abs(st[:, 1]) + 20 * np.abs(st[:, 2]) + np.where(straight & (st[:, 0] > 20), 0, 1e6)
        i = int(np.argmin(score))
        return [float(stn[i] % self.length), float(st[i, 1]), float(st[i, 2]), float(st[i, 0]), float(b["target"][i, 0])]

    def width_check(self) -> dict:
        """How often the driver's own valid laps are past an edge by OFF_M (a sanity check of the edges)."""
        tot, out = 0, 0
        for l in self.laps.values():
            if not l["meta"]["valid"]:
                continue
            i = np.round(l["station"]).astype(int) % self.n
            off = l["state"][:, 1]
            tot += len(off)
            out += int(((off > self.wl[i] + OFF_M) | (off < -(self.wr[i] + OFF_M))).sum())
        return dict(samples=tot, past_edge=out, share=out / max(tot, 1))

    def world(self, station, offset):
        i = np.round(np.asarray(station)).astype(int) % self.n
        return self.p[i] + self.left[i] * np.asarray(offset)[:, None]


class LapEnv:
    """N cars on one track, stepped together on `device`."""

    def __init__(self, track: Track, norm: dict, n: int, device, max_steps: int = 600, seed: int = 0, kind: str | None = None,
                 rand: bool = False, car: dict | None = None):
        self.tr, self.N, self.dev, self.max_steps = track, n, device, max_steps
        self.kind = kind or ("dynamic" if track.dyn is not None else "point")
        if self.kind == "dynamic" and track.dyn is None:
            raise ValueError(f"{track.combo}: no dynamic car fitted (<combo>.dyn.json)")
        self.rand, self.car = rand, car
        self.rand_k = 1.0  # sim3 curriculum: share of the randomisation ranges drawn (0..1)
        self.vcap, self.cap_scale = None, None  # sim3 curriculum: no gas above cap_scale x simlap's speed at that metre
        self.floor_k = FLOOR_V
        T = lambda a: torch.as_tensor(np.asarray(a), dtype=torch.float32, device=device)
        self.curv, self.wl, self.wr = T(track.curv), T(track.wl), T(track.wr)
        g = getattr(track, "grade", None)  # grade.py: the slope (None: flat)
        self.grade = T(g) if g is not None else None
        e = track.env
        self.lat, self.brk, self.acc = T(e.lat), T(e.brake), T(e.accel)
        self.floor_ay, self.floor_v = T(track.floor_ay), T(track.floor_v)
        self.vmax, self.p_exp, self.bin = float(e.vmax), float(e.combine), float(e.bin_kmh)
        f = track.fit
        self.gain, self.u, self.tau, self.bias, self.rate, self.coast, self.lock = f.gain, f.u, f.tau, f.bias, f.steer_rate, f.coast, f.steer_lock
        self.mu, self.sd = T(norm["mu"]), T(norm["sd"])
        self.steer_mu, self.steer_sd = norm["steer_mu"], norm["steer_sd"]
        self.L = track.length
        self.starts = T(track.starts)
        self.focus = None  # optional sampling weights over self.starts
        self.gen = torch.Generator(device=device)
        self.gen.manual_seed(seed)
        z = lambda: torch.zeros(n, device=device)
        self.s, self.n_, self.psi, self.v, self.kcar, self.steer = z(), z(), z(), z(), z(), z()
        self.steps = torch.zeros(n, dtype=torch.long, device=device)
        # Per-car randomisation (1, 1, 0 lag: the nominal car), the input-lag buffer.
        self.rgrip, self.rgain = torch.ones(n, device=device), torch.ones(n, device=device)
        self.rlag = torch.zeros(n, dtype=torch.long, device=device)
        self.noise = bool(rand or (car and car.get("noise")))
        from .dynamics import DELAY_MAX

        # The car's own dead time (sim3's fitted `delay`) plus the randomised input lag.
        self.delay = int(getattr(track.dyn, "delay", 0)) if self.kind == "dynamic" and track.dyn is not None else 0
        self.abuf = torch.zeros(n, LAG_MAX + DELAY_MAX + 1, 3, device=device)
        self.fresh = torch.ones(n, dtype=torch.bool, device=device)
        if self.kind == "dynamic":
            from .dynamics import DynState

            self.ds = DynState(n, device, track.dyn)
        self.dyn_obs = has_dyn(norm)
        self.v2 = is_v2(norm)  # data.py: width and far curvature too (generic.py)
        self.hist = torch.zeros(n, SEQ, len(norm["mu"]), device=device)
        # The model's training settings (data.train_settings); absent: as before.
        self.gas_floor = norm.get("gas_floor")
        self.off_penalty = float(norm.get("off_penalty", OFF_PENALTY))
        reward = norm.get("reward", "progress")
        if reward not in REWARDS:
            raise ValueError(f"reward {reward!r}: one of {REWARDS}")
        self.vref = T(simlap_speed(track)) if reward == "ideal" else None
        self.ahead_off = torch.arange(N_AHEAD, device=device, dtype=torch.float32) * STEP_AHEAD_M

    # -- lookups
    def _table(self, tab, v):
        i = (v.clamp(min=0) * 3.6 / self.bin).long().clamp(max=len(tab) - 1)
        return tab[i]

    def curv_at(self, s):
        x = torch.remainder(s, self.L)
        i0 = x.floor().long() % len(self.curv)
        i1 = (i0 + 1) % len(self.curv)
        w = x - x.floor()
        return self.curv[i0] * (1 - w) + self.curv[i1] * w

    def width_at(self, s):
        i = torch.remainder(s, self.L).round().long() % len(self.wl)
        return self.wl[i], self.wr[i]

    # -- observation (data.lap_features order), normalized like the phase-1 model
    def obs(self):
        ahead = self.curv_at_nearest(self.s[:, None] + self.ahead_off[None, :])
        v, n, psi = self.v, self.n_, self.psi
        if self.noise:
            r = torch.randn(3, self.N, device=self.dev, generator=self.gen)
            v, n, psi = v + r[0] * NOISE[0], n + r[1] * NOISE[1], psi + r[2] * NOISE[2]
        x = torch.cat([v[:, None], n[:, None], psi[:, None], ahead], dim=1)
        if self.v2:
            x = torch.cat([x, v2_extra(self.curv_at_nearest, self.width_at, self.s, xp=torch)], dim=1)
        if self.dyn_obs:
            x = torch.cat([x, self.dyn_values()], dim=1)
        return (x - self.mu) / self.sd

    def dyn_values(self):
        """DYN_OBS for every car: the dynamic car's own state; the point car's from its curvature."""
        if self.kind == "dynamic":
            yaw, ay, ax = self.ds.r, self.ds.ay_prev, self.ds.ax_prev
        else:
            yaw = self.v * self.kcar
            last = getattr(self, "last", None)
            ay = last[0] if last is not None else self.v * yaw
            ax = last[1] if last is not None else torch.zeros_like(yaw)
        if self.noise:
            r = torch.randn(3, self.N, device=self.dev, generator=self.gen)
            yaw, ay, ax = yaw + r[0] * DYN_NOISE[0], ay + r[1] * DYN_NOISE[1], ax + r[2] * DYN_NOISE[2]
        return dyn_raw(yaw, ay, ax, self.steer, self.v, xp=torch)

    def edge_cost(self, wl, wr):
        """EDGE_PENALTY x how far into the last EDGE_SOFT_M before an edge the centre is (0..1)."""
        room = torch.minimum(wl - self.n_, wr + self.n_)
        return EDGE_PENALTY * ((EDGE_SOFT_M - room) / EDGE_SOFT_M).clamp(0, 1)

    def ideal_cost(self, s0):
        """reward "ideal": what the sim's ideal lap gains in a step from where each car was, so
        a step scores its progress relative to that lap (lifting on a straight then costs)."""
        if self.vref is None:
            return 0.0
        i = torch.round(torch.remainder(s0, self.L)).long() % len(self.vref)
        return REWARD_PER_M * self.vref[i] * DT

    def curv_at_nearest(self, s):
        # data.RefLine.curv_at rounds to the nearest metre
        i = torch.round(torch.remainder(s, self.L)).long() % len(self.curv)
        return self.curv[i]

    def reset(self, mask=None, state=None):
        """Reset cars in `mask` (all if None) to random points of the driver's laps,
        or to `state` = (station, offset, heading, speed, steer)."""
        idx = torch.arange(self.N, device=self.dev) if mask is None else mask.nonzero().squeeze(1)
        if len(idx) == 0:
            return
        if state is None and self.focus is not None:
            # Part of the cars start where recent stints went off ahead (rl.py --focus-offs).
            pick = torch.multinomial(self.focus, len(idx), replacement=True, generator=self.gen)
            st = self.starts[pick]
        elif state is None:
            pick = torch.randint(0, len(self.starts), (len(idx),), device=self.dev, generator=self.gen)
            st = self.starts[pick]
        else:
            st = torch.as_tensor(state, dtype=torch.float32, device=self.dev).expand(len(idx), 5)
        self.s[idx], self.n_[idx], self.psi[idx], self.v[idx], self.steer[idx] = st[:, 0], st[:, 1], st[:, 2], st[:, 3], st[:, 4]
        self.kcar[idx] = self.curv_at(self.s[idx])
        self.steps[idx] = 0
        if self.car is not None:
            self.rgrip[idx], self.rgain[idx] = float(self.car.get("grip", 1.0)), float(self.car.get("gain", 1.0))
            self.rlag[idx] = int(self.car.get("lag", 0))
        elif self.rand:
            u = torch.rand(3, len(idx), device=self.dev, generator=self.gen)
            k = self.rand_k
            self.rgrip[idx] = 1 + k * GRIP_RAND * (2 * u[0] - 1)
            self.rgain[idx] = 1 + k * GAIN_RAND * (2 * u[1] - 1)
            nl = int(round(k * LAG_MAX))
            self.rlag[idx] = (u[2] * (nl + 1)).long().clamp(max=nl)
        self.fresh[idx] = True
        if self.kind == "dynamic":
            self.ds.reset(idx, self.kcar[idx], self.v[idx], self.psi[idx], self.steer[idx], self.tr.dyn)
        o = self.obs()[idx]
        self.hist[idx] = o[:, None, :].expand(-1, SEQ, -1)

    def step(self, act):
        """act: (N, 3) raw policy outputs (steer z-score, gas logit, brake logit).
        Returns reward, done (off/spin), truncated, info."""
        # Input lag: the car gets the action of `rlag` steps ago.
        f = self.fresh[:, None, None]
        self.abuf = torch.where(f, act[:, None, :].expand_as(self.abuf), torch.roll(self.abuf, 1, dims=1))
        self.abuf[:, 0] = act
        self.fresh[:] = False
        act = self.abuf[torch.arange(self.N, device=self.dev), self.rlag + self.delay]
        target = act[:, 0] * self.steer_sd + self.steer_mu
        lim = self.rate * DT
        self.steer = (self.steer + (target - self.steer).clamp(-lim, lim)).clamp(-self.lock, self.lock)
        gas, brake = pedals(torch.sigmoid(act[:, 1]), torch.sigmoid(act[:, 2]), self.gas_floor)
        if self.vcap is not None and self.cap_scale is not None:
            # Speed curriculum: a governor cuts the gas above cap_scale x simlap's speed here.
            i = torch.round(torch.remainder(self.s, self.L)).long() % len(self.vcap)
            gas = torch.where(self.v > self.vcap[i] * self.cap_scale, torch.zeros_like(gas), gas)
        s0 = self.s.clone()
        h = DT / SUBSTEPS
        over = torch.zeros(self.N, device=self.dev)
        use = torch.zeros(self.N, device=self.dev)
        p = self.p_exp
        if self.kind == "dynamic":
            r, done, trunc, info = _dyn_step(self)(self, s0, gas, brake)
            return r - self.ideal_cost(s0), done, trunc, info
        for _ in range(SUBSTEPS):
            v = self.v.clamp(min=0.5)
            kc = self.gain * self.rgain * (self.steer - self.bias) / (1 + self.u * v * v)
            self.kcar = self.kcar + (kc - self.kcar) * min(h / self.tau, 1.0)
            lat_env = self._table(self.lat, v).clamp(min=0.1)
            fi = torch.round(torch.remainder(self.s, self.L)).long() % len(self.floor_ay)
            lat = torch.maximum(lat_env, torch.where(v <= self.floor_v[fi] * FLOOR_V, self.floor_ay[fi], torch.zeros_like(v))) * self.rgrip
            A = torch.where(v >= self.vmax, torch.zeros_like(v), self._table(self.acc, v))
            B = self._table(self.brk, v).clamp(min=0.1) * self.rgrip
            # Lateral demand past the limit saturates (the front washes out and the
            # car runs wide), so over-steering does not take the brakes away too.
            ay_raw = v * v * self.kcar
            excess = (ay_raw.abs() / lat - 1).clamp(min=0)
            ay_d = ay_raw.clamp(-lat, lat)
            ax_d = gas * A - (1 - gas) * self.coast - brake * B
            ax_d = torch.minimum(torch.maximum(ax_d, -B), A)
            limx = torch.where(ax_d >= 0, A.clamp(min=1e-3), B)
            rl, rx = ay_d.abs() / lat, ax_d.abs() / limx
            d = rl.pow(p) + rx.pow(p)
            # Past the limit the tyre gives less than its peak: the demand is
            # scaled back to the ellipse, then down by SLIDE_LOSS per 100 % asked
            # for beyond it (at most SLIDE_FLOOR). Riding past the limit costs time.
            over_by = (d.pow(1.0 / p) - 1).clamp(min=0) + excess
            f = torch.where(d > 1, d.pow(-1.0 / p), torch.ones_like(d)) * (1 - SLIDE_LOSS * over_by).clamp(min=SLIDE_FLOOR)
            ay, ax = ay_d * f, ax_d * f
            self.last = (ay, ax, lat, torch.where(ax >= 0, A, B), lat_env * self.rgrip)
            over += ((d > 1.0 + 1e-4) | (excess > 1e-4)).float() / SUBSTEPS
            use = torch.maximum(use, (rl * f).pow(p) + (rx * f).pow(p))
            kact = ay / (v * v)
            kr = self.curv_at(self.s)
            sdot = v * torch.cos(self.psi) / (1 - self.n_ * kr).clamp(min=0.2)
            self.s = self.s + sdot * h
            self.n_ = self.n_ + v * torch.sin(self.psi) * h
            self.psi = self.psi + (kact * v - kr * sdot) * h
            self.v = (self.v + (ax - self.slope_acc()) * h).clamp(min=0.5)
        wl, wr = self.width_at(self.s)
        off = (self.n_ > wl + OFF_M) | (self.n_ < -(wr + OFF_M))
        spin = self.psi.abs() > SPIN_RAD
        done = off | spin
        ds = self.s - s0
        reward = ds * REWARD_PER_M - done.float() * self.off_penalty - self.edge_cost(wl, wr) - self.ideal_cost(s0)
        self.steps += 1
        trunc = (self.steps >= self.max_steps) & ~done
        self.hist = torch.roll(self.hist, -1, dims=1)
        self.hist[:, -1] = self.obs()
        info = dict(gas=gas, brake=brake, steer=self.steer.clone(), over=over, use=use, off=off, spin=spin, ds=ds)
        return reward, done, trunc, info

    def slope_acc(self):
        """Gravity along the path at each car (m/s^2, + = slows it: uphill)."""
        if self.grade is None:
            return 0.0
        return G_ACC * self.grade[torch.round(torch.remainder(self.s, self.L)).long() % len(self.grade)]

    def _step_dynamic(self, s0, gas, brake):
        from .dynamics import SUBSTEPS as DSUB, slip_angle, substep

        h = DT / DSUB
        over = torch.zeros(self.N, device=self.dev)
        use = torch.zeros(self.N, device=self.dev)
        rand = dict(grip=self.rgrip, gain=self.rgain)
        for _ in range(DSUB):
            ay, ax, lat, lng, lat_env, ov, us = substep(self, self.tr.dyn, self.ds, self.steer, gas, brake, h, rand)
            over += ov / DSUB
            use = torch.maximum(use, us)
        self.last = (ay, ax, lat, lng, lat_env)
        wl, wr = self.width_at(self.s)
        off = (self.n_ > wl + OFF_M) | (self.n_ < -(wr + OFF_M))
        beta = slip_angle(self.ds)
        spin = (self.ds.psib.abs() > SPIN_RAD) | (beta.abs() > SPIN_BETA) | ~torch.isfinite(self.s)
        done = off | spin
        self.s = torch.nan_to_num(self.s)
        ds = self.s - s0
        reward = ds * REWARD_PER_M - done.float() * self.off_penalty - self.edge_cost(wl, wr)
        self.steps += 1
        trunc = (self.steps >= self.max_steps) & ~done
        self.hist = torch.roll(self.hist, -1, dims=1)
        self.hist[:, -1] = self.obs()
        info = dict(gas=gas, brake=brake, steer=self.steer.clone(), over=over, use=use, off=off, spin=spin, ds=ds,
                    gear=self.ds.gear.clone(), beta=beta, yaw=self.ds.r.clone())
        return reward, done, trunc, info


_DYN_COMPILED = None


def _dyn_step(env: LapEnv):
    """LapEnv._step_dynamic, compiled with torch.compile on a GPU (#405). Eager it is ~2,300
    tiny kernels per step, launched one by one from Python: the 3070 Ti sat 80 % idle and a step
    cost ~15 ms whatever the number of cars. Compiled it is ~0.65 ms (same rewards and offs over
    300 steps). One compiled function for every LapEnv: Dynamo guards on what the step reads,
    so a new env of the same track and size reuses it; LAPTRACE_COMPILE=0 turns it off."""
    global _DYN_COMPILED
    if torch.device(env.dev).type != "cuda" or os.environ.get("LAPTRACE_COMPILE", "1") == "0":
        return LapEnv._step_dynamic
    if _DYN_COMPILED is None:
        import torch._dynamo as dynamo

        os.environ.setdefault("TRITON_DEFAULT_FP_FUSION", "1")  # Triton 3.9's default, stated (silences its warning)

        dynamo.config.cache_size_limit = max(dynamo.config.cache_size_limit, 64)
        _DYN_COMPILED = torch.compile(LapEnv._step_dynamic)
    return _DYN_COMPILED


def drive_lap(track: Track, norm: dict, policy, device, start=None, max_factor=2.0, bind=None, distance=None, kind=None, car=None, seed=0):
    """One deterministic lap from the driver's best lap's first state (or `start`):
    returns the trajectory per step and the lap time (None if the car left the track).
    `car` = dict(grip, gain, lag, noise) drives one randomised car instead of the nominal one."""
    return drive_laps(track, norm, policy, device, [car or {}], start, max_factor, bind, distance, kind, seed)[0]


ROW_KEYS = ("station", "s", "offset", "psi", "v", "steer", "gas", "brake", "over", "use", "ay", "ax", "lat", "long", "lat_env", "gear", "beta", "yaw")


def drive_laps(track: Track, norm: dict, policy, device, cars: list[dict], start=None, max_factor=2.0, bind=None, distance=None, kind=None, seed=0):
    """drive_lap for several cars at once (one batch: the nominal car is {}), each
    car's (trajectory, lap time). Cars that finish or go off stop being recorded."""
    N = len(cars)
    env = LapEnv(track, norm, N, device, max_steps=10**9, kind=kind, seed=seed)
    if bind is not None:
        bind(env)
    best = track.laps[track.best_k]
    if start is None:
        start = track.eval_start()
    env.reset(state=start)
    T = lambda vals: torch.as_tensor(vals, device=device)
    env.rgrip = T([float(c.get("grip", 1.0)) for c in cars]).float()
    env.rgain = T([float(c.get("gain", 1.0)) for c in cars]).float()
    env.rlag = T([int(c.get("lag", 0)) for c in cars]).long()
    noise = T([1.0 if c.get("noise") else 0.0 for c in cars]).float()
    env.noise = bool(noise.any())
    if env.noise:  # per-car noise: scale the shared draw
        base_obs = env.obs

        def obs_masked():
            clean = env.noise
            env.noise = False
            x0 = base_obs()
            env.noise = clean
            x1 = base_obs()
            return x0 + (x1 - x0) * noise[:, None]

        env.obs = obs_masked
        env.hist[:] = env.obs()[:, None, :].expand(-1, SEQ, -1)
    s_start = env.s.clone()
    distance = track.length if distance is None else distance
    limit = int(max_factor * best["meta"]["lap_ms"] / 1000 * RATE_HZ * distance / track.length) + 30
    rows, end_k = [], torch.full((N,), -1, dtype=torch.long, device=device)
    lap_t = torch.full((N,), float("nan"), device=device)
    offk = torch.zeros(N, dtype=torch.bool, device=device)
    zero = torch.zeros(N, device=device)
    with torch.no_grad():
        for k in range(limit):
            act = policy(env.hist)
            prev = env.s.clone()
            _, done, _, info = env.step(act)
            live = end_k < 0
            rows.append(torch.stack([env.s - s_start, env.s, env.n_, env.psi, env.v, info["steer"], info["gas"], info["brake"], info["over"], info["use"],
                                     env.last[0], env.last[1], env.last[2], env.last[3], env.last[4],
                                     info.get("gear", zero), info.get("beta", zero), info.get("yaw", zero)], dim=1))
            fin = live & (env.s - s_start >= distance)
            frac = (s_start + distance - prev) / (env.s - prev).clamp(min=1e-6)
            lap_t = torch.where(fin, k * DT + frac * DT, lap_t)
            off = live & ~fin & done
            offk |= off
            end_k = torch.where(fin | off, torch.full_like(end_k, k), end_k)
            if k % 15 == 14 and bool((end_k >= 0).all()):
                break
    R = torch.stack(rows, dim=1).cpu().numpy()  # (N, steps, keys)
    end_k, lap_t, offk = end_k.cpu().numpy(), lap_t.cpu().numpy(), offk.cpu().numpy()
    out = []
    for i in range(N):
        n = int(end_k[i]) + 1 if end_k[i] >= 0 else R.shape[1]
        traj = {key: R[i, :n, j].astype(np.float64) for j, key in enumerate(ROW_KEYS)}
        if env.kind != "dynamic":
            for key in ("gear", "beta", "yaw"):
                traj.pop(key)
        traj["t"] = (np.arange(n) + 1) * DT
        traj["off"] = bool(offk[i])
        out.append((traj, None if np.isnan(lap_t[i]) else float(lap_t[i])))
    return out


def simlap_speed(track: Track) -> np.ndarray:
    """simlap's speed at each metre of the reference line (m/s)."""
    x, z = track.p[:, 0], track.p[:, 1]
    line = simlap.prepare_line(x, z)
    sim = simlap.simulate(line, track.env, None)
    st = np.arange(len(sim.v)) * float(line.step) * track.length / (len(sim.v) * float(line.step))
    return np.interp(np.arange(track.n), st, sim.v, period=track.length)


class TrackingDriver:
    """A hand-written driver, no learning: steers onto the reference line
    (curvature ahead plus offset and heading feedback, through the inverse of
    the fitted steering map) and chases simlap's own speed profile *on that
    line* with the pedals. It checks the environment against simlap: on the
    same line, with the same envelope, it should lap close to simlap's time."""

    def __init__(self, track: Track, norm: dict, device, look_s=0.8, speed_scale=1.0, brake_look_s=0.25):
        self.tr, self.dev = track, device
        x, z = track.p[:, 0], track.p[:, 1]
        line = simlap.prepare_line(x, z)
        self.sim = simlap.simulate(line, track.env, None)
        # simlap's speed per point of its own resampled line, put on the reference line's metres.
        st = np.arange(len(self.sim.v)) * float(line.step) * track.length / (len(self.sim.v) * float(line.step))
        self.v_ref = np.interp(np.arange(track.n), st, self.sim.v, period=track.length)
        self.v_ref = self.v_ref * speed_scale
        self.norm, self.look_s, self.bl = norm, look_s, brake_look_s
        self.yaw_damp = 1.0
        self.margin = 0.97  # dynamic car: share of the ellipse's room the pedals use
        self.kc = 0.5  # dynamic car: how much of the front axle's actual travel angle the steering follows (1 = all: catches slides)
        f = track.fit
        self.f = f
        self.T = lambda a: torch.as_tensor(a, dtype=torch.float32, device=device)
        self.vr, self.cv = self.T(self.v_ref), self.T(track.curv)
        self.env = None

    def bind(self, env: LapEnv):
        self.env = env
        return self

    def _pedals_dynamic(self, e, v, beta):
        """The longitudinal acceleration the profile asks for (its slope ahead plus a speed error
        term) turned into pedals through the car's own limits; off the brakes while it slides."""
        from .dynamics import smooth_table

        P = self.tr.dyn
        d = (v * self.bl).clamp(min=3.0)
        L = len(self.vr)
        i0 = torch.round(torch.remainder(e.s + v * 0.05, e.L)).long() % L
        i1 = torch.round(torch.remainder(e.s + v * 0.05 + d, e.L)).long() % L
        ff = (self.vr[i1] ** 2 - self.vr[i0] ** 2) / (2 * d)
        ax = ff + 2.0 * (self.vr[i0] - e.v)
        A = smooth_table(e, e.acc, v).clamp(min=0.1)
        B = smooth_table(e, e.brk, v).clamp(min=0.1) * e.rgrip
        coast = P.coast0 + P.coast2 * v * v
        # What the friction ellipse leaves after the cornering the car is doing (simlap's own rule).
        lat = smooth_table(e, e.lat, v) * e.rgrip
        room = (1 - (e.last[0].abs() / lat).clamp(max=1).pow(e.p_exp)).clamp(min=0).pow(1 / e.p_exp) * self.margin if hasattr(e, "last") else 1.0
        ax = torch.minimum(torch.maximum(ax, -B * room), A * room)
        gas = ((ax + coast) / (A + coast)).clamp(0.01, 0.99)
        brake = ((-ax - coast) / B).clamp(0.01, 0.99)
        # Sliding: off the brakes, and the gas at least where it cancels the engine braking at the rear.
        slide = ((beta.abs() - 0.06) * 10).clamp(0, 1)
        from .dynamics import ENGINE_BRAKE

        neutral = (coast * ENGINE_BRAKE / (A + coast)).clamp(0.01, 0.99)
        gas = gas + (neutral - gas) * slide
        brake = (brake * (1 - slide)).clamp(min=0.01)
        return gas, brake

    def __call__(self, hist):
        e, f = self.env, self.f
        v = e.v.clamp(min=1.0)
        # Pure pursuit on the line: aim to be back on it ld metres ahead.
        ld = (v * self.look_s).clamp(min=12.0)
        beta = torch.zeros_like(v)
        if e.kind == "dynamic":
            # Steer the front axle's slip angle: the slip that gives the front its share of the
            # lateral acceleration the path asks for, plus the angle the front axle is already
            # moving at -- so a sliding rear is caught by the same law (the wheels point where
            # the front is going), not by a steady-state map.
            from .dynamics import G_ACC, slip_angle, smooth_table

            P = self.tr.dyn
            ds = e.ds
            lead = 0.1 + P.delay * DT + P.tau_s
            kdes = e.curv_at(e.s + v * lead) - 2.0 * (e.n_ + ld * torch.sin(e.psi)) / (ld * ld)
            kdes = kdes - self.yaw_damp * (ds.r / v - kdes)  # yaw-rate damping: the body lags the wheel
            lat = smooth_table(e, e.lat, v) * e.rgrip
            ay = (v * v * kdes).clamp(-lat, lat)
            front_ss = P.L * kdes - ay / (P.cr * G_ACC)  # the front axle's travel angle in that steady corner
            front = torch.atan2(ds.vy + P.a * ds.r, ds.vx.clamp(min=3.0))
            delta = ay / (P.cf * G_ACC) + front_ss + self.kc * (front - front_ss)
            steer = delta * (1 + P.gu * v * v) / (P.G * e.rgain) + P.bias
            beta = slip_angle(ds)
        else:
            kdes = e.curv_at(e.s + v * f.tau) - 2.0 * (e.n_ + ld * torch.sin(e.psi)) / (ld * ld)
            steer = kdes * (1 + f.u * v * v) / f.gain + f.bias
        if e.kind == "dynamic":
            gas, brake = self._pedals_dynamic(e, v, beta)
        else:
            i = torch.round(torch.remainder(e.s + v * self.bl, e.L)).long() % len(self.vr)
            dv = self.vr[i] - e.v
            gas = (0.5 + dv * 0.5).clamp(0.02, 0.98)
            brake = (-dv * 0.3).clamp(0.02, 0.98)
            gas = torch.where(dv < -0.3, torch.full_like(gas, 0.02), gas)
        logit = lambda p: torch.log(p / (1 - p))
        return torch.stack([(steer - self.norm["steer_mu"]) / self.norm["steer_sd"], logit(gas), logit(brake)], dim=1)
