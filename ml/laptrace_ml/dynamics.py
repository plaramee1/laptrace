"""A dynamic car for the lap environment (#98, sim2): bicycle model with yaw
inertia, weight transfer, gears, and a steering response fitted to the driver's laps.

Phase 3's car (env.py, kind "point") is a point mass whose path curvature
follows the steering through a fitted map. This one has a body:

- states: speed along the body vx, sideways vy, yaw rate r, heading of the body
  against the line, plus the steering column (first-order lag tau_s), the gear
  and a shift timer;
- two axles (front a, rear b from the CG; wheelbase L): slip angles from vx,
  vy, r and the wheel angle delta = G * (steer - bias); lateral force per axle
  cap * sin(SHAPE * atan(B * alpha)) -- linear at small slip with cornering
  stiffness c * Fz, a peak at the axle's cap, and less past it (a sliding tyre);
- weight transfer: braking moves load to the front axle and acceleration to the
  rear (ax * h / L), and each axle's cap grows and shrinks with its load;
  lateral transfer (ay * h / track) costs grip through tyre load sensitivity
  (1 - KL * q^2); the rear axle has LIMIT_BALANCE more grip than its share,
  so at the limit the car pushes, as race cars are set up to (the front still
  gives the envelope's lat(v), and the car-level cap below holds); braking is split BRAKE_FRONT front, drive and engine braking
  go to the rear, and each axle's longitudinal force eats into its lateral
  grip through the envelope's own ellipse exponent -- so trail braking and
  power oversteer exist;
- the grip cap is still simlap's envelope: the axle caps are scaled so that
  in a steady corner with no braking the car holds exactly lat(v) (or
  the driver's floor, as before), and the whole car's (ay, ax) is finally clipped
  to the envelope's friction ellipse, all four forces scaled together. The
  dynamics decide how the car gets to the limit -- never past it;
- longitudinal: gas * accel(v) (the envelope's learnt acceleration at that
  speed: it already contains the engine and gearing) cut to zero for t_shift
  at each upshift; gears change at the driver's own upshift rpm (from his laps'
  gear/rpm), down as soon as the lower gear is under it; coasting
  c0 + c2 v^2 fitted to his laps with both pedals up, half of it engine
  braking through the rear tyres (ENGINE_BRAKE), half drag on the body.

What is fitted from the driver's telemetry (12 channels: no yaw angle, no slip):
the steering-to-yaw response -- G, bias, front and rear cornering stiffness,
yaw inertia and the column lag -- by replaying his steering from his own state
for 1.5 s with his own speed and matching where the car ends up (the same test
as phase 3's steering map, so the replay errors compare directly), plus the
gear ratios, shift rpm and shift time, and the coasting curve. What is assumed:
wheelbase, weight distribution, CG height and track width per car (GEOMETRY,
public figures), the tyre shape and load sensitivity.
"""

from __future__ import annotations

import json
import math
from dataclasses import asdict, dataclass, field
from pathlib import Path

import numpy as np
import torch

from . import data as D

G_ACC = 9.81
SHAPE = 1.4  # sin(SHAPE * atan(.)) : peak at B*alpha = 2.08, 81 % of it fully sliding
KL = 0.15  # tyre load sensitivity: axle grip x (1 - KL q^2), q = lateral load transfer / static load
BRAKE_FRONT = 0.62
ENGINE_BRAKE = 0.5  # share of the coasting deceleration that is engine braking at the rear tyres; the rest (aero, rolling) acts on the body
LONG_LOSS = 0.3  # a locked or spinning axle gives less than its peak, like a sliding tyre
LONG_FLOOR = 0.85
LIMIT_BALANCE = 0.08  # the rear axle has 8 % more grip than its share: the car pushes at the limit (the front still gives the envelope's lat)
CLIP_EXTRA = 1e-4  # the envelope clip scales a hair past the ellipse so drag cannot leave the car over it
VX_MIN = 3.0  # slip angles below this speed use this speed (the model is stiff when crawling)
SUBSTEPS = 4  # per 1/30 s step: 120 Hz
WINDOW_S = 1.5
# Cornering stiffness per unit axle load, 1/rad. The telemetry has no yaw angle, so
# stiffness trades off against the steering gain (softer tyres + more lock give the
# same path); left free, the fit picks tyres so soft the car slides 20 degrees at the
# limit. Kept to racing slicks' range (peak slip ~5-9 degrees).
C_MIN, C_MAX = 18.0, 45.0
# sim3: the lags the telemetry shows are modelled as lags -- a tyre relaxation length
# (slip angles build over SIGMA metres rolled, so the lag is sigma / v) and a dead time
# of whole 1/30 s steps between an input and the car -- and the yaw inertia is the
# physical one, Iz = m a b (KI = 1; a car's dynamic index is close to 1). sim2 let ki
# float, and the fit chose 2-3.4 with the softest tyres allowed: a car that lags like
# the driver's but slides 10 degrees before its peak and spins easily.
KI = 1.0
LOAD_EXP = 0.7  # sim3: a tyre's grip grows less than its load (Fz^0.7), so braking moves less grip forward than load
AXLE_MARGIN = 0.3  # sim3: each axle can give 30 % more than its share of a steady corner, so the car-level envelope binds first
LIMIT_BALANCE_SIM3 = 0.10
XRATIO_MIN = 0.9
BRAKE_MARGIN = 0.03  # sim3: the front brakes this much more than its share of the grip at full braking (fronts lock first)
C_MIN_SIM3 = 28.0  # sim3: tyres that peak at <= ~9 degrees of slip (sim2's floor of 18 peaked near 14 and spun the car)
DELAY_MAX = 2  # steps of 1/30 s (0-67 ms; the MX5 fits ask for 200 ms, which no driver here could handle -- see the sim3 report)
SIGMAS = (0.0, 0.5, 1.0, 2.0, 3.0, 4.5, 6.0)

