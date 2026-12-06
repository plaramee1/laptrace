"""Per-episode exploration for the night loop (#357 phase 2).

Phase 1 of the night loop drove the same deterministic policy from the same
Hotlap start every episode, and AC answered the same way every time: 51
episodes on 2026-12-06 all ran off the left edge at ~70 m. Identical attempts
teach nothing, so each night episode now varies, reproducibly, from a seed the
server picks and records with the episode (mlnight.rs):

* **Action noise**: an Ornstein-Uhlenbeck process (temporally correlated, so
  it is a slow drift the car actually answers, not 30 Hz jitter) added to the
  policy's raw outputs before they become steer, throttle and brake. Its size
  is `temp` times a base spread: STEER_SIGMA of steering (game units) and
  PEDAL_SIGMA in the pedals' logit space (so throttle and brake stay in 0..1
  and a pedal the policy holds firmly at 0 or 1 barely moves).
* **Hand-over speed**: the launch hands the car to the policy at `handover_kmh`
  instead of pitout.MERGE_KMH (40 km/h): the policy starts from a different
  state each time.

Only `drive live --arm` with `--explore-temp` (or `--handover-kmh`) uses it;
the night loop passes them, a person's drive from the page never does. The
seed and settings go into the run log's header (`explore`).
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field

import numpy as np

STEER_SIGMA = 0.02  # game steer units at temp 1 (the Lime Rock policy steers ~0.03 on the straight)
PEDAL_SIGMA = 0.5  # logit units at temp 1: gas 0.45 -> 0.33..0.57 at one sigma
TAU_S = 0.6  # correlation time of the drift
HANDOVER_MIN_KMH = 40.0  # pitout.MERGE_KMH: never hand over slower than the policy learnt to start
HANDOVER_SPAN_KMH = 15.0  # the server draws 40..55 km/h (ac_start's launch tops out at 70)


@dataclass
class Explore:
    seed: int
    temp: float = 1.0
    handover_kmh: float | None = None
    tau_s: float = TAU_S
    rng: np.random.Generator = field(init=False, repr=False)
    state: np.ndarray = field(init=False, repr=False)

    def __post_init__(self):
        self.temp = max(0.0, float(self.temp))
        self.rng = np.random.default_rng(int(self.seed) & 0xFFFF_FFFF_FFFF_FFFF)
        self.state = np.zeros(3)

    def header(self) -> dict:
        return dict(seed=int(self.seed), temp=round(self.temp, 3), handover_kmh=None if self.handover_kmh is None else round(float(self.handover_kmh), 1),
                    steer_sigma=round(STEER_SIGMA * self.temp, 4), pedal_sigma=round(PEDAL_SIGMA * self.temp, 3), tau_s=self.tau_s)

    def step(self, dt: float) -> np.ndarray:
        """The drift after one more step of `dt` s: (steer in game units, gas logit, brake logit)."""
        if self.temp <= 0.0:
            return np.zeros(3)
        dt = float(np.clip(dt, 1e-3, 0.2))
        a = dt / self.tau_s
        self.state += -self.state * a + math.sqrt(2.0 * a) * self.rng.standard_normal(3)
        return self.state * np.array([STEER_SIGMA, PEDAL_SIGMA, PEDAL_SIGMA]) * self.temp

    def perturb(self, raw: np.ndarray, dt: float, steer_sd: float) -> np.ndarray:
        """The policy's raw outputs (standardised steer, gas and brake logits) with the drift added."""
        n = self.step(dt)
        out = np.array(raw, dtype=np.float64, copy=True)
        out[0] += n[0] / max(float(steer_sd), 1e-6)
        out[1] += n[1]
        out[2] += n[2]
        return out


def set_handover(start, kmh: float | None) -> None:
    """Hand over at `kmh` (at least HANDOVER_MIN_KMH) in a pitout.PitOut, or every one inside an ac_start.AcStart."""
    if start is None or kmh is None:
        return
    kmh = max(HANDOVER_MIN_KMH, float(kmh))
    for p in (start, getattr(start, "line_start", None), getattr(start, "pit", None)):
        if p is not None and hasattr(p, "merge_kmh"):
            p.merge_kmh = kmh


def from_args(a) -> Explore | None:
    """drive.py's flags: an Explore when the night loop asked for one (with --arm only)."""
    temp = getattr(a, "explore_temp", None)
    kmh = getattr(a, "handover_kmh", None)
    if not getattr(a, "arm", False) or (not temp and kmh is None):
        return None
    return Explore(seed=int(getattr(a, "explore_seed", None) or 0), temp=float(temp or 0.0), handover_kmh=kmh)
