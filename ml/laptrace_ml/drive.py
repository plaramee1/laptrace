"""Drive the real car with a trained RL policy (#98 phase 2).

Reads the live telemetry the laptrace server already streams (`/ws/live`, the
same snapshot as `GET /api/live`, 30 times a second; read only), puts the car
on the policy's reference line exactly as the dataset builder does (data.py:
speed, offset from the line, heading against it, the line's curvature over the
next 200 m), runs the phase-3 policy (`<combo>.rl.pt`) and writes steer,
throttle and brake to a uinput virtual gamepad, "laptrace RL driver", which
has to be bound in the game's controls (docs/ml-driver-live.md).

It only drives when BOTH are true: it was started with `--arm`, and the switch
on the web page (RL driver, `/api/mldrive`) is armed. It disarms — zero
throttle, full brake for a second, then every axis at rest — and exits on the
first of:

  * once driving, any real wheel or pedal input (a button, or an axis of a
    /dev/input/by-id/*-event-joystick moved more than --touch-pct of its range
    from where it was: the EVO auto-start's rule, evoinput.rs)
  * telemetry older than 200 ms, or the game paused or in a replay
  * the car off the track (centre more than 0.75 m past an edge, as in
    training, or all four wheels out), or more than 25 m from the line
  * a spin (heading more than 1 rad off the line), a yaw rate above 2.5 rad/s,
    or a speed jump above 60 m/s^2 between two frames (a crash)
  * the game window losing focus (the server watches KWin), Stop on the page,
    the switch's own time running out, or the server not answering
  * --max-s seconds of driving, Ctrl-C or SIGTERM

Once the switch is armed it WAITS (up to --wait-s, default --max-s) until it
may take over: the car out of the pit lane, on the racing line, at 40 km/h or
more, live telemetry, and hands off the wheel and pedals. It prints and reports
"waiting: <why>" meanwhile, so the web page can show it.

Subcommands:
  live     the real thing (dry run without --arm: no device, prints what it would send)
  replay   a recorded lap from a DB copy played as live telemetry into a fake gamepad
  bind     move one axis at a time, for binding it in the game (--axis: one axis, no prompts)
  calibrate  with the car stopped in the pits: sweep each axis, fit how the game answers (calib.py)
  pad      hold the gamepad (start before the game); drives and binds send to it
  device   create the gamepad, print it, destroy it (no game involved)
"""

from __future__ import annotations

import argparse
import json
import math
import os
import signal
import sqlite3
import sys
import threading
import time
import urllib.request
from collections import deque
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Iterator, Optional

import numpy as np

from . import realdriver  # real-car driving off unless LAPTRACE_REAL_DRIVER=1 (#259)
from . import respond as RS  # is the pad reaching the game (#220)
from . import ac_start  # AC: launch from the Hotlap spot (#281)
from .data import COL, G_ACC, N_AHEAD, RATE_HZ, STEP_AHEAD_M, combo_id, decode_samples, dyn_raw, has_dyn, is_v2, pedals, resample_closed, v2_extra

DEVICE_NAME = "laptrace RL driver"
SEQ = 30
STALE_MS = 200.0
OFF_M = 0.75
LINE_LOST_M = 25.0
SPIN_RAD = 1.0
YAW_MAX = 2.5
SPEED_JUMP = 60.0  # m/s^2 between two frames
ARM_STALE_S = 1.0
# KWin can take a few seconds to answer the focus probe (AC loading, a mode
# switch), and the journal the answer is read from stalled for 12 s once (#392):
# a gap is not a lost focus. A real switch away is seen at once.
FOCUS_UNKNOWN_S = 30.0
HEARTBEAT_S = 0.2
HANDS_OFF_S = 0.5  # no wheel or pedal input for this long before taking over
RELEASE_BRAKE_S = 1.0
WAIT_ARM_S = 120.0
DEFAULT_MAX_S = 120.0
TOUCH_PCT = 4.0
AXIS_MAX = 32767
DEFAULT_MODELS = Path.home() / "laptrace-ml" / "models"


# ---------------------------------------------------------------- the line


class Line:
    """The policy's reference line (the dataset's ref_p, 1 m apart) with its edges."""

    def __init__(self, p: np.ndarray, curv: np.ndarray, wl: np.ndarray | None = None, wr: np.ndarray | None = None):
        self.p = np.asarray(p, dtype=np.float64)
        self.curv = np.asarray(curv, dtype=np.float64)
        self.n = len(self.p)
        self.length = float(self.n)
        t = np.roll(self.p, -1, axis=0) - np.roll(self.p, 1, axis=0)
        t /= np.linalg.norm(t, axis=1, keepdims=True)
        self.t = t
        # AC's world is left-handed: driver's left of forward (fx, fz) is (fz, -fx).
        self.left = np.stack([t[:, 1], -t[:, 0]], axis=1)
        self.wl = np.full(self.n, 5.0) if wl is None else np.asarray(wl, float)
        self.wr = np.full(self.n, 5.0) if wr is None else np.asarray(wr, float)

    @classmethod
    def from_data(cls, data: Path, combo: str) -> "Line":
        """As env.Track: the line from <combo>.npz, its widths from <combo>.edges.json."""
        z = np.load(data / f"{combo}.npz")
        line = cls(z["ref_p"], z["ref_curv"])
        ep = data / f"{combo}.edges.json"
        if ep.exists():
            e = json.loads(ep.read_text())
            c, L, R = (np.array(e[k], float) for k in ("center", "left", "right"))
            idx = np.empty(line.n, int)
            for a in range(0, line.n, 512):
                d2 = ((line.p[a : a + 512, None, :] - c[None, :, :]) ** 2).sum(-1)
                idx[a : a + 512] = d2.argmin(1)
            line.wl = np.maximum(((L[idx] - line.p) * line.left).sum(1), 0.5)
            line.wr = np.maximum(((line.p - R[idx]) * line.left).sum(1), 0.5)
        return line

    def project(self, xz: np.ndarray, guess: int | None = None) -> tuple[int, float]:
        """Nearest line point (index, distance): around `guess` when it is close, else the whole line."""
        if guess is not None:
            idx = (guess + np.arange(-40, 41)) % self.n
            d2 = ((self.p[idx] - xz) ** 2).sum(1)
            j = int(d2.argmin())
            if 0 < j < len(idx) - 1 and d2[j] < LINE_LOST_M**2:
                return int(idx[j]), float(math.sqrt(d2[j]))
        d2 = ((self.p - xz) ** 2).sum(1)
        i = int(d2.argmin())
        return i, float(math.sqrt(d2[i]))

    def curv_near(self, s: np.ndarray) -> np.ndarray:
        return self.curv[np.round(np.mod(s, self.length)).astype(np.int64) % self.n]

    def width_near(self, s: np.ndarray) -> tuple[np.ndarray, np.ndarray]:
        i = np.round(np.mod(s, self.length)).astype(np.int64) % self.n
        return self.wl[i], self.wr[i]

    def curv_ahead(self, station: float) -> np.ndarray:
        # data.RefLine.curv_at: the nearest metre.
        s = station + np.arange(N_AHEAD) * STEP_AHEAD_M
        return self.curv[np.round(np.mod(s, self.length)).astype(np.int64) % self.n]


@dataclass
class Obs:
    raw: np.ndarray  # speed, offset, heading error, curvature ahead (data.lap_features order)
    station: float
    offset: float
    head_err: float
    line_dist: float
    width_left: float
    width_right: float
    dyn: tuple | None = None  # (yaw rate, ay, ax) from the frame, for models with DYN_OBS (#377)


class Observer:
    """Live positions -> the policy's inputs, one frame at a time."""

    def __init__(self, line: Line):
        self.line = line
        self.idx: int | None = None
        self.pos: deque = deque(maxlen=3)
        self.head_err = 0.0

    def update(self, x: float, z: float, speed_ms: float, dyn: tuple | None = None) -> Obs:
        L = self.line
        xz = np.array([x, z])
        i, dist = L.project(xz, self.idx)
        self.idx = i
        rel = xz - L.p[i]
        offset = float(rel @ L.left[i])
        station = i + float(rel @ L.t[i])
        # Direction of travel from the path, as data.py (no yaw in the samples):
        # over the last two frames, once the car has moved.
        self.pos.append(xz)
        if speed_ms <= 3:
            self.head_err = 0.0
        elif len(self.pos) >= 2:
            d = self.pos[-1] - self.pos[0]
            if np.hypot(*d) > 0.05:
                f = d / np.hypot(*d)
                self.head_err = float(math.atan2(f @ L.left[i], f @ L.t[i]))
        raw = np.concatenate([[speed_ms, offset, self.head_err], L.curv_ahead(station)])
        return Obs(raw, station, offset, self.head_err, dist, float(L.wl[i]), float(L.wr[i]), dyn)


# ---------------------------------------------------------------- the policy