# Public figures (wheelbase m, front weight share, CG height m, track width m).
GEOMETRY = {
    "ks_mazda_mx5_cup": dict(L=2.31, wf=0.52, h=0.45, tw=1.47),
    "ferrari_296_gt3": dict(L=2.66, wf=0.45, h=0.36, tw=1.66),
}
GEOMETRY_DEFAULT = dict(L=2.60, wf=0.50, h=0.45, tw=1.60)


@dataclass
class DynFit:
    car: str
    L: float
    wf: float
    h: float
    tw: float
    G: float = 0.0  # wheel angle per unit of the game's steer reading (signed: + steer = right)
    bias: float = 0.0
    cf: float = 15.0  # cornering stiffness per unit axle load, 1/rad
    cr: float = 15.0
    ki: float = 1.0  # yaw inertia per unit mass = ki * a * b (sim3: held at KI; sim2 fitted it as a stand-in for lags)
    tau_s: float = 0.05
    sigma: float = 0.0  # tyre relaxation length, m (slip angles lag by sigma / v); sim2 cars: 0
    delay: int = 0  # dead time, steps of 1/30 s, between the inputs and the car; sim2 cars: 0
    xr: float = 0.0  # floor of an axle's longitudinal / lateral grip (sim3: XRATIO_MIN; sim2 cars: 0 = the envelope's brake / lat)
    am: float = 0.0  # axle grip margin over the steady-corner share (sim3: AXLE_MARGIN; sim2 cars: 0) -- the car-level envelope binds first
    lx: float = 1.0  # axle grip ~ load^lx under longitudinal transfer (tyre load sensitivity; sim2 cars: 1, sim3: LOAD_EXP)
    gu: float = 0.0  # the wheel angle per steer falls with speed: G / (1 + gu v^2) (compliance and caster; sim2 cars: 0)
    ratios: list = field(default_factory=list)  # m/s per 1000 rpm, per gear, low to high
    rpm_up: float = 0.0
    rpm_max: float = 0.0
    t_shift: float = 0.1
    coast0: float = 1.0
    coast2: float = 0.0
    brake_front: float = BRAKE_FRONT
    shape: float = SHAPE
    kl: float = KL
    lb: float = LIMIT_BALANCE
    fit: dict = field(default_factory=dict)  # replay errors, point map vs this, train and held-out laps

    @property
    def a(self):
        return self.L * (1 - self.wf)

    @property
    def b(self):
        return self.L * self.wf

    def to_json(self):
        return asdict(self)

    @staticmethod
    def load(path: Path) -> "DynFit":
        return DynFit(**json.loads(Path(path).read_text()))


def geometry(car: str) -> dict:
    for k, g in GEOMETRY.items():
        if k in D.slug(car) or k.replace("ks_", "") in D.slug(car):
            return dict(g)
    return dict(GEOMETRY_DEFAULT)


# ---------------------------------------------------------------- the car, batched (torch)


def tyre(alpha, cap, slope, shape=SHAPE):
    """Lateral force per unit mass: slope at zero slip, peak `cap`, less past it."""
    B = slope / (shape * cap.clamp(min=1e-3))
    return cap * torch.sin(shape * torch.atan(B * alpha))


def wheel_angle(P: DynFit, steer, v):
    """Wheel angle for a steer reading at speed v."""
    return P.G * (steer - P.bias) / (1 + P.gu * v * v)


def kin_slips(P: DynFit, vx, vy, r, delta):
    """The slip angles the axles' motion asks for (front, rear), before any relaxation."""
    vxe = vx.clamp(min=VX_MIN)
    return delta - torch.atan2(vy + P.a * r, vxe), -torch.atan2(vy - P.b * r, vxe)


def relax(P: DynFit, slip, target, vx, h):
    """First-order lag of a slip angle toward `target` over the relaxation length."""
    if P.sigma <= 0:
        return target
    k = (vx.clamp(min=VX_MIN) * h / P.sigma).clamp(max=1.0)
    return slip + (target - slip) * k


