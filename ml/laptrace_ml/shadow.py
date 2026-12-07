"""RL driver shadow mode (#241): what the policy would have done while you drive.

Runs the phase-3 policy on the telemetry of YOUR driving, exactly as `drive.py`
does (same Observer, same Policy, same model selection, models.py #220), and
logs its steer/gas/brake next to yours. It never sends anything to the game:

  * `forbid_pad()` runs first in every entry point. It blocks the `evdev`
    module (the only way to make the uinput pad), replaces drive.py's pad
    sinks with ones that raise, refuses any UDP send or connect to the pad
    daemon's port, and refuses opening /dev/uinput. A refused attempt raises
    `PadForbidden` and is counted.
  * Shadow mode has no sink at all: the policy's outputs only go to the log.

The server reads the log (crates/server/src/rlshadow.rs) and shows per corner
where the policy differs (brake point, throttle, steering), and whether its
commands look sane on the real car.

Subcommands:
  live    read the server's /ws/live (read only) and log until stopped
  replay  recorded laps from a COPY of laptrace.db, played through the same path

Log (JSON lines): a header; frames {t, w, lap, pos, v, x, z, st, off, gs, gg, gb,
cs, cg, cb, bad?}; `lap` lines (replay: the DB lap id; live: the lap the game
just finished, with the wall time to match it to the DB); an end line.
"""

from __future__ import annotations

import argparse
import builtins
import importlib.abc
import json
import math
import os
import signal
import socket
import sqlite3
import sys
import time
import urllib.request
from dataclasses import dataclass
from pathlib import Path

import numpy as np

from . import drive as D
from .data import COL, RATE_HZ, combo_id

# A gap in the feed longer than this restarts the policy's memory.
GAP_S = 0.5


# ---------------------------------------------------------------- no pad, ever


class PadForbidden(RuntimeError):
    pass


@dataclass
class Guard:
    refused: int = 0

    def refuse(self, what: str):
        self.refused += 1
        raise PadForbidden(f"shadow mode: {what} refused (no pad writes)")


GUARD: Guard | None = None


class _NoEvdev(importlib.abc.MetaPathFinder):
    def find_spec(self, name, path=None, target=None):
        if name == "evdev" or name.startswith("evdev."):
            GUARD.refuse(f"import {name}")
        return None


def _pad_port() -> int:
    return int(D.PAD_ADDR[1])


def _is_pad(addr) -> bool:
    return isinstance(addr, tuple) and len(addr) >= 2 and addr[1] == _pad_port()


def forbid_pad() -> Guard:
    """Make every route to the virtual pad fail in this process. Idempotent."""
    global GUARD
    if GUARD is not None:
        return GUARD
    g = GUARD = Guard()
    for k in [m for m in sys.modules if m == "evdev" or m.startswith("evdev.")]:
        del sys.modules[k]
    sys.meta_path.insert(0, _NoEvdev())

    def refuse(what):
        def f(*a, **k):
            g.refuse(what)
        return f

    D.UinputSink = refuse("the uinput pad")  # type: ignore[assignment]
    D.PadClient = refuse("the pad daemon client")  # type: ignore[assignment]
    D.open_sink = refuse("open_sink")  # type: ignore[assignment]
    D.cmd_pad = refuse("drive pad")  # type: ignore[assignment]
    D.bind_axis = refuse("bind")  # type: ignore[assignment]

    S = socket.socket
    send0, sendto0, connect0 = S.send, S.sendto, S.connect

    def sendto(self, data, *a):
        if a and _is_pad(a[-1]):
            g.refuse(f"UDP to the pad port {_pad_port()}")
        return sendto0(self, data, *a)

    def connect(self, addr):
        if _is_pad(addr):
            g.refuse(f"connect to the pad port {_pad_port()}")
        return connect0(self, addr)

    S.sendto, S.connect = sendto, connect  # type: ignore[method-assign]
    _ = send0  # a connected socket can only exist after connect(), refused above

    open0, osopen0 = builtins.open, os.open

    def is_uinput(p) -> bool:
        try:
            return "uinput" in os.fspath(p)
        except TypeError:
            return False

    def open_(file, *a, **k):
        if is_uinput(file):
            g.refuse(f"open {file}")
        return open0(file, *a, **k)

    def osopen(path, *a, **k):
        if is_uinput(path):
            g.refuse(f"open {path}")
        return osopen0(path, *a, **k)

    builtins.open, os.open = open_, osopen  # type: ignore[assignment]
    return g


