"""sysid.py (#249) without a database or a game.

Run from ml/:  python -m unittest discover -s tests -v

A "real" car -- the sim3 test car with less steering (G x 0.85), one step more
dead time, weaker throttle (x 0.85) and brakes (x 0.9) -- is driven round a
winding fake track by a simple line follower, and its frames are written as a
shadow log. sysid starts from the unchanged car and must find the changes and
lower the sim-vs-real error on the held-out laps.
"""

from __future__ import annotations

import json
import math
import sys
import tempfile
import unittest
from pathlib import Path

import numpy as np
import torch

from laptrace_ml import dynamics as Y
from laptrace_ml import env as E
from laptrace_ml import sysid as S

sys.path.insert(0, str(Path(__file__).parent))
from test_dynamics import NORM, fake_track, logit, sim3_car  # noqa: E402

N_TRACK = 9000
REAL = dict(G=0.85, delay=1, accel=0.85, brake=0.9)


def curv_profile(s):
    return 0.008 * np.sin(2 * np.pi * s / 400) + 0.003 * np.sin(2 * np.pi * s / 157)


def winding_track(dyn=None) -> E.Track:
    tr = fake_track(n=N_TRACK, dyn=dyn or sim3_car(delay=0))
    s = np.arange(N_TRACK, dtype=float)
    tr.curv = curv_profile(s)
    h = -np.cumsum(tr.curv)  # + curvature = left turn = atan2(z, x) decreasing (left-handed world)
    tr.p = np.stack([np.cumsum(np.cos(h)), np.cumsum(np.sin(h))], axis=1)
    t = np.roll(tr.p, -1, axis=0) - np.roll(tr.p, 1, axis=0)
    t[0], t[-1] = t[1], t[-2]
    tr.t = t / np.linalg.norm(t, axis=1, keepdims=True)
    tr.left = np.stack([tr.t[:, 1], -tr.t[:, 0]], axis=1)
    return tr


def real_track(base: E.Track) -> E.Track:
    P = Y.DynFit(**base.dyn.to_json())
    P.G *= REAL["G"]
    P.delay = REAL["delay"]
    return S.corrected(base, dict(dyn=P.to_json(), scales=dict(accel=REAL["accel"], brake=REAL["brake"], coast=1.0, lat=1.0)))


def drive_log(tr: E.Track, steps=4800, lap_steps=960, seed=1) -> dict:
    """A line follower with a little noise drives the 'real' car; frames in shadow.py's shape."""
    rng = np.random.default_rng(seed)
    env = E.LapEnv(tr, NORM, 1, torch.device("cpu"), max_steps=10**9, kind="dynamic")
    env.reset(state=[10.0, 0.0, 0.0, 22.0, 0.0])
    P = tr.dyn
    frames, t = [], 0.0
    wob = 0.0
    for k in range(steps):
        s, n, psi, v = float(env.s[0]), float(env.n_[0]), float(env.psi[0]), float(env.v[0])
        look = s + v * 0.4
        kap = float(curv_profile(np.array([look]))[0])
        wob = 0.97 * wob + rng.normal(0, 0.004)
        steer = float(Y.steer_for(P, kap, v)) + 0.03 * n + 0.35 * psi + wob
        vt = min(math.sqrt(0.75 * 12.0 / max(abs(kap), 1e-4)), 31.0) + 3 * math.sin(k / 40)
        gas = float(np.clip((vt - v) * 0.6, 0.001, 0.999))
        brake = float(np.clip((v - vt) * 0.4, 0.001, 0.999))
        _, done, _, _ = env.step(torch.tensor([[steer, logit(gas), logit(brake)]], dtype=torch.float32))
        t += 1 / 30
        s, n = float(env.s[0]), float(env.n_[0])
        x, z = tr.world(np.array([s]), np.array([n]))[0]
        frames.append(dict(t=round(t, 4), w=t, lap=1 + k // lap_steps, pos=(s % tr.length) / tr.length, v=float(env.v[0]) * 3.6, x=float(x), z=float(z),
                           st=s % tr.length, off=n, gs=float(np.clip(steer, -1, 1)), gg=gas, gb=brake, cs=0.0, cg=0.5, cb=0.0))
        if bool(done[0]):
            env.reset(state=[s + 50, 0.0, 0.0, 22.0, 0.0])
            t += 1.0  # a gap: a new segment
    return dict(path="test.jsonl", header=dict(kind="header", mode="replay", combo=tr.combo), frames=frames, laps=[], end=None)


