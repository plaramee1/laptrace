"""drive.py without a game: a lap replayed as live telemetry into a fake gamepad.

Run from ml/:  python -m unittest discover -s tests -v
With LAPTRACE_DRIVE_DB (a COPY of laptrace.db) and LAPTRACE_DRIVE_MODELS set,
the best recorded lap of each combo with a model is replayed too.
"""

from __future__ import annotations

import json
import math
import os
import tempfile
import unittest
import zlib
from pathlib import Path

import numpy as np

from laptrace_ml import drive as D
from laptrace_ml.data import FIELDS, combo_id

R = 100.0  # a 628 m circle, driven anticlockwise on screen
V = 25.0  # m/s
GAME, TRACK, LAYOUT, CAR = "ac", "test_ring", "", "test_car"
COMBO = combo_id(GAME, TRACK, LAYOUT, CAR)


def ring_line() -> D.Line:
    n = int(2 * math.pi * R)
    a = np.arange(n) / R
    p = np.stack([R * np.cos(a), R * np.sin(a)], axis=1)
    line = D.Line(p, np.full(n, 1 / R))
    return line


def ring_samples(laps: float = 1.0, offset: float = 0.0) -> np.ndarray:
    """The driver's lap on the ring: 100 Hz of recorder::FIELDS."""
    t = np.arange(0, laps * 2 * math.pi * R / V, 0.01)
    a = V * t / R
    r = R - offset  # + offset = toward the driver's left (inside for this direction? checked in a test)
    s = np.zeros((len(t), len(FIELDS)))
    s[:, 0] = t * 1000
    s[:, 1] = (a / (2 * math.pi)) % 1
    s[:, 2] = V * 3.6
    s[:, 3] = 0.6
    s[:, 5] = -0.1
    s[:, 8] = r * np.cos(a)
    s[:, 10] = r * np.sin(a)
    return s


def snaps(**kw) -> list[dict]:
    return list(D.lap_snapshots(ring_samples(**kw), GAME, TRACK, LAYOUT, CAR))


def toy_policy(line: D.Line | None = None) -> D.Policy:
    """Steers against the offset, half throttle, a touch of brake: deterministic and input-dependent."""
    norm = dict(mu=[0.0] * 23, sd=[1.0] * 23, steer_mu=0.0, steer_sd=0.1)
    act = lambda h: np.array([h[-1, 1] * 2.0, 0.0, -2.0])
    return D.Policy(act, norm, COMBO, line or ring_line(), steer_rate=3.0, steer_lock=0.5, top_speed_ms=40.0)


class Released(unittest.TestCase):
    def assertReleased(self, sink: D.FakeSink):
        brake = [w for w in sink.writes if w[1:] == (0.0, 0.0, 1.0)]
        self.assertGreaterEqual(len(brake), int(D.RELEASE_BRAKE_S * D.RATE_HZ))
        t_brake = brake[-1][0] - brake[0][0]
        self.assertAlmostEqual(t_brake, D.RELEASE_BRAKE_S, delta=0.05)
        self.assertEqual(sink.writes[-1][1:], (0.0, 0.0, 0.0))
        # the brake hold is the tail: nothing driven after it
        i = sink.writes.index(brake[0])
        self.assertTrue(all(w[1:] in ((0.0, 0.0, 1.0), (0.0, 0.0, 0.0)) for w in sink.writes[i:]))


