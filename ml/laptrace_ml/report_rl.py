"""Phase-3 report: imitation vs RL vs the driver's best vs simlap's ideal lap, per combo and per corner.

Reads the dataset, the phase-1 imitation checkpoints, the RL checkpoints
(rl.py) and the port check (check_simlap.py), drives the laps in the
environment again (deterministic), and writes reports/<name>/report.md with
PNG plots and metrics.json.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import sqlite3
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np
import torch

from . import simlap
from .env import OFF_M, RATE_HZ, Track, TrackingDriver, drive_lap
from .evaluate import BRAKE_OFF, BRAKE_ON, corners
from .rl import Actor, load_imitation
from .train import pick_device

COLOR = {"driver": "#222222", "imitation": "#e8710a", "rl": "#1a73e8", "sim": "#34a853"}
BRAKE_HOLD_M = 8.0
TRACK_SCALE = 0.98  # the line-following check chases 98 % of simlap's speeds (at 100 % any tracking error is an off)
LABEL = {"driver": "Driver's best", "imitation": "imitation (phase 1)", "rl": "RL", "sim": "simlap ideal"}


def fmt(s):
    if s is None:
        return "DNF"
    m, r = divmod(s, 60)
    return f"{int(m)}:{r:06.3f}"


class Lap:
    """A closed lap as time and speed against the reference line's metres, repeated so any stretch can be read."""

    def __init__(self, station, t, v, lap_s, L, extra=None):
        st = np.asarray(station, float)
        o = np.argsort(st, kind="stable")
        st, t, v = st[o], np.asarray(t, float)[o], np.asarray(v, float)[o]
        keep = np.concatenate([[True], np.diff(st) > 1e-6])
        st, t, v = st[keep], t[keep], v[keep]
        self.L, self.lap_s = L, lap_s
        self.st = np.concatenate([st - L, st, st + L, st + 2 * L])
        self.t = np.concatenate([t - lap_s, t, t + lap_s, t + 2 * lap_s])
        self.v = np.concatenate([v] * 4)
        self.extra = {k: np.concatenate([np.asarray(e, float)[o][keep]] * 4) for k, e in (extra or {}).items()}
        self.s0 = st[0]

    def time_between(self, a, b):
        a2 = a + np.ceil((self.s0 - a) / self.L) * self.L
        b2 = a2 + (b - a) % self.L
        return float(np.interp(b2, self.st, self.t) - np.interp(a2, self.st, self.t))

    def at(self, name, x):
        x2 = x + np.ceil((self.s0 - x) / self.L) * self.L
        arr = self.v if name == "v" else self.extra[name]
        return np.interp(x2, self.st, arr)

    def window(self, name, a, b, n=200):
        b2 = a + (b - a) % self.L
        xs = np.linspace(a, b2, n)
        return xs, self.at(name, xs)


def brake_onset(lap: Lap, apex, back=250.0):
    """Station where the brake goes on for this corner (last onset in the 250 m before the apex)."""
    xs, br = lap.window("brake", apex - back, apex, 500)  # 0.5 m apart
    on, armed, run = None, True, 0
    for k, (x, b) in enumerate(zip(xs, br)):
        if b < BRAKE_OFF:
            armed, run = True, 0
        elif b > BRAKE_ON:
            run += 1
            # Real braking: held over BRAKE_HOLD_M, not a dab.
            if armed and run * (xs[1] - xs[0]) >= BRAKE_HOLD_M:
                on, armed = xs[k - run + 1], False
        else:
            run = 0
    return on


def project(track: Track, x, z):
    q = np.stack([x, z], axis=1)
    out = np.empty(len(q), int)
    for a in range(0, len(q), 512):
        d2 = ((q[a : a + 512, None, :] - track.p[None, :, :]) ** 2).sum(-1)
        out[a : a + 512] = d2.argmin(1)
    rel = q - track.p[out]
    return out + (rel * track.t[out]).sum(1), (rel * track.left[out]).sum(1)


def unwrap_station(st, L):
    return np.unwrap(np.asarray(st) / L * 2 * np.pi) / (2 * np.pi) * L


def segments(cs, L):
    """Each corner's stretch: from halfway after the previous apex to halfway to the next."""
    ap = np.array([c["apex"] for c in cs])
    out = []
    for i, c in enumerate(cs):
        prev, nxt = ap[i - 1], ap[(i + 1) % len(ap)]
        a = (c["apex"] - ((c["apex"] - prev) % L) / 2) % L
        b = (c["apex"] + ((nxt - c["apex"]) % L) / 2) % L
        out.append((a, b))
    return out


