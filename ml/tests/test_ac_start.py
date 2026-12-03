"""ac_start.py without a game (#281): the AC launch from the Hotlap spot onto
the racing line, on a simulated car driven only by what goes to the pad.

Run from ml/:  python -m unittest tests.test_ac_start -v
With LAPTRACE_ACRL_DATA (a dataset dir with the Lime Rock MX5 <combo>.npz and
.edges.json) and optionally LAPTRACE_ACRL_FIT (its <combo>.rl.json), the launch
also runs on the real line from Lime Rock's real Hotlap spot.
"""

from __future__ import annotations

import json
import math
import os
import types
import unittest

import numpy as np

from laptrace_ml import ac_start as A
from laptrace_ml import drive as D
from laptrace_ml import pitout as P
from laptrace_ml.data import combo_id

R = 400.0  # a ring, driven so that heading grows (a right-hander)
COMBO = combo_id("ac", "rt_ring", "", "ks_mazda_mx5_cup")
GAIN = 8.0


def ring() -> np.ndarray:
    n = int(2 * math.pi * R)
    a = np.arange(n) / R
    return np.stack([R * np.sin(a), R - R * np.cos(a)], axis=1)


def ring_line(width: float = 5.0) -> D.Line:
    p = ring()
    return D.Line(p, np.full(len(p), 1 / R), np.full(len(p), width), np.full(len(p), width))


def toy_policy(combo: str = COMBO) -> D.Policy:
    """Steers against the offset from the line, half throttle: deterministic."""
    norm = dict(mu=[0.0] * 23, sd=[1.0] * 23, steer_mu=0.0, steer_sd=0.1)
    act = lambda h: np.array([(h[-1, 3] * GAIN + 0.05 * h[-1, 1] + 0.5 * h[-1, 2]) / 0.1, 0.0, -3.0])
    return D.Policy(act, norm, combo, ring_line(), steer_rate=3.0, steer_lock=0.6)


def at(station: float, lateral: float = 0.0) -> tuple[float, float, float]:
    """(x, z, yaw) on the ring at `station`, `lateral` m to the driver's left."""
    a = station / R
    c = np.array([R * math.sin(a), R - R * math.cos(a)])
    t = np.array([math.cos(a), math.sin(a)])
    p = c + lateral * np.array([t[1], -t[0]])
    return float(p[0]), float(p[1]), a


def frame(x=0.0, z=0.0, speed=0.0, in_pit=False, tyres_out=0, status=2, age=10.0):
    return D.Frame(t=0.0, age_ms=age, status=status, in_pit=in_pit, x=x, z=z, speed_kmh=speed, yaw_rate=0.0, tyres_out=tyres_out, combo=COMBO)


def launch(policy=None, station=100.0, lateral=1.2, yaw_err=0.0, true_gain=1.0, max_s=40.0, touch_after=math.inf, v_kmh=0.0):
    policy = policy or toy_policy()
    clock = D.FakeClock()
    x, z, yaw = at(station, lateral)
    car = P.SimCar(x, z, yaw + yaw_err, steer_per_curv=GAIN * true_gain, v_kmh=v_kmh)
    src = P.SimSource(car, clock, policy.combo, lambda x, z: False, limit_s=max_s + 10)
    a = types.SimpleNamespace(pit_start=True)
    po = A.for_drive(a, policy.combo, None, policy, None, log=lambda m: None)
    t0 = clock()
    s = D.Session(policy, src, src, D.FakeArm(clock, t0 + 0.5), D.FakeWatch(clock, t0 + touch_after), max_s=max_s,
                  clock=clock, sleep=clock.sleep, log=lambda m: None, pitout=po)
    s.run()
    return s, src, po


class Path(unittest.TestCase):
    def test_launch_path_starts_at_the_car_and_joins_the_line(self):
        line = A.line_poly(ring_line())
        x, z, _ = at(100.0, 1.2)
        p = A.launch_path(COMBO, line, x, z)
        self.assertLess(float(np.hypot(p.p[0, 0] - x, p.p[0, 1] - z)), 0.01)
        self.assertGreater(p.length, A.AFTER_M)
        self.assertLess(p.handover_from, A.JOIN_M + 10)
        # standing start: slow first, never above the launch's top speed, along the line afterwards
        self.assertLess(p.v[0], 15.0)
        self.assertLessEqual(float(p.v.max()), A.LAUNCH_TARGET_KMH + 1e-6)
        self.assertGreaterEqual(float(p.v[int(p.handover_from) + 40]), P.MERGE_KMH)
        _, _, _, dist = line.project(p.p[-1])
        self.assertLess(dist, 0.1)

    def test_a_tight_corner_caps_the_speed(self):
        pts = np.stack([15 * np.sin(np.arange(200) / 15.0), 15 - 15 * np.cos(np.arange(200) / 15.0)], axis=1)
        v = A.corner_speed_kmh(pts)
        self.assertAlmostEqual(float(np.median(v)), math.sqrt(A.LAT_ACCEL * 15.0) * 3.6, delta=1.0)


