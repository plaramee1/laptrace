"""sim2 report: the phase-3 policies (point-mass car) against the sim2 ones
(bicycle car, domain randomisation, real edges), per combo.

- the steering model: replay error of the bicycle vs phase 3's steering map
  on held-out laps (dynamics.py's fit);
- the edges each combo used, and how often the driver's own laps are past them;
- lap times: each policy in its own car (phase 3: point, sim2: dynamic), and
  the phase-3 policy in the dynamic car (does it transfer?);
- robustness: held-out randomised cars (a seed training never used, plus four
  corner cases), each policy in the dynamic car; the phase-3 policy also in
  its own point car randomised the same way;
- drive.py's replay of the driver's best lap (his telemetry played as live, the
  policy's inputs compared with his), old vs new model -- the closest thing to
  the real car this side of the game;
- the limits check on sim2's nominal lap.

Usage (on the game PC, from ml/):
  $PY -m laptrace_ml.report_sim2 --new ~/laptrace-ml/models/2026-12-02-sim2 --old ~/laptrace-ml/models/2026-12-02 --name 2026-12-02-sim2
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import time
from pathlib import Path

import numpy as np
import torch

from . import drive as DR
from . import simlap
from .dynamics import DynFit
from .env import GAIN_RAND, GRIP_RAND, LAG_MAX, Track, drive_laps
from .rl import Actor, random_cars
from .train import GRU, pick_device

HELD_OUT_SEED = 4242
N_RANDOM = 20
CORNERS = [
    dict(grip=1 - GRIP_RAND, gain=1 - GAIN_RAND, lag=LAG_MAX, noise=True, name="least grip, slowest steering, 100 ms lag"),
    dict(grip=1 - GRIP_RAND, gain=1 + GAIN_RAND, lag=LAG_MAX, noise=True, name="least grip, quickest steering, 100 ms lag"),
    dict(grip=1 + GRIP_RAND, gain=1 - GAIN_RAND, lag=0, noise=True, name="most grip, slowest steering, no lag"),
    dict(grip=1 + GRIP_RAND, gain=1 + GAIN_RAND, lag=LAG_MAX, noise=True, name="most grip, quickest steering, 100 ms lag"),
]


def fmt(s):
    if s is None or (isinstance(s, float) and np.isnan(s)):
        return "DNF"
    m, x = divmod(float(s), 60)
    return f"{int(m)}:{x:06.3f}"


def load(run: Path, combo: str, dev, dyn="auto"):
    data, rl = run / "work" / "data", run / "work" / "rl"
    rj = json.loads((rl / f"{combo}.rl.json").read_text())
    env = simlap.Envelope.from_json(rj["envelope"])
    track = Track(data, combo, env, dyn=dyn)
    ck = torch.load(rl / f"{combo}.rl.pt", map_location=dev, weights_only=False)
    actor = Actor(GRU(ck["d_in"])).to(dev)
    actor.load_state_dict(ck["actor"])
    actor.eval()
    return dict(track=track, norm=ck["norm"], actor=actor, rj=rj, data=data, model=rl / f"{combo}.rl.pt", kind=rj.get("env_kind", "point"))


def laps(r, dev, kind, cars):
    with torch.no_grad():
        return drive_laps(r["track"], r["norm"], lambda x: r["actor"](x), dev, cars, kind=kind)


def robust_cars():
    return random_cars(N_RANDOM, HELD_OUT_SEED) + [{k: v for k, v in c.items() if k != "name"} for c in CORNERS]


def summarise(res):
    t = [x[1] for x in res]
    fin = [x for x in t if x is not None]
    dist = [float(x[0]["station"][-1]) for x in res if x[1] is None]
    return dict(n=len(t), finished=len(fin), median=float(np.median(fin)) if fin else None, worst=max(fin) if fin else None,
                best=min(fin) if fin else None, dnf_median_m=float(np.median(dist)) if dist else None, laps=t)


def replay_best(model: Path, data: Path, combo: str, db: Path) -> dict:
    """drive.py's replay: the driver's best lap as live telemetry, the policy's inputs against his."""
    lap = DR.best_lap(db, combo)
    samples, (game, track, layout, car), lap_id = DR.load_lap(db, lap)
    policy = DR.load_policy(model, data, combo)
    snaps = list(DR.lap_snapshots(samples, game, track, layout, car))
    s, sink = DR.replay(policy, snaps, max_s=1e6)
    out = dict(lap=lap_id, **DR.replay_summary(s, sink))
    tr = np.array(s.trace) if s.trace else np.zeros((0, 9))
    if len(tr):
        out.update(steer_mae=float(np.mean(np.abs(tr[:, 3] - tr[:, 6]))), gas_mae=float(np.mean(np.abs(tr[:, 4] - tr[:, 7]))),
                   brake_mae=float(np.mean(np.abs(tr[:, 5] - tr[:, 8]))), steer_scale=float(np.std(tr[:, 6])))
    return out


