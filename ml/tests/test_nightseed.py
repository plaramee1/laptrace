"""Night training seeded with your laps, and the 1.5 s failure in AC (#357).

Run from ml/:  python -m unittest discover -s tests -v

The fixture is one real night episode (2026-12-06, AC, Lime Rock no-chicane,
MX-5 Cup): the launch, the hand-over at 51.7 km/h and the drift off the left
edge ~1.5 s later, as drive.py logged it, with the 240 m of the policy's line
around it (fixtures/ac-limerock-20261206).

What it pins down: the policy's inputs built live from the game's frames are
the ones it was trained on (offset + = left, heading of the driven path, speed
in m/s, curvature ahead with + = left), so the failure is not an observation
mismatch; it is the hand-over state itself, slower than any start the policy
ever trained from. The night cycle now trains from those states.
"""

from __future__ import annotations

import json
import sqlite3
import sys
import tempfile
import unittest
import zlib
from pathlib import Path
from types import SimpleNamespace

import numpy as np

from laptrace_ml import drive as D
from laptrace_ml import finetune_real as F
from laptrace_ml import nightlearn as N
from laptrace_ml import sysid as S

sys.path.insert(0, str(Path(__file__).parent))

FIX = Path(__file__).parent / "fixtures" / "ac-limerock-20261206"
COMBO = "ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup"


def real_log() -> dict:
    return S.read_log(FIX / "handover.jsonl")


def line_slice():
    """The policy's line (drive.Line) over the fixture's 240 m, its first index, and a sysid-shaped
    track (full length, the slice filled in) for heading_err."""
    d = json.loads((FIX / "line.json").read_text())
    line = D.Line(np.array(d["p"]), np.array(d["curv"]), wl=np.full(len(d["p"]), 5.0), wr=np.full(len(d["p"]), 5.0))
    n, a = d["n"], d["first"]
    t, left = np.zeros((n, 2)), np.zeros((n, 2))
    t[a : a + line.n], left[a : a + line.n] = line.t, line.left
    track = SimpleNamespace(length=float(n), n=n, t=t, left=left, combo=COMBO)
    return line, a, track


def observe(line: D.Line, frames: list[dict]):
    obs = D.Observer(line)
    return [obs.update(f["x"], f["z"], f["v"] / 3.6) for f in frames]


