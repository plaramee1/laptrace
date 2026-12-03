"""pitout.py without a game: synthetic pit lanes, driver-like departures,
a simulated car driven by the follower, and the hand-over to a policy.

Run from ml/:  python -m unittest tests.test_pitout -v
With LAPTRACE_DRIVE_DB (a COPY of laptrace.db) and LAPTRACE_DRIVE_MODELS set,
The driver's real pit exits (Kyalami 296, Lime Rock MX5) are extracted, replayed
and driven into the real RL policy too.
"""

from __future__ import annotations

import json
import math
import os
import sqlite3
import tempfile
import unittest
from pathlib import Path

import numpy as np

from laptrace_ml import drive as D
from laptrace_ml import pitout as P
from laptrace_ml.data import COL, FIELDS, combo_id

R = 400.0  # the racing line: a big ring, driven so that heading grows (a right-hander)
GAME, TRACK, LAYOUT, CAR = "ac", "pit_ring", "", "test_car"
COMBO = combo_id(GAME, TRACK, LAYOUT, CAR)
PIT_OFF = 12.0  # the pit lane, this far to the driver's left of the line
LANE_M = 150.0  # pit lane length, then it merges
MERGE_END = 230.0
GAIN = 8.0  # steer per 1/m in the synthetic laps


def ring(n_per_m: float = 1.0) -> np.ndarray:
    n = int(2 * math.pi * R * n_per_m)
    a = np.arange(n) / (R * n_per_m)
    return np.stack([R * np.sin(a), R - R * np.cos(a)], axis=1)


def ring_line() -> D.Line:
    p = ring()
    return D.Line(p, np.full(len(p), 1 / R))


def ring_poly() -> P.Polyline:
    return P.Polyline(ring(), closed=True)


def lane_offset(s: np.ndarray, bias: float = 0.0) -> np.ndarray:
    """Pit lane offset from the line (+ = left) along the line's station."""
    u = np.clip((s - LANE_M) / (MERGE_END - LANE_M), 0, 1)
    return (PIT_OFF + bias) * (1 - (3 * u**2 - 2 * u**3))


def lane_xz(s: np.ndarray, bias: float = 0.0) -> np.ndarray:
    a = s / R
    c = np.stack([R * np.sin(a), R - R * np.cos(a)], axis=1)
    t = np.stack([np.cos(a), np.sin(a)], axis=1)
    left = np.stack([t[:, 1], -t[:, 0]], axis=1)
    return c + lane_offset(s, bias)[:, None] * left


def departure_samples(bias: float = 0.0, end_s: float = 320.0, wait_s: float = 2.0, start_s: float = 0.0, noise: float = 0.0, seed: int = 0,
                      v_lane: float = 40.0, v_out: float = 70.0) -> np.ndarray:
    """recorder::FIELDS at 100 Hz: standing in the box, then out along the lane
    at v_lane km/h, accelerating to v_out once it merges."""
    rng = np.random.default_rng(seed)
    dt = 0.01
    t, s, v = 0.0, start_s, 0.0
    rows = []
    while s < end_s:
        if t < wait_s:
            a = 0.0
        else:
            vt = (v_lane if s < LANE_M else v_out) / 3.6
            a = float(np.clip((vt - v) * 2.0, -6, 3.0))
        v = max(0.0, v + a * dt)
        s += v * dt
        rows.append((t, s, v))
        t += dt
    rows = np.array(rows)
    xz = lane_xz(rows[:, 1], bias) + (rng.normal(0, noise, (len(rows), 2)) if noise else 0)
    k = P.signed_curv(lane_xz(np.arange(0, end_s + 5, 1.0), bias))
    steer = np.interp(rows[:, 1], np.arange(0, end_s + 5, 1.0), k) * GAIN
    out = np.zeros((len(rows), len(FIELDS)))
    out[:, COL["t_ms"]] = rows[:, 0] * 1000
    out[:, COL["pos"]] = (rows[:, 1] / (2 * math.pi * R)) % 1
    out[:, COL["speed_kmh"]] = rows[:, 2] * 3.6
    out[:, COL["gas"]] = 0.4
    out[:, COL["steer"]] = steer
    out[:, COL["x"]] = xz[:, 0]
    out[:, COL["z"]] = xz[:, 1]
    return out