class Observation(unittest.TestCase):
    def test_on_the_line(self):
        line = ring_line()
        o = D.Observer(line)
        for f in snaps()[:10]:
            fr = D.frame_from_snapshot(f, 0)
            ob = o.update(fr.x, fr.z, V)
        self.assertLess(abs(ob.offset), 0.05)
        self.assertLess(abs(ob.head_err), 0.02)
        self.assertEqual(len(ob.raw), 23)
        self.assertAlmostEqual(ob.raw[0], V)
        np.testing.assert_allclose(ob.raw[3:], 1 / R)

    def test_offset_sign_is_drivers_left(self):
        line = ring_line()
        i = 50
        left = line.p[i] + 2.0 * line.left[i]
        ob = D.Observer(line).update(*left, 0.0)
        self.assertAlmostEqual(ob.offset, 2.0, places=3)

    def test_heading_error_sign(self):
        line = ring_line()
        o = D.Observer(line)
        i = 100
        # moving along the line but turned 0.2 rad toward the driver's left
        d = math.cos(0.2) * line.t[i] + math.sin(0.2) * line.left[i]
        for k in range(3):
            p = line.p[i] + d * k * 0.8
            ob = o.update(p[0], p[1], V)
        self.assertAlmostEqual(ob.head_err, 0.2, delta=0.03)


class Outputs(unittest.TestCase):
    def test_policy_mapping(self):
        p = toy_policy()
        steer, gas, brake = p.step(np.r_[V, 1.0, 0.0, np.zeros(20)])
        # gas 0.5 and brake sigmoid(-2): one pedal at a time (data.pedals)
        self.assertAlmostEqual(gas, 0.5 - 1 / (1 + math.e**2))
        self.assertEqual(brake, 0.0)
        # +1 m left -> raw 2 -> steer 0.2 target, rate limited to 3/s * 1/30 = 0.1
        self.assertAlmostEqual(steer, 0.1)
        for _ in range(10):
            steer, _, _ = p.step(np.r_[V, 4.0, 0.0, np.zeros(20)])
        self.assertAlmostEqual(steer, 0.5)  # the lock

    def test_axis_values(self):
        self.assertEqual(D.axis_values(0, 0, 0), (0, 0, 0))
        self.assertEqual(D.axis_values(1, 1, 1), (32767, 32767, 32767))
        self.assertEqual(D.axis_values(-2, -1, 2), (-32767, 0, 32767))
        self.assertEqual(D.axis_values(0.5, 0.25, 0, steer_scale=2), (32767, 8192, 0))

    def test_touched(self):
        wheel = (32768, 0, 65535)
        self.assertIsNone(D.touched(3, 0, 32768 + 2000, wheel))  # 3 %
        self.assertEqual(D.touched(3, 0, 32768 + 3000, wheel), "axis 0")  # 4.6 %
        self.assertEqual(D.touched(1, 288, 1, None), "button 288")
        self.assertIsNone(D.touched(1, 288, 0, None))  # a release is not a touch
        self.assertIsNone(D.touched(3, 5, 9999, None))  # an axis with no info


class Replay(Released):
    def test_drives_a_lap_end_to_end(self):
        s, sink = D.replay(toy_policy(), snaps(laps=1.5), max_s=30)
        self.assertEqual(s.reason, "session limit of 30 s")
        self.assertGreater(s.driven, 25 * 30)
        driven = sink.writes[: s.driven]
        self.assertTrue(all(abs(w[1]) <= 0.5 and 0 <= w[2] <= 1 and 0 <= w[3] <= 1 for w in driven))
        self.assertAlmostEqual(driven[100][2], 0.5 - 1 / (1 + math.e**2))  # gas less the toy brake
        self.assertReleased(sink)
        self.assertEqual(s.arm.reports[-1]["state"], "disarmed")
        self.assertEqual(s.arm.reports[-1]["reason"], "session limit of 30 s")
        self.assertTrue(any(r["state"] == "driving" for r in s.arm.reports))

    def test_waits_for_the_switch(self):
        s, sink = D.replay(toy_policy(), snaps(), arm_after=5.0, max_s=3)
        first_drive = s.trace[0][0]
        self.assertGreaterEqual(first_drive, 1000.0 + 5.0)
        self.assertTrue(s.arm.reports[0]["state"] == "waiting")
        self.assertReleased(sink)

    def test_never_armed(self):
        s, sink = D.replay(toy_policy(), snaps(laps=3), arm_after=1e9, wait_s=4)
        self.assertEqual(s.driven, 0)
        self.assertEqual(s.reason, "not armed within 4 s")
        self.assertReleased(sink)

    def test_wrong_combo(self):
        sn = list(D.lap_snapshots(ring_samples(), GAME, "other_track", LAYOUT, CAR))
        s, sink = D.replay(toy_policy(), sn)
        self.assertIn("this model is for", s.reason)
        self.assertEqual(s.driven, 0)


