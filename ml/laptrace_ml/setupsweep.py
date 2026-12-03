"""Setup suggestions from the simulated car (#248).

The sim3 dynamic car (dynamics.py, #235) has a few parts a setup moves. This
sweeps each of them a step or two either side of the fitted car, drives a lap
with the trained sim3 policy on the nominal car and on held-out randomised cars
(and with env.py's line follower, and simlap's optimal-lap solver where the
change moves the limits), and keeps the changes worth more than 0.1 s that the
drivers agree on.

What is swept (a *model step*, not a click -- how many clicks it is depends on
the car):

- brake bias: the front brake share, +-2 / +-4 % points;
- mechanical balance (springs and anti-roll bars, front against rear): the rear
  axle's grip margin `lb` and its cornering stiffness `cr`, together, +-BAL_STEP
  per step (+ = more rear grip: softer rear bar or springs, or stiffer front);
- downforce (wing), cars with adjustable aero only (AERO): lateral and braking
  grip x (1 + AERO_GRIP k (v / V_AERO)^2), and drag up AERO_DRAG k (coasting
  and full-gas acceleration). The figures are assumed, not measured;
- tyre grip, +-1 / +-2 %: what getting the pressures into their window (or
  out of it) is worth. The model has no pressures, so this is a sensitivity,
  never a suggestion.

Not modelled: the differential (one rear axle, no left and right wheel),
dampers, ride height, camber and toe, tyre temperatures.

Confidence: the change against the nominal car, paired per car (the same
randomised car with and without it). The noise floor is what a 0.1 % grip
change does (the sim3 report saw a 0.01 % change flip a lap): a change counts
only past max(MIN_GAIN, NOISE_X x floor). `confidence()` has the rules.

Writes <out>/<combo>.json (crates/server/src/setupsim.rs serves it, the setup
pages show it). Never writes a setup.

Usage (from ml/, on the machine with the GPU; GPU work only while no game runs --
checked before every batch, the sweep stops if one starts):
  $PY -m laptrace_ml.setupsweep --run <sim3 run dir> --out <models>/setupsim \\
      --combo evo-kyalami-gp-ferrari_296_gt3
"""

from __future__ import annotations

import argparse
import copy
import json
import os
import time
from dataclasses import asdict
from pathlib import Path

import numpy as np

from . import rigbusy, simlap
from .dynamics import DynFit

MIN_GAIN = 0.1  # s: what a suggestion must be worth
CONTRA_S = 0.05  # s: another driver saying the other way by this much contradicts
NOISE_X = 3.0  # a change must be this many noise floors
PROBE = 0.001  # the noise probe: grip x (1 +- PROBE)
N_CARS = 12  # randomised cars beside the nominal one
SEED = 4248  # held out: training used other seeds, the sim3 report 4242
BAL_STEP = 0.03
AERO_GRIP = 0.015  # per wing step, at V_AERO
AERO_DRAG = 0.03  # per wing step
V_AERO = 200 / 3.6
FOLLOW_PACES = (0.95, 0.93, 0.98, 0.90)
AERO = ("ferrari_296_gt3", "296 gt3", "gt3", "gte", "lmp")  # cars whose aero is adjustable (name contains)