def evaluate_combo(conn, data, imit_dir, rl_dir, combo, dev, outdir):
    info = json.loads((data / f"{combo}.json").read_text())
    ep = data / f"{combo}.edges.json"
    edges = json.loads(ep.read_text()) if ep.exists() else None
    res = simlap.compute(conn, info["game"], info["track"], info["layout"], info["car"], edges["center"] if edges and not edges.get("approx") else None)
    track = Track(data, combo, res.env)
    L = track.length
    gru, norm, d_in = load_imitation(imit_dir / f"{combo}.gru.pt", dev)
    imit = Actor(gru).to(dev).eval()
    ck = torch.load(rl_dir / f"{combo}.rl.pt", map_location=dev, weights_only=False)
    rl = Actor(load_imitation(imit_dir / f"{combo}.gru.pt", dev)[0]).to(dev)
    rl.load_state_dict(ck["actor"])
    rl.eval()
    rl_meta = json.loads((rl_dir / f"{combo}.rl.json").read_text())

    # Full laps from the same start.
    start = track.eval_start()
    ti, imit_lap = drive_lap(track, norm, lambda x: imit(x), dev)
    tr_, rl_lap = drive_lap(track, norm, lambda x: rl(x), dev)
    # The environment against simlap on the same line: a line-following driver at simlap's speeds.
    drv = TrackingDriver(track, norm, dev, speed_scale=TRACK_SCALE)
    tt, trk_lap = drive_lap(track, norm, drv, dev, bind=drv.bind)

    best = track.laps[track.best_k]
    pb_s = best["meta"]["lap_ms"] / 1000
    P = Lap(unwrap_station(best["station"], L), best["t"], best["state"][:, 0], pb_s, L,
            dict(brake=best["target"][:, 2], gas=best["target"][:, 1], offset=best["state"][:, 1], steer=best["target"][:, 0]))
    R = None
    if rl_lap is not None:
        R = Lap(unwrap_station(tr_["s"], L), tr_["t"], tr_["v"], rl_lap, L,
                dict(brake=tr_["brake"], gas=tr_["gas"], offset=tr_["offset"], steer=tr_["steer"], ay=tr_["ay"], ax=tr_["ax"], lat=tr_["lat"], long=tr_["long"], over=tr_["over"], use=tr_["use"]))
    sst, soff = project(track, res.sim.line.x.astype(float), res.sim.line.z.astype(float))
    S = Lap(unwrap_station(sst, L), res.sim.t, res.sim.v, res.sim.lap_s, L, dict(brake=res.sim.brake, gas=res.sim.gas, offset=soff, kappa=res.sim.line.kappa))

    cs = corners(track.curv)
    segs = segments(cs, L)
    rows = []
    for c, (a, b) in zip(cs, segs):
        row = dict(name=c["name"], left=c["left"], radius=round(c["radius"]), apex=round(c["apex"]), seg=[round(a), round(b)])
        row["driver_s"] = P.time_between(a, b)
        row["sim_s"] = S.time_between(a, b)
        row["rl_s"] = R.time_between(a, b) if R else None
        # Imitation and RL driven over just this stretch, from the driver's own state at its start.
        i = int(np.argmin(np.abs(((best["station"] - a) + L / 2) % L - L / 2)))
        st0 = [float(best["station"][i] % L), float(best["state"][i, 1]), float(best["state"][i, 2]), float(best["state"][i, 0]), float(best["target"][i, 0])]
        dist = (b - st0[0]) % L
        p_seg = P.time_between(st0[0], b)
        _, t_im = drive_lap(track, norm, lambda x: imit(x), dev, start=st0, distance=dist)
        _, t_rl = drive_lap(track, norm, lambda x: rl(x), dev, start=st0, distance=dist)
        row.update(seg_driver_s=p_seg, seg_imitation_s=t_im, seg_rl_s=t_rl)
        side = 1 if c["left"] else -1
        lo, hi = c["start"] - 30, c["end"] + 30
        for key, lap in (("driver", P), ("rl", R), ("sim", S)):
            if lap is None:
                continue
            xs, vv = lap.window("v", lo, hi)
            row[f"{key}_min_kmh"] = float(vv.min() * 3.6)
            row[f"{key}_apex_inside_m"] = float(lap.at("offset", c["apex"]) * side)
            row[f"{key}_brake_at"] = brake_onset(lap, c["apex"])
            row[f"{key}_exit_kmh"] = float(lap.at("v", c["end"] + 60) * 3.6)
        if R:
            row["change"] = describe(row, L)
        rows.append(row)

    lim = limits_check(track, R, S, tr_) if R else None
    metrics = dict(
        combo=combo, title=title(info), game=info["game"], laps_used=res.laps_used, line=res.line_kind,
        driver_best_s=pb_s, sim_s=res.sim.lap_s, imitation_s=imit_lap, imitation_reached_m=float(ti["station"][-1]), rl_s=rl_lap,
        rl_reached_m=float(tr_["station"][-1]), tracking_s=trk_lap, sim_on_ref_s=drv.sim.lap_s, start_station=start[0],
        fit=track.fit.to_json(), edges=track.width_check(), edges_approx=track.edges_approx, envelope=res.env.to_json(),
        rl_train=dict(best_update=rl_meta["best_update"], seconds=rl_meta["train_seconds"], device=rl_meta["device_name"], updates=len(rl_meta["history"]),
                      frames=rl_meta["history"][-1]["steps"]),
        corners=rows, limits=lim,
    )
    plots(combo, outdir, track, P, R, S, ti, tr_, cs, rows, rl_meta, res.env)
    return metrics