class Disarm(Released):
    """Every trigger, fired one second into driving (the switch arms at 0.5 s)."""

    AT = 45  # frame index ~1.5 s in

    def spoil(self, fn):
        return lambda i, f: fn(f) if i >= self.AT else f

    def run_with(self, **kw):
        s, sink = D.replay(toy_policy(), snaps(), **kw)
        self.assertGreater(s.driven, 10, s.reason)
        self.assertLess(s.driven, self.AT + 20)
        self.assertReleased(sink)
        self.assertEqual(s.arm.reports[-1]["state"], "disarmed")
        return s.reason

    def test_real_input(self):
        self.assertIn("real input: axis 0 on Gudsen MOZA", self.run_with(touch_after=1.5))

    def test_stale_age(self):
        def f(fr):
            fr.age_ms = 350
            return fr
        self.assertEqual(self.run_with(edit=self.spoil(f)), "telemetry stale (350 ms old)")

    def test_no_frames(self):
        self.assertIn("no telemetry for", self.run_with(edit=lambda i, f: None if i >= self.AT else f))

    def test_paused(self):
        def f(fr):
            fr.status = 3
            return fr
        self.assertEqual(self.run_with(edit=self.spoil(f)), "the game is paused")

    def test_off_track(self):
        def f(fr):
            fr.x *= 1.07  # 7 m outside the line's 5 m default edge
            fr.z *= 1.07
            return fr
        self.assertIn("off track", self.run_with(edit=self.spoil(f)))

    def test_four_wheels_out(self):
        def f(fr):
            fr.tyres_out = 4
            return fr
        self.assertEqual(self.run_with(edit=self.spoil(f)), "off track: four wheels out")

    def test_spin(self):
        state = {}

        def f(fr):
            # the car stops moving along the line and slides sideways
            if "p" not in state:
                state["p"] = (fr.x, fr.z)
                state["k"] = 0
            state["k"] += 1
            x0, z0 = state["p"]
            r = math.hypot(x0, z0)
            fr.x, fr.z = x0 * (1 + 0.004 * state["k"]), z0 * (1 + 0.004 * state["k"])
            return fr
        self.assertIn("spin", self.run_with(edit=self.spoil(f)))

    def test_yaw(self):
        def f(fr):
            fr.yaw_rate = -3.2
            return fr
        self.assertEqual(self.run_with(edit=self.spoil(f)), "yaw rate -3.2 rad/s")

    def test_speed_jump(self):
        def f(fr):
            fr.speed_kmh = 20
            return fr
        self.assertIn("speed jumped", self.run_with(edit=self.spoil(f)))

    def test_too_fast(self):
        def f(fr):
            fr.speed_kmh += min(45 * 3.6, (fr.t - 1001.5) * 3.6 * 50)  # 50 m/s^2: no jump, just fast
            return fr
        self.assertIn("faster than any lap", self.run_with(edit=self.spoil(f)))

    def test_focus_lost(self):
        reason = self._with_arm(lambda c: D.FakeArm(c, c() + 0.5, focused=False), min_driven=0)
        self.assertEqual(reason, "the game window is not focused")

    def test_focus_unknown(self):
        from unittest import mock

        with mock.patch.object(D, "FOCUS_UNKNOWN_S", 8.0):  # the replay is shorter than the real limit
            reason = self._with_arm(lambda c: D.FakeArm(c, c() + 0.5, focused=None))
        self.assertEqual(reason, "the game window's focus is unknown")

    def test_stop_button(self):
        reason = self._with_arm(lambda c: D.FakeArm(c, c() + 0.5, off_at=c() + 1.5))
        self.assertEqual(reason, "switch off: Stop pressed")

    def test_switch_time_up(self):
        reason = self._with_arm(lambda c: D.FakeArm(c, c() + 0.5, off_at=c() + 1.5, off_reason="session time is up"))
        self.assertEqual(reason, "switch off: session time is up")

    def test_server_silent(self):
        reason = self._with_arm(lambda c: D.FakeArm(c, c() + 0.5, answers_until=c() + 1.0))
        self.assertEqual(reason, "the arm switch is not answering")

    def test_max_session(self):
        self.assertEqual(self.run_with(max_s=1.0), "session limit of 1 s")

    def test_ctrl_c(self):
        clock = D.FakeClock()
        sink = D.FakeSink(clock)
        src = D.ReplaySource(snaps(), clock)

        class Boom:
            def next(self, timeout):
                if clock() > 1001.5:
                    raise KeyboardInterrupt
                return src.next(timeout)

        s = D.Session(toy_policy(), Boom(), sink, D.FakeArm(clock, clock() + 0.5), D.FakeWatch(clock), clock=clock, sleep=clock.sleep, log=lambda m: None)
        self.assertEqual(s.run(), "Ctrl-C")
        self.assertGreater(s.driven, 10)
        self.assertReleased(sink)

    def test_signal(self):
        clock = D.FakeClock()
        sink = D.FakeSink(clock)
        intr = D.Interrupt()
        src = D.ReplaySource(snaps(), clock, lambda i, f: (intr.set("SIGTERM") if i == self.AT else None) or f)
        s = D.Session(toy_policy(), src, sink, D.FakeArm(clock, clock() + 0.5), D.FakeWatch(clock), clock=clock, sleep=clock.sleep, interrupt=intr, log=lambda m: None)
        self.assertEqual(s.run(), "SIGTERM")
        self.assertReleased(sink)

    def _with_arm(self, make, min_driven=5):
        clock = D.FakeClock()
        sink = D.FakeSink(clock)
        s = D.Session(toy_policy(), D.ReplaySource(snaps(), clock), sink, make(clock), D.FakeWatch(clock), clock=clock, sleep=clock.sleep, log=lambda m: None)
        s.run()
        self.assertGreaterEqual(s.driven, min_driven, s.reason)
        self.assertReleased(sink)
        return s.reason

    def test_old_reason_does_not_stop_a_waiting_driver(self):
        # The switch still says why it went off last time; the driver waits for a new arm.
        clock = D.FakeClock()

        class Arm(D.FakeArm):
            def reply(self):
                r = super().reply()
                if clock() < self.armed_at - 1:
                    return D.ArmReply(False, "Stop pressed", None, clock())
                return r

        sink = D.FakeSink(clock)
        s = D.Session(toy_policy(), D.ReplaySource(snaps(), clock), sink, Arm(clock, clock() + 3), D.FakeWatch(clock), max_s=1, clock=clock, sleep=clock.sleep, log=lambda m: None)
        self.assertEqual(s.run(), "session limit of 1 s")
        self.assertGreater(s.driven, 20)


