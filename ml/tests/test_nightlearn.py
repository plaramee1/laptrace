"""Night training phase 2 (#357) without a game, a GPU or the live database.

Run from ml/:  python -m unittest discover -s tests -v

- explore.py: attempts differ by seed, repeat for the same seed, and vanish at
  temperature 0; the hand-over speed reaches the launch.
- nightlearn.py: the GPU gate (another job's memory, too little free), the
  wait for a free PC, and one cycle with sysid and the fine-tune stubbed:
  cycle.json says what happened, the DB copy is removed, the parent untouched.
- The night's drive logs (drive.py run logs, mode "drive", no lap numbers)
  are something sysid can learn from: eight short "episodes" of a changed car
  find the change, as the shadow logs of test_sysid do.
"""

from __future__ import annotations

import json
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

import numpy as np

from laptrace_ml import explore as X
from laptrace_ml import nightlearn as N

sys.path.insert(0, str(Path(__file__).parent))


class Explore(unittest.TestCase):
    def drift(self, seed, temp=1.0, n=90):
        e = X.Explore(seed=seed, temp=temp)
        return np.array([e.step(1 / 30) for _ in range(n)])

    def test_same_seed_same_attempt_other_seed_other_attempt(self):
        a, b, c = self.drift(7), self.drift(7), self.drift(8)
        np.testing.assert_array_equal(a, b)
        self.assertGreater(np.abs(a - c).max(), 0.005)

    def test_size_and_correlation(self):
        d = self.drift(3, n=30 * 120)
        self.assertAlmostEqual(float(d[:, 0].std()), X.STEER_SIGMA, delta=0.4 * X.STEER_SIGMA)
        self.assertAlmostEqual(float(d[:, 1].std()), X.PEDAL_SIGMA, delta=0.4 * X.PEDAL_SIGMA)
        # A slow drift, not 30 Hz jitter (white noise would move ~1.1 sigma a frame; this ~0.27).
        self.assertLess(float(np.abs(np.diff(d[:, 0])).mean()), 0.35 * X.STEER_SIGMA)
        self.assertEqual(np.abs(self.drift(3, temp=0.0)).max(), 0.0)
        self.assertAlmostEqual(float(self.drift(3, temp=2.0, n=600)[:, 0].std() / self.drift(3, n=600)[:, 0].std()), 2.0, places=6)

    def test_perturb_works_in_the_policys_raw_units(self):
        e = X.Explore(seed=1, temp=1.0)
        raw = np.array([0.5, 0.0, -6.0])
        out = e.perturb(raw, 1 / 30, steer_sd=0.1)
        n = e.state * np.array([X.STEER_SIGMA, X.PEDAL_SIGMA, X.PEDAL_SIGMA])
        np.testing.assert_allclose(out - raw, [n[0] / 0.1, n[1], n[2]])
        self.assertEqual(raw[0], 0.5, "the input is not changed in place")

    def test_policy_attempts_differ_only_with_exploration(self):
        from laptrace_ml.drive import Policy

        line = SimpleNamespace(length=1000.0)
        norm = dict(mu=[0.0] * 3, sd=[1.0] * 3, steer_mu=0.0, steer_sd=0.05)
        act = lambda hist: np.array([0.2, 0.0, -4.0])

        def run(explore):
            p = Policy(act, norm, "c", line)
            p.explore = explore
            return [p.step(np.zeros(3)) for _ in range(60)]

        plain = run(None)
        self.assertEqual(plain, run(None))
        a, b = run(X.Explore(seed=1)), run(X.Explore(seed=2))
        self.assertEqual(a, run(X.Explore(seed=1)))
        self.assertNotEqual(a, b)
        self.assertTrue(all(0.0 <= g <= 1.0 and 0.0 <= br <= 1.0 for _, g, br in a + b))

    def test_handover_speed_reaches_the_launch(self):
        from laptrace_ml import pitout as P

        pit = object.__new__(P.PitOut)
        line = object.__new__(P.PitOut)
        pit.merge_kmh = line.merge_kmh = P.MERGE_KMH
        start = SimpleNamespace(line_start=line, pit=pit)
        X.set_handover(start, 51.3)
        self.assertEqual((line.merge_kmh, pit.merge_kmh), (51.3, 51.3))
        X.set_handover(line, 20.0)
        self.assertEqual(line.merge_kmh, X.HANDOVER_MIN_KMH, "never below what the policy learnt to start at")
        X.set_handover(None, 50.0)  # no start: nothing to do

    def test_only_an_armed_drive_with_the_flags_explores(self):
        a = SimpleNamespace(arm=True, explore_seed=5, explore_temp=1.0, handover_kmh=45.0)
        e = X.from_args(a)
        self.assertEqual(e.header()["seed"], 5)
        self.assertEqual(e.header()["handover_kmh"], 45.0)
        self.assertIsNone(X.from_args(SimpleNamespace(arm=False, explore_seed=5, explore_temp=1.0, handover_kmh=None)))
        self.assertIsNone(X.from_args(SimpleNamespace(arm=True, explore_seed=None, explore_temp=None, handover_kmh=None)))

    def test_drive_has_the_flags(self):
        from laptrace_ml import drive as D

        from unittest import mock

        seen = {}
        with mock.patch.object(D, "cmd_live", lambda a: seen.update(vars(a))):  # parse only
            D.main(["live", "--arm", "--explore-seed", "9", "--explore-temp", "1.5", "--handover-kmh", "47.5"])
        self.assertEqual((seen["explore_seed"], seen["explore_temp"], seen["handover_kmh"]), (9, 1.5, 47.5))