def demos_of(*samples: np.ndarray) -> list[P.Demo]:
    line = ring_poly()
    out = []
    for i, s in enumerate(samples):
        out.extend(P.departures([i], s, line))
    return out


def toy_policy() -> D.Policy:
    """Steers against the offset from the line, half throttle: deterministic."""
    norm = dict(mu=[0.0] * 23, sd=[1.0] * 23, steer_mu=0.0, steer_sd=0.1)
    # steer = the line's curvature x GAIN + 0.05/m of offset + 0.5/rad of heading error (+ = right)
    act = lambda h: np.array([(h[-1, 3] * GAIN + 0.05 * h[-1, 1] + 0.5 * h[-1, 2]) / 0.1, 0.0, -3.0])
    return D.Policy(act, norm, COMBO, ring_line(), steer_rate=3.0, steer_lock=0.6)


def built_path(n: int = 4, end_s: float = 320.0) -> P.PitPath:
    demos = demos_of(*[departure_samples(bias=b, end_s=end_s, seed=k) for k, b in enumerate(np.linspace(-0.3, 0.3, n))])
    return P.build_path(COMBO, demos, ring_poly())


class Geometry(unittest.TestCase):
    def test_left_and_curvature_signs(self):
        # Heading along +x, the driver's left is -z (AC is left-handed).
        np.testing.assert_allclose(P.left_of(np.array([1.0, 0.0])), [0.0, -1.0])
        # The ring turns so that heading grows: + curvature = right, as + steer.
        k = P.signed_curv(ring()[:200])
        self.assertAlmostEqual(float(np.median(k)), 1 / R, delta=1e-4)

    def test_projection(self):
        poly = P.Polyline(lane_xz(np.arange(0, 100, 1.0)))
        p = poly.p[40] + 1.5 * poly.left[40]
        i, st, lat, dist = poly.project(p)
        self.assertEqual(i, 40)
        self.assertAlmostEqual(lat, 1.5, places=2)
        self.assertAlmostEqual(st, poly.s[40], delta=0.05)


class Demos(unittest.TestCase):
    def test_stints_join_where_one_lap_ends_and_the_next_starts(self):
        s = departure_samples(end_s=200)
        h = len(s) // 2
        a, b = s[:h], s[h:].copy()
        b[:, COL["t_ms"]] -= b[0, COL["t_ms"]]
        far = b.copy()
        far[:, COL["x"]] += 100
        st = P.stints([(1, a), (2, b)])
        self.assertEqual([ids for ids, _ in st], [[1, 2]])
        self.assertTrue(np.all(np.diff(st[0][1][:, COL["t_ms"]]) > 0))
        self.assertEqual([ids for ids, _ in P.stints([(1, a), (2, far)])], [[1], [2]])

    def test_a_departure_from_the_box_to_the_line(self):
        d = demos_of(departure_samples())
        self.assertEqual(len(d), 1)
        self.assertEqual(d[0].end, "merged")
        self.assertLess(d[0].v[0], P.STOP_KMH)
        _, dist = P.nearest(ring(), d[0].xz[-1:])
        self.assertLessEqual(dist[0], P.MERGE_M)

    def test_standing_on_the_line_is_not_a_pit_exit(self):
        s = departure_samples(start_s=MERGE_END + 10, end_s=MERGE_END + 200)
        self.assertEqual(demos_of(s), [])

    def test_the_stop_at_the_end_is_trimmed(self):
        s = departure_samples(end_s=120)
        # brake to a halt at the end of the recording, then stand
        n = len(s)
        v = s[:, COL["speed_kmh"]].copy()
        tail = np.linspace(v[-1], 0.0, 150)
        s2 = np.vstack([s, s[-150:]])
        s2[n:, COL["t_ms"]] = s[-1, COL["t_ms"]] + np.arange(1, 151) * 10
        s2[n:, COL["speed_kmh"]] = tail
        s2[n:, COL["x"]], s2[n:, COL["z"]] = s[-1, COL["x"]], s[-1, COL["z"]]
        stand = np.repeat(s2[-1:], 100, axis=0)
        stand[:, COL["t_ms"]] += np.arange(1, 101) * 10
        stand[:, COL["speed_kmh"]] = 0.0
        d = demos_of(np.vstack([s2, stand]))
        self.assertEqual(d[0].end, "stopped")
        self.assertGreater(d[0].v[-1], 20.0, "the braking to a halt is cut off")


