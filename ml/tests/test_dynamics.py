"""sim2's dynamic car, randomisation and track edges, without a database or a game.

Run from ml/:  python -m unittest discover -s tests -v
A 200 m-radius ring (and a straight) stand in for a track; the envelope is flat.
"""

from __future__ import annotations

import math
import struct
import tempfile
import unittest
from pathlib import Path

import numpy as np
import torch

from laptrace_ml import data as Dt
from laptrace_ml import dynamics as Y
from laptrace_ml import edges as Ed
from laptrace_ml import env as E
from laptrace_ml import simlap

LAT, BRK, ACC = 12.0, 11.0, 4.0  # m/s^2, flat in speed
R_RING = 200.0


def envelope() -> simlap.Envelope:
    n = 40
    f = lambda x: np.full(n, x, np.float32)
    return simlap.Envelope(np.float32(10.0), f(LAT), f(BRK), f(ACC), np.float32(80.0), np.float32(2.0))


def car(**kw) -> Y.DynFit:
    P = Y.DynFit(car="test", L=2.4, wf=0.5, h=0.45, tw=1.5, G=-0.3, bias=0.0, cf=22.0, cr=28.0, ki=1.0, tau_s=0.05,
                 ratios=[5.0, 7.0, 9.0], rpm_up=6500.0, rpm_max=7000.0, t_shift=0.1, coast0=1.0, coast2=0.0004)
    for k, v in kw.items():
        setattr(P, k, v)
    return P


def fake_track(curv: float = 0.0, n: int = 4000, width: float = 1e4, dyn: Y.DynFit | None = None) -> E.Track:
    """A Track without a dataset: a straight (curv 0) or a ring of constant curvature."""
    tr = object.__new__(E.Track)
    tr.combo, tr.info = "test", dict(game="ac", track="t", layout="", car="test")
    tr.n, tr.length = n, float(n)
    tr.curv = np.full(n, curv)
    s = np.arange(n, dtype=float)
    if curv:
        a = s * curv
        tr.p = np.stack([np.cos(a) / curv, -np.sin(a) / curv], axis=1)
    else:
        tr.p = np.stack([s, np.zeros(n)], axis=1)
    tr.wl, tr.wr = np.full(n, width), np.full(n, width)
    tr.env = envelope()
    tr.floor_ay, tr.floor_v = np.zeros(n), np.zeros(n)
    tr.fit = E.CarFit(gain=-0.12, u=0.0005, tau=0.1, bias=0.0, steer_rate=5.0, steer_lock=1.0, coast=1.0,
                      regression_gain=-0.1, replay_err_m=0.0, replay_err_naive_m=0.0)
    tr.dyn = dyn if dyn is not None else car()
    tr.starts = np.array([[10.0, 0.0, 0.0, 30.0, 0.0]])
    tr.edges_source = "test"
    tr.laps = {0: dict(meta=dict(k=0, lap_ms=int(n / 30 * 1000), valid=True))}
    tr.best_k = 0
    return tr


NORM = dict(mu=[0.0] * 23, sd=[1.0] * 23, steer_mu=0.0, steer_sd=1.0)


def logit(p):
    return math.log(p / (1 - p))


def run(env: E.LapEnv, steer: float, gas: float, brake: float, steps: int, every=None):
    """Hold the inputs for `steps`; returns the info of each step."""
    out = []
    a = torch.tensor([[steer, logit(max(min(gas, 0.999), 0.001)), logit(max(min(brake, 0.999), 0.001))]]).expand(env.N, 3)
    for k in range(steps):
        _, done, _, info = env.step(a)
        out.append(dict(info, ay=env.last[0].clone(), ax=env.last[1].clone(), lat=env.last[2].clone(), long=env.last[3].clone(),
                        v=env.v.clone(), r=env.ds.r.clone() if env.kind == "dynamic" else None, done=done.clone()))
    return out


def start(tr, v=30.0, steer=0.0, n=1, **kw):
    env = E.LapEnv(tr, NORM, n, torch.device("cpu"), max_steps=10**9, kind="dynamic", **kw)
    env.reset(state=[10.0, 0.0, 0.0, v, steer])
    return env