CARDS = "0, NVIDIA GeForce RTX 3070 Ti, GPU-aaa, 2104, 8192\n1, NVIDIA GeForce RTX 5070 Ti, GPU-bbb, 3532, 16303\n"


def smi(apps="", cards=CARDS):
    return lambda args: cards if "--query-gpu" in args[0] else apps


class Gpu(unittest.TestCase):
    def test_free_with_only_the_desktop(self):
        self.assertIsNone(N.gpu_busy("3070", smi("GPU-aaa, 1500, /usr/bin/kwin_wayland, 180\nGPU-bbb, 99, ollama, 11500\n")))
        # 2026-12-06 on the game PC: the voice service holds 2 GB of the 3070 Ti all day, as a plain "python".
        self.assertIsNone(N.gpu_busy("3070", smi("GPU-aaa, 950, /opt/laptrace-voice/venv/bin/python, 2048\n")))

    def test_another_job_on_the_card(self):
        why = N.gpu_busy("3070", smi("GPU-aaa, 4242, /usr/local/bin/ollama, 11500\n"))
        self.assertIn("ollama (pid 4242) holds 11.2 GB of the NVIDIA GeForce RTX 3070 Ti", why)
        self.assertIsNone(N.gpu_busy("3070", smi("GPU-aaa, 4242, python, 2000\n"), own_pids={4242}))
        self.assertIsNone(N.gpu_busy("3070", smi("GPU-aaa, 4243, python, 100\n")), "a small helper is not a job")

    def test_too_little_free(self):
        self.assertIn("free", N.gpu_busy("3070", smi(cards="0, NVIDIA GeForce RTX 3070 Ti, GPU-aaa, 7000, 8192\n")))

    def test_no_card_or_cpu(self):
        self.assertIsNone(N.gpu_busy("cpu", smi()))
        self.assertIsNone(N.gpu_busy("4090", smi()))
        self.assertIsNone(N.gpu_busy("3070", lambda a: None))

    def test_wait(self):
        clock = iter(range(0, 10_000, 30))
        logs = []
        busy = iter(["ollama holds 11 GB", "ollama holds 11 GB", None])
        self.assertIsNone(N.wait_free("3070", 600, game=lambda: None, busy=lambda g: next(busy), sleep=lambda s: None, clock=lambda: next(clock), log=logs.append))
        self.assertEqual(len(logs), 1, "said once")
        code, why = N.wait_free("3070", 60, game=lambda: None, busy=lambda g: "busy", sleep=lambda s: None, clock=lambda: next(clock), log=logs.append)
        self.assertEqual(code, N.EXIT_BUSY)
        code, why = N.wait_free("3070", 60, game=lambda: "evo", busy=lambda g: None, sleep=lambda s: None, clock=lambda: 0, log=logs.append)
        self.assertEqual((code, why), (N.EXIT_GAME, "a game is running (evo)"))


def make_parent(root: Path, combo: str) -> Path:
    run = root / "2026-12-03-sim2real"
    (run / "work" / "rl").mkdir(parents=True)
    (run / "work" / "data").mkdir(parents=True)
    (run / "work" / "rl" / f"{combo}.rl.pt").write_bytes(b"policy")
    (run / "work" / "data" / "manifest.json").write_text(json.dumps([combo]))
    (run / "work" / "data" / f"{combo}.dyn.json").write_text("{}")
    return run


def write_drive_log(path: Path, combo: str, frames: list[dict], mode="drive"):
    from laptrace_ml.calib import RunLog

    log = RunLog(path, dict(mode=mode, game="ac", combo=combo, model="m", explore=dict(seed=1, temp=1.0)), clock=lambda: 0.0)
    for f in frames:
        log._write(f)
    log.end("off track: 0.8 m past the left edge")