def axle_forces(P: DynFit, vx, vy, r, delta, fx_f, fx_r, lat, xratio, ax_prev, ay_prev, p, gain_lat=None, slips=None):
    """Forces per unit mass at each axle (front lateral, rear lateral, front and rear
    longitudinal) for longitudinal demands fx_f, fx_r. `lat` = the car's lateral
    grip at this speed (envelope or the driver's floor), `xratio` = longitudinal grip
    over lateral (envelope brake / lat). `slips` = (front, rear) slip angles after
    relaxation (default: the kinematic ones). Returns also the longitudinal overshoot."""
    af, ar = slips if slips is not None else kin_slips(P, vx, vy, r, delta)
    fzf = (G_ACC * P.wf - ax_prev * P.h / P.L).clamp(min=0.15 * G_ACC)
    fzr = (G_ACC * (1 - P.wf) + ax_prev * P.h / P.L).clamp(min=0.15 * G_ACC)
    q = ay_prev.abs() * P.h / (P.tw * G_ACC)
    qref = lat * P.h / (P.tw * G_ACC)
    mu = lat / (G_ACC * (1 - P.kl * qref * qref))
    sens = (1 - P.kl * q * q).clamp(min=0.5)
    # Limit balance: the rear has lb more grip than the front, so the front lets go first;
    # scaled so the front (the axle that limits) still gives the envelope's lat(v) in a steady corner.
    if P.lx != 1.0:  # tyre load sensitivity: grip ~ load^lx about the static load
        f0, r0 = G_ACC * P.wf, G_ACC * (1 - P.wf)
        gzf, gzr = f0 * (fzf / f0).pow(P.lx), r0 * (fzr / r0).pow(P.lx)
    else:
        gzf, gzr = fzf, fzr
    cyf = mu * gzf * sens * (1 + P.am)
    cyr = mu * gzr * sens * (1 + P.am) * (1 + P.lb)
    cxf, cxr = cyf * xratio, cyr * xratio
    # Longitudinal: at most the axle's grip; asking for more (lock-up, wheelspin) gives a little less.
    exf = (fx_f.abs() / cxf - 1).clamp(min=0)
    exr = (fx_r.abs() / cxr - 1).clamp(min=0)
    fxf = fx_f.clamp(-cxf, cxf) * (1 - LONG_LOSS * exf).clamp(min=LONG_FLOOR)
    fxr = fx_r.clamp(-cxr, cxr) * (1 - LONG_LOSS * exr).clamp(min=LONG_FLOOR)
    # What the longitudinal force leaves for cornering (the envelope's ellipse exponent).
    avf = cyf * (1 - (fxf.abs() / cxf).clamp(max=1).pow(p)).clamp(min=1e-4).pow(1 / p)
    avr = cyr * (1 - (fxr.abs() / cxr).clamp(max=1).pow(p)).clamp(min=1e-4).pow(1 / p)
    fyf = tyre(af, avf, P.cf * fzf, P.shape)
    fyr = tyre(ar, avr, P.cr * fzr, P.shape)
    # Past the tyre's peak slip (B * alpha beyond tan(pi / 2 shape)), or an axle locked/spinning.
    peak = math.tan(math.pi / (2 * P.shape))
    past = ((af * P.cf * fzf / (P.shape * avf)).abs() > peak) | ((ar * P.cr * fzr / (P.shape * avr)).abs() > peak) | (exf + exr > 1e-4)
    return fyf, fyr, fxf, fxr, past


class DynState:
    """The dynamic car's extra state for N cars (LapEnv keeps s, n, v, psi = heading of travel)."""

    def __init__(self, n, dev, P: DynFit):
        z = lambda: torch.zeros(n, device=dev)
        self.vx, self.vy, self.r, self.psib, self.sw = z(), z(), z(), z(), z()
        self.gear, self.shift_t, self.ax_prev, self.ay_prev = z(), z(), z(), z()
        self.af, self.ar = z(), z()  # slip angles after relaxation
        self.R = torch.as_tensor(P.ratios or [1e9], dtype=torch.float32, device=dev)

    def gear_for(self, vx, rpm_up):
        """The driver's gear at this speed: the lowest one under his upshift rpm."""
        if len(self.R) <= 1 or rpm_up <= 0:
            return torch.zeros_like(vx)
        rpm = vx[:, None] / self.R[None, :] * 1000
        return (rpm > rpm_up * 0.97).sum(1).clamp(max=len(self.R) - 1).float()

    def reset(self, idx, s_curv, v, psi, steer, P: DynFit):
        """Start in a steady state: yaw rate from the line's curvature, the rear slip it needs."""
        r = v * s_curv
        ay = v * r
        fzr = G_ACC * (1 - P.wf)
        ar = (ay * P.a / P.L) / (P.cr * fzr)
        vy = (P.b * r - ar * v.clamp(min=VX_MIN)).clamp(-0.1 * v, 0.1 * v)
        self.vx[idx] = (v * v - vy * vy).clamp(min=0.25).sqrt()
        self.vy[idx], self.r[idx] = vy, r
        self.psib[idx] = psi - torch.atan2(vy, self.vx[idx])
        self.sw[idx] = steer
        self.gear[idx] = self.gear_for(self.vx[idx], P.rpm_up)
        self.shift_t[idx] = 0
        self.ax_prev[idx] = 0
        self.ay_prev[idx] = ay
        af, ar = kin_slips(P, self.vx[idx], vy, r, wheel_angle(P, steer, v))
        self.af[idx], self.ar[idx] = af, ar


