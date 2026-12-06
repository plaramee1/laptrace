"""The RL driver in AC through the pad, without the game (#357): gears.py's
shifting through the pad's A/X buttons, the pad daemon's button messages, and
respond.Standstill, the stop when AC reads none of the pad.

Run from ml/:  python -m unittest tests.test_gears -v
"""

from __future__ import annotations

import json
import socket
import sys
import types
import unittest
from dataclasses import replace
from pathlib import Path

from laptrace_ml import ac_start as A
from laptrace_ml import drive as D
from laptrace_ml import gears as G
from laptrace_ml import pitout as P
from laptrace_ml import respond as RS

sys.path.insert(0, str(Path(__file__).parent))
from test_ac_start import at, toy_policy  # noqa: E402

MAX_RPM = 6800.0  # the MX-5 Cup's current_max_rpm in AC's telemetry (2026-12-06)


class ShifterTest(unittest.TestCase):
    def test_neutral_with_throttle_goes_to_first_one_press_then_released(self):
        s = G.Shifter()
        self.assertEqual(s.step(G.AC_N, 900, MAX_RPM, 0.0, 1.0, 0.0), G.BUTTON_A)
        self.assertEqual(s.step(G.AC_N, 900, MAX_RPM, 0.0, 1.0, 0.05), G.BUTTON_A, "held")
        self.assertEqual(s.step(G.AC_N, 900, MAX_RPM, 0.0, 1.0, G.PRESS_S + 0.01), 0, "released")
        # still in neutral (AC's lag): no new press before the gap is over
        self.assertEqual(s.step(G.AC_N, 900, MAX_RPM, 0.0, 1.0, G.PRESS_S + 0.2), 0)
        self.assertEqual(s.step(G.AC_N, 900, MAX_RPM, 0.0, 1.0, G.PRESS_S + G.GAP_S + 0.05), G.BUTTON_A)
        self.assertEqual(s.shifts, 2)
        self.assertIn("up from N", s.last)

    def test_up_at_the_top_down_at_the_bottom(self):
        w = G.Shifter.want
        self.assertEqual(w(3, 0.95 * MAX_RPM, MAX_RPM, 90.0, 1.0), "up")
        self.assertIsNone(w(3, 0.95 * MAX_RPM, MAX_RPM, 90.0, 0.05), "lifting: no upshift")
        # 2026-12-06's run: 0.4 throttle at 6786 of 6800 rpm in first, 53 km/h: second
        self.assertEqual(w(G.AC_FIRST, 6786, MAX_RPM, 53.0, 0.39), "up")
        self.assertIsNone(w(3, 0.7 * MAX_RPM, MAX_RPM, 90.0, 1.0))
        self.assertEqual(w(4, 0.45 * MAX_RPM, MAX_RPM, 60.0, 0.0), "down")
        self.assertIsNone(w(G.AC_FIRST, 0.3 * MAX_RPM, MAX_RPM, 10.0, 0.0), "first is the lowest")
        self.assertEqual(w(G.AC_R, 900, MAX_RPM, 0.0, 0.0), "up", "reverse, standing: towards first")
        self.assertIsNone(w(G.AC_N, 900, MAX_RPM, 20.0, 0.0), "rolling in neutral, no throttle: leave it")
        self.assertIsNone(w(3, 0.95 * MAX_RPM, 0.0, 90.0, 1.0), "no max rpm: no rpm rule")

    def test_unknown_gear_never_shifts(self):
        self.assertEqual(G.Shifter().step(None, 7000, MAX_RPM, 50, 1.0, 0.0), 0)

    def test_for_drive(self):
        self.assertIsNone(G.for_drive("evo", "auto", "http://127.0.0.1:9", log=lambda m: None), "EVO: its own automatic gearbox")
        self.assertIsNone(G.for_drive("ac", "off", "http://127.0.0.1:9", log=lambda m: None))
        self.assertIsInstance(G.for_drive("ac", "auto", "http://127.0.0.1:9", log=lambda m: None), G.Shifter, "server unknown: shift")
        self.assertIsInstance(G.for_drive("evo", "pad", "http://127.0.0.1:9", log=lambda m: None), G.Shifter)


class PadMessages(unittest.TestCase):
    def test_three_or_four_values(self):
        self.assertEqual(D.pad_message([0.1, 0.5, 0.0]), (0.1, 0.5, 0.0, 0))
        self.assertEqual(D.pad_message([0.1, 0.5, 0.0, G.BUTTON_A]), (0.1, 0.5, 0.0, 1))
        for bad in ([1, 2], {"a": 1}, [1, 2, 3, 4, 5]):
            with self.assertRaises(ValueError):
                D.pad_message(bad)

    def test_pad_client_sends_buttons_only_when_pressed(self):
        rx = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        rx.bind(("127.0.0.1", 0))
        rx.settimeout(1)
        c = D.PadClient(rx.getsockname())
        c.write(0.2, 1.0, 0.0)
        self.assertEqual(json.loads(rx.recv(256)), [0.2, 1.0, 0.0])
        c.write(0.2, 1.0, 0.0, G.BUTTON_X)
        self.assertEqual(json.loads(rx.recv(256)), [0.2, 1.0, 0.0, 4])
        c.close()
        rx.close()

    def test_fake_sink_keeps_button_changes(self):
        clock = D.FakeClock()
        s = D.FakeSink(clock)
        s.write(0, 1, 0, G.BUTTON_A)
        s.write(0, 1, 0, G.BUTTON_A)
        s.write(0, 1, 0)
        self.assertEqual([b for _, b in s.buttons], [1, 0])


