"""Setup sweep on the simulated car (#248), without a database, a GPU or a game.

Run from ml/:  python -m unittest tests.test_setupsweep -v
"""

from __future__ import annotations

import math
import unittest
from unittest import mock

import numpy as np
import torch

from laptrace_ml import env as E
from laptrace_ml import setupsweep as S

from tests.test_dynamics import NORM, R_RING, envelope, fake_track, sim3_car

DEV = torch.device("cpu")


def summ(delta, agree=1.0, n_paired=10, finished=13, finished_base=13, n=13):
    return dict(delta_s=delta, agree=agree, n_paired=n_paired, finished=finished, finished_base=finished_base, n=n)


class Stats(unittest.TestCase):
    def test_paired_only_counts_cars_that_finished_both(self):
        self.assertEqual(S.paired([60.0, None, 61.0, 62.0], [59.5, 60.0, None, 62.5]), [-0.5, 0.5])

    def test_summary(self):
        s = S.summary([60.0, 61.0, 62.0, None], [59.8, 60.7, 62.1, 63.0])
        self.assertAlmostEqual(s["delta_s"], -0.2)
        self.assertAlmostEqual(s["agree"], 2 / 3)
        self.assertEqual((s["n_paired"], s["finished"], s["finished_base"], s["n"]), (3, 4, 3, 4))

    def test_summary_with_nothing_finished(self):
        s = S.summary([None, None], [None, 60.0])
        self.assertIsNone(s["delta_s"])
        self.assertEqual(s["agree"], 0.0)

    def test_noise_floor_is_the_larger_probe(self):
        self.assertAlmostEqual(S.noise_floor([summ(0.02), summ(-0.05), summ(None)]), 0.05)
        self.assertEqual(S.noise_floor([]), 0.0)

    def test_bar_is_at_least_a_tenth(self):
        self.assertEqual(S.bar(0.0), 0.1)
        self.assertAlmostEqual(S.bar(0.1), 0.3)


class Confidence(unittest.TestCase):
    def test_noise(self):
        self.assertEqual(S.confidence(summ(-0.08), 0.0, None)[0], "noise")
        self.assertEqual(S.confidence(summ(-0.2), 0.1, None)[0], "noise")  # under 3 x the floor

    def test_high_when_the_cars_agree(self):
        lvl, why = S.confidence(summ(-0.3, agree=0.9), 0.02, -0.2)
        self.assertEqual(lvl, "high")
        self.assertIn("90 % of 10 cars agree", why)

    def test_another_driver_disagreeing_makes_it_low(self):
        lvl, why = S.confidence(summ(-0.3, agree=0.9), 0.02, +0.2)
        self.assertEqual(lvl, "low")
        self.assertIn("the line follower disagrees (+0.20 s)", why)
        self.assertEqual(S.confidence(summ(-0.3, agree=0.9), 0.02, +0.01)[0], "high")  # too small to count
        lvl, why = S.confidence(summ(-0.3, agree=0.9), 0.02, None, +0.3)
        self.assertEqual(lvl, "low")
        self.assertIn("the optimal lap disagrees (+0.30 s)", why)

    def test_rescore(self):
        v = dict(summ(-0.3, agree=0.9), knob="aero", step=-1, label="-1 step", follower_delta_s=0.2, simlap_delta_s=0.3,
                 confidence="medium", why=[])
        b = dict(summ(-0.3, agree=0.9), knob="brake_bias", step=2, label="+2 % front", follower_delta_s=None, simlap_delta_s=None,
                 confidence="noise", why=[])
        r = S.rescore(dict(noise_floor_s=0.01, variants=[v, b], suggestions=[]))
        self.assertEqual([x["confidence"] for x in r["variants"]], ["low", "high"])
        self.assertEqual([x["knob"] for x in r["suggestions"]], ["brake_bias"])

    def test_cars_lost_lower_it(self):
        self.assertEqual(S.confidence(summ(-0.3, agree=0.9, finished=11), 0.0, None)[0], "medium")
        self.assertEqual(S.confidence(summ(-0.3, agree=0.9, finished=9), 0.0, None)[0], "low")

    def test_split_cars_are_low(self):
        self.assertEqual(S.confidence(summ(-0.3, agree=0.55), 0.0, None)[0], "low")

    def test_too_few_cars(self):
        lvl, why = S.confidence(summ(-1.0, n_paired=3), 0.0, None)
        self.assertEqual(lvl, "low")
        self.assertIn("only 3 of 13", why[0])


