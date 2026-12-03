#!/usr/bin/env python3
"""A stand-in for `python -m laptrace_ml.drive` with no gamepad, model or game:
the web page's processes on a test server (LAPTRACE_ML_PYTHON=<this file>,
LAPTRACE_INPUT_DEVICES=<a scratch file>). It prints what the real one prints
and talks to the arm switch the same way, but never touches /dev/uinput.

  pad          writes the pad's Name= line into $LAPTRACE_INPUT_DEVICES until SIGTERM
  bind --axis  prints the sweep for --seconds
  live         preview lines; with --arm: heartbeats, ~8 s of "waiting: ...", then "driving"
  calibrate    a short sweep with a made-up game response (gain 0.8, 0.05 dead zone, 100 ms lag)

With --run-log every mode but pad/bind writes a run log as calib.RunLog does
(game/track/layout/car from FAKE_GAME, FAKE_TRACK, FAKE_LAYOUT, FAKE_CAR).
"""

import argparse
import json
import math
import os
import signal
import sys
import time
import urllib.request

argv = sys.argv[1:]
if argv[:2] == ["-m", "laptrace_ml.drive"]:
    argv = argv[2:]
stop = []
signal.signal(signal.SIGTERM, lambda *_: stop.append("SIGTERM"))
signal.signal(signal.SIGINT, lambda *_: stop.append("Ctrl-C"))
ap = argparse.ArgumentParser()
ap.add_argument("cmd")
ap.add_argument("--axis")
ap.add_argument("--seconds", type=float, default=60)
ap.add_argument("--server", default="http://localhost:8420")
ap.add_argument("--arm", action="store_true")
ap.add_argument("--max-s", type=float, default=120)
ap.add_argument("--wait-s", type=float)
ap.add_argument("--print-hz", type=float, default=30)
ap.add_argument("--models")
ap.add_argument("--model")
ap.add_argument("--run-log")
ap.add_argument("--no-calib", action="store_true")
ap.add_argument("--steer-scale", type=float, default=1.0)
ap.add_argument("--touch-pct", type=float, default=4.0)
ap.add_argument("--pit-start", action="store_true")  # phases: pit exit ~8 s, handover 1 s, then rl
ap.add_argument("--pitout")
ap.add_argument("--pit-limit-kmh", type=float)
a = ap.parse_args(argv)
COMBO = "ac-ks_vallelunga-club_circuit-ks_mazda_mx5_cup"
LINE_M = 1745.0


class Log:
    """calib.RunLog's format, without importing numpy."""

    def __init__(self, path, header):
        self.f = open(path, "a") if path else None
        self.t0 = time.monotonic()
        self.n = 0
        e = os.environ.get
        self.w(dict(kind="header", started=time.time(), game=e("FAKE_GAME", "ac"), track=e("FAKE_TRACK", "ks_vallelunga"),
                    layout=e("FAKE_LAYOUT", "club_circuit"), car=e("FAKE_CAR", "ks_mazda_mx5_cup"), combo=COMBO, line_m=LINE_M, **header))

    def w(self, d):
        if self.f:
            self.f.write(json.dumps(d, separators=(",", ":")) + "\n")
            self.f.flush()

    def frame(self, **d):
        self.n += 1
        self.w(dict(t=round(time.monotonic() - self.t0, 3), **{k: (round(v, 4) if isinstance(v, float) else v) for k, v in d.items()}))

    def end(self, reason, fit=None):
        self.w(dict(kind="end", reason=reason, frames=self.n, seconds=round(time.monotonic() - self.t0, 2), fit=fit))


def place(st):
    """A made-up car on the ring around station st."""
    ang = st / LINE_M * 2 * math.pi
    return dict(st=round(st, 2), off=round(0.4 * math.sin(st / 33), 3), wl=5.0 + math.sin(st / 90), wr=5.0 - math.sin(st / 90),
                x=round(278 * math.cos(ang), 2), z=round(278 * math.sin(ang), 2))


def game_of(v):
    """The made-up game response: dead zone 0.05, gain 0.8, clipped."""
    m = max(abs(v) - 0.05, 0.0) * 0.8 / 0.95
    return math.copysign(min(m, 1.0), v)


def sleep(dt):
    end = time.monotonic() + dt
    while not stop and time.monotonic() < end:
        time.sleep(0.02)


if a.cmd == "pad":
    dev = os.environ["LAPTRACE_INPUT_DEVICES"]
    with open(dev, "w") as f:
        f.write('I: Bus=0003 Vendor=045e Product=028e Version=0114\nN: Name="laptrace RL driver"\n')
    print("'laptrace RL driver' at /dev/input/event27, listening on 127.0.0.1:8429. Leave this running, then start the game. Ctrl-C to remove it.")
    while not stop:
        sleep(0.2)
    os.remove(dev)
    print("gamepad removed")
elif a.cmd == "bind":
    print(f"{a.axis} moving through its range, one cycle every 3 s, for {a.seconds:.0f} s: click the binding box in the game now")
    t0 = time.monotonic()
    while not stop and time.monotonic() - t0 < a.seconds:
        print(f"{a.axis} moving, {a.seconds - (time.monotonic() - t0):.0f} s left")
        sleep(5)
    print(f"{a.axis} back at rest ({'stopped' if stop else 'time up'})")
