"""#377: the policy's inputs include the car's own motion (yaw rate, ay, ax, steer, slide)."""

from __future__ import annotations

import unittest

import numpy as np
import torch

from laptrace_ml import data as Dt
from laptrace_ml import drive as D
from laptrace_ml import env as E
from laptrace_ml.rl import Actor
from laptrace_ml.train import GRU
from laptrace_ml.widen import widen_state

from tests.test_dynamics import NORM, fake_track, run

WIDE = Dt.widen_norm(NORM)
D_NEW = Dt.BASE_OBS + len(Dt.DYN_OBS)


class Widen(unittest.TestCase):
    def test_widened_actor_drives_like_its_parent(self):
        torch.manual_seed(0)
        old = Actor(GRU(Dt.BASE_OBS)).eval()
        for p in old.parameters():
            torch.nn.init.normal_(p, std=0.3)
        new = Actor(GRU(D_NEW)).eval()
        new.load_state_dict(widen_state(old.state_dict(), Dt.BASE_OBS, D_NEW))
        x = torch.randn(4, E.SEQ, Dt.BASE_OBS)
        extra = torch.randn(4, E.SEQ, len(Dt.DYN_OBS)) * 5
        with torch.no_grad():
            torch.testing.assert_close(new(torch.cat([x, extra], dim=2)), old(x))

    def test_norm(self):
        self.assertEqual(len(WIDE["mu"]), D_NEW)
        self.assertTrue(Dt.has_dyn(WIDE))
        self.assertFalse(Dt.has_dyn(NORM))
        self.assertFalse(Dt.has_dyn(3))  # the tests' toy policies


class SimInputs(unittest.TestCase):
    def test_left_turn_is_positive_yaw_and_ay(self):
        # The test car: steer + = right (G < 0), as AC. A left turn must read yaw > 0 and ay > 0,
        # as AC's angular_vel[1] and acc_g[0] did on the live drive of 2026-12-07.
        env = E.LapEnv(fake_track(), WIDE, 1, torch.device("cpu"), max_steps=10**9, kind="dynamic")
        env.reset(state=[10.0, 0.0, 0.0, 25.0, 0.0])
        self.assertEqual(tuple(env.hist.shape[1:]), (E.SEQ, D_NEW))
        run(env, -0.05, 0.3, 0.0, 45)
        o = env.obs()[0].numpy()
        yaw, ay, steer = o[Dt.BASE_OBS + 0] * 0.5, o[Dt.BASE_OBS + 1] * 8.0, o[Dt.BASE_OBS + 3]
        self.assertGreater(yaw, 0.05)
        self.assertGreater(ay, 1.0)
        self.assertAlmostEqual(steer, -0.05, places=3)
        self.assertAlmostEqual(yaw * float(env.v[0]), ay, delta=0.25 * ay)  # steady: ay = v r

    def test_base_models_unchanged(self):
        env = E.LapEnv(fake_track(), NORM, 1, torch.device("cpu"), max_steps=10**9, kind="dynamic")
        env.reset(state=[10.0, 0.0, 0.0, 25.0, 0.0])
        self.assertEqual(env.obs().shape[1], Dt.BASE_OBS)


