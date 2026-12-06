"""Real-car driving is off unless LAPTRACE_REAL_DRIVER=1 (#259): no pad is made.

Run from ml/:  python -m unittest discover -s tests -v
"""

from __future__ import annotations

import os
import sys
import types
import unittest
from types import SimpleNamespace as NS
from unittest import mock

from laptrace_ml import drive as D
from laptrace_ml import realdriver as RD
from laptrace_ml import realtrain as RT


class FakeUInput:
    made = 0

    def __init__(self, *a, **kw):
        FakeUInput.made += 1
        self.events = []

    def write(self, *a):
        self.events.append(a)

    def syn(self):
        pass

    def close(self):
        pass


def fake_evdev():
    """An evdev stand-in, so a pad 'made' is counted and nothing touches /dev/uinput."""
    m = types.ModuleType("evdev")
    m.UInput = FakeUInput
    m.AbsInfo = lambda **kw: kw
    m.ecodes = types.SimpleNamespace(**{k: i for i, k in enumerate(
        "EV_ABS EV_KEY ABS_X ABS_Y ABS_Z ABS_RX ABS_RY ABS_RZ ABS_HAT0X ABS_HAT0Y BTN_A BTN_B BTN_X BTN_Y BTN_TL BTN_TR "
        "BTN_SELECT BTN_START BTN_MODE BTN_THUMBL BTN_THUMBR BUS_USB".split())})
    return m


class RealDriverTest(unittest.TestCase):
    def setUp(self):
        FakeUInput.made = 0
        self.mods = mock.patch.dict(sys.modules, {"evdev": fake_evdev()})
        self.mods.start()

    def tearDown(self):
        self.mods.stop()

    def env(self, v):
        e = {k: x for k, x in os.environ.items() if k != RD.ENV}
        if v is not None:
            e[RD.ENV] = v
        return mock.patch.dict(os.environ, e, clear=True)

    def test_enabled_only_with_1(self):
        self.assertFalse(RD.enabled({}))
        for v in ("", "0", "off", "true", "yes", "on"):
            self.assertFalse(RD.enabled({RD.ENV: v}), v)
        self.assertTrue(RD.enabled({RD.ENV: "1"}))

    def test_no_pad_without_the_switch(self):
        for v in (None, "0", "off"):
            with self.env(v), self.assertRaises(SystemExit) as e:
                D.UinputSink()
            self.assertIn("real-car driving is off", str(e.exception))
        self.assertEqual(FakeUInput.made, 0)

    def test_pad_with_the_switch(self):
        with self.env("1"):
            s = D.UinputSink()
            s.close()
        self.assertEqual(FakeUInput.made, 1)

    def test_pad_buttons_reach_their_keys(self):
        """The server's restart press (mlrespawn.rs, mask 512) is the right stick's click."""
        e = sys.modules["evdev"].ecodes
        with self.env("1"):
            s = D.UinputSink()
            s.write(0, 0, 0, 512 | 1)
            keys = {code: v for (t, code, v) in s.ui.events if t == e.EV_KEY}
            s.close()
        self.assertEqual(keys[e.BTN_THUMBR], 1)
        self.assertEqual(keys[e.BTN_A], 1)
        self.assertEqual(keys[e.BTN_THUMBL], 0)
        self.assertEqual(keys[e.BTN_X], 0)
        self.assertEqual(len({b for b, _ in D.PAD_BUTTONS}), len(D.PAD_BUTTONS))
        self.assertEqual(D.pad_message([0, 0, 0, 512]), (0.0, 0.0, 0.0, 512))

    def test_open_sink_refuses_when_it_would_make_a_pad(self):
        with self.env(None), mock.patch.object(D, "pad_running", lambda: False), self.assertRaises(SystemExit):
            D.open_sink()
        self.assertEqual(FakeUInput.made, 0)

    def test_commands_that_drive_refuse(self):
        with self.env(None):
            for cmd in (lambda: D.cmd_pad(NS(steer_scale=1.0)),
                        lambda: D.cmd_device(NS(server="http://127.0.0.1:9")),
                        lambda: D.cmd_calibrate(NS()),
                        lambda: D.cmd_live(NS(arm=True, server="http://127.0.0.1:9")),
                        lambda: RT.cmd_session(NS(arm=True, server="http://127.0.0.1:9"))):
                with self.assertRaises(SystemExit) as e:
                    cmd()
                self.assertEqual(str(e.exception), RD.REFUSED)
        self.assertEqual(FakeUInput.made, 0)

    def test_preview_is_not_refused_by_the_gate(self):
        # live without --arm sends nothing: it gets past the gate (and then fails on the absent server).
        with self.env(None), self.assertRaises(OSError):
            D.cmd_live(NS(arm=False, server="http://127.0.0.1:9", combo=None))


if __name__ == "__main__":
    unittest.main()