elif a.cmd == "live" and not a.arm:
    print(f"model {a.model or '(newest)'}\ndata  /home/user/ml-models/2026-12-02/work/data\nline  1745 m")
    print("dry run (no --arm): no gamepad, nothing is sent. Ctrl-C to stop.")
    log = Log(a.run_log, dict(mode="preview", model=a.model, calib=None))
    st = 812.0
    while not stop:
        st = (st + 40 / a.print_hz) % LINE_M
        s = 0.3 * math.sin(st / 60)
        log.frame(**place(st), v=120.0 + 30 * math.sin(st / 100), cs=s, cg=0.8, cb=0.0, gs=s * 0.9, gg=0.76, gb=0.0, e=0)
        print(f"{st:7.1f} m  off {0.4 * math.sin(st / 33):+5.2f}  steer {s:+.3f} gas {0.8:.2f} brake {0.0:.2f}   (you: {s * 0.9:+.3f} 0.76 0.00)")
        sleep(1 / a.print_hz)
    log.end(stop[0])
    print(f"preview stopped: {stop[0]}")
elif a.cmd == "calibrate":
    log = Log(a.run_log, dict(mode="calibrate", calib=None))
    print("click into the game: sweeping starts in 1 s (brake held)")
    sleep(1)
    hist = [0.0] * 3
    why = None
    for axis in ("steer", "gas", "brake"):
        print(f"{axis}: sweeping")
        t0 = time.monotonic()
        while not stop and time.monotonic() - t0 < 3:
            ph = ((time.monotonic() - t0) % 1.5) / 1.5
            v = math.sin(ph * 2 * math.pi) if axis == "steer" else 0.5 - 0.5 * math.cos(ph * 2 * math.pi)
            hist.append(v)
            g = game_of(hist[-4])
            cmd = dict(steer=(v, 0.0, 1.0), gas=(0.0, v, 1.0), brake=(0.0, 0.0, v))[axis]
            gm = dict(steer=(g, 0.0, 1.0), gas=(0.0, g, 1.0), brake=(0.0, 0.0, g))[axis]
            log.frame(x=0.0, z=0.0, v=0.0, cs=cmd[0], cg=cmd[1], cb=cmd[2], ps=cmd[0], pg=cmd[1], pb=cmd[2], gs=gm[0], gg=gm[1], gb=gm[2], e=1, ph=axis)
            sleep(1 / 30)
        if stop:
            why = stop[0]
            break
        print(f"{axis}: done")
    curve = [[0.0, 0.0], [0.05, 0.0], [0.5, 0.379], [1.0, 0.8]]
    fit = {ax: dict(axis=ax, n=90, lag_s=0.1, gain=0.842, deadzone=0.05, cover=1.0, curve=curve, rms=0.01, ok=True, note=None) for ax in ("steer", "gas", "brake")}
    log.end(why or "done", fit if not why else None)
    print(f"calibration ended: {why or 'done'}")
else:
    url = a.server.rstrip("/") + "/api/mldrive/heartbeat"

    def beat(st):
        req = urllib.request.Request(url, data=json.dumps(st).encode(), headers={"Content-Type": "application/json"}, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=0.5) as r:
                return json.load(r)
        except Exception:
            return {}

    print(f"model {a.model or '(newest)'}\nwatching Gudsen MOZA R9 Base\ngamepad 'laptrace RL driver' via pad daemon at 127.0.0.1:8429.")
    log = Log(a.run_log, dict(mode="drive", model=a.model, calib=None))
    armed_at = None
    was_arming = False
    driving_at = None
    reason = None
    waits = ["the car is in the pits: drive out and onto the racing line first",
             "the car is at 23 km/h: roll at 40 km/h or more on the racing line first",
             "hands off the wheel and pedals (axis 0 on Gudsen MOZA R9 Base)"]
    shown = None
    t = 0.0
    while True:
        if stop:
            reason = stop[0]
            break
        now = time.monotonic()
        st = dict(state="waiting", combo=COMBO, speed_kmh=0.0)
        if armed_at is not None and driving_at is None:
            w = waits[min(int((now - armed_at) / 3), len(waits) - 1)] if now - armed_at < 9 else None
            if w:
                st.update(waiting=w, speed_kmh=12.0)
                if w != shown:
                    print(f"waiting: {w}")
                    shown = w
            else:
                driving_at = now
                print(f"driving ({COMBO}, at most {a.max_s:.0f} s)")
        if driving_at is not None:
            t = now - driving_at
            if a.pit_start:
                st["phase"] = "pit exit" if t < 8 else "handover" if t < 9 else "rl"
            st.update(state="driving", speed_kmh=95 + 20 * math.sin(t / 3), steer=round(0.2 * math.sin(t), 3), gas=0.85, brake=0.0,
                      station_m=round(820 + 30 * t, 1), offset_m=round(0.3 * math.sin(t / 2), 2), calib="none")
            s_ = 0.2 * math.sin(t)
            log.frame(**place((820 + 30 * t) % LINE_M), v=st["speed_kmh"], cs=s_, cg=0.85, cb=0.0, ps=s_, pg=0.85, pb=0.0,
                      gs=game_of(0.2 * math.sin(t - 0.1)), gg=0.85, gb=0.0, e=1, **({"ph": st["phase"]} if a.pit_start else {}))
        elif armed_at is not None:
            log.frame(**place(800.0), v=st["speed_kmh"], gs=0.0, gg=0.2, gb=0.0, e=0)
        r = beat(st)
        if r and not r.get("armed") and not r.get("reason"):
            was_arming = True
        if was_arming and armed_at is None and r and not r.get("armed") and r.get("reason"):
            reason = f"switch off: {r['reason']}"
            break
        if r.get("armed") and armed_at is None:
            armed_at = now
        elif armed_at is not None and not r.get("armed"):
            reason = f"switch off: {r.get('reason') or 'disarmed'}"
            break
        sleep(0.2)
    beat(dict(state="disarmed", reason=reason, combo=COMBO))
    log.end(reason)
    print(f"disarmed after {int(t * 30)} frames driven: {reason}")
    print(f"released (the pad daemon keeps the gamepad). {reason}")