class RealFramesObservation(unittest.TestCase):
    """drive.py's observation of real frames against the training definition (data.py, env.LapEnv)."""

    @classmethod
    def setUpClass(cls):
        cls.log = real_log()
        cls.line, cls.first, cls.track = line_slice()
        cls.fr = cls.log["frames"]
        cls.obs = observe(cls.line, cls.fr)
        cls.k0 = next(i for i, f in enumerate(cls.fr) if f.get("ph") == "handover")

    def test_the_fixture_is_the_failure(self):
        h = self.fr[self.k0]
        self.assertAlmostEqual(h["v"], 51.7, delta=0.5, msg="handed over at ~52 km/h")
        self.assertEqual(self.log["end"]["reason"], "off track: 0.8 m past the left edge")
        driven = self.fr[-1]["t"] - h["t"]
        self.assertLess(driven, 1.7, "off within ~1.5 s of the hand-over")

    def test_offset_and_station_are_the_logged_ones(self):
        # The log's st/off came from the full line; the slice must give the same (it is the same line),
        # to the log's rounding of x and z (1 cm).
        for f, o in zip(self.fr, self.obs):
            self.assertAlmostEqual(o.offset, f["off"], delta=0.01)
            self.assertAlmostEqual(o.station + self.first, f["st"], delta=0.05)

    def test_offset_plus_is_left_as_in_training(self):
        # It left by the LEFT edge (wl), with the offset positive: data.py's sign (+ = driver's left).
        last = self.fr[-1]
        self.assertGreater(last["off"], last["wl"])
        self.assertGreater(self.obs[-1].raw[1], 1.5)

    def test_heading_is_the_driven_paths(self):
        """Live: over the last two frames (drive.Observer); training: the centred difference of the path
        (data.py, sysid.heading_err). Within 0.01 rad of each other over the drift, and both see it."""
        x, z, st = (np.array([f[k] for f in self.fr], float) for k in ("x", "z", "st"))
        ref = S.heading_err(x, z, st, self.track)
        live = np.array([o.head_err for o in self.obs])
        sl = slice(self.k0 + 2, len(self.fr) - 1)
        self.assertLess(float(np.abs(live[sl] - ref[sl]).mean()), 0.01)
        self.assertGreater(live[-3], 0.12, "pointing ~8 degrees left of the line: the drift is in the input")

    def test_speed_in_metres_per_second_and_curvature_ahead(self):
        o, f = self.obs[self.k0], self.fr[self.k0]
        self.assertAlmostEqual(o.raw[0], f["v"] / 3.6, places=6)
        ahead = o.raw[3:]
        self.assertEqual(len(ahead), 20)
        # a long right-hand bend ahead (+ = left turn): negative, as data.RefLine signs it
        self.assertLess(float(ahead[:5].mean()), 0.0)
        np.testing.assert_allclose(ahead[:5], self.line.curv[np.round(o.station + np.arange(5) * 10).astype(int)])

    def test_policy_history_starts_at_the_hand_over(self):
        """At the hand-over the policy's memory is the hand-over frame repeated (as env.reset), not the launch."""
        seen = []
        pol = D.Policy(lambda h: (seen.append(h.copy()), np.zeros(3))[1], dict(mu=np.zeros(23), sd=np.ones(23), steer_mu=0.0, steer_sd=1.0), COMBO, self.line)
        pol.reset(steer=self.fr[self.k0]["gs"])
        pol.step(self.obs[self.k0].raw)
        self.assertEqual(seen[0].shape, (30, 23))
        np.testing.assert_allclose(seen[0], np.repeat(self.obs[self.k0].raw[None], 30, axis=0))


class LaunchStates(unittest.TestCase):
    def setUp(self):
        self.line, self.first, self.track = line_slice()

    def test_from_a_real_episode(self):
        ls = N.launch_states([real_log()], self.track)
        self.assertEqual(len(ls["handover"]), 1)
        st, off, head, v, steer = ls["handover"][0]
        self.assertAlmostEqual(st, 1684.6, delta=0.5)
        self.assertLess(abs(off), 0.05)
        self.assertLess(abs(head), 0.02)
        self.assertAlmostEqual(v * 3.6, 51.7, delta=0.5)
        # The 16,236 training starts of the Lime Rock policy were all 89 km/h or faster (your laps).
        self.assertLess(v * 3.6, 89.0)
        offs = [d[1] for d in ls["drift"]]
        self.assertGreater(max(offs), 0.9, "the drift toward the edge is kept to start from")
        self.assertTrue(all(-7.0 < o < 1.7 for o in offs), "never a state already past the edge")

    def test_no_hand_over_no_states(self):
        lg = real_log()
        lg["frames"] = [dict(f, ph="launch") for f in lg["frames"]]
        self.assertEqual(N.launch_states([lg], self.track), dict(handover=[], drift=[]))


