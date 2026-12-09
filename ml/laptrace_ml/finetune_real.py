"""Fine-tune the RL driver in the sim3 car corrected by real laps (#249).

sysid.py fits the sim3 car to what the real car did in shadow sessions. This
takes the sim3 policy (the one trained in the uncorrected car), and runs PPO
(rl.ppo, the same settings realtrain.py uses between real runs, with sim3's
domain randomisation) in the corrected car, starting from that policy and
anchored to it, and keeps the policy with the best lap in the corrected car.

Before and after, the policies are driven in the corrected car (the nominal
car plus 20 held-out randomised ones, seed 4242 as report_sim3.py) and in the
sim3 car as trained. A new policy is **accepted** only if it completes the
corrected car's lap, faster than the sim3 policy there (or the sim3 policy did
not finish), and finishes at least as many randomised cars. Accepted policies
are written as `<combo>.rl.pt` + `.rl.json` (drive.py's names); rejected ones
as `<combo>.rejected.pt`, a name nothing loads.

The run directory is versioned beside the phase-3 ones
(`~/laptrace-ml/models/<date>-sim2real/`, drive.py's layout:
`work/rl`, `work/data`, `sysid`, `shadow`, `report`). models.py (#234) treats a
run as finished, and so lets the RL driver pick its models automatically, only
once it holds a README.md or DONE: `report` writes `report/report.md`, and
`run_sim2real.sh` copies it to README.md only with FINISH=1. Without it the
models are used only when chosen by hand.

From the night loop (nightlearn.py, #357) it also gets `launch`: the
hand-over states of the RL driver's real episodes and the states it drove
into after. Then the policy is evaluated (before, after, and for the best
update) from the median hand-over instead of the flying start (`flying` keeps
the flying start's result for comparison), and LAUNCH_SHARE of the training
stints start at those states, jittered, at launch speeds (LAUNCH_KMH), with
wider steering exploration and a lighter anchor to the parent (LAUNCH_PPO): the
dataset's starts are your laps, never slower than ~90 km/h at Lime Rock, and a
policy that never started slow left the road 39-67 m after a 40-55 km/h
hand-over, in the sim as in AC.

Also reported: on held-out real laps, how far each policy's commands are from
the driver's own inputs (shadow.py's replay, the same frames sysid.py used).

    python -m laptrace_ml.finetune_real train --base-run RUN --run OUT --db COPY [--combo C] [--gpu 3070]
    python -m laptrace_ml.finetune_real report --run OUT
"""

from __future__ import annotations

import argparse
import json
import shutil
import sqlite3
import time
from pathlib import Path

import numpy as np

from . import sysid as S

EVAL_SEED = 4242
EVAL_CARS = 20
SUFFIX_OK, SUFFIX_REJECTED = ".rl.pt", ".rejected.pt"
LAUNCH_SHARE = 0.5  # of the training stints, from the real hand-overs and drifts (nightlearn's `launch`)
# PPO from the launch: the sim3 settings explore +-0.003 of steering (log-std -3), and 300 updates learnt
# nothing from the launch (2026-12-06: 54 m -> 54 m); with these, 54 m -> 223 m in 10 minutes.
LAUNCH_PPO = dict(init_std=(-1.6, -1.6, -1.6), anchor=0.005, lr=2e-4)
# ...but only for a policy that cannot lap from the launch yet. One that laps is at the
# grip limit already: that much steering noise and that light an anchor put it off from
# the first update, and 15 minutes never got the lap back (2026-12-07, gen 6 and the
# mix-001 line's gen 1: best update 0, "not faster ... 1:07.700 vs 1:07.700").
LAUNCH_KMH = (40.0, 70.0)  # the launch's speeds: explore.py hands over at 40-55 km/h, the launch tops out at 70
LAUNCH_JITTER = dict(station=8.0, offset=0.25, heading=0.02, steer=0.01)  # 1 sd around a real state
DRIFT_PART = 1 / 3  # of the launch stints: from the states the real car drifted into (the rest: hand-overs)


def ppo_overrides(flying, before: dict) -> dict:
    """The launch PPO settings when they are needed: launch data, and no lap from the launch yet."""
    if flying is None or (before.get("corrected") or {}).get("lap_s") is not None:
        return {}
    return dict(LAUNCH_PPO)