class StartChecks(unittest.TestCase):
    line = A.line_poly(ring_line())
    widths = staticmethod(A.widths_of(ring_line(width=1.0)))

    def test_standing_on_the_line_may_launch(self):
        x, z, _ = at(50.0, 0.8)
        self.assertIsNone(A.start_check_ac(frame(x, z), self.line, self.widths))

    def test_refusals(self):
        x, z, _ = at(50.0, 0.8)
        far = at(50.0, 2.5)
        cases = {
            "wheel": frame(x, z, tyres_out=1),
            "wheels": frame(x, z, tyres_out=2),
            "pits": frame(x, z, in_pit=True),
            "stale": frame(x, z, age=500),
            "paused": frame(x, z, status=3),
            "edge": frame(far[0], far[1]),
            "takes over directly": frame(x, z, speed=50),
        }
        for want, f in cases.items():
            why = A.start_check_ac(f, self.line, self.widths)
            self.assertIsNotNone(why, want)
            self.assertIn(want, why, want)
        x4, z4, _ = at(50.0, 4.0)
        self.assertIn("from the racing line", A.start_check_ac(frame(x4, z4), self.line, None))


class ClosedLoop(unittest.TestCase):
    """A simulated car standing at the Hotlap spot, driven only by the pad."""

    def test_launch_hands_over_to_the_policy(self):
        s, src, po = launch()
        self.assertIsInstance(po, A.AcStart)
        self.assertEqual([p for p, _ in po.events], ["launch", "handover", "rl"], s.reason)
        self.assertIn("session limit", s.reason)
        r = P.sim_report(s, src, po.cur)
        self.assertGreaterEqual(r["speed_at_handover"], P.MERGE_KMH)
        self.assertLess(r["handover"]["max_steer_step"], 0.1, r)
        # tracking the launch path
        pts = np.array([(x, z) for (t, x, z, _) in src.path if dict(po.events)["launch"] <= t < dict(po.events)["handover"]])
        errs = [abs(po.cur.path.poly.project(q)[2]) for q in pts]
        self.assertLess(max(errs), 0.5)
        # a gentle launch: gas from GAS_START rising at GAS_RATE
        gas = np.array([w[2] for w in src.writes[:30]])
        self.assertLessEqual(float(gas.max()), P.GAS_START + P.GAS_RATE * 1.0 + 0.05)

    def test_with_the_wrong_steering_gain(self):
        for g in (0.7, 1.4):
            s, _, po = launch(true_gain=g)
            self.assertEqual([p for p, _ in po.events], ["launch", "handover", "rl"], (g, s.reason))

    def test_started_a_little_crooked(self):
        s, _, po = launch(lateral=-2.0, yaw_err=0.15)
        self.assertEqual([p for p, _ in po.events], ["launch", "handover", "rl"], s.reason)

    def test_status_reports_the_launch_phase(self):
        policy = toy_policy()
        clock = D.FakeClock()
        x, z, yaw = at(100.0, 0.5)
        car = P.SimCar(x, z, yaw, steer_per_curv=GAIN)
        src = P.SimSource(car, clock, COMBO, lambda x, z: False, limit_s=20)
        po = A.for_drive(types.SimpleNamespace(pit_start=True), COMBO, None, policy, None, log=lambda m: None)
        seen = []
        arm = D.FakeArm(clock, clock() + 0.3)
        orig = arm.report
        arm.report = lambda st: (seen.append(st.get("phase")), orig(st))
        D.Session(policy, src, src, arm, D.FakeWatch(clock), max_s=10, clock=clock, sleep=clock.sleep, log=lambda m: None, pitout=po).run()
        self.assertIn("launch", seen)
        self.assertIn("rl", seen)

    def test_touching_the_wheel_stops_it(self):
        s, src, po = launch(touch_after=4.0)
        self.assertIn("real input", s.reason)
        self.assertEqual(src.writes[-1][1:], (0.0, 0.0, 0.0), "released")

    def test_already_rolling_on_the_line_skips_the_launch(self):
        s, _, po = launch(lateral=0.0, v_kmh=60.0, max_s=5)
        self.assertEqual([p for p, _ in po.events], ["rl"])


LIME = "ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup"
# AC_HOTLAP_START_0 of rt_lime_rock_park (actiming.kn5 on the game PC, 2026-12-03)
LIME_HOTLAP = (452.3, -97.2)