class Straight(unittest.TestCase):
    def test_goes_straight_and_accelerates(self):
        env = start(fake_track())
        out = run(env, 0.0, 1.0, 0.0, 60)
        self.assertLess(abs(float(env.n_[0])), 0.01)
        self.assertLess(abs(float(Y.slip_angle(env.ds)[0])), 1e-3)
        self.assertGreater(float(env.v[0]), 30.0 + 0.6 * ACC * 2.0)  # 2 s near full accel (shifts and drag cost a little)
        self.assertLessEqual(float(env.v[0]), 30.0 + ACC * 2.0 + 0.05)

    def test_brakes_no_more_than_the_envelope(self):
        env = start(fake_track())
        out = run(env, 0.0, 0.0, 1.0, 30)
        dv = 30.0 - float(env.v[0])
        self.assertLessEqual(dv, BRK * 1.0 + 0.05)
        self.assertGreater(dv, BRK * 0.8)

    def test_shifts_up_at_the_rpm_with_a_cut(self):
        env = start(fake_track(), v=31.4)  # 6280 rpm in first (5 m/s per 1000 rpm), under 0.97 x 6500
        self.assertEqual(float(env.ds.gear[0]), 0.0)
        cut = []
        for _ in range(30):
            o = run(env, 0.0, 1.0, 0.0, 1)[0]
            if float(env.ds.shift_t[0]) > 0:
                cut.append(float(o["ax"][0]))
        self.assertEqual(float(env.ds.gear[0]), 1.0)
        self.assertTrue(cut)
        self.assertTrue(all(a < 0 for a in cut))  # no drive during the shift


class Cornering(unittest.TestCase):
    def test_steady_corner(self):
        """Constant steer: a steady yaw rate, small body slip, the right direction."""
        env = start(fake_track(), v=25.0)
        out = run(env, 0.1, 0.35, 0.0, 150)  # + steer = right
        r = [float(o["r"][0]) for o in out]
        self.assertLess(r[-1], -0.05)  # turning right
        self.assertLess(abs(r[-1] - r[-15]), 0.01)  # settled
        self.assertLess(abs(float(Y.slip_angle(env.ds)[0])), 0.06)

    def test_understeer(self):
        """The fitted balance understeers: path curvature per steer falls with speed."""
        k = []
        for v in (15.0, 35.0):
            env = start(fake_track(), v=v)
            run(env, 0.03, 0.3, 0.0, 120)
            k.append(abs(float(env.ds.r[0])) / float(env.v[0]) / 0.03)
        self.assertGreater(k[0], k[1])
        self.assertGreater(Y.understeer_gradient(car()), 0)

    def test_never_past_the_envelope(self):
        """Full lock with full gas, then full brake, from fast: the car slides, the envelope holds."""
        for gas, brake in ((1.0, 0.0), (0.0, 1.0), (0.5, 0.5)):
            env = start(fake_track(), v=45.0, n=1)
            out = run(env, 0.8, gas, brake, 45)
            for o in out:
                if bool(o["done"][0]):
                    break
                self.assertLessEqual(float(o["use"][0]), 1.0 + 1e-3)
                self.assertLessEqual(abs(float(o["ay"][0])), float(o["lat"][0]) * (1 + 1e-3))

    def test_too_fast_runs_wide(self):
        """On the ring above the speed its grip allows, the car runs wide (left of a right-hand ring? here: outside)."""
        tr = fake_track(curv=-1 / R_RING, width=6.0)  # right-hand ring
        v_lim = math.sqrt(LAT * R_RING)
        env = start(tr, v=v_lim * 1.2)
        steer_for = 1 / R_RING * tr.dyn.L / abs(tr.dyn.G)  # kinematic steer, more for understeer
        out = run(env, steer_for * 3, 0.3, 0.0, 120)
        self.assertTrue(any(bool(o["done"][0]) for o in out))
        self.assertGreater(float(env.n_[0]), 0.0)  # off on the left = the outside of a right-hander

    def test_lift_mid_corner_does_not_spin(self):
        """Lifting at 90 % of the grip in a steady corner: the car tightens a little, no spin."""
        tr = fake_track(curv=-1 / R_RING)
        v = math.sqrt(0.9 * LAT * R_RING)
        env = start(tr, v=v)
        run(env, 0.04, 0.4, 0.0, 30)
        out = run(env, 0.04, 0.0, 0.0, 45)
        self.assertLess(max(abs(float(Y.slip_angle(env.ds)[0])), 0), E.SPIN_BETA)
        self.assertFalse(any(bool(o["spin"][0]) for o in out))

    def test_weight_transfer_moves_grip(self):
        P = car()
        lat = torch.tensor([LAT])
        z = torch.zeros(1)
        caps = {}
        for name, ax in (("braking", -8.0), ("accelerating", 4.0)):
            # Pure slip at a large angle on both axles: the force is each axle's cap.
            fyf, fyr, *_ = Y.axle_forces(P, torch.tensor([30.0]), z, z, torch.tensor([0.2]), z, z, lat, torch.ones(1), torch.tensor([ax]), z, 2.0)
            caps[name] = float(fyf[0])
        self.assertGreater(caps["braking"], caps["accelerating"])