KNOBS = {
    "brake_bias": dict(label="Brake bias", setting="Brake bias", steps=(-4, -2, 2, 4),
                       step_text="{k:+d} % front",
                       what="The front share of the braking force."),
    "balance": dict(label="Mechanical balance", setting="Anti-roll bars / springs", steps=(-2, -1, 1, 2),
                    step_text="{k:+d} (toward the {side})",
                    what=f"Each step moves {BAL_STEP * 100:.0f} % of grip and cornering stiffness at the rear axle: "
                         "+ is more rear grip (softer rear bar or springs, or stiffer front), - is more rotation."),
    "aero": dict(label="Downforce", setting="Rear wing", steps=(-2, -1, 1, 2),
                 step_text="{k:+d} step{s}",
                 what=f"Each step: {AERO_GRIP * 100:.1f} % more grip at 200 km/h (less below, by speed squared) "
                      f"for {AERO_DRAG * 100:.0f} % more drag. Assumed figures, not measured."),
    "grip": dict(label="Tyre grip (pressures)", setting="Tyre pressures", steps=(-2, -1, 1, 2),
                 step_text="{k:+d} % grip",
                 what="What 1-2 % of tyre grip is worth: pressures in or out of their window. "
                      "The model has no pressures, so this says what is at stake, not which way to go."),
}
SENSITIVITY_ONLY = ("grip",)
NOT_MODELLED = [
    dict(key="diff", label="Differential", why="The model has one rear axle, no left and right wheel, so a diff does nothing in it."),
    dict(key="dampers", label="Dampers", why="No suspension travel in the model: only steady load transfer."),
    dict(key="ride_height", label="Ride height and rake", why="Only through downforce, and that is assumed."),
    dict(key="alignment", label="Camber and toe", why="Folded into the tyres' fitted grip; not separable."),
]


def has_aero(car: str) -> bool:
    c = car.lower().replace(" ", "_")
    return any(a.replace(" ", "_") in c for a in AERO)


def knobs_for(car: str) -> list[str]:
    return [k for k in KNOBS if k != "aero" or has_aero(car)]


def step_label(knob: str, k: int) -> str:
    side = "rear grip" if k > 0 else "front grip"
    return KNOBS[knob]["step_text"].format(k=k, s="" if abs(k) == 1 else "s", side=side)


# ---------------------------------------------------------------- the variants


def bin_speeds(env: simlap.Envelope) -> np.ndarray:
    """Each envelope bin's centre speed, m/s."""
    return (np.arange(len(env.lat)) + 0.5) * float(env.bin_kmh) / 3.6


def aero_env(env: simlap.Envelope, coast2: float, k: int) -> simlap.Envelope:
    """The envelope with k wing steps: grip x (1 + AERO_GRIP k (v/V_AERO)^2), full-gas
    acceleration less the extra drag AERO_DRAG k coast2 v^2."""
    v = bin_speeds(env)
    g = 1 + AERO_GRIP * k * (v / V_AERO) ** 2
    drag = AERO_DRAG * k * coast2 * v * v
    F = np.float32
    return simlap.Envelope(env.bin_kmh, (env.lat * g).astype(F), (env.brake * g).astype(F),
                           np.maximum(env.accel - drag, 0.05).astype(F), env.vmax, env.combine)


def grip_env(env: simlap.Envelope, g: float) -> simlap.Envelope:
    """The envelope with every tyre's grip x g (cornering and braking; the engine's acceleration as is)."""
    F = np.float32
    return simlap.Envelope(env.bin_kmh, (env.lat * g).astype(F), (env.brake * g).astype(F), env.accel, env.vmax, env.combine)


def grip_simlap_delta(track, k: int, sim_base: float) -> float:
    t = copy.copy(track)
    t.env = grip_env(track.env, 1 + k / 100)
    return _simlap_s(t) - sim_base


def variant(track, knob: str, k: int):
    """(track with the change, grip multiplier for every car). The track is a shallow copy:
    only dyn, env and the grip floor are replaced."""
    if knob == "grip":
        return track, 1 + k / 100
    t = copy.copy(track)
    P = DynFit(**{**asdict(track.dyn)})
    if knob == "brake_bias":
        P.brake_front = float(np.clip(P.brake_front + k / 100, 0.4, 0.9))
    elif knob == "balance":
        P.lb = float((1 + P.lb) * (1 + BAL_STEP * k) - 1)
        P.cr = float(P.cr * (1 + BAL_STEP * k))
    elif knob == "aero":
        t.env = aero_env(track.env, P.coast2, k)
        t.floor_ay = track.floor_ay * (1 + AERO_GRIP * k * (track.floor_v / V_AERO) ** 2)
        P.coast2 = float(P.coast2 * (1 + AERO_DRAG * k))
    else:
        raise ValueError(knob)
    t.dyn = P
    return t, 1.0