class Mix:
    """Several policies, each driving the stretches of track it drives best (#384).

    Every member sees the same 30-frame history, so all of them are ready at any point and
    switching costs nothing; across `blend_m` around a section's ends the raw outputs (steer
    z-score, gas and brake logits) are blended linearly so the steering does not jump.
    Members must share the base's input normalisation (the same lineage's data). Outside
    every section, and when the station is unknown (`at` None), the base drives alone."""

    def __init__(self, base: Callable[[np.ndarray], np.ndarray], members: list, length: float, blend_m: float = 20.0):
        self.base = base
        self.members = [(fn, [(float(a), float(b)) for a, b in secs]) for fn, secs in members]
        self.length = float(length)
        self.blend = max(float(blend_m), 1e-6)
        self.at: float | None = None

    def weight(self, secs: list, s: float) -> float:
        """How much a member with sections `secs` drives at station s: 1 inside, 0 outside,
        a linear ramp across blend_m centred on each end. A section may cross the line (b > length)."""
        h = self.blend / 2.0
        w = 0.0
        for a, b in secs:
            for x in (s, s + self.length, s - self.length):
                w = max(w, min(1.0, (x - a + h) / self.blend, (b + h - x) / self.blend))
        return max(0.0, w)

    def weights(self, s: float) -> list[float]:
        """Each member's share at s; overlapping members split it, the base takes the rest."""
        ws = [self.weight(secs, s) for _, secs in self.members]
        tot = sum(ws)
        if tot > 1.0:
            ws = [w / tot for w in ws]
        return ws

    def __call__(self, hist: np.ndarray) -> np.ndarray:
        if self.at is None:
            return np.asarray(self.base(hist), dtype=np.float64)
        ws = self.weights(self.at)
        rest = 1.0 - sum(ws)
        out = np.zeros(3) if rest <= 0 else rest * np.asarray(self.base(hist), dtype=np.float64)
        for (fn, _), w in zip(self.members, ws):
            if w > 0:
                out = out + w * np.asarray(fn(hist), dtype=np.float64)
        return out


class Policy:
    """Raw policy outputs -> the game's steer, throttle, brake, as env.LapEnv.step reads them."""

    def __init__(self, act_raw: Callable[[np.ndarray], np.ndarray], norm: dict, combo: str, line: Line,
                 steer_rate: float | None = None, steer_lock: float = 1.0, top_speed_ms: float | None = None):
        self.act_raw = act_raw
        self.mu = np.asarray(norm["mu"], dtype=np.float64)
        self.sd = np.asarray(norm["sd"], dtype=np.float64)
        self.dyn = has_dyn(norm)
        self.v2 = is_v2(norm)  # a generic.py model: the road's width and the far curvature too
        self.steer_mu, self.steer_sd = float(norm["steer_mu"]), float(norm["steer_sd"])
        self.gas_floor = norm.get("gas_floor")  # data.train_settings: as the sim drove it
        self.combo = combo
        self.line = line
        self.steer_rate = steer_rate
        self.steer_lock = min(float(steer_lock), 1.0)
        self.top_speed_ms = top_speed_ms
        self.hist: deque = deque(maxlen=SEQ)
        self.steer = 0.0
        self.explore = None  # explore.Explore: the night loop's per-episode variation (#357)

    def reset(self, steer: float = 0.0):
        self.hist.clear()
        self.steer = steer

    def step(self, raw: np.ndarray, dt: float = 1.0 / RATE_HZ, dyn: tuple | None = None,
             station: float | None = None) -> tuple[float, float, float]:
        if isinstance(self.act_raw, Mix):
            self.act_raw.at = station  # None: the base model alone
        if self.v2:
            if station is None:
                raise ValueError("a v2 model needs the station")
            raw = np.concatenate([raw, v2_extra(self.line.curv_near, self.line.width_near, np.array([float(station)]))[0]])
        if self.dyn:
            # env.LapEnv.obs: the base inputs, then DYN_OBS with the steering applied so far.
            if dyn is None:
                raise ValueError("this model reads yaw rate and acceleration: pass dyn=(yaw, ay, ax)")
            raw = np.concatenate([raw, dyn_raw(*dyn, self.steer, float(raw[0]))])
        x = (raw - self.mu) / self.sd
        if not self.hist:
            for _ in range(SEQ - 1):  # start as env.reset: the first observation repeated
                self.hist.append(x)
        self.hist.append(x)
        a = np.asarray(self.act_raw(np.stack(self.hist)), dtype=np.float64)
        if self.explore is not None:
            a = self.explore.perturb(a, dt, self.steer_sd)
        target = a[0] * self.steer_sd + self.steer_mu
        if self.steer_rate:
            lim = self.steer_rate * dt
            target = self.steer + float(np.clip(target - self.steer, -lim, lim))
        self.steer = float(np.clip(target, -self.steer_lock, self.steer_lock))
        sig = lambda v: 1.0 / (1.0 + math.exp(-float(np.clip(v, -30, 30))))
        return (self.steer, *pedals(sig(a[1]), sig(a[2]), self.gas_floor))


def find_model(models: Path, combo: str) -> Path:
    """The newest <combo>.rl.pt of a finished run (models.py, #220)."""
    from .models import select_model

    return select_model(models, combo).path


def find_data(model: Path, combo: str, models: Path) -> Path:
    """The dataset directory nearest to the model: the first parent with a <combo>.npz below it."""
    for parent in [model.parent, *model.parents]:
        hits = sorted(parent.rglob(f"{combo}.npz"), key=lambda p: p.stat().st_mtime)
        if hits:
            return hits[-1].parent
        if parent == models or parent == parent.parent:
            break
    raise SystemExit(f"no {combo}.npz near {model}: pass --data")


def steer_fit(model: Path, combo: str, hops: int = 64) -> dict:
    """The steering rate and lock the policy trained under: `fit` in its .rl.json, or else in
    the nearest ancestor's (`parent`). Fine-tuned and night models were written without it
    until #371, so the game drove them with no rate limit and no lock while the sim always
    had both: the steering weaved at 2 Hz on the straights and threw the car off."""
    seen = set()
    m = Path(model)
    for _ in range(hops):
        rj = m.with_name(f"{combo}.rl.json")
        if str(rj) in seen or not rj.exists():
            break
        seen.add(str(rj))
        j = json.loads(rj.read_text())
        if (j.get("fit") or {}).get("steer_rate"):
            return j["fit"]
        if not j.get("parent"):
            break
        m = Path(j["parent"])
    print(f"drive: no steering fit for {model} or its parents: steering not rate-limited", file=sys.stderr)
    return {}


def load_policy(model: Path, data: Path, combo: str) -> Policy:
    import torch

    from .rl import Actor
    from .train import GRU

    torch.set_num_threads(1)

    def load_actor(path: Path) -> tuple[Callable[[np.ndarray], np.ndarray], dict]:
        ck = torch.load(path, map_location="cpu", weights_only=False)
        actor = Actor(GRU(ck["d_in"]))
        actor.load_state_dict(ck["actor"])
        actor.eval()

        def act_raw(hist: np.ndarray) -> np.ndarray:
            with torch.no_grad():
                return actor(torch.as_tensor(hist[None], dtype=torch.float32))[0].numpy()

        return act_raw, ck

    act_raw, ck = load_actor(model)
    line = Line.from_data(data, combo)
    mix_file = Path(model).with_name(f"{combo}.mix.json")
    if mix_file.exists():
        spec = json.loads(mix_file.read_text())
        members = []
        for m in spec["members"]:
            fn, mck = load_actor(Path(m["model"]))
            if mck["d_in"] != ck["d_in"] or not all(np.allclose(np.asarray(mck["norm"][k]), np.asarray(ck["norm"][k])) for k in ("mu", "sd", "steer_mu", "steer_sd")):
                raise SystemExit(f"{mix_file}: {m['model']} reads its inputs differently from the base: it cannot share a mix")
            members.append((fn, m["sections"]))
        act_raw = Mix(act_raw, members, line.length, spec.get("blend_m", 20.0))

    fit = ck["fit"] if ck.get("generic") and ck.get("fit") else steer_fit(model, combo)  # generic.py keeps its own
    rate, lock = fit.get("steer_rate"), fit.get("steer_lock", 1.0)
    info = json.loads((data / f"{combo}.json").read_text())
    z = np.load(data / f"{combo}.npz")
    if not info["laps"]:  # a track with only its line (generic.py line-data): no laps of the driver to read
        return Policy(act_raw, ck["norm"], combo, line, steer_rate=rate, steer_lock=lock, top_speed_ms=None)
    targets = [z[f"lap{m['k']}_target"][:, 0] for m in info["laps"] if f"lap{m['k']}_target" in z.files]
    if targets:
        # The lock rule of today, not the one the model was saved under (#375): models
        # saved with the old, tighter lock would otherwise keep it in the game.
        from .env import steer_lock

        lock = steer_lock(targets)
    top = max(float(z[f"lap{m['k']}_state"][:, 0].max()) for m in info["laps"])
    return Policy(act_raw, ck["norm"], combo, line, steer_rate=rate, steer_lock=lock, top_speed_ms=top)


# ---------------------------------------------------------------- telemetry