def describe(r, L):
    out = []
    if r.get("rl_brake_at") is not None and r.get("driver_brake_at") is not None:
        d = (r["rl_brake_at"] - r["driver_brake_at"] + L / 2) % L - L / 2
        if d > 5:
            out.append(f"brakes {d:.0f} m later")
        elif d < -5:
            out.append(f"brakes {-d:.0f} m earlier")
    elif r.get("driver_brake_at") is not None and r.get("rl_brake_at") is None:
        out.append("no braking (the driver brakes)")
    elif r.get("rl_brake_at") is not None and r.get("driver_brake_at") is None:
        out.append("brakes (the driver does not)")
    dv = r["rl_min_kmh"] - r["driver_min_kmh"]
    if abs(dv) >= 1.5:
        out.append(f"{'+' if dv > 0 else ''}{dv:.1f} km/h at the slowest point")
    da = r["rl_apex_inside_m"] - r["driver_apex_inside_m"]
    if abs(da) >= 1.0:
        out.append(f"apex {abs(da):.1f} m {'tighter' if da > 0 else 'wider'}")
    de = r["rl_exit_kmh"] - r["driver_exit_kmh"]
    if abs(de) >= 2:
        out.append(f"exit {'+' if de > 0 else ''}{de:.1f} km/h")
    return ", ".join(out) or "same"


def limits_check(track, R, S, traj):
    """Does the RL lap stay inside the learnt limits? By construction the
    environment never gives more than the envelope; this checks it, and looks
    at where RL is faster than simlap's ideal for a reason other than its line."""
    use = traj["use"]
    ay_ratio = np.abs(traj["ay"]) / np.maximum(traj["lat"], 0.1)
    on_floor = np.abs(traj["ay"]) > traj["lat_env"] * 1.001
    i = np.round(np.mod(traj["s"], track.length)).astype(int) % track.n
    margin_l = track.wl[i] - traj["offset"]
    margin_r = track.wr[i] + traj["offset"]
    past = float(max(-margin_l.min(), -margin_r.min()))
    # RL vs simlap's ideal speed at the same metre.
    xs = np.mod(traj["s"], track.length)
    v_sim = S.at("v", xs)
    faster = traj["v"] > v_sim + 1 / 3.6
    kap_rl = np.abs(traj["ay"]) / np.maximum(traj["v"] ** 2, 1)
    kap_sim = S.at("kappa", xs)
    cornering = faster & (kap_sim > 1 / 400)
    return dict(
        max_use=float(use.max()), max_lat_ratio=float(ay_ratio.max()), over_share=float(traj["over"].mean()),
        floor_share=float(on_floor.mean()), max_over_envelope=float((np.abs(traj["ay"]) / np.maximum(traj["lat_env"], 0.1)).max()),
        max_kmh=float(traj["v"].max() * 3.6), vmax_kmh=float(track.env.vmax * 3.6),
        past_edge_max_m=past, allowed_past_edge_m=OFF_M,
        faster_than_sim_share=float(faster.mean()), faster_than_sim_max_kmh=float(((traj["v"] - v_sim) * 3.6).max()),
        faster_in_corners_share=float(cornering.mean()),
        radius_rl_where_faster_m=float(np.median(1 / np.maximum(kap_rl[cornering], 1e-4))) if cornering.any() else None,
        radius_sim_where_faster_m=float(np.median(1 / np.maximum(kap_sim[cornering], 1e-4))) if cornering.any() else None,
    )


