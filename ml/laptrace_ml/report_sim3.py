"""sim3 report (#98): the sim3 car and policies against sim2's and phase 3's, per combo.

- the car: sim2's fit vs sim3's (replay error on held-out laps, tyres, yaw
  inertia, dead time, brake balance), and the line-follower check -- the
  hand-written driver's lap at 95 / 98 / 100 % of simlap's speeds in each car;
- lap times, nominal car: phase 3 in its point car, phase 3's policy in the
  sim3 car, the DAgger warm start (bc.py), and the sim3 PPO policy;
- robustness: 20 held-out randomised cars (a seed training never used) plus
  the four corners of the randomisation box, sim3 vs phase 3's policy in the
  sim3 car vs phase 3 in its own point car;
- drive.py's replay of the driver's best lap, phase 3 vs sim3 policy;
- training: the curriculum (governor, randomisation width) and evaluations;
- the limits check on sim3's nominal lap.

Writes <reports>/<name>/{metrics.json, report.md, <combo>-speed.png}; a
`notes.md` beside them (findings written by hand) is inserted at the top.

Usage (on the game PC, from ml/):
  $PY -m laptrace_ml.report_sim3 --new RUN-sim3 --sim2 RUN-sim2 --old RUN --reports DIR --name 2026-12-02-sim3
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import time
from pathlib import Path

import numpy as np
import torch

from . import simlap
from .dynamics import DynFit
from .env import GAIN_RAND, GRIP_RAND, LAG_MAX, Track, TrackingDriver, drive_lap, drive_laps
from .report_sim2 import fmt, limits, load, replay_best, speed_plot, summarise
from .rl import Actor, random_cars
from .train import GRU, pick_device

HELD_OUT_SEED = 4242
N_RANDOM = 20
LAG_MS = round(LAG_MAX * 1000 / 30)
CORNERS = [
    dict(grip=1 - GRIP_RAND, gain=1 - GAIN_RAND, lag=LAG_MAX, noise=True, name=f"least grip, slowest steering, +{LAG_MS} ms lag"),
    dict(grip=1 - GRIP_RAND, gain=1 + GAIN_RAND, lag=LAG_MAX, noise=True, name=f"least grip, quickest steering, +{LAG_MS} ms lag"),
    dict(grip=1 + GRIP_RAND, gain=1 - GAIN_RAND, lag=0, noise=True, name="most grip, slowest steering, no added lag"),
    dict(grip=1 + GRIP_RAND, gain=1 + GAIN_RAND, lag=LAG_MAX, noise=True, name=f"most grip, quickest steering, +{LAG_MS} ms lag"),
]
FOLLOW_SCALES = (0.95, 0.98, 1.0)


def cars():
    return random_cars(N_RANDOM, HELD_OUT_SEED) + [{k: v for k, v in c.items() if k != "name"} for c in CORNERS]


def run_cars(track, norm, actor, dev, kind, cs):
    with torch.no_grad():
        return drive_laps(track, norm, lambda x: actor(x), dev, cs, kind=kind)


def follower(track, norm, dev) -> dict:
    out = {}
    for sc in FOLLOW_SCALES:
        drv = TrackingDriver(track, norm, dev, speed_scale=sc)
        traj, lap = drive_lap(track, norm, drv, dev, bind=drv.bind)
        out[str(sc)] = dict(lap_s=lap, reached=float(traj["station"][-1]))
    return out


def pct(a, b):
    return f"{100 * a / b:.1f} %" if a and b else "—"


def dnf(r):
    return "—" if r["dnf_median_m"] is None else f"{r['dnf_median_m']:.0f} m"


def lap_cell(t, reached):
    return fmt(t) if t is not None else f"DNF at {reached:.0f} m"


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--new", type=Path, required=True, help="the sim3 run dir (laptrace-copy.db, work/{data,bc,rl})")
    ap.add_argument("--sim2", type=Path, required=True, help="the sim2 run dir (its fitted cars)")
    ap.add_argument("--old", type=Path, required=True, help="the phase-3 run dir")
    ap.add_argument("--reports", type=Path, default=Path("reports"))
    ap.add_argument("--name", required=True)
    ap.add_argument("--gpu", default="3070")
    ap.add_argument("--combo", action="append")
    a = ap.parse_args()
    dev = pick_device(a.gpu)
    out = a.reports / a.name
    out.mkdir(parents=True, exist_ok=True)
    db = a.new / "laptrace-copy.db"
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    combos = a.combo or json.loads((a.new / "work" / "data" / "manifest.json").read_text())
    M = {}
    t0 = time.time()
    for combo in combos:
        if not (a.new / "work" / "rl" / f"{combo}.rl.pt").exists():
            print(f"{combo}: not trained, skipped")
            continue
        print(combo, flush=True)
        new = load(a.new, combo, dev)
        tr = new["track"]
        old = load(a.old, combo, dev, dyn=None)
        old_dyn = load(a.old, combo, dev, dyn=tr.dyn)
        bc_actor = None
        bp = a.new / "work" / "bc" / f"{combo}.bc.pt"
        if bp.exists():
            ck = torch.load(bp, map_location=dev, weights_only=False)
            bc_actor = Actor(GRU(ck["d_in"])).to(dev)
            bc_actor.load_state_dict(ck["actor"])
            bc_actor.eval()
        sim2_dyn = DynFit.load(a.sim2 / "work" / "data" / f"{combo}.dyn.json") if (a.sim2 / "work" / "data" / f"{combo}.dyn.json").exists() else None
        info = tr.info
        best = tr.laps[tr.best_k]
        ep = new["data"] / f"{combo}.edges.json"
        edges = json.loads(ep.read_text()) if ep.exists() else None
        res = simlap.compute(conn, info["game"], info["track"], info["layout"], info["car"], edges["center"] if edges and not edges.get("approx") else None)
        cs = cars()
        r_new = run_cars(tr, new["norm"], new["actor"], dev, "dynamic", [{}] + cs)
        r_old_dyn = run_cars(old_dyn["track"], old_dyn["norm"], old_dyn["actor"], dev, "dynamic", [{}] + cs)
        r_old_pt = run_cars(old["track"], old["norm"], old["actor"], dev, "point", [{}] + cs)
        r_bc = run_cars(tr, new["norm"], bc_actor, dev, "dynamic", [{}] + cs) if bc_actor is not None else None
        fol = dict(sim3=follower(tr, new["norm"], dev))
        if sim2_dyn is not None:
            tr2 = Track(new["data"], combo, tr.env, dyn=sim2_dyn)
            fol["sim2"] = follower(tr2, new["norm"], dev)
        rep = {}
        for name, r in (("old", old), ("new", new)):
            try:
                rep[name] = replay_best(r["model"], r["data"], combo, db)
            except (SystemExit, Exception) as e:  # noqa: BLE001 -- the report still gets written
                rep[name] = dict(error=str(e))
        title = f"{info['track']} {info['layout']} · {info['car']}".replace("  ", " ")
        speed_plot(out / f"{combo}-speed.png", tr, best,
                   {"phase 3 (point car)": r_old_pt[0][0], "warm start (DAgger) in the sim3 car": r_bc[0][0] if r_bc else None, "sim3 (PPO, sim3 car)": r_new[0][0]},
                   f"{title}: speed along the line")
        hist = new["rj"].get("history", [])
        M[combo] = dict(
            title=title, driver_best_s=best["meta"]["lap_ms"] / 1000, simlap_s=float(res.sim.lap_s), simlap_line=res.line_kind,
            dyn={k: v for k, v in tr.dyn.to_json().items() if k != "fit"}, fit=tr.dyn.fit,
            sim2_dyn={k: v for k, v in sim2_dyn.to_json().items() if k != "fit"} if sim2_dyn else None, sim2_fit=sim2_dyn.fit if sim2_dyn else None,
            follower=fol,
            lap=dict(new=r_new[0][1], new_reached=float(r_new[0][0]["station"][-1]), bc=r_bc[0][1] if r_bc else None,
                     bc_reached=float(r_bc[0][0]["station"][-1]) if r_bc else None, old_point=r_old_pt[0][1], old_point_reached=float(r_old_pt[0][0]["station"][-1]),
                     old_dynamic=r_old_dyn[0][1], old_dynamic_reached=float(r_old_dyn[0][0]["station"][-1])),
            robust=dict(new=summarise(r_new[1 : 1 + N_RANDOM]), bc=summarise(r_bc[1 : 1 + N_RANDOM]) if r_bc else None,
                        old_dynamic=summarise(r_old_dyn[1 : 1 + N_RANDOM]), old_point=summarise(r_old_pt[1 : 1 + N_RANDOM])),
            corners=dict(new=[x[1] for x in r_new[1 + N_RANDOM :]], old_dynamic=[x[1] for x in r_old_dyn[1 + N_RANDOM :]], old_point=[x[1] for x in r_old_pt[1 + N_RANDOM :]]),
            replay=rep, limits=limits(r_new[0][0]),
            train=dict(best_update=new["rj"].get("best_update"), seconds=new["rj"].get("train_seconds"), focus_at=new["rj"].get("focus_at"),
                       updates=hist[-1]["update"] if hist else 0, device=new["rj"].get("device_name"),
                       curriculum=[dict(update=h["update"], **h["capped"]) for h in hist if h.get("capped")],
                       evals=[dict(update=h["update"], lap_s=h["lap_s"], dist=h["dist"], rand=f"{h.get('rand_finished')}/{h.get('rand_cars')}") for h in hist]),
            bc=json.loads((a.new / "work" / "bc" / f"{combo}.bc.json").read_text()).get("best") if (a.new / "work" / "bc" / f"{combo}.bc.json").exists() else None,
        )
        print(json.dumps({k: M[combo][k] for k in ("lap", "follower")}, default=str)[:800], flush=True)
    (out / "metrics.json").write_text(json.dumps(M, indent=1, default=float))
    write_md(out, M, a, time.time() - t0)
    print(f"report: {out / 'report.md'}")


def write_md(out: Path, M: dict, a, secs: float):
    L = []
    w = L.append
    w("# ML driver, sim3 — a drivable dynamic car, warm-started and curriculum-trained\n")
    w(f"Generated {time.strftime('%Y-%m-%d %H:%M')}. Part of #98. Reproduce with `ml/run_sim3.sh`. "
      f"sim3 models: `{a.new}`; sim2's fits: `{a.sim2}`; phase-3 models: `{a.old}`.\n")
    notes = out / "notes.md"
    if notes.exists():
        w(notes.read_text().strip() + "\n")
    w("## Lap times (nominal car)\n")
    w("Each lap starts on the same straight at the driver's speed. *Phase 3* = the 2026-12-02 policies in their point car; "
      "*phase 3 in sim3 car* = the same policy in the sim3 bicycle; *warm start* = bc.py's DAgger student before PPO; *sim3* = after PPO.\n")
    w("| Combo | Driver's best | simlap | phase 3 (point car) | phase 3 in sim3 car | warm start | sim3 | sim3 vs simlap |")
    w("|---|---|---|---|---|---|---|---|")
    for m in M.values():
        l = m["lap"]
        w(f"| {m['title']} | {fmt(m['driver_best_s'])} | {fmt(m['simlap_s'])} | {lap_cell(l['old_point'], l['old_point_reached'])} | "
          f"{lap_cell(l['old_dynamic'], l['old_dynamic_reached'])} | {lap_cell(l['bc'], l['bc_reached'] or 0) if l['bc_reached'] is not None else '—'} | "
          f"{lap_cell(l['new'], l['new_reached'])} | {pct(m['simlap_s'], l['new'])} |")
    w("\n## Robustness: 20 held-out randomised cars\n")
    w(f"Drawn with a seed training never used ({HELD_OUT_SEED}): grip ×{1 - GRIP_RAND:.2f}–{1 + GRIP_RAND:.2f}, steering gain ×{1 - GAIN_RAND:.2f}–{1 + GAIN_RAND:.2f}, "
      f"added input lag 0–{LAG_MS} ms on top of the car's own dead time, telemetry noise on. One lap each from the same start.\n")
    w("| Combo | policy | car | finished | median lap | slowest | DNFs got (median) |")
    w("|---|---|---|---|---|---|---|")
    for m in M.values():
        for key, pol, carn in (("old_point", "phase 3", "point (its own)"), ("old_dynamic", "phase 3", "sim3 bicycle"), ("bc", "warm start", "sim3 bicycle"), ("new", "sim3", "sim3 bicycle")):
            r = m["robust"].get(key)
            if not r:
                continue
            w(f"| {m['title']} | {pol} | {carn} | {r['finished']}/{r['n']} | {fmt(r['median'])} | {fmt(r['worst'])} | {dnf(r)} |")
    w("\nThe four corners of the randomisation box (sim3 / phase 3 in the sim3 car / phase 3 in its point car):\n")
    w("| Combo | " + " | ".join(c["name"] for c in CORNERS) + " |")
    w("|---|" + "---|" * len(CORNERS))
    for m in M.values():
        c = m["corners"]
        w(f"| {m['title']} | " + " | ".join(f"{fmt(x)} / {fmt(y)} / {fmt(z)}" for x, y, z in zip(c["new"], c["old_dynamic"], c["old_point"])) + " |")
    w("\n## drive.py replay of the driver's best lap\n")
    w("`drive replay --lap best`: his best lap played to the policy as live telemetry; its inputs compared with his at the same moment (the car does not respond to the policy). Lower is closer.\n")
    w("| Combo | model | frames | steer error (mean abs) | steer correlation | same steering side | brakes when he brakes | flat when he is flat | gas / brake error |")
    w("|---|---|---|---|---|---|---|---|---|")
    for m in M.values():
        for k, name in (("old", "phase 3"), ("new", "sim3")):
            r = m["replay"].get(k, {})
            if "error" in r or not r:
                w(f"| {m['title']} | {name} | error: {r.get('error', 'none')} | | | | | | |")
                continue
            g = lambda key, f="{:.3f}": f.format(r[key]) if r.get(key) is not None else "—"
            w(f"| {m['title']} | {name} | {r.get('frames', '—')} | {g('steer_mae', '{:.4f}')} (his spread {g('steer_scale')}) | {g('steer_corr_with_driver')} | {g('steer_same_side')} | "
              f"{g('brake_when_driver_brakes')} | {g('gas_when_driver_flat')} | {g('gas_mae', '{:.2f}')} / {g('brake_mae', '{:.2f}')} |")
    w("\n## The car\n")
    w("**Line-follower check**: env.py's hand-written driver (bc.py's teacher) chasing simlap's own speed profile at 95 / 98 / 100 % on the reference line, "
      "in sim2's car and in sim3's. Lap time as a share of simlap's (higher is better; ≥ 95 % was the target).\n")
    w("| Combo | car | " + " | ".join(f"{int(s * 100)} % pace" for s in FOLLOW_SCALES) + " |")
    w("|---|---|" + "---|" * len(FOLLOW_SCALES))
    for m in M.values():
        for k in ("sim2", "sim3"):
            f = m["follower"].get(k)
            if not f:
                continue
            cells = [f"{pct(m['simlap_s'], f[str(s)]['lap_s'])} ({fmt(f[str(s)]['lap_s'])})" if f[str(s)]["lap_s"] else f"DNF at {f[str(s)]['reached']:.0f} m" for s in FOLLOW_SCALES]
            w(f"| {m['title']} | {k} | " + " | ".join(cells) + " |")
    w("\n**Steering response**, replaying the driver's own steering from his own state for 1.5 s (held-out laps; lower is better):\n")
    w("| Combo | sim3 bicycle | sim2 bicycle | phase 3 map | steering ignored |")
    w("|---|---|---|---|---|")
    for m in M.values():
        f, f2 = m["fit"], m["sim2_fit"] or {}
        w(f"| {m['title']} | {f['bicycle_test_m']:.2f} m | {f2.get('bicycle_test_m', float('nan')):.2f} m | {f['point_test_m']:.2f} m | {f['ignored_test_m']:.2f} m |")
    w("\n| Combo | car | wheel angle per steer unit | cornering stiffness front / rear | yaw inertia factor | dead time | relaxation length | column lag | brake front | axle margin / load exp. / rear margin |")
    w("|---|---|---|---|---|---|---|---|---|---|")
    for m in M.values():
        for k, d in (("sim2", m["sim2_dyn"]), ("sim3", m["dyn"])):
            if not d:
                continue
            w(f"| {m['title']} | {k} | {d['G']:.3f} rad | {d['cf']:.0f} / {d['cr']:.0f} /rad | {d['ki']:.1f} | {d.get('delay', 0) * 33:.0f} ms | {d.get('sigma', 0):.1f} m | "
              f"{d['tau_s'] * 1000:.0f} ms | {d['brake_front'] * 100:.0f} % | {d.get('am', 0):.2f} / {d.get('lx', 1):.1f} / {d['lb']:.2f} |")
    w("\n**Limits (no exploit)** on sim3's nominal lap: the envelope caps the whole car every substep.\n")
    w("| Combo | max grip use | max lateral / limit | time asking for more than the grip | max body slip | top speed |")
    w("|---|---|---|---|---|---|")
    for m in M.values():
        x = m["limits"]
        w(f"| {m['title']} | {x['max_use']:.3f} | {x['max_lat_ratio']:.3f} | {x['over_share'] * 100:.1f}% | {x['max_beta_deg']:.1f}° | {x['top_kmh']:.0f} km/h |")
    for combo, m in M.items():
        t = m["train"]
        w(f"\n## {m['title']}\n")
        bc = m.get("bc") or {}
        w(f"Warm start: DAgger round {bc.get('round', '—')} kept (nominal lap {fmt(bc.get('lap_s'))}, randomised {bc.get('rand_finished', '—')}/{bc.get('rand_cars', '—')}). "
          f"PPO: best evaluation at update {t['best_update']} of {t['updates']}, {(t['seconds'] or 0) / 60:.0f} min on {t['device']}"
          + (f"; Kink curriculum at {t['focus_at']:.0f} m" if t.get("focus_at") else "") + ".\n")
        if t["curriculum"]:
            steps = ", ".join(f"{c['cap']:.2f} at update {c['update']} ({'lap' if c['lap_s'] else 'DNF'})" for c in t["curriculum"])
            w(f"Speed governor evaluations (share of simlap's speed): {steps}.\n")
        w(f"![speed]({combo}-speed.png)\n")
    w(f"\n_Report built in {secs / 60:.1f} min._\n")
    (out / "report.md").write_text("\n".join(L))


if __name__ == "__main__":
    main()
