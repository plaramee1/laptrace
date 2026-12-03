#!/usr/bin/env python3
"""Print an AC EVO .ghost file (#207): header, frame count, rate, and a few frames.

Read-only. Layout: docs/evo-ghost.md (and crates/server/src/evoghost.rs).

    python3 -I tools/evo-ghost/ghost_dump.py "<Saved Games>/ACE/GhostCar/ACEVO__ks_..._....ghost" [--all] [--csv out.csv]
"""
import argparse
import math
import struct
import sys

MARKER = 0x7B


def half(h):
    return struct.unpack("<e", struct.pack("<H", h))[0]


def read(b):
    i = 0

    def take(n):
        nonlocal i
        if i + n > len(b):
            raise ValueError(f"truncated at byte {i}")
        s = b[i:i + n]
        i += n
        return s

    def u32():
        return struct.unpack("<I", take(4))[0]

    version = struct.unpack("<H", take(2))[0]
    strs = []
    for _ in range(2):
        n = u32()
        if n > 1000:
            raise ValueError(f"string of {n} bytes (the game reads at most 1000)")
        strs.append(take(n).decode("utf-8", "replace"))
    lap_ms = u32()
    duration = struct.unpack("<d", take(8))[0]
    if u32() != MARKER:
        raise ValueError("corrupted header")
    count = u32()
    frames = []
    for _ in range(count):
        x, y, z, r0, r1, r2, st, gas, brk, pad, flags, t = struct.unpack("<3f3H4BHd", take(32))
        frames.append(dict(x=x, y=y, z=z, yaw=-half(r0), pitch=half(r1), roll=half(r2),
                           steer=-1 + 2 * st / 255, gas=gas / 255, brake=brk / 255, pad=pad, flags=flags, t=t))
    if u32() != MARKER:
        raise ValueError("corrupted frames")
    return dict(version=version, a=strs[0], b=strs[1], lap_ms=lap_ms, duration_s=duration, frames=frames, trailing=len(b) - i)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("path")
    ap.add_argument("--all", action="store_true", help="print every frame")
    ap.add_argument("--csv", help="write every frame to this CSV")
    a = ap.parse_args()
    g = read(open(a.path, "rb").read())
    f = g["frames"]
    print(f"version {g['version']}  strings {g['a']!r} {g['b']!r}")
    print(f"lap {g['lap_ms']} ms  duration {g['duration_s']:.3f} s  frames {len(f)}  trailing bytes {g['trailing']}")
    if len(f) > 1:
        dts = sorted(b["t"] - a_["t"] for a_, b in zip(f, f[1:]))
        print(f"frame dt median {dts[len(dts) // 2] * 1000:.1f} ms  ->  {1 / dts[len(dts) // 2]:.1f} Hz")
        path = sum(math.dist((p["x"], p["y"], p["z"]), (q["x"], q["y"], q["z"])) for p, q in zip(f, f[1:]))
        print(f"path length {path:.0f} m")
        print("pad bytes seen:", sorted({x["pad"] for x in f})[:10], " flags seen:", sorted({x["flags"] for x in f})[:10])
    show = f if a.all else f[:5] + f[-3:]
    for x in show:
        print(f"t {x['t']:8.3f}  pos {x['x']:9.2f} {x['y']:8.2f} {x['z']:9.2f}  yaw {math.degrees(x['yaw']):7.1f}  pitch {math.degrees(x['pitch']):6.2f}  roll {math.degrees(x['roll']):6.2f}  steer {x['steer']:+.2f} gas {x['gas']:.2f} brake {x['brake']:.2f}")
    if a.csv:
        with open(a.csv, "w") as o:
            keys = list(f[0].keys()) if f else []
            o.write(",".join(keys) + "\n")
            for x in f:
                o.write(",".join(str(x[k]) for k in keys) + "\n")


if __name__ == "__main__":
    try:
        main()
    except ValueError as e:
        sys.exit(f"not a ghost file: {e}")