class GameInputs(unittest.TestCase):
    def snap(self):
        return dict(connected=True, game="ac", physics=dict(speed_kmh=90.0, angular_vel=[0.0, 0.3, 0.0], acc_g=[0.8, 1.0, -0.2], steer=-0.1),
                    graphics=dict(status=2, coords=[1.0, 0.0, 2.0]))

    def test_frame_reads_acc_g(self):
        f = D.frame_from_snapshot(self.snap(), 0.0)
        self.assertAlmostEqual(f.yaw_rate, 0.3)
        self.assertAlmostEqual(f.ay, 0.8 * 9.81, places=4)
        self.assertAlmostEqual(f.ax, -0.2 * 9.81, places=4)

    def test_policy_appends_dyn_like_the_sim(self):
        seen = []

        def act(h):
            seen.append(h[-1].copy())
            return np.zeros(3)

        p = D.Policy(act, WIDE, "c", None, steer_rate=None, steer_lock=1.0)
        p.steer = -0.04
        raw = np.zeros(Dt.BASE_OBS)
        raw[0] = 25.0
        p.step(raw, dyn=(0.3, 6.0, -1.0))
        x = seen[0]
        self.assertEqual(len(x), D_NEW)
        want = Dt.dyn_raw(0.3, 6.0, -1.0, -0.04, 25.0)
        np.testing.assert_allclose(x[Dt.BASE_OBS:] * np.asarray(WIDE["sd"][Dt.BASE_OBS:]) + np.asarray(WIDE["mu"][Dt.BASE_OBS:]), want, rtol=1e-9)
        self.assertAlmostEqual(want[4], 0.3 - 6.0 / 25.0)
        with self.assertRaises(ValueError):
            p.step(raw)

    def test_sim_and_game_slide_agree(self):
        v = torch.tensor([25.0, 3.0])
        sim = E.dyn_raw(torch.tensor([0.3, 0.1]), torch.tensor([6.0, 0.2]), torch.tensor([-1.0, 0.0]), torch.tensor([-0.04, 0.0]), v).numpy()
        np.testing.assert_allclose(sim[0], Dt.dyn_raw(0.3, 6.0, -1.0, -0.04, 25.0), rtol=1e-6)
        np.testing.assert_allclose(sim[1], Dt.dyn_raw(0.1, 0.2, 0.0, 0.0, 3.0), rtol=1e-6)


if __name__ == "__main__":
    unittest.main()


class ReplayedLaps(unittest.TestCase):
    def test_yaw_and_acc_follow_acs_signs(self):
        # A recorded lap replayed as snapshots: yaw rate and lateral g + to the left, as AC sends them;
        # left = RefLine's + curvature.
        from tests.test_drive import CAR, GAME, LAYOUT, TRACK, R, V, ring_samples

        sm = ring_samples()
        ref = Dt.RefLine(np.stack([sm[:, 8], sm[:, 10]], axis=1)[::10], "test")
        side = np.sign(np.median(ref.curv))
        sn = list(D.lap_snapshots(sm, GAME, TRACK, LAYOUT, CAR))[20:-20]
        yaw = np.median([s["physics"]["angular_vel"][1] for s in sn])
        lat = np.median([s["physics"]["acc_g"][0] for s in sn])
        self.assertEqual(np.sign(yaw), side)
        self.assertAlmostEqual(abs(yaw), V / R, delta=0.02 * V / R)
        self.assertAlmostEqual(lat * 9.81, yaw * V, delta=0.02 * abs(yaw * V))


class Kerbs(unittest.TestCase):
    def test_off_at_the_edge_and_a_cost_before_it(self):
        # #379: the kerbs are not free track. Off when the centre crosses the edge; the last
        # EDGE_SOFT_M before it cost up to EDGE_PENALTY a step.
        env = E.LapEnv(fake_track(width=3.0), NORM, 4, torch.device("cpu"), max_steps=10**9, kind="dynamic")
        env.reset(state=[10.0, 0.0, 0.0, 25.0, 0.0])
        env.n_ = torch.tensor([0.0, 2.8, -2.7, 2.6])
        wl, wr = env.width_at(env.s)
        cost = env.edge_cost(wl, wr).tolist()
        self.assertEqual(cost[0], 0.0)
        self.assertAlmostEqual(cost[1], E.EDGE_PENALTY * 0.5, places=5)
        self.assertAlmostEqual(cost[2], E.EDGE_PENALTY * 0.25, places=5)
        self.assertAlmostEqual(cost[3], 0.0, places=5)
        env.n_ = torch.tensor([3.05, 0.0, 0.0, 0.0])
        _, done, _, info = env.step(torch.zeros(4, 3))
        self.assertTrue(bool(info["off"][0]))
        self.assertFalse(bool(info["off"][1]))