def lap_str(s) -> str:
    if s is None:
        return "DNF"
    return f"{int(s // 60)}:{s % 60:06.3f}"


def train_args(updates: int, minutes: float, envs: int, seed: int, partial: Path | None):
    """rl.ppo's settings: realtrain.Trainer's fine-tune, with sim3's dynamic car and randomisation."""
    return argparse.Namespace(envs=envs, rollout=64, stint=450, updates=updates, minutes=minutes, warmup=10, epochs=4, minibatch=4096,
                              lr=1e-4, lr_critic=5e-4, gamma=0.995, lam=0.95, clip=0.2, anchor=0.02, eval_every=10, focus_offs=0.5,
                              seed=seed, kind="dynamic", rand=True, focus_at=None, focus_share=0.3, partial=partial,
                              init_std=(-3.0, -1.6, -1.6), speed_start=None, speed_step=0.1, rand_start=1.0,
                              gas_floor=None, reward=None, off_penalty=None)


def launch_eval(launch: dict) -> list[float]:
    """The evaluation start from the real hand-overs: the median of each of station, offset, heading, speed, steer."""
    h = np.asarray(launch["handover"], float)
    return [float(x) for x in np.median(h, axis=0)]


def launch_starts(launch: dict, n_base: int, share: float = LAUNCH_SHARE, seed: int = 0, length: float | None = None) -> np.ndarray:
    """Training start states (station, offset, heading, speed m/s, steer) to add to the dataset's `n_base`
    so they make up `share` of the starts: around the real hand-overs at LAUNCH_KMH speeds, and
    (DRIFT_PART of them) around the states the real car drifted into, at their own speed."""
    hand = np.asarray(launch.get("handover") or [], float).reshape(-1, 5)
    drift = np.asarray(launch.get("drift") or [], float).reshape(-1, 5)
    if not len(hand) or share <= 0:
        return np.zeros((0, 5))
    n = int(round(share / (1 - share) * n_base))
    n_d = int(round(n * DRIFT_PART)) if len(drift) else 0
    rng = np.random.default_rng(seed)
    j = LAUNCH_JITTER

    def jitter(rows: np.ndarray, k: int) -> np.ndarray:
        x = rows[rng.integers(0, len(rows), k)].copy()
        x[:, 0] += rng.normal(0, j["station"], k)
        x[:, 1] += rng.normal(0, j["offset"], k)
        x[:, 2] += rng.normal(0, j["heading"], k)
        x[:, 4] += rng.normal(0, j["steer"], k)
        return x

    a = jitter(hand, n - n_d)
    a[:, 3] = rng.uniform(*LAUNCH_KMH, len(a)) / 3.6
    out = np.concatenate([a, jitter(drift, n_d)]) if n_d else a
    if length:
        out[:, 0] = np.mod(out[:, 0], length)
    return out


def with_launch(track, launch: dict, seed: int = 0):
    """A shallow copy of an env.Track that starts LAUNCH_SHARE of its stints from the real launch and
    evaluates from the median real hand-over (`flying_start` keeps the old evaluation start)."""
    import copy

    t = copy.copy(track)
    extra = launch_starts(launch, len(track.starts), seed=seed, length=track.length).astype(track.starts.dtype)
    t.starts = np.concatenate([track.starts, extra])
    t.flying_start = track.eval_start()
    ev = launch_eval(launch)
    t.eval_start = lambda: list(ev)
    return t


def evaluate(track, norm, actor, dev, start=None) -> dict:
    """Nominal + EVAL_CARS randomised cars (held-out seed) in one batch."""
    import torch

    from .env import drive_laps
    from .rl import random_cars

    actor = actor.to(dev).eval()
    with torch.no_grad():
        res = drive_laps(track, norm, lambda x: actor(x), dev, [{}] + random_cars(EVAL_CARS, EVAL_SEED), start=start, kind="dynamic")
    rob = [r[1] for r in res[1:]]
    fin = [x for x in rob if x is not None]
    reach = [float(r[0]["station"][-1]) for r in res[1:]]
    return dict(lap_s=res[0][1], reached_m=round(float(res[0][0]["station"][-1]), 1), rand_finished=len(fin), rand_cars=len(rob),
                rand_median_s=float(np.median(fin)) if fin else None, rand_mean_m=round(float(np.mean(reach)), 1) if reach else None)