class LaunchStarts(unittest.TestCase):
    launch = dict(handover=[[1684.6, 0.0, 0.0, 14.4, 0.0], [1690.0, 0.1, 0.01, 12.0, 0.0]], drift=[[1705.0, 1.0, 0.15, 16.7, 0.03]])

    def test_share_speeds_and_drift_part(self):
        x = F.launch_starts(self.launch, n_base=3000, length=2360.0)
        self.assertEqual(len(x), round(3000 * F.LAUNCH_SHARE / (1 - F.LAUNCH_SHARE)), "LAUNCH_SHARE of all")
        n_d = int(round(len(x) * F.DRIFT_PART))
        hand, drift = x[: len(x) - n_d], x[len(x) - n_d :]
        self.assertTrue(((hand[:, 3] * 3.6 >= 40.0) & (hand[:, 3] * 3.6 <= 70.0)).all())
        self.assertAlmostEqual(float(drift[:, 3].mean()), 16.7, places=6, msg="drift states keep their own speed")
        self.assertAlmostEqual(float(drift[:, 1].mean()), 1.0, delta=0.05)
        self.assertTrue(((x[:, 0] >= 0) & (x[:, 0] < 2360.0)).all())
        np.testing.assert_array_equal(x, F.launch_starts(self.launch, n_base=3000, length=2360.0), "seeded")

    def test_nothing_without_a_hand_over(self):
        self.assertEqual(len(F.launch_starts(dict(handover=[], drift=[[1, 2, 3, 4, 5]]), 3000)), 0)

    def test_track_evaluates_from_the_launch(self):
        flying = [100.0, 0.0, 0.0, 40.0, 0.0]
        tr = SimpleNamespace(length=2360.0, starts=np.tile(np.array(flying, np.float32), (3000, 1)), eval_start=lambda: list(flying))
        t2 = F.with_launch(tr, self.launch)
        np.testing.assert_allclose(t2.eval_start(), [1687.3, 0.05, 0.005, 13.2, 0.0])
        self.assertEqual(t2.flying_start, flying)
        self.assertAlmostEqual(len(t2.starts), len(tr.starts) / (1 - F.LAUNCH_SHARE), delta=1)
        self.assertEqual(tr.eval_start(), flying, "the original track is unchanged")


class NightWeights(unittest.TestCase):
    def test_share(self):
        night = np.r_[np.ones(40, bool), np.zeros(1960, bool)]
        w = S.night_weights(night, 0.3)
        self.assertAlmostEqual(w[night].sum() / w.sum(), 0.3)
        self.assertTrue((w[~night] == 1).all())
        np.testing.assert_array_equal(S.night_weights(np.ones(5, bool)), np.ones(5))
        np.testing.assert_array_equal(S.night_weights(np.zeros(5, bool)), np.ones(5))
        half = np.r_[np.ones(10, bool), np.zeros(10, bool)]
        np.testing.assert_array_equal(S.night_weights(half, 0.3), np.ones(20), "already more than the share")

    def test_a_drive_log_is_never_one_of_your_laps(self):
        """Drive logs carry no lap number (-1): the first one's key was 999,999, below LIVE_LAP_BASE, and
        so counted as one of your laps when choosing the held-out ones."""
        _, _, track = line_slice()
        lg = real_log()
        segs = S.segments([lg, lg], track)
        self.assertTrue(segs)
        self.assertTrue(all(s["lap"] >= S.LIVE_LAP_BASE for s in segs))
        self.assertTrue(all(s["night"] for s in segs))

    def test_identify_with_your_laps_and_the_drives(self):
        """Your laps (a replay log) beside a few short drives: a fit, every drive window kept through the
        sample, and the drives' held-out error reported on its own."""
        from test_sysid import drive_log, real_track, winding_track

        base = winding_track()
        mine = drive_log(real_track(base))
        drives = drive_log(real_track(base), steps=1200, lap_steps=200, seed=7)
        drives["header"] = dict(drives["header"], mode="drive")
        old = S.MAX_TRAIN_WINDOWS
        S.MAX_TRAIN_WINDOWS = 200
        try:
            # all of your laps in the dataset: every 4th lap held out, drives included
            res = S.identify(base, [mine, drives], seen={1, 2, 3, 4, 5}, log=lambda m: None, night_share=0.6)
        finally:
            S.MAX_TRAIN_WINDOWS = old
        self.assertEqual(res["windows_train"], 200)
        self.assertGreater(res["windows_night_train"], 0)
        self.assertGreater(res["night_weight"], 1.0)
        self.assertTrue(res["kept"]["fit"], res["notes"])
        self.assertIn("held_out_night", res)
        self.assertLess(res["held_out"]["after"]["speed_kmh"], res["held_out"]["before"]["speed_kmh"])