def title(info):
    return f"{info['track']} {info['layout'] if info['layout'] not in ('', 'default') else ''} · {info['car']}".replace("  ", " ")


def plots(combo, outdir, track, P, R, S, ti, tr_, cs, rows, rl_meta, env):
    L = track.length
    # 1. speed against distance
    fig, ax = plt.subplots(2, 1, figsize=(14, 7), sharex=True, gridspec_kw=dict(height_ratios=[3, 1]))
    xs = np.linspace(0, L, 3000, endpoint=False)
    for key, lap in (("driver", P), ("sim", S), ("rl", R)):
        if lap is not None:
            ax[0].plot(xs, lap.at("v", xs) * 3.6, color=COLOR[key], lw=1.2 if key != "driver" else 1.6, label=f"{LABEL[key]} ({fmt(lap.lap_s)})")
    im_st = np.mod(ti["s"], L)
    br = np.where(np.diff(im_st) < 0)[0] + 1
    for k, seg in enumerate(np.split(np.arange(len(im_st)), br)):
        ax[0].plot(im_st[seg], ti["v"][seg] * 3.6, color=COLOR["imitation"], lw=1.2, ls="--", label=f"{LABEL['imitation']} (off at {ti['station'][-1]:.0f} m)" if k == 0 else None)
    for c in cs:
        ax[0].axvspan(c["start"], c["end"], color="#000", alpha=0.05)
        ax[0].text(c["apex"], ax[0].get_ylim()[0] if False else 0, "")
    ymin = min(P.v.min(), S.v.min()) * 3.6 - 10
    for c in cs:
        ax[0].text(c["apex"], ymin + 3, c["name"], ha="center", fontsize=7, color="#555")
    ax[0].set_ylim(ymin, None)
    ax[0].set_ylabel("km/h")
    ax[0].legend(loc="upper right", fontsize=8)
    ax[0].set_title(f"Speed round the lap — {combo}")
    if R is not None:
        tp = np.array([P.time_between(0, x) for x in xs])
        trl = np.array([R.time_between(0, x) for x in xs])
        ax[1].plot(xs, trl - tp, color=COLOR["rl"], lw=1.2)
        ax[1].axhline(0, color="#888", lw=0.6)
        ax[1].set_ylabel("RL − driver (s)")
    ax[1].set_xlabel("metres along the line (from the line's own start)")
    fig.tight_layout()
    fig.savefig(outdir / f"{combo}-speed.png", dpi=110)
    plt.close(fig)

    # 2. map: the driver's and RL's lines with the track edges
    fig, ax = plt.subplots(figsize=(9, 9))
    lw, rw = track.p + track.left * track.wl[:, None], track.p - track.left * track.wr[:, None]
    for e in (lw, rw):
        ax.plot(e[:, 0], e[:, 1], color="#bbb", lw=0.8)
    best = track.laps[track.best_k]
    ax.plot(best["x"], best["z"], color=COLOR["driver"], lw=0.9, label=LABEL["driver"])
    if R is not None:
        w = track.world(tr_["s"], tr_["offset"])
        ax.plot(w[:, 0], w[:, 1], color=COLOR["rl"], lw=0.9, label=LABEL["rl"])
    for c in cs:
        p = track.p[int(c["apex"]) % track.n]
        ax.text(p[0], p[1], c["name"], fontsize=7)
    ax.set_aspect("equal")
    ax.invert_yaxis()  # AC: +z is down the screen
    ax.legend(fontsize=8)
    ax.set_title("Lines (edges in grey)")
    ax.axis("off")
    fig.tight_layout()
    fig.savefig(outdir / f"{combo}-map.png", dpi=110)
    plt.close(fig)

    # 3. per-corner time against the driver's best
    if R is not None:
        fig, ax = plt.subplots(figsize=(max(7, len(rows) * 0.55), 4))
        names = [r["name"] for r in rows]
        g_rl = [r["driver_s"] - r["rl_s"] for r in rows]
        g_sim = [r["driver_s"] - r["sim_s"] for r in rows]
        x = np.arange(len(rows))
        ax.bar(x - 0.2, g_rl, 0.4, color=COLOR["rl"], label="RL")
        ax.bar(x + 0.2, g_sim, 0.4, color=COLOR["sim"], label="simlap ideal")
        ax.axhline(0, color="#888", lw=0.6)
        ax.set_xticks(x, names, fontsize=8)
        ax.set_ylabel("seconds gained on the driver's best")
        ax.legend(fontsize=8)
        ax.set_title("Time per corner stretch, against the driver's best lap (+ = faster)")
        fig.tight_layout()
        fig.savefig(outdir / f"{combo}-corners.png", dpi=110)
        plt.close(fig)

    # 4. training: deterministic lap time by update
    h = rl_meta["history"]
    fig, ax = plt.subplots(figsize=(8, 3.5))
    u = [r["update"] for r in h if r["lap_s"] is not None]
    t = [r["lap_s"] for r in h if r["lap_s"] is not None]
    ax.plot(u, t, "o-", color=COLOR["rl"], ms=3, label="RL lap (completed)")
    dnf = [r["update"] for r in h if r["lap_s"] is None]
    if dnf:
        ax.plot(dnf, [max(t) if t else 0] * len(dnf), "x", color="#c5221f", label="off track (no lap)")
    ax.axhline(P.lap_s, color=COLOR["driver"], ls="--", lw=1, label=LABEL["driver"])
    ax.axhline(S.lap_s, color=COLOR["sim"], ls="--", lw=1, label=LABEL["sim"])
    ax.set_xlabel("PPO update")
    ax.set_ylabel("lap (s)")
    ax.legend(fontsize=8)
    ax.set_title("Training: one deterministic lap every 20 updates")
    fig.tight_layout()
    fig.savefig(outdir / f"{combo}-training.png", dpi=110)
    plt.close(fig)

    # 5. grip use: RL's lateral and longitudinal against the envelope's ellipse
    if R is not None:
        fig, ax = plt.subplots(figsize=(5, 5))
        rl_ = tr_["ay"] / np.maximum(tr_["lat"], 0.1)
        rx = tr_["ax"] / np.maximum(tr_["long"], 0.1)
        ax.scatter(rl_, rx, s=2, color=COLOR["rl"], alpha=0.5)
        th = np.linspace(0, 2 * np.pi, 400)
        p = float(env.combine)
        cx, cy = np.cos(th), np.sin(th)
        r = (np.abs(cx) ** p + np.abs(cy) ** p) ** (-1 / p)
        ax.plot(cx * r, cy * r, color="#c5221f", lw=1, label=f"envelope (exponent {p:g})")
        ax.set_xlabel("lateral / lateral limit at that speed")
        ax.set_ylabel("longitudinal / limit (+ accel, − brake)")
        ax.set_aspect("equal")
        ax.legend(fontsize=8, loc="lower left")
        ax.set_title("RL lap: grip used")
        fig.tight_layout()
        fig.savefig(outdir / f"{combo}-grip.png", dpi=110)
        plt.close(fig)