# ---------------------------------------------------------------- the log


def _r(v, n=3):
    return None if v is None or not math.isfinite(v) else round(float(v), n)


class ShadowLog:
    def __init__(self, path: Path | None, header: dict, clock=time.monotonic):
        self.path, self.clock, self.t0 = path, clock, clock()
        self.n = 0
        self.laps = 0
        self.f = None
        if path:
            path.parent.mkdir(parents=True, exist_ok=True)
            self.f = open(path, "a", encoding="utf-8")
        self.rows: list[dict] = []  # kept when there is no file (tests)
        self._write(dict(kind="header", started=time.time(), **header))

    def _write(self, d: dict):
        if self.f:
            self.f.write(json.dumps(d, separators=(",", ":")) + "\n")
            if self.n % 30 == 0:
                self.f.flush()
        else:
            self.rows.append(d)

    def frame(self, t: float, w: float, lap: int, pos: float, f: D.Frame, o: D.Obs, out, bad: str | None):
        d = dict(t=_r(t - self.t0), w=_r(w), lap=lap, pos=_r(pos, 5), v=_r(f.speed_kmh, 2), x=_r(f.x, 2), z=_r(f.z, 2),
                 st=_r(o.station, 1), off=_r(o.offset), gs=_r(f.steer), gg=_r(f.gas), gb=_r(f.brake),
                 cs=_r(out[0]), cg=_r(out[1]), cb=_r(out[2]))
        if bad:
            d["bad"] = bad
        self.n += 1
        self._write(d)

    def lap(self, lap: int, **kw):
        self.laps += 1
        self._write(dict(kind="lap", lap=lap, **kw))

    def end(self, reason: str, **kw):
        self._write(dict(kind="end", reason=reason, frames=self.n, laps=self.laps, seconds=_r(self.clock() - self.t0, 1), **kw))
        if self.f:
            self.f.close()
            self.f = None


# ---------------------------------------------------------------- the shadow


class Shadow:
    """Your frames in, the policy's commands out, both logged. No sink."""

    def __init__(self, policy: D.Policy, log: ShadowLog):
        self.policy, self.log = policy, log
        self.obs = D.Observer(policy.line)
        self.prev: D.Frame | None = None
        self.fed = 0

    def feed(self, f: D.Frame, w: float, lap: int, pos: float):
        if f.status != 2 or f.in_pit:
            self.prev = None  # paused, replay, pits: start fresh after
            return None
        if self.prev is None or f.t - self.prev.t > GAP_S:
            self.obs = D.Observer(self.policy.line)
            self.policy.reset()
        o = self.obs.update(f.x, f.z, f.speed_kmh / 3.6, (f.yaw_rate, f.ay, f.ax))
        out = self.policy.step(o.raw, dyn=o.dyn)
        bad = D.frame_check(f, self.prev, o, self.policy.top_speed_ms)
        self.log.frame(f.t, w, lap, pos, f, o, out, bad)
        self.prev = f
        self.fed += 1
        return out


# ---------------------------------------------------------------- replay


