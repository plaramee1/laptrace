"""Is the pad reaching the game? A live watchdog and a pre-drive wiggle (#220).

EVO Kyalami, 2026-12-03 (9 armed runs, mldrive-runs/20261203T0058*..0105*):
the policy asked for up to full steer while the game's own steer reading
(`gs`, the telemetry) never left +-0.02, so the car went straight on into the
pit wall or off the track; throttle (`cg` against `gg`) did reach the game.
The wheel was most likely also bound to steering on the WHEEL tab, or the
GAMEPAD tab's steer axis was unbound. Only the end-of-run fit said "the game
did not move", after the crash.

* **Watchdog** is fed every driven frame: what the driver asked the game for
  (`cmd`, the policy's steer/throttle/brake before the calibration) and what
  the game reports (`game`, the same frame's telemetry, which can only show
  commands from earlier frames). An axis asked for at least `MIN` (same sign,
  for steer) for `HOLD_S` without the game following - at least `FOLLOW` of
  the smallest command of that stretch, in the command's direction - stops
  the drive with a reason that says what to check. The hold covers the game's
  lag (EVO ~0.1 s, calib.py).
* **Wiggle**, before a drive or a calibration, with the car stopped and the
  brake held: steer +0.5 then -0.5 for a moment each; the game's steer must
  follow both ways.

`python -m laptrace_ml.respond <run.jsonl>...` replays run logs through the
watchdog and prints when it would have stopped each one.
"""

from __future__ import annotations

import json
import math
import sys
from dataclasses import dataclass, field
from pathlib import Path

MIN = {"steer": 0.3, "gas": 0.3, "brake": 0.3}
HOLD_S = {"steer": 0.4, "gas": 0.4, "brake": 0.4}
FOLLOW = 0.25
NAMES = {"steer": "steering", "gas": "throttle", "brake": "brake"}
GAME_KEYS = {"steer": "gs", "gas": "gg", "brake": "gb"}
CMD_KEYS = {"steer": "cs", "gas": "cg", "brake": "cb"}


def not_reaching(axis: str) -> str:
    """The stop reason's fixed part (the page looks for 'is not reaching the game')."""
    if axis == "steer":
        return "steering is not reaching the game: check the GAMEPAD tab steer binding and that the wheel is not also bound to steering"
    what = NAMES[axis]
    return f"{what} is not reaching the game: check the GAMEPAD tab {what} binding and that the pedals are not also bound to {what}"


HOLD_BRAKE = 0.9
# EVO's pit box, 2026-12-03: with the car at 0 km/h before the game lets it go,
# full throttle read 0 (or 1 with the brake forced on) and the steer wandered by
# itself. Only a rolling car's readings say anything about the pad.
MOVING_KMH = 2.0


def holding(cmd: tuple, game: tuple) -> bool:
    """The game holds the car itself: its brake reads (nearly) full while the
    driver asks for none. EVO's pit box, 2026-12-03: brake 1.0 and full throttle
    ignored with the car at 0 km/h, for up to 30 s, before it lets go."""
    return float(game[2] or 0.0) >= HOLD_BRAKE and float(cmd[2] or 0.0) < 0.1


@dataclass
class _Axis:
    since: float | None = None  # start of the current stretch of commands >= MIN
    sign: float = 0.0
    least: float = math.inf  # smallest |command| in the stretch
    game0: float = 0.0  # the game's reading when the stretch began
    last_cmd: float = 0.0