@dataclass
class Frame:
    t: float  # when it arrived (driver's clock)
    age_ms: float | None
    status: int
    in_pit: bool
    x: float
    z: float
    speed_kmh: float
    yaw_rate: float
    tyres_out: int
    combo: str | None
    steer: float = 0.0
    gas: float = 0.0
    brake: float = 0.0
    vx: float = 0.0  # world velocity (m/s), for the heading at low speed (pitout.py)
    vz: float = 0.0
    others: tuple = ()  # other cars' (x, z), for "a car ahead" (pitout.py)
    gear: int | None = None  # the game's raw gear (AC: 0 R, 1 N, 2 first), for gears.py
    rpm: float = 0.0
    max_rpm: float = 0.0
    ay: float = 0.0  # body-frame acceleration, m/s^2: + = left / forward (acc_g, #377)
    ax: float = 0.0


MIN_START_KMH = 40.0
MAX_START_OFFSET_M = 3.0


def start_check(f: "Frame", o) -> str | None:
    """Why the policy must not take over now, or None. It only ever learnt to
    drive from a moving car on the racing line: from a standstill in the pit lane
    (EVO, 2026-12-02) it headed for the line, i.e. into the pit wall."""
    if f.in_pit:
        return "the car is in the pits: drive out and onto the racing line first"
    if f.speed_kmh < MIN_START_KMH:
        return f"the car is at {f.speed_kmh:.0f} km/h: roll at {MIN_START_KMH:.0f} km/h or more on the racing line first"
    if abs(o.offset) > MAX_START_OFFSET_M:
        return f"the car is {abs(o.offset):.1f} m from the racing line (at most {MAX_START_OFFSET_M:.0f} m): get onto the line first"
    return None


def engage_check(f: "Frame", prev: "Frame | None", o, top_speed_ms: float | None, watch) -> str | None:
    """Armed: why it must keep waiting before taking over, or None to take over now."""
    bad = frame_check(f, prev, o, top_speed_ms) or start_check(f, o)
    if bad:
        return bad
    touching = getattr(watch, "touching", None)
    hand = touching() if touching else None
    if hand:
        return f"hands off the wheel and pedals ({hand})"
    return None


def frame_from_snapshot(s: dict, t: float) -> Frame | None:
    """A /api/live snapshot -> Frame; None when the game sends nothing."""
    p, g, st = s.get("physics"), s.get("graphics"), s.get("statics") or {}
    if not s.get("connected") or not p or not g:
        return None
    combo = None
    if st.get("car"):
        combo = combo_id(s.get("game") or "ac", st.get("track", ""), st.get("track_config", ""), st["car"])
    c = g.get("coords") or [0, 0, 0]
    av = p.get("angular_vel") or [0, 0, 0]
    allc = ((s.get("cars") or {}).get("cars") or []) if isinstance(s.get("cars"), dict) else []
    me = next((c for c in allc if not c.get("ai")), {})
    vel = p.get("velocity") or [0, 0, 0]
    acc = p.get("acc_g") or [0, 0, 0]
    return Frame(t=t, age_ms=s.get("age_ms"), status=int(g.get("status", 0)),
                 in_pit=bool(g.get("is_in_pit")) or bool(g.get("is_in_pit_lane")) or bool(me.get("in_pitlane")),
                 x=float(c[0]), z=float(c[2]), speed_kmh=float(p.get("speed_kmh", 0)), yaw_rate=float(av[1]),
                 tyres_out=int(p.get("tyres_out", 0)), combo=combo, steer=float(p.get("steer", 0)),
                 gas=float(p.get("gas", 0)), brake=float(p.get("brake", 0)), vx=float(vel[0]), vz=float(vel[2]),
                 others=tuple((float(c.get("x", 0)), float(c.get("z", 0))) for c in allc if c is not me and "x" in c),
                 gear=int(p["gear_raw"]) if isinstance(p.get("gear_raw"), (int, float)) else None,
                 rpm=float(p.get("rpm") or 0), max_rpm=float(p.get("current_max_rpm") or 0),
                 ay=float(acc[0]) * G_ACC, ax=float(acc[2]) * G_ACC)


class WsSource:
    """The newest snapshot from the server's /ws/live (read only)."""

    def __init__(self, server: str, clock=time.monotonic):
        from websockets.sync.client import connect

        url = server.replace("http://", "ws://").replace("https://", "wss://").rstrip("/") + "/ws/live"
        self.ws = connect(url, open_timeout=5)
        self.clock = clock
        self.cv = threading.Condition()
        self.latest: tuple[int, dict, float] | None = None
        self.n = 0
        self.seen = 0
        self.error: str | None = None
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        try:
            for msg in self.ws:
                snap = json.loads(msg)
                with self.cv:
                    self.n += 1
                    self.latest = (self.n, snap, self.clock())
                    self.cv.notify_all()
        except Exception as e:  # noqa: BLE001 - any end of the stream is a stale feed
            self.error = str(e)

    def next(self, timeout: float) -> Frame | None:
        with self.cv:
            self.cv.wait_for(lambda: self.n > self.seen, timeout)
            if self.n <= self.seen or self.latest is None:
                return None
            n, snap, t = self.latest
            self.seen = n
        return frame_from_snapshot(snap, t)

    def close(self):
        self.ws.close()


# ---------------------------------------------------------------- outputs


class FakeSink:
    """Records what would have gone to the gamepad: (t, steer, gas, brake)."""

    def __init__(self, clock=time.monotonic):
        self.clock = clock
        self.writes: list[tuple[float, float, float, float]] = []
        self.buttons: list[tuple[float, int]] = []  # (t, mask) whenever the held buttons change
        self.closed = False

    def write(self, steer: float, gas: float, brake: float, buttons: int = 0):
        self.writes.append((self.clock(), steer, gas, brake))
        if buttons != (self.buttons[-1][1] if self.buttons else 0):
            self.buttons.append((self.clock(), buttons))

    def close(self):
        self.closed = True


def axis_values(steer: float, gas: float, brake: float, steer_scale: float = 1.0) -> tuple[int, int, int]:
    s = float(np.clip(steer * steer_scale, -1, 1))
    return round(s * AXIS_MAX), round(float(np.clip(gas, 0, 1)) * AXIS_MAX), round(float(np.clip(brake, 0, 1)) * AXIS_MAX)


class UinputSink:
    """The virtual pad, presented as an Xbox 360 controller (045e:028e, xpad
    layout) so SDL, Steam, Wine and the game all map it the standard way:
    left stick X = steer (-32767..32767, + = right), right trigger ABS_RZ =
    throttle, left trigger ABS_Z = brake (0..255, 0 = released). A device of
    unknown id was listed by EVO but its axes were not mapped (2026-12-02)."""

    TRIGGER_MAX = 255

    def __init__(self, steer_scale: float = 1.0):
        realdriver.require()  # no pad unless real-car driving is on (#259)
        from evdev import AbsInfo, UInput, ecodes as e

        self.e = e
        self.steer_scale = steer_scale
        stick = AbsInfo(value=0, min=-32768, max=32767, fuzz=16, flat=128, resolution=0)
        trig = AbsInfo(value=0, min=0, max=self.TRIGGER_MAX, fuzz=0, flat=0, resolution=0)
        hat = AbsInfo(value=0, min=-1, max=1, fuzz=0, flat=0, resolution=0)
        caps = {
            e.EV_ABS: [(e.ABS_X, stick), (e.ABS_Y, stick), (e.ABS_Z, trig), (e.ABS_RX, stick), (e.ABS_RY, stick),
                       (e.ABS_RZ, trig), (e.ABS_HAT0X, hat), (e.ABS_HAT0Y, hat)],
            e.EV_KEY: [e.BTN_A, e.BTN_B, e.BTN_X, e.BTN_Y, e.BTN_TL, e.BTN_TR, e.BTN_SELECT, e.BTN_START,
                       e.BTN_MODE, e.BTN_THUMBL, e.BTN_THUMBR],
        }
        self.ui = UInput(caps, name=DEVICE_NAME, vendor=0x045E, product=0x028E, version=0x0114, bustype=e.BUS_USB)

    @property
    def device(self) -> str:
        return str(self.ui.device.path) if getattr(self.ui, "device", None) else "?"

    def write(self, steer: float, gas: float, brake: float, buttons: int = 0):
        sx, g, b = axis_values(steer, gas, brake, self.steer_scale)
        e = self.e
        self.ui.write(e.EV_ABS, e.ABS_X, sx)
        self.ui.write(e.EV_ABS, e.ABS_RZ, round(g * self.TRIGGER_MAX / AXIS_MAX))  # right trigger = throttle
        self.ui.write(e.EV_ABS, e.ABS_Z, round(b * self.TRIGGER_MAX / AXIS_MAX))   # left trigger = brake
        # gears.py's buttons (AC X360: A gear up, X gear down) and the server's restart
        # press (crates/server/src/mlrespawn.rs: right stick click); the kernel drops unchanged values
        for bit, name in PAD_BUTTONS:
            self.ui.write(e.EV_KEY, getattr(e, name), 1 if buttons & bit else 0)
        self.ui.syn()

    def close(self):
        try:
            self.write(0, 0, 0)
        finally:
            self.ui.close()


