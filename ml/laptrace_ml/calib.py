"""Run logs and the game's response to the virtual pad (#98).

The policy was trained assuming the game turns its steer/throttle/brake into
the car's inputs one to one. EVO's gamepad path may scale, lag, dead-zone or
shape them. This module:

* **RunLog** writes one JSON line per frame of a Preview, a drive or a
  calibration (`--run-log`, given by the server: `<data dir>/mldrive-runs/`):
  where the car is (station, offset, the edges' widths, x/z, speed), what the
  policy asked for (`cs/cg/cb`), what went to the pad (`ps/pg/pb`, after the
  calibration), what the game reports (`gs/gg/gb`), and at the end the stop
  reason plus a fit of the game's response from the frames where the pad was
  driven.
* **fit_axis** fits one axis: lag (cross-correlation), gain and dead zone (a
  line through the responding part), and the shape (a monotone piecewise curve
  of pad value -> game value, steer symmetric).
* **Calibration** is the inverse, applied by drive.py before the pad: for the
  game value the policy wants, the pad value that produces it; plus a lead for
  any lag beyond what sim2 trained with (`LAG_TRAINED_S`).
* **calibrate** (`drive calibrate`) sweeps each axis slowly through the pad
  with the car stopped in the pits, brake held, reading the game's reported
  input from the live telemetry. It refuses unless the car is stationary in
  the pit lane and stops the moment it is not.

Nothing here touches the game other than through the bound virtual pad.
"""

from __future__ import annotations

import json
import math
import time
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Callable, Optional

import numpy as np

RATE = 30.0
MAX_LAG_S = 0.5
# sim2 trained with 0-100 ms of input lag (env.py randomisation): only lead the rest.
LAG_TRAINED_S = 0.10
MAX_LEAD_S = 0.20
KNOTS = np.array([0.0, 0.02, 0.05, 0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0])
RESPOND = 0.02  # game value below this counts as "no response" (dead zone)
MIN_FRAMES = 30
MIN_COVER = 0.5  # the run must have used at least half the axis
MAX_RMS = 0.12
MAX_LOG_FRAMES = 36_000  # 20 minutes at 30 Hz
AXES = ("steer", "gas", "brake")
PAD_KEYS = {"steer": "ps", "gas": "pg", "brake": "pb"}
GAME_KEYS = {"steer": "gs", "gas": "gg", "brake": "gb"}


# ---------------------------------------------------------------- fitting


def resample(t: np.ndarray, *cols: np.ndarray, rate: float = RATE) -> tuple[np.ndarray, ...]:
    """Columns on a uniform `rate` grid (frames arrive unevenly)."""
    t = np.asarray(t, float)
    keep = np.concatenate([[True], np.diff(t) > 1e-6])
    t = t[keep]
    if len(t) < 2:
        return (t, *[np.asarray(c, float)[keep] for c in cols])
    tu = np.arange(t[0], t[-1] + 1e-9, 1.0 / rate)
    return (tu, *[np.interp(tu, t, np.asarray(c, float)[keep]) for c in cols])


