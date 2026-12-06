"""Gears for the RL driver in AC, through the virtual pad (#357).

The policy has no gears: the simulator it learnt in is a point mass with an
ideal gearbox. EVO's automatic gearbox is an assist the player turns on once
(mlsetup.rs checks it). AC's is Content Manager's assist, which CM writes into
assists.ini at every launch from its own Assists settings - the player's,
with the automatic gearbox off on the game PC (2026-12-06). So for AC the
driver shifts itself, with AC's own X360 gear buttons (A = up, X = down: the
laptrace RL preset writes `[GEARUP]`/`[GEARDN]` `XBOXBUTTON`, acrl.rs), and
AC's auto clutch and auto blip do the rest.

The rule is the simplest automatic gearbox:

* neutral or reverse (AC `gear_raw` 1 / 0) with throttle asked, or standing:
  up (AC's Hotlap starts in neutral);
* engine at UP_FRAC of the car's `current_max_rpm` or more, with any real
  throttle (GAS_HIGH): up;
* engine at DOWN_FRAC or less, above first: down (braking into a corner);
* one press at a time: held PRESS_S, then at least GAP_S before the next.

`step()` returns the button mask to hold on the pad this frame (`BUTTON_*`).
"""

from __future__ import annotations

import json
import urllib.request
from dataclasses import dataclass

# Pad buttons in the UDP message to the pad daemon (drive.py `drive pad`).
BUTTON_A = 1  # AC X360: gear up
BUTTON_B = 2
BUTTON_X = 4  # AC X360: gear down
BUTTON_Y = 8

UP_FRAC = 0.94
DOWN_FRAC = 0.5
PRESS_S = 0.12
GAP_S = 0.5
GAS_UP = 0.05  # throttle asked from neutral
# Throttle for an upshift at high rpm. 0.5 was too much: on 2026-12-06 the
# policy held 0.4 at the limiter in first (6786 of 6800 rpm, 53 km/h) and never
# got second. Any real throttle at the top means "faster".
GAS_HIGH = 0.15

# AC's gear_raw: 0 = reverse, 1 = neutral, 2 = first gear, ...
AC_R, AC_N, AC_FIRST = 0, 1, 2


@dataclass
class Shifter:
    """Shifts AC's gearbox through the pad's A and X buttons."""

    press_until: float | None = None
    button: int = 0
    next_ok: float = -1e9
    shifts: int = 0
    last: str | None = None  # "up 2->3 at 6420 rpm": the last shift, for the log

    def step(self, gear: int | None, rpm: float, max_rpm: float, speed_kmh: float, gas: float, now: float) -> int:
        """The buttons to hold now. `gear`: AC's gear_raw (None: unknown, no shifting)."""
        if self.press_until is not None:
            if now < self.press_until:
                return self.button
            self.press_until, self.button = None, 0  # released: AC needs the release between presses
            return 0
        if gear is None or now < self.next_ok:
            return 0
        want = self.want(gear, rpm, max_rpm, speed_kmh, gas)
        if not want:
            return 0
        self.button = BUTTON_A if want == "up" else BUTTON_X
        self.press_until, self.next_ok = now + PRESS_S, now + PRESS_S + GAP_S
        self.shifts += 1
        self.last = f"{want} from {gear_name(gear)} at {rpm:.0f} rpm, {speed_kmh:.0f} km/h"
        return self.button

    @staticmethod
    def want(gear: int, rpm: float, max_rpm: float, speed_kmh: float, gas: float) -> str | None:
        if gear <= AC_N:
            return "up" if gas >= GAS_UP or speed_kmh < 1.0 else None
        if max_rpm <= 0:
            return None
        if rpm >= UP_FRAC * max_rpm and gas >= GAS_HIGH:
            return "up"
        if rpm <= DOWN_FRAC * max_rpm and gear > AC_FIRST:
            return "down"
        return None


def gear_name(g: int) -> str:
    return "R" if g == AC_R else "N" if g == AC_N else str(g - 1)


def ac_auto_gearbox(server: str, timeout: float = 3.0) -> bool | None:
    """AC's automatic gearbox as the server's setup checklist reads it from the
    game (`autoShifterOn`, mlsetup.rs): True / False, None when unknown."""
    try:
        d = json.load(urllib.request.urlopen(server.rstrip("/") + "/api/mldrive/setup", timeout=timeout))
    except Exception:  # noqa: BLE001 - an older server or none: unknown
        return None
    it = next((i for i in d.get("items", []) if i.get("key") == "gearbox"), None)
    if not it or "game reports" not in (it.get("detail") or ""):
        return None
    return it.get("state") == "ok"


def for_drive(game: str | None, mode: str, server: str, log=print) -> Shifter | None:
    """`--gears auto|pad|off`: auto = shift through the pad in AC unless AC's
    own automatic gearbox is on (or the game is not AC)."""
    if mode == "off" or (mode == "auto" and game != "ac"):
        return None
    if mode == "auto":
        auto = ac_auto_gearbox(server)
        if auto:
            log("gears: AC's automatic gearbox is on: AC shifts")
            return None
        log("gears: shifting through the pad (A up, X down): AC's automatic gearbox is " + ("off" if auto is False else "unknown"))
    return Shifter()