# The pad daemon's button mask (the 4th value of its UDP message): bit -> evdev key.
# 1..8 are gears.py's BUTTON_*; 512 (right stick click) is the server's in-game
# session restart (crates/server/src/mlrespawn.rs BUTTON_RTHUMB, bound in AC by acrl.rs).
PAD_BUTTONS = ((1, "BTN_A"), (2, "BTN_B"), (4, "BTN_X"), (8, "BTN_Y"), (16, "BTN_TL"), (32, "BTN_TR"),
               (64, "BTN_SELECT"), (128, "BTN_START"), (256, "BTN_THUMBL"), (512, "BTN_THUMBR"))

PAD_ADDR = ("127.0.0.1", 8429)
PAD_STALE_S = 0.25


def pad_running() -> bool:
    """True when the `drive pad` daemon's gamepad exists (it outlives drives, so
    a game started after it sees it; games enumerate controllers only at launch)."""
    try:
        return f'Name="{DEVICE_NAME}"' in Path("/proc/bus/input/devices").read_text()
    except OSError:
        return False


class PadClient:
    """Sends steer/gas/brake to the `drive pad` daemon over localhost UDP."""

    def __init__(self, addr=PAD_ADDR):
        import socket

        self.addr = addr
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.device = f"pad daemon at {addr[0]}:{addr[1]}"

    def write(self, steer: float, gas: float, brake: float, buttons: int = 0):
        msg = [float(steer), float(gas), float(brake)] + ([int(buttons)] if buttons else [])
        self.sock.sendto(json.dumps(msg).encode(), self.addr)

    def close(self):
        try:
            self.write(0, 0, 0)
        finally:
            self.sock.close()


def open_sink(steer_scale: float = 1.0):
    """The daemon's pad when it runs, else a pad of our own (which a game already
    running will not see)."""
    if pad_running():
        return PadClient()
    print(f"note: no `drive pad` running; creating '{DEVICE_NAME}' now. A game started before this will NOT see it:"
          " run `drive pad` first, then start the game.")
    return UinputSink(steer_scale)


def cmd_pad(a):
    """Hold the gamepad for as long as this runs and forward commands from drives.
    Safety: if commands stop for PAD_STALE_S while not at rest, throttle off and
    full brake for 1 s, then rest."""
    import socket

    realdriver.require()
    signal.signal(signal.SIGTERM, signal.default_int_handler)  # the web page stops it with SIGINT or SIGTERM
    sink = UinputSink(a.steer_scale)
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(PAD_ADDR)
    sock.settimeout(0.05)
    print(f"'{DEVICE_NAME}' at {sink.device}, listening on {PAD_ADDR[0]}:{PAD_ADDR[1]}. Leave this running, then start the game. Ctrl-C to remove it.")
    last, active = time.monotonic(), False
    try:
        while True:
            try:
                data, _ = sock.recvfrom(256)
                st, g, b, buttons = pad_message(json.loads(data))
                sink.write(st, g, b, buttons)
                last, active = time.monotonic(), (abs(st) > 1e-3 or g > 1e-3 or b > 1e-3 or buttons != 0)
            except (socket.timeout, ValueError, TypeError):
                pass
            if active and time.monotonic() - last > PAD_STALE_S:
                print("commands stopped while not at rest: releasing")
                release(sink)
                active = False
    except KeyboardInterrupt:
        pass
    finally:
        sock.close()
        sink.close()
        print("gamepad removed")


def pad_message(m) -> tuple[float, float, float, int]:
    """A pad daemon message: [steer, gas, brake] or [steer, gas, brake, buttons] (gears.py's mask)."""
    if not isinstance(m, list) or len(m) not in (3, 4):
        raise ValueError(f"not a pad message: {m!r}")
    st, g, b = (float(x) for x in m[:3])
    return st, g, b, int(m[3]) if len(m) == 4 else 0


def release(sink, clock=time.monotonic, sleep=time.sleep):
    """Neutral, safely: zero throttle and full brake for a second, then every axis at rest."""
    end = clock() + RELEASE_BRAKE_S
    while True:
        sink.write(0.0, 0.0, 1.0)
        if clock() >= end:
            break
        sleep(1.0 / RATE_HZ)
    sink.write(0.0, 0.0, 0.0)


# ---------------------------------------------------------------- real input


def touched(ev_type: int, code: int, value: int, axis: tuple[int, int, int] | None, pct: float = TOUCH_PCT) -> str | None:
    """evoinput::touched: a button pressed, or an axis more than pct % of its range from its start value."""
    if ev_type == 1 and value == 1:
        return f"button {code}"
    if ev_type == 3 and axis is not None:
        base, lo, hi = axis
        if abs(value - base) * 100 > max(abs(hi - lo), 1) * pct:
            return f"axis {code}"
    return None


class InputWatch:
    """The driver's wheel and pedals: every readable /dev/input/by-id/*-event-joystick
    (on the game PC the seat ACL makes them readable; the virtual gamepad has no by-id link
    and is skipped by name anyway). `hit()` is the first touch."""

    def __init__(self, pct: float = TOUCH_PCT, root: Path = Path("/dev/input/by-id")):
        import evdev

        self.pct = pct
        self.devs = []
        self.watched, self.unreadable = [], []
        for p in sorted(root.glob("*-event-joystick")):
            try:
                d = evdev.InputDevice(str(p))
            except OSError:
                self.unreadable.append(p.name)
                continue
            if d.name == DEVICE_NAME:
                d.close()
                continue
            axes = {code: (info.value, info.min, info.max) for code, info in d.capabilities(absinfo=True).get(3, [])}
            self.devs.append((d, axes))
            self.watched.append(d.name)
        self._hit: str | None = None
        self._away: dict = {}  # (fd, code) -> what, for every axis/button not at rest now
        self._last_touch = -math.inf
        self.stop = threading.Event()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        import select

        fds = {d.fd: (d, axes) for d, axes in self.devs}
        while fds and not self.stop.is_set():
            r, _, _ = select.select(list(fds), [], [], 0.1)
            for fd in r:
                d, axes = fds[fd]
                try:
                    for ev in d.read():
                        what = touched(ev.type, ev.code, ev.value, axes.get(ev.code), self.pct)
                        if ev.type == 1 or (ev.type == 3 and ev.code in axes):
                            key = (fd, ev.type, ev.code)
                            if what or (ev.type == 1 and ev.value == 2):
                                self._away[key] = f"{what or 'button'} on {d.name}"
                                self._last_touch = time.monotonic()
                            else:
                                self._away.pop(key, None)
                        if what and self._hit is None:
                            self._hit = f"{what} on {d.name}"
                except (BlockingIOError, OSError):
                    continue

    def hit(self) -> str | None:
        """The first touch since the last reset()."""
        return self._hit

    def touching(self) -> str | None:
        """A wheel or pedal not at rest now, or touched within HANDS_OFF_S."""
        away = next(iter(self._away.values()), None)
        if away:
            return away
        if time.monotonic() - self._last_touch < HANDS_OFF_S:
            return "the wheel or pedals were just touched"
        return None

    def reset(self):
        """Forget earlier touches (the driver drove to the line himself before it took over)."""
        self._hit = None

    def close(self):
        self.stop.set()


# ---------------------------------------------------------------- the arm switch


@dataclass
class ArmReply:
    armed: bool = False
    reason: Optional[str] = None
    focused: Optional[bool] = None
    t: float = 0.0  # when it came back (driver's clock)


class ArmClient:
    """Heartbeats to the server's switch (POST /api/mldrive/heartbeat), HEARTBEAT_S apart."""

    def __init__(self, server: str, clock=time.monotonic):
        self.url = server.rstrip("/") + "/api/mldrive/heartbeat"
        self.clock = clock
        self.status: dict = dict(state="waiting")
        self.last = ArmReply()
        self.stop = threading.Event()
        threading.Thread(target=self._loop, daemon=True).start()

    def post(self, status: dict) -> ArmReply | None:
        req = urllib.request.Request(self.url, data=json.dumps(status).encode(), headers={"Content-Type": "application/json"}, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=0.5) as r:
                b = json.load(r)
        except Exception:  # noqa: BLE001 - a silent server reads as "not armed" once stale
            return None
        return ArmReply(bool(b.get("armed")), b.get("reason"), b.get("focused"), self.clock())

    def _loop(self):
        while not self.stop.is_set():
            r = self.post(self.status)
            if r:
                self.last = r
            self.stop.wait(HEARTBEAT_S)

    def report(self, status: dict):
        self.status = status

    def reply(self) -> ArmReply:
        return self.last

    def close(self, final: dict):
        self.stop.set()
        self.post(final)


# ---------------------------------------------------------------- the session


class Interrupt:
    """Ctrl-C and SIGTERM set this instead of raising mid-write."""

    def __init__(self):
        self.why: str | None = None

    def set(self, why: str):
        self.why = self.why or why