class Cycle(unittest.TestCase):
    combo = "ac-x"

    def setUp(self):
        self.d = tempfile.TemporaryDirectory()
        self.root = Path(self.d.name)
        self.parent = make_parent(self.root, self.combo)
        self.db = self.root / "live.db"
        c = sqlite3.connect(self.db)
        c.execute("create table laps (id integer)")
        c.commit()
        c.close()
        self.logs = self.root / "night" / self.combo / "logs"
        self.out = self.root / "night" / self.combo / "gen-001"

    def tearDown(self):
        self.d.cleanup()

    def run_cycle(self, **kw):
        kw.setdefault("waiter", lambda gpu, s: None)
        return N.cycle(self.parent, self.out, self.logs, self.combo, self.db, gpu="cpu", log=lambda m: None, **kw)

    def test_not_a_run(self):
        (self.parent / "work" / "data" / f"{self.combo}.dyn.json").unlink()
        code, res = self.run_cycle()
        self.assertEqual((code, res["status"]), (0, "failed"))
        self.assertIn("work/data", res["why"])

    def test_no_logs_yet(self):
        code, res = self.run_cycle()
        self.assertEqual((code, res["status"]), (0, "no_data"))

    def test_busy_or_a_game(self):
        write_drive_log(self.logs / "a.jsonl", self.combo, [dict(t=0.0, gs=0.0, e=1)])
        code, res = self.run_cycle(waiter=lambda gpu, s: (N.EXIT_BUSY, "ollama"))
        self.assertEqual((code, res), (N.EXIT_BUSY, None))
        self.assertFalse((self.out / "cycle.json").exists())

    def test_a_candidate(self):
        from laptrace_ml import sysid as S

        write_drive_log(self.logs / "a.jsonl", self.combo, [dict(t=0.0, gs=0.0, e=1)])
        write_drive_log(self.logs / "b.jsonl", "ac-other", [dict(t=0.0, gs=0.0, e=1)])
        write_drive_log(self.logs / "c.jsonl", self.combo, [dict(t=0.0, gs=0.0, e=0)], mode="preview")
        seen = {}

        def identify(track, logs, seen_laps, log=print):
            seen["logs"] = len(logs)
            return dict(held_out=dict(before=dict(offset_m=1.0), after=dict(offset_m=0.5)), notes=[], scales=dict(accel=1.0), kept=dict(fit=True))

        def finetune(combo, base_run, run, db, dev, **kw):
            seen["stage"] = json.loads((run / "progress.json").read_text())["stage"]
            seen.update(base_run=base_run, run=run, db_exists=Path(db).exists(), minutes=kw["minutes"])
            ev = dict(lap_s=None, reached_m=70.0, rand_finished=0, rand_cars=20)
            return dict(accepted=True, why="corrected-car lap DNF -> 1:42.100", model=str(run / "work" / "rl" / f"{combo}.rl.pt"),
                        before=dict(corrected=ev), after=dict(corrected=dict(ev, lap_s=102.1)), train_seconds=300.0, device="cpu")

        old = (S.load_track, S.identify)
        S.load_track = lambda data, combo, conn: (SimpleNamespace(), dict(laps=[dict(id=4)]))
        S.identify = identify
        try:
            code, res = self.run_cycle(finetune=finetune, minutes=12)
        finally:
            S.load_track, S.identify = old
        self.assertEqual(code, 0)
        self.assertEqual(seen["logs"], 1, "only this combo's drive logs")
        self.assertEqual(seen["stage"], "eval_before", "the page sees the fine-tune's first stage")
        self.assertEqual((seen["base_run"], seen["run"], seen["db_exists"], seen["minutes"]), (self.parent, self.out, True, 12))
        self.assertEqual((res["status"], res["accepted"]), ("trained", True))
        self.assertTrue(res["model"].endswith("gen-001/work/rl/ac-x.rl.pt"))
        self.assertEqual(json.loads((self.out / "cycle.json").read_text())["why"], "corrected-car lap DNF -> 1:42.100")
        self.assertTrue((self.out / "sysid" / "ac-x.sysid.json").exists())
        self.assertFalse((self.out / "laptrace-copy.db").exists(), "the DB copy is removed")
        self.assertEqual(sorted(res["timing"]), ["eval_before", "prepare", "wait"], "seconds per stage for the next generation's progress bar")
        self.assertFalse((self.out / "progress.json").exists(), "the progress file only lives while it learns")
        self.assertEqual((self.parent / "work" / "rl" / "ac-x.rl.pt").read_bytes(), b"policy", "the parent is never written")
        # Again: already done, nothing redone.
        code, again = self.run_cycle(finetune=None)
        self.assertEqual(again["status"], "trained")


