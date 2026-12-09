"""finetune_real.py (#249) without a database, a GPU or a game.

Run from ml/:  python -m unittest discover -s tests -v
The acceptance rule, the report from sysid/finetune results, and rl.ppo
running with finetune_real's settings in a corrected sim3 car (a ring, CPU,
two updates) -- the part that would break if rl.py's arguments change.
"""

from __future__ import annotations

import json
import math
import sys
import tempfile
import unittest
from pathlib import Path

import torch

from laptrace_ml import finetune_real as F
from laptrace_ml import sysid as S

sys.path.insert(0, str(Path(__file__).parent))
from test_dynamics import NORM, fake_track, sim3_car  # noqa: E402


def ev(lap, fin=10):
    return dict(lap_s=lap, reached_m=1000.0, rand_finished=fin, rand_cars=20, rand_median_s=lap)


class Accept(unittest.TestCase):
    def test_rules(self):
        self.assertTrue(F.accept(ev(100.0), ev(99.0))[0])
        self.assertTrue(F.accept(ev(None, 0), ev(99.0, 0))[0])  # the sim3 policy did not finish the corrected car
        self.assertFalse(F.accept(ev(100.0), ev(None))[0])
        self.assertFalse(F.accept(ev(100.0), ev(100.0))[0])  # not faster
        ok, why = F.accept(ev(100.0, 12), ev(99.0, 11))
        self.assertFalse(ok)
        self.assertIn("fewer", why)

    def test_launch_ppo_only_for_a_policy_that_cannot_lap(self):
        lap = dict(corrected=dict(lap_s=67.7))
        dnf = dict(corrected=dict(lap_s=None))
        self.assertEqual(F.ppo_overrides(None, dnf), {}, "no launch data")
        self.assertEqual(F.ppo_overrides(object(), lap), {}, "laps from the launch: gentle")
        self.assertEqual(F.ppo_overrides(object(), dnf), F.LAUNCH_PPO)

    def test_lap_str(self):
        self.assertEqual(F.lap_str(62.4136), "1:02.414")
        self.assertEqual(F.lap_str(None), "DNF")


def sysid_result(combo="c1"):
    P = sim3_car()
    P2 = sim3_car(G=P.G * 0.9, delay=1)
    return dict(combo=combo, laps_held_out=[4, 5], held_out_rule="laps not in the policy's dataset", windows_train=300, windows_held_out=80,
                base_dyn=P.to_json(), dyn=P2.to_json(), scales=dict(accel=0.9, brake=0.95, coast=1.0, lat=1.0), kept=dict(lateral=True, longitudinal=True),
                notes=[], held_out=dict(before=dict(offset_m=1.2, yaw_dps=3.0, speed_kmh=2.5, speed_end_kmh=4.0),
                                        after=dict(offset_m=0.8, yaw_dps=2.1, speed_kmh=1.1, speed_end_kmh=1.9)))


class Report(unittest.TestCase):
    def test_report_tables(self):
        with tempfile.TemporaryDirectory() as d:
            run = Path(d)
            (run / "sysid").mkdir()
            (run / "work" / "rl").mkdir(parents=True)
            (run / "sysid" / "c1.sysid.json").write_text(json.dumps(sysid_result("c1")))
            thin = dict(sysid_result("c2"), held_out=None, notes=["too little data"], kept={})
            (run / "sysid" / "c2.sysid.json").write_text(json.dumps(thin))
            ft = dict(combo="c1", accepted=True, why="faster", before=dict(corrected=ev(120.0), sim3=ev(119.0)), after=dict(corrected=ev(118.5), sim3=ev(119.2)),
                      agreement=dict(sim3=dict(frames=10, steer=0.05, gas=0.2, brake=0.1), sim2real=dict(frames=10, steer=0.04, gas=0.18, brake=0.1)))
            (run / "work" / "rl" / "c1.finetune.json").write_text(json.dumps(ft))
            md = F.report(run).read_text()
            self.assertIn("1.20 → **0.80** m", md)
            self.assertIn("2.50 → **1.10**", md)
            self.assertIn("too little data", md)
            self.assertIn("2:00.000", md)
            self.assertIn("1:58.500", md)
            self.assertIn("**accepted**", md)
            self.assertIn("README.md", md)
            m = json.loads((run / "report" / "metrics.json").read_text())
            self.assertTrue(m["finetune"]["c1"]["accepted"])


class PPOWithTheseSettings(unittest.TestCase):
    def test_two_updates_in_a_corrected_ring(self):
        from laptrace_ml.rl import Actor, ppo
        from laptrace_ml.train import GRU

        r = 200.0
        tr = fake_track(curv=-1 / r, n=int(2 * math.pi * r), width=6.0, dyn=sim3_car())
        tr.eval_start = lambda: [0.0, 0.0, 0.0, 20.0, 0.0]
        tr.starts = torch.tensor([[float(s), 0.0, 0.0, 20.0, 0.0] for s in range(0, 1200, 50)]).numpy()
        t1 = S.corrected(tr, sysid_result())
        dev = torch.device("cpu")
        d_in = len(NORM["mu"])
        init = Actor(GRU(d_in)).state_dict()
        with tempfile.TemporaryDirectory() as d:
            a = F.train_args(updates=2, minutes=2.0, envs=16, seed=0, partial=Path(d) / "c.partial.pt")
            a.rollout, a.minibatch, a.warmup = 16, 128, 0
            actor, critic, hist, best = ppo(t1, GRU(d_in), NORM, d_in, dev, a, log=lambda m: None, init_state=init)
        self.assertEqual(hist[-1]["update"], 2)
        e = F.evaluate(t1, NORM, actor, dev)
        self.assertEqual(e["rand_cars"], F.EVAL_CARS)
        self.assertIsNone(e["lap_s"])  # an untrained GRU does not lap


if __name__ == "__main__":
    unittest.main()