class Randomisation(unittest.TestCase):
    def test_lag_delays_the_input(self):
        tr = fake_track()
        e0 = start(tr, car=dict(lag=0))
        e3 = start(tr, car=dict(lag=3))
        for e in (e0, e3):
            e.rlag[:] = int(e.car["lag"])
        for k in range(6):
            st = 0.2 if k >= 1 else 0.0
            a = torch.tensor([[st, 0.0, -5.0]])
            e0.step(a), e3.step(a)
            if k == 1:
                self.assertGreater(abs(float(e0.steer[0])), 0.0)
                self.assertEqual(float(e3.steer[0]), 0.0)
        self.assertGreater(abs(float(e3.steer[0])), 0.0)

    def test_grip_scales_the_cap(self):
        lat = []
        for g in (0.93, 1.07):
            env = start(fake_track(), car=dict(grip=g))
            out = run(env, 0.0, 0.0, 0.0, 2)
            lat.append(float(out[-1]["lat"][0]))
        self.assertAlmostEqual(lat[1] / lat[0], 1.07 / 0.93, places=4)

    def test_random_cars_are_in_range(self):
        from laptrace_ml.rl import random_cars

        cars = random_cars(50, 7)
        self.assertTrue(all(1 - E.GRIP_RAND <= c["grip"] <= 1 + E.GRIP_RAND for c in cars))
        self.assertTrue(all(1 - E.GAIN_RAND <= c["gain"] <= 1 + E.GAIN_RAND for c in cars))
        self.assertEqual({c["lag"] for c in cars}, set(range(E.LAG_MAX + 1)))
        self.assertNotEqual(random_cars(3, 1), random_cars(3, 2))

    def test_batched_laps_match_single(self):
        """drive_laps with several cars gives each car the lap drive_lap gives it alone."""
        tr = fake_track(curv=-1 / R_RING, n=int(2 * math.pi * R_RING), width=8.0)
        tr.starts = np.array([[0.0, 0.0, 0.0, 30.0, 0.0]])
        tr.eval_start = lambda: [0.0, 0.0, 0.0, 30.0, 0.0]
        steer = 1 / R_RING * tr.dyn.L / abs(tr.dyn.G) * 1.3
        pol = lambda h: torch.tensor([[steer - 0.5 * float(0), 0.3, -4.0]]).expand(h.shape[0], 3) + torch.cat([-0.02 * h[:, -1, 1:2], torch.zeros(h.shape[0], 2)], 1)
        cars = [{}, dict(grip=0.95, gain=1.1, lag=2)]
        both = E.drive_laps(tr, NORM, pol, torch.device("cpu"), cars, distance=300)
        for c, (traj, lap) in zip(cars, both):
            one, lap1 = E.drive_lap(tr, NORM, pol, torch.device("cpu"), car=c, distance=300)
            self.assertEqual(lap is None, lap1 is None)
            if lap is not None:
                self.assertAlmostEqual(lap, lap1, places=4)
            np.testing.assert_allclose(traj["v"], one["v"], rtol=1e-5)


