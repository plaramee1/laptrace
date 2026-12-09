"""Made-up tracks (synth.py) are closed, drivable and survive the sim; inputs v2 have the right width."""

import unittest

import numpy as np
import torch

from laptrace_ml import data as Dt
from laptrace_ml import env as E
from laptrace_ml import synth

from test_dynamics import fake_track


class SynthTest(unittest.TestCase):
    def test_geometry_is_closed_and_not_too_tight(self):
        got = [g for g in (synth.geometry(s) for s in range(60)) if g is not None]
        self.assertGreater(len(got), 3)
        for p, curv in got:
            self.assertLess(np.hypot(*(p[0] - p[-1])), 2.0)
            self.assertLessEqual(np.abs(curv).max(), 1 / synth.MIN_RADIUS_M + 1e-9)
            # a closed loop turns once: total heading change = +-2 pi
            self.assertAlmostEqual(abs(curv.sum()), 2 * np.pi, delta=0.3)

    def test_a_made_up_track_runs_in_the_sim_with_v2_inputs(self):
        donor = fake_track()
        donor.info = dict(game="ac", track="t", layout="", car="test")
        tr = synth.make(3, donor)
        norm = Dt.v2_norm(0.0, 0.05)
        env = E.LapEnv(tr, norm, 4, torch.device("cpu"), max_steps=100, kind="dynamic")
        env.reset()
        self.assertEqual(env.hist.shape[-1], Dt.V2_BASE + len(Dt.DYN_OBS))
        x = env.obs() * env.sd + env.mu  # raw inputs
        wl = x[:, Dt.BASE_OBS]
        self.assertTrue(torch.all((wl >= 3.5) & (wl <= 7.0)))
        for _ in range(20):
            env.step(torch.zeros(4, 3))
        self.assertTrue(torch.isfinite(env.s).all())


if __name__ == "__main__":
    unittest.main()


class LiveV2Test(unittest.TestCase):
    def test_policy_builds_the_same_v2_inputs_as_the_sim(self):
        from laptrace_ml import drive as D

        n = 1000
        s = np.arange(n, dtype=float)
        p = np.stack([s, np.zeros(n)], 1)
        curv = np.where((s > 300) & (s < 400), 0.01, 0.0)
        line = D.Line(p, curv, wl=np.full(n, 4.0), wr=np.full(n, 6.0))
        norm = Dt.v2_norm(0.0, 0.05)
        seen = []
        pol = D.Policy(lambda h: (seen.append(h[-1]), np.zeros(3))[1], norm, "c", line)
        raw = np.zeros(Dt.BASE_OBS)
        raw[0] = 30.0
        pol.step(raw, dyn=(0.0, 0.0, 0.0), station=100.0)
        x = seen[-1] * np.array(norm["sd"]) + np.array(norm["mu"])
        self.assertEqual(len(x), Dt.V2_BASE + len(Dt.DYN_OBS))
        b = Dt.BASE_OBS
        np.testing.assert_allclose(x[b : b + 8], [4, 6] * 4, atol=1e-9)
        far = x[b + 8 : b + 8 + Dt.FAR_N]  # 330..600 m: the corner at 300-400 m is in the first four
        np.testing.assert_allclose(far[:3], 0.01, atol=1e-9)
        self.assertEqual(far[-1], 0.0)