@dataclass
class Watchdog:
    """Commands that the game does not follow. `step` returns a stop reason or None."""

    axes: tuple = ("steer", "gas", "brake")
    state: dict = field(default_factory=dict)

    def __post_init__(self):
        self.reset()

    def reset(self):
        self.state = {ax: _Axis() for ax in self.axes}

    def step(self, t: float, cmd: tuple, game: tuple, speed_kmh: float | None = None) -> str | None:
        """cmd/game: (steer, gas, brake). Judges `game` against the commands of
        earlier frames, then takes this frame's command."""
        vals = dict(zip(("steer", "gas", "brake"), cmd))
        reads = dict(zip(("steer", "gas", "brake"), game))
        if holding(cmd, game) or (speed_kmh is not None and speed_kmh < MOVING_KMH):
            self.reset()  # the game is not reading the pad now: nothing counts
            return None
        for ax in self.axes:
            a = self.state[ax]
            g = float(reads[ax] or 0.0)
            # 1. Has the game followed the stretch so far?
            if a.since is not None:
                want = FOLLOW * a.least
                moved = a.sign * g >= want or a.sign * (g - a.game0) >= want
                if moved:
                    a.since = None  # it answers: start over
                elif t - a.since >= HOLD_S[ax]:
                    return (f"{not_reaching(ax)} (asked {a.last_cmd:+.2f} for {t - a.since:.1f} s, "
                            f"the game read {g:+.2f})")
            # 2. This frame's command.
            c = float(vals[ax] or 0.0)
            sign = math.copysign(1.0, c) if ax == "steer" else 1.0
            if abs(c) >= MIN[ax]:
                if a.since is None or sign != a.sign:
                    a.since, a.sign, a.least, a.game0 = t, sign, abs(c), g
                a.least = min(a.least, abs(c))
                a.last_cmd = c
            else:
                a.since = None
        return None


def replay_log(path: Path | str) -> tuple[float | None, str | None, dict]:
    """A run log's driven frames through the watchdog: (seconds after the
    take-over it would stop, why, facts), or (None, None, facts)."""
    w = Watchdog()
    t0 = None
    first = None  # first steer command >= MIN
    for line in Path(path).read_text().splitlines():
        d = json.loads(line)
        if d.get("kind") or not d.get("e") or d.get("cs") is None:
            continue
        t0 = d["t"] if t0 is None else t0
        cmd = tuple(d.get(CMD_KEYS[a]) for a in ("steer", "gas", "brake"))
        if first is None and abs(cmd[0] or 0) >= MIN["steer"]:
            first = d["t"] - t0
        why = w.step(d["t"], cmd, tuple(d.get(GAME_KEYS[a]) for a in ("steer", "gas", "brake")), d.get("v"))
        if why:
            return d["t"] - t0, why, dict(first_steer_s=first)
    return None, None, dict(first_steer_s=first)


# ---------------------------------------------------------------- AC not reading the pad at all (#357)

STAND_S = 5.0  # throttle asked this long with the car standing and the game reading none
STAND_GAS = 0.3
STAND_KMH = 2.0
STAND_READ = 0.05
PAD_NOT_READ = "AC is not reading the laptrace virtual pad"


@dataclass
class Standstill:
    """AC only. The Watchdog above leaves a standing car and a held brake
    alone (EVO's pit box holds the car for up to 30 s). AC never does that
    on track: a car standing while the driver asks for throttle and AC reads
    no throttle at all means AC is not reading the pad. 2026-12-06, the night
    loop's Hotlaps: AC's start menu held the car (neutral, brake 1.0, no input
    read) while the launch asked for full throttle for 40 s, three times."""

    since: float | None = None
    asked: float = 0.0

    def reset(self):
        self.since = None

    def step(self, t: float, cmd: tuple, game: tuple, speed_kmh: float | None) -> str | None:
        c = float(cmd[1] or 0.0)
        g = float(game[1] or 0.0)
        if c < STAND_GAS or g >= STAND_READ or (speed_kmh or 0.0) >= STAND_KMH:
            self.since = None
            return None
        if self.since is None:
            self.since, self.asked = t, c
        self.asked = max(self.asked, c)
        if t - self.since < STAND_S:
            return None
        # "<what>: <what to check> (<numbers>)", the shape the page's alert reads (mldrivecheck.ts)
        return (f"{PAD_NOT_READ}: check RL driver → Setup, AC controls: the laptrace RL preset skips AC's start menu "
                f"(asked throttle {self.asked:.2f} for {t - self.since:.1f} s at {speed_kmh or 0:.0f} km/h; "
                f"the game read gas {g:.2f}, brake {float(game[2] or 0):.2f})")


