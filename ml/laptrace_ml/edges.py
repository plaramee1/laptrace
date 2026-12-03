"""Real track edges for the lap environment (#98, sim2).

AC: the server's GET /api/track-edges already reads the game's AI line files
(fast_lane.ai with its left/right widths); data.py fetches it, nothing here.

EVO: the server only has an approximation (a fixed +-5 m around the driven
line). The game's own data is in `content.kspkg` (read-only, never written):

  content\\tracks\\<track>\\layouts\\layout_<layout>.ideal_line.aisplinedata
      protobuf {1: {1: [node {1: {1 x, 2 y, 3 z}, 2 metres, 3 index}], 2 length}}
      -- the AI's racing line, ~1.7 m between nodes.
  content\\tracks\\<track>\\layouts\\layout_<layout>.trackcontrolpoints
      protobuf {1: [point {1: position, 2: direction, 3: distance to one edge,
      5: to the other, 4/6: the same clamped to half a car width, 7: corner
      radius (signed, +-10000 = straight), 9: metres from the previous point,
      10: lap fraction, ...}]}
      -- ~60 points on that ideal line, ~75 m apart, each with how far the
      track goes to either side.

The control points sit on the ideal line (0.00 m off it on Kyalami). Field 3
is the driver's left edge, field 5 the right: with that, 0.3 % of the driver's
valid-lap samples at Kyalami are past an edge (at most 0.67 m); the other way
round, 37 %. Between points the two widths
are interpolated linearly along the line, so an edge is exact at the points
and approximate between them. Written in /api/track-edges' shape
(center/left/right) with approx=false and `source`, into the dataset dir as
`<combo>.edges.json` -- data.py uses an existing file instead of asking the
server.

If no package or no control points are found, the fallback is the driver's own
lap spread: the reference line is the mean of his laps, and each edge is the
furthest any of his valid laps went that side (over +-20 m of track, the
widest lap) plus MARGIN_M. `source` says which.

Usage (on the game PC, from ml/), before data.py:
  $PY -m laptrace_ml.edges --db COPY.db --out WORK/data
"""

from __future__ import annotations

import argparse
import json
import os
import sqlite3
import struct
from pathlib import Path

import numpy as np

from . import data as D

# The game package: LAPTRACE_EVO_DIR (the game's install folder, as for the server), else the
# default Steam library.
# TODO(#254): auto-detect
EVO_PACKAGE = Path(os.environ.get("LAPTRACE_EVO_DIR") or Path.home() / ".local/share/Steam/steamapps/common/Assetto Corsa EVO") / "content.kspkg"
TABLE_SIZES = (0x200_0000, 0x400_0000, 0x800_0000, 0x1000_0000)
MARGIN_M = 1.0
SPREAD_WINDOW_M = 20


# ---------------------------------------------------------------- the package (read only)


class Package:
    """content.kspkg: the file table is the last 32/64/128/256 MiB, XORed with
    the file's last 8 bytes (see crates/server/src/evocontent.rs)."""

    def __init__(self, path: Path):
        self.path = Path(path)
        self.f = open(self.path, "rb")
        size = os.path.getsize(self.path)
        self.f.seek(size - 8)
        self.key = self.f.read(8)
        self.entries = {}
        for ts in TABLE_SIZES:
            if ts > size:
                continue
            self.f.seek(size - ts)
            first = self._xor(self.f.read(0x100))
            if self._entry(first, size - ts) is None:
                continue
            self.f.seek(size - ts)
            t = self._xor(self.f.read(ts))
            for i in range(0, ts, 0x100):
                e = t[i : i + 0x100]
                if struct.unpack_from("<Q", e, 0xE8)[0] == 0:
                    break
                en = self._entry(e, size - ts)
                if en:
                    self.entries[en[0].lower().replace("/", "\\")] = en
            return
        raise ValueError(f"{path}: no file table found")

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.f.close()

    def _xor(self, b: bytes, start: int = 0) -> bytes:
        k = np.frombuffer(self.key, np.uint8)
        a = np.frombuffer(b, np.uint8)
        idx = (np.arange(len(a)) + start) & 7
        return (a ^ k[idx]).tobytes()

    @staticmethod
    def _entry(e: bytes, table_start: int):
        n = struct.unpack_from("<H", e, 0xE6)[0]
        if not n or n > 0xE0 or struct.unpack_from("<Q", e, 0xE8)[0] == 0:
            return None
        try:
            p = e[:n].decode("ascii")
        except UnicodeDecodeError:
            return None
        flags = struct.unpack_from("<H", e, 0xE4)[0]
        size, off = struct.unpack_from("<QQ", e, 0xF0)
        return (p, flags, size, off) if off + size <= table_start else None

    def read(self, path: str) -> bytes | None:
        en = self.entries.get(path.lower().replace("/", "\\"))
        if not en or en[1] & 1:
            return None
        self.f.seek(en[3])
        b = self.f.read(en[2])
        return self._xor(b) if en[1] & 0x100 else b