@unittest.skipUnless(__import__("importlib").util.find_spec("torch"), "torch not installed")
class WithTorch(Released):
    def test_load_policy_and_replay(self):
        import torch

        from laptrace_ml.rl import Actor
        from laptrace_ml.train import GRU

        torch.manual_seed(0)
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            run, data = d / "run" / "rl", d / "run" / "data"
            run.mkdir(parents=True)
            data.mkdir(parents=True)
            line = ring_line()
            np.savez(data / f"{COMBO}.npz", ref_p=line.p.astype(np.float32), ref_curv=line.curv.astype(np.float32),
                     lap0_state=np.array([[V, 0, 0]], np.float32))
            (data / f"{COMBO}.json").write_text(json.dumps(dict(laps=[dict(k=0)])))
            norm = dict(mu=[0.0] * 23, sd=[1.0] * 23, steer_mu=0.0, steer_sd=0.1)
            torch.save(dict(actor=Actor(GRU(23)).state_dict(), norm=norm, d_in=23), run / f"{COMBO}.rl.pt")
            (run / f"{COMBO}.rl.json").write_text(json.dumps(dict(fit=dict(steer_rate=2.0, steer_lock=0.4))))
            (d / "run" / "README.md").write_text("a finished run (models.py)")
            model = D.find_model(d, COMBO)
            self.assertEqual(D.find_data(model, COMBO, d), data)
            p = D.load_policy(model, data, COMBO)
            self.assertEqual(p.steer_lock, 0.4)
            self.assertAlmostEqual(p.top_speed_ms, V)
            s, sink = D.replay(p, snaps(), max_s=5)
            self.assertEqual(s.reason, "session limit of 5 s")
            self.assertTrue(all(math.isfinite(v) for w in sink.writes for v in w))
            self.assertReleased(sink)

    def test_steer_lock_rule(self):
        # #375: twice the most the driver steered, at most full lock.
        from laptrace_ml.env import steer_lock

        self.assertAlmostEqual(steer_lock([np.array([0.1, -0.317]), np.array([0.2])]), 0.634)
        self.assertEqual(steer_lock([np.array([0.7, -0.2])]), 1.0)

    def test_steer_fit_from_parent(self):
        # A fine-tuned/night model's rl.json without `fit` takes its ancestor's (#371).
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            base, gen1, gen2 = d / "base", d / "gen1", d / "gen2"
            for g in (base, gen1, gen2):
                g.mkdir()
            (base / f"{COMBO}.rl.json").write_text(json.dumps(dict(fit=dict(steer_rate=1.06, steer_lock=0.24))))
            (gen1 / f"{COMBO}.rl.json").write_text(json.dumps(dict(parent=str(base / f"{COMBO}.rl.pt"))))
            (gen2 / f"{COMBO}.rl.json").write_text(json.dumps(dict(parent=str(gen1 / f"{COMBO}.rl.pt"), fit=None)))
            self.assertEqual(D.steer_fit(gen2 / f"{COMBO}.rl.pt", COMBO), dict(steer_rate=1.06, steer_lock=0.24))
            (gen1 / f"{COMBO}.rl.json").write_text(json.dumps(dict(parent=str(gen2 / f"{COMBO}.rl.pt"))))  # a loop ends
            self.assertEqual(D.steer_fit(gen2 / f"{COMBO}.rl.pt", COMBO), {})


