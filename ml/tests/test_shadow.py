"""shadow.py (#241): the policy beside your driving, never a pad write.

Run from ml/:  python -m unittest discover -s tests -v
The no-pad checks run in a child process (forbid_pad patches the process for
good). With LAPTRACE_DRIVE_DB (a COPY of laptrace.db), LAPTRACE_DRIVE_MODELS
and LAPTRACE_SHADOW_LAPS (lap ids, e.g. 77,78) the driver's real laps are replayed
through the CLI too.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import textwrap
import unittest
import zlib
from pathlib import Path

import numpy as np

from laptrace_ml import drive as D
from laptrace_ml import shadow as S

sys.path.insert(0, str(Path(__file__).parent))
from test_drive import CAR, GAME, LAYOUT, TRACK, ring_samples, toy_policy  # noqa: E402

ML = Path(__file__).resolve().parent.parent


def blob(samples: np.ndarray) -> bytes:
    c = zlib.compressobj(9, zlib.DEFLATED, -15)
    return b"LZ1\0" + c.compress(samples.astype(np.float32).tobytes()) + c.flush()


def rows(n=2):
    return [(100 + i, GAME, TRACK, LAYOUT, CAR, 25000, 1_700_000_000_000 + i * 30000, blob(ring_samples())) for i in range(n)]


class Replay(unittest.TestCase):
    def test_logs_both_drivers_per_lap(self):
        log = S.ShadowLog(None, dict(mode="replay"))
        sh = S.run_replay(toy_policy(), rows(2), log)
        log.end("replayed")
        frames = [r for r in log.rows if "cs" in r]
        laps = [r for r in log.rows if r.get("kind") == "lap"]
        self.assertGreater(sh.fed, 30 * 40)
        self.assertEqual([l["lap_id"] for l in laps], [100, 101])
        self.assertEqual({f["lap"] for f in frames}, {100, 101})
        for f in frames[::50]:
            self.assertAlmostEqual(f["gg"], 0.6, places=2)  # your throttle, as recorded
            self.assertTrue(0 <= f["cg"] <= 1 and 0 <= f["cb"] <= 1 and abs(f["cs"]) <= 0.5)
            self.assertTrue(0 <= f["pos"] < 1)
        # each lap starts fresh: the policy's memory is reset after the gap
        self.assertEqual(log.rows[-1]["kind"], "end")

    def test_pits_and_pause_not_fed(self):
        log = S.ShadowLog(None, {})
        sh = S.Shadow(toy_policy(), log)
        snap = next(D.lap_snapshots(ring_samples(), GAME, TRACK, LAYOUT, CAR))
        f = D.frame_from_snapshot(snap, 1.0)
        f.in_pit = True
        self.assertIsNone(sh.feed(f, 0, 1, 0))
        f.in_pit, f.status = False, 3
        self.assertIsNone(sh.feed(f, 0, 1, 0))
        f.status = 2
        self.assertIsNotNone(sh.feed(f, 0, 1, 0))
        self.assertEqual(sh.fed, 1)

    def test_refuses_live_db(self):
        with self.assertRaises(SystemExit):
            S.lap_rows(Path.home() / ".local/share/laptrace/laptrace.db", [1], None, None, 5)


GUARD_CHILD = textwrap.dedent(
    """
    import importlib.util, json, socket, sys
    sys.path.insert(0, sys.argv[1])
    from laptrace_ml import drive as D, shadow as S
    from test_shadow import rows
    from test_drive import toy_policy
    rx = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); rx.bind(("127.0.0.1", 0)); rx.settimeout(0.3)
    D.PAD_ADDR = rx.getsockname()  # the pad daemon's port, here a listener of ours
    g = S.forbid_pad()
    out = {}
    def tryit(name, f):
        try:
            f(); out[name] = "allowed"
        except S.PadForbidden:
            out[name] = "refused"
    def imp():
        import evdev  # noqa
    tryit("import_evdev", imp)
    tryit("uinput_sink", lambda: D.UinputSink())
    tryit("pad_client", lambda: D.PadClient())
    tryit("open_sink", lambda: D.open_sink())
    tryit("udp_to_pad", lambda: socket.socket(socket.AF_INET, socket.SOCK_DGRAM).sendto(b"[1,1,0]", D.PAD_ADDR))
    tryit("connect_pad", lambda: socket.socket(socket.AF_INET, socket.SOCK_DGRAM).connect(D.PAD_ADDR))
    tryit("open_uinput", lambda: open("/dev/uinput", "wb"))
    tryit("other_udp", lambda: socket.socket(socket.AF_INET, socket.SOCK_DGRAM).sendto(b"x", ("127.0.0.1", 9)))
    before = g.refused
    log = S.ShadowLog(None, {})
    sh = S.run_replay(toy_policy(), rows(1), log)
    try:
        rx.recv(64); got = True
    except socket.timeout:
        got = False
    out.update(fed=sh.fed, refused_during_run=g.refused - before, pad_received=got, evdev_loaded="evdev" in sys.modules)
    print(json.dumps(out))
    """
)


class NoPad(unittest.TestCase):
    def test_every_route_to_the_pad_is_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            # A fake evdev on the path that leaves a mark if anything imports it.
            mark = Path(tmp) / "evdev-imported"
            (Path(tmp) / "evdev").mkdir()
            (Path(tmp) / "evdev" / "__init__.py").write_text(f"open({str(mark)!r}, 'w').close()\n")
            env = dict(os.environ, PYTHONPATH=os.pathsep.join([tmp, str(ML)]))
            r = subprocess.run([sys.executable, "-c", GUARD_CHILD, str(Path(__file__).parent)], cwd=ML, env=env,
                               capture_output=True, text=True, timeout=120)
            self.assertEqual(r.returncode, 0, r.stderr)
            out = json.loads(r.stdout.strip().splitlines()[-1])
            for k in ("import_evdev", "uinput_sink", "pad_client", "open_sink", "udp_to_pad", "connect_pad", "open_uinput"):
                self.assertEqual(out[k], "refused", k)
            self.assertEqual(out["other_udp"], "allowed")  # only the pad is blocked
            self.assertGreater(out["fed"], 30 * 20)
            self.assertEqual(out["refused_during_run"], 0)  # the shadow path never even tries
            self.assertFalse(out["pad_received"])
            self.assertFalse(out["evdev_loaded"])
            self.assertFalse(mark.exists())


DB, MODELS, LAPS = (os.environ.get(k) for k in ("LAPTRACE_DRIVE_DB", "LAPTRACE_DRIVE_MODELS", "LAPTRACE_SHADOW_LAPS"))


@unittest.skipUnless(DB and MODELS and LAPS, "LAPTRACE_DRIVE_DB, LAPTRACE_DRIVE_MODELS and LAPTRACE_SHADOW_LAPS for the driver's real laps")
class RealLaps(unittest.TestCase):
    def test_cli_replay_of_real_laps(self):
        with tempfile.TemporaryDirectory() as tmp:
            mark = Path(tmp) / "evdev-imported"
            (Path(tmp) / "evdev").mkdir()
            (Path(tmp) / "evdev" / "__init__.py").write_text(f"open({str(mark)!r}, 'w').close()\n")
            log = Path(os.environ.get("LAPTRACE_SHADOW_LOG") or Path(tmp) / "shadow.jsonl")
            env = dict(os.environ, PYTHONPATH=os.pathsep.join([tmp, str(ML)]))
            args = [sys.executable, "-m", "laptrace_ml.shadow", "replay", "--db", DB, "--models", MODELS, "--laps", LAPS, "--log", str(log)]
            if os.environ.get("LAPTRACE_SHADOW_MODEL"):
                args += ["--model", os.environ["LAPTRACE_SHADOW_MODEL"]]
            r = subprocess.run(args, cwd=ML, env=env, capture_output=True, text=True, timeout=600)
            self.assertEqual(r.returncode, 0, r.stderr)
            print(r.stdout.strip())
            lines = [json.loads(l) for l in log.read_text().splitlines()]
            frames = [l for l in lines if "cs" in l]
            self.assertEqual(lines[0]["kind"], "header")
            self.assertEqual(lines[-1]["kind"], "end")
            self.assertEqual(lines[-1]["pad_refused"], 0)
            self.assertGreater(len(frames), 30 * 30)
            self.assertTrue(all(f["cs"] is not None and f["cg"] is not None for f in frames))
            self.assertFalse(mark.exists())


if __name__ == "__main__":
    unittest.main()
