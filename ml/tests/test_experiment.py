"""experiment.Recorder: the run files the Learning tab's Experiments card reads (#405)."""

import json
import tempfile
import unittest
from pathlib import Path

from laptrace_ml import experiment as X


class RecorderTest(unittest.TestCase):
    def test_a_run_file_follows_the_run(self):
        with tempfile.TemporaryDirectory() as d:
            r = X.Recorder("sweep-1", "lr3e-4-s0", config=dict(lr=3e-4), total=150, title="lr 3e-4", models=Path(d))
            f = Path(d) / "experiments" / "sweep-1" / "lr3e-4-s0.json"
            self.assertEqual(json.loads(f.read_text())["status"], "running")
            r.point(dict(update=10, secs=12.5, lap_s=60.9, dist=3100.0, rand_finished=3, rand_cars=6))
            r.point(dict(update=20, secs=20.0, lap_s=None, dist=1200.0, rand_finished=1, rand_cars=6))
            r.done(dict(update=10, lap_s=60.9, state={}))
            j = json.loads(f.read_text())
            self.assertEqual(j["status"], "done")
            self.assertEqual([p["update"] for p in j["points"]], [10, 20])
            self.assertIsNone(j["points"][1]["lap_s"])
            self.assertEqual(j["points"][1]["dist_m"], 1200.0)
            self.assertEqual(j["best"], dict(update=10, lap_s=60.9))
            self.assertEqual(j["config"], dict(lr=3e-4))
            self.assertEqual(j["update"], 20)
            self.assertFalse(list(f.parent.glob("*.tmp")))


if __name__ == "__main__":
    unittest.main()
