"""Is the pad reaching the game (respond.py) and which model drives (models.py), #220.

The fixtures are tonight's 9 armed EVO Kyalami / Ferrari 296 GT3 drives
(the game PC, ~/.local/share/laptrace/mldrive-runs/20261203T0058*..010544*), trimmed to
a second before the take-over and the driven frames, with only the columns
the watchdog reads. The game's steer never followed the pad in any of them.
"""

from __future__ import annotations

import json
import math
import os
import tempfile
import time
import unittest
from pathlib import Path

import numpy as np

from laptrace_ml import calib as C
from laptrace_ml import drive as D
from laptrace_ml import models as M
from laptrace_ml import respond as RS

FIX = Path(__file__).parent / "fixtures" / "evo-kyalami-20261203"
# The drives in which the policy asked for real steering (|steer| >= 0.3).
STEERED = {"20261203T010024-873", "20261203T010446-468", "20261203T010516-803", "20261203T010544-521"}


def frames(name: str) -> list[dict]:
    return [d for d in map(json.loads, (FIX / f"{name}.jsonl").read_text().splitlines()) if "kind" not in d]


def header(name: str) -> dict:
    return json.loads((FIX / f"{name}.jsonl").read_text().splitlines()[0])


class RealRuns(unittest.TestCase):
    def test_each_unanswered_steer_stops_within_a_second(self):
        for p in sorted(FIX.glob("*.jsonl")):
            at, why, facts = RS.replay_log(p)
            with self.subTest(run=p.stem):
                if p.stem in STEERED:
                    self.assertIsNotNone(why)
                    self.assertTrue(why.startswith(RS.not_reaching("steer")), why)
                    first = facts["first_steer_s"]
                    self.assertIsNotNone(first)
                    self.assertGreaterEqual(at, first)
                    self.assertLess(at - first, 1.0, f"stopped {at - first:.2f} s after the first unanswered steer")
                else:
                    # Small steer only (pit box, early laps): nothing to judge, and the
                    # pit box ignoring throttle is not a binding fault.
                    self.assertIsNone(why, why)

    def test_the_010544_run_is_not_stopped_before_it_takes_over(self):
        name = "20261203T010544-521"
        fr = frames(name)
        w = RS.Watchdog()
        stopped = None
        for d in fr:
            if not d.get("e"):
                continue  # the driver driving to the line: the drive never feeds these
            why = w.step(d["t"], (d["cs"], d["cg"], d["cb"]), (d["gs"], d["gg"], d["gb"]), d["v"])
            if why:
                stopped = d
                break
        engaged = next(d for d in fr if d.get("e"))
        first = next(d for d in fr if d.get("e") and abs(d["cs"]) >= 0.3)
        self.assertIsNotNone(stopped)
        self.assertGreater(stopped["t"], engaged["t"] + 3.0, "it drove its first 3.6 s with small steer")
        self.assertLess(stopped["t"] - first["t"], 1.0)
        # It went off the track at the end of the log (6.1 s): the watchdog is earlier.
        self.assertLess(stopped["t"], fr[-1]["t"] - 1.5)

    def test_throttle_reached_the_game(self):
        """Throttle did follow on the track: no false throttle or brake stop on any run."""
        for p in sorted(FIX.glob("*.jsonl")):
            w = RS.Watchdog(axes=("gas", "brake"))
            for d in frames(p.stem):
                if d.get("e"):
                    self.assertIsNone(w.step(d["t"], (d["cs"], d["cg"], d["cb"]), (d["gs"], d["gg"], d["gb"]), d["v"]), p.stem)


class WatchdogRules(unittest.TestCase):
    def run_axis(self, cmd, game, speed=50.0, dt=1 / 30, n=60, axes=("steer", "gas", "brake")):
        w = RS.Watchdog(axes=axes)
        for i in range(n):
            why = w.step(i * dt, cmd(i), game(i), speed)
            if why:
                return i * dt, why
        return None, None

    def test_steer_that_follows_with_lag_is_fine(self):
        cmd = lambda i: (0.5 * math.sin(i / 10), 0.5, 0.0)
        game = lambda i: (0.5 * math.sin(max(i - 4, 0) / 10), 0.5, 0.0)  # 130 ms late
        self.assertEqual(self.run_axis(cmd, game, n=300), (None, None))

    def test_steer_not_followed(self):
        at, why = self.run_axis(lambda i: (-0.6, 0.5, 0.0), lambda i: (0.0, 0.5, 0.0))
        self.assertAlmostEqual(at, RS.HOLD_S["steer"], delta=0.04)
        self.assertIn("steering is not reaching the game: check the GAMEPAD tab steer binding", why)
        self.assertIn("wheel is not also bound to steering", why)
        self.assertIn("asked -0.60", why)

    def test_steer_the_wrong_way_is_not_following(self):
        at, why = self.run_axis(lambda i: (0.6, 0.5, 0.0), lambda i: (-0.3, 0.5, 0.0))
        self.assertIsNotNone(why)

    def test_small_steer_is_not_judged(self):
        self.assertEqual(self.run_axis(lambda i: (0.2, 0.5, 0.0), lambda i: (0.0, 0.5, 0.0)), (None, None))

    def test_throttle_and_brake(self):
        _, why = self.run_axis(lambda i: (0.0, 0.8, 0.0), lambda i: (0.0, 0.0, 0.0))
        self.assertTrue(why.startswith("throttle is not reaching the game"), why)
        _, why = self.run_axis(lambda i: (0.0, 0.0, 0.7), lambda i: (0.0, 0.0, 0.02))
        self.assertTrue(why.startswith("brake is not reaching the game"), why)

    def test_stopped_car_or_game_holding_is_not_judged(self):
        # EVO's pit box: 0 km/h, throttle ignored; or the game forcing the brake on.
        self.assertEqual(self.run_axis(lambda i: (0.6, 1.0, 0.0), lambda i: (0.0, 0.0, 0.0), speed=0.0), (None, None))
        self.assertEqual(self.run_axis(lambda i: (0.6, 1.0, 0.0), lambda i: (0.0, 0.0, 1.0)), (None, None))