class NightRule(unittest.TestCase):
    ev = staticmethod(lambda reached, lap=None, fin=0: dict(lap_s=lap, reached_m=reached, rand_finished=fin, rand_cars=20))

    def test_further_when_neither_laps(self):
        ok, why = N.further(self.ev(530.6), self.ev(1598.9))
        self.assertTrue(ok)
        self.assertEqual(why, "further in the corrected car: 531 m -> 1599 m (neither laps it)")
        self.assertFalse(N.further(self.ev(530.0), self.ev(560.0))[0], "30 m is noise")
        self.assertTrue(N.further(self.ev(530.0, fin=3), self.ev(900.0, fin=2))[0], "fewer randomised cars finished: the A/B in the game judges")
        self.assertEqual(N.further(self.ev(4000.0, lap=101.0), self.ev(1500.0)), (False, ""), "a lap: finetune_real's own rule decides")

    def test_further_on_average_over_the_randomised_cars(self):
        r = lambda reached, mean, fin=0: dict(lap_s=None, reached_m=reached, rand_finished=fin, rand_cars=20, rand_mean_m=mean)
        # tonight's gen 2: much further, fewer randomised cars finished -> a candidate for the A/B
        ok, why = N.further(r(534.0, 600.0, fin=3), r(2082.0, 1500.0, fin=1))
        self.assertTrue(ok, why)
        self.assertIn("on average over the corrected and randomised cars", why)
        self.assertIn("corrected car 534 m -> 2082 m", why)
        # further in the nominal car only, the randomised ones lose more than that: no candidate
        ok, why = N.further(r(534.0, 1200.0), r(700.0, 1000.0))
        self.assertFalse(ok)
        self.assertIn("further on average", why)
        self.assertAlmostEqual(N.mean_reach(r(100.0, 200.0)), (100 + 200 * 20) / 21)
        self.assertEqual(N.mean_reach(self.ev(100.0)), 100.0, "an old report without rand_mean_m: the nominal car")

    def test_adopted_candidate_is_drivable(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d) / "gen-001"
            rl = out / "work" / "rl"
            rl.mkdir(parents=True)
            (rl / "ac-x.rejected.pt").write_bytes(b"p")
            ft = dict(accepted=False, why="the fine-tuned policy does not complete the corrected car's lap", model=str(rl / "ac-x.rejected.pt"), parent="/p",
                      before=dict(corrected=self.ev(530.6)), after=dict(corrected=self.ev(1598.9)), sysid=dict(scales=dict(accel=1.25)))
            res = N.decided(out, "ac-x", ft, dict(combo="ac-x"), 0.0)
            self.assertTrue(res["accepted"])
            self.assertEqual(res["model"], str(rl / "ac-x.rl.pt"))
            self.assertTrue((rl / "ac-x.rl.pt").exists() and not (rl / "ac-x.rejected.pt").exists())
            self.assertEqual(json.loads((rl / "ac-x.rl.json").read_text())["combo"], "ac-x")
            from laptrace_ml.models import mismatch

            self.assertIsNone(mismatch(rl / "ac-x.rl.pt", "ac-x"))
            res = N.decided(out, "ac-x", dict(ft, after=dict(corrected=self.ev(540.0))), dict(combo="ac-x"), 0.0)
            self.assertFalse(res["accepted"])
            self.assertIn("only +9 m further", res["why"])


class DriveLogsTeachSysid(unittest.TestCase):
    """The night's drive logs, not shadow logs: no lap numbers, `e` per frame, mode "drive"."""

    def test_eight_episodes_find_the_changed_car(self):
        from laptrace_ml import sysid as S
        from test_sysid import REAL, drive_log, real_track, winding_track

        base = winding_track()
        frames = drive_log(real_track(base), steps=4800, lap_steps=10**9)["frames"]
        with tempfile.TemporaryDirectory() as d:
            for i in range(8):
                eps = [{k: v for k, v in f.items() if k not in ("lap", "w", "pos")} | dict(e=1) for f in frames[i * 600 : (i + 1) * 600]]
                write_drive_log(Path(d) / f"ep{i}.jsonl", base.combo, eps)
            logs = N.night_logs(Path(d), base.combo)
            self.assertEqual(len(logs), 8)
            res = S.identify(base, logs, seen=set(), log=lambda m: None)
        self.assertIn("every", res["held_out_rule"])
        self.assertTrue(res["kept"]["fit"], res["notes"])
        self.assertAlmostEqual(res["scales"]["accel"], REAL["accel"], delta=0.08)
        self.assertLess(res["held_out"]["after"]["speed_kmh"], res["held_out"]["before"]["speed_kmh"])


if __name__ == "__main__":
    unittest.main()