DB = os.environ.get("LAPTRACE_DRIVE_DB")
MODELS = os.environ.get("LAPTRACE_DRIVE_MODELS")


@unittest.skipUnless(DB and MODELS, "set LAPTRACE_DRIVE_DB (a DB copy) and LAPTRACE_DRIVE_MODELS")
class RealLaps(Released):
    def test_best_laps(self):
        models = Path(MODELS)
        for pt in sorted(models.rglob("*.rl.pt")):
            combo = pt.name[: -len(".rl.pt")]
            with self.subTest(combo=combo):
                lap = D.best_lap(Path(DB), combo)
                samples, (g, t, l, c), _ = D.load_lap(Path(DB), lap)
                p = D.load_policy(pt, D.find_data(pt, combo, models), combo)
                s, sink = D.replay(p, list(D.lap_snapshots(samples, g, t, l, c)), max_s=600)
                summ = D.replay_summary(s, sink)
                print(combo, json.dumps(summ))
                self.assertGreater(s.driven, 30 * 20)
                self.assertTrue(all(math.isfinite(v) for w in sink.writes for v in w))
                self.assertReleased(sink)


if __name__ == "__main__":
    unittest.main()


class PadClientTest(unittest.TestCase):
    def test_sends_json_and_rest_on_close(self):
        import json as _json
        import socket
        rx = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        rx.bind(("127.0.0.1", 0))
        rx.settimeout(1)
        c = D.PadClient(addr=rx.getsockname())
        c.write(0.5, 0.25, 0)
        self.assertEqual(_json.loads(rx.recv(256)), [0.5, 0.25, 0.0])
        c.close()
        self.assertEqual(_json.loads(rx.recv(256)), [0.0, 0.0, 0.0])
        rx.close()