def accept(before: dict, after: dict) -> tuple[bool, str]:
    if after["lap_s"] is None:
        return False, "the fine-tuned policy does not complete the corrected car's lap"
    if before["lap_s"] is not None and after["lap_s"] >= before["lap_s"] - 1e-3:
        return False, f"not faster in the corrected car ({lap_str(after['lap_s'])} vs {lap_str(before['lap_s'])})"
    if after["rand_finished"] < before["rand_finished"]:
        return False, f"finishes fewer randomised cars ({after['rand_finished']} vs {before['rand_finished']})"
    return True, f"corrected-car lap {lap_str(before['lap_s'])} -> {lap_str(after['lap_s'])}, randomised cars finished {before['rand_finished']} -> {after['rand_finished']}/{after['rand_cars']}"


def agreement(model: Path, data: Path, combo: str, db: Path, lap_ids: list[int]) -> dict | None:
    """shadow.py's replay of held-out real laps: mean |policy - driver| for steer, gas, brake."""
    from . import drive as D
    from . import shadow as SH

    ids = [i for i in lap_ids if i < S.LIVE_LAP_BASE]
    if not ids:
        return None
    rows = SH.lap_rows(db, ids, None, None, len(ids))
    pol = D.load_policy(model, data, combo)
    log = SH.ShadowLog(None, {})
    SH.run_replay(pol, rows, log)
    fr = [r for r in log.rows if "cs" in r and not r.get("bad")]
    if not fr:
        return None
    m = lambda a, b: float(np.mean([abs(f[a] - f[b]) for f in fr if f[a] is not None and f[b] is not None]))
    return dict(frames=len(fr), steer=m("cs", "gs"), gas=m("cg", "gg"), brake=m("cb", "gb"))


def prepare_data(base_data: Path, run: Path, combo: str, sj: dict) -> Path:
    """The run's own dataset: a copy of the sim3 one, with this combo's corrected car as <combo>.dyn.json
    (the car its policy was trained in; the base car kept as <combo>.base.dyn.json)."""
    from . import dynamics as Y

    data = run / "work" / "data"
    if not (data / "manifest.json").exists():
        shutil.copytree(base_data, data, dirs_exist_ok=True)
    base = data / f"{combo}.base.dyn.json"
    if not base.exists():
        shutil.copy(base_data / f"{combo}.dyn.json", base)
    P = Y.DynFit(**sj["dyn"])
    P.coast0, P.coast2 = P.coast0 * sj["scales"]["coast"], P.coast2 * sj["scales"]["coast"]
    (data / f"{combo}.dyn.json").write_text(json.dumps(P.to_json(), indent=1))
    return data