def smooth_table(env, tab, v):
    """An envelope table (simlap's speed bins) without steps: linear from each bin's value at
    its centre to the lower of the two neighbours at its edges, so never above the table's
    own value (simlap's cap) -- the bins' steps made the grip drop 5 % in one substep mid-corner."""
    x = v.clamp(min=0) * 3.6 / env.bin
    n = len(tab)
    i = x.floor().long().clamp(max=n - 1)
    f = (x - x.floor()).clamp(0, 1)
    c = tab[i]
    lo = torch.minimum(tab[(i - 1).clamp(min=0)], c)
    hi = torch.minimum(tab[(i + 1).clamp(max=n - 1)], c)
    return torch.where(f < 0.5, lo + (c - lo) * (f / 0.5), c + (hi - c) * ((f - 0.5) / 0.5))


def substep(env, P: DynFit, ds: DynState, steer, gas, brake, h, rand):
    """One substep of the dynamic car inside env.LapEnv (state in env.s, env.n_, env.psi, env.v and ds).
    Returns (ay, ax, lat, long limit, lat_env, over, use) like the point model logs them."""
    p = env.p_exp
    grip, gain = rand["grip"], rand["gain"]
    # Steering column lag, then the wheel angle.
    ds.sw = ds.sw + (steer - ds.sw) * (min(h / P.tau_s, 1.0) if P.tau_s > 0 else 1.0)
    v = torch.sqrt(ds.vx * ds.vx + ds.vy * ds.vy).clamp(min=0.5)
    delta = wheel_angle(P, ds.sw, v) * gain
    lat_env = smooth_table(env, env.lat, v).clamp(min=0.1)
    fi = torch.round(torch.remainder(env.s, env.L)).long() % len(env.floor_ay)
    lat = torch.maximum(lat_env, torch.where(v <= env.floor_v[fi] * env.floor_k, env.floor_ay[fi], torch.zeros_like(v))) * grip
    A = torch.where(v >= env.vmax, torch.zeros_like(v), smooth_table(env, env.acc, v))
    B = smooth_table(env, env.brk, v).clamp(min=0.1) * grip
    # Gears: up at the driver's rpm with a torque cut, down as soon as the lower gear fits.
    if len(ds.R) > 1 and P.rpm_up > 0:
        g = ds.gear.long()
        rpm = ds.vx / ds.R[g] * 1000
        up = (rpm >= P.rpm_up) & (g < len(ds.R) - 1)
        want = ds.gear_for(ds.vx, P.rpm_up)
        ds.gear = torch.where(up, ds.gear + 1, torch.minimum(ds.gear, want))
        ds.shift_t = torch.where(up, torch.full_like(ds.shift_t, P.t_shift), (ds.shift_t - h).clamp(min=0))
    # Coasting = drag on the body plus engine braking at the rear tyres; full gas nets accel(v).
    coast = P.coast0 + P.coast2 * v * v
    body = coast * (1 - ENGINE_BRAKE)
    drive = torch.where(ds.shift_t > 0, torch.zeros_like(A), A + body)
    fx_f = -brake * B * P.brake_front
    fx_r = gas * drive - brake * B * (1 - P.brake_front) - (1 - gas) * coast * ENGINE_BRAKE
    fx_r = torch.minimum(fx_r, A + body)
    # Each axle's longitudinal grip relative to its lateral grip. sim2 used the envelope's
    # brake(v) / lat(v), but brake(v) is thin where the driver seldom brakes (2-3 m/s^2 below
    # 110 km/h at Lime Rock), which capped the rear's traction under full gas there; a tyre
    # gives about as much grip forward as sideways (XRATIO_MIN). The car-level cap below still
    # holds the whole car's braking to brake(v).
    xratio = B / lat if P.xr <= 0 else torch.clamp(B / lat, min=P.xr)
    af, ar = kin_slips(P, ds.vx, ds.vy, ds.r, delta)
    ds.af, ds.ar = relax(P, ds.af, af, ds.vx, h), relax(P, ds.ar, ar, ds.vx, h)
    fyf, fyr, fxf, fxr, past = axle_forces(P, ds.vx, ds.vy, ds.r, delta, fx_f, fx_r, lat, xratio, ds.ax_prev, ds.ay_prev, p, slips=(ds.af, ds.ar))
    cd, sd = torch.cos(delta), torch.sin(delta)
    # The envelope is the cap for the whole car: (ay/lat)^p + (ax/long)^p <= 1, drag
    # included (the envelope's braking was measured with it). The tyre forces are scaled
    # together (moments stay consistent); the drag is not scaled, so one pass leaves a
    # little over -- sim2's two passes left up to 0.1 % (test_never_past_the_envelope
    # failed since #201). Six passes, each a little past the ellipse's scale (CLIP_EXTRA),
    # end inside it.
    d = None
    for _ in range(6):
        ay = fyf * cd + fyr + fxf * sd
        ax = fxf * cd + fxr - fyf * sd - body
        limx = torch.where(ax >= 0, A.clamp(min=1e-3), B)
        dd = (ay.abs() / lat).pow(p) + (ax.abs() / limx).pow(p)
        d = dd if d is None else d
        f = torch.where(dd > 1, dd.pow(-1.0 / p) * (1 - CLIP_EXTRA), torch.ones_like(dd))
        fyf, fyr, fxf, fxr = fyf * f, fyr * f, fxf * f, fxr * f
    ay = fyf * cd + fyr + fxf * sd
    ax = fxf * cd + fxr - fyf * sd - body
    limx = torch.where(ax >= 0, A.clamp(min=1e-3), B)
    use = (ay.abs() / lat).pow(p) + (ax.abs() / limx).pow(p)
    # Asking for more than the grip: a tyre past its peak slip, an axle locked or spinning, or the car past the envelope.
    over = ((d > 1 + 1e-4) | past).float()
    # Body.
    Izm = P.ki * P.a * P.b
    dr = (P.a * (fyf * cd + fxf * sd) - P.b * fyr) / Izm
    slope = env.slope_acc() if getattr(env, "grade", None) is not None else 0.0  # grade.py
    dvx = ax - slope + ds.vy * ds.r
    dvy = ay - ds.vx * ds.r
    kr = env.curv_at(env.s)
    sdot = (ds.vx * torch.cos(ds.psib) - ds.vy * torch.sin(ds.psib)) / (1 - env.n_ * kr).clamp(min=0.2)
    env.n_ = env.n_ + (ds.vx * torch.sin(ds.psib) + ds.vy * torch.cos(ds.psib)) * h
    ds.psib = ds.psib + (ds.r - kr * sdot) * h
    env.s = env.s + sdot * h
    ds.r = ds.r + dr * h
    ds.vx = (ds.vx + dvx * h).clamp(min=0.5)
    ds.vy = ds.vy + dvy * h
    # Crawling: no sideways slide.
    slow = ds.vx < VX_MIN
    ds.vy = torch.where(slow, ds.vy * 0.5, ds.vy)
    ds.ax_prev, ds.ay_prev = ax, ay
    env.v = torch.sqrt(ds.vx * ds.vx + ds.vy * ds.vy)
    env.psi = ds.psib + torch.atan2(ds.vy, ds.vx)
    return ay, ax, lat, torch.where(ax >= 0, A, B), lat_env * grip, over, use