def frame_check(f: Frame, prev: Frame | None, o: Obs, top_speed_ms: float | None) -> str | None:
    """A disarm reason from one frame, or None."""
    if f.age_ms is not None and f.age_ms > STALE_MS:
        return f"telemetry stale ({f.age_ms:.0f} ms old)"
    if f.status != 2:
        return {1: "the game is in a replay", 3: "the game is paused"}.get(f.status, "the game is not live")
    if f.in_pit:
        return "the car is in the pits"
    if o.line_dist > LINE_LOST_M:
        return f"the car is {o.line_dist:.0f} m from the line"
    if o.offset > o.width_left + OFF_M:
        return f"off track: {o.offset - o.width_left:.1f} m past the left edge"
    if o.offset < -(o.width_right + OFF_M):
        return f"off track: {-o.offset - o.width_right:.1f} m past the right edge"
    if f.tyres_out >= 4:
        return "off track: four wheels out"
    v = f.speed_kmh / 3.6
    if v > 5 and abs(o.head_err) > SPIN_RAD:
        return f"spin: heading {math.degrees(o.head_err):.0f} deg off the line"
    if abs(f.yaw_rate) > YAW_MAX:
        return f"yaw rate {f.yaw_rate:.1f} rad/s"
    if prev is not None and f.t > prev.t:
        a = abs(v - prev.speed_kmh / 3.6) / max(f.t - prev.t, 1.0 / RATE_HZ)
        if a > SPEED_JUMP:
            return f"speed jumped {abs(f.speed_kmh - prev.speed_kmh):.0f} km/h in one frame"
    if top_speed_ms and v > top_speed_ms * 1.15:
        return f"{f.speed_kmh:.0f} km/h: faster than any lap the model learnt from"
    return None


@dataclass
class Session:
    """One armed drive. `run()` returns why it ended; the gamepad is always left at rest."""

    policy: Policy
    source: object  # .next(timeout) -> Frame | None
    sink: object  # .write(steer, gas, brake)
    arm: object  # .reply() -> ArmReply, .report(status)
    watch: object  # .hit() -> str | None
    max_s: float = DEFAULT_MAX_S
    wait_s: float = WAIT_ARM_S  # for the switch to be armed
    engage_s: float | None = None  # armed, for the car to be ready (None = max_s)
    clock: Callable[[], float] = time.monotonic
    sleep: Callable[[float], None] = time.sleep
    interrupt: Interrupt = field(default_factory=Interrupt)
    log: Callable[[str], None] = print
    state: str = "waiting"
    reason: str | None = None
    waiting: str | None = None  # armed, but not taking over yet: why
    frames: int = 0
    driven: int = 0
    trace: list = field(default_factory=list)  # (t, station, offset, steer, gas, brake, the driver's steer, gas, brake)
    calib: object = None  # calib.Calibration: game value wanted -> pad value
    runlog: object = None  # calib.RunLog: one line per frame
    pitout: object = None  # pitout.PitOut: start from the pits (--pit-start)
    respond: object = None  # respond.Watchdog: commands the game does not follow (#220)
    wiggle: object = None  # respond.Wiggle: steering check with the car stopped, before taking over
    gears: object = None  # gears.Shifter: AC's gears through the pad (#357)
    standstill: object = None  # respond.Standstill: AC not reading the pad at all (#357)
    probe: object = None  # probe.Probe: the plan's pedal changes per lap, logged (#406)

    def _status(self, f: Frame | None, o: Obs | None, out=(None, None, None)) -> dict:
        r = lambda v, n=3: None if v is None else round(float(v), n)
        return dict(state=self.state, reason=self.reason, waiting=self.waiting if self.state == "waiting" else None,
                    combo=self.policy.combo, speed_kmh=r(f.speed_kmh, 1) if f else None,
                    steer=r(out[0]), gas=r(out[1]), brake=r(out[2]), station_m=r(o.station, 1) if o else None, offset_m=r(o.offset, 2) if o else None,
                    calib=self.calib.describe() if self.calib else "none",
                    phase=self.pitout.phase if self.pitout and self.state == "driving" else ("rl" if self.state == "driving" else None))

    def _global(self, now: float, started: float, armed_at: float | None) -> str | None:
        if self.interrupt.why:
            return self.interrupt.why
        # Before it takes over the driver may still be driving to the line himself.
        hit = self.watch.hit() if armed_at is not None else None
        if hit:
            return f"real input: {hit}"
        rep = self.arm.reply()
        stale = now - rep.t > ARM_STALE_S
        if armed_at is None:
            if now - started > self.wait_s:
                return f"not armed within {self.wait_s:.0f} s"
            if rep.reason and not stale and rep.t > started and not rep.armed and self._was_arming:
                return f"switch off: {rep.reason}"
            return None
        if stale:
            return "the arm switch is not answering"
        if not rep.armed:
            return f"switch off: {rep.reason or 'disarmed'}"
        if rep.focused is False:
            return "the game window is not focused"
        if rep.focused is None:
            self._focus_unknown = self._focus_unknown or now
            if now - self._focus_unknown > FOCUS_UNKNOWN_S:
                return "the game window's focus is unknown"
        else:
            self._focus_unknown = None
        if now - armed_at > self.max_s:
            return f"session limit of {self.max_s:.0f} s"
        return None

    def _responds(self, f: Frame, out) -> str | None:
        """The watchdogs on one driven frame (#220, #357)."""
        game = (f.steer, f.gas, f.brake)
        if self.standstill:
            bad = self.standstill.step(f.t, out, game, f.speed_kmh)
            if bad:
                return bad
        return self.respond.step(f.t, out, game, f.speed_kmh) if self.respond else None

    def _send(self, f: Frame, pad, now: float):
        """The pad command, with gears.py's gear buttons when it shifts."""
        if self.gears is None:
            self.sink.write(*pad)
            return
        n = self.gears.shifts
        b = self.gears.step(f.gear, f.rpm, f.max_rpm, f.speed_kmh, pad[1], now)
        if self.gears.shifts != n:
            self.log(f"gear {self.gears.last}")
        if b:
            self.sink.write(*pad, buttons=b)
        else:
            self.sink.write(*pad)

    def _wiggling(self, f: Frame, o: Obs, now: float) -> tuple[bool, str | None]:
        """Armed, car stopped: the steering check first (#220). (busy, failure)."""
        w = self.wiggle
        touching = getattr(self.watch, "touching", None)
        if w is None or w.done or (w.t0 is None and (f.speed_kmh >= RS.STILL_KMH or self.arm.reply().focused is False
                                                     or (touching and touching()))):
            return False, None
        out, bad = w.step(f, now)
        if out is not None:
            self.sink.write(*out)
            if self.runlog:
                self.runlog.frame(f, o, out, out, phase="check", t=f.t)
            self.waiting = "steering check"
            self.arm.report(self._status(f, o))
            return True, None
        self.sink.write(0.0, 0.0, 0.0)
        if w.note:
            self.log(w.note)
        return False, bad

    def run(self) -> str:
        self._focus_unknown: float | None = None
        self._was_arming = False
        started = self.clock()
        armed_at = None
        switch_at: float | None = None
        prev: Frame | None = None
        last_frame_t = started
        f, o = None, None
        obs = Observer(self.policy.line)
        try:
            while True:
                now = self.clock()
                why = self._global(now, started, armed_at)
                if why:
                    self.reason = why
                    break
                rep = self.arm.reply()
                if not rep.armed and rep.reason is None and now - rep.t <= ARM_STALE_S:
                    self._was_arming = True
                f = self.source.next(timeout=0.05)
                now = self.clock()
                if f is None:
                    if armed_at is not None and now - last_frame_t > STALE_MS / 1000:
                        self.reason = f"no telemetry for {(now - last_frame_t) * 1000:.0f} ms"
                        break
                    continue
                last_frame_t = f.t
                self.frames += 1
                if f.combo and f.combo != self.policy.combo:
                    self.reason = f"this model is for {self.policy.combo}, the game is at {f.combo}"
                    break
                o = obs.update(f.x, f.z, f.speed_kmh / 3.6, (f.yaw_rate, f.ay, f.ax))
                if armed_at is None:
                    if self.arm.reply().armed:
                        switch_at = switch_at or now
                        busy, bad = self._wiggling(f, o, now)
                        if bad:
                            self.reason = bad
                            break
                        if busy:
                            prev = f
                            continue
                        bad = engage_check(f, prev, o, self.policy.top_speed_ms, self.watch)
                        if bad and self.pitout:  # from the pits (pitout.py), or on the line as usual
                            pit_bad = self.pitout.start_check(f, self.watch)
                            if not pit_bad:
                                self.pitout.begin(f, now)
                                bad = None
                            elif f.in_pit or self.pitout.where(f)[3] <= 10.0:
                                bad = pit_bad  # in the pits: the pit start's reason
                        elif self.pitout:
                            self.pitout.skip(now)
                        if bad:
                            if bad != self.waiting:
                                self.log(f"waiting: {bad}")
                            self.waiting = bad
                            limit = self.max_s if self.engage_s is None else self.engage_s
                            if now - switch_at > limit:
                                self.reason = f"did not take over within {limit:.0f} s: {bad}"
                                break
                            self.arm.report(self._status(f, o))
                            if self.runlog:
                                self.runlog.frame(f, o, t=f.t)
                            prev = f
                            continue
                        armed_at = now
                        self.state = "driving"
                        self.waiting = None
                        if hasattr(self.watch, "reset"):
                            self.watch.reset()
                        self.policy.reset(steer=f.steer)
                        if self.calib:
                            self.calib.reset()
                        if self.respond:
                            self.respond.reset()
                        if self.standstill:
                            self.standstill.reset()
                        self.log(f"driving ({self.policy.combo}, at most {self.max_s:.0f} s)")
                    else:
                        self.arm.report(self._status(f, o))
                        if self.runlog:
                            self.runlog.frame(f, o, t=f.t)
                        prev = f
                        continue
                if self.pitout and self.pitout.active:
                    out, parts, bad = self.pitout.step(f, prev, o, self.policy, now, frame_check)
                    bad = bad or self._responds(f, out)
                    if bad:
                        self.reason = bad
                        break
                    pad = self.calib.apply(*out) if self.calib else out
                    self._send(f, pad, now)
                    if self.runlog:
                        self.runlog.frame(f, o, out, pad, engaged=True, phase=self.pitout.phase, t=f.t)
                    self.driven += 1
                    self.trace.append((f.t, o.station, o.offset, *out, f.steer, f.gas, f.brake))
                    self.arm.report(self._status(f, o, out))
                    prev = f
                    continue
                bad = frame_check(f, prev, o, self.policy.top_speed_ms)
                if bad:
                    self.reason = bad
                    break
                out = self.policy.step(o.raw, dyn=o.dyn, station=o.station)
                if self.probe:
                    out = self.probe.step(o.station, f, out)
                bad = self._responds(f, out)
                if bad:
                    self.reason = bad
                    break
                pad = self.calib.apply(*out) if self.calib else out
                self._send(f, pad, now)
                if self.runlog:
                    self.runlog.frame(f, o, out, pad, engaged=True, phase=self.pitout.phase if self.pitout else None, t=f.t)
                self.driven += 1
                self.trace.append((f.t, o.station, o.offset, *out, f.steer, f.gas, f.brake))
                self.arm.report(self._status(f, o, out))
                prev = f
        except KeyboardInterrupt:
            self.reason = "Ctrl-C"
        finally:
            was = self.state
            self.state = "disarmed"
            self.reason = self.reason or "stopped"
            release(self.sink, self.clock, self.sleep)
            if self.probe:
                self.probe.close()
            self.arm.report(self._status(f, o))
            self.log(f"disarmed after {self.driven} frames driven ({was}): {self.reason}")
            if self.runlog:
                self.runlog.end(self.reason, driven=self.driven)
        return self.reason


