"""The RL driver's start in Assetto Corsa (#281): a Hotlap session on track.

The AC demo starts the car with a Hotlap session (crates/server/src/acrl.rs
writes race.ini; SPAWN_SET=HOTLAP_START). AC puts the car on the track at the
track's AC_HOTLAP_START_0, standing, facing along the track: at Lime Rock
(rt_lime_rock_park, both layouts) that spot is 0.9-1.3 m from fast_lane.ai,
heading within 11 degrees of it, ~710 m before the line (read from
actiming.kn5 on the game PC, 2026-12-03).

The policy only learnt to drive a moving car on its racing line (drive.py's
start_check: 40 km/h or more, within 3 m). So from the standing spot a
**launch** gets it there, the way pitout.py does from the pit box: a path from
where the car stands, joined onto the racing line (pitout.merge_onto), then
along it, with a gentle speed ramp capped by the line's curvature, followed by
pitout.Follower. Once the car is on the line at 40 km/h it is blended into the
policy (pitout's hand-over, unchanged). Phases: 'launch' -> 'handover' -> 'rl'.

`for_drive` is drive.py's hook: with `--pit-start` on an AC combo it returns
an AcStart that uses the pit exit (pitout.py) when the car is in the pits and
a pit-exit path exists, and the launch when the car stands on the track.
Every other combo keeps the plain PitOut (or none).

AC-only start checks for the launch (the issue's item 4): all four wheels on
the track (AC's `numberOfTyresOut` = 0, the `tyres_out` of the live snapshot)
and the car between fast_lane.ai's edges (the policy's line widths, from
`<combo>.edges.json`, which data.py builds from the server's
/api/track-edges, i.e. fast_lane.ai). Off track while driving is drive.py's
frame_check as before (0.75 m past an edge, or four wheels out).
"""

from __future__ import annotations

import math

import numpy as np

from . import pitout as P

AC_PREFIX = "ac-"
LAUNCH_PHASE = "launch"
START_LINE_M = 3.0  # drive.MAX_START_OFFSET_M: standing at most this far from the racing line
JOIN_M = 30.0  # the launch joins the racing line this far on
AFTER_M = 400.0  # then follows it this far (time to reach 40 km/h before a slow corner)
LAUNCH_TARGET_KMH = 70.0  # the launch's top speed; the hand-over is at 40 km/h
LAT_ACCEL = 4.0  # m/s^2: the launch's speed through the line's corners (well under the car's grip)
MAX_TYRES_OUT = 0  # to start the launch
LAUNCH_TYRES_OUT = 3  # stops the launch (the policy's own check is four)


def is_ac(combo: str | None) -> bool:
    return bool(combo) and combo.startswith(AC_PREFIX)


def line_poly(line) -> P.Polyline:
    """drive.Line (closed, 1 m apart) as a pitout Polyline."""
    return P.Polyline(np.asarray(line.p, float), closed=True)


def corner_speed_kmh(p: np.ndarray, lat_accel: float = LAT_ACCEL) -> np.ndarray:
    """The speed (km/h) at which each metre of an open path is taken at `lat_accel`."""
    k = np.abs(P.smooth(P.signed_curv(p), 5))
    return np.sqrt(lat_accel / np.maximum(k, 1e-6)) * 3.6