def finetune(combo: str, base_run: Path, run: Path, db: Path, dev, updates=400, minutes=20.0, envs=512, seed=0, log=print, launch: dict | None = None) -> dict:
    import torch

    from .models import mismatch
    from .rl import Actor, ppo, settings_norm
    from .train import GRU

    out = run / "work" / "rl"
    out.mkdir(parents=True, exist_ok=True)
    for done in (out / f"{combo}{SUFFIX_OK}", out / f"{combo}{SUFFIX_REJECTED}"):
        if done.exists():
            log(f"{combo}: already fine-tuned ({done.name}); a new run needs a new directory")
            return json.loads((out / f"{combo}.finetune.json").read_text())
    base_model = base_run / "work" / "rl" / f"{combo}{SUFFIX_OK}"
    base_data = base_run / "work" / "data"
    bad = mismatch(base_model, combo)
    if bad or not base_model.is_file():
        raise SystemExit(bad or f"no sim3 policy at {base_model}")
    sj = json.loads((run / "sysid" / f"{combo}.sysid.json").read_text())
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    track0, _ = S.load_track(base_data, combo, conn)
    if track0.dyn is None:
        raise SystemExit(f"{combo}: the sim3 dataset has no dyn.json")
    track1 = S.corrected(track0, sj)
    if launch and launch.get("handover"):
        n0 = len(track1.starts)
        track0, track1 = with_launch(track0, launch, seed), with_launch(track1, launch, seed)
        log(f"{combo}: from the real launch: evaluated from {[round(x, 3) for x in track1.eval_start()]} (station, offset, heading, m/s, steer); "
            f"{len(track1.starts) - n0} of {len(track1.starts)} training starts from {len(launch['handover'])} hand-overs and {len(launch.get('drift') or [])} drift states")
    ck = torch.load(base_model, map_location="cpu", weights_only=False)
    norm, d_in = ck["norm"], ck["d_in"]
    base = Actor(GRU(d_in))
    base.load_state_dict(ck["actor"])
    flying = getattr(track1, "flying_start", None)
    before = dict(corrected=evaluate(track1, norm, base, dev), sim3=evaluate(track0, norm, base, dev))
    if flying is not None:
        before["flying"] = evaluate(track1, norm, base, dev, start=flying)
    log(f"{combo}: sim3 policy, corrected car {lap_str(before['corrected']['lap_s'])} ({before['corrected']['rand_finished']}/{EVAL_CARS} randomised), "
        f"sim3 car {lap_str(before['sim3']['lap_s'])}")
    a = train_args(updates, minutes, envs, seed, out / f"{combo}.partial.pt")
    over = ppo_overrides(flying, before)
    for k, v in over.items():
        setattr(a, k, v)
    log(f"{combo}: PPO {'from the launch settings' if over else 'gently'}: steer log-std {a.init_std[0]}, anchor {a.anchor}, lr {a.lr}")
    norm = settings_norm(norm, a)  # None: the parent's own settings
    t0 = time.time()
    new, critic, hist, best = ppo(track1, GRU(d_in).to(dev), norm, d_in, dev, a, log=log, init_state=ck["actor"])
    secs = round(time.time() - t0, 1)
    after = dict(corrected=evaluate(track1, norm, new, dev), sim3=evaluate(track0, norm, new, dev))
    if flying is not None:
        after["flying"] = evaluate(track1, norm, new, dev, start=flying)
        log(f"{combo}: from the real launch {before['corrected']['reached_m']:.0f} m -> {after['corrected']['reached_m']:.0f} m; "
            f"from the flying start {lap_str(before['flying']['lap_s'])} ({before['flying']['reached_m']:.0f} m) -> "
            f"{lap_str(after['flying']['lap_s'])} ({after['flying']['reached_m']:.0f} m)")
    ok, why = accept(before["corrected"], after["corrected"])
    log(f"{combo}: fine-tuned {secs} s, best update {best['update']}: corrected car {lap_str(after['corrected']['lap_s'])}, sim3 car {lap_str(after['sim3']['lap_s'])} -> "
        f"{'ACCEPTED' if ok else 'rejected'}: {why}")
    data = prepare_data(base_data, run, combo, sj)
    path = out / f"{combo}{SUFFIX_OK if ok else SUFFIX_REJECTED}"
    torch.save(dict(actor={k: x.cpu() for k, x in new.state_dict().items()}, critic={k: x.cpu() for k, x in critic.state_dict().items()},
                    norm=norm, d_in=d_in, best_update=best["update"], env_kind="dynamic", parent=str(base_model), sysid=sj["scales"]), path)
    # The steering limits the sim trained under; drive.py applies them in the game (#371).
    res = dict(combo=combo, accepted=ok, why=why, model=str(path), parent=str(base_model), data=str(data), before=before, after=after, fit=track1.fit.to_json(),
               updates=updates, minutes=minutes, best_update=best["update"], train_seconds=secs, history=hist,
               device=torch.cuda.get_device_name(dev) if dev.type == "cuda" else "cpu", sysid=dict(scales=sj["scales"], kept=sj.get("kept"), held_out=sj.get("held_out")),
               launch=dict(eval_start=track1.eval_start(), handovers=len(launch["handover"]), drift_states=len(launch.get("drift") or []),
                           share=LAUNCH_SHARE, kmh=list(LAUNCH_KMH), ppo=over or None) if flying is not None else None)
    try:
        res["agreement"] = dict(sim3=agreement(base_model, base_data, combo, db, sj.get("laps_held_out", [])),
                                sim2real=agreement(path, data, combo, db, sj.get("laps_held_out", [])) if ok else None)
    except SystemExit as e:  # laps no longer in the copy: not worth losing the run for
        res["agreement"] = dict(error=str(e))
    if ok:
        (out / f"{combo}.rl.json").write_text(json.dumps(dict(combo=combo, env_kind="dynamic", rand=True, parent=str(base_model), dyn=sj["dyn"],
                                                              scales=sj["scales"], best_update=best["update"], best_lap_s=after["corrected"]["lap_s"],
                                                              fit=track1.fit.to_json(), history=hist, train_seconds=secs), indent=1))
    from .rl import save_traj
    from .env import drive_lap

    with torch.no_grad():
        traj, lap_s = drive_lap(track1, norm, lambda x: new.to(dev).eval()(x), dev, kind="dynamic")
    save_traj(out / f"{combo}.best_traj.npz", traj, best["update"], lap_s, track1.eval_start())
    (out / f"{combo}.finetune.json").write_text(json.dumps(res, indent=1, default=float))
    (out / f"{combo}.partial.pt").unlink(missing_ok=True)
    return res