# ---------------------------------------------------------------- replay (tests, and the end-to-end check)


def lap_snapshots(samples: np.ndarray, game: str, track: str, layout: str, car: str, rate: float = RATE_HZ) -> Iterator[dict]:
    """A recorded lap (recorder::FIELDS) as the /api/live snapshots a game would have produced."""
    t = samples[:, COL["t_ms"]] / 1000.0
    ok = np.concatenate([[True], np.diff(t) > 0])
    s, t = samples[ok], t[ok]
    tu = np.arange(t[0], t[-1], 1.0 / rate)
    col = lambda n: np.interp(tu, t, s[:, COL[n]])
    x, z = col("x"), col("z")
    hd = np.unwrap(np.arctan2(np.gradient(z), np.gradient(x)))
    # AC's angular_vel[1] is + to the left, and turning left lowers atan2(z, x) in its world (data.RefLine).
    yaw = -np.gradient(hd) * rate
    # acc_g as AC sends it (#377): body-frame lateral (+ left) and longitudinal (+ forward), in g.
    v = col("speed_kmh") / 3.6
    acc_lat, acc_long = v * yaw / G_ACC, np.gradient(v) * rate / G_ACC
    for i in range(len(tu)):
        yield dict(
            game=game, connected=True, age_ms=12,
            statics=dict(track=track, track_config=layout, car=car),
            physics=dict(speed_kmh=float(col("speed_kmh")[i]), gas=float(col("gas")[i]), brake=float(col("brake")[i]),
                         steer=float(col("steer")[i]), tyres_out=int(round(col("tyres_out")[i])), angular_vel=[0.0, float(yaw[i]), 0.0],
                         acc_g=[float(acc_lat[i]), 0.0, float(acc_long[i])]),
            graphics=dict(status=2, is_in_pit=0, coords=[float(x[i]), float(col("y")[i]), float(z[i])]),
        )


class FakeClock:
    def __init__(self, t: float = 1000.0):
        self.t = t

    def __call__(self) -> float:
        return self.t

    def sleep(self, dt: float):
        self.t += dt


class ReplaySource:
    """Snapshots one per 1/30 s of a fake clock; `edit(i, frame)` can spoil frame i (tests)."""

    def __init__(self, snaps: list[dict], clock: FakeClock, edit: Callable[[int, Frame], Frame | None] | None = None):
        self.snaps, self.clock, self.edit, self.i = snaps, clock, edit, 0

    def next(self, timeout: float) -> Frame | None:
        if self.i >= len(self.snaps):
            self.clock.sleep(timeout)
            return None
        self.clock.sleep(1.0 / RATE_HZ)
        f = frame_from_snapshot(self.snaps[self.i], self.clock())
        if self.edit and f is not None:
            f = self.edit(self.i, f)
        self.i += 1
        return f


class FakeArm:
    """The switch, armed from `armed_at` (clock time) until `off_at`, focus as given."""

    def __init__(self, clock: FakeClock, armed_at: float, off_at: float = math.inf, focused: Optional[bool] = True, off_reason: str = "Stop pressed", answers_until: float = math.inf):
        self.clock, self.armed_at, self.off_at, self.focused, self.off_reason, self.answers_until = clock, armed_at, off_at, focused, off_reason, answers_until
        self.reports: list[dict] = []

    def reply(self) -> ArmReply:
        now = min(self.clock(), self.answers_until)
        armed = self.armed_at <= now < self.off_at
        reason = self.off_reason if now >= self.off_at else None
        return ArmReply(armed, reason, self.focused if armed else None, now)

    def report(self, status: dict):
        self.reports.append(dict(status))


class FakeWatch:
    """A touch latched from `at`; `held` = (from, until) while the wheel is held."""

    def __init__(self, clock: FakeClock, at: float = math.inf, held: tuple[float, float] = (math.inf, math.inf)):
        self.clock, self.at, self.held = clock, at, held
        self.resets = 0

    def hit(self) -> str | None:
        return "axis 0 on Gudsen MOZA R9 Base" if self.clock() >= self.at else None

    def touching(self) -> str | None:
        return "axis 0 on Gudsen MOZA R9 Base" if self.held[0] <= self.clock() < self.held[1] else None

    def reset(self):
        self.resets += 1


def replay(policy: Policy, snaps: list[dict], **kw) -> tuple[Session, FakeSink]:
    clock = FakeClock()
    sink = FakeSink(clock)
    t0 = clock()
    edit, arm, watch = kw.pop("edit", None), kw.pop("arm", None), kw.pop("watch", None)
    arm_after, touch_after = kw.pop("arm_after", 0.5), kw.pop("touch_after", math.inf)
    s = Session(policy, ReplaySource(snaps, clock, edit), sink, arm or FakeArm(clock, t0 + arm_after), watch or FakeWatch(clock, t0 + touch_after),
                clock=clock, sleep=clock.sleep, **{"log": lambda m: None, **kw})
    s.run()
    return s, sink


def load_lap(db: Path, lap: str) -> tuple[np.ndarray, tuple[str, str, str, str], int]:
    if "/.local/share/laptrace/" in str(db.resolve()):
        raise SystemExit("refusing to read the live database: copy it first (see ml/README.md)")
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    if lap.isdigit():
        r = conn.execute("select id, game, track, layout, car, samples from laps where id=?", (int(lap),)).fetchone()
    else:
        raise SystemExit("--lap takes a lap id (or use --combo with --lap best)")
    if not r:
        raise SystemExit(f"no lap {lap}")
    return decode_samples(r[5]), (r[1], r[2], r[3], r[4]), r[0]


def best_lap(db: Path, combo: str) -> str:
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    rows = conn.execute("select id, game, track, layout, car from laps where source='player' and kind='timed' and excluded=0 and valid=1 order by lap_ms").fetchall()
    for r in rows:
        if combo_id(r[1], r[2], r[3], r[4]) == combo:
            return str(r[0])
    raise SystemExit(f"no valid lap of {combo}")


def replay_summary(s: Session, sink: FakeSink) -> dict:
    tr = np.array(s.trace) if s.trace else np.zeros((0, 9))
    out = dict(reason=s.reason, frames=s.frames, driven=s.driven, seconds=round(s.driven / RATE_HZ, 1), writes=len(sink.writes))
    L = s.policy.line.length
    if len(tr):
        st, sg, sb, ps, pg, pb = tr[:, 3], tr[:, 4], tr[:, 5], tr[:, 6], tr[:, 7], tr[:, 8]
        moving = np.abs(ps) > 0.02
        out.update(
            metres=round(float(np.where(np.diff(tr[:, 1]) < -L / 2, np.diff(tr[:, 1]) + L, np.diff(tr[:, 1])).sum()), 1),
            steer_range=[round(float(st.min()), 3), round(float(st.max()), 3)],
            steer_corr_with_driver=round(float(np.corrcoef(st, ps)[0, 1]), 3) if st.std() > 0 and ps.std() > 0 else None,
            steer_same_side=round(float((np.sign(st[moving]) == np.sign(ps[moving])).mean()), 3) if moving.any() else None,
            brake_when_driver_brakes=round(float((sb[pb > 0.3] > 0.3).mean()), 3) if (pb > 0.3).any() else None,
            gas_when_driver_flat=round(float((sg[pg > 0.95] > 0.5).mean()), 3) if (pg > 0.95).any() else None,
            gas_mean=round(float(sg.mean()), 3),
            brake_mean=round(float(sb.mean()), 3),
        )
    rel = [w for w in sink.writes[-int(RELEASE_BRAKE_S * RATE_HZ) - 2 :]]
    out["release"] = dict(last=list(map(lambda v: round(v, 3), sink.writes[-1][1:])) if sink.writes else None,
                          brake_s=round(sum(1 for w in rel if w[3] == 1.0) / RATE_HZ, 2))
    return out