def launch_path(combo: str, line: P.Polyline, x: float, z: float, v_kmh: float = 0.0, steer_per_curv: float = P.DEFAULT_STEER_PER_CURV) -> P.PitPath:
    """From the car at (x, z), standing (or slow) on the track, onto the racing line
    JOIN_M further on and AFTER_M along it, with its speed profile."""
    _, st, _, _ = line.project((x, z))
    t = line.tangent_at(st)
    car = np.array([x, z], float)
    stub = np.array([car, car + 2.0 * t])  # the car faces along the track (AC's spawn points do)
    pts, _, _ = P.merge_onto(stub, np.array([v_kmh, v_kmh]), line, length=JOIN_M)
    more = np.array([line.at(st + JOIN_M + P.LINE_AFTER_M + k) for k in np.arange(1.0, AFTER_M + 1.0)])
    p = P.resample_open(np.vstack([stub, pts, more]))[0]
    d = P.arclen(p)
    v0 = max(v_kmh, 0.0) / 3.6
    ramp = np.sqrt(v0 * v0 + 2 * P.MERGE_ACCEL * 2 * d) * 3.6  # 3 m/s^2: a calm launch on an empty track
    v = np.minimum(np.minimum(ramp, LAUNCH_TARGET_KMH), corner_speed_kmh(p))
    # Braking for a corner ahead at 3 m/s^2: from the end back.
    for i in range(len(v) - 2, -1, -1):
        v[i] = min(v[i], math.sqrt((v[i + 1] / 3.6) ** 2 + 2 * 3.0 * (d[i + 1] - d[i])) * 3.6)
    v = np.maximum(v, 12.0)
    src = np.where(d < JOIN_M + 2.0, 1, 2)  # 1 = joining the line, 2 = the line
    h = P.handover_station(p, line)
    return P.PitPath(combo=combo, p=p, v=v, src=src, count=np.zeros(len(p), int), spread=np.zeros(len(p)), handover_from=h,
                     steer_per_curv=steer_per_curv, pit_limit_kmh=999.0, meta=dict(merge="launch"))


def start_check_ac(f, line: P.Polyline, widths=None) -> str | None:
    """Why the car may not launch from where it stands, or None.
    `widths(station) -> (left, right)`: the track's edges around the racing line."""
    if f.age_ms is not None and f.age_ms > 200:
        return f"telemetry stale ({f.age_ms:.0f} ms old)"
    if f.status != 2:
        return {1: "the game is in a replay", 3: "the game is paused"}.get(f.status, "the game is not live")
    if f.in_pit:
        return "the car is in the pits: start a Hotlap session (the demo does), or use a pit-exit path"
    if f.tyres_out > MAX_TYRES_OUT:
        return f"{f.tyres_out} wheel{'s' if f.tyres_out > 1 else ''} off the track: all four on the track first"
    _, st, lat, dist = line.project((f.x, f.z))
    if widths is not None:
        wl, wr = widths(st)
        if lat > wl or lat < -wr:
            return f"the car is past the track's {'left' if lat > 0 else 'right'} edge (fast_lane.ai)"
    if dist > START_LINE_M:
        return f"the car is {dist:.1f} m from the racing line (at most {START_LINE_M:.0f} m to launch)"
    if f.speed_kmh >= P.MERGE_KMH:
        return f"the car is at {f.speed_kmh:.0f} km/h: on the line at {P.MERGE_KMH:.0f} km/h the policy takes over directly"
    return None