def lap_rows(db: Path, laps: list[int] | None, combo: str | None, since: str | None, limit: int):
    if "/.local/share/laptrace/" in str(db.resolve()):
        raise SystemExit("refusing to read the live database: copy it first (see ml/README.md)")
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    q = "select id, game, track, layout, car, lap_ms, recorded_at, samples from laps where source='player' and kind in ('timed','partial','outlap')"
    if laps:
        rows = [conn.execute(q.replace(" and kind in ('timed','partial','outlap')", "") + " and id=?", (i,)).fetchone() for i in laps]
        missing = [i for i, r in zip(laps, rows) if r is None]
        if missing:
            raise SystemExit(f"no player lap {missing}")
    else:
        if not combo:
            raise SystemExit("give --laps, or --combo (with --since)")
        args: list = []
        if since:
            q += " and recorded_at >= ?"
            args.append(int(time.mktime(time.strptime(since, "%Y-%m-%d")) * 1000))
        rows = [r for r in conn.execute(q + " order by recorded_at", args) if combo_id(r[1], r[2], r[3], r[4]) == combo][-limit:]
    combos = {combo_id(r[1], r[2], r[3], r[4]) for r in rows}
    if len(combos) != 1:
        raise SystemExit(f"laps of {len(combos)} combos ({', '.join(sorted(combos)) or 'none'}): one combo per shadow run")
    return rows


def lap_frames(samples: np.ndarray, game, track, layout, car):
    """(snapshot, pos) at 30 Hz, as drive.lap_snapshots plus the lap position."""
    t = samples[:, COL["t_ms"]] / 1000.0
    ok = np.concatenate([[True], np.diff(t) > 0])
    s, t = samples[ok], t[ok]
    tu = np.arange(t[0], t[-1], 1.0 / RATE_HZ)
    pos = np.mod(np.interp(tu, t, np.unwrap(s[:, COL["pos"]] * 2 * math.pi) / (2 * math.pi)), 1.0)
    snaps = list(D.lap_snapshots(samples, game, track, layout, car))
    return snaps, pos[: len(snaps)], tu[: len(snaps)] - tu[0]


def run_replay(policy: D.Policy, rows, log: ShadowLog, clock: D.FakeClock | None = None) -> Shadow:
    from .data import decode_samples

    clock = clock or D.FakeClock()
    log.clock, log.t0 = clock, clock()  # t from the replay's own clock
    sh = Shadow(policy, log)
    for r in rows:
        lap_id, game, track, layout, car, lap_ms, rec_at, blob = r
        snaps, pos, tt = lap_frames(decode_samples(blob), game, track, layout, car)
        end_w = rec_at / 1000.0
        for s, p, ti in zip(snaps, pos, tt):
            clock.sleep(1.0 / RATE_HZ)
            f = D.frame_from_snapshot(s, clock())
            if f:
                sh.feed(f, end_w - (tt[-1] - ti), lap_id, float(p))
        log.lap(lap_id, lap_id=lap_id, lap_ms=lap_ms, w=_r(end_w))
        clock.sleep(1.0)  # a gap: the next lap starts fresh
    return sh


def default_log(dir_: Path, mode: str) -> Path:
    return dir_ / "mlshadow" / f"{time.strftime('%Y%m%dT%H%M%S', time.gmtime())}-{mode}.jsonl"


def header(mode: str, game, track, layout, car, combo, choice, data, policy, **kw) -> dict:
    return dict(mode=mode, game=game, track=track, layout=layout, car=car, combo=combo, model=str(choice.path), model_why=choice.why,
                data=str(data), line_m=round(policy.line.length, 1), pad="none (shadow: no pad writes)", **kw)


def cmd_replay(a, guard: Guard):
    from .models import select_model

    laps = [int(x) for x in a.laps.split(",")] if a.laps else None
    rows = lap_rows(a.db, laps, a.combo, a.since, a.limit)
    g, tr, la, car = rows[0][1:5]
    combo = combo_id(g, tr, la, car)
    choice = select_model(a.models, combo, a.model)
    data = a.data or D.find_data(choice.path, combo, a.models)
    policy = D.load_policy(choice.path, data, combo)
    path = a.log or default_log(a.db.parent, "replay")
    log = ShadowLog(path, header("replay", g, tr, la, car, combo, choice, data, policy, laps=[r[0] for r in rows]))
    sh = run_replay(policy, rows, log)
    log.end("replayed", pad_refused=guard.refused)
    print(json.dumps(dict(log=str(path), combo=combo, model=choice.why, laps=[r[0] for r in rows], frames=sh.fed, pad_refused=guard.refused)))