class Suggestions(unittest.TestCase):
    def v(self, knob, step, delta, conf):
        return dict(knob=knob, step=step, label=S.step_label(knob, step), delta_s=delta, confidence=conf, why=[])

    def test_best_step_per_knob_gains_only(self):
        vs = [self.v("brake_bias", -2, -0.15, "high"), self.v("brake_bias", -4, -0.25, "medium"),
              self.v("brake_bias", 2, 0.3, "high"), self.v("balance", 1, -0.4, "low"),
              self.v("balance", 2, -0.12, "high"), self.v("grip", 2, -0.6, "high")]
        out = S.suggestions(vs, 0.0)
        self.assertEqual([(s["knob"], s["step"]) for s in out], [("brake_bias", -4), ("balance", 2)])
        self.assertEqual(out[0]["change"], "-4 % front")
        self.assertEqual(out[1]["setting"], "Anti-roll bars / springs")

    def test_nothing_under_the_bar(self):
        self.assertEqual(S.suggestions([self.v("brake_bias", 2, -0.2, "high")], 0.1), [])

    def test_never_grip(self):
        self.assertEqual(S.suggestions([self.v("grip", 1, -0.5, "high")], 0.0), [])


class Variants(unittest.TestCase):
    def test_aero_only_on_cars_with_a_wing(self):
        self.assertIn("aero", S.knobs_for("Ferrari 296 GT3"))
        self.assertNotIn("aero", S.knobs_for("ks_mazda_mx5_cup"))

    def test_step_labels(self):
        self.assertEqual(S.step_label("brake_bias", 2), "+2 % front")
        self.assertEqual(S.step_label("balance", -1), "-1 (toward the front grip)")
        self.assertEqual(S.step_label("aero", 1), "+1 step")
        self.assertEqual(S.step_label("aero", -2), "-2 steps")

    def test_variant_leaves_the_car_alone(self):
        tr = fake_track(dyn=sim3_car())
        bf, lb, cr = tr.dyn.brake_front, tr.dyn.lb, tr.dyn.cr
        t, g = S.variant(tr, "brake_bias", 2)
        self.assertAlmostEqual(t.dyn.brake_front, bf + 0.02)
        self.assertEqual(g, 1.0)
        t, _ = S.variant(tr, "balance", 1)
        self.assertGreater(t.dyn.lb, lb)
        self.assertAlmostEqual(t.dyn.cr, cr * (1 + S.BAL_STEP))
        self.assertEqual((tr.dyn.brake_front, tr.dyn.lb, tr.dyn.cr), (bf, lb, cr))
        t, g = S.variant(tr, "grip", -2)
        self.assertIs(t, tr)
        self.assertAlmostEqual(g, 0.98)

    def test_aero_adds_grip_with_speed_and_drag(self):
        env = envelope()
        a = S.aero_env(env, 0.0004, 2)
        v = S.bin_speeds(env)
        g = a.lat / env.lat
        self.assertTrue(np.all(np.diff(g) > 0))  # more with speed
        i = int(np.argmin(np.abs(v - S.V_AERO)))
        self.assertAlmostEqual(float(g[i]), 1 + 2 * S.AERO_GRIP * (v[i] / S.V_AERO) ** 2, places=5)
        self.assertTrue(np.all(a.accel <= env.accel))
        self.assertTrue(np.all(a.brake >= env.brake))
        less = S.aero_env(env, 0.0004, -1)
        self.assertTrue(np.all(less.lat <= env.lat) and np.all(less.accel >= env.accel))

    def test_aero_variant_moves_the_floor_and_drag(self):
        tr = fake_track(dyn=sim3_car())
        tr.floor_ay, tr.floor_v = np.full(tr.n, 10.0), np.full(tr.n, 50.0)
        t, _ = S.variant(tr, "aero", 1)
        self.assertTrue(np.all(t.floor_ay > 10.0))
        self.assertGreater(t.dyn.coast2, tr.dyn.coast2)
        self.assertTrue(np.all(tr.floor_ay == 10.0))

    def test_scale_cars(self):
        a, b = S.scale_cars([{}, {"grip": 0.9, "lag": 1}], 1.1)
        self.assertAlmostEqual(a["grip"], 1.1)
        self.assertAlmostEqual(b["grip"], 0.99)
        self.assertEqual(b["lag"], 1)

    def test_caveats_name_the_gap(self):
        c = S.caveats({}, 120.0, 107.0, None, True)
        self.assertTrue(any("89 %" in x for x in c))
        self.assertTrue(any("line follower did not finish" in x for x in c))
        self.assertTrue(any("assumed" in x for x in c))