class LineStart(P.PitOut):
    """A launch from standing on the track onto the racing line: PitOut with a
    path made from where the car stands, phases 'launch' -> 'handover' -> 'rl'."""

    def __init__(self, combo: str, line: P.Polyline, widths=None, car_fit: dict | None = None, steer_per_curv: float | None = None, log=print):
        self.combo, self.line, self.widths = combo, line, widths
        spc, u = P.steer_from_fit(car_fit)
        self._spc = steer_per_curv or spc or P.DEFAULT_STEER_PER_CURV
        self._u = u
        self._fit = car_fit
        # A placeholder path (rebuilt from the car's spot at each start check).
        p0 = np.array([line.at(0.0), line.at(1.0), line.at(2.0)])
        super().__init__(launch_path(combo, line, *p0[0]), steer_per_curv=self._spc, log=log, car_fit=car_fit)
        self.steer_source = "the RL model's car fit" if spc and not steer_per_curv else "the default"

    def _rebuild(self, f):
        self.path = launch_path(self.combo, self.line, f.x, f.z, f.speed_kmh, self._spc)
        self.fo = P.Follower(self.path, None, self._spc, self._u)

    def where(self, f):
        """Against the racing line (drive.Session: within 10 m, the launch's reason is the one shown)."""
        return self.line.project((f.x, f.z))

    def start_check(self, f, watch=None) -> str | None:
        bad = start_check_ac(f, self.line, self.widths)
        if bad:
            return bad
        self._rebuild(f)
        yaw = math.atan2(f.vz, f.vx) if math.hypot(getattr(f, "vx", 0.0), getattr(f, "vz", 0.0)) > 1.5 else P.heading(self.path.poly.t[0])
        ahead = P.car_ahead(f, yaw)
        if ahead is not None:
            return f"a car {ahead:.0f} m ahead"
        touching = getattr(watch, "touching", None) if watch is not None else None
        hand = touching() if touching else None
        if hand:
            return f"hands off the wheel and pedals ({hand})"
        return None

    def begin(self, f, now: float):
        self.fo.reset(steer=f.steer, v_kmh=f.speed_kmh)
        self.phase = LAUNCH_PHASE
        self.events.append((LAUNCH_PHASE, now))
        self.log(f"launch: onto the racing line ({self.path.length:.0f} m, hand-over from {self.path.handover_from:.0f} m at {P.MERGE_KMH:.0f} km/h)")

    @property
    def active(self) -> bool:
        return self.phase in (LAUNCH_PHASE, "handover")

    def step(self, f, prev, o, policy, now: float, frame_check=None):
        # pitout.PitOut.step knows the phase as 'pit exit'; the same follower and hand-over.
        launching = self.phase == LAUNCH_PHASE
        if launching:
            self.phase = "pit exit"
        out, parts, bad = super().step(f, prev, o, policy, now, frame_check)
        if self.phase == "pit exit":
            self.phase = LAUNCH_PHASE
        if bad and bad.startswith("pit exit:"):
            bad = "launch:" + bad[len("pit exit:"):]
        if launching and not bad and f.tyres_out >= LAUNCH_TYRES_OUT:
            bad = f"launch: {f.tyres_out} wheels off the track"
        return out, parts, bad


class AcStart:
    """--pit-start on an AC combo: the pit exit when the car is in the pits and
    a pit-exit path exists, the launch when it stands on the track."""

    def __init__(self, line_start: LineStart, pit: P.PitOut | None = None):
        self.line_start = line_start
        self.pit = pit
        self.cur: P.PitOut = line_start

    def _pick(self, f) -> P.PitOut:
        return self.pit if (self.pit is not None and (f.in_pit or self.pit.where(f)[3] <= P.PIT_OFF_M)) else self.line_start

    @property
    def phase(self):
        return self.cur.phase

    @property
    def active(self) -> bool:
        return self.cur.active

    @property
    def events(self):
        return self.cur.events

    @property
    def path(self):
        return self.cur.path

    @property
    def handover_at(self):
        return self.cur.handover_at

    def where(self, f):
        return self._pick(f).where(f)

    def start_check(self, f, watch=None) -> str | None:
        self.cur = self._pick(f)
        if self.cur is self.line_start and f.in_pit:
            return "the car is in the pits and this combo has no pit-exit path: start a Hotlap session (the demo does)"
        return self.cur.start_check(f, watch)

    def begin(self, f, now: float):
        self.cur.begin(f, now)

    def skip(self, now: float):
        self.cur.skip(now)

    def step(self, *a, **kw):
        return self.cur.step(*a, **kw)


def widths_of(line) -> callable:
    """drive.Line's edge widths (fast_lane.ai for AC) by station."""
    wl, wr, n = np.asarray(line.wl, float), np.asarray(line.wr, float), len(line.wl)
    return lambda st: (float(wl[int(round(st)) % n]), float(wr[int(round(st)) % n]))


def for_drive(a, combo: str, model, policy, pit: P.PitOut | None, log=print):
    """drive.py's hook: with --pit-start on an AC combo, the pit exit or the launch."""
    if not getattr(a, "pit_start", False) or not is_ac(combo):
        return pit
    ls = LineStart(combo, line_poly(policy.line), widths=widths_of(policy.line), car_fit=P.model_fit(model, combo), log=log)
    log(f"AC: launches from a standing start on the track (Hotlap) onto the racing line; steering from {ls.steer_source}")
    return AcStart(ls, pit)
