"""#405: the compiled dynamic step drives exactly like the eager one (GPU only)."""

from __future__ import annotations

import os
import unittest
from unittest import mock

import torch

from laptrace_ml import env as E
from test_dynamics import NORM, fake_track


@unittest.skipUnless(torch.cuda.is_available(), "needs a GPU: the step is only compiled on CUDA")
class CompiledStep(unittest.TestCase):
    def drive(self, compile_: bool):
        dev = torch.device("cuda")
        with mock.patch.dict(os.environ, {"LAPTRACE_COMPILE": "1" if compile_ else "0"}):
            env = E.LapEnv(fake_track(curv=1 / 200), NORM, 64, dev, max_steps=10**6, kind="dynamic", rand=True, seed=5)
            env.reset()
            g = torch.Generator(device=dev).manual_seed(1)
            for _ in range(120):
                act = torch.randn(64, 3, device=dev, generator=g) * 0.3 + torch.tensor([0.0, 1.0, -3.0], device=dev)
                env.step(act)
        return env.s.clone(), env.v.clone()

    def test_compiled_matches_eager(self):
        s0, v0 = self.drive(False)
        s1, v1 = self.drive(True)
        self.assertLess(float((s0 - s1).abs().max()), 0.05)
        self.assertLess(float((v0 - v1).abs().max()), 0.01)

    def test_cpu_is_never_compiled(self):
        env = E.LapEnv(fake_track(), NORM, 4, torch.device("cpu"), kind="dynamic")
        self.assertIs(E._dyn_step(env), E.LapEnv._step_dynamic)


if __name__ == "__main__":
    unittest.main()
