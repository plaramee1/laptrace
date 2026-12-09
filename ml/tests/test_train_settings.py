"""Training settings stored with a model (data.train_settings): the gas floor, the reward
measured against the sim's ideal lap and the off penalty — read by the sim and the live driver."""

from __future__ import annotations

import unittest
from unittest import mock

import numpy as np
import torch

from laptrace_ml import drive as D
from laptrace_ml import env as E
from laptrace_ml.data import pedals, train_settings
from test_dynamics import NORM, fake_track, logit


class GasFloor(unittest.TestCase):
    def test_floats(self):
        self.assertEqual(pedals(0.7, 0.02, 0.6), (1.0 - 0.02, 0.0))
        self.assertEqual(pedals(0.5, 0.02, 0.6), (0.5 - 0.02, 0.0))  # under the floor: as asked
        g, b = pedals(0.7, 0.3, 0.6)  # braking: no floor
        self.assertAlmostEqual(g, 0.4)
        self.assertEqual(pedals(0.7, 0.02), (0.7 - 0.02, 0.0))  # no floor: as before

    def test_tensors(self):
        g, b = pedals(torch.tensor([0.7, 0.5, 0.7]), torch.tensor([0.0, 0.0, 0.3]), 0.6)
        self.assertTrue(torch.allclose(g, torch.tensor([1.0, 0.5, 0.4])))
        self.assertTrue(torch.allclose(b, torch.zeros(3)))

    def test_live_policy_applies_the_models_floor(self):
        # gas logit 0.85 (0.70), brake logit -4 (0.02)
        act = lambda h: np.array([0.0, 0.847, -3.9])
        s, g, b = D.Policy(act, train_settings(NORM, gas_floor=0.6), "c", line=None).step(np.zeros(23))
        self.assertAlmostEqual(g, 1.0 - 0.02, places=2)
        s, g, b = D.Policy(act, NORM, "c", line=None).step(np.zeros(23))
        self.assertAlmostEqual(g, 0.70 - 0.02, places=2)

    def test_sim_applies_the_models_floor(self):
        a = torch.tensor([[0.0, logit(0.7), logit(0.02)]])
        for norm, want in ((NORM, 0.68), (train_settings(NORM, gas_floor=0.6), 0.98)):
            env = E.LapEnv(fake_track(), norm, 1, torch.device("cpu"), kind="dynamic")
            env.reset(state=[0.0, 0.0, 0.0, 30.0, 0.0])
            _, _, _, info = env.step(a)
            self.assertAlmostEqual(float(info["gas"][0]), want, places=3)


class Settings(unittest.TestCase):
    def test_none_keeps_the_norms_own(self):
        n1 = train_settings(NORM, gas_floor=0.6, reward="ideal", off_penalty=5)
        self.assertEqual((n1["gas_floor"], n1["reward"], n1["off_penalty"]), (0.6, "ideal", 5))
        self.assertNotIn("gas_floor", NORM)  # not changed in place
        n2 = train_settings(n1)  # a fine-tune of it inherits them
        self.assertEqual(n2, n1)
        self.assertEqual(train_settings(n1, off_penalty=8)["off_penalty"], 8)

    def test_unknown_reward(self):
        with self.assertRaises(ValueError):
            train_settings(NORM, reward="fast")
        with self.assertRaises(ValueError):
            E.LapEnv(fake_track(), dict(NORM, reward="fast"), 1, torch.device("cpu"), kind="dynamic")


class Reward(unittest.TestCase):
    def rewards(self, norm, steps=40):
        env = E.LapEnv(fake_track(), norm, 1, torch.device("cpu"), kind="dynamic")
        env.reset(state=[100.0, 0.0, 0.0, 30.0, 0.0])
        a = torch.tensor([[0.0, logit(0.5), logit(0.01)]])
        return [float(env.step(a)[0][0]) for _ in range(steps)]

    def test_ideal_scores_against_the_ideal_lap(self):
        # The ideal lap at 40 m/s everywhere: each step costs what it covers in DT.
        with mock.patch.object(E, "simlap_speed", lambda tr: np.full(tr.n, 40.0)):
            ideal = self.rewards(train_settings(NORM, reward="ideal"))
        progress = self.rewards(NORM)
        for p, i in zip(progress, ideal):
            self.assertAlmostEqual(p - i, E.REWARD_PER_M * 40.0 * E.DT, places=4)
        self.assertLess(sum(ideal), 0)  # slower than the ideal lap: a loss

    def test_off_penalty(self):
        def off(norm):
            env = E.LapEnv(fake_track(width=2.0), norm, 1, torch.device("cpu"), kind="dynamic")
            env.reset(state=[100.0, 1.9, 0.3, 30.0, 0.0])  # heading for the left edge
            a = torch.tensor([[0.0, logit(0.5), logit(0.01)]])
            for _ in range(60):
                r, done, _, _ = env.step(a)
                if bool(done[0]):
                    return float(r[0])
            self.fail("never went off")

        self.assertAlmostEqual(off(train_settings(NORM, off_penalty=5.0)) - off(NORM), E.OFF_PENALTY - 5.0, places=3)


if __name__ == "__main__":
    unittest.main()