# ---------------------------------------------------------------- entry points


def cmd_live(a):
    if a.arm:
        realdriver.require()  # preview (no --arm) sends nothing and stays allowed
    server = a.server
    snap = json.load(urllib.request.urlopen(server.rstrip("/") + "/api/live", timeout=3))
    f = frame_from_snapshot(snap, 0.0)
    combo = a.combo or (f.combo if f else None)
    if not combo:
        raise SystemExit("the game is not sending telemetry (connected: false): start a practice session first, or pass --combo")
    if f and f.combo and combo != f.combo:
        raise SystemExit(f"refusing: --combo {combo}, but the game is at {f.combo}")
    from .models import select_model

    choice = select_model(a.models, combo, a.model)  # the combo exactly, a finished run unless chosen (#220)
    model = choice.path
    data = a.data or find_data(model, combo, a.models)
    policy = load_policy(model, data, combo)
    print(f"model {choice.why}\ndata  {data}\nline  {policy.line.length:.0f} m")
    from . import explore as X

    ex = X.from_args(a)  # night loop only (#357): seeded action noise, hand-over speed
    if ex:
        policy.explore = ex
        print(f"exploring: {ex.header()}")
    calib, runlog = live_calib_and_log(a, snap, combo, model, policy, explore=ex.header() if ex else None)
    interrupt = Interrupt()
    signal.signal(signal.SIGINT, lambda *_: interrupt.set("Ctrl-C"))
    signal.signal(signal.SIGTERM, lambda *_: interrupt.set("SIGTERM"))
    source = WsSource(server)
    if not a.arm:
        print("dry run (no --arm): no gamepad, nothing is sent. Ctrl-C to stop.")
        obs = Observer(policy.line)
        last_print = -math.inf
        while not interrupt.why:
            f = source.next(0.1)
            if not f:
                continue
            o = obs.update(f.x, f.z, f.speed_kmh / 3.6, (f.yaw_rate, f.ay, f.ax))
            out = policy.step(o.raw, dyn=o.dyn, station=o.station)
            runlog.frame(f, o, out, None, t=f.t)
            if f.t - last_print < 1.0 / a.print_hz:
                continue
            last_print = f.t
            bad = frame_check(f, None, o, policy.top_speed_ms)
            print(preview_line(o, out, f, bad))
        source.close()
        runlog.end(interrupt.why)
        print(f"preview stopped: {interrupt.why}")
        return
    watch = InputWatch(a.touch_pct)
    if not watch.watched:
        raise SystemExit(f"no wheel or pedals readable under /dev/input/by-id ({watch.unreadable or 'none found'}): refusing to drive without them")
    print("watching " + ", ".join(watch.watched))
    sink = open_sink(1.0 if calib else a.steer_scale)
    if not calib and a.steer_scale != 1.0 and isinstance(sink, PadClient):
        sink = ScaledSink(sink, a.steer_scale)
    print(f"gamepad '{DEVICE_NAME}' via {sink.device}. Arm it on the RL driver page (http://<game-pc>:8420/#/ml-driver).")
    arm = ArmClient(server)
    game = combo.split("-", 1)[0]
    from . import gears as G

    start = ac_start.for_drive(a, combo, model, policy, load_pitout(a, combo, model))  # AC: Hotlap launch (#281)
    X.set_handover(start, ex.handover_kmh if ex else None)
    s = Session(policy, source, sink, arm, watch, max_s=a.max_s, engage_s=a.wait_s, interrupt=interrupt, calib=calib, runlog=runlog,
                pitout=start, respond=RS.Watchdog(),
                wiggle=None if a.no_wiggle else RS.Wiggle(),
                gears=G.for_drive(game, a.gears, server),  # AC: the policy has no gears (#357)
                standstill=RS.Standstill() if game == "ac" else None)
    if a.probe:
        from .probe import Probe, parse_plan

        s.probe = Probe(parse_plan(a.probe), a.probe_log, length=policy.line.length)
        print(f"probe: {a.probe} (log {a.probe_log})")
    try:
        s.run()
    finally:
        arm.close(s._status(None, None))
        sink.close()
        watch.close()
        source.close()
    print(f"{'released (the pad daemon keeps the gamepad)' if isinstance(getattr(sink, 'inner', sink), PadClient) else 'gamepad removed'}. {s.reason}")


def load_pitout(a, combo: str, model: Path | None = None):
    """--pit-start: the combo's pit-exit path (pitout.py), or none (it then only starts on the line)."""
    if not getattr(a, "pit_start", False):
        return None
    from . import pitout as P

    f = a.pitout or P.find_pitout(a.models, combo)
    if not f:
        print(f"no {combo}.pitout.json under {a.models}: it can only take over on the racing line (pitout.py extract)")
        return None
    path = P.PitPath.load(f)
    print(f"pit exit {f}: {path.length:.0f} m, hand-over from {path.handover_from:.0f} m, merge {path.meta.get('merge', '?')}")
    po = P.PitOut(path, pit_limit_kmh=a.pit_limit_kmh, car_fit=P.model_fit(model, combo))
    print(f"pit exit steering from {po.steer_source}: {po.fo.gain:.1f} steer per 1/m")
    return po


class ScaledSink:
    """--steer-scale without a calibration, for the pad daemon (which has its own scale)."""

    def __init__(self, inner, scale: float):
        self.inner, self.scale = inner, scale
        self.device = inner.device

    def write(self, steer: float, gas: float, brake: float, buttons: int = 0):
        self.inner.write(float(np.clip(steer * self.scale, -1, 1)), gas, brake, buttons)

    def close(self):
        self.inner.close()


def live_calib_and_log(a, snap: dict, combo: str, model: Path, policy: "Policy", explore: dict | None = None):
    """The game+car's calibration from the server (unless --no-calib) and the
    run log (--run-log). Header: what the page's Runs list shows."""
    from . import calib as C

    st = snap.get("statics") or {}
    game, car = snap.get("game") or "ac", st.get("car") or ""
    cal = None
    if a.arm and not getattr(a, "no_calib", False) and car:
        cal = C.Calibration(C.fetch_calibration(a.server, game, car))
        print(f"calibration for {game} {car}: {cal.describe()}")
        if not cal:
            cal = None
    header = dict(mode="drive" if a.arm else "preview", game=game, track=st.get("track", ""), layout=st.get("track_config", ""), car=car,
                  combo=combo, model=str(model), line_m=round(policy.line.length, 1), calib=cal.d if cal else None)
    if explore:
        header["explore"] = explore
    return cal, C.RunLog(getattr(a, "run_log", None), header)


def cmd_calibrate(a):
    """`drive calibrate`: with the car stopped in the pits and the pad bound, sweep
    each axis and fit how the game answers (calib.calibrate)."""
    realdriver.require()
    from . import calib as C

    snap = json.load(urllib.request.urlopen(a.server.rstrip("/") + "/api/live", timeout=3))
    f = frame_from_snapshot(snap, 0.0)
    bad = C.calibrate_check(f, pad_running())
    st = snap.get("statics") or {}
    header = dict(mode="calibrate", game=snap.get("game") or "ac", track=st.get("track", ""), layout=st.get("track_config", ""), car=st.get("car", ""),
                  combo=f.combo if f else None)
    if bad:
        C.RunLog(a.run_log, header).end(f"refused: {bad}")
        raise SystemExit(f"refusing to calibrate: {bad}")
    interrupt = Interrupt()
    signal.signal(signal.SIGINT, lambda *_: interrupt.set("Ctrl-C"))
    signal.signal(signal.SIGTERM, lambda *_: interrupt.set("stopped"))
    try:
        watch = InputWatch(a.touch_pct)
    except Exception:  # noqa: BLE001 - the wheel is not needed with the car stopped
        watch = None
    source = WsSource(a.server)
    sink = PadClient()
    log = C.RunLog(a.run_log, header, phases=C.CAL_PHASES)
    try:
        why, fit = C.calibrate(source, sink, log, pad_on=True, watch=watch, interrupt=interrupt, check_steer=True)
    finally:
        sink.close()
        source.close()
        if watch:
            watch.close()
    print(f"calibration ended: {why}")
    for line in C.summary(fit):
        print(line)
    if fit:
        print("Use this calibration on the RL driver page to apply it.")


def preview_line(o: Obs, out, f: Frame, bad: str | None) -> str:
    return (f"{o.station:7.1f} m  off {o.offset:+5.2f}  steer {out[0]:+.3f} gas {out[1]:.2f} brake {out[2]:.2f}"
            f"   (you: {f.steer:+.3f} {f.gas:.2f} {f.brake:.2f}){'   would disarm: ' + bad if bad else ''}")