class SnapSource(D.WsSource):
    """drive.WsSource, also handing back the raw snapshot (lap count, position)."""

    def next_snap(self, timeout: float):
        with self.cv:
            self.cv.wait_for(lambda: self.n > self.seen, timeout)
            if self.n <= self.seen or self.latest is None:
                return None, None
            n, snap, t = self.latest
            self.seen = n
        return D.frame_from_snapshot(snap, t), snap


def cmd_live(a, guard: Guard):
    from .models import select_model

    snap = json.load(urllib.request.urlopen(a.server.rstrip("/") + "/api/live", timeout=3))
    f = D.frame_from_snapshot(snap, 0.0)
    combo = a.combo or (f.combo if f else None)
    if not combo:
        raise SystemExit("the game is not sending telemetry: start a session first, or pass --combo")
    if f and f.combo and combo != f.combo:
        raise SystemExit(f"refusing: --combo {combo}, but the game is at {f.combo}")
    choice = select_model(a.models, combo, a.model)
    data = a.data or D.find_data(choice.path, combo, a.models)
    policy = D.load_policy(choice.path, data, combo)
    st = snap.get("statics") or {}
    path = a.log or default_log(Path.home() / ".local/share/laptrace", "live")
    log = ShadowLog(path, header("live", snap.get("game") or "ac", st.get("track", ""), st.get("track_config", ""), st.get("car", ""),
                                 combo, choice, data, policy))
    print(f"shadow: model {choice.why}\nlog {path}\nno pad: nothing is sent to the game. Stop to end.")
    why = []
    signal.signal(signal.SIGINT, lambda *_: why.append("stopped"))
    signal.signal(signal.SIGTERM, lambda *_: why.append("stopped"))
    src = SnapSource(a.server)
    sh = Shadow(policy, log)
    lap, t_end = None, time.monotonic() + (a.max_s or math.inf)
    last_print = 0.0
    while not why and time.monotonic() < t_end:
        f, s = src.next_snap(0.2)
        if f is None or s is None:
            if src.error:
                why.append(f"telemetry ended: {src.error}")
            continue
        if f.combo and f.combo != combo:
            why.append(f"the game moved to {f.combo}")
            break
        g = s.get("graphics") or {}
        k = int(g.get("completed_laps", 0))
        if lap is not None and k > lap:
            log.lap(lap, w=_r(time.time()), lap_ms=int(g.get("last_ms", 0)))
            print(f"lap {lap} done ({g.get('last_time', '')})")
        lap = k
        out = sh.feed(f, time.time(), k, float(g.get("norm_pos", 0.0)))
        if out and f.t - last_print > 1.0:
            last_print = f.t
            print(f"you {f.steer:+.2f} {f.gas:.2f} {f.brake:.2f}   RL {out[0]:+.2f} {out[1]:.2f} {out[2]:.2f}")
    src.close()
    reason = why[0] if why else "time up"
    log.end(reason, pad_refused=guard.refused)
    print(f"shadow ended: {reason}")


def main(argv=None):
    guard = forbid_pad()  # before anything else: no pad, whatever follows
    ap = argparse.ArgumentParser(prog="shadow", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("live", "replay"):
        p = sub.add_parser(name)
        p.add_argument("--models", type=Path, default=D.DEFAULT_MODELS)
        p.add_argument("--model", type=Path, help="a <combo>.rl.pt (default: the newest finished one)")
        p.add_argument("--data", type=Path)
        p.add_argument("--combo")
        p.add_argument("--log", type=Path, help="the JSON-lines log")
        if name == "live":
            p.add_argument("--server", default="http://localhost:8420")
            p.add_argument("--max-s", type=float, default=0.0, help="stop after this long (0 = until stopped)")
        else:
            p.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db")
            p.add_argument("--laps", help="lap ids, comma separated")
            p.add_argument("--since", help="with --combo: laps from this day (YYYY-MM-DD)")
            p.add_argument("--limit", type=int, default=20)
    a = ap.parse_args(argv)
    (cmd_live if a.cmd == "live" else cmd_replay)(a, guard)


if __name__ == "__main__":
    main()