def slip_angle(ds: DynState):
    return torch.atan2(ds.vy, ds.vx.clamp(min=0.5))


# ---------------------------------------------------------------- fitting


def windows(laps: list[dict], env, path_curv) -> dict:
    """1.5 s stretches of laps: start state, his steer, speed, longitudinal
    acceleration and the most lateral acceleration in the stretch, end offset."""
    W = int(WINDOW_S * D.RATE_HZ)
    out = {k: [] for k in ("s0", "n0", "p0", "k0", "steer", "v", "ax", "aymax", "off")}
    for l in laps:
        st, tg, stn = l["state"], l["target"], l["station"]
        kap = path_curv(l["x"], l["z"])
        v = st[:, 0]
        ax = np.gradient(_sm(v, 3)) * D.RATE_HZ
        for a in range(30, len(st) - W - 30, 10):
            if v[a] < 10:
                continue
            out["s0"].append(stn[a]), out["n0"].append(st[a, 1]), out["p0"].append(st[a, 2]), out["k0"].append(kap[a])
            out["steer"].append(tg[a - DELAY_MAX : a + W, 0]), out["v"].append(v[a : a + W]), out["ax"].append(ax[a : a + W])
            out["aymax"].append(float(np.max(np.abs(kap[a : a + W]) * v[a : a + W] ** 2)))
            out["off"].append(st[a + W, 1])
    return {k: np.array(x) for k, x in out.items()}


def _sm(v, h):
    k = np.ones(2 * h + 1) / (2 * h + 1)
    return np.convolve(np.pad(v, h, mode="edge"), k, mode="valid")