def cmd_replay(a):
    if not a.combo and not a.lap.isdigit():
        raise SystemExit("--lap best needs --combo")
    lap = best_lap(a.db, a.combo) if a.lap == "best" else a.lap
    samples, (game, track, layout, car), lap_id = load_lap(a.db, lap)
    combo = combo_id(game, track, layout, car)
    model = a.model or find_model(a.models, combo)
    data = a.data or find_data(model, combo, a.models)
    policy = load_policy(model, data, combo)
    snaps = list(lap_snapshots(samples, game, track, layout, car))
    s, sink = replay(policy, snaps, max_s=a.max_s, log=print)
    out = dict(lap=lap_id, combo=combo, model=str(model), data=str(data), **replay_summary(s, sink))
    print(json.dumps(out, indent=1))


def cmd_device(a):
    realdriver.require()
    live = json.load(urllib.request.urlopen(a.server.rstrip("/") + "/api/live", timeout=3))
    if live.get("connected"):
        raise SystemExit("a game is live (connected: true): not creating a device now")
    sink = UinputSink()
    try:
        print(f"created '{DEVICE_NAME}' at {sink.device}")
        sink.write(0, 0, 0)
    finally:
        sink.close()
    print("destroyed")


AXES = {"steer": 0, "throttle": 1, "brake": 2}


def sweep(axis: int, t: float, period: float) -> tuple[float, float, float]:
    """One axis moving through its whole range, `period` s per cycle: steer
    left and right from the centre, a pedal from released to full and back."""
    ph = (t % period) / period
    v = math.sin(ph * 2 * math.pi) if axis == 0 else 0.5 - 0.5 * math.cos(ph * 2 * math.pi)
    return (v if axis == 0 else 0.0, v if axis == 1 else 0.0, v if axis == 2 else 0.0)


def bind_axis(a, sink=None, clock=time.monotonic, sleep=time.sleep, stop: Interrupt | None = None):
    """`bind --axis X --seconds N`: sweep one axis through the pad daemon, no
    prompts (the web page's Steering / Throttle / Brakes buttons). Ends after N
    s, or on SIGTERM / Ctrl-C, with the pad back at rest."""
    if sink is None:
        if not pad_running():
            raise SystemExit("the virtual pad is off: turn it on first (and start the game after it)")
        sink = PadClient()
    if stop is None:
        stop = Interrupt()
        signal.signal(signal.SIGINT, lambda *_: stop.set("Ctrl-C"))
        signal.signal(signal.SIGTERM, lambda *_: stop.set("stopped"))
    axis = AXES[a.axis]
    print(f"{a.axis} moving through its range, one cycle every {a.sweep:.0f} s, for {a.seconds:.0f} s: click the binding box in the game now")
    t0 = clock()
    last = -1
    try:
        while not stop.why and clock() - t0 < a.seconds:
            t = clock() - t0
            sink.write(*sweep(axis, t, a.sweep))
            if int(t) != last and int(t) % 5 == 0:
                last = int(t)
                print(f"{a.axis} moving, {a.seconds - t:.0f} s left")
            sleep(1.0 / RATE_HZ)
    finally:
        sink.close()
    print(f"{a.axis} back at rest ({stop.why or 'time up'})")


def cmd_bind(a):
    """Create the gamepad and move one axis at a time, continuously, until Enter:
    no timing race with the game's 'press the control' prompt."""
    import threading

    if a.axis:
        return bind_axis(a)
    sink = open_sink()
    print(f"'{DEVICE_NAME}' via {sink.device}.")
    print("Leave this terminal visible beside the game. For each axis: press Enter here to start it moving,")
    print("then in the game click the control to bind (it is moving the whole time), and when the game has")
    print("picked it up, come back here and press Enter to stop it and go to the next one.")
    try:
        for name, axis in (("STEERING", 0), ("THROTTLE", 1), ("BRAKE", 2)):
            input(f"\n{name}: press Enter to start moving it. ")
            stop = threading.Event()

            def run():
                t0 = time.monotonic()
                while not stop.is_set():
                    sink.write(*sweep(axis, time.monotonic() - t0, a.sweep))
                    time.sleep(1 / RATE_HZ)
                sink.write(0, 0, 0)

            th = threading.Thread(target=run, daemon=True)
            th.start()
            input(f"  {name} is moving (one cycle every {a.sweep:.0f} s). Bind it in the game, then press Enter to stop. ")
            stop.set()
            th.join()
            print("  stopped, back at rest")
        input("\nAll three bound? Save the controls profile in the game, then press Enter to remove the gamepad. ")
    finally:
        sink.close()


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0], formatter_class=argparse.RawDescriptionHelpFormatter, epilog=__doc__.split("Subcommands:")[1])
    sub = ap.add_subparsers(dest="cmd", required=True)

    def common(p, models=True):
        p.add_argument("--server", default="http://localhost:8420")
        if models:
            p.add_argument("--models", type=Path, default=DEFAULT_MODELS, help="where to look for <combo>.rl.pt (newest wins)")
            p.add_argument("--model", type=Path, help="a <combo>.rl.pt")
            p.add_argument("--data", type=Path, help="the dataset dir with <combo>.npz/.json/.edges.json")
            p.add_argument("--combo", help="combo id (default: the game's)")
            p.add_argument("--max-s", type=float, default=DEFAULT_MAX_S, help="hard limit of one drive (s)")

    p = sub.add_parser("live", help="drive (needs --arm and the web switch)")
    common(p)
    p.add_argument("--arm", action="store_true", help="create the gamepad and drive once the web switch is armed")
    p.add_argument("--touch-pct", type=float, default=TOUCH_PCT, help="real axis movement that disarms, %% of its range")
    p.add_argument("--steer-scale", type=float, default=1.0, help="multiply steer before the axis, when the game+car has no calibration")
    p.add_argument("--no-calib", action="store_true", help="ignore the stored calibration for this game+car")
    p.add_argument("--run-log", type=Path, help="write every frame here (JSON lines; the server's Runs list)")
    p.add_argument("--wait-s", type=float, help="once armed, how long to wait for the car to be ready (default --max-s)")
    p.add_argument("--print-hz", type=float, default=30.0, help="dry run: lines printed per second")
    p.add_argument("--pit-start", action="store_true", help="may also start from the pit box / pit lane along the pit-exit path (pitout.py)")
    p.add_argument("--pitout", type=Path, help="a <combo>.pitout.json (default: the newest under --models)")
    p.add_argument("--pit-limit-kmh", type=float, help="pit lane speed cap (default: the path file's)")
    p.add_argument("--no-wiggle", action="store_true", help="skip the steering check (steer +-0.5, half brake) when armed with the car stopped")
    p.add_argument("--gears", choices=("auto", "pad", "off"), default="auto",
                   help="auto: in AC, shift through the pad (A up, X down) unless AC's automatic gearbox is on; pad: always; off: never")
    p.add_argument("--explore-seed", type=int, help="night loop (#357): the episode's seed for --explore-temp")
    p.add_argument("--explore-temp", type=float, help="night loop (#357): correlated action noise, x the base spread (explore.py); with --arm only")
    p.add_argument("--probe", help="#406: probe plan, one mode per lap (probe.py), e.g. brake-max,brake-scale:0.6")
    p.add_argument("--probe-log", type=Path, help="where the probe writes every frame (JSON lines)")
    p.add_argument("--handover-kmh", type=float, help="night loop (#357): hand the launch over to the policy at this speed (at least 40)")
    p.set_defaults(fn=cmd_live)
    p = sub.add_parser("calibrate", help="car stopped in the pits: sweep each axis through the pad and fit the game's response")
    common(p, models=False)
    p.add_argument("--run-log", type=Path, help="write every frame here (JSON lines)")
    p.add_argument("--touch-pct", type=float, default=TOUCH_PCT)
    p.set_defaults(fn=cmd_calibrate)
    p = sub.add_parser("replay", help="a recorded lap from a DB copy into a fake gamepad")
    common(p)
    p.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db")
    p.add_argument("--lap", default="best", help="lap id, or best (with --combo)")
    p.set_defaults(fn=cmd_replay)
    p = sub.add_parser("bind", help="move one axis at a time so the game can bind it")
    p.add_argument("--sweep", type=float, default=3.0, help="seconds per full movement cycle")
    p.add_argument("--axis", choices=sorted(AXES), help="sweep just this axis through the pad daemon, no prompts")
    p.add_argument("--seconds", type=float, default=60.0, help="with --axis: how long to sweep")
    p.set_defaults(fn=cmd_bind)
    p = sub.add_parser("pad", help="hold the gamepad (start before the game) and forward drives to it")
    p.add_argument("--steer-scale", type=float, default=1.0)
    p.set_defaults(fn=cmd_pad)
    p = sub.add_parser("device", help="create the gamepad, print it, remove it (only with no game live)")
    common(p, models=False)
    p.set_defaults(fn=cmd_device)
    a = ap.parse_args(argv)
    a.fn(a)


if __name__ == "__main__":
    main()