class Averaging(unittest.TestCase):
    def test_several_demos_average_to_the_lane(self):
        biases = [-0.4, -0.1, 0.2, 0.3]
        demos = demos_of(*[departure_samples(bias=b, end_s=140, noise=0.05, seed=k) for k, b in enumerate(biases)])
        self.assertEqual(len(demos), 4)
        p, v, cnt, spread = P.average(demos)
        truth = P.Polyline(lane_xz(np.arange(0, 140, 0.5), float(np.mean(biases))))
        mid = p[10:-10]
        err = [abs(truth.project(q)[2]) for q in mid]
        self.assertLess(max(err), 0.15)
        self.assertEqual(int(np.median(cnt)), 4)
        self.assertAlmostEqual(float(np.median(spread[10:-10])), float(np.std(biases)), delta=0.08)
        self.assertAlmostEqual(float(np.median(v[60:-10])), 40.0, delta=2.0)

    def test_chain_extends_the_base_with_a_longer_demo(self):
        a = departure_samples(end_s=120)  # box to 120 m
        b = departure_samples(end_s=200, wait_s=0.5)
        b = b[b[:, COL["pos"]] * 2 * math.pi * R > 40]  # starts rolling at 40 m: not a departure itself
        line = ring_poly()
        da = P.departures([1], a, line)
        db = P.Demo(laps=[2], t=b[:, 0] / 1000, xz=b[:, [COL["x"], COL["z"]]], v=b[:, COL["speed_kmh"]], steer=b[:, COL["steer"]],
                    gas=b[:, COL["gas"]], brake=b[:, COL["brake"]], end="ended")
        base = P.chain(da + [db])
        self.assertGreater(P.arclen(base)[-1], 190)  # the longer one, from 40 m
        np.testing.assert_allclose(base[0], a[0, [COL["x"], COL["z"]]], atol=1.0)  # and the box before it

    def test_a_synthetic_merge_when_no_demo_reaches_the_line(self):
        path = built_path(end_s=120)  # every demo ends in the pit lane, 12 m off the line
        self.assertEqual(path.meta["merge"], "synthetic")
        self.assertTrue((path.src == 1).any() and (path.src == 2).any())
        _, dist = P.nearest(ring(), path.p[int(path.handover_from):])
        self.assertLessEqual(float(dist.max()), P.HANDOVER_PATH_M + 0.05)
        # smooth: no kink between the demos and the merge
        k = np.abs(P.signed_curv(path.p))
        self.assertLess(float(k[5:-5].max()), 0.08)
        self.assertGreaterEqual(float(path.v[path.src == 2].min()), P.MERGE_KMH)

    def test_a_driven_merge_needs_no_synthetic_part(self):
        path = built_path(end_s=320)
        self.assertEqual(path.meta["merge"], "driven")
        self.assertTrue((path.src == 0).all())
        self.assertGreater(path.handover_from, MERGE_END - 40)

    def test_steering_gain_is_fitted_from_the_laps(self):
        path = built_path()
        self.assertEqual(path.meta["steer_fit"]["used"], "fit")
        self.assertAlmostEqual(path.steer_per_curv, GAIN, delta=GAIN * 0.15)

    def test_json_round_trip(self):
        path = built_path(end_s=120)
        with tempfile.TemporaryDirectory() as d:
            f = Path(d) / f"{COMBO}.pitout.json"
            f.write_text(json.dumps(path.to_json(dict(game=GAME))))
            back = P.PitPath.load(f)
            self.assertEqual(P.find_pitout(Path(d), COMBO), f)
        np.testing.assert_allclose(back.p, path.p, atol=0.01)
        self.assertEqual(back.handover_from, round(path.handover_from, 1))
        self.assertEqual(back.meta["game"], GAME)