def _varint(b: bytes, i: int):
    r = s = 0
    while True:
        c = b[i]
        i += 1
        r |= (c & 0x7F) << s
        s += 7
        if c < 0x80:
            return r, i


def pb_fields(b: bytes) -> list[tuple[int, object]]:
    """A protobuf message as (field, value): varints as int, fixed32 as float, bytes as bytes."""
    i, out = 0, []
    while i < len(b):
        k, i = _varint(b, i)
        f, w = k >> 3, k & 7
        if w == 0:
            v, i = _varint(b, i)
        elif w == 5:
            v = struct.unpack_from("<f", b, i)[0]
            i += 4
        elif w == 1:
            v = struct.unpack_from("<d", b, i)[0]
            i += 8
        elif w == 2:
            n, i = _varint(b, i)
            v = b[i : i + n]
            i += n
        else:
            raise ValueError(f"wire type {w}")
        out.append((f, v))
    return out


def _vec3(b: bytes) -> np.ndarray:
    d = dict(pb_fields(b))
    return np.array([d.get(1, 0.0), d.get(2, 0.0), d.get(3, 0.0)], float)


def ideal_line(raw: bytes) -> np.ndarray:
    """(n, 3) x, y, z of the AI ideal line."""
    top = dict(pb_fields(raw))
    nodes = [dict(pb_fields(v)) for f, v in pb_fields(top[1]) if f == 1]
    return np.array([_vec3(n[1]) for n in nodes])


def control_points(raw: bytes) -> list[dict]:
    out = []
    for f, v in pb_fields(raw):
        if f != 1:
            continue
        d = dict(pb_fields(v))
        out.append(dict(p=_vec3(d[1]), dir=_vec3(d[2]), w3=float(d.get(3, 0.0)), w5=float(d.get(5, 0.0)), radius=float(d.get(7, 0.0)), frac=float(d.get(10, 0.0))))
    return out


# ---------------------------------------------------------------- edges


def _closed_resample(xz: np.ndarray) -> np.ndarray:
    return D.resample_closed(xz, D.REF_STEP_M)


def _frame(p: np.ndarray):
    t = np.roll(p, -1, axis=0) - np.roll(p, 1, axis=0)
    t /= np.linalg.norm(t, axis=1, keepdims=True)
    left = np.stack([t[:, 1], -t[:, 0]], axis=1)  # AC/EVO world: driver's left of (fx, fz) is (fz, -fx)
    h = np.unwrap(np.arctan2(t[:, 1], t[:, 0]))
    curv = -D.smooth_circ(np.gradient(h), 10)  # + = left-hand corner, as data.RefLine
    return t, left, curv