def estimate_lag(pad: np.ndarray, game: np.ndarray, rate: float = RATE, max_lag_s: float = MAX_LAG_S) -> float:
    """Seconds by which the game's reading follows the pad: the shift with the
    highest correlation, refined between frames by a parabola."""
    pad, game = np.asarray(pad, float), np.asarray(game, float)
    n = min(len(pad), len(game))
    kmax = min(int(round(max_lag_s * rate)), n // 3)
    if n < 10 or pad.std() < 1e-6 or game.std() < 1e-6:
        return 0.0
    cs = []
    for k in range(kmax + 1):
        a, b = pad[: n - k], game[k:n]
        if a.std() < 1e-9 or b.std() < 1e-9:
            cs.append(-1.0)
            continue
        cs.append(float(np.corrcoef(a, b)[0, 1]))
    cs = np.array(cs)
    k = int(cs.argmax())
    frac = 0.0
    if 0 < k < len(cs) - 1:
        y0, y1, y2 = cs[k - 1], cs[k], cs[k + 1]
        den = y0 - 2 * y1 + y2
        if abs(den) > 1e-12:
            frac = float(np.clip(0.5 * (y0 - y2) / den, -0.5, 0.5))
    return (k + frac) / rate


@dataclass
class AxisFit:
    axis: str
    n: int
    lag_s: float
    gain: float  # game per pad, above the dead zone
    deadzone: float  # pad value below which the game reads ~0
    cover: float  # largest |pad| used
    curve: list  # [[pad, game], ...]: monotone, pad 0..1 (steer: magnitude, symmetric)
    rms: float  # game error of the curve, after the lag
    ok: bool
    note: Optional[str] = None


def local_value(m: np.ndarray, r: np.ndarray, at: float) -> float:
    """The response at `at` from the samples around it: a local line (unbiased
    on a curve, whatever the spread of samples in the bin), else the median."""
    if np.ptp(m) > 0.01 and len(m) >= 6:
        b, a = np.polyfit(m - at, r, 1)
        lo, hi = np.percentile(r, [5, 95])
        return float(np.clip(a, lo, hi))
    return float(np.median(r))


def fit_axis(axis: str, t, pad, game, rate: float = RATE) -> AxisFit:
    """How the game answers one pad axis. steer is fitted on magnitude (left = right)."""
    tu, p, g = resample(np.asarray(t, float), np.asarray(pad, float), np.asarray(game, float), rate=rate)
    signed = axis == "steer"
    if len(tu) < MIN_FRAMES:
        return AxisFit(axis, len(tu), 0.0, 1.0, 0.0, 0.0, [[0.0, 0.0], [1.0, 1.0]], 0.0, False, "too few frames")
    lag = estimate_lag(p, g, rate)
    k = int(round(lag * rate))
    x, y = p[: len(p) - k], g[k:]
    if signed:
        m, r = np.abs(x), np.where(x >= 0, y, -y)
    else:
        m, r = np.clip(x, 0, 1), y
    cover = float(m.max()) if len(m) else 0.0
    # The responding part: a straight line game = gain * (pad - dz).
    hi = max(float(r.max()), 0.0)
    sel = (r > max(RESPOND * 2.5, 0.05 * hi)) & (r < 0.95 * hi) if hi > 0 else np.zeros_like(r, bool)
    if sel.sum() >= 5 and np.ptp(m[sel]) > 0.05:
        gain, b = np.polyfit(m[sel], r[sel], 1)
        dz = float(np.clip(-b / gain, 0.0, 0.5)) if gain > 1e-6 else 0.0
    else:
        gain, dz = (hi / cover if cover > 0 else 1.0), 0.0
    gain = float(gain)
    # The shape: median game value around each knot, monotone.
    pts = []
    edges = np.concatenate([[-1e-9], (KNOTS[1:] + KNOTS[:-1]) / 2, [1.0 + 1e-9]])
    for i, kx in enumerate(KNOTS):
        if kx > cover + 0.05:
            break
        inb = (m > edges[i]) & (m <= edges[i + 1])
        if inb.sum() >= 3:
            pts.append([float(kx), local_value(m[inb], r[inb], float(kx))])
    if not pts or pts[0][0] > 0:
        pts.insert(0, [0.0, 0.0])
    px = np.array([q[0] for q in pts])
    py = np.maximum.accumulate(np.clip([q[1] for q in pts], 0.0, None))
    # Beyond what the run used: the line, up to 1.
    if px[-1] < 1.0:
        ext = float(np.clip(py[-1] + gain * (1.0 - px[-1]), py[-1], max(1.0, py[-1])))
        px, py = np.append(px, 1.0), np.append(py, ext)
    curve = [[round(float(a), 4), round(float(b), 4)] for a, b in zip(px, py)]
    rms = float(np.sqrt(np.mean((np.interp(m, px, py) - r) ** 2)))
    note = None
    if hi < RESPOND * 2.5:
        note = "the game did not move: is the pad bound (GAMEPAD tab) and the game focused?"
    elif cover < MIN_COVER:
        note = f"only {cover:.0%} of the axis was used"
    elif rms > MAX_RMS:
        note = f"noisy: the curve misses by {rms:.2f} on average"
    ok = note is None
    return AxisFit(axis, int(len(m)), round(lag, 4), round(gain, 4), round(dz, 4), round(cover, 3), curve, round(rms, 4), ok, note)


def fit_frames(frames: list[dict], phases: dict[str, str] | None = None) -> dict:
    """Fit every axis from logged frames that drove the pad. With `phases`
    (axis -> phase name), each axis uses only its own phase's frames."""
    out = {}
    for ax in AXES:
        pk, gk = PAD_KEYS[ax], GAME_KEYS[ax]
        fr = [f for f in frames if f.get(pk) is not None and f.get(gk) is not None
              and (phases is None or f.get("ph") == phases.get(ax))]
        if len(fr) < MIN_FRAMES:
            continue
        a = fit_axis(ax, [f["t"] for f in fr], [f[pk] for f in fr], [f[gk] for f in fr])
        out[ax] = asdict(a)
    return out


# ---------------------------------------------------------------- applying


def _inverse(curve: list, want: float) -> float:
    """The pad value (0..1) that makes the game read `want` (0..1) on a monotone curve."""
    if want <= 0:
        return 0.0
    px = np.array([c[0] for c in curve], float)
    py = np.array([c[1] for c in curve], float)
    py = py + np.arange(len(py)) * 1e-7  # strictly increasing for interp
    if want >= py[-1]:
        return 1.0
    return float(np.clip(np.interp(want, py, px), 0.0, 1.0))


class Calibration:
    """The stored fit for one game+car, as drive.py applies it: game value
    wanted -> pad value, axis by axis; axes without a good fit pass through."""

    def __init__(self, d: dict | None):
        self.d = d or {}
        self.axes = {ax: self.d[ax] for ax in AXES if isinstance(self.d.get(ax), dict) and self.d[ax].get("ok") and self.d[ax].get("curve")}
        self.prev: dict[str, float] = {}

    def __bool__(self) -> bool:
        return bool(self.axes)

    def lead_s(self, ax: str) -> float:
        a = self.axes.get(ax)
        return float(np.clip((a or {}).get("lag_s", 0.0) - LAG_TRAINED_S, 0.0, MAX_LEAD_S))

    def one(self, ax: str, want: float, dt: float) -> float:
        a = self.axes.get(ax)
        if a is None:
            return want
        lead = self.lead_s(ax)
        prev = self.prev.get(ax, want)
        self.prev[ax] = want
        if lead > 0 and dt > 0:
            want = want + lead * (want - prev) / dt
        lo = -1.0 if ax == "steer" else 0.0
        want = float(np.clip(want, lo, 1.0))
        v = _inverse(a["curve"], abs(want))
        return math.copysign(v, want) if ax == "steer" else v

    def apply(self, steer: float, gas: float, brake: float, dt: float = 1.0 / RATE) -> tuple[float, float, float]:
        return self.one("steer", steer, dt), self.one("gas", gas, dt), self.one("brake", brake, dt)

    def reset(self):
        self.prev.clear()

    def describe(self) -> str:
        if not self.axes:
            return "none"
        parts = []
        for ax in AXES:
            a = self.axes.get(ax)
            if a:
                parts.append(f"{ax} x{1 / a['gain']:.2f}" if a["gain"] > 1e-6 else ax)
        return ", ".join(parts) + (f" ({self.d['label']})" if self.d.get("label") else "")


def fetch_calibration(server: str, game: str, car: str) -> dict | None:
    """The server's stored calibration for this game+car (GET /api/mldrive/calib), or None."""
    import urllib.parse
    import urllib.request

    q = urllib.parse.urlencode(dict(game=game, car=car))
    try:
        with urllib.request.urlopen(f"{server.rstrip('/')}/api/mldrive/calib?{q}", timeout=3) as r:
            return json.load(r).get("calib")
    except Exception:  # noqa: BLE001 - no calibration is the safe default
        return None


# ---------------------------------------------------------------- run logs


def _r(v, n=4):
    return None if v is None else round(float(v), n)


class RunLog:
    """One JSON object per line: a header, frames, an end line with the fit.
    `RunLog(None)` writes nothing."""

    def __init__(self, path: Path | str | None, header: dict, clock: Callable[[], float] = time.monotonic, phases: dict[str, str] | None = None):
        self.path = Path(path) if path else None
        self.clock = clock
        self.t0 = clock()
        self.phases = phases
        self.f = None
        self.n = 0
        self.kept: list[dict] = []  # frames that drove the pad, for the fit
        self.ended = False
        if self.path:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            self.f = open(self.path, "a", encoding="utf-8")
            self._write(dict(kind="header", started=time.time(), **header))

    def _write(self, d: dict):
        if self.f:
            self.f.write(json.dumps(d, separators=(",", ":")) + "\n")

    def frame(self, f=None, o=None, cmd=None, pad=None, engaged: bool = False, phase: str | None = None, t: float | None = None):
        """f: drive.Frame, o: drive.Obs, cmd/pad: (steer, gas, brake) or None."""
        if self.n >= MAX_LOG_FRAMES:
            return
        t = (self.clock() if t is None else t) - self.t0
        d = dict(t=round(t, 3))
        if o is not None:
            d.update(st=_r(o.station, 2), off=_r(o.offset, 3), wl=_r(o.width_left, 2), wr=_r(o.width_right, 2))
        if f is not None:
            d.update(x=_r(f.x, 2), z=_r(f.z, 2), v=_r(f.speed_kmh, 2), gs=_r(f.steer), gg=_r(f.gas), gb=_r(f.brake))
            if getattr(f, "gear", None) is not None:
                d.update(gr=int(f.gear), rpm=round(float(f.rpm)))
        if cmd is not None:
            d.update(cs=_r(cmd[0]), cg=_r(cmd[1]), cb=_r(cmd[2]))
        if pad is not None:
            d.update(ps=_r(pad[0]), pg=_r(pad[1]), pb=_r(pad[2]))
        d["e"] = 1 if engaged else 0
        if phase:
            d["ph"] = phase
        self._write(d)
        self.n += 1
        if pad is not None and f is not None:
            self.kept.append(d)
        if self.f and self.n % 30 == 0:
            self.f.flush()

    def fit(self) -> dict:
        return fit_frames(self.kept, self.phases) if len(self.kept) >= MIN_FRAMES else {}

    def end(self, reason: str | None, **extra) -> dict:
        """The end line: why it stopped, frames, the fit. Once."""
        if self.ended:
            return {}
        self.ended = True
        fit = self.fit()
        self._write(dict(kind="end", reason=reason or "stopped", frames=self.n, seconds=round(self.clock() - self.t0, 2), fit=fit or None, **extra))
        if self.f:
            self.f.close()
            self.f = None
        return fit


def read_log(path: Path) -> tuple[dict, list[dict], dict | None]:
    """(header, frames, end line or None)."""
    header, frames, end = {}, [], None
    for line in Path(path).read_text().splitlines():
        try:
            d = json.loads(line)
        except ValueError:
            continue
        k = d.get("kind")
        if k == "header":
            header = d
        elif k == "end":
            end = d
        else:
            frames.append(d)
    return header, frames, end


# ---------------------------------------------------------------- calibrate (car stopped in the pits)

STILL_KMH = 1.0  # to start
ABORT_KMH = 2.0  # while sweeping
STALE_S = 0.5
COUNTDOWN_S = 5.0
CAL_PHASES = {"steer": "steer", "gas": "gas", "brake": "brake"}
STEP_LEVELS = {
    "steer": [0.5, -0.3, 0.8, -0.7, 0.2, -0.9, 0.4, -0.1, 0.0],
    "gas": [0.3, 0.7, 0.1, 0.9, 0.5, 0.2, 0.0],
    "brake": [0.3, 0.7, 0.1, 0.9, 0.5, 0.2, 0.0],
}
RAMP_S = 6.0  # one slow cycle
RAMPS = 2
STEP_S = 0.6


def calibrate_check(f, pad_on: bool = True) -> str | None:
    """Why calibration must not start (or go on), or None. f: drive.Frame."""
    if not pad_on:
        return "the virtual pad is off: turn it on (before the game starts) and bind it"
    if f is None:
        return "the game is not sending telemetry: start a practice session and stop in the pits"
    if f.status != 2:
        return {1: "the game is in a replay", 3: "the game is paused"}.get(f.status, "the game is not live")
    if not f.in_pit:
        return "the car is not in the pits: stop in the pit lane first"
    if f.speed_kmh > STILL_KMH:
        return f"the car is moving ({f.speed_kmh:.0f} km/h): stop in the pits first"
    return None


def sweep_value(axis: str, t: float) -> float | None:
    """The pad value of one axis at `t` s into its sweep, None once done: slow
    ramps through the whole range (the curve), then steps (the lag)."""
    ramp = RAMP_S * RAMPS
    if t < ramp:
        ph = (t % RAMP_S) / RAMP_S
        if axis == "steer":
            return float(np.interp(ph, [0, 0.25, 0.75, 1], [0, 1, -1, 0]))
        return float(np.interp(ph, [0, 0.5, 1], [0, 1, 0]))
    i = int((t - ramp) / STEP_S)
    levels = STEP_LEVELS[axis]
    return levels[i] if i < len(levels) else None


def sweep_cmd(axis: str, v: float) -> tuple[float, float, float]:
    """steer and throttle sweep with the brake held; the brake sweeps alone."""
    if axis == "steer":
        return (v, 0.0, 1.0)
    if axis == "gas":
        return (0.0, v, 1.0)
    return (0.0, 0.0, v)


def calibrate(source, sink, log: RunLog, *, pad_on: bool = True, watch=None, clock=time.monotonic, sleep=time.sleep,
              interrupt=None, say: Callable[[str], None] = print, countdown_s: float = COUNTDOWN_S,
              check_steer: bool = False) -> tuple[str, dict]:
    """Sweep steer, throttle, brake in turn; returns (why it ended, fit).
    `check_steer`: first the steering check (respond.wiggle_check, #220): a
    steer the game does not follow ends it there, with what to check.
    Stops (throttle off, brake held, then rest) the moment the car is not
    stationary in the pits, telemetry goes stale, or the wheel is touched."""
    from .drive import release

    f = source.next(timeout=1.0)
    bad = calibrate_check(f, pad_on)
    if bad:
        log.end(f"refused: {bad}")
        return f"refused: {bad}", {}
    reason = None
    last_t = clock()
    try:
        say(f"click into the game: sweeping starts in {countdown_s:.0f} s (brake held)")
        end = clock() + countdown_s
        while clock() < end and not (interrupt and interrupt.why):
            sink.write(0.0, 0.0, 1.0)
            g = source.next(timeout=1.0 / RATE)
            if g is not None:
                f, last_t = g, g.t
            sleep(1.0 / RATE)
        if check_steer and not (interrupt and interrupt.why):
            from .respond import wiggle_check

            bad, note = wiggle_check(source, sink, clock)
            if note:
                say(note)
            reason = bad
        for axis in AXES:
            if reason or (interrupt and interrupt.why):
                break
            say(f"{axis}: sweeping")
            t0 = clock()
            while True:
                # As the drive does: a frame arrives, then the pad is written and
                # logged with it, so the game's reading in a frame shows commands
                # from earlier frames and the lag is frames between the two.
                if interrupt and interrupt.why:
                    reason = interrupt.why
                    break
                g = source.next(timeout=1.0 / RATE)
                now = clock()
                if g is None:
                    if now - last_t > STALE_S:
                        reason = f"no telemetry for {now - last_t:.1f} s"
                        break
                    continue
                f, last_t = g, g.t
                if not f.in_pit:
                    reason = "the car left the pits"
                elif f.speed_kmh > ABORT_KMH:
                    reason = f"the car moved ({f.speed_kmh:.1f} km/h)"
                elif f.status != 2:
                    reason = "the game is not live"
                elif watch is not None and getattr(watch, "hit", lambda: None)():
                    reason = f"real input: {watch.hit()}"
                if reason:
                    break
                v = sweep_value(axis, now - t0)
                if v is None:
                    break
                cmd = sweep_cmd(axis, v)
                sink.write(*cmd)
                log.frame(f, None, cmd, cmd, engaged=True, phase=CAL_PHASES[axis], t=f.t)
            if not reason:
                say(f"{axis}: done")
    except KeyboardInterrupt:
        reason = "Ctrl-C"
    finally:
        release(sink, clock, sleep)
    why = reason or (interrupt.why if interrupt and interrupt.why else None) or "done"
    fit = log.end(why)
    return why, fit


def summary(fit: dict) -> list[str]:
    out = []
    for ax in AXES:
        a = fit.get(ax)
        if not a:
            out.append(f"{ax}: no data")
            continue
        s = f"{ax}: gain {a['gain']:.2f}, dead zone {a['deadzone']:.2f}, lag {a['lag_s'] * 1000:.0f} ms, error {a['rms']:.3f}"
        out.append(s + ("" if a["ok"] else f"  (not used: {a['note']})"))
    return out


def main(argv=None):
    """Refit a run log: python -m laptrace_ml.calib <run.jsonl>"""
    import argparse

    ap = argparse.ArgumentParser(description="fit the game's response from a run log")
    ap.add_argument("log", type=Path)
    a = ap.parse_args(argv)
    header, frames, _ = read_log(a.log)
    phases = CAL_PHASES if header.get("mode") == "calibrate" else None
    fit = fit_frames([f for f in frames if f.get("ps") is not None], phases)
    print("\n".join(summary(fit)))
    print(json.dumps(fit))


if __name__ == "__main__":
    main()