# ---------------------------------------------------------------- the wiggle

WIGGLE_STEER = 0.5
WIGGLE_BRAKE = 0.5
WIGGLE_HOLD_S = 0.35  # each way
WIGGLE_SETTLE_S = 0.25  # back at the centre, still reading the lagging answer
STILL_KMH = 1.0
MOVED_KMH = 3.0


class Wiggle:
    """Steer +0.5, then -0.5, then centre, with half brake held and no throttle;
    the game's steer must pass FOLLOW of it both ways. The half brake is the
    proof that the game reads the pad at all: EVO ignores every input while
    the car waits in its pit box, so when the game's brake does not read ~0.5
    either, the check is skipped (`note` says why) rather than failed.
    `step(frame, now)` returns (pad command, or None once done; failure reason or None)."""

    def __init__(self):
        self.t0: float | None = None
        self.max_g = -math.inf
        self.min_g = math.inf
        self.brake_seen = False
        self.done = False
        self.passed = False
        self.note: str | None = None

    def step(self, f, now: float) -> tuple[tuple | None, str | None]:
        if self.done:
            return None, None
        if self.t0 is None:
            self.t0 = now
        if f.speed_kmh > MOVED_KMH:
            self.done = True
            return None, f"the car moved during the steering check ({f.speed_kmh:.0f} km/h)"
        t = now - self.t0
        if abs(f.brake - WIGGLE_BRAKE) <= 0.2:
            self.brake_seen = True
        # The answer lags: the right turn counts until a little into the left one.
        if t <= WIGGLE_HOLD_S + 0.15:
            self.max_g = max(self.max_g, f.steer)
        if t >= WIGGLE_HOLD_S:
            self.min_g = min(self.min_g, f.steer)
        if t < WIGGLE_HOLD_S:
            return (WIGGLE_STEER, 0.0, WIGGLE_BRAKE), None
        if t < 2 * WIGGLE_HOLD_S:
            return (-WIGGLE_STEER, 0.0, WIGGLE_BRAKE), None
        if t < 2 * WIGGLE_HOLD_S + WIGGLE_SETTLE_S:
            return (0.0, 0.0, WIGGLE_BRAKE), None
        self.done = True
        want = FOLLOW * WIGGLE_STEER
        if self.max_g >= want and self.min_g <= -want:
            self.passed = True
            self.note = f"steering check passed ({self.max_g:+.2f} / {self.min_g:+.2f})"
            return None, None
        if not self.brake_seen:
            self.note = "steering check skipped: the game is not reading the pad yet (EVO's pit box ignores it until the car rolls)"
            return None, None
        return None, (f"{not_reaching('steer')} (steering check: asked +-{WIGGLE_STEER:.1f}, "
                      f"the game read {self.max_g:+.2f} / {self.min_g:+.2f})")


def wiggle_check(source, sink, clock, timeout_s: float = 3.0) -> tuple[str | None, str | None]:
    """The wiggle as one blocking step (calibrate): (failure reason or None,
    note). Leaves the pad with the brake held."""
    w = Wiggle()
    end = clock() + timeout_s
    try:
        while clock() < end:
            f = source.next(timeout=1.0 / 30)
            if f is None:
                continue
            out, bad = w.step(f, clock())
            if bad or out is None:
                return bad, w.note
            sink.write(*out)
        return "no telemetry during the steering check", None
    finally:
        sink.write(0.0, 0.0, 1.0)


def main(argv=None):
    paths = argv if argv is not None else sys.argv[1:]
    for p in paths:
        at, why, facts = replay_log(p)
        first = facts["first_steer_s"]
        print(f"{Path(p).name}: first steer >= {MIN['steer']} at {'-' if first is None else f'{first:.2f} s'}; "
              + (f"stops at {at:.2f} s: {why}" if why else "no stop"))


if __name__ == "__main__":
    main()