def _blob(n=400, ms=33.3):
    s = np.zeros((n, 12), dtype="<f4")
    s[:, 0] = np.arange(n) * ms
    return b"LZ1\0" + zlib.compress(s.tobytes())[2:-4]


class PlayerLaps(unittest.TestCase):
    def test_pick(self):
        with tempfile.TemporaryDirectory() as d:
            db = Path(d) / "copy.db"
            c = sqlite3.connect(db)
            c.execute("create table laps (id integer, game text, track text, layout text, car text, source text, kind text, recorded_at integer, samples blob)")
            rows = [(1, "player", "timed", _blob()), (2, "ai", "timed", _blob()), (3, "player", "timed", _blob(n=100)),  # 3 s: too short
                    (4, "player", "outlap", _blob()), (5, "player", "timed", _blob())]
            for i, src, kind, b in rows:
                c.execute("insert into laps values (?, 'ac', 'rt_lime_rock_park', 'no_chicane', 'ks_mazda_mx5_cup', ?, ?, ?, ?)", (i, src, kind, i, b))
            c.execute("insert into laps values (6, 'ac', 'other', '', 'ks_mazda_mx5_cup', 'player', 'timed', 6, ?)", (_blob(),))
            c.commit()
            c.close()
            self.assertEqual(N.player_lap_ids(db, COMBO), [1, 4, 5])
            self.assertEqual(N.player_lap_ids(db, COMBO, limit=2), [4, 5])
            self.assertEqual(N.player_lap_ids(Path(d) / "none.db", COMBO), [])


class CycleSeeded(unittest.TestCase):
    def test_your_laps_and_the_launch_reach_the_fit_and_the_fine_tune(self):
        from test_nightlearn import make_parent, write_drive_log

        combo = "ac-x"
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            parent = make_parent(root, combo)
            db = root / "live.db"
            sqlite3.connect(db).close()
            logs = root / "logs"
            frames = [f for f in real_log()["frames"]]
            write_drive_log(logs / "a.jsonl", combo, frames)
            seen = {}
            mine = dict(path="mine.jsonl", header=dict(mode="replay", combo=combo, laps=[11, 12]), frames=[dict(t=0.0, gs=0.0)], laps=[], end=None)

            def identify(track, lgs, seen_laps, log=print):
                seen["modes"] = sorted(lg["header"]["mode"] for lg in lgs)
                return dict(held_out=dict(before=dict(offset_m=1.0), after=dict(offset_m=0.5)), notes=[], scales=dict(accel=1.0), kept=dict(fit=True))

            def finetune(combo, base_run, run, db, dev, **kw):
                seen["launch"] = kw.get("launch")
                ev = dict(lap_s=None, reached_m=40.0, rand_finished=0, rand_cars=20)
                return dict(accepted=True, why="ok", model=str(run / "work" / "rl" / f"{combo}.rl.pt"), before=dict(corrected=ev),
                            after=dict(corrected=dict(ev, lap_s=70.0)), train_seconds=1.0, device="cpu")

            _, _, track = line_slice()
            old = (S.load_track, S.identify, N.player_logs)
            S.load_track = lambda data, c, conn: (track, dict(laps=[]))
            S.identify = identify
            N.player_logs = lambda *a, **k: [mine]
            try:
                code, res = N.cycle(parent, root / "gen-001", logs, combo, db, gpu="cpu", log=lambda m: None, waiter=lambda g, s: None, finetune=finetune)
            finally:
                S.load_track, S.identify, N.player_logs = old
        self.assertEqual(code, 0)
        self.assertEqual(seen["modes"], ["drive", "replay"], "the night's drives and your laps")
        self.assertEqual(res["player_laps"], 2)
        self.assertEqual(res["launch"]["handovers"], 1)
        self.assertAlmostEqual(seen["launch"]["handover"][0][3] * 3.6, 51.7, delta=0.5)


if __name__ == "__main__":
    unittest.main()