def report(ms, check, outdir, notes):
    L = []
    w = L.append
    w("# ML driver, phase 3 — reinforcement learning in the lap simulator")
    w("")
    w(f"Generated {dt.datetime.now():%Y-%m-%d %H:%M}. Part of #98. Reproduce with `ml/run_rl.sh` (see `ml/README.md`).")
    w("")
    w("**What was tested.** simlap.rs (#97) computes the fastest lap the car's own learnt limits allow on a fixed line; it takes no inputs. "
      "Here the same limits drive a car that *takes* inputs (`laptrace_ml/env.py`): a point mass on the track's reference line, steering through a steering-to-curvature map identified from the driver's laps, pedals through the envelope's forward and braking acceleration, and the envelope's friction ellipse as a hard cap — a demand past it is scaled back, so the car runs wide or brakes less, never more grip. "
      "The phase-1 GRU (imitation of the driver) starts the policy; PPO on the 3070 Ti improves it, rewarded for metres gained per step and penalised for leaving the track (centre more than "
      f"{OFF_M} m past an edge) or spinning. All laps below are driven in that environment except the driver's best (the real lap) and the simlap ideal (simlap's own answer).")
    w("")
    w("## Summary")
    w("")
    w("| Combo | Driver's best | simlap ideal | imitation | RL | RL vs driver | RL vs ideal |")
    w("|---|---|---|---|---|---|---|")
    for m in ms:
        im = fmt(m["imitation_s"]) if m["imitation_s"] else f"off at {m['imitation_reached_m']:.0f} m"
        rl = m["rl_s"]
        w(f"| {m['title']} | {fmt(m['driver_best_s'])} | {fmt(m['sim_s'])} ({m['line']} line) | {im} | {fmt(rl)} | "
          f"{'' if rl is None else f'{rl - m['driver_best_s']:+.3f} s'} | {'' if rl is None else f'{rl - m['sim_s']:+.3f} s'} |")
    w("")
    if notes:
        w(notes.strip())
        w("")
    w("## Checks")
    w("")
    w("**Python port vs simlap.rs**, same database, same laps (`check_simlap.py`; Rust from `GET /api/laps/{id}/sim` and `/sim/samples`):")
    w("")
    w("| Combo | laps | line | lap Rust / Python | envelope max diff | speed max diff |")
    w("|---|---|---|---|---|---|")
    for c in check:
        w(f"| {c['combo']} | {c['laps_used']['rust']} / {c['laps_used']['py']} | {c['line']['rust']} / {c['line']['py']} | {c['lap_ms']['rust']} / {c['lap_ms']['py']} ms | "
          f"{max(c['envelope_max_abs_diff'].values()):.1e} m/s² | {c.get('speed_max_abs_diff_kmh', float('nan')):.1e} km/h |")
    w("")
    w("**Environment vs simlap on the same line.** A hand-written driver (no learning) follows the reference line and chases "
      f"{TRACK_SCALE * 100:.0f} % of simlap's speed profile on that same line, with the same envelope (at 100 % it has no margin left for its own tracking error and goes off: the environment, like a real car, punishes asking for more than the grip). "
      "It should lap a little slower than simlap, never faster; the gap is the 2 % margin, its tracking error and coasting, which simlap does not model.")
    w("")
    w("| Combo | simlap on the reference line | line-following driver in the environment | difference |")
    w("|---|---|---|---|")
    for m in ms:
        t = m["tracking_s"]
        w(f"| {m['title']} | {fmt(m['sim_on_ref_s'])} | {fmt(t)} | {'' if t is None else f'{(t / m['sim_on_ref_s'] - 1) * 100:+.1f} %'} |")
    w("")
    w("**Steering map** (`fit_car`): replaying the driver's own steering from his own state for 1.5 s, how far the car ends from where his did — against ignoring the steering altogether.")
    w("")
    w("| Combo | gain | understeer u | lag | replay error | steering ignored | plain regression gain |")
    w("|---|---|---|---|---|---|---|")
    for m in ms:
        f = m["fit"]
        w(f"| {m['title']} | {f['gain']:.4f} | {f['u']:.4f} | {f['tau']:.2f} s | {f['replay_err_m']:.2f} m | {f['replay_err_naive_m']:.2f} m | {f['regression_gain']:.4f} |")
    w("")
    w("**Limits (no exploit).** The environment cannot give more than the envelope; these numbers check it on each RL lap, and look at the places RL is faster than simlap's ideal at the same metre.")
    w("")
    w("| Combo | max grip use | max lateral / limit | on the driver's own grip (floor) | time asking for more than the grip | top speed / fastest seen | past an edge (allowed) | faster than ideal | there: RL radius vs ideal's |")
    w("|---|---|---|---|---|---|---|---|---|")
    for m in ms:
        l = m["limits"]
        if not l:
            continue
        rad = f"{l['radius_rl_where_faster_m']:.0f} m vs {l['radius_sim_where_faster_m']:.0f} m" if l["radius_rl_where_faster_m"] else "—"
        w(f"| {m['title']} | {l['max_use']:.3f} | {l['max_lat_ratio']:.3f} | {l['floor_share'] * 100:.1f} % of the lap, up to {l['max_over_envelope']:.2f}× the envelope | {l['over_share'] * 100:.1f} % | {l['max_kmh']:.0f} / {l['vmax_kmh']:.0f} km/h | "
          f"{max(l['past_edge_max_m'], 0):.2f} m ({l['allowed_past_edge_m']} m) | {l['faster_than_sim_share'] * 100:.0f} % of the lap, up to {l['faster_than_sim_max_kmh']:.0f} km/h | {rad} |")
    w("")
    for m in ms:
        w(f"## {m['title']}")
        w("")
        t = m["rl_train"]
        e = m["edges"]
        w(f"Game `{m['game']}`. simlap: {m['laps_used']} valid laps, {m['line']} line. RL: {t['updates']} evaluations, best at update {t['best_update']}, "
          f"{t['frames'] / 1e6:.1f} M steps ({t['frames'] / RATE_HZ / 3600:.0f} h of driving) in {t['seconds'] / 60:.0f} min on {t['device']}. "
          f"Laps start at {m['start_station']:.0f} m along the line (a straight where the driver's best was on the line). "
          f"Track edges: {'approximate (built from driven laps)' if m['edges_approx'] else 'the game AI file'}; the driver's own valid laps are past them by more than {OFF_M} m for {e['share'] * 100:.1f} % of samples.")
        w("")
        w(f"![speed]({m['combo']}-speed.png)")
        w("")
        w("Per corner. *Lap* columns: time over the corner's stretch (halfway from the previous apex to halfway to the next) within each full lap. "
          "*From the driver's state*: imitation and RL each driven over just that stretch, starting from the driver's best lap's state at its start, against his time over the same stretch. "
          "*What RL does*: against the driver's best lap — braking point, slowest speed, how far inside at the apex, speed 60 m after the corner.")
        w("")
        w("| corner | radius | Driver | ideal | RL | RL gain | from the driver's state: driver / imitation / RL | what RL does differently |")
        w("|---|---|---|---|---|---|---|---|")
        for r in m["corners"]:
            seg = f"{r['seg_driver_s']:.2f} / {'off' if r['seg_imitation_s'] is None else f'{r['seg_imitation_s']:.2f}'} / {'off' if r['seg_rl_s'] is None else f'{r['seg_rl_s']:.2f}'}"
            rl = r["rl_s"]
            w(f"| {r['name']} ({'L' if r['left'] else 'R'}) | {r['radius']} m | {r['driver_s']:.2f} | {r['sim_s']:.2f} | {'' if rl is None else f'{rl:.2f}'} | "
              f"{'' if rl is None else f'{r['driver_s'] - rl:+.2f}'} | {seg} | {r.get('change', '')} |")
        w("")
        for kind in ("corners", "map", "grip", "training"):
            if (Path(outdir) / f"{m['combo']}-{kind}.png").exists():
                w(f"![{kind}]({m['combo']}-{kind}.png)")
                w("")
    (outdir / "report.md").write_text("\n".join(L) + "\n")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--db", type=Path, required=True)
    ap.add_argument("--data", type=Path, required=True)
    ap.add_argument("--imitation", type=Path, required=True)
    ap.add_argument("--rl", type=Path, required=True)
    ap.add_argument("--check", type=Path, required=True, help="simlap_check.json from check_simlap.py")
    ap.add_argument("--reports", type=Path, default=Path("reports"))
    ap.add_argument("--name", required=True)
    ap.add_argument("--notes", type=Path, help="markdown inserted after the summary (findings)")
    ap.add_argument("--gpu", default="3070")
    a = ap.parse_args()
    outdir = a.reports / a.name
    outdir.mkdir(parents=True, exist_ok=True)
    dev = pick_device(a.gpu)
    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    ms = []
    for combo in json.loads((a.data / "manifest.json").read_text()):
        if not (a.rl / f"{combo}.rl.pt").exists():
            print(f"skip {combo}: no RL checkpoint")
            continue
        m = evaluate_combo(conn, a.data, a.imitation, a.rl, combo, dev, outdir)
        print(f"{combo}: the driver {fmt(m['driver_best_s'])}, ideal {fmt(m['sim_s'])}, imitation {fmt(m['imitation_s'])}, RL {fmt(m['rl_s'])}")
        ms.append(m)
    check = json.loads(a.check.read_text())
    notes = a.notes.read_text() if a.notes and a.notes.exists() else ""
    report(ms, check, outdir, notes)
    (outdir / "metrics.json").write_text(json.dumps(dict(combos=ms, simlap_check=check), indent=1, default=float))
    print("report:", outdir / "report.md")


if __name__ == "__main__":
    main()