class Replayer:
    """Replays the windows through the bicycle (torch, CPU) for one parameter set."""

    def __init__(self, win: dict, curv_at, lat_at, dev="cpu"):
        T = lambda a: torch.as_tensor(a, dtype=torch.float32, device=dev)
        self.w = {k: T(v) for k, v in win.items()}
        self.curv_at = curv_at
        self.lat0 = T(np.maximum(lat_at(win["v"]), 1.05 * win["aymax"][:, None]))  # the driver's own grip, when above the envelope
        self.dev = dev

    def end_offset(self, P: DynFit, p=2.0):
        w = self.w
        n_ = len(w["s0"])
        s, n, psi = w["s0"].clone(), w["n0"].clone(), w["p0"].clone()
        v0 = w["v"][:, 0]
        ds = DynState(n_, self.dev, P)
        idx = torch.arange(n_)
        # The car answers the steer of `delay` steps ago (the windows carry DELAY_MAX samples before their start).
        steer = w["steer"][:, DELAY_MAX - int(P.delay) :]
        ds.reset(idx, w["k0"], v0, psi, steer[:, 0], P)
        # The driver's actual path curvature at the start sets the yaw rate (not the line's).
        h = 1.0 / D.RATE_HZ / SUBSTEPS
        zero = torch.zeros(n_)
        for j in range(w["v"].shape[1]):
            vj, axj, lat = w["v"][:, j], w["ax"][:, j], self.lat0[:, j]
            for _ in range(SUBSTEPS):
                ds.sw = ds.sw + (steer[:, j] - ds.sw) * (min(h / P.tau_s, 1.0) if P.tau_s > 0 else 1.0)
                delta = wheel_angle(P, ds.sw, vj)
                ds.vx = (vj * vj - ds.vy * ds.vy).clamp(min=0.25).sqrt()
                af, ar = kin_slips(P, ds.vx, ds.vy, ds.r, delta)
                ds.af, ds.ar = relax(P, ds.af, af, ds.vx, h), relax(P, ds.ar, ar, ds.vx, h)
                fyf, fyr, *_ = axle_forces(P, ds.vx, ds.vy, ds.r, delta, zero, zero, lat, torch.ones_like(lat), axj, ds.ay_prev, p, slips=(ds.af, ds.ar))
                cd = torch.cos(delta)
                ay = fyf * cd + fyr
                dr = (P.a * fyf * cd - P.b * fyr) / (P.ki * P.a * P.b)
                kr = self.curv_at(s)
                sdot = (ds.vx * torch.cos(ds.psib) - ds.vy * torch.sin(ds.psib)) / (1 - n * kr).clamp(min=0.2)
                n = n + (ds.vx * torch.sin(ds.psib) + ds.vy * torch.cos(ds.psib)) * h
                ds.psib = ds.psib + (ds.r - kr * sdot) * h
                s = s + sdot * h
                ds.r = ds.r + dr * h
                ds.vy = ds.vy + (ay - ds.vx * ds.r) * h
                ds.ay_prev = ay
        return n

    def err(self, P: DynFit) -> float:
        e = (self.end_offset(P) - self.w["off"]).abs()
        e = torch.nan_to_num(e, nan=50.0).clamp(max=50.0)
        return float(e.mean())


def fit_steering(P: DynFit, rep: Replayer, g0: float, log=print, free_ki: bool = False) -> DynFit:
    """Grid then coordinate refinement over (G, cf, cr, sigma, delay, tau_s, bias), minimising
    the replay error, with the yaw inertia held at KI (sim3). `free_ki` also searches ki,
    as sim2 did (kept for comparison)."""
    best = None
    cmin = C_MIN if free_ki else C_MIN_SIM3

    def tryp(**kw):
        nonlocal best
        Q = DynFit(**{**asdict(P), **kw})
        e = rep.err(Q)
        if best is None or e < best[0]:
            best = (e, Q)
        return e

    for m in (0.7, 1.0, 1.3, 1.6, 2.0, 2.5):
        for cf in ((18.0, 24.0, 32.0, 42.0) if free_ki else (28.0, 32.0, 37.0, 42.0)):
            for rr in (0.8, 1.0, 1.25, 1.6):
                tryp(G=g0 * m, cf=cf, cr=max(cf * rr, cmin), ki=KI, tau_s=0.0, sigma=1.0, delay=1, bias=0.0)
    log(f"    grid best {best[0]:.3f} m: G {best[1].G:.4f} cf {best[1].cf:.1f} cr {best[1].cr:.1f}")
    for _ in range(3):
        for x in best[1].G * np.linspace(0.85, 1.15, 7):
            tryp(**{**asdict(best[1]), "G": float(x)})
        for x in best[1].cf * np.array([0.7, 0.85, 1.15, 1.3]):
            tryp(**{**asdict(best[1]), "cf": float(np.clip(x, cmin, C_MAX))})
        for x in best[1].cr * np.array([0.7, 0.85, 1.15, 1.3]):
            tryp(**{**asdict(best[1]), "cr": float(np.clip(x, cmin, C_MAX * 1.6))})
        for x in SIGMAS:
            tryp(**{**asdict(best[1]), "sigma": float(x)})
        for x in range(DELAY_MAX + 1):
            tryp(**{**asdict(best[1]), "delay": int(x)})
        for x in (0.0, 0.03, 0.06, 0.1, 0.15, 0.2):
            tryp(**{**asdict(best[1]), "tau_s": float(x)})
        if free_ki:
            for x in (0.6, 0.8, 1.0, 1.2, 1.5, 2.0, 2.6, 3.4, 4.5):
                tryp(**{**asdict(best[1]), "ki": float(x)})
        span = 0.02 * abs(1 / max(abs(best[1].G), 1e-3))
        for x in np.linspace(-1, 1, 9) * span:
            tryp(**{**asdict(best[1]), "bias": float(x)})
        Q = best[1]
        log(f"    refine {best[0]:.3f} m: G {Q.G:.4f} cf {Q.cf:.1f} cr {Q.cr:.1f} ki {Q.ki} sigma {Q.sigma} m delay {Q.delay} tau {Q.tau_s} bias {Q.bias:.4f}")
    return best[1]


