"""Check the Python port (simlap.py) against the Rust simlap.rs on the same data.

For each combo: the port runs `compute` on a COPY of the database, and the Rust
answer comes from a laptrace server's GET /api/laps/{id}/sim and
/api/laps/{id}/sim/samples (read only) for the same car/track. Compared: laps
used, line kind, the envelope tables and friction exponent, the lap time, and
the speed at every point of the simulated lap. Writes simlap_check.json.

The server must read the same laps as the copy: point --server at a test
server started on the copy (or at the live one if no lap was added since the
copy was taken — `laps_used` is compared first and a mismatch is reported).
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import urllib.request
from pathlib import Path

import numpy as np

from . import simlap


def get(url):
    with urllib.request.urlopen(url, timeout=120) as r:
        return json.load(r)


def check_combo(conn, server, info, edges):
    ai = edges["center"] if edges and not edges.get("approx") else None
    res = simlap.compute(conn, info["game"], info["track"], info["layout"], info["car"], ai)
    rust = get(f"{server}/api/laps/{res.pb_id}/sim")
    samples = get(f"{server}/api/laps/{res.pb_id}/sim/samples")
    re = rust["envelope"]
    env_diff = {k: float(np.max(np.abs(np.array(re[k]) - getattr(res.env, k)))) for k in ("lat", "brake", "accel")}
    v_rust = np.array(samples["speed_kmh"][:-1]) / 3.6
    v_py = res.sim.v
    out = dict(
        combo=info["combo"],
        lap_id=res.pb_id,
        laps_used=dict(rust=rust["laps_used"], py=res.laps_used),
        line=dict(rust=rust["line"], py=res.line_kind),
        lap_ms=dict(rust=rust["lap_ms"], py=round(res.sim.lap_s * 1000)),
        pb_ms=dict(rust=rust["pb_ms"], py=res.pb_ms),
        vmax=dict(rust=re["vmax"], py=float(res.env.vmax)),
        combine=dict(rust=re["combine"], py=float(res.env.combine)),
        envelope_max_abs_diff=env_diff,
        points=dict(rust=len(v_rust), py=len(v_py)),
    )
    if len(v_rust) == len(v_py):
        out["speed_max_abs_diff_kmh"] = float(np.max(np.abs(v_rust - v_py)) * 3.6)
        out["speed_mean_abs_diff_kmh"] = float(np.mean(np.abs(v_rust - v_py)) * 3.6)
    out["ok"] = bool(
        out["laps_used"]["rust"] == out["laps_used"]["py"]
        and out["line"]["rust"] == out["line"]["py"]
        and abs(out["lap_ms"]["rust"] - out["lap_ms"]["py"]) <= 2
        and max(env_diff.values()) < 0.01
        and out.get("speed_max_abs_diff_kmh", 99) < 0.1
    )
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db")
    ap.add_argument("--data", type=Path, required=True, help="the dataset directory (combos, cached edges)")
    ap.add_argument("--server", default="http://localhost:8420", help="laptrace server (GET only)")
    ap.add_argument("--out", type=Path, required=True)
    a = ap.parse_args()
    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    results = []
    for combo in json.loads((a.data / "manifest.json").read_text()):
        info = json.loads((a.data / f"{combo}.json").read_text())
        ep = a.data / f"{combo}.edges.json"
        edges = json.loads(ep.read_text()) if ep.exists() else None
        r = check_combo(conn, a.server, info, edges)
        print(json.dumps(r))
        results.append(r)
    a.out.parent.mkdir(parents=True, exist_ok=True)
    a.out.write_text(json.dumps(results, indent=1))
    if not all(r["ok"] for r in results):
        raise SystemExit("port and Rust disagree (see above)")


if __name__ == "__main__":
    main()