def scale_cars(cars: list[dict], g: float) -> list[dict]:
    return [{**c, "grip": float(c.get("grip", 1.0)) * g} for c in cars]


# ---------------------------------------------------------------- statistics


def paired(base: list, var: list) -> list[float]:
    """Lap time differences (variant - base) of the cars that finished both."""
    return [v - b for b, v in zip(base, var) if b is not None and v is not None]


def summary(base: list, var: list) -> dict:
    d = paired(base, var)
    med = float(np.median(d)) if d else None
    agree = float(np.mean([np.sign(x) == np.sign(med) for x in d])) if d and med else 0.0
    return dict(delta_s=med, agree=agree, n_paired=len(d), finished=sum(v is not None for v in var),
                finished_base=sum(b is not None for b in base), n=len(var))


def noise_floor(probes: list[dict]) -> float:
    """The noise of a lap time against a change too small to matter: the largest median |delta|
    of the probes (a 0.1 % grip change either way)."""
    m = [abs(p["delta_s"]) for p in probes if p.get("delta_s") is not None]
    return float(max(m)) if m else 0.0


def bar(floor: float) -> float:
    return max(MIN_GAIN, NOISE_X * floor)


def _contradicts(other: float | None, d: float) -> bool:
    return other is not None and np.sign(other) != np.sign(d) and abs(other) >= CONTRA_S


def confidence(s: dict, floor: float, follower_delta: float | None, simlap_delta: float | None = None) -> tuple[str, list[str]]:
    """'high' | 'medium' | 'low' | 'noise' and why. `s` is summary()'s. The RL driver laps under the
    limit (89-92 % of the optimal lap), so when the line follower or the optimal lap says the other
    way it is not a suggestion: at most 'low'."""
    why = []
    d = s["delta_s"]
    if d is None or s["n_paired"] < 5:
        return "low", [f"only {s['n_paired']} of {s['n']} cars finished with and without it"]
    if abs(d) < bar(floor):
        return "noise", [f"{abs(d):.2f} s is under the bar of {bar(floor):.2f} s"]
    lost = s["finished_base"] - s["finished"]
    if lost > 0:
        why.append(f"{lost} fewer car{'s' if lost > 1 else ''} finished")
    contra = False
    if _contradicts(follower_delta, d):
        why.append(f"the line follower disagrees ({follower_delta:+.2f} s)")
        contra = True
    if _contradicts(simlap_delta, d):
        why.append(f"the optimal lap disagrees ({simlap_delta:+.2f} s)")
        contra = True
    why.append(f"{s['agree'] * 100:.0f} % of {s['n_paired']} cars agree")
    if contra:
        return "low", why
    if s["agree"] >= 0.8 and lost <= 1:
        return "high", why
    if s["agree"] >= 0.65 and lost <= 2:
        return "medium", why
    return "low", why


def grip_per_pct(variants: list[dict]) -> float | None:
    """Seconds a lap per 1 % of tyre grip, from the optimal lap (the RL driver laps under the limit,
    so more grip barely helps it; the optimal lap is what grip is worth at the limit)."""
    sens = [v["simlap_delta_s"] / v["step"] for v in variants if v["knob"] == "grip" and v.get("simlap_delta_s") is not None]
    return float(np.median(sens)) if sens else None


def rescore(res: dict) -> dict:
    """Confidence and suggestions again from a sweep's stored figures (after a rule change)."""
    for v in res["variants"]:
        v["confidence"], v["why"] = confidence(v, res["noise_floor_s"], v["follower_delta_s"], v["simlap_delta_s"])
    res["suggestions"] = suggestions(res["variants"], res["noise_floor_s"])
    res["grip_s_per_pct"] = grip_per_pct(res["variants"])
    return res