def fit_gears(laps_raw: list[dict]) -> dict:
    """Gear ratios (speed per 1000 rpm), the driver's upshift rpm and the shift time, from gear/rpm."""
    S = [l["s"] for l in laps_raw]
    allv = np.concatenate([s[:, D.COL["speed_kmh"]] / 3.6 for s in S])
    allr = np.concatenate([s[:, D.COL["rpm"]] for s in S])
    allg = np.concatenate([np.round(s[:, D.COL["gear"]]) for s in S])
    ok = (allr > 2000) & (allv > 5)
    ratios = []
    for g in np.unique(allg[ok]):
        m = ok & (allg == g)
        if m.sum() < 0.02 * ok.sum():
            continue
        q = allv[m] / allr[m] * 1000
        p10, p50, p90 = np.percentile(q, [10, 50, 90])
        if p90 / p10 < 1.12:
            ratios.append(float(p50))
    ratios = sorted(ratios)
    out = dict(ratios=ratios, rpm_up=0.0, rpm_max=float(np.percentile(allr[ok], 99.5)) if ok.any() else 0.0, t_shift=0.1, upshifts=0)
    if len(ratios) < 2:
        return out
    R = np.array(ratios)
    ups, cuts = [], []
    for s in S:
        t = s[:, D.COL["t_ms"]] / 1000
        v, rpm = s[:, D.COL["speed_kmh"]] / 3.6, s[:, D.COL["rpm"]]
        q = np.where(rpm > 1500, v / np.maximum(rpm, 1) * 1000, 1e9)
        k = np.full(len(q), -1)
        near = np.abs(q[:, None] / R[None, :] - 1)
        good = near.min(axis=1) < 0.04
        k[good] = near[good].argmin(axis=1)
        idx = np.nonzero(k >= 0)[0]
        for i0, i1 in zip(idx[:-1], idx[1:]):
            if k[i1] == k[i0] + 1 and t[i1] > t[i0] and t[i1] - t[i0] < 0.5:
                ups.append(rpm[i0])
                cuts.append(t[i1] - t[i0])
    if ups:
        out.update(rpm_up=float(np.median(ups)), t_shift=float(np.clip(np.median(cuts), 0.03, 0.3)), upshifts=len(ups))
    return out


def fit_coast(laps: list[dict]) -> tuple[float, float]:
    V, A = [], []
    for l in laps:
        st, tg = l["state"], l["target"]
        v = st[:, 0]
        a = np.gradient(_sm(v, 3)) * D.RATE_HZ
        m = (tg[:, 1] < 0.05) & (tg[:, 2] < 0.05) & (v > 15)
        V.append(v[m]), A.append(-a[m])
    V, A = np.concatenate(V), np.concatenate(A)
    if len(V) < 50:
        return 2.0, 0.0
    X = np.stack([np.ones_like(V), V * V], axis=1)
    c, *_ = np.linalg.lstsq(X, A, rcond=None)
    return float(max(c[0], 0.3)), float(max(c[1], 0.0))


def fit(track, laps_raw: list[dict], log=print, free_ki: bool = False) -> DynFit:
    """The dynamic car of one combo from its dataset Track and the raw DB laps."""
    from . import env as E

    P, rep_tr, rep_te, g0, point_train, win_tr, win_te, test_k = prepare(track, laps_raw, log)
    if not free_ki:
        P = sim3_setup(P, track.env)
    P = fit_steering(P, rep_tr, g0, log, free_ki=free_ki)
    pw = lambda win: tuple(win[k][:, DELAY_MAX:] if k == "steer" else win[k] for k in ("s0", "n0", "p0", "steer", "v", "off"))
    return _fit_rest(track, P, rep_tr, rep_te, g0, point_train, win_tr, win_te, test_k, log, pw)


def prepare(track, laps_raw: list[dict], log=print):
    """The fit's fixed parts (geometry, gears, coasting) and the replay windows, train and held out."""
    from . import env as E
    from .train import split

    info = track.info
    P = DynFit(car=info["car"], **geometry(info["car"]))
    P.__dict__.update(fit_gears(laps_raw))
    P.__dict__.pop("upshifts", None)
    valid = [l for l in track.laps.values() if l["meta"]["valid"]]
    P.coast0, P.coast2 = fit_coast(valid)
    sp = split([l["meta"] for l in track.laps.values()])
    test_k = set(sp["test"])
    if not any(l["meta"]["k"] in test_k for l in valid):
        # The split's test laps are all invalid: hold out every fifth valid lap instead.
        test_k = {l["meta"]["k"] for i, l in enumerate(valid) if i % 5 == 2}
    train = [l for l in valid if l["meta"]["k"] not in test_k]
    test = [l for l in valid if l["meta"]["k"] in test_k]
    point_train = E.fit_car(train, track.curv_at, track.length)
    lat_at = lambda v: np.asarray(track.env.lat_at(np.asarray(v, np.float32)), float)
    win_tr = windows(train, None, E.path_curvature)
    rng = np.random.default_rng(0)
    if len(win_tr["s0"]) > 3000:
        pick = rng.choice(len(win_tr["s0"]), 3000, replace=False)
        win_tr = {k: v[pick] for k, v in win_tr.items()}
    win_te = windows(test, None, E.path_curvature)
    curv_t = torch.as_tensor(track.curv, dtype=torch.float32)

    def curv_at(s):
        x = torch.remainder(s, track.length)
        i0 = x.floor().long() % len(curv_t)
        w = x - x.floor()
        return curv_t[i0] * (1 - w) + curv_t[(i0 + 1) % len(curv_t)] * w

    rep_tr, rep_te = Replayer(win_tr, curv_at, lat_at), Replayer(win_te, curv_at, lat_at)
    g0 = point_train.gain * P.L  # kinematic: curvature = delta / L
    log(f"  {track.combo}: {len(win_tr['s0'])} train / {len(win_te['s0'])} held-out windows; gears {P.ratios} up {P.rpm_up:.0f} rpm, shift {P.t_shift:.2f} s; coast {P.coast0:.2f} + {P.coast2:.5f} v^2")
    return P, rep_tr, rep_te, g0, point_train, win_tr, win_te, test_k


