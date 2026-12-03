"""Export the RL driver's lap as a laptrace ghost (#98).

Reads a saved phase-3 run (the dataset, the imitation weights, the PPO policy
`<combo>.rl.pt` with its envelope in `<combo>.rl.json`, and the DB copy they
were trained on), drives the policy deterministically in the lap environment
from the evaluation start for two laps' worth of track, and cuts one flying lap
from start line to start line. A run that leaves the track before completing
one (a DNF) is exported up to the off, marked `dnf`.

The lap is written in laptrace's own sample shape (`recorder::FIELDS` as named
columns: t_ms, pos, speed_kmh, gas, brake, steer, gear, rpm, x, y, z), so the
server's POST /api/ghosts (or `cargo run --example import_ghost -- file.json`)
stores it as an ordinary lap labelled "RL driver".

  pos   the game's normalised lap position, mapped from metres along the
        reference line through the driver's best lap (which has both)
  x, z  the reference line plus the car's offset (left = + offset)
  y     the driver's best lap's height at the same point (the environment is flat)
  gear  0: the environment has no gears

Usage (on the game PC, from ml/):
  $PY -m laptrace_ml.export_ghost --models ~/laptrace-ml/models/2026-12-02
"""

from __future__ import annotations

import argparse
import json
import sqlite3
from pathlib import Path

import numpy as np
import torch

from . import simlap
from .data import COL, decode_samples
from .env import DT, Track, drive_lap
from .rl import Actor
from .train import GRU, pick_device

FORMAT = "laptrace-ghost/1"


def line_frame(track: Track, s: np.ndarray):
    """Reference point and left normal at (fractional, unwrapped) metres `s`."""
    x = np.mod(s, track.length)
    i0 = np.floor(x).astype(int) % track.n
    i1 = (i0 + 1) % track.n
    w = (x - np.floor(x))[:, None]
    p = track.p[i0] * (1 - w) + track.p[i1] * w
    left = track.left[i0] * (1 - w) + track.left[i1] * w
    left /= np.linalg.norm(left, axis=1, keepdims=True)
    return p, left


def best_lap_columns(conn, track: Track):
    """The driver's best lap of the dataset: station (unwrapped metres, rising), pos
    (unwrapped laps), y, and the lap's stored track length."""
    b = track.laps[track.best_k]
    lap_id = b["meta"]["id"]
    blob, tl = conn.execute("select samples, track_length_m from laps where id=?", (lap_id,)).fetchone()
    raw = decode_samples(blob)
    t = raw[:, COL["t_ms"]] / 1000.0
    ok = np.concatenate([[True], np.diff(t) > 0])
    raw, t = raw[ok], t[ok]
    t_res = b["t"] + t[0]  # data.lap_features: t = tu - tu[0], tu from the raw t
    pos = np.unwrap(raw[:, COL["pos"]] * 2 * np.pi) / (2 * np.pi)
    pos_r = np.interp(t_res, t, pos)
    y_r = np.interp(t_res, t, raw[:, COL["y"]])
    st = np.maximum.accumulate(b["station"])
    return dict(id=lap_id, station=st, pos=pos_r, y=y_r, track_length_m=float(tl or 0), lap_ms=int(b["meta"]["lap_ms"]))


def cut_lap(traj: dict, s_line: float, length: float):
    """Indices and times of a start-line-to-start-line lap in a trajectory whose
    absolute station `s` rises from its start; or the run from the first line
    crossing (or the start) to the end, when no full lap was driven."""
    s = traj["s"]
    t = traj["t"]
    s0 = s[0] - (traj["station"][0])  # where the drive started
    c1 = s_line + np.ceil((s0 - s_line) / length) * length
    if c1 <= s0 + 1e-6:
        c1 += length
    c2 = c1 + length

    def crossing(c):
        k = int(np.searchsorted(s, c))
        if k >= len(s):
            return None
        if k == 0:
            return 0, t[0]
        f = (c - s[k - 1]) / max(s[k] - s[k - 1], 1e-9)
        return k, t[k - 1] + f * (t[k] - t[k - 1])

    a, b = crossing(c1), crossing(c2)
    if a and b:
        return dict(i0=a[0], i1=b[0], t0=a[1], t1=b[1], c1=c1, dnf=False)
    if a and not traj["off"] and not b:
        return None  # ran out of steps without an off: should not happen
    i0, t0, c = (a[0], a[1], c1) if a else (0, 0.0, c1 - length)
    return dict(i0=i0, i1=len(s), t0=t0, t1=float(t[-1]), c1=c, dnf=True)