class StandstillTest(unittest.TestCase):
    def test_stops_after_five_seconds_of_throttle_the_game_does_not_read(self):
        w = RS.Standstill()
        why = None
        for i in range(int(6.0 * 30)):
            why = w.step(i / 30, (0.0, 1.0, 0.0), (0.0, 0.0, 1.0), 0.0)
            if why:
                break
        self.assertIsNotNone(why)
        self.assertAlmostEqual(i / 30, RS.STAND_S, delta=0.05)
        self.assertTrue(why.startswith(RS.PAD_NOT_READ + ": check RL driver → Setup"), why)
        self.assertIn("the game read gas 0.00, brake 1.00", why)

    def test_reading_throttle_or_moving_is_not_it(self):
        for game, v in (((0.0, 0.6, 0.0), 0.0), ((0.0, 0.0, 1.0), 5.0)):  # in neutral, or rolling
            w = RS.Standstill()
            self.assertTrue(all(w.step(i / 30, (0.0, 1.0, 0.0), game, v) is None for i in range(400)), (game, v))
        w = RS.Standstill()
        self.assertTrue(all(w.step(i / 30, (0.0, 0.1, 0.0), (0, 0, 1), 0.0) is None for i in range(400)), "barely any throttle asked")


class GearedSource(P.SimSource):
    """A SimCar with AC's gearbox: standing in neutral (Hotlap start) until
    the pad's A puts it in gear; it then answers the throttle. `dead`: AC on
    its start menu, reading nothing (neutral, brake 1.0, gas 0)."""

    def __init__(self, *a, dead: bool = False, **kw):
        super().__init__(*a, **kw)
        self.gear = G.AC_N
        self.dead = dead
        self.held = 0
        self.read_gas = 0.0  # AC reads the throttle in neutral too; only the car does not answer
        self.presses: list[tuple[float, int]] = []

    def write(self, steer: float, gas: float, brake: float, buttons: int = 0):
        self.writes.append((self.clock(), steer, gas, brake))
        if self.dead:
            self.car.write(0.0, 0.0, 1.0)
            return
        pressed = buttons & ~self.held
        self.held = buttons
        if pressed & G.BUTTON_A:
            self.gear += 1
            self.presses.append((self.clock(), self.gear))
        if pressed & G.BUTTON_X and self.gear > G.AC_FIRST:
            self.gear -= 1
            self.presses.append((self.clock(), self.gear))
        self.read_gas = gas
        self.car.write(steer, gas if self.gear >= G.AC_FIRST else 0.0, brake)

    def next(self, timeout: float):
        f = super().next(timeout)
        if f is None:
            return None
        if self.dead:
            return replace(f, gas=0.0, brake=1.0, gear=G.AC_N, rpm=780.0, max_rpm=MAX_RPM)
        rpm = 900.0 if self.gear < G.AC_FIRST else min(MAX_RPM, 1500 + f.speed_kmh * 3.6 * 50 / (self.gear - 1))
        return replace(f, gas=self.read_gas, gear=self.gear, rpm=rpm, max_rpm=MAX_RPM)


def launch_ac(dead=False, gears=True, max_s=30.0):
    """ac_start's launch from Lime Rock-like standing in neutral, with gears and the standstill stop."""
    policy = toy_policy()
    clock = D.FakeClock()
    x, z, yaw = at(100.0, 1.2)
    car = P.SimCar(x, z, yaw, steer_per_curv=8.0)
    src = GearedSource(car, clock, policy.combo, lambda x, z: False, limit_s=max_s + 10, dead=dead)
    po = A.for_drive(types.SimpleNamespace(pit_start=True), policy.combo, None, policy, None, log=lambda m: None)
    logs: list[str] = []
    s = D.Session(policy, src, src, D.FakeArm(clock, clock() + 0.5), D.FakeWatch(clock), max_s=max_s, clock=clock, sleep=clock.sleep,
                  log=logs.append, pitout=po, respond=RS.Watchdog(), gears=G.Shifter() if gears else None, standstill=RS.Standstill())
    s.run()
    return s, src, logs


class AcLaunchWithGears(unittest.TestCase):
    def test_the_hotlap_start_in_neutral_gets_into_gear_and_rolls(self):
        s, src, logs = launch_ac()
        self.assertGreaterEqual(len(src.presses), 1)
        self.assertEqual(src.presses[0][1], G.AC_FIRST, "first press: neutral -> first")
        top = max(v for *_, v in src.path)
        self.assertGreater(top, 40.0, f"rolled to the hand-over speed: {top:.0f} km/h ({s.reason})")
        self.assertGreater(max(g for _, g in src.presses), G.AC_FIRST, "and up through the gears")
        self.assertNotIn(RS.PAD_NOT_READ, s.reason or "")
        self.assertTrue(any(l.startswith("gear up from N") for l in logs), logs)

    def test_without_gears_it_stays_in_neutral_and_says_why(self):
        # what the night of 2026-12-06 would have done in gear terms: the throttle reaches AC, the car stays put
        s, src, _ = launch_ac(gears=False, max_s=15.0)
        self.assertLess(max(v for *_, v in src.path), 1.0)
        self.assertNotIn(RS.PAD_NOT_READ, s.reason or "", "AC reads the throttle: not a pad problem")

    def test_ac_on_its_start_menu_stops_within_seconds(self):
        s, src, _ = launch_ac(dead=True)
        self.assertTrue(s.reason.startswith(RS.PAD_NOT_READ), s.reason)
        took = src.writes[-1][0] - src.writes[0][0]
        self.assertLess(took, RS.STAND_S + 3.0, "seconds, not the whole 40 s session")


if __name__ == "__main__":
    unittest.main()