class Sweep(unittest.TestCase):
    """The whole sweep on a ring, with the line follower standing in for the policy."""

    def test_sweep_on_a_ring(self):
        n = int(2 * math.pi * R_RING)
        tr = fake_track(curv=-1 / R_RING, n=n, width=8.0, dyn=sim3_car())
        tr.combo, tr.info = "test", dict(game="evo", track="Ring", layout="", car="Ferrari 296 GT3")
        v0 = 0.85 * math.sqrt(12.0 * R_RING)
        tr.eval_start = lambda: [0.0, 0.0, 0.0, v0, 0.0]
        tr.laps = {0: dict(meta=dict(k=0, lap_ms=int(n / v0 * 1000), valid=True))}
        driver = E.TrackingDriver(tr, NORM, DEV, speed_scale=0.9)
        knobs = {k: {**v, "steps": (-2, 2)} for k, v in S.KNOBS.items()}
        gates = []
        with mock.patch.object(S, "KNOBS", knobs), mock.patch.object(S, "FOLLOW_PACES", (0.9,)):
            r = S.sweep(tr, NORM, driver, DEV, log=lambda s: None, n_cars=2, gate=lambda: gates.append(1))
        self.assertEqual(r["track"], "Ring")
        self.assertIsNotNone(r["base"]["lap_s"])
        self.assertEqual(r["base"]["n"], 3)
        self.assertEqual(r["base"]["follower_pace"], 0.9)
        self.assertEqual({v["knob"] for v in r["variants"]}, {"brake_bias", "balance", "aero", "grip"})
        self.assertEqual(len(r["variants"]), 8)
        self.assertEqual(len(gates), 1 + 2 + 8)  # checked before every batch
        for v in r["variants"]:
            self.assertIn(v["confidence"], ("high", "medium", "low", "noise"))
        aero = [v for v in r["variants"] if v["knob"] == "aero"]
        self.assertTrue(all(v["simlap_delta_s"] is not None for v in aero))
        up = next(v for v in aero if v["step"] > 0)
        self.assertLess(up["simlap_delta_s"], 0)  # more downforce: the optimal lap is quicker on a ring
        grip = [v for v in r["variants"] if v["knob"] == "grip"]
        self.assertTrue(all(v["simlap_delta_s"] is not None for v in grip))
        self.assertLess(r["grip_s_per_pct"], 0)  # more grip: the optimal lap is quicker
        self.assertTrue(r["caveats"])
        md = S.markdown([r])
        self.assertIn("## Ring", md)
        self.assertEqual(md.count("| Brake bias |"), 2)


if __name__ == "__main__":
    unittest.main()