# ---------------------------------------------------------------- the drive loop


def stopped_snaps(n=150):
    """A car standing on the ring's line (for the wiggle)."""
    return [dict(game="ac", connected=True, age_ms=12, statics=dict(track="test_ring", track_config="", car="test_car"),
                 physics=dict(speed_kmh=0.0, gas=0.0, brake=0.0, steer=0.0, tyres_out=0, angular_vel=[0, 0, 0]),
                 graphics=dict(status=2, is_in_pit=0, coords=[100.0, 0.0, 0.0])) for _ in range(n)]


class FollowingGame:
    """ReplaySource edit: the game reports the pad's last command (`steer_gain` of the steer)."""

    def __init__(self, sink_ref, steer_gain=1.0, brake=True):
        self.sink_ref, self.steer_gain, self.brake = sink_ref, steer_gain, brake

    def __call__(self, i, f):
        w = self.sink_ref[0].writes
        if w:
            f.steer = w[-1][1] * self.steer_gain
            f.gas = w[-1][2]
            f.brake = w[-1][3] if self.brake else 0.0
        return f


def run_session(snaps, steer_gain, brake=True, **kw):
    from test_drive import toy_policy

    clock = D.FakeClock()
    sink = D.FakeSink(clock)
    edit = FollowingGame([sink], steer_gain, brake)
    s = D.Session(toy_policy(), D.ReplaySource(snaps, clock, edit), sink, D.FakeArm(clock, clock() + 0.2), D.FakeWatch(clock),
                  clock=clock, sleep=clock.sleep, log=lambda m: None, max_s=4, **kw)
    s.run()
    return s, sink


class SessionHooks(unittest.TestCase):
    def test_drive_stops_when_steer_does_not_reach_the_game(self):
        from test_drive import snaps, toy_policy

        p = toy_policy()
        p.act_raw = lambda h: np.array([5.0, 0.0, -2.0])  # steer_sd 0.1 -> 0.5 (lock)
        clock = D.FakeClock()
        sink = D.FakeSink(clock)
        s = D.Session(p, D.ReplaySource(snaps(), clock, FollowingGame([sink], 0.0)), sink, D.FakeArm(clock, clock() + 0.2), D.FakeWatch(clock),
                      clock=clock, sleep=clock.sleep, log=lambda m: None, max_s=4, respond=RS.Watchdog())
        s.run()
        self.assertTrue(s.reason.startswith(RS.not_reaching("steer")), s.reason)
        self.assertLess(s.driven / D.RATE_HZ, 1.0)
        self.assertEqual(sink.writes[-1][1:], (0.0, 0.0, 0.0))  # released
        # The same with a game that follows: drives to the end.
        clock = D.FakeClock()
        sink = D.FakeSink(clock)
        s = D.Session(p, D.ReplaySource(snaps(), clock, FollowingGame([sink], 1.0)), sink, D.FakeArm(clock, clock() + 0.2), D.FakeWatch(clock),
                      clock=clock, sleep=clock.sleep, log=lambda m: None, max_s=4, respond=RS.Watchdog())
        s.run()
        self.assertNotIn("not reaching", s.reason)

    def test_wiggle_before_taking_over(self):
        s, sink = run_session(stopped_snaps(), steer_gain=1.0, wiggle=RS.Wiggle())
        self.assertTrue(s.wiggle.passed, s.wiggle.note)
        steer = [w[1] for w in sink.writes]
        self.assertIn(RS.WIGGLE_STEER, steer)
        self.assertIn(-RS.WIGGLE_STEER, steer)
        self.assertTrue(all(w[2] == 0.0 for w in sink.writes), "no throttle while checking")
        self.assertEqual(s.driven, 0, "a stopped car is never taken over on the line")

    def test_wiggle_fails_when_steer_does_not_follow(self):
        s, sink = run_session(stopped_snaps(), steer_gain=0.0, wiggle=RS.Wiggle())
        self.assertTrue(s.reason.startswith(RS.not_reaching("steer")), s.reason)
        self.assertIn("steering check", s.reason)
        self.assertEqual(sink.writes[-1][1:], (0.0, 0.0, 0.0))

    def test_wiggle_skipped_when_the_game_ignores_the_pad(self):
        # EVO's pit box: nothing the pad sends is read, the brake neither.
        s, _ = run_session(stopped_snaps(), steer_gain=0.0, brake=False, wiggle=RS.Wiggle())
        self.assertNotIn("not reaching", s.reason)
        self.assertIn("skipped", s.wiggle.note)

    def test_no_wiggle_on_a_moving_car(self):
        from test_drive import snaps

        s, sink = run_session(snaps(), steer_gain=1.0, wiggle=RS.Wiggle())
        self.assertIsNone(s.wiggle.t0)
        self.assertGreater(s.driven, 0)


