"""sim3's DAgger warm start (bc.py), on a ring without a database or a game.

Run from ml/:  python -m unittest tests.test_bc -v
"""

from __future__ import annotations

import math
import unittest

import torch

from laptrace_ml import bc
from laptrace_ml import env as E
from laptrace_ml.rl import Actor
from laptrace_ml.train import GRU

from tests.test_dynamics import NORM, R_RING, fake_track, sim3_car

DEV = torch.device("cpu")


def ring():
    n = int(2 * math.pi * R_RING)
    tr = fake_track(curv=-1 / R_RING, n=n, width=6.0, dyn=sim3_car())
    v = 0.85 * math.sqrt(12.0 * R_RING)
    tr.starts = torch.tensor([[s, 0.0, 0.0, v, 0.0] for s in range(0, n, 50)]).numpy()
    tr.eval_start = lambda: [0.0, 0.0, 0.0, v, 0.0]
    return tr


class Labels(unittest.TestCase):
    def test_teacher_labels_are_bounded(self):
        tr = ring()
        env = E.LapEnv(tr, NORM, 8, DEV, max_steps=100, kind="dynamic")
        env.reset()
        drv = E.TrackingDriver(tr, NORM, DEV, speed_scale=bc.teacher_scale(tr)).bind(env)
        env.step(bc.label(drv))
        y = bc.label(drv)
        self.assertEqual(tuple(y.shape), (8, 3))
        self.assertTrue(bool((y[:, 1:].abs() <= bc.LOGIT_MAX + 1e-6).all()))
        self.assertTrue(bool(torch.isfinite(y).all()))


class Dagger(unittest.TestCase):
    def test_student_learns_the_teacher(self):
        """A few rounds on a ring: the student's error to the teacher falls, and the best policy is returned."""
        torch.manual_seed(0)
        tr = ring()
        actor = Actor(GRU(len(NORM["mu"]))).to(DEV)
        logs = []
        actor, hist, best = bc.dagger(tr, actor, NORM, DEV, rounds=4, envs=16, steps=60, epochs=3, batch=256, rand=False,
                                      every=2, cars=[{}], eval_every=2, log=logs.append)
        errs = [h["mse_before"][0] for h in hist[1:] if "mse_before" in h]
        self.assertLess(errs[-1], errs[0])
        self.assertIn("round", best)
        self.assertEqual([h["round"] for h in hist], list(range(5)))
        self.assertEqual(hist[1]["teacher_share"], 1.0)
        self.assertLess(hist[-1]["teacher_share"], hist[2]["teacher_share"])


if __name__ == "__main__":
    unittest.main()
