"""Probe manoeuvres in the game (#406): the policy steers, a plan changes its pedals lap by lap,
and every frame is logged so the car's real limits can be fitted (braking, power, grip).

The sim car is the driver's recorded envelope x four fitted scales, so the policy cannot find grip
the human driver never used. Probing measures the car instead:

    brake-max         wherever the policy brakes, the brake goes to 1.0 (ABS does the rest):
                      the car's maximum deceleration against speed, at every braking zone.
    brake-scale:K     the policy's brake x K (and the gas floor kept): it carries more speed
                      into each corner, so the lateral acceleration reaches the tyres' limit.
    policy            the policy as it is (a reference lap).

One mode per lap (the plan's list, the last repeated), a lap counted from the first time the
station wraps past the line. `python -m laptrace_ml.drive live --arm --probe brake-max,brake-scale:0.6`.
The log (JSON lines, one per driven frame) has what the fit needs: station, speed, the body
accelerations, yaw rate, gear, rpm, the pedals the policy asked for and the ones sent.
"""

from __future__ import annotations

import json
import time
from pathlib import Path

BRAKE_ON = 0.05  # the policy is braking above this (after data.pedals)

MODES = ("policy", "brake-max", "brake-scale")


def parse_plan(text: str) -> list[tuple[str, float]]:
    """'brake-max,brake-scale:0.6' -> [("brake-max", 1.0), ("brake-scale", 0.6)]."""
    plan = []
    for part in (p.strip() for p in text.split(",") if p.strip()):
        name, _, arg = part.partition(":")
        if name not in MODES:
            raise ValueError(f"probe mode {name!r}: one of {MODES}")
        k = float(arg) if arg else 1.0
        if name == "brake-scale" and not 0.0 <= k <= 1.0:
            raise ValueError(f"brake-scale:{k}: the scale is 0..1")
        plan.append((name, k))
    if not plan:
        raise ValueError("an empty probe plan")
    return plan


class Probe:
    """Changes the policy's (steer, gas, brake) by the plan's mode for the current lap."""

    def __init__(self, plan: list[tuple[str, float]], log: Path | None = None, length: float | None = None):
        self.plan = plan
        self.length = length
        self.lap = 0  # 0 until the car first crosses the line (the out-lap: policy as it is)
        self.last_station: float | None = None
        self.out = open(log, "a", buffering=1) if log else None

    def mode(self) -> tuple[str, float]:
        if self.lap == 0:
            return ("policy", 1.0)
        return self.plan[min(self.lap - 1, len(self.plan) - 1)]

    def _count(self, station: float):
        if self.last_station is not None and self.length:
            # the line: the station jumps from near the end back to near 0
            if self.last_station - station > self.length / 2:
                self.lap += 1
        self.last_station = station

    def step(self, station: float, f, out: tuple[float, float, float]) -> tuple[float, float, float]:
        self._count(station)
        steer, gas, brake = out
        name, k = self.mode()
        if name == "brake-max" and brake > BRAKE_ON:
            gas, brake = 0.0, 1.0
        elif name == "brake-scale":
            brake = brake * k
        sent = (steer, gas, brake)
        if self.out:
            r = lambda v, n=3: round(float(v), n)
            self.out.write(json.dumps(dict(t=r(f.t), lap=self.lap, mode=name if name != "brake-scale" else f"{name}:{k}", st=r(station, 1),
                                           v=r(f.speed_kmh / 3.6), ay=r(f.ay), ax=r(f.ax), yaw=r(f.yaw_rate, 4), gear=f.gear, rpm=r(f.rpm, 0),
                                           steer=r(f.steer), gas=r(f.gas), brake=r(f.brake), tyres_out=f.tyres_out,
                                           ps=r(out[0]), pg=r(out[1]), pb=r(out[2]), ss=r(sent[0]), sg=r(sent[1]), sb=r(sent[2]),
                                           wall=r(time.time(), 2))) + "\n")
        return sent

    def close(self):
        if self.out:
            self.out.close()
            self.out = None