def suggestions(variants: list[dict], floor: float) -> list[dict]:
    """The best step per knob that gains at least the bar with medium or high confidence."""
    out = []
    for knob in dict.fromkeys(v["knob"] for v in variants):
        if knob in SENSITIVITY_ONLY:
            continue
        ok = [v for v in variants if v["knob"] == knob and v["confidence"] in ("high", "medium")
              and v["delta_s"] is not None and v["delta_s"] <= -bar(floor)]
        if ok:
            best = min(ok, key=lambda v: v["delta_s"])
            out.append(dict(knob=knob, step=best["step"], label=KNOBS[knob]["label"], setting=KNOBS[knob]["setting"],
                            change=best["label"], delta_s=best["delta_s"], confidence=best["confidence"], why=best["why"]))
    return sorted(out, key=lambda s: s["delta_s"])


def caveats(info: dict, base_lap: float | None, simlap_s: float | None, follower_pace: float | None, aero: bool) -> list[str]:
    out = [
        "The car is the sim3 model fitted to your laps: a bicycle (one front and one rear axle) capped by the limits "
        "your own laps show. It changes how the driver gets to the limit, not the limit itself (except downforce).",
        "The driver is the sim3 policy trained on today's car. It has not adapted to the change, so a change that needs "
        "a different driving style looks worse here than it would after a few laps.",
        "Steps are model steps, not clicks. Try a suggestion one or two clicks at a time and check it on "
        "'What each setup change did' after 5+ laps.",
    ]
    if base_lap and simlap_s:
        out.append(f"The policy laps at {100 * simlap_s / base_lap:.0f} % of the optimal lap's pace "
                   f"({base_lap:.1f} s vs {simlap_s:.1f} s): it is not at the limit, so gains that only show at the limit can hide.")
    if follower_pace is None:
        out.append("The line follower did not finish a lap, so the policy is the only driver.")
    if aero:
        out.append("Downforce and drag per wing step are assumed figures; the direction is more telling than the size.")
    return out


# ---------------------------------------------------------------- driving (GPU)


def _policy_laps(track, norm, actor, dev, cars, kind="dynamic"):
    import torch

    from .env import drive_laps

    # A hand-written driver (tests) needs the environment: it has a bind(); a policy network does not.
    bind = getattr(actor, "bind", None)
    with torch.no_grad():
        return [t for _, t in drive_laps(track, norm, lambda x: actor(x), dev, cars, kind=kind, bind=bind)]


def _follower_lap(track, norm, dev, pace, grip=1.0):
    from .env import TrackingDriver, drive_lap

    drv = TrackingDriver(track, norm, dev, speed_scale=pace)
    _, t = drive_lap(track, norm, drv, dev, bind=drv.bind, car={"grip": grip} if grip != 1.0 else None)
    return t


def _simlap_s(track) -> float:
    line = simlap.prepare_line(track.p[:, 0], track.p[:, 1])
    return float(simlap.simulate(line, track.env, None).lap_s)


class GameRunning(RuntimeError):
    pass


def check_free():
    g = rigbusy.running()
    if g:
        raise GameRunning(f"{g[0]} is running (pid {g[1]}): stopping the sweep")


