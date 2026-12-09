"""The night generation's progress file (nightprogress.py), without a GPU.

Run from ml/:  python -m unittest tests.test_nightprogress -v
"""

from __future__ import annotations

import json
import os
import tempfile
import unittest
from pathlib import Path

from laptrace_ml import nightprogress as P


class Clock:
    def __init__(self):
        self.t = 1000.0

    def __call__(self):
        return self.t


EST = dict(prepare=100.0, eval_before=50.0, train=930.0, eval_after=50.0)


class Stages(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.TemporaryDirectory()
        self.out = Path(self.d.name) / "gen-003"
        self.c = Clock()
        self.p = P.Progress(self.out, EST, updates=300, minutes=15, clock=self.c)

    def tearDown(self):
        self.d.cleanup()

    def read(self):
        return json.loads((self.out / P.FILE).read_text())

    def test_waiting_has_no_eta(self):
        self.p.enter("wait")
        s = self.read()
        self.assertEqual((s["stage"], s["eta_s"], s["frac"]), ("wait", None, None))
        self.assertEqual(s["label"], "Waiting for a free GPU")

    def test_prepare_counts_down_from_the_estimate(self):
        self.p.enter("wait")
        self.c.t += 40  # waiting is not part of the bar
        self.p.enter("prepare")
        self.c.t += 25
        s = self.p.snapshot()
        self.assertAlmostEqual(s["eta_s"], 75 + 50 + 930 + 50)
        self.assertAlmostEqual(s["frac"], 25 / (25 + s["eta_s"]))
        self.assertAlmostEqual(s["stage_frac"], 0.25)
        self.assertAlmostEqual(s["elapsed_s"], 65)

    def test_train_from_the_logged_updates_and_the_budget(self):
        log = []
        w = self.p.watch(log.append)
        self.p.enter("prepare")
        self.c.t += 100
        self.p.enter("eval_before")
        self.c.t += 50
        w("ac-x: sim3 policy, corrected car DNF (0/20 randomised), sim3 car DNF")
        self.assertEqual(self.read()["stage"], "train")
        self.c.t += 10
        w("  update 0: lap None s (imitation), reached 70 m")
        self.c.t += 300  # a third of the 900 s budget, and 100 of 300 updates
        w("  update 100: lap None s, reached 500 m, ...")
        s = self.read()
        self.assertEqual((s["done"], s["total"], s["unit"]), (100, 300, "updates"))
        self.assertAlmostEqual(s["stage_frac"], 1 / 3)
        # Left: the budget's 600 s (+ the overrun) and the eval after.
        self.assertAlmostEqual(s["eta_s"], 600 + P.TRAIN_OVER_S + 50)
        self.assertEqual(len(log), 3, "every line still reaches the log")

    def test_updates_finish_before_the_budget(self):
        w = self.p.watch(lambda m: None)
        self.p.enter("eval_before")
        w("  update 0: lap None s (imitation), reached 70 m")
        self.c.t += 100
        w("  update 150: ...")  # 1.5 updates/s: 150 left = 100 s, well inside 900
        s = self.p.snapshot()
        self.assertAlmostEqual(s["stage_frac"], 0.5)
        self.assertAlmostEqual(s["eta_s"], 100 + P.TRAIN_OVER_S + 50)
        self.c.t += 100
        w("  update 300: ...")
        self.assertEqual(self.p.stage, "eval_after")

    def test_the_measured_run(self):
        """2026-12-07, 5070 Ti, --minutes 3: training entered at +475 s, update 0 at +507, time limit at +697."""
        w = self.p.watch(lambda m: None)
        self.p.budget_s = 180.0
        self.p.enter("eval_before")
        self.c.t += 0.5
        w("ac-x: sim3 policy, corrected car DNF")
        t_train = self.c.t
        self.c.t = t_train + 32
        w("  update 0: lap None s (imitation), reached 1463 m")
        for at, k in ((65, 10), (110, 20), (144, 30), (177, 40)):
            self.c.t = t_train + at
            w(f"  update {k}: ...")
            end = self.c.t + self.p.stage_left(self.c.t)
            self.assertLess(abs(end - (t_train + 222)), 0.1 * 190, f"at update {k}")

    def test_time_limit_ends_training(self):
        w = self.p.watch(lambda m: None)
        self.p.enter("eval_before")
        w("ac-x: sim3 policy, corrected car DNF")
        self.c.t += 905
        w("  time limit after 212 updates")
        self.assertEqual((self.p.stage, self.p.done), ("eval_after", 212))
        self.c.t += 20
        t = self.p.end()
        self.assertEqual(t, dict(eval_before=0.0, train=905.0, eval_after=20.0))

    def test_frac_grows_to_one(self):
        w = self.p.watch(lambda m: None)
        fr = []
        self.p.enter("prepare")
        for stage, secs in (("prepare", 100), ("eval_before", 50)):
            self.p.enter(stage)
            self.c.t += secs
            fr.append(self.p.snapshot()["frac"])
        w("  update 0: ...")
        for k in range(30, 301, 30):
            self.c.t += 90
            w(f"  update {k}: ...")
            fr.append(self.p.snapshot()["frac"])
        self.c.t += 50
        fr.append(self.p.snapshot()["frac"])
        self.assertEqual(fr, sorted(fr))
        self.assertGreater(fr[-1], 0.99)


class Estimates(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.TemporaryDirectory()
        self.night = Path(self.d.name)

    def tearDown(self):
        self.d.cleanup()

    def cycle(self, name, mtime, **kw):
        (self.night / name).mkdir()
        p = self.night / name / "cycle.json"
        p.write_text(json.dumps(kw))
        os.utime(p, (mtime, mtime))

    def test_defaults(self):
        e = P.estimates(self.night / "gen-001", 15)
        self.assertEqual(e["train"], 900 + P.UPDATE0_S + P.TRAIN_OVER_S)
        self.assertEqual(e["prepare"], P.DEFAULTS["prepare"])

    def test_from_an_older_cycle(self):
        self.cycle("gen-001", 1, status="trained", sysid_seconds=110.0, train_seconds=930.0, seconds=1280.0)
        self.cycle("gen-002", 2, status="no_data", sysid_seconds=5.0)
        e = P.estimates(self.night / "gen-003", 10)
        self.assertEqual((e["prepare"], e["eval_before"], e["eval_after"], e["train"]), (110.0, 120.0, 120.0, 600 + P.UPDATE0_S + P.TRAIN_OVER_S))

    def test_newest_timing_wins(self):
        self.cycle("gen-001", 1, status="trained", sysid_seconds=110.0, train_seconds=930.0, seconds=1280.0)
        self.cycle("gen-002", 2, status="trained", timing=dict(prepare=140.0, eval_before=70.0, train=920.0, eval_after=95.0))
        self.cycle("gen-003", 3, status="trained", timing=dict(prepare=1.0, eval_before=1.0, eval_after=1.0))  # its own dir: skipped
        e = P.estimates(self.night / "gen-003", 15)
        self.assertEqual((e["prepare"], e["eval_before"], e["eval_after"]), (140.0, 70.0, 95.0))


if __name__ == "__main__":
    unittest.main()