def limits(traj):
    lat = np.maximum(traj["lat"], 1e-6)
    return dict(max_use=float(traj["use"].max()), max_lat_ratio=float((np.abs(traj["ay"]) / lat).max()), over_share=float((traj["over"] > 0).mean()),
                max_beta_deg=float(np.degrees(np.abs(traj["beta"]).max())) if "beta" in traj else None, top_kmh=float(traj["v"].max() * 3.6),
                max_off_edge_m=None)


def speed_plot(path: Path, track, best, trajs: dict, title: str):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    fig, ax = plt.subplots(figsize=(13, 4.2), dpi=110)
    L = track.length
    st = np.mod(best["station"], L)
    o = np.argsort(st)
    ax.plot(st[o], best["state"][o, 0] * 3.6, color="#888888", lw=1.2, label="Driver's best")
    for (name, traj), c in zip(trajs.items(), ("#d1495b", "#00798c", "#edae49")):
        if traj is None:
            continue
        s = np.mod(traj["s"], L)
        cut = np.nonzero(np.diff(s) < -L / 2)[0]
        segs = np.split(np.arange(len(s)), cut + 1)
        for k, sg in enumerate(segs):
            ax.plot(s[sg], traj["v"][sg] * 3.6, color=c, lw=1.1, label=name if k == 0 else None)
        if traj["off"]:
            ax.plot([s[-1]], [traj["v"][-1] * 3.6], "x", color=c, ms=9)
    ax.set_xlabel("metres along the line")
    ax.set_ylabel("km/h")
    ax.set_title(title)
    ax.legend(loc="lower right", fontsize=8)
    ax.grid(alpha=0.25)
    fig.tight_layout()
    fig.savefig(path)
    plt.close(fig)


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--new", type=Path, required=True, help="the sim2 run dir (laptrace-copy.db, work/{data,rl})")
    ap.add_argument("--old", type=Path, required=True, help="the phase-3 run dir, same layout")
    ap.add_argument("--reports", type=Path, default=Path("reports"))
    ap.add_argument("--name", required=True)
    ap.add_argument("--gpu", default="3070")
    ap.add_argument("--notes", type=Path, help="findings to insert (default: <reports>/<name>/notes.md)")
    a = ap.parse_args()
    dev = pick_device(a.gpu)
    out = a.reports / a.name
    out.mkdir(parents=True, exist_ok=True)
    db = a.new / "laptrace-copy.db"
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    combos = json.loads((a.new / "work" / "data" / "manifest.json").read_text())
    M = {}
    t_start = time.time()
    for combo in combos:
        print(combo)
        new = load(a.new, combo, dev)
        old = load(a.old, combo, dev, dyn=None)
        # The phase-3 policy in the dynamic car: the same fitted car, on its own dataset's line and edges.
        old_dyn = load(a.old, combo, dev, dyn=new["track"].dyn)
        tr = new["track"]
        info = tr.info
        best = tr.laps[tr.best_k]
        ep = new["data"] / f"{combo}.edges.json"
        edges = json.loads(ep.read_text()) if ep.exists() else None
        res = simlap.compute(conn, info["game"], info["track"], info["layout"], info["car"], edges["center"] if edges and not edges.get("approx") else None)
        cars = robust_cars()
        r_new = laps(new, dev, "dynamic", [{}] + cars)
        r_old_dyn = laps(old_dyn, dev, "dynamic", [{}] + cars)
        r_old_pt = laps(old, dev, "point", [{}] + cars)
        nominal = dict(new=r_new[0], old_point=r_old_pt[0], old_dynamic=r_old_dyn[0])
        robust = dict(new=summarise(r_new[1:]), old_dynamic=summarise(r_old_dyn[1:]), old_point=summarise(r_old_pt[1:]))
        corners = dict(new=[x[1] for x in r_new[1 + N_RANDOM :]], old_dynamic=[x[1] for x in r_old_dyn[1 + N_RANDOM :]])
        rep = {}
        for name, r in (("old", old), ("new", new)):
            try:
                rep[name] = replay_best(r["model"], r["data"], combo, db)
            except SystemExit as e:
                rep[name] = dict(error=str(e))
        title = f"{info['track']} {info['layout']} · {info['car']}".replace("  ", " ")
        speed_plot(out / f"{combo}-speed.png", tr, best,
                   {"phase 3 (point car)": nominal["old_point"][0], "phase 3 policy in the sim2 car": nominal["old_dynamic"][0], "sim2 (bicycle car, randomised training)": nominal["new"][0]},
                   f"{title}: speed along the line")
        M[combo] = dict(
            title=title, game=info["game"], driver_best_s=best["meta"]["lap_ms"] / 1000, simlap_s=float(res.sim.lap_s) if res else None, simlap_line=res.line_kind if res else None,
            fit=tr.dyn.fit, dyn={k: v for k, v in tr.dyn.to_json().items() if k != "fit"}, point_fit=tr.fit.to_json(),
            edges=dict(new=tr.edges_source, new_check=tr.width_check(), old=old["track"].edges_source, old_check=old["track"].width_check(),
                       meta={k: v for k, v in (edges or {}).items() if k not in ("center", "left", "right", "d", "speed", "radius")}),
            lap=dict(new=nominal["new"][1], old_point=nominal["old_point"][1], old_dynamic=nominal["old_dynamic"][1],
                     new_reached=float(nominal["new"][0]["station"][-1]), old_dynamic_reached=float(nominal["old_dynamic"][0]["station"][-1]),
                     old_point_reached=float(nominal["old_point"][0]["station"][-1])),
            robust=robust, corners=corners, replay=rep, limits=limits(nominal["new"][0]),
            train=dict(new=dict(best_update=new["rj"].get("best_update"), seconds=new["rj"].get("train_seconds"), focus_at=new["rj"].get("focus_at"),
                                updates=len(new["rj"].get("history", [])) and new["rj"]["history"][-1]["update"], device=new["rj"].get("device_name")),
                       old=dict(best_update=old["rj"].get("best_update"), best_lap_s=old["rj"].get("best_lap_s"))),
        )
        print(json.dumps({k: M[combo][k] for k in ("lap", "robust")}, default=str)[:600])
    (out / "metrics.json").write_text(json.dumps(M, indent=1, default=float))
    notes = a.notes or out / "notes.md"
    write_report(out, a, M, notes.read_text() if notes.exists() else None, time.time() - t_start)
    print(f"report: {out / 'report.md'}")