class StartCheckTest(unittest.TestCase):
    def _f(self, **kw):
        base = dict(t=0.0, age_ms=5, status=2, in_pit=False, x=0.0, z=0.0, speed_kmh=80.0, yaw_rate=0.0, tyres_out=0, combo=None)
        base.update(kw)
        return D.Frame(**base)

    def test_refuses_pit_standstill_and_off_line(self):
        from types import SimpleNamespace as NS
        self.assertIsNone(D.start_check(self._f(), NS(offset=1.0)))
        self.assertIn("pits", D.start_check(self._f(in_pit=True), NS(offset=0.0)))
        self.assertIn("km/h", D.start_check(self._f(speed_kmh=0.0), NS(offset=0.0)))
        self.assertIn("racing line", D.start_check(self._f(), NS(offset=22.0)))

    def test_pitlane_from_cars_list(self):
        snap = {"connected": True, "game": "evo", "physics": {"speed_kmh": 0}, "graphics": {"coords": [0, 0, 0]},
                "cars": {"cars": [{"ai": False, "in_pitlane": True}]}}
        self.assertTrue(D.frame_from_snapshot(snap, 0.0).in_pit)


class WaitToEngage(Released):
    """Armed first, then the car is brought to the line: it takes over by itself."""

    def test_waits_out_of_the_pits_then_takes_over(self):
        def pit(i, f):
            f.in_pit = i < 90  # 3 s in the pit lane
            return f
        s, sink = D.replay(toy_policy(), snaps(), edit=pit, max_s=2, engage_s=10)
        self.assertEqual(s.reason, "session limit of 2 s")
        self.assertGreaterEqual(s.trace[0][0], 1000.0 + 3.0)
        waits = [r for r in s.arm.reports if r["state"] == "waiting" and r.get("waiting")]
        self.assertTrue(waits)
        self.assertIn("pits", waits[0]["waiting"])
        self.assertTrue(any(r["state"] == "driving" and r["waiting"] is None for r in s.arm.reports))
        self.assertReleased(sink)

    def test_waits_for_speed(self):
        def slow(i, f):
            if i < 60:
                f.speed_kmh = 20.0
            return f
        s, sink = D.replay(toy_policy(), snaps(), edit=slow, max_s=1, engage_s=10)
        self.assertGreater(s.driven, 10)
        self.assertTrue(any("km/h" in (r.get("waiting") or "") for r in s.arm.reports))

    def test_gives_up_after_the_wait(self):
        def pit(i, f):
            f.in_pit = True
            return f
        s, sink = D.replay(toy_policy(), snaps(), edit=pit, max_s=60, engage_s=2)
        self.assertEqual(s.driven, 0)
        self.assertTrue(s.reason.startswith("did not take over within 2 s: the car is in the pits"), s.reason)
        self.assertReleased(sink)

    def test_wait_defaults_to_the_session_length(self):
        def pit(i, f):
            f.in_pit = True
            return f
        s, _ = D.replay(toy_policy(), snaps(), edit=pit, max_s=3)
        self.assertTrue(s.reason.startswith("did not take over within 3 s"), s.reason)

    def test_hands_on_the_wheel_waits_instead_of_disarming(self):
        clock = D.FakeClock()
        t0 = clock()
        watch = D.FakeWatch(clock, held=(t0, t0 + 2.0))
        sink = D.FakeSink(clock)
        s = D.Session(toy_policy(), D.ReplaySource(snaps(), clock), sink, D.FakeArm(clock, t0 + 0.5), watch, max_s=1, engage_s=10,
                      clock=clock, sleep=clock.sleep, log=lambda m: None)
        self.assertEqual(s.run(), "session limit of 1 s")
        self.assertGreaterEqual(s.trace[0][0], t0 + 2.0)
        self.assertTrue(any("hands off" in (r.get("waiting") or "") for r in s.arm.reports))
        self.assertEqual(watch.resets, 1)

    def test_switch_off_while_waiting(self):
        def pit(i, f):
            f.in_pit = True
            return f
        clock = D.FakeClock()
        sink = D.FakeSink(clock)
        s = D.Session(toy_policy(), D.ReplaySource(snaps(), clock, pit), sink, D.FakeArm(clock, clock() + 0.5, off_at=clock() + 2.0),
                      D.FakeWatch(clock), clock=clock, sleep=clock.sleep, log=lambda m: None)
        self.assertEqual(s.run(), "switch off: Stop pressed")
        self.assertEqual(s.driven, 0)
        self.assertReleased(sink)

    def test_engage_check(self):
        from types import SimpleNamespace as NS
        clock = D.FakeClock()
        f = D.Frame(t=0.0, age_ms=5, status=2, in_pit=False, x=0.0, z=0.0, speed_kmh=80.0, yaw_rate=0.0, tyres_out=0, combo=None)
        o = NS(offset=0.5, line_dist=0.5, width_left=5.0, width_right=5.0, head_err=0.0)
        self.assertIsNone(D.engage_check(f, None, o, None, D.FakeWatch(clock)))
        self.assertIn("hands off", D.engage_check(f, None, o, None, D.FakeWatch(clock, held=(0, math.inf))))
        self.assertIsNone(D.engage_check(f, None, o, None, object()))  # a watch without touching()
        f.status = 3
        self.assertEqual(D.engage_check(f, None, o, None, D.FakeWatch(clock)), "the game is paused")


