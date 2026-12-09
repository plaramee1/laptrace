"""One pedal at a time: the policy never brakes against the throttle, in the sim or live."""

import unittest

import numpy as np
import torch

from laptrace_ml import drive as D
from laptrace_ml.data import pedals


class PedalsTest(unittest.TestCase):
    def test_floats(self):
        self.assertEqual(pedals(0.80, 0.04), (0.80 - 0.04, 0.0))
        self.assertEqual(pedals(0.98, 0.01), (0.98 - 0.01, 0.0))
        g, b = pedals(0.05, 0.9)
        self.assertEqual(g, 0.0)
        self.assertAlmostEqual(b, 0.85)
        self.assertEqual(pedals(0.0, 0.0), (0.0, 0.0))

    def test_tensors(self):
        g, b = pedals(torch.tensor([0.3, 0.1]), torch.tensor([0.25, 0.6]))
        self.assertTrue(torch.allclose(g, torch.tensor([0.05, 0.0])))
        self.assertTrue(torch.allclose(b, torch.tensor([0.0, 0.5])))

    def test_live_policy_sends_one_pedal(self):
        # gas logit 1.4 (0.80), brake logit -3.2 (0.04): the pad gets 0.76 gas, no brake.
        norm = {"mu": [0.0] * 23, "sd": [1.0] * 23, "steer_mu": 0.0, "steer_sd": 1.0}
        p = D.Policy(lambda h: np.array([0.0, 1.386, -3.178]), norm, "c", line=None)
        s, g, b = p.step(np.zeros(23))
        self.assertAlmostEqual(g, 0.80 - 0.04, places=2)
        self.assertEqual(b, 0.0)


if __name__ == "__main__":
    unittest.main()