class ClosedLoop(unittest.TestCase):
    """A simulated car, driven only by what goes to the pad."""

    def run_sim(self, path=None, **kw):
        path = path or built_path(end_s=120)
        s, src, po = P.sim_drive(path, toy_policy(), max_s=kw.pop("max_s", 45.0), **kw)
        return s, src, po, P.sim_report(s, src, po)

    def test_from_the_box_to_the_policy(self):
        s, src, po, r = self.run_sim()
        self.assertEqual(r["phases"], ["pit exit", "handover", "rl"], r)
        self.assertLess(r["max_err_m"], 0.5, r)
        self.assertGreaterEqual(r["speed_at_handover"], P.MERGE_KMH)
        self.assertLess(r["handover"]["max_steer_step"], 0.1, "a clean blend")
        self.assertIn("session limit", s.reason)
        self.assertGreater(r["handover"]["rl_s"], 5)
        # the launch is gentle: gas rises from GAS_START at GAS_RATE
        gas = np.array([w[2] for w in src.writes[:30]])
        self.assertLessEqual(float(gas.max()), P.GAS_START + P.GAS_RATE * 1.0 + 0.05)

    def test_tracks_with_the_wrong_steering_gain(self):
        for g in (0.7, 1.4):
            _, _, _, r = self.run_sim(true_gain=g)
            self.assertEqual(r["phases"], ["pit exit", "handover", "rl"], (g, r))
            self.assertLess(r["max_err_settled_m"], 0.5, (g, r))

    def test_starting_off_the_path_and_rolling(self):
        _, _, _, r = self.run_sim(start_station=30, start_lateral=1.2, start_yaw_err=0.1)
        self.assertEqual(r["phases"][0], "pit exit")
        self.assertLess(r["max_err_settled_m"], 0.5, r)

    def test_pit_limit_is_kept_in_the_pit_lane(self):
        path = built_path(end_s=120)
        path.pit_limit_kmh = 25.0
        s, src, po, r = self.run_sim(path)
        lane = [v for (_, x, z, v) in src.path if src.in_pit(x, z)]
        self.assertLess(max(lane), 25.0)

    def test_noisy_positions(self):
        _, _, _, r = self.run_sim(noise_m=0.05)
        self.assertEqual(r["phases"], ["pit exit", "handover", "rl"], r)
        self.assertLess(r["max_err_settled_m"], 0.5, r)


class Safety(unittest.TestCase):
    def last_release(self, writes):
        brake = [w for w in writes if tuple(w[1:]) == (0.0, 0.0, 1.0)]
        self.assertGreaterEqual(len(brake), int(D.RELEASE_BRAKE_S * D.RATE_HZ))
        self.assertEqual(tuple(writes[-1][1:]), (0.0, 0.0, 0.0))

    def test_a_car_ahead_stops_it(self):
        path = built_path(end_s=120)
        ahead = lambda t: [tuple(path.poly.at(80.0))] if t > 1008 else []
        s, src, po = P.sim_drive(path, toy_policy(), others=ahead, max_s=40)
        self.assertIn("car", s.reason)
        self.assertEqual(po.phase, "pit exit")
        self.last_release(src.writes)

    def test_a_car_behind_does_not(self):
        path = built_path(end_s=120)
        behind = lambda t: [tuple(path.poly.at(0.0))] if t > 1008 else []
        s, _, po = P.sim_drive(path, toy_policy(), others=behind, max_s=40)
        self.assertNotIn("car", s.reason)

    def test_off_the_path_stops_it(self):
        path = built_path(end_s=120)
        # A car that steers the other way: it leaves the path at once.
        s, src, po = P.sim_drive(path, toy_policy(), true_gain=-1.0, max_s=40)
        self.assertIn("off the path", s.reason)
        self.last_release(src.writes)

    def test_too_fast_for_the_path_stops_it(self):
        path = built_path(end_s=120)
        fo = P.Follower(path)
        f = D.Frame(t=1.0, age_ms=10, status=2, in_pit=True, x=float(path.p[50, 0]), z=float(path.p[50, 1]), speed_kmh=70.0, yaw_rate=0, tyres_out=0, combo=COMBO,
                    vx=1.0, vz=0.0)
        c = fo.command(f)
        why = P.path_check(f, None, fo, c, path.speed_at(c.station))
        self.assertIn("km/h", why)

    def test_touching_the_wheel_stops_it(self):
        path = built_path(end_s=120)
        s, src, po = P.sim_drive(path, toy_policy(), touch_after=5.0, max_s=40)
        self.assertIn("real input", s.reason)
        self.last_release(src.writes)

    def test_nothing_moves_until_armed(self):
        path = built_path(end_s=120)
        s, src, po = P.sim_drive(path, toy_policy(), arm_after=math.inf, max_s=10)
        self.assertTrue(all(w[2] == 0.0 for w in src.writes), "never any throttle")
        self.assertEqual(s.driven, 0)
        self.assertIsNone(po.phase)

    def test_hands_on_the_wheel_delays_the_start(self):
        path = built_path(end_s=120)
        clock = D.FakeClock()
        f = D.Frame(t=1.0, age_ms=10, status=2, in_pit=True, x=float(path.p[0, 0]), z=float(path.p[0, 1]), speed_kmh=0, yaw_rate=0, tyres_out=0, combo=COMBO)
        po = P.PitOut(path, log=lambda m: None)
        self.assertIsNone(po.start_check(f, D.FakeWatch(clock)))
        self.assertIn("hands off", po.start_check(f, D.FakeWatch(clock, held=(0, math.inf))))
        far = D.Frame(**{**f.__dict__, "z": f.z + 8})
        self.assertIn("pit-exit path", po.start_check(far, None))

    def test_without_pit_start_it_waits_in_the_pits(self):
        path = built_path(end_s=120)
        clock = D.FakeClock()
        car = P.SimCar(float(path.p[0, 0]), float(path.p[0, 1]), P.heading(path.poly.t[0]))
        src = P.SimSource(car, clock, COMBO, lambda x, z: True, limit_s=8)
        s = D.Session(toy_policy(), src, src, D.FakeArm(clock, clock() + 0.5), D.FakeWatch(clock), max_s=6, clock=clock, sleep=clock.sleep, log=lambda m: None)
        s.run()
        self.assertEqual(s.driven, 0)
        self.assertTrue(any("pits" in (r.get("waiting") or "") for r in s.arm.reports))