# ---------------------------------------------------------------- the report


def _f(x, n=2):
    return "—" if x is None else f"{x:.{n}f}"


def report(run: Path, name: str | None = None) -> Path:
    sj = {p.name[: -len(".sysid.json")]: json.loads(p.read_text()) for p in sorted((run / "sysid").glob("*.sysid.json"))}
    ft = {p.name[: -len(".finetune.json")]: json.loads(p.read_text()) for p in sorted((run / "work" / "rl").glob("*.finetune.json"))}
    L = [f"# RL driver sim-to-real: the sim3 car corrected by real laps (#249)", "",
         f"Generated {time.strftime('%Y-%m-%d %H:%M')}. Run directory `{run.name}` (under the models dir). Reproduce with `ml/run_sim2real.sh`.", "",
         "## Sim vs real on held-out real laps", "",
         "Each 1.5 s window of a held-out real lap is replayed from the real state with the real inputs. *Offset* = how far from where the real car "
         "ended up (m), *yaw* = RMS yaw-rate error on the way (deg/s, path heading rate; the telemetry has no yaw angle, so body slip is not observed), "
         "*speed* = mean speed error over the window (km/h). *Before* = the sim3 car the policy was trained in; *after* = corrected.", "",
         "| Combo | held-out laps (rule) | windows train / held out | offset before → after | yaw before → after | speed before → after |",
         "|---|---|---|---|---|---|"]
    for c, s in sj.items():
        h = s.get("held_out")
        if not h:
            L.append(f"| {c} | {len(s['laps_held_out'])} ({s['held_out_rule']}) | {s.get('windows_train', 0)} / {s.get('windows_held_out', 0)} | {'; '.join(s['notes'])} | | |")
            continue
        b, a = h["before"], h["after"]
        L.append(f"| {c} | {len(s['laps_held_out'])} ({s['held_out_rule']}) | {s['windows_train']} / {s['windows_held_out']} | "
                 f"{_f(b['offset_m'])} → **{_f(a['offset_m'])}** m | {_f(b['yaw_dps'])} → **{_f(a['yaw_dps'])}** | {_f(b['speed_kmh'])} → **{_f(a['speed_kmh'])}** |")
    L += ["", "## What the fit changed", "", "| Combo | G | bias | cf / cr | delay (steps) | column lag s | relaxation m | accel × | brake × | coast × | grip × | kept |", "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for c, s in sj.items():
        p0, p1, sc = s["base_dyn"], s["dyn"], s["scales"]
        ch = lambda k, n=3: f"{p0[k]:.{n}f}" if abs(p0[k] - p1[k]) < 1e-9 else f"{p0[k]:.{n}f} → {p1[k]:.{n}f}"
        kept = ", ".join(k for k, v in (s.get("kept") or {}).items() if v) or "nothing"
        L.append(f"| {c} | {ch('G', 4)} | {ch('bias', 4)} | {ch('cf', 1)} / {ch('cr', 1)} | {ch('delay', 0)} | {ch('tau_s', 2)} | {ch('sigma', 1)} | "
                 f"{sc['accel']:.3f} | {sc['brake']:.3f} | {sc['coast']:.3f} | {sc['lat']:.3f} | {kept} |")
    notes = [f"- {c}: {n}" for c, s in sj.items() for n in s.get("notes", [])]
    if notes:
        L += [""] + notes
    L += ["", "## Policies", "", f"Laps from the evaluation start; randomised = {EVAL_CARS} held-out randomised cars (seed {EVAL_SEED}) in the corrected car.", "",
          "| Combo | sim3 policy, corrected car | fine-tuned, corrected car | randomised finished | sim3 car: before → after | verdict |", "|---|---|---|---|---|---|"]
    for c, r in ft.items():
        b, a = r["before"], r["after"]
        L.append(f"| {c} | {lap_str(b['corrected']['lap_s'])} | {lap_str(a['corrected']['lap_s'])} | {b['corrected']['rand_finished']} → {a['corrected']['rand_finished']}/{a['corrected']['rand_cars']} | "
                 f"{lap_str(b['sim3']['lap_s'])} → {lap_str(a['sim3']['lap_s'])} | {'**accepted**' if r['accepted'] else 'rejected'}: {r['why']} |")
    ag = [(c, r["agreement"]) for c, r in ft.items() if isinstance(r.get("agreement"), dict) and r["agreement"].get("sim3")]
    if ag:
        L += ["", "### Policy vs your inputs on the held-out laps (shadow replay)", "", "Mean |policy − you|, steer (game units) / gas / brake.", "",
              "| Combo | sim3 policy | fine-tuned |", "|---|---|---|"]
        for c, g in ag:
            fmt = lambda d: "—" if not d else f"{d['steer']:.3f} / {d['gas']:.3f} / {d['brake']:.3f}"
            L.append(f"| {c} | {fmt(g['sim3'])} | {fmt(g.get('sim2real'))} |")
    acc = [c for c, r in ft.items() if r["accepted"]]
    L += ["", "## Using the models", "",
          f"Accepted: {', '.join(acc) if acc else 'none'} (`work/rl/<combo>.rl.pt`). Rejected policies are kept as `<combo>.rejected.pt`, which nothing loads.",
          "", "drive.py's automatic choice (models.py, #234) uses this run only once it is marked finished: `cp report/report.md README.md` in the run "
          "directory (or run `run_sim2real.sh` with FINISH=1). Until then choose a model by path on the RL driver page.", ""]
    rd = run / "report"
    rd.mkdir(parents=True, exist_ok=True)
    (rd / "report.md").write_text("\n".join(L))
    (rd / "metrics.json").write_text(json.dumps(dict(sysid={c: dict(held_out=s.get("held_out"), scales=s["scales"], kept=s.get("kept")) for c, s in sj.items()},
                                                     finetune={c: dict(accepted=r["accepted"], why=r["why"], before=r["before"], after=r["after"]) for c, r in ft.items()}),
                                                indent=1, default=float))
    return rd / "report.md"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("train")
    p.add_argument("--base-run", type=Path, required=True, help="the sim3 run dir (work/rl/<combo>.rl.pt, work/data)")
    p.add_argument("--run", type=Path, required=True, help="this run's dir (sysid/ already written)")
    p.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db")
    p.add_argument("--combo", action="append", help="default: every combo with a sysid.json")
    p.add_argument("--gpu", default="3070")
    p.add_argument("--updates", type=int, default=400)
    p.add_argument("--minutes", type=float, default=20.0)
    p.add_argument("--envs", type=int, default=512)
    p.add_argument("--seed", type=int, default=0)
    r = sub.add_parser("report")
    r.add_argument("--run", type=Path, required=True)
    a = ap.parse_args(argv)
    if a.cmd == "report":
        print(report(a.run))
        return
    if "/.local/share/laptrace/" in str(a.db.resolve()):
        raise SystemExit("refusing to read the live database: copy it first (see ml/README.md)")
    import torch

    from .train import pick_device

    torch.set_num_threads(4)
    dev = pick_device(a.gpu)
    print("device:", dev, torch.cuda.get_device_name(dev) if dev.type == "cuda" else "")
    combos = a.combo or sorted(p.name[: -len(".sysid.json")] for p in (a.run / "sysid").glob("*.sysid.json"))
    for c in combos:
        if not (a.base_run / "work" / "rl" / f"{c}{SUFFIX_OK}").exists():
            print(f"{c}: no sim3 policy in {a.base_run}, skipped")
            continue
        finetune(c, a.base_run, a.run, a.db, dev, a.updates, a.minutes, a.envs, a.seed)


if __name__ == "__main__":
    main()
