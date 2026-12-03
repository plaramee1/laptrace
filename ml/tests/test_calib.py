"""calib.py on synthetic game responses: gain, lag, dead zone, curve; the
inverse drive.py applies; the Calibrate sweep against a fake game; run logs.

Run from ml/:  python -m unittest tests.test_calib -v
"""

from __future__ import annotations

import json
import math
import sys
import tempfile
import unittest
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))

from laptrace_ml import calib as C  # noqa: E402
from laptrace_ml import drive as D  # noqa: E402

R = C.RATE


def signal_(n=900, steer=True, seed=0):
    """A pad signal that covers the axis: slow sweeps plus steps."""
    t = np.arange(n) / R
    rng = np.random.default_rng(seed)
    ramp = np.sin(2 * np.pi * t / 6.0) if steer else 0.5 - 0.5 * np.cos(2 * np.pi * t / 6.0)
    steps = np.repeat(rng.uniform(-1 if steer else 0, 1, n // 18 + 1), 18)[:n]
    return t, np.where(t < t[-1] / 2, ramp, steps)


def delay(x, k):
    return np.concatenate([np.full(k, x[0]), x[: len(x) - k]]) if k else x


def dz_gain(x, dz, gain):
    return np.sign(x) * np.clip((np.abs(x) - dz) * gain, 0, 1)


class FitTest(unittest.TestCase):
    def test_gain(self):
        t, p = signal_()
        f = C.fit_axis("steer", t, p, 0.8 * p)
        self.assertTrue(f.ok, f.note)
        self.assertAlmostEqual(f.gain, 0.8, delta=0.02)
        self.assertLess(f.deadzone, 0.01)
        self.assertLess(f.lag_s, 0.01)
        self.assertLess(f.rms, 0.02)

    def test_lag(self):
        t, p = signal_()
        for k in (2, 4, 9):
            f = C.fit_axis("steer", t, p, delay(p, k))
            self.assertAlmostEqual(f.lag_s, k / R, delta=0.5 / R, msg=f"{k} frames")
            self.assertAlmostEqual(f.gain, 1.0, delta=0.03)

    def test_lag_is_found_between_frames(self):
        t = np.arange(900) / R
        p = np.sin(2 * np.pi * t / 2.0)
        g = np.sin(2 * np.pi * (t - 0.05) / 2.0)  # 1.5 frames
        self.assertAlmostEqual(C.estimate_lag(p, g), 0.05, delta=0.012)

    def test_deadzone(self):
        t, p = signal_(steer=False)
        g = dz_gain(p, 0.1, 1 / 0.9)
        f = C.fit_axis("gas", t, p, g)
        self.assertTrue(f.ok, f.note)
        self.assertAlmostEqual(f.deadzone, 0.1, delta=0.015)
        self.assertAlmostEqual(f.gain, 1 / 0.9, delta=0.03)
        # The curve is flat through the dead zone.
        cx, cy = np.array(f.curve).T
        self.assertLess(np.interp(0.05, cx, cy), 0.02)

    def test_curve(self):
        t, p = signal_(steer=False)
        f = C.fit_axis("brake", t, p, p**2)
        self.assertTrue(f.ok, f.note)
        cx, cy = np.array(f.curve).T
        self.assertAlmostEqual(np.interp(0.5, cx, cy), 0.25, delta=0.03)
        self.assertAlmostEqual(np.interp(0.9, cx, cy), 0.81, delta=0.03)
        self.assertTrue(np.all(np.diff(cy) >= 0), "monotone")

    def test_steer_is_symmetric(self):
        t, p = signal_()
        f = C.fit_axis("steer", t, p, np.sign(p) * np.abs(p) ** 1.5)
        cx, cy = np.array(f.curve).T
        self.assertAlmostEqual(np.interp(0.5, cx, cy), 0.5**1.5, delta=0.03)

    def test_all_at_once(self):
        t, p = signal_(seed=3)
        g = delay(dz_gain(p, 0.06, 0.9), 5)
        f = C.fit_axis("steer", t, p, g)
        self.assertTrue(f.ok, f.note)
        self.assertAlmostEqual(f.lag_s, 5 / R, delta=0.5 / R)
        self.assertAlmostEqual(f.deadzone, 0.06, delta=0.02)
        self.assertAlmostEqual(f.gain, 0.9, delta=0.04)

    def test_no_response_and_small_cover_are_not_used(self):
        t, p = signal_()
        f = C.fit_axis("steer", t, p, np.zeros_like(p))
        self.assertFalse(f.ok)
        self.assertIn("did not move", f.note)
        f = C.fit_axis("steer", t, 0.2 * p, 0.2 * p)
        self.assertFalse(f.ok)
        self.assertIn("20%", f.note)
        f = C.fit_axis("steer", t[:10], p[:10], p[:10])
        self.assertFalse(f.ok)

    def test_noisy_response_is_not_used(self):
        t, p = signal_()
        g = p + np.random.default_rng(1).normal(0, 0.3, len(p))
        self.assertFalse(C.fit_axis("steer", t, p, g).ok)


class InverseTest(unittest.TestCase):
    def cal(self, game, lag_frames=0, axes=("steer", "gas", "brake")):
        d = {}
        for ax in axes:
            t, p = signal_(steer=ax == "steer")
            g = game(p)
            d[ax] = vars(C.fit_axis(ax, t, p, delay(g, lag_frames)))
        return C.Calibration(d)

    def test_round_trip_gain_deadzone_curve(self):
        def game(p):
            return np.sign(p) * np.clip((np.abs(p) - 0.08) / 0.92, 0, 1) ** 1.3 * 0.9

        cal = self.cal(game)
        self.assertTrue(cal)
        for want in (0.0, 0.1, 0.3, 0.5, 0.8):
            for ax in ("steer", "gas"):
                pad = cal.one(ax, want, 1 / R)
                self.assertAlmostEqual(float(game(np.array([pad]))[0]), want, delta=0.03, msg=f"{ax} {want}")
            pad = cal.one("steer", -want, 1 / R)
            self.assertAlmostEqual(float(game(np.array([pad]))[0]), -want, delta=0.03)
        # Past what the game can give: full pad.
        self.assertEqual(cal.one("gas", 0.99, 1 / R), 1.0)
        self.assertEqual(cal.one("gas", 0.0, 1 / R), 0.0)

    def test_lag_within_training_gets_no_lead_beyond_gets_some(self):
        cal = self.cal(lambda p: p, lag_frames=2)  # 67 ms: sim2 trained with up to 100 ms
        self.assertEqual(cal.lead_s("steer"), 0.0)
        cal = self.cal(lambda p: p, lag_frames=6)  # 200 ms
        self.assertAlmostEqual(cal.lead_s("steer"), 0.1, delta=0.02)
        cal.reset()
        cal.one("steer", 0.0, 1 / R)
        led = cal.one("steer", 0.1, 1 / R)  # +3 /s ramp, led by 0.1 s
        self.assertAlmostEqual(led, 0.1 + 0.1 * 3.0, delta=0.06)

    def test_bad_axes_pass_through(self):
        t, p = signal_()
        d = dict(steer=vars(C.fit_axis("steer", t, p, np.zeros_like(p))), gas=vars(C.fit_axis("gas", t, np.abs(p), 0.5 * np.abs(p))))
        cal = C.Calibration(d)
        self.assertEqual(cal.one("steer", 0.3, 1 / R), 0.3)
        self.assertAlmostEqual(cal.one("gas", 0.25, 1 / R), 0.5, delta=0.03)
        self.assertIn("gas x2.0", cal.describe())
        self.assertFalse(C.Calibration(None))
        self.assertEqual(C.Calibration({}).describe(), "none")


# ---------------------------------------------------------------- calibrate against a fake game


class FakeGame:
    """The game: reads the pad with `lag` s delay (0.09: the write three frames back, 0.1 s) through a dead zone and gain;
    the car stands still in the pits until `moves_at` (clock time)."""

    def __init__(self, clock, lag=0.09, dz=0.05, gain=0.8, in_pit=True, speed=0.0, moves_at=math.inf):
        self.clock, self.lag, self.dz, self.gain = clock, lag, dz, gain
        self.in_pit, self.speed, self.moves_at = in_pit, speed, moves_at
        self.writes = [(clock() - 10, 0.0, 0.0, 0.0)]

    def write(self, s, g, b):
        self.writes.append((self.clock(), s, g, b))

    def resp(self, v):
        return math.copysign(min(max(abs(v) - self.dz, 0.0) * self.gain, 1.0), v)

    def next(self, timeout):
        self.clock.sleep(1 / R)
        now = self.clock()
        w = next(w for w in reversed(self.writes) if w[0] <= now - self.lag)
        v = 5.0 if now >= self.moves_at else self.speed
        return D.Frame(t=now, age_ms=10, status=2, in_pit=self.in_pit, x=0.0, z=0.0, speed_kmh=v, yaw_rate=0.0, tyres_out=0,
                       combo="evo-x-default-car", steer=self.resp(w[1]), gas=self.resp(w[2]), brake=self.resp(w[3]))


def frame(**kw):
    d = dict(t=0.0, age_ms=10, status=2, in_pit=True, x=0.0, z=0.0, speed_kmh=0.0, yaw_rate=0.0, tyres_out=0, combo="c")
    d.update(kw)
    return D.Frame(**d)


class CalibrateTest(unittest.TestCase):
    def test_refuses_unless_stationary_in_the_pits(self):
        self.assertIsNone(C.calibrate_check(frame()))
        self.assertIn("pad is off", C.calibrate_check(frame(), pad_on=False))
        self.assertIn("not sending", C.calibrate_check(None))
        self.assertIn("not in the pits", C.calibrate_check(frame(in_pit=False)))
        self.assertIn("moving (12 km/h)", C.calibrate_check(frame(speed_kmh=12.0)))
        self.assertIn("paused", C.calibrate_check(frame(status=3)))

    def run_cal(self, game_kw=None, **kw):
        clock = D.FakeClock()
        game = FakeGame(clock, **(game_kw or {}))
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "cal.jsonl"
            log = C.RunLog(path, dict(mode="calibrate", game="evo", car="car"), clock=clock, phases=C.CAL_PHASES)
            why, fit = C.calibrate(game, game, log, clock=clock, sleep=clock.sleep, say=lambda m: None, countdown_s=1.0, **kw)
            header, frames, end = C.read_log(path)
        return why, fit, game, header, frames, end

    def test_sweeps_and_fits_every_axis(self):
        why, fit, game, header, frames, end = self.run_cal()
        self.assertEqual(why, "done")
        self.assertEqual(header["mode"], "calibrate")
        self.assertEqual(end["reason"], "done")
        for ax in C.AXES:
            a = fit[ax]
            self.assertTrue(a["ok"], (ax, a["note"]))
            self.assertAlmostEqual(a["lag_s"], 0.1, delta=0.02, msg=ax)
            self.assertAlmostEqual(a["deadzone"], 0.05, delta=0.02, msg=ax)
            self.assertAlmostEqual(a["gain"], 0.8, delta=0.04, msg=ax)
        self.assertEqual(end["fit"]["steer"]["axis"], "steer")
        # The brake was held through the steer and throttle sweeps, and it ends at rest.
        self.assertTrue(all(f["pb"] == 1.0 for f in frames if f.get("ph") in ("steer", "gas")))
        self.assertEqual(game.writes[-1][1:], (0.0, 0.0, 0.0))
        self.assertEqual({f["ph"] for f in frames}, {"steer", "gas", "brake"})

    def test_refuses_on_the_track_or_moving(self):
        why, fit, game, _, frames, end = self.run_cal(dict(in_pit=False))
        self.assertTrue(why.startswith("refused: the car is not in the pits"))
        self.assertEqual(fit, {})
        self.assertEqual(len(game.writes), 1, "nothing sent to the pad")
        self.assertEqual(end["reason"], why)
        why, *_ = self.run_cal(dict(speed=30.0))
        self.assertIn("moving", why)

    def test_stops_when_the_car_moves(self):
        clock0 = D.FakeClock().t
        why, fit, game, _, frames, _ = self.run_cal(dict(moves_at=clock0 + 4.0))
        self.assertIn("the car moved", why)
        # Released: brake held, then rest.
        self.assertEqual(game.writes[-1][1:], (0.0, 0.0, 0.0))
        self.assertEqual(game.writes[-2][1:], (0.0, 0.0, 1.0))

    def test_stops_on_stop(self):
        stop = D.Interrupt()
        stop.set("stopped")
        why, *_ = self.run_cal(interrupt=stop)
        self.assertEqual(why, "stopped")


# ---------------------------------------------------------------- the drive's run log


class RunLogTest(unittest.TestCase):
    def test_a_replayed_drive_writes_its_log_and_applies_the_calibration(self):
        import test_drive as TD

        t, p = signal_()
        cal = C.Calibration(dict(steer=vars(C.fit_axis("steer", t, p, 0.5 * p))))
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "run.jsonl"
            clock = D.FakeClock()
            log = C.RunLog(path, dict(mode="drive", game="ac", car="test_car", line_m=628.0), clock=clock)
            sink = D.FakeSink(clock)
            s = D.Session(TD.toy_policy(), D.ReplaySource(TD.snaps(laps=0.5), clock), sink, D.FakeArm(clock, clock() + 0.5),
                          D.FakeWatch(clock), clock=clock, sleep=clock.sleep, log=lambda m: None, calib=cal, runlog=log, max_s=5.0)
            s.run()
            header, frames, end = C.read_log(path)
        self.assertEqual(header["mode"], "drive")
        self.assertEqual(end["reason"], s.reason)
        self.assertEqual(end["driven"], s.driven)
        driven = [f for f in frames if f["e"]]
        self.assertEqual(len(driven), s.driven)
        self.assertGreater(len(frames), len(driven), "waiting frames are logged too")
        f = driven[10]
        for k in ("st", "off", "wl", "wr", "x", "z", "v", "cs", "ps", "gs"):
            self.assertIn(k, f)
        # The pad gets twice the steer the policy wants (the game halves it).
        self.assertAlmostEqual(f["ps"], np.clip(2 * f["cs"], -1, 1), delta=0.02)
        self.assertAlmostEqual(sink.writes[10][1], f["ps"], places=3)  # what reached the pad
        self.assertTrue(s.arm.reports[-1]["calib"].startswith("steer x2.0"))

    def test_preview_frames_and_cap(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "p.jsonl"
            clock = D.FakeClock()
            log = C.RunLog(path, dict(mode="preview"), clock=clock)
            for i in range(5):
                clock.sleep(1 / R)
                log.frame(frame(steer=0.1), None, (0.2, 0.5, 0.0), None, t=clock())
            log.end("SIGTERM")
            self.assertEqual(log.end("again"), {}, "once")
            header, frames, end = C.read_log(path)
            self.assertEqual(len(frames), 5)
            self.assertNotIn("ps", frames[0])
            self.assertEqual(frames[0]["cs"], 0.2)
            self.assertEqual(end["reason"], "SIGTERM")
            self.assertIsNone(end["fit"])
        log = C.RunLog(None, {})
        log.n = C.MAX_LOG_FRAMES
        log.frame(frame(), None)
        self.assertEqual(log.n, C.MAX_LOG_FRAMES)

    def test_refit_cli(self):
        t, p = signal_()
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "r.jsonl"
            lines = [json.dumps(dict(kind="header", mode="drive"))]
            lines += [json.dumps(dict(t=float(a), ps=float(b), gs=float(0.7 * b))) for a, b in zip(t, p)]
            path.write_text("\n".join(lines) + "\n")
            import io
            from contextlib import redirect_stdout

            out = io.StringIO()
            with redirect_stdout(out):
                C.main([str(path)])
        self.assertIn("steer: gain 0.70", out.getvalue())


if __name__ == "__main__":
    unittest.main()