class Identify(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.base = winding_track()
        cls.log = drive_log(real_track(cls.base))
        cls.res = S.identify(cls.base, [cls.log], seen={1, 2, 3}, log=lambda m: None)

    def test_held_out_laps_are_the_unseen_ones(self):
        self.assertEqual(self.res["laps_held_out"], [4, 5])
        self.assertEqual(self.res["held_out_rule"], "laps not in the policy's dataset")
        self.assertGreater(self.res["windows_held_out"], 20)

    def test_finds_the_throttle_and_brakes(self):
        sc = self.res["scales"]
        self.assertAlmostEqual(sc["accel"], REAL["accel"], delta=0.06)
        self.assertAlmostEqual(sc["brake"], REAL["brake"], delta=0.08)
        self.assertLessEqual(sc["lat"], 1.0)

    def test_finds_the_steering(self):
        g = self.res["dyn"]["G"] / self.res["base_dyn"]["G"]
        self.assertTrue(self.res["kept"]["fit"])
        # the dead time and the column lag trade off against G over 1.5 s, so G alone is not pinned to 0.85
        self.assertLess(g, 0.97)
        self.assertGreater(g, 0.75)

    def test_error_falls_on_held_out_laps(self):
        b, a = self.res["held_out"]["before"], self.res["held_out"]["after"]
        self.assertLess(a["offset_m"], 0.8 * b["offset_m"])
        self.assertLess(a["yaw_dps"], b["yaw_dps"])
        self.assertLess(a["speed_kmh"], 0.6 * b["speed_kmh"])

    def test_corrected_track_is_the_fitted_car(self):
        t1 = S.corrected(self.base, self.res)
        self.assertAlmostEqual(float(t1.env.accel[0]), float(self.base.env.accel[0]) * self.res["scales"]["accel"], places=4)
        self.assertEqual(t1.dyn.G, self.res["dyn"]["G"])
        self.assertNotEqual(self.base.dyn.G, t1.dyn.G)

    def test_the_drivers_own_grip_is_never_scaled_down(self):
        # The floor is what his best lap held: a grip scale below 1 must not take it away.
        res = dict(self.res, scales=dict(self.res["scales"], lat=0.9))
        t1 = S.corrected(self.base, res)
        np.testing.assert_array_equal(t1.floor_ay, self.base.floor_ay)
        self.assertAlmostEqual(float(t1.env.lat[5]), float(self.base.env.lat[5]) * 0.9, places=4)

    def test_json_round_trip(self):
        json.loads(json.dumps(self.res))


class SameCar(unittest.TestCase):
    def test_no_change_found_when_the_real_car_is_the_sim3_car(self):
        base = winding_track()
        res = S.identify(base, [drive_log(base, steps=3000, lap_steps=600, seed=2)], seen={1, 2, 3}, log=lambda m: None)
        sc = res["scales"]
        self.assertAlmostEqual(sc["accel"], 1.0, delta=0.04)
        self.assertAlmostEqual(sc["brake"], 1.0, delta=0.05)
        self.assertAlmostEqual(res["dyn"]["G"] / res["base_dyn"]["G"], 1.0, delta=0.06)


class Logs(unittest.TestCase):
    def test_reads_a_cut_log(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "x-live.jsonl"
            p.write_text('{"kind":"header","mode":"live","combo":"test"}\n{"t":0.0,"lap":0,"gs":0.1}\n{"t":0.03,"la')
            lg = S.read_log(p)
            self.assertEqual(lg["header"]["mode"], "live")
            self.assertEqual(len(lg["frames"]), 1)
            self.assertEqual(S.find_logs([Path(d)]), [p])

    def test_segments_split_at_gaps_flags_and_laps(self):
        tr = winding_track()
        lg = drive_log(tr, steps=600, lap_steps=300)
        lg["frames"][100]["bad"] = "off track"
        lg["frames"][450]["t"] += 2.0
        segs = S.segments([lg], tr)
        # 0-99 | 101-299 | 300-449 | 450-599 (the gap)
        self.assertEqual(len(segs), 4)
        self.assertEqual([s["lap"] for s in segs], [1, 1, 2, 2])

    def test_live_laps_are_unique_per_session(self):
        tr = winding_track()
        a, b = drive_log(tr, steps=200, lap_steps=1000), drive_log(tr, steps=200, lap_steps=1000)
        for lg in (a, b):
            lg["header"]["mode"] = "live"
        laps = {s["lap"] for s in S.segments([a, b], tr)}
        self.assertEqual(len(laps), 2)
        self.assertTrue(all(l >= S.LIVE_LAP_BASE for l in laps))

    def test_other_combos_ignored(self):
        tr = winding_track()
        lg = drive_log(tr, steps=200)
        lg["header"]["combo"] = "other"
        self.assertEqual(S.segments([lg], tr), [])

    def test_split_rules(self):
        self.assertEqual(S.split_laps([1, 2, 3, 4, 5], {1, 2, 3}), ([1, 2, 3], [4, 5], "laps not in the policy's dataset"))
        tr, ho, how = S.split_laps([1, 2, 3, 4, 5, 6, 7, 8], {1, 2, 3, 4, 5, 6, 7, 8})
        self.assertEqual(ho, [2, 6])
        tr, ho, how = S.split_laps([S.LIVE_LAP_BASE + 1, S.LIVE_LAP_BASE + 2], {1})
        self.assertIn("every", how)

    def test_too_little_data_changes_nothing(self):
        tr = winding_track()
        res = S.identify(tr, [drive_log(tr, steps=200)], seen=set(), log=lambda m: None)
        self.assertEqual(res["scales"], dict(accel=1.0, brake=1.0, coast=1.0, lat=1.0))
        self.assertEqual(res["dyn"], res["base_dyn"])
        self.assertTrue(res["notes"])


class ReplayTheSim3Car(unittest.TestCase):
    def window(self, Wn=10, v0=20.0):
        z = lambda *sh: np.zeros(sh)
        return dict(s0=np.array([10.0]), n0=z(1), p0=z(1), k0=z(1), v0=np.array([v0]), steer=z(1, Wn + Y.DELAY_MAX),
                    gas=np.ones((1, Wn + Y.DELAY_MAX)), brake=z(1, Wn + Y.DELAY_MAX), v=np.full((1, Wn), v0), yaw=z(1, Wn), off=z(1), lap=np.array([1]))

    def test_full_gas_on_a_straight_follows_the_scaled_envelope(self):
        tr = fake_track(dyn=sim3_car())
        rep = S.Replay(self.window(), tr)
        _, _, v = rep.run(tr.dyn)
        self.assertAlmostEqual(float(v[0, -1]) - 20.0, 4.0 * 10 / 30, delta=0.05)  # ACC = 4 m/s^2
        _, _, v2 = rep.run(tr.dyn, dict(S.UNIT, accel=0.5))
        self.assertAlmostEqual(float(v2[0, -1]) - 20.0, 2.0 * 10 / 30, delta=0.05)

    def test_matches_the_lap_environment(self):
        """The replay is env.LapEnv's car: the same inputs give the same speed and path."""
        tr = winding_track()
        lg = drive_log(tr, steps=300, lap_steps=1000)
        win = S.windows(S.segments([lg], tr))
        e = S.Replay(win, tr).errors(tr.dyn)
        # start states come from the frames (heading from two positions, yaw from path curvature): close, not exact
        self.assertLess(e["speed_kmh"], 0.3)
        self.assertLess(e["offset_m"], 0.25)

    def test_no_windows(self):
        win = S.windows([])
        self.assertEqual(S.Replay(win, winding_track()).errors(sim3_car())["offset_m"], 0.0)


if __name__ == "__main__":
    unittest.main()