class PointModelUnchanged(unittest.TestCase):
    def test_nominal_point_car(self):
        """kind='point' with no randomisation is phase 3's car: lag 0, grip and gain 1."""
        tr = fake_track()
        env = E.LapEnv(tr, NORM, 2, torch.device("cpu"), max_steps=10**9, kind="point")
        env.reset(state=[10.0, 0.0, 0.0, 30.0, 0.0])
        self.assertEqual(env.kind, "point")
        self.assertTrue(torch.all(env.rgrip == 1) and torch.all(env.rgain == 1) and torch.all(env.rlag == 0))
        self.assertFalse(env.noise)



def sim3_car(**kw) -> Y.DynFit:
    """car() with sim3's assumed setup (physical yaw inertia, axle margin, load sensitivity, brake balance)."""
    P = car(cf=30.0, cr=36.0, **kw)
    return Y.sim3_setup(P, envelope())


class Sim3(unittest.TestCase):
    def test_setup(self):
        P = sim3_car()
        self.assertEqual(P.ki, Y.KI)
        self.assertGreater(P.am, 0)
        self.assertLess(P.lx, 1)
        # At full braking the load is forward: the front brakes more than its static share.
        self.assertGreater(P.brake_front, P.wf + 0.1)

    def test_front_locks_first(self):
        """Straight-line braking past the limit: the front axle saturates, the rear does not, no yaw."""
        P = sim3_car()
        z = torch.zeros(1)
        lat, B = torch.tensor([LAT]), BRK * 1.3  # ask for more than the grip
        ax = torch.tensor([-BRK])
        fx_f, fx_r = torch.tensor([-B * P.brake_front]), torch.tensor([-B * (1 - P.brake_front)])
        f = Y.axle_forces(P, torch.tensor([30.0]), z, z, z, fx_f, fx_r, lat, torch.tensor([BRK / LAT]), ax, z, 2.0)
        cap = lambda q: float(q)
        # each axle's longitudinal force over what that axle was asked for
        self.assertLess(cap(f[2][0]) / float(fx_f[0]), 1.0)
        self.assertAlmostEqual(cap(f[3][0]) / float(fx_r[0]), 1.0, places=5)
        env = start(fake_track(dyn=P))
        run(env, 0.0, 0.0, 1.0, 20)
        self.assertLess(abs(float(Y.slip_angle(env.ds)[0])), 1e-3)

    def test_load_sensitivity_moves_less_grip(self):
        z = torch.zeros(1)
        lat = torch.tensor([LAT])
        caps = {}
        for lx in (1.0, Y.LOAD_EXP):
            P = car(lx=lx)
            fyf, fyr, *_ = Y.axle_forces(P, torch.tensor([30.0]), z, z, torch.tensor([0.3]), z, z, lat, torch.ones(1), torch.tensor([-9.0]), z, 2.0)
            caps[lx] = float(fyf[0])
        self.assertLess(caps[Y.LOAD_EXP], caps[1.0])

    def test_traction_not_capped_by_a_thin_brake_table(self):
        """sim2 capped rear traction at brake(v)/lat(v) x the axle's grip; with brake(v) thin (2 m/s^2) full gas gave ~0."""
        tr = fake_track(dyn=sim3_car())
        tr.env = simlap.Envelope(np.float32(10.0), np.full(40, LAT, np.float32), np.full(40, 2.0, np.float32), np.full(40, ACC, np.float32), np.float32(80.0), np.float32(2.0))
        env = start(tr, v=20.0)
        run(env, 0.0, 1.0, 0.0, 30)
        self.assertGreater(float(env.v[0]), 20.0 + 0.6 * ACC)

    def test_relaxation_length_lags_the_force(self):
        """A step of steer builds lateral force over sigma metres rolled."""
        ay = {}
        for sigma in (0.0, 3.0):
            env = start(fake_track(dyn=car(sigma=sigma)), v=20.0)
            out = run(env, 0.05, 0.3, 0.0, 2)
            ay[sigma] = abs(float(out[0]["ay"][0]))
        self.assertLess(ay[3.0], 0.8 * ay[0.0])

    def test_dead_time(self):
        """With delay = 2 the car gets the steer two steps late."""
        env = start(fake_track(dyn=car(delay=2, tau_s=0.0)))
        self.assertEqual(env.delay, 2)
        for k in range(4):  # the first step fills the buffer (as for the randomised lag): steer 0 there
            env.step(torch.tensor([[0.2 if k else 0.0, 0.0, -5.0]]))
            if k < 3:
                self.assertEqual(float(env.steer[0]), 0.0)
        self.assertGreater(abs(float(env.steer[0])), 0.0)

    def test_smooth_table_never_above_the_table(self):
        env = start(fake_track())
        tab = torch.tensor([3.0, 5.0, 4.0, 6.0, 6.0, 2.0])
        v = torch.linspace(0, 60 / 3.6 * 1.0, 400)
        y = Y.smooth_table(env, tab, v)
        i = (v * 3.6 / env.bin).floor().long().clamp(max=len(tab) - 1)
        self.assertTrue(bool((y <= tab[i] + 1e-6).all()))
        self.assertLess(float((y[1:] - y[:-1]).abs().max()), 0.2)  # no steps

    def test_line_follower_laps_a_ring(self):
        """The hand-written driver (bc.py's teacher) holds a ring at 95 % of its grip speed."""
        n = int(2 * math.pi * R_RING)
        tr = fake_track(curv=-1 / R_RING, n=n, width=6.0, dyn=sim3_car())
        v = 0.95 * math.sqrt(LAT * R_RING)
        tr.eval_start = lambda: [0.0, 0.0, 0.0, v, 0.0]
        drv = E.TrackingDriver(tr, NORM, torch.device("cpu"), speed_scale=0.95)
        traj, lap = E.drive_lap(tr, NORM, drv, torch.device("cpu"), bind=drv.bind, distance=500)
        self.assertIsNotNone(lap)
        self.assertLess(float(np.abs(traj["beta"]).max()), 0.1)

    def test_speed_governor(self):
        env = start(fake_track(), v=30.0)
        env.vcap, env.cap_scale = torch.full((4000,), 25.0), 1.0
        out = run(env, 0.0, 1.0, 0.0, 10)
        self.assertLess(float(env.v[0]), 30.0)  # no gas above the cap: it coasts
        self.assertTrue(all(float(o["gas"][0]) == 0.0 for o in out))

    def test_randomisation_width(self):
        tr = fake_track()
        env = E.LapEnv(tr, NORM, 400, torch.device("cpu"), max_steps=10**9, kind="dynamic", rand=True)
        env.rand_k = 0.5
        env.reset()
        self.assertLessEqual(float((env.rgrip - 1).abs().max()), 0.5 * E.GRIP_RAND + 1e-6)
        self.assertLessEqual(int(env.rlag.max()), round(0.5 * E.LAG_MAX))