def sweep(track, norm, actor, dev, log=print, n_cars: int = N_CARS, gate=check_free) -> dict:
    from .rl import random_cars

    cars = [{}] + random_cars(n_cars, SEED)
    gate()
    base = _policy_laps(track, norm, actor, dev, cars)
    log(f"  base: nominal {base[0]}, finished {sum(t is not None for t in base)}/{len(base)}")
    pace = None
    fol_base = None
    for p in FOLLOW_PACES:
        fol_base = _follower_lap(track, norm, dev, p)
        if fol_base is not None:
            pace = p
            break
    sim_base = _simlap_s(track)
    probes = []
    for g in (1 + PROBE, 1 - PROBE):
        gate()
        probes.append(summary(base, _policy_laps(track, norm, actor, dev, scale_cars(cars, g))))
    floor = noise_floor(probes)
    log(f"  noise floor {floor:.3f} s, bar {bar(floor):.2f} s; follower at {pace}: {fol_base}")
    variants = []
    for knob in knobs_for(track.info["car"]):
        for k in KNOBS[knob]["steps"]:
            gate()
            t, g = variant(track, knob, k)
            s = summary(base, _policy_laps(t, norm, actor, dev, scale_cars(cars, g)))
            fd = None
            if pace is not None:
                fv = _follower_lap(t, norm, dev, pace, grip=g)
                fd = None if fv is None else fv - fol_base
            sd = _simlap_s(t) - sim_base if knob == "aero" else grip_simlap_delta(track, k, sim_base) if knob == "grip" else None
            level, why = confidence(s, floor, fd, sd)
            v = dict(knob=knob, step=k, label=step_label(knob, k), **s, follower_delta_s=fd, simlap_delta_s=sd,
                     confidence=level, why=why)
            variants.append(v)
            log(f"  {knob} {k:+d}: {s['delta_s'] if s['delta_s'] is None else round(s['delta_s'], 3)} s "
                f"({s['finished']}/{s['n']} finished, agree {s['agree']:.2f}) follower {fd} simlap {sd} -> {level}")
    info = track.info
    per_pct = grip_per_pct(variants)
    return dict(
        game=info["game"], track=info["track"], layout=info["layout"], car=info["car"], combo=track.combo,
        generated=int(time.time() * 1000),
        base=dict(lap_s=base[0], finished=sum(t is not None for t in base), n=len(base), simlap_s=sim_base,
                  follower_pace=pace, follower_lap_s=fol_base),
        noise_floor_s=floor, bar_s=bar(floor), min_gain_s=MIN_GAIN,
        car_model=dict(brake_front=track.dyn.brake_front, lb=track.dyn.lb, cf=track.dyn.cf, cr=track.dyn.cr,
                       understeer_deg_per_g=float(np.degrees(1 / track.dyn.cf - 1 / track.dyn.cr))),
        knobs=[dict(key=k, label=KNOBS[k]["label"], setting=KNOBS[k]["setting"], what=KNOBS[k]["what"],
                    sensitivity_only=k in SENSITIVITY_ONLY) for k in knobs_for(info["car"])],
        not_modelled=NOT_MODELLED + ([] if has_aero(info["car"]) else
                                     [dict(key="aero", label="Downforce", why="This car has no adjustable aero.")]),
        variants=variants,
        suggestions=suggestions(variants, floor),
        grip_s_per_pct=per_pct,
        caveats=caveats(info, base[0], sim_base, pace, has_aero(info["car"])),
    )


def _s(x):
    return "—" if x is None else f"{x:+.2f} s"


def markdown(results: list[dict]) -> str:
    """A report of sweeps (setupsweep's JSON), for ml/reports/."""
    out = ["# Setup suggestions from the simulated car (#248)", "",
           "Each setup part the sim3 car models, a step or two either side, lapped by the sim3 RL policy on the nominal car "
           f"and {N_CARS} held-out randomised cars (paired: the same car with and without the change), by the line follower, "
           "and by simlap's optimal lap where the change moves the limits. A change counts from "
           f"max({MIN_GAIN} s, {NOISE_X:.0f} x the noise floor); the floor is what a {PROBE * 100:.1f} % grip change does. "
           "Reproduce with `python -m laptrace_ml.setupsweep --run <sim3 run>` (see the module docstring).", ""]
    for r in results:
        b = r["base"]
        out += [f"## {r['track']} {r['layout']} · {r['car']}".replace("  ", " "), "",
                f"RL driver {b['lap_s'] and round(b['lap_s'], 3)} s ({b['finished']}/{b['n']} cars finished), optimal lap "
                f"{b['simlap_s'] and round(b['simlap_s'], 3)} s, line follower at {b['follower_pace']} pace {b['follower_lap_s'] and round(b['follower_lap_s'], 3)} s. "
                f"Noise floor {r['noise_floor_s']:.3f} s, bar {r['bar_s']:.2f} s. {r.get('minutes', '?')} min on {r.get('device', '?')}.", ""]
        if r["suggestions"]:
            out += ["**Worth trying:**", ""] + [f"- {s['setting']} {s['change']}: {_s(s['delta_s'])} ({s['confidence']}; {'; '.join(s['why'])})" for s in r["suggestions"]] + [""]
        else:
            out += [f"**Nothing worth more than {r['bar_s']:.2f} s that the drivers agree on.**", ""]
        if r.get("grip_s_per_pct") is not None:
            out += [f"1 % of tyre grip is worth {abs(r['grip_s_per_pct']):.2f} s a lap (pressures: what is at stake, not a direction).", ""]
        out += ["| Setting | Change | RL driver (median, paired) | cars agreeing | finished | line follower | optimal lap | confidence |",
                "|---|---|---|---|---|---|---|---|"]
        for v in r["variants"]:
            out.append(f"| {KNOBS[v['knob']]['setting']} | {v['label']} | {_s(v['delta_s'])} | {round(v['agree'] * v['n_paired'])}/{v['n_paired']} | "
                       f"{v['finished']}/{v['n']} | {_s(v['follower_delta_s'])} | {_s(v['simlap_delta_s'])} | {v['confidence']} |")
        out += ["", "Caveats:", ""] + [f"- {c}" for c in r["caveats"]] + [""]
    return "\n".join(out)