def _fit_rest(track, P, rep_tr, rep_te, g0, point_train, win_tr, win_te, test_k, log, pw):
    from . import env as E

    pt = lambda win, f: float(np.mean(np.abs(E._replay(pw(win), track.curv_at, f.gain, f.u, f.tau, f.bias) - win["off"])))
    naive = lambda win: float(np.mean(np.abs(E._replay(pw(win), track.curv_at, 0.0, 0.0, 1e9, 0.0) - win["off"])))
    P.fit = dict(
        windows_train=int(len(win_tr["s0"])), windows_test=int(len(win_te["s0"])), test_laps=sorted(int(k) for k in test_k),
        bicycle_train_m=rep_tr.err(P), bicycle_test_m=rep_te.err(P),
        point_train_m=pt(win_tr, point_train), point_test_m=pt(win_te, point_train),
        ignored_train_m=naive(win_tr), ignored_test_m=naive(win_te),
        point_fit=dict(gain=point_train.gain, u=point_train.u, tau=point_train.tau, bias=point_train.bias),
        understeer_gradient_deg_per_g=understeer_gradient(P),
    )
    log(f"  {track.combo}: replay error held-out: bicycle {P.fit['bicycle_test_m']:.2f} m, point map {P.fit['point_test_m']:.2f} m, steering ignored {P.fit['ignored_test_m']:.2f} m")
    return P


def brake_balance(P: DynFit, B: float) -> float:
    """The front brake share at which, braking at B in a straight line, the front tyres reach
    their limit a little before the rear (BRAKE_MARGIN): front grip over total, with load transfer
    and the car's load sensitivity. sim2's fixed 62 % locked the rear first in every car."""
    f0, r0 = G_ACC * P.wf, G_ACC * (1 - P.wf)
    fz = f0 + B * P.h / P.L
    rz = max(r0 - B * P.h / P.L, 0.15 * G_ACC)
    gf = f0 * (fz / f0) ** P.lx * (1 + P.am)
    gr = r0 * (rz / r0) ** P.lx * (1 + P.am) * (1 + P.lb)
    return float(min(gf / (gf + gr) + BRAKE_MARGIN, 0.85))


def sim3_setup(P: DynFit, env) -> DynFit:
    """sim3's assumed (not fitted) parts of the car, on top of the fitted ones."""
    P.ki, P.am, P.lx, P.lb, P.xr = KI, AXLE_MARGIN, LOAD_EXP, LIMIT_BALANCE_SIM3, XRATIO_MIN
    P.brake_front = brake_balance(P, float(np.max(env.brake)))
    return P


def understeer_gradient(P: DynFit) -> float:
    """K (degrees of wheel per g of lateral acceleration) of the linear bicycle: > 0 understeer.
    With stiffness per unit axle load each axle's slip is ay / (c g), so K = 1/cf - 1/cr rad/g."""
    return float(math.degrees(1 / P.cf - 1 / P.cr))


def steer_for(P: DynFit, kappa, v):
    """The steady-state steer reading for path curvature kappa at speed v (linear bicycle)."""
    return (P.L * kappa + (1 / P.cf - 1 / P.cr) * v * v * kappa / G_ACC) * (1 + P.gu * v * v) / P.G + P.bias


def main():
    import argparse
    import sqlite3

    from . import simlap
    from .env import Track

    ap = argparse.ArgumentParser(description="Fit the dynamic car per combo: <data>/<combo>.dyn.json")
    ap.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db")
    ap.add_argument("--data", type=Path, required=True)
    ap.add_argument("--combo", action="append")
    ap.add_argument("--sim2", action="store_true", help="sim2's car: yaw inertia free, soft tyres allowed, no sim3 setup")
    a = ap.parse_args()
    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    for combo in a.combo or json.loads((a.data / "manifest.json").read_text()):
        info = json.loads((a.data / f"{combo}.json").read_text())
        ep = a.data / f"{combo}.edges.json"
        edges = json.loads(ep.read_text()) if ep.exists() else None
        res = simlap.compute(conn, info["game"], info["track"], info["layout"], info["car"], edges["center"] if edges and not edges.get("approx") else None)
        track = Track(a.data, combo, res.env, dyn=None)
        raw = D.load_laps(conn, info["game"], info["track"], info["layout"], info["car"])
        P = fit(track, raw, free_ki=a.sim2)
        (a.data / f"{combo}.dyn.json").write_text(json.dumps(P.to_json(), indent=1))
        (a.data / f"{combo}.envelope.json").write_text(json.dumps(res.env.to_json()))


if __name__ == "__main__":
    main()
