"""#406 probe plans: the policy steers, the plan changes its pedals lap by lap."""

import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from laptrace_ml.probe import Probe, parse_plan

F = SimpleNamespace(t=0.0, speed_kmh=150.0, ay=1.0, ax=-2.0, yaw_rate=0.1, gear=5, rpm=6000, steer=0.0, gas=0.0, brake=0.0, tyres_out=0)


class ProbeTest(unittest.TestCase):
    def test_parse(self):
        self.assertEqual(parse_plan("brake-max, brake-scale:0.6,policy"), [("brake-max", 1.0), ("brake-scale", 0.6), ("policy", 1.0)])
        for bad in ("", "floor-it", "brake-scale:1.5"):
            with self.assertRaises(ValueError):
                parse_plan(bad)

    def test_out_lap_is_the_policy_then_one_mode_per_lap(self):
        p = Probe(parse_plan("brake-max,brake-scale:0.5"), length=1000.0)
        self.assertEqual(p.step(500, F, (0.1, 0.0, 0.4)), (0.1, 0.0, 0.4))  # out-lap: as asked
        p.step(990, F, (0, 1, 0))
        self.assertEqual(p.step(5, F, (0.1, 0.2, 0.4)), (0.1, 0.0, 1.0))  # lap 1: full brake where it brakes
        self.assertEqual(p.step(10, F, (0.1, 0.8, 0.0)), (0.1, 0.8, 0.0))  # not braking: untouched
        self.assertEqual(p.step(12, F, (0.1, 0.0, 0.03)), (0.1, 0.0, 0.03))  # under BRAKE_ON: untouched
        p.step(995, F, (0, 1, 0))
        self.assertEqual(p.step(3, F, (0.1, 0.0, 0.4)), (0.1, 0.0, 0.2))  # lap 2: brake x 0.5
        p.step(999, F, (0, 1, 0))
        self.assertEqual(p.step(1, F, (0.1, 0.0, 0.4)), (0.1, 0.0, 0.2))  # past the plan: the last mode again
        self.assertEqual(p.lap, 3)

    def test_log(self):
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "probe.jsonl"
            p = Probe(parse_plan("brake-max"), log, length=1000.0)
            p.step(900, F, (0.0, 1.0, 0.0))
            p.step(2, F, (0.0, 0.0, 0.5))
            p.close()
            rows = [json.loads(x) for x in log.read_text().splitlines()]
        self.assertEqual([r["mode"] for r in rows], ["policy", "brake-max"])
        self.assertEqual((rows[1]["pb"], rows[1]["sb"], rows[1]["ax"], rows[1]["gear"]), (0.5, 1.0, -2.0, 5))


if __name__ == "__main__":
    unittest.main()