def write_report(out: Path, a, M: dict, notes: str | None, secs: float):
    L = []
    w = L.append
    w("# ML driver, sim2 — a car with a body, randomised, on real edges")
    w("")
    w(f"Generated {time.strftime('%Y-%m-%d %H:%M')}. Part of #98. Reproduce with `ml/run_sim2.sh` (see `ml/README.md`). "
      f"New models: `{a.new}`; phase-3 models compared against: `{a.old}`.")
    w("")
    w("**What changed since phase 3.** The car the policy learns in (`laptrace_ml/dynamics.py`) is now a bicycle model instead of a point mass: "
      "yaw inertia and body slip, load moving between the axles under braking, throttle and cornering, each axle's grip following its load, "
      "braking split front/rear, drive and engine braking on the rear, gears with the driver's shift points and a torque cut per upshift. "
      "Its steering response is fitted to the driver's laps. simlap's envelope is still the cap for the whole car — the dynamics decide how the car "
      "reaches the limit, never how far past it. Training randomises every stint's car (grip ±7 %, steering gain ±15 %, input lag 0–100 ms, "
      "a little telemetry noise). Kyalami's edges now come from EVO's own track files.")
    w("")
    if notes:
        w("## Findings")
        w("")
        w(notes.strip())
        w("")
    w("## Lap times")
    w("")
    w("Each lap starts on the same straight at the driver's speed (as in phase 3). *Phase 3* = the 2026-12-02 policies in their own point-mass car; "
      "*in the sim2 car* = the same policies driven in the new bicycle car; *sim2* = the new policies in the new car. A DNF says how far the car got.")
    w("")
    w("| Combo | Driver's best | simlap ideal | phase 3 (point car) | phase 3 policy in the sim2 car | sim2 | sim2 vs driver |")
    w("|---|---|---|---|---|---|---|")
    for c, m in M.items():
        l = m["lap"]
        dnf = lambda k, r: fmt(l[k]) if l[k] is not None else f"DNF at {l[r]:.0f} m"
        vs = f"{l['new'] - m['driver_best_s']:+.3f} s" if l["new"] is not None else ""
        w(f"| {m['title']} | {fmt(m['driver_best_s'])} | {fmt(m['simlap_s'])} ({m['simlap_line']} line) | {dnf('old_point', 'old_point_reached')} | {dnf('old_dynamic', 'old_dynamic_reached')} | {dnf('new', 'new_reached')} | {vs} |")
    w("")
    w("## Robustness: held-out randomised cars")
    w("")
    w(f"{N_RANDOM} cars drawn with a seed training never used ({HELD_OUT_SEED}), from the training ranges (grip ×{1 - GRIP_RAND:.2f}–{1 + GRIP_RAND:.2f}, "
      f"steering gain ×{1 - GAIN_RAND:.2f}–{1 + GAIN_RAND:.2f}, input lag 0–{LAG_MAX * 33:.0f} ms, telemetry noise on), plus the four corners of that box. "
      "One lap each from the same start. *Finished* counts full laps; lap times are over the finished ones.")
    w("")
    w("| Combo | policy | car | finished | median lap | slowest | DNFs got (median) |")
    w("|---|---|---|---|---|---|---|")
    for c, m in M.items():
        for key, pol, carname in (("old_point", "phase 3", "point (its own), randomised"), ("old_dynamic", "phase 3", "sim2 bicycle"), ("new", "sim2", "sim2 bicycle")):
            r = m["robust"][key]
            got = "" if r["dnf_median_m"] is None else f"{r['dnf_median_m']:.0f} m"
            w(f"| {m['title']} | {pol} | {carname} | {r['finished']}/{r['n']} | {fmt(r['median'])} | {fmt(r['worst'])} | {got} |")
    w("")
    w("The four corner cars, sim2 policy / phase-3 policy, both in the sim2 car:")
    w("")
    w("| Combo | " + " | ".join(c["name"] for c in CORNERS) + " |")
    w("|---|" + "---|" * len(CORNERS))
    for c, m in M.items():
        w(f"| {m['title']} | " + " | ".join(f"{fmt(n)} / {fmt(o)}" for n, o in zip(m["corners"]["new"], m["corners"]["old_dynamic"])) + " |")
    w("")
    w("## drive.py replay of the driver's best lap")
    w("")
    w("`python -m laptrace_ml.drive replay --lap best`: the driver's best lap is played to the driver as live telemetry (as the game would send it), "
      "the policy answers every frame through a fake gamepad, and its inputs are compared with his at the same moment. The car does not respond "
      "to the policy here, so this measures how close its inputs are to his when it sees exactly what he saw — the closest check to the real car "
      "without the game. Lower is closer.")
    w("")
    w("| Combo | model | frames driven | steer error (mean abs) | steer correlation | same steering side | brakes when he brakes | flat when he is flat | gas / brake error |")
    w("|---|---|---|---|---|---|---|---|---|")
    for c, m in M.items():
        for k, name in (("old", "phase 3"), ("new", "sim2")):
            r = m["replay"].get(k, {})
            if "error" in r:
                w(f"| {m['title']} | {name} | {r['error']} | | | | | | |")
                continue
            g = lambda key, f="{:.3f}": "" if r.get(key) is None else f.format(r[key])
            w(f"| {m['title']} | {name} | {r.get('driven')} ({r.get('seconds')} s) | {g('steer_mae', '{:.4f}')} (his spread {g('steer_scale', '{:.3f}')}) | {g('steer_corr_with_driver')} | {g('steer_same_side')} | {g('brake_when_driver_brakes')} | {g('gas_when_driver_flat')} | {g('gas_mae', '{:.2f}')} / {g('brake_mae', '{:.2f}')} |")
    w("")
    w("## The car")
    w("")
    w("**Steering response** (fitted on training laps, error on held-out laps): replaying the driver's own steering from his own state for 1.5 s with his own speed, "
      "how far the car ends from where his did. Same test as phase 3's table, now on laps the fit never saw.")
    w("")
    w("| Combo | held-out laps | bicycle (sim2) | steering map (phase 3) | steering ignored | bicycle on training laps | understeer gradient |")
    w("|---|---|---|---|---|---|---|")
    for c, m in M.items():
        f = m["fit"]
        w(f"| {m['title']} | {len(f['test_laps'])} ({f['windows_test']} stretches) | **{f['bicycle_test_m']:.2f} m** | {f['point_test_m']:.2f} m | {f['ignored_test_m']:.2f} m | {f['bicycle_train_m']:.2f} m | {f['understeer_gradient_deg_per_g']:.2f}°/g |")
    w("")
    w("| Combo | wheelbase / front weight / CG height / track (assumed) | wheel angle per steer unit | cornering stiffness front / rear (per unit load) | yaw inertia factor | gears (km/h per 1000 rpm) | upshift / shift cut | coasting |")
    w("|---|---|---|---|---|---|---|---|")
    for c, m in M.items():
        d = m["dyn"]
        w(f"| {m['title']} | {d['L']} m / {d['wf']:.0%} / {d['h']} m / {d['tw']} m | {d['G']:.3f} rad | {d['cf']:.1f} / {d['cr']:.1f} /rad | {d['ki']} | {', '.join(f'{x * 3.6:.1f}' for x in d['ratios'])} | {d['rpm_up']:.0f} rpm / {d['t_shift']:.2f} s | {d['coast0']:.2f} + {d['coast2']:.5f} v² m/s² |")
    w("")
    w("**Track edges.** *Past an edge* = the driver's own valid laps more than 0.75 m (the off limit) past it, share of samples.")
    w("")
    w("| Combo | sim2 edges | past an edge | phase 3 edges | past an edge |")
    w("|---|---|---|---|---|")
    for c, m in M.items():
        e = m["edges"]
        w(f"| {m['title']} | {e['new']} | {e['new_check']['share']:.1%} | {e['old']} | {e['old_check']['share']:.1%} |")
    w("")
    w("**Limits (no exploit)** on sim2's nominal lap: the envelope caps the whole car every substep.")
    w("")
    w("| Combo | max grip use | max lateral / limit | time asking for more than the grip | max body slip | top speed |")
    w("|---|---|---|---|---|---|")
    for c, m in M.items():
        l = m["limits"]
        w(f"| {m['title']} | {l['max_use']:.3f} | {l['max_lat_ratio']:.3f} | {l['over_share']:.1%} | {l['max_beta_deg']:.1f}° | {l['top_kmh']:.0f} km/h |")
    w("")
    for c, m in M.items():
        t = m["train"]["new"]
        w(f"## {m['title']}")
        w("")
        w(f"sim2 training: best evaluation at update {t['best_update']} of {t['updates']}, {t['seconds'] / 60:.0f} min on {t['device']}"
          + (f"; Kink curriculum: 30 % of stints start 50–600 m before {t['focus_at']:.0f} m." if t.get("focus_at") else "."))
        w("")
        w(f"![speed]({c}-speed.png)")
        w("")
    w(f"_Report built in {secs / 60:.1f} min._")
    (out / "report.md").write_text("\n".join(L) + "\n")


if __name__ == "__main__":
    main()
