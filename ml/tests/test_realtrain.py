"""realtrain.py without a game.

Run from ml/:  python -m unittest discover -s tests -v

Always: the run log, lap and pace measures, the judging rules, and the whole
loop (drive.py's Session, the arm switch and the stops, unchanged) against a toy
car on a ring whose speed follows the throttle and which runs wide past 30 m/s —
with a toy trainer, so it needs no torch.

With LAPTRACE_REAL_MODELS (a phase-3 run dir holding <combo>.rl.pt/.rl.json,
e.g. ~/laptrace-ml/models/2026-12-02/work/rl) and LAPTRACE_REAL_DATA (its
dataset dir), the lap environment with a changed car plays the game:
  * the model correction finds the change from one run;
  * with LAPTRACE_REAL_E2E=1, the full loop (PPO on the GPU between runs)
    improves the real lap time over a few runs (several minutes).
"""

from __future__ import annotations

import json
import math
import os
import tempfile
import unittest
from pathlib import Path

import numpy as np

from laptrace_ml import drive as D
from laptrace_ml import realtrain as RT
from laptrace_ml.data import combo_id

R = 100.0
N_RING = int(2 * math.pi * R)
COMBO = combo_id("ac", "test_ring", "", "test_car")
VMAX = 30.0  # past this the toy car runs wide


def ring_line() -> D.Line:
    a = np.arange(N_RING) / R
    return D.Line(np.stack([R * np.cos(a), R * np.sin(a)], axis=1), np.full(N_RING, 1 / R))


def toy_policy(gas: float) -> D.Policy:
    norm = dict(mu=[0.0] * 23, sd=[1.0] * 23, steer_mu=0.0, steer_sd=0.1)
    g = math.log(gas / (1 - gas))
    return D.Policy(lambda h: np.array([h[-1, 1] * 2.0, g, -8.0]), norm, COMBO, ring_line(), steer_rate=3.0, steer_lock=0.5, top_speed_ms=40.0)


class RingGame:
    """A car on the ring: speed from throttle and drag, running wide above VMAX."""

    def __init__(self, clock: D.FakeClock):
        self.clock = clock
        self.reset_car()

    def reset_car(self):
        self.a, self.n, self.v, self.gas, self.brake = 0.3, 0.0, 25.0, None, 0.0

    def next(self, timeout):
        self.clock.sleep(1 / 30)
        if self.gas is not None:
            dt = 1 / 30
            self.v = max(self.v + (4 * self.gas - 8 * self.brake - 0.002 * self.v**2 - 0.3) * dt, 1.0)
            if self.v > VMAX:
                self.n -= (self.v - VMAX) * dt * 2  # outward
            self.a += self.v * dt / (R - self.n)
        r = R - self.n
        return D.Frame(t=self.clock(), age_ms=12.0, status=2, in_pit=False, x=r * math.cos(self.a), z=r * math.sin(self.a), speed_kmh=self.v * 3.6,
                       yaw_rate=self.v / R, tyres_out=0, combo=COMBO)

    def write(self, steer, gas, brake):
        self.gas, self.brake = gas, brake


class ToyTrainer:
    """'Training': a little more throttle than the best, half the step after a rejection."""

    def __init__(self, step=0.05):
        self.step = step
        self.calls = 0

    def train(self, book: RT.Book, status):
        self.calls += 1
        if any(v["status"] == "rejected" for v in book.s["versions"]):
            self.step = 0.0125
        best = book.s["best"]
        v = book.new_version(best, "trained", gas=book.version(best)["gas"] + self.step)
        book.version(v)["status"] = "candidate"
        book.s["candidate"] = v
        book.save()
        status(f"trained {v}")
        return v


def ring_book(root: Path, gas0=0.4) -> RT.Book:
    book = RT.Book(root, COMBO, float(N_RING), np.full(N_RING, 28.0))
    v = book.new_version(None, "base", gas=gas0)
    book.version(v)["status"] = "best"
    book.s["best"] = v
    book.save()
    return book


def toy_runner(book, trainer, runs, keep=lambda: True, max_s=70.0):
    clock = D.FakeClock()
    world = RT.FakeWorld(RingGame(clock), clock)
    published = []
    r = RT.Runner(book, world, lambda v: toy_policy(book.version(v)["gas"]), trainer, keep_training=keep, publish=published.append,
                  max_s=max_s, wait_s=10, max_runs=runs, log=lambda m: None, promote=lambda b, v: None)
    return r, world, published