def ghost(track: Track, traj: dict, cut: dict, best: dict, info: dict, model: dict) -> dict:
    i0, i1 = cut["i0"], cut["i1"]
    t = np.concatenate([[cut["t0"]], traj["t"][i0:i1]])
    s = np.concatenate([[cut["c1"] if not cut["dnf"] or i0 > 0 else traj["s"][0]], traj["s"][i0:i1]])
    take = lambda k: np.concatenate([[traj[k][max(i0 - 1, 0)]], traj[k][i0:i1]])
    off, v, steer, gas, brake = (take(k) for k in ("offset", "v", "steer", "gas", "brake"))
    if not cut["dnf"]:
        # End exactly on the line: the last point at the second crossing.
        t = np.append(t, cut["t1"])
        s = np.append(s, cut["c1"] + track.length)
        off, v, steer, gas, brake = (np.append(a, a[-1]) for a in (off, v, steer, gas, brake))
    u = s - cut["c1"]  # metres from the start line
    p, left = line_frame(track, s)
    xz = p + left * off[:, None]
    q = best["station"][0] + u
    pos = np.interp(q, best["station"], best["pos"], left=np.nan, right=np.nan)
    lin = best["pos"][0] + u / track.length  # outside the driver's lap: linear along the line
    pos = np.where(np.isnan(pos), lin, pos)
    pos = np.mod(pos - np.floor(best["pos"][0]), 1.0)
    y = np.interp(q, best["station"], best["y"])
    t_ms = (t - t[0]) * 1000.0
    lap_ms = None if cut["dnf"] else int(round((cut["t1"] - cut["t0"]) * 1000))
    r = lambda a, d=3: [round(float(x), d) for x in a]
    return dict(
        format=FORMAT,
        label="RL driver",
        game=info["game"], track=info["track"], layout=info["layout"], car=info["car"],
        track_length_m=best["track_length_m"] or track.length,
        lap_ms=lap_ms,
        dnf=bool(cut["dnf"]),
        off_at_m=round(float(u[-1]), 1) if cut["dnf"] else None,
        model=model,
        samples=dict(
            t_ms=r(t_ms, 1), pos=r(pos, 6), speed_kmh=r(v * 3.6, 2),
            gas=r(gas, 4), brake=r(brake, 4), steer=r(steer, 5),
            gear=[0.0] * len(t), rpm=[0.0] * len(t),
            x=r(xz[:, 0], 3), y=r(y, 3), z=r(xz[:, 1], 3),
        ),
    )


def export(models: Path, out: Path, gpu: str, combos: list[str] | None = None) -> list[dict]:
    work = models / "work"
    data, imit, rl = work / "data", work / "runs" / "seed0", work / "rl"
    db = models / "laptrace-copy.db"
    dev = pick_device(gpu)
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    out.mkdir(parents=True, exist_ok=True)
    done = []
    for combo in combos or json.loads((data / "manifest.json").read_text()):
        rj = json.loads((rl / f"{combo}.rl.json").read_text())
        env = simlap.Envelope.from_json(rj["envelope"])
        track = Track(data, combo, env)
        ck = torch.load(rl / f"{combo}.rl.pt", map_location=dev, weights_only=False)
        actor = Actor(GRU(ck["d_in"])).to(dev)
        actor.load_state_dict(ck["actor"])
        actor.eval()
        norm = ck["norm"]
        det = lambda x: actor(x)
        best = best_lap_columns(conn, track)
        # The line's start-line station: where the driver's best lap begins.
        s_line = float(best["station"][0] % track.length)
        with torch.no_grad():
            check, check_s = drive_lap(track, norm, det, dev)  # the evaluation lap, as during training
            traj, _ = drive_lap(track, norm, det, dev, distance=2 * track.length + 50, max_factor=2.5)
        cut = cut_lap(traj, s_line, track.length)
        if cut is None:
            print(f"{combo}: no lap and no off?")
            continue
        model = dict(
            kind="ppo", combo=combo, policy=str(rl / f"{combo}.rl.pt"), imitation=str(imit / f"{combo}.gru.pt"),
            best_update=rj.get("best_update"), eval_lap_s=check_s, train_best_lap_s=rj.get("best_lap_s"),
            driver_best_lap_id=best["id"], driver_best_ms=best["lap_ms"], rate_hz=round(1 / DT),
            note="lap environment of #98 phase 3: point mass on the reference line, simlap's learnt limits; no gears",
        )
        g = ghost(track, traj, cut, best, track.info, model)
        path = out / f"{combo}.ghost.json"
        path.write_text(json.dumps(g))
        what = f"lap {g['lap_ms'] / 1000:.3f} s" if not g["dnf"] else f"DNF, off at {g['off_at_m']:.0f} m"
        print(f"{combo}: {what} ({len(g['samples']['t_ms'])} samples), evaluation lap {check_s}, training's best {rj.get('best_lap_s')} -> {path}")
        done.append(dict(combo=combo, path=str(path), lap_ms=g["lap_ms"], dnf=g["dnf"], off_at_m=g["off_at_m"], eval_lap_s=check_s))
    (out / "index.json").write_text(json.dumps(done, indent=1))
    return done


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--models", type=Path, required=True, help="a saved run: laptrace-copy.db and work/{data,runs/seed0,rl}")
    ap.add_argument("--out", type=Path, help="default: <models>/ghosts")
    ap.add_argument("--combo", action="append")
    ap.add_argument("--gpu", default="3070")
    a = ap.parse_args()
    export(a.models, a.out or a.models / "ghosts", a.gpu, a.combo)


if __name__ == "__main__":
    main()
