"""The track's slope in the sim (grade.py): a downhill speeds the car up, an uphill slows it."""

import unittest

import numpy as np
import torch

from laptrace_ml import env as E
from laptrace_ml import grade as Gr

from test_dynamics import fake_track, run, start


class ProfileTest(unittest.TestCase):
    def test_grade_from_heights(self):
        n = 400
        s = np.arange(n, dtype=float)
        ref = np.stack([s, np.zeros(n)], 1)
        # 5 % up for the first half, then down again (a closed loop)
        y = np.where(s < 200, 0.05 * s, 0.05 * (400 - s))
        pts = [np.stack([s + 0.3, y, np.full(n, 0.5)], 1)]
        g = Gr.from_points(ref, pts)
        self.assertAlmostEqual(float(np.median(g[50:150])), 0.05, places=3)
        self.assertAlmostEqual(float(np.median(g[250:350])), -0.05, places=3)

    def test_too_few_points_is_none(self):
        ref = np.stack([np.arange(400.0), np.zeros(400)], 1)
        self.assertIsNone(Gr.from_points(ref, [np.array([[1.0, 0.0, 0.0]])]))


class SlopeInTheSim(unittest.TestCase):
    def speed_after(self, grade, kind):
        tr = fake_track()
        tr.grade = None if grade is None else np.full(tr.n, grade)
        if kind == "dynamic":
            env = start(tr, v=30.0)
        else:
            env = E.LapEnv(tr, {"mu": [0.0] * 23, "sd": [1.0] * 23, "steer_mu": 0.0, "steer_sd": 1.0}, 1, torch.device("cpu"), max_steps=10**9, kind="point")
            env.reset(state=[10.0, 0.0, 0.0, 30.0, 0.0])
        run(env, 0.0, 0.0, 0.0, 60)  # 2 s coasting
        return float(env.v[0])

    def test_downhill_faster_uphill_slower(self):
        for kind in ("dynamic", "point"):
            flat, down, up = self.speed_after(None, kind), self.speed_after(-0.05, kind), self.speed_after(0.05, kind)
            # 5 % = 0.49 m/s^2 for 2 s: about 1 m/s either way
            self.assertAlmostEqual(down - flat, 2 * 9.81 * 0.05, delta=0.15, msg=kind)
            self.assertAlmostEqual(flat - up, 2 * 9.81 * 0.05, delta=0.15, msg=kind)
            self.assertEqual(self.speed_after(0.0, kind), flat)


if __name__ == "__main__":
    unittest.main()