class Measures(unittest.TestCase):
    def test_line_laps(self):
        L = 1000.0
        t = np.arange(0, 100, 0.1)
        st = np.mod(300 + 25 * t, L)  # 40 s a lap, passing 0 at t=28, 68
        laps = RT.line_laps(t, st, L)
        self.assertEqual(len(laps), 1)
        self.assertAlmostEqual(laps[0], 40.0, places=2)

    def test_seam_jitter_is_not_a_lap(self):
        st = np.array([998.0, 999.5, 0.2, 999.8, 0.5, 2.0])
        self.assertEqual(RT.line_laps(np.arange(6) / 30, st, 1000.0), [])

    def test_pace(self):
        L = 1000.0
        t = np.arange(0, 60, 1 / 30)
        st = np.mod(10 * t, L)
        self.assertAlmostEqual(RT.pace_ratio(t, st, np.full(1000, 20.0), L), 2.0, places=2)  # half his speed
        self.assertIsNone(RT.pace_ratio(t[:60], st[:60], np.full(1000, 20.0), L))  # too short

    def test_incidents(self):
        self.assertTrue(RT.is_incident("off track: 1.2 m past the left edge"))
        self.assertTrue(RT.is_incident("spin: heading 70 deg off the line"))
        self.assertFalse(RT.is_incident("session limit of 120 s"))
        self.assertFalse(RT.is_incident("real input: axis 0 on Gudsen MOZA R9 Base"))
        self.assertFalse(RT.is_incident("switch off: Stop pressed"))


class Judging(unittest.TestCase):
    S = lambda self, lap=None, pace=None, inc=0: dict(lap_s=lap, pace=pace, incidents=inc)

    def test_faster_lap_wins(self):
        self.assertTrue(RT.better(self.S(60.0), self.S(61.0))[0])
        self.assertFalse(RT.better(self.S(61.5), self.S(61.0))[0])

    def test_a_lap_beats_none(self):
        self.assertTrue(RT.better(self.S(70.0), self.S(None, 1.01))[0])

    def test_incident_against_a_clean_best_loses(self):
        self.assertFalse(RT.better(self.S(None, 0.9, inc=1), self.S(None, 1.1))[0])
        self.assertFalse(RT.better(self.S(None, 0.9, inc=1), self.S(60.0))[0])

    def test_pace_without_laps(self):
        self.assertTrue(RT.better(self.S(None, 1.02), self.S(None, 1.05))[0])
        self.assertFalse(RT.better(self.S(None, 1.06), self.S(None, 1.05))[0])
        self.assertFalse(RT.better(self.S(None, None), self.S(None, 1.05))[0])
        # clean against a best that had incidents: a little slower is allowed
        self.assertTrue(RT.better(self.S(None, 1.06), self.S(None, 1.05, inc=1))[0])


class Loop(unittest.TestCase):
    def test_improves_and_never_keeps_a_worse_policy(self):
        with tempfile.TemporaryDirectory() as d:
            book = ring_book(Path(d))
            trainer = ToyTrainer()
            r, world, published = toy_runner(book, trainer, runs=6)
            why = r.run()
            self.assertEqual(why, "done")
            st = book.s
            self.assertEqual(len(st["runs"]), 6)
            vs = {v["v"]: v for v in st["versions"]}
            # v1 (0.45) and v2 (0.50) are faster and replace the best; v3 (0.55) runs wide past 30 m/s.
            self.assertEqual(vs["v1"]["status"], "retired")
            self.assertEqual(vs["v3"]["status"], "rejected")
            self.assertIn("incident", vs["v3"]["verdict"])
            self.assertTrue(any(r_["incident"] for r_ in book.runs_of("v3")))
            best = st["best"]
            self.assertNotIn(best, ("v0", "v3"))
            laps = {v: book.stats(v)["lap_s"] for v in vs}
            self.assertLess(laps[best], laps["v0"] - 1.0, laps)
            # the best only ever got faster
            seq = [book.stats(v)["lap_s"] for v in vs if vs[v]["status"] in ("best", "retired")]
            self.assertEqual(seq, sorted(seq, reverse=True))
            # each run's log: obs, actions, positions, outcome
            run = st["runs"][0]
            with np.load(Path(d) / run["file"]) as z:
                self.assertEqual(z["obs"].shape[1], 23)
                self.assertEqual(z["act"].shape, (len(z["t"]), 3))
                self.assertTrue(np.isfinite(z["x"]).all())
                self.assertGreater(z["ds"].sum(), 1000)
            self.assertTrue((Path(d) / "runs" / "run-001.json").exists())
            # the page's view
            p = published[-1]
            self.assertEqual(p["state"], "stopped")
            self.assertEqual(p["run_count"], 6)
            self.assertEqual(p["best"], best)
            self.assertEqual(p["last_stop"]["run"], 6)
            self.assertTrue(any(x["state"] == "training" for x in published))
            # between runs the driver tells the switch it is not driving
            self.assertTrue(any(x.get("reason", "").startswith("training") for x in world.idles))

    def test_keep_training_off_drives_the_best_again(self):
        with tempfile.TemporaryDirectory() as d:
            book = ring_book(Path(d))
            trainer = ToyTrainer()
            r, _, _ = toy_runner(book, trainer, runs=3, keep=lambda: False)
            r.run()
            self.assertEqual(trainer.calls, 0)
            self.assertEqual([x["v"] for x in book.s["runs"]], ["v0", "v0", "v0"])

    def test_resumes_from_disk(self):
        with tempfile.TemporaryDirectory() as d:
            book = ring_book(Path(d))
            toy_runner(book, ToyTrainer(), runs=2)[0].run()
            again = RT.Book(Path(d), COMBO, float(N_RING), np.full(N_RING, 28.0))
            self.assertEqual(len(again.s["runs"]), 2)
            self.assertEqual(again.next_to_drive(), book.next_to_drive())

    def test_a_short_candidate_run_is_not_judged(self):
        with tempfile.TemporaryDirectory() as d:
            book = ring_book(Path(d))
            ToyTrainer().train(book, lambda m: None)
            r, _, _ = toy_runner(book, ToyTrainer(), runs=1, max_s=3)  # 3 s: ~80 m
            r.run()
            self.assertEqual(book.s["candidate"], "v1")
            self.assertEqual(book.version("v1")["status"], "candidate")

    def test_stops_are_drive_pys(self):
        """A touch of the wheel ends the run exactly as drive.py does: released, then judged as no incident."""
        with tempfile.TemporaryDirectory() as d:
            book = ring_book(Path(d))
            clock = D.FakeClock()
            world = RT.FakeWorld(RingGame(clock), clock)
            orig = world.begin_run

            def begin():
                src, sink, arm, _ = orig()
                return src, sink, arm, D.FakeWatch(clock, clock() + 10)

            world.begin_run = begin
            sink_writes = []
            game = world.game
            w0 = game.write
            game.write = lambda *a: (sink_writes.append(a), w0(*a))
            r = RT.Runner(book, world, lambda v: toy_policy(0.4), None, max_s=60, wait_s=10, max_runs=1, log=lambda m: None)
            r.run()
            run = book.s["runs"][0]
            self.assertIn("real input", run["reason"])
            self.assertFalse(run["incident"])
            self.assertEqual(sink_writes[-1], (0.0, 0.0, 0.0))
            self.assertIn(sum(1 for w in sink_writes if w == (0.0, 0.0, 1.0)), (30, 31, 32))