class Phases(unittest.TestCase):
    def test_status_and_run_log_carry_the_phase(self):
        from laptrace_ml import calib as C

        path = built_path(end_s=120)
        with tempfile.TemporaryDirectory() as d:
            log = C.RunLog(Path(d) / "run.jsonl", dict(mode="drive"))
            clock = D.FakeClock()
            car = P.SimCar(float(path.p[0, 0]), float(path.p[0, 1]), P.heading(path.poly.t[0]))
            pit_end = path.handover_from - 20
            src = P.SimSource(car, clock, COMBO, lambda x, z: path.poly.project((x, z))[1] < pit_end, limit_s=50)
            po = P.PitOut(path, log=lambda m: None)
            arm = D.FakeArm(clock, clock() + 0.5)
            s = D.Session(toy_policy(), src, src, arm, D.FakeWatch(clock), max_s=40, clock=clock, sleep=clock.sleep, log=lambda m: None, pitout=po, runlog=log)
            s.run()
            log.end(s.reason)
            rows = [json.loads(x) for x in (Path(d) / "run.jsonl").read_text().splitlines()]
        phases = [r.get("ph") for r in rows if r.get("kind") is None and r.get("e")]
        self.assertEqual(list(dict.fromkeys(phases)), ["pit exit", "handover", "rl"])
        seen = [r.get("phase") for r in arm.reports if r.get("state") == "driving"]
        self.assertEqual(list(dict.fromkeys(seen)), ["pit exit", "handover", "rl"])

    def test_on_the_line_it_skips_the_pit_exit(self):
        path = built_path(end_s=120)
        clock = D.FakeClock()
        p0 = ring()[int(MERGE_END + 60)]
        car = P.SimCar(float(p0[0]), float(p0[1]), (MERGE_END + 60) / R, v_kmh=60)
        car.write(0.0, 0.3, 0.0)
        src = P.SimSource(car, clock, COMBO, lambda x, z: False, limit_s=10)
        po = P.PitOut(path, log=lambda m: None)
        s = D.Session(toy_policy(), src, src, D.FakeArm(clock, clock() + 0.3), D.FakeWatch(clock), max_s=5, clock=clock, sleep=clock.sleep, log=lambda m: None, pitout=po)
        s.run()
        self.assertEqual([p for p, _ in po.events], ["rl"])
        self.assertGreater(s.driven, 100)

    def test_snapshots_carry_velocity_and_other_cars(self):
        snap = dict(game="ac", connected=True, age_ms=5, statics=dict(track=TRACK, track_config=LAYOUT, car=CAR),
                    physics=dict(speed_kmh=10, velocity=[1.5, 0.0, -2.0], angular_vel=[0, 0, 0]), graphics=dict(status=2, coords=[1, 0, 2]),
                    cars=dict(cars=[dict(ai=False, x=1, z=2, in_pitlane=True), dict(ai=True, x=30, z=4)]))
        f = D.frame_from_snapshot(snap, 0.0)
        self.assertEqual((f.vx, f.vz), (1.5, -2.0))
        self.assertEqual(f.others, ((30.0, 4.0),))
        self.assertTrue(f.in_pit)