# ---------------------------------------------------------------- edges


def pb_varint(x: int) -> bytes:
    out = b""
    while True:
        b = x & 0x7F
        x >>= 7
        out += bytes([b | (0x80 if x else 0)])
        if not x:
            return out


def pb_f32(f: int, x: float) -> bytes:
    return pb_varint(f << 3 | 5) + struct.pack("<f", x)


def pb_msg(f: int, b: bytes) -> bytes:
    return pb_varint(f << 3 | 2) + pb_varint(len(b)) + b


def vec3(x, y, z):
    return pb_f32(1, x) + pb_f32(2, y) + pb_f32(3, z)


def make_kspkg(path: Path, files: dict[str, bytes]):
    """A content.kspkg: files, then a 32 MiB XORed table whose key is the file's last 8 bytes."""
    key = bytes(range(1, 9))
    body, entries = b"", []
    for name, data in files.items():
        entries.append((name, len(body), len(data)))
        body += data
    table = bytearray(0x200_0000)
    for i, (name, off, size) in enumerate(entries):
        e = bytearray(0x100)
        e[: len(name)] = name.encode()
        struct.pack_into("<HH", e, 0xE4, 0, len(name))
        struct.pack_into("<QQQ", e, 0xE8, 1234 + i, size, off)
        table[i * 0x100 : (i + 1) * 0x100] = e
    table[-8:] = bytes(8)
    k = np.frombuffer(key * (len(table) // 8), np.uint8)
    t = (np.frombuffer(bytes(table), np.uint8) ^ k).tobytes()
    t = t[:-8] + key  # the last 8 bytes are the key itself
    path.write_bytes(body + t)


class Edges(unittest.TestCase):
    def test_evo_edges_from_control_points(self):
        R0 = 150.0
        n = 600
        a = np.arange(n) / n * 2 * math.pi
        # Driven clockwise on screen in AC/EVO's world (x right, z down): the driver's left is outward.
        line = b"".join(pb_msg(1, pb_msg(1, vec3(R0 * math.cos(t), 10.0, R0 * math.sin(t))) + pb_f32(2, float(i)) + pb_varint(3 << 3) + pb_varint(i)) for i, t in enumerate(a))
        ideal = pb_msg(1, line + pb_varint(2 << 3 | 5) + struct.pack("<f", 942.0))
        cps = b""
        for i in range(0, n, 25):
            t = a[i]
            cps += pb_msg(1, pb_msg(1, vec3(R0 * math.cos(t), 10.0, R0 * math.sin(t))) + pb_msg(2, vec3(-math.sin(t), 0, math.cos(t)))
                          + pb_f32(3, 4.0) + pb_f32(5, 6.0) + pb_f32(7, 150.0))
        with tempfile.TemporaryDirectory() as d:
            pkg_path = Path(d) / "content.kspkg"
            make_kspkg(pkg_path, {"content\\tracks\\ring\\layouts\\layout_gp.ideal_line.aisplinedata": ideal,
                                  "content\\tracks\\ring\\layouts\\layout_gp.trackcontrolpoints": cps})
            with Ed.Package(pkg_path) as pkg:
                self.assertEqual(len(pkg.entries), 2)
                e = Ed.evo_edges(pkg, "ring", "gp")
        self.assertIsNotNone(e)
        self.assertFalse(e["approx"])
        c, L, Rr = (np.array(e[k]) for k in ("center", "left", "right"))
        rc, rl, rr = (np.hypot(*x.T) for x in (c, L, Rr))
        # Increasing angle with z down = clockwise on screen: left (field 3, 4 m) is outward.
        np.testing.assert_allclose(rl - rc, 4.0, atol=0.15)
        np.testing.assert_allclose(rc - rr, 6.0, atol=0.15)
        self.assertEqual(e["control_points"], n // 25)

    def test_missing_files(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "content.kspkg"
            make_kspkg(p, {"other.bin": b"x" * 10})
            with Ed.Package(p) as pkg:
                self.assertIsNone(Ed.evo_edges(pkg, "ring", "gp"))


class Fits(unittest.TestCase):
    def test_gears_from_telemetry(self):
        """Three gears, upshifts at 6500 rpm with a 0.15 s gap in the samples."""
        ratios = [5.0, 7.0, 9.0]
        rows, t, v, g = [], 0.0, 20.0, 0
        while v < 55:
            rpm = v / ratios[g] * 1000
            if rpm >= 6500 and g < 2:
                rows.append((t, v, g, rpm))
                t += 0.15
                g += 1
                continue
            rows.append((t, v, g, rpm))
            t += 0.01
            v += 0.03
        s = np.zeros((len(rows), len(Dt.FIELDS)))
        for i, (tt, vv, gg, rr) in enumerate(rows):
            s[i, Dt.COL["t_ms"]], s[i, Dt.COL["speed_kmh"]], s[i, Dt.COL["gear"]], s[i, Dt.COL["rpm"]] = tt * 1000, vv * 3.6, gg + 2, rr
        out = Y.fit_gears([dict(s=s)])
        np.testing.assert_allclose(out["ratios"], ratios, rtol=0.01)
        self.assertAlmostEqual(out["rpm_up"], 6500, delta=60)
        self.assertAlmostEqual(out["t_shift"], 0.15, delta=0.02)


if __name__ == "__main__":
    unittest.main()