MODELS = os.environ.get("LAPTRACE_REAL_MODELS")
DATA = os.environ.get("LAPTRACE_REAL_DATA")
REAL_COMBO = os.environ.get("LAPTRACE_REAL_COMBO", "ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup")


@unittest.skipUnless(MODELS and DATA, "LAPTRACE_REAL_MODELS / LAPTRACE_REAL_DATA not set")
class LapEnvAsTheGame(unittest.TestCase):
    PERTURB = dict(steer_gain=0.85, lat=0.9, brake=0.85)

    def setUp(self):
        self.model = Path(MODELS) / f"{REAL_COMBO}.rl.pt"
        self.data = Path(DATA)

    def test_correction_finds_the_changed_car(self):
        import torch

        track = RT.base_track(self.model, self.data, REAL_COMBO)
        real = RT.scaled_track(track, **self.PERTURB)
        ck = torch.load(self.model, map_location="cpu", weights_only=False)
        with tempfile.TemporaryDirectory() as d:
            book = RT.start_book(Path(d), REAL_COMBO, self.model, self.data, track.length, track.floor_v)
            clock = D.FakeClock()
            world = RT.FakeWorld(RT.FakeGame(real, ck["norm"], clock), clock)
            r = RT.Runner(book, world, lambda v: RT.load_version(book, v, self.data), None, max_s=90, wait_s=10, max_runs=1, log=print)
            r.run()
            run = book.s["runs"][0]
            print("run:", json.dumps(run))
            self.assertGreater(run["metres"], 300)
            c = RT.fit_correction(track, book.all_arrays(), print)
            self.assertLess(c.steer_gain, 0.97)
            self.assertGreater(c.steer_gain, 0.75)
            if c.brake_n >= 30:
                self.assertLess(c.brake, 0.97)

    @unittest.skipUnless(os.environ.get("LAPTRACE_REAL_E2E"), "LAPTRACE_REAL_E2E not set (several minutes on the GPU)")
    def test_loop_improves_the_real_lap(self):
        out = Path(os.environ.get("LAPTRACE_REAL_OUT") or tempfile.mkdtemp(prefix="realtrain-e2e-"))
        book = RT.run_fake(self.model, self.data, REAL_COMBO, out / REAL_COMBO, int(os.environ.get("LAPTRACE_REAL_RUNS", "4")), self.PERTURB,
                           updates=int(os.environ.get("LAPTRACE_REAL_UPDATES", "60")), minutes=6, envs=512, gpu=os.environ.get("LAPTRACE_REAL_GPU", "3070"))
        print(json.dumps(book.panel(), indent=1))
        first = book.stats("v0")
        best = book.stats(book.s["best"])
        self.assertNotEqual(book.s["best"], "v0", "no trained policy drove better than the start")
        if first["lap_s"] is not None:
            self.assertLess(best["lap_s"], first["lap_s"])
        else:
            self.assertTrue(best["lap_s"] is not None or (best["pace"] or 9) < (first["pace"] or 9))
        for v in book.s["versions"]:
            if v["status"] == "rejected":
                self.assertFalse(RT.better(book.stats(v["v"]), best)[0])


if __name__ == "__main__":
    unittest.main()