def evo_edges(pkg: Package, track: str, layout: str) -> dict | None:
    """Edges from EVO's own track files, or None when they are not in the package."""
    base = f"content\\tracks\\{track}\\layouts\\layout_{layout}"
    raw_line, raw_cp = pkg.read(base + ".ideal_line.aisplinedata"), pkg.read(base + ".trackcontrolpoints")
    if raw_line is None or raw_cp is None:
        return None
    line = ideal_line(raw_line)
    cps = control_points(raw_cp)
    if len(line) < 100 or len(cps) < 8:
        return None
    p = _closed_resample(line[:, [0, 2]])
    n = len(p)
    _, left, _ = _frame(p)
    # Each control point's place on the resampled line.
    idx = np.array([int(((p - c["p"][[0, 2]]) ** 2).sum(1).argmin()) for c in cps])
    gap = np.array([float(np.sqrt(((p[i] - c["p"][[0, 2]]) ** 2).sum())) for i, c in zip(idx, cps)])
    # Field 3 is the driver's left: checked on Kyalami against the driver's 11 valid laps
    # (field 3 left: 0.3 % of samples past an edge, at most 0.67 m; field 5 left: 37 %).
    wl = np.array([c["w3"] for c in cps])
    wr = np.array([c["w5"] for c in cps])
    order = np.argsort(idx)
    xi, wl, wr = idx[order].astype(float), wl[order], wr[order]
    grid = np.arange(n, dtype=float)
    WL = np.interp(grid, xi, wl, period=n)
    WR = np.interp(grid, xi, wr, period=n)
    L = p + left * WL[:, None]
    R = p - left * WR[:, None]
    return dict(center=p.tolist(), left=L.tolist(), right=R.tolist(), approx=False, length=float(n * D.REF_STEP_M),
                source="evo content.kspkg: layout ideal line + trackcontrolpoints widths",
                control_points=len(cps), cp_max_gap_m=round(float(gap.max()), 3),
                width_m=[round(float((WL + WR).min()), 2), round(float(np.median(WL + WR)), 2), round(float((WL + WR).max()), 2)])


def spread_edges(laps: list[dict]) -> dict:
    """Fallback: the mean of the driver's laps as the line, his widest valid lap each side plus MARGIN_M."""
    ref = D.RefLine(D.mean_path(laps), "mean of these laps")
    lo, hi = np.full(ref.n, np.inf), np.full(ref.n, -np.inf)
    for l in laps:
        if not l["valid"]:
            continue
        f = D.lap_features(l, ref)
        i = np.round(f["station"]).astype(int) % ref.n
        np.minimum.at(lo, i, f["state"][:, 1])
        np.maximum.at(hi, i, f["state"][:, 1])
    got = np.isfinite(lo)
    idx = np.arange(ref.n)
    lo = np.interp(idx, idx[got], lo[got], period=ref.n)
    hi = np.interp(idx, idx[got], hi[got], period=ref.n)
    w = SPREAD_WINDOW_M
    ext = lambda a, fn: np.array([fn(np.take(a, range(k - w, k + w + 1), mode="wrap")) for k in range(ref.n)])
    WL = np.maximum(ext(hi, np.max), 0) + MARGIN_M
    WR = np.maximum(-ext(lo, np.min), 0) + MARGIN_M
    return dict(center=ref.p.tolist(), left=(ref.p + ref.left * WL[:, None]).tolist(), right=(ref.p - ref.left * WR[:, None]).tolist(),
                approx=False, length=ref.length, source=f"the driver's lap spread (widest valid lap each side + {MARGIN_M} m)",
                width_m=[round(float((WL + WR).min()), 2), round(float(np.median(WL + WR)), 2), round(float((WL + WR).max()), 2)])


def build(db: Path, out: Path, n_combos: int = 3, package: Path = EVO_PACKAGE) -> list[dict]:
    """Write <combo>.edges.json for the EVO combos data.py will pick (AC keeps the server's AI-line edges)."""
    out.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    pkg = None
    done = []
    for game, track, layout, car, _ in D.top_combos(conn, n_combos):
        if game != "evo":
            continue
        cid = D.combo_id(game, track, layout, car)
        e = None
        if package.exists():
            pkg = pkg or Package(package)
            e = evo_edges(pkg, track, layout)
        if e is None:
            e = spread_edges(D.load_laps(conn, game, track, layout, car))
        (out / f"{cid}.edges.json").write_text(json.dumps(e))
        meta = {k: v for k, v in e.items() if k not in ("center", "left", "right")}
        print(f"{cid}: {meta}")
        done.append(dict(combo=cid, **meta))
    (out / "edges_sources.json").write_text(json.dumps(done, indent=1))
    return done


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db")
    ap.add_argument("--out", type=Path, required=True, help="the dataset dir data.py will write")
    ap.add_argument("--combos", type=int, default=3)
    ap.add_argument("--package", type=Path, default=EVO_PACKAGE)
    a = ap.parse_args()
    build(a.db, a.out, a.combos, a.package)


if __name__ == "__main__":
    main()