class CalibrateCheck(unittest.TestCase):
    def test_calibrate_stops_on_the_steering_check(self):
        from test_calib import FakeGame

        class Game(FakeGame):
            steer_ok = True

            def next(self, timeout):
                f = super().next(timeout)
                if f is not None and not self.steer_ok:
                    f.steer = 0.0
                return f

        for ok in (True, False):
            clock = D.FakeClock()
            game = Game(clock)
            game.steer_ok = ok
            log = C.RunLog(None, {}, clock=clock, phases=C.CAL_PHASES)
            said = []
            why, fit = C.calibrate(game, game, log, clock=clock, sleep=clock.sleep, say=said.append, countdown_s=0.5, check_steer=True)
            with self.subTest(steer_ok=ok):
                if ok:
                    self.assertEqual(why, "done")
                    self.assertTrue(any("steering check passed" in m for m in said), said)
                else:
                    self.assertTrue(why.startswith(RS.not_reaching("steer")), why)
                    self.assertEqual(game.writes[-1][1:], (0.0, 0.0, 0.0))
                    self.assertEqual(fit, {})


# ---------------------------------------------------------------- models


class Models(unittest.TestCase):
    KY = "evo-kyalami-gp-ferrari_296_gt3"
    RA = "ac-lilski_road_america-default-ks_mazda_mx5_cup"

    def tree(self, d: Path):
        def put(rel, age):
            p = d / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(b"x")
            t = time.time() - age
            os.utime(p, (t, t))
            return p

        (d / "2026-12-02").mkdir()
        (d / "2026-12-02" / "README.md").write_text("done")
        old = put(f"2026-12-02/work/rl/{self.KY}.rl.pt", 3000)
        ra = put(f"2026-12-02/work/rl/{self.RA}.rl.pt", 2900)
        wip = put(f"2026-12-02-sim3/work/rl/{self.KY}.rl.pt", 100)  # newer, still training
        put(f"2026-12-02-sim3/work/rl/{self.RA}.rl.pt", 50)
        return old, ra, wip

    def test_newest_finished_run_for_the_combo(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            old, ra, wip = self.tree(d)
            self.assertEqual(M.select_model(d, self.KY).path, old)
            (d / "2026-12-02-sim3" / "README.md").write_text("done now")
            self.assertEqual(M.select_model(d, self.KY).path, wip)
            self.assertEqual(D.find_model(d, self.KY), wip)

    def test_in_progress_only_when_chosen(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            old, ra, wip = self.tree(d)
            c = M.select_model(d, self.KY, wip)
            self.assertEqual(c.path, wip)
            self.assertIn("not from a finished run", c.why)
            (d / "2026-12-02" / "README.md").unlink()
            with self.assertRaises(SystemExit) as e:
                M.select_model(d, self.KY)
            self.assertIn("still in progress", str(e.exception))

    def test_refuses_the_road_america_mx5_model_on_kyalami(self):
        """The 010405 drive: the Road America MX-5 model on Kyalami / Ferrari 296 GT3."""
        h = header("20261203T010405-564")
        self.assertEqual(h["combo"], self.KY)
        self.assertIn(self.RA, h["model"])
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            _, ra, _ = self.tree(d)
            with self.assertRaises(SystemExit) as e:
                M.select_model(d, h["combo"], ra)
            self.assertIn("refusing", str(e.exception))
            self.assertIn(f"is for {self.RA}", str(e.exception))
        self.assertIsNotNone(M.mismatch(Path(h["model"]), h["combo"]))

    def test_declared_combo_and_promoted_best(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            best = d / "real" / "2026-12-03" / self.KY / "best"
            best.mkdir(parents=True)
            (best / f"{self.KY}.rl.pt").write_bytes(b"x")
            self.assertIsNone(M.mismatch(best / f"{self.KY}.rl.pt", self.KY))
            self.assertFalse(M.finished(best / f"{self.KY}.rl.pt", d))
            (best / "VERSION").write_text("v3\n")
            self.assertTrue(M.finished(best / f"{self.KY}.rl.pt", d))
            (best / f"{self.KY}.rl.json").write_text(json.dumps(dict(combo=self.RA)))
            self.assertIn("trained on", M.mismatch(best / f"{self.KY}.rl.pt", self.KY))


if __name__ == "__main__":
    unittest.main()