class BindAxis(unittest.TestCase):
    def _run(self, axis, seconds=4.0, stop_at=None):
        from types import SimpleNamespace as NS
        clock = D.FakeClock()
        sink = D.FakeSink(clock)
        stop = D.Interrupt()

        def sleep(dt):
            clock.sleep(dt)
            if stop_at is not None and clock() - 1000.0 >= stop_at:
                stop.set("stopped")

        D.bind_axis(NS(axis=axis, seconds=seconds, sweep=2.0), sink=sink, clock=clock, sleep=sleep, stop=stop)
        return sink

    def test_steer_sweeps_both_ways_then_rests(self):
        w = self._run("steer")
        steer = [x[1] for x in w.writes]
        self.assertGreater(max(steer), 0.99)
        self.assertLess(min(steer), -0.99)
        self.assertTrue(all(x[2] == 0 and x[3] == 0 for x in w.writes))
        self.assertTrue(w.closed)
        self.assertAlmostEqual(w.writes[-1][0] - w.writes[0][0], 4.0, delta=0.1)

    def test_pedals_go_from_released_to_full(self):
        for axis, col in (("throttle", 2), ("brake", 3)):
            v = [x[col] for x in self._run(axis).writes]
            self.assertAlmostEqual(min(v), 0.0, places=3)
            self.assertGreater(max(v), 0.99)

    def test_stop_ends_it_early(self):
        w = self._run("brake", seconds=60, stop_at=1.0)
        self.assertLess(w.writes[-1][0] - 1000.0, 1.2)
        self.assertTrue(w.closed)

    def test_refuses_without_the_pad(self):
        from types import SimpleNamespace as NS
        orig = D.pad_running
        D.pad_running = lambda: False
        try:
            with self.assertRaises(SystemExit) as e:
                D.bind_axis(NS(axis="steer", seconds=1, sweep=2.0))
            self.assertIn("virtual pad is off", str(e.exception))
        finally:
            D.pad_running = orig

    def test_cli_parses_axis(self):
        import argparse
        seen = {}
        orig = D.bind_axis
        D.bind_axis = lambda a: seen.update(axis=a.axis, seconds=a.seconds)
        try:
            D.main(["bind", "--axis", "throttle", "--seconds", "7"])
        finally:
            D.bind_axis = orig
        self.assertEqual(seen, dict(axis="throttle", seconds=7.0))