class Replay(unittest.TestCase):
    def test_a_recorded_departure_through_the_session(self):
        """Open loop: the driver's (synthetic) departure as live telemetry, the
        follower's commands into a fake pad, the hand-over where he merged."""
        path = built_path(end_s=320)
        d = P.departures([1], departure_samples(bias=0.1, end_s=400, seed=9), ring_poly(), tail_s=8.0)[0]
        s, sink, po = P.replay_session(path, d, toy_policy(), (GAME, TRACK, LAYOUT, CAR))
        self.assertEqual([p for p, _ in po.events], ["pit exit", "handover", "rl"])
        r = P.replay_follow(path, d)
        self.assertLess(r["max_off_m"], 0.5)
        self.assertGreater(r["steer_same_side"], 0.8)


DB, MODELS = os.environ.get("LAPTRACE_DRIVE_DB"), os.environ.get("LAPTRACE_DRIVE_MODELS")


@unittest.skipUnless(DB and MODELS, "LAPTRACE_DRIVE_DB and LAPTRACE_DRIVE_MODELS for the driver's real pit exits")
class RealPitExits(unittest.TestCase):
    """The driver's own pit exits from a DB copy, the policies under the models dir."""

    def combo(self, key: tuple):
        cid = combo_id(*key)
        model = D.find_model(Path(MODELS), cid)
        data = D.find_data(model, cid, Path(MODELS))
        line, edges, _ = P.find_line([data], cid, None, key)
        conn = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
        demos = P.combo_demos(conn, key, line)
        every = P.combo_demos(conn, key, line, {i for i, _ in P.combo_laps_ids(conn, key)})
        path = P.build_path(cid, demos, line, steer_demos=every)
        fit = P.model_fit(model, cid)
        return conn, demos, path, D.load_policy(model, data, cid), fit, line

    def check(self, key, n_demos):
        conn, demos, path, policy, fit, line = self.combo(key)
        self.assertGreaterEqual(len(demos), n_demos)
        # The driver's departures agree with the averaged path (open loop).
        for d in demos:
            r = P.replay_follow(path, d)
            if r["frames"] > 30:
                self.assertLess(r["mean_off_m"], 0.3, r)
        # A simulated car steering like the model's car fit follows the path and hands over.
        for g in (1.0, 0.8, 1.25):
            s, src, po = P.sim_drive(path, policy, true_gain=g, max_s=30, car_fit=fit)
            r = P.sim_report(s, src, po)
            self.assertEqual(r["phases"], ["pit exit", "handover", "rl"], (g, r))
            self.assertLess(r["max_err_settled_m"], 0.5, (g, r))
            self.assertLess(r["handover"]["max_steer_step"], 0.1, (g, r))
        return path

    def test_kyalami_296(self):
        path = self.check(("evo", "Kyalami", "GP", "Ferrari 296 GT3"), 5)
        self.assertEqual(path.meta["merge"], "synthetic")  # no recorded exit reaches the racing line yet

    def test_lime_rock_mx5(self):
        key = ("ac", "rt_lime_rock_park", "no_chicane", "ks_mazda_mx5_cup")
        conn, demos, path, policy, fit, line = self.combo(key)
        self.check(key, 1)
        # His recorded out lap played as live telemetry: pit exit -> hand-over -> RL.
        for d in P.combo_demos(conn, key, line, tail_s=10.0):
            s, sink, po = P.replay_session(path, d, policy, key, car_fit=fit)
            self.assertEqual([p for p, _ in po.events], ["pit exit", "handover", "rl"], s.reason)


if __name__ == "__main__":
    unittest.main()