@unittest.skipUnless(os.environ.get("LAPTRACE_ACRL_DATA"), "LAPTRACE_ACRL_DATA: a dataset dir with the Lime Rock line")
class RealLimeRock(unittest.TestCase):
    def test_launch_from_the_real_hotlap_spot(self):
        from pathlib import Path

        data = Path(os.environ["LAPTRACE_ACRL_DATA"])
        line = D.Line.from_data(data, LIME)
        fit = json.loads(Path(os.environ["LAPTRACE_ACRL_FIT"]).read_text())["fit"] if os.environ.get("LAPTRACE_ACRL_FIT") else None
        spc, u = P.steer_from_fit(fit)
        spc = spc or P.DEFAULT_STEER_PER_CURV
        poly = A.line_poly(line)
        i, st, lat, dist = poly.project(LIME_HOTLAP)
        print(f"\nLime Rock Hotlap spot: {dist:.2f} m from the policy's line, at {st:.0f} of {poly.length:.0f} m; widths {line.wl[i]:.1f}/{line.wr[i]:.1f} m")
        self.assertLess(dist, A.START_LINE_M)
        self.assertIsNone(A.start_check_ac(frame(*LIME_HOTLAP), poly, A.widths_of(line)))
        # a line keeper in place of the policy (no torch here): the line's curvature and the offset
        norm = dict(mu=[0.0] * 23, sd=[1.0] * 23, steer_mu=0.0, steer_sd=0.1)
        act = lambda h: np.array([(h[-1, 3] * spc * (1 + u * h[-1, 0] ** 2) + 0.05 * h[-1, 1] + 0.5 * h[-1, 2]) / 0.1, 0.0, -3.0])
        policy = D.Policy(act, norm, LIME, line, steer_rate=3.0)
        clock = D.FakeClock()
        yaw = P.heading(poly.tangent_at(st))
        car = P.SimCar(*LIME_HOTLAP, yaw, steer_per_curv=spc, understeer=u, lag_s=float(fit.get("tau", 0.08)) if fit else 0.08)
        src = P.SimSource(car, clock, LIME, lambda x, z: False, limit_s=40)
        po = A.for_drive(types.SimpleNamespace(pit_start=True), LIME, None, policy, None, log=lambda m: None)
        s = D.Session(policy, src, src, D.FakeArm(clock, clock() + 0.5), D.FakeWatch(clock), max_s=25, clock=clock, sleep=clock.sleep, log=lambda m: None, pitout=po)
        s.run()
        ev = dict(po.events)
        r = P.sim_report(s, src, po.cur)
        print(f"phases {[p for p, _ in po.events]}, launch {ev.get('handover', 0) - ev.get('launch', 0):.1f} s, hand-over at {r['speed_at_handover']} km/h, "
              f"{r['handover']['max_line_off_m']} m off the line, steer step {r['handover']['max_steer_step']}; ended: {s.reason}")
        self.assertEqual([p for p, _ in po.events][:3], ["launch", "handover", "rl"], s.reason)
        self.assertGreaterEqual(r["speed_at_handover"], P.MERGE_KMH)
        pts = np.array([(x, z) for (t, x, z, _) in src.path if ev["launch"] <= t < ev["handover"]])
        self.assertLess(max(abs(po.cur.path.poly.project(q)[2]) for q in pts), 0.5)


class Hook(unittest.TestCase):
    def test_only_ac_with_pit_start(self):
        pol = toy_policy()
        sentinel = object()
        self.assertIs(A.for_drive(types.SimpleNamespace(pit_start=False), COMBO, None, pol, sentinel), sentinel)
        evo = toy_policy("evo-kyalami-gp-ferrari_296_gt3")
        self.assertIs(A.for_drive(types.SimpleNamespace(pit_start=True), evo.combo, None, evo, sentinel), sentinel)
        self.assertIsInstance(A.for_drive(types.SimpleNamespace(pit_start=True), COMBO, None, pol, None, log=lambda m: None), A.AcStart)

    def test_in_the_pits_without_a_path_waits_with_a_reason(self):
        po = A.for_drive(types.SimpleNamespace(pit_start=True), COMBO, None, toy_policy(), None, log=lambda m: None)
        x, z, _ = at(10.0, 0.5)
        why = po.start_check(frame(x, z, in_pit=True))
        self.assertIn("no pit-exit path", why)

    def test_in_the_pits_with_a_path_uses_the_pit_exit(self):
        line = A.line_poly(ring_line())
        # a straight "pit lane" 12 m left of the line, merging at 150 m
        st = np.arange(0.0, 200.0)
        off = 12.0 * (1 - np.clip((st - 100) / 100, 0, 1))
        pts = np.array([np.array(at(s, o)[:2]) for s, o in zip(st, off)])
        path = P.PitPath(combo=COMBO, p=pts, v=np.full(len(pts), 40.0), src=np.zeros(len(pts), int), count=np.ones(len(pts), int),
                         spread=np.zeros(len(pts)), handover_from=P.handover_station(pts, line))
        pit = P.PitOut(path, log=lambda m: None)
        po = A.for_drive(types.SimpleNamespace(pit_start=True), COMBO, None, toy_policy(), pit, log=lambda m: None)
        f = frame(*pts[5], in_pit=True)
        self.assertIsNone(po.start_check(f))
        self.assertIs(po.cur, pit)
        x, z, _ = at(300.0, 0.3)
        self.assertIsNone(po.start_check(frame(x, z)))
        self.assertIs(po.cur, po.line_start)


if __name__ == "__main__":
    unittest.main()