def main():
    import torch  # noqa: F401 -- fail early without the venv

    from .report_sim2 import load
    from .train import pick_device

    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--run", type=Path, help="a sim3 run dir (work/{data,rl}); needed except for --report")
    models = Path(os.environ.get("LAPTRACE_ML_MODELS") or Path.home() / "laptrace-ml" / "models")
    ap.add_argument("--out", type=Path, default=models / "setupsim", help="default: setupsim/ in LAPTRACE_ML_MODELS (the server reads it there)")
    ap.add_argument("--combo", action="append")
    ap.add_argument("--gpu", default="3070")
    ap.add_argument("--cars", type=int, default=N_CARS)
    ap.add_argument("--report", type=Path, help="only rescore the sweeps in --out and write <report>/report.md")
    a = ap.parse_args()
    if a.report:
        res = []
        for p in sorted(a.out.glob("*.json")):
            r = json.loads(p.read_text())
            if any(v["knob"] == "grip" and v.get("simlap_delta_s") is None for v in r["variants"]) and a.run:
                tr = load(a.run, r["combo"], "cpu")["track"]
                for v in r["variants"]:
                    if v["knob"] == "grip":
                        v["simlap_delta_s"] = grip_simlap_delta(tr, v["step"], r["base"]["simlap_s"])
            r = rescore(r)
            p.write_text(json.dumps(r, indent=1))
            res.append(r)
        a.report.mkdir(parents=True, exist_ok=True)
        (a.report / "report.md").write_text(markdown(res))
        print(f"{len(res)} sweep(s) -> {a.report / 'report.md'}")
        return
    if a.run is None:
        ap.error("--run is needed to sweep")
    dev = pick_device(a.gpu)
    a.out.mkdir(parents=True, exist_ok=True)
    combos = a.combo or json.loads((a.run / "work" / "data" / "manifest.json").read_text())
    for combo in combos:
        if not (a.run / "work" / "rl" / f"{combo}.rl.pt").exists():
            print(f"{combo}: no trained policy, skipped")
            continue
        t0 = time.time()
        print(combo, flush=True)
        r = load(a.run, combo, dev)
        res = sweep(r["track"], r["norm"], r["actor"], dev, log=lambda s: print(s, flush=True), n_cars=a.cars)
        res["run"] = a.run.name  # the folder name only: no home path in a file that may be shared
        res["minutes"] = round((time.time() - t0) / 60, 1)
        res["device"] = str(torch.cuda.get_device_name(dev)) if dev.type == "cuda" else "cpu"
        (a.out / f"{combo}.json").write_text(json.dumps(res, indent=1))
        print(f"  {len(res['suggestions'])} suggestion(s) -> {a.out / (combo + '.json')} in {res['minutes']} min", flush=True)


if __name__ == "__main__":
    main()
