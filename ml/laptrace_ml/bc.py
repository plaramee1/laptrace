"""Warm start for the dynamic car (#98 sim3): behaviour cloning by DAgger.

sim2's PPO started from the phase-1 imitation of the driver's laps, which leaves
the bicycle car within 100-500 m, and in 12 minutes PPO never found a lap. A
policy that already laps is a much better start. The teacher is env.py's
TrackingDriver -- the hand-written line follower, which laps the sim3 car at
95-98 % of simlap's time on Lime Rock and Kyalami -- and the student is the
same GRU actor PPO trains (phase 3's weights to begin with, so it keeps what
it learnt from the driver's laps and the point car).

DAgger, so the student learns to recover from its own mistakes: each round,
`envs` randomised cars drive stints where each car follows the student or the
teacher (the teacher's share falls round by round), and every step is labelled
with what the teacher would do there; the student is then fitted to all the
labels so far (a capped buffer, oldest dropped). The teacher sees the true
state (slip, yaw rate, the car's randomised steering gain); the student sees
only what PPO's actor sees (its 1 s history of speed, offset, heading and
curvature ahead, with telemetry noise when randomised).

    python -m laptrace_ml.bc --db COPY --data DATA --init RUN/rl --out OUT [--combo C]

`--init` is a directory of phase-3 `<combo>.rl.pt` (or `--imitation` a phase-1
run's `<combo>.gru.pt`). Writes `<combo>.bc.pt` (rl.pt's layout, so rl.py
`--init` and export_ghost read it) and `<combo>.bc.json` (rounds, laps).
"""

from __future__ import annotations

import argparse
import copy
import json
import sqlite3
import time
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn

from . import grade
from . import simlap
from .env import SEQ, LapEnv, Track, TrackingDriver, drive_laps

LOGIT_MAX = 4.6  # pedal labels are clipped to sigmoid^-1(0.99)


TEACHER_SCALE = 0.93


def teacher_scale(track: Track) -> float:
    """The follower's pace: 93 % of simlap's speeds. It laps at 98 %, but a student that copies it
    a little worse then has no margin left (Kyalami: off at the same corner every time); PPO's
    job is the last few percent."""
    return TEACHER_SCALE


def load_actor(path: Path, dev, imitation: bool = False):
    """An rl.py Actor from a `<combo>.rl.pt` / `.bc.pt` (or a phase-1 `<combo>.gru.pt`), and its norm."""
    from .rl import Actor, load_imitation
    from .train import GRU

    if imitation:
        gru, norm, d_in = load_imitation(path, dev)
        return Actor(gru).to(dev), norm, d_in
    ck = torch.load(path, map_location=dev, weights_only=False)
    actor = Actor(GRU(ck["d_in"])).to(dev)
    actor.load_state_dict(ck["actor"])
    return actor, ck["norm"], ck["d_in"]


def label(drv: TrackingDriver) -> torch.Tensor:
    a = drv(None)
    a[:, 1:] = a[:, 1:].clamp(-LOGIT_MAX, LOGIT_MAX)
    return a


def dagger(track: Track, actor, norm: dict, dev, rounds=8, envs=256, steps=450, buffer=300_000, epochs=3, batch=2048, lr=1e-3,
           rand=True, every=3, log=print, cars=None, eval_every=2, kc=None, teacher=None, keep="best"):
    """Returns the best student (by nominal lap, then randomised laps finished, then distance) and a history.

    `teacher(env)` -> raw actions (envs, 3) replaces the TrackingDriver: distill.py teaches a mix of
    policies (#384) to one network this way, with keep="last": the last round copies the
    teacher best and has learnt to recover; the sim's lap cannot tell the rounds apart."""
    teacher_v = teacher_scale(track)
    env = LapEnv(track, norm, envs, dev, max_steps=steps, rand=rand, kind="dynamic", seed=11)
    if teacher is None:
        drv = TrackingDriver(track, norm, dev, speed_scale=teacher_v).bind(env)
        if kc is not None:
            drv.kc = kc
        teach = lambda: label(drv)
    else:
        def teach():
            a = teacher(env).clone()
            a[:, 1:] = a[:, 1:].clamp(-LOGIT_MAX, LOGIT_MAX)
            return a
    opt = torch.optim.Adam(actor.parameters(), lr=lr)
    def bc_loss(pred, y):
        # Steer in z-score units; pedals as pedal travel (in logit units the near-0 and near-1
        # labels, which barely differ on the pedal, dominated the loss).
        st = (pred[:, 0] - y[:, 0]) ** 2
        pd = ((torch.sigmoid(pred[:, 1:]) - torch.sigmoid(y[:, 1:])) ** 2).sum(1)
        return st.mean() + 4.0 * pd.mean()
    X, Y = None, None
    hist, best = [], None
    cars = cars or [{}]
    t0 = time.time()

    def evaluate(r):
        nonlocal best
        actor.eval()
        res = drive_laps(track, norm, lambda x: actor(x), dev, cars, kind="dynamic")
        actor.train()
        lap = res[0][1]
        fin = sum(t is not None for _, t in res[1:])
        dist = float(res[0][0]["station"][-1])
        h = dict(round=r, lap_s=lap, reached=dist, rand_finished=fin, rand_cars=len(res) - 1, secs=round(time.time() - t0, 1))
        key = (lap is not None, fin, -(lap or 1e9), dist)
        if best is None or key > best[0]:
            best = (key, copy.deepcopy(actor.state_dict()), h)
        return h

    hist.append(dict(evaluate(0), loss=None, teacher_share=None))
    log(f"    teacher: {'the TrackingDriver at %.2f x simlap speeds' % teacher_v if teacher is None else 'given'}; round 0 (start): lap {hist[-1]['lap_s']}, reached {hist[-1]['reached']:.0f} m, randomised finished {hist[-1]['rand_finished']}/{hist[-1]['rand_cars']}")
    for r in range(1, rounds + 1):
        share = max(0.0, 1.0 - (r - 2) / max(rounds * 0.6, 1)) if r > 2 else 1.0  # teacher drives the first rounds, nothing in the last 40 %
        for g in opt.param_groups:
            g["lr"] = lr * (0.2 + 0.8 * (1 - r / rounds))
        env.reset()
        env.steps = torch.randint(0, steps, (envs,), device=dev)
        use_t = torch.rand(envs, device=dev) < share
        xs, ys = [], []
        actor.eval()
        with torch.no_grad():
            for t in range(steps):
                y = teach()
                if t % every == 0:
                    xs.append(env.hist.clone()), ys.append(y)
                a = torch.where(use_t[:, None], y, actor(env.hist))
                _, done, trunc, _ = env.step(a)
                d = done | trunc
                if d.any():
                    env.reset(d)
                    use_t = torch.where(d, torch.rand(envs, device=dev) < share, use_t)
        actor.train()
        xs, ys = torch.cat(xs), torch.cat(ys)
        X = xs if X is None else torch.cat([X, xs])[-buffer:]
        Y = ys if Y is None else torch.cat([Y, ys])[-buffer:]
        n = len(X)
        tot = 0.0
        with torch.no_grad():
            pr = torch.cat([actor(X[i : i + 4096]) for i in range(0, min(n, 40960), 4096)])
            yy = Y[: len(pr)]
            per = [float(((pr[:, 0] - yy[:, 0]) ** 2).mean())] + ((torch.sigmoid(pr[:, 1:]) - torch.sigmoid(yy[:, 1:])) ** 2).mean(0).tolist()
        for _ in range(epochs):
            perm = torch.randperm(n, device=dev)
            for i in range(0, n, batch):
                j = perm[i : i + batch]
                loss = bc_loss(actor(X[j]), Y[j])
                opt.zero_grad()
                loss.backward()
                nn.utils.clip_grad_norm_(actor.parameters(), 1.0)
                opt.step()
                tot += loss.item() * len(j)
        h = dict(loss=tot / (epochs * n), teacher_share=share, samples=n, mse_before=[round(x, 4) for x in per])
        if r % eval_every == 0 or r == rounds:
            h.update(evaluate(r))
            log(f"    round {r}: loss {h['loss']:.4f}, teacher {share:.0%}, lap {h.get('lap_s')}, reached {h['reached']:.0f} m, randomised finished {h['rand_finished']}/{h['rand_cars']}, {h['secs']} s")
        else:
            h["round"] = r
            log(f"    round {r}: loss {h['loss']:.4f}, teacher {share:.0%}, error before fitting: steer z^2, gas^2, brake^2 {h['mse_before']}")
        hist.append(h)
    if keep == "last":
        return actor, hist, hist[-1]
    actor.load_state_dict(best[1])
    return actor, hist, best[2]


def main():
    from .rl import EVAL_CARS, random_cars
    from .train import pick_device

    ap = argparse.ArgumentParser(description="DAgger warm start for the dynamic car (see module doc)")
    ap.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db (for the envelope)")
    ap.add_argument("--data", type=Path, required=True)
    ap.add_argument("--init", type=Path, help="directory of phase-3 <combo>.rl.pt to start from")
    ap.add_argument("--imitation", type=Path, help="or a phase-1 run directory (<combo>.gru.pt)")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--combo", action="append")
    ap.add_argument("--gpu", default="3070")
    ap.add_argument("--rounds", type=int, default=8)
    ap.add_argument("--envs", type=int, default=256)
    ap.add_argument("--steps", type=int, default=450)
    ap.add_argument("--epochs", type=int, default=3)
    ap.add_argument("--no-rand", action="store_true", help="nominal car only")
    ap.add_argument("--kc", type=float, help="the teacher's slide catch (TrackingDriver.kc)")
    a = ap.parse_args()
    if not a.init and not a.imitation:
        ap.error("--init or --imitation")
    a.out.mkdir(parents=True, exist_ok=True)
    dev = pick_device(a.gpu)
    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    for combo in a.combo or json.loads((a.data / "manifest.json").read_text()):
        info = json.loads((a.data / f"{combo}.json").read_text())
        ep = a.data / f"{combo}.edges.json"
        edges = json.loads(ep.read_text()) if ep.exists() else None
        res = simlap.compute(conn, info["game"], info["track"], info["layout"], info["car"], edges["center"] if edges and not edges.get("approx") else None)
        track = Track(a.data, combo, res.env)
        grade.apply(track, conn)  # the slope (sim is flat without it)
        src = (a.init / f"{combo}.rl.pt") if a.init else (a.imitation / f"{combo}.gru.pt")
        actor, norm, d_in = load_actor(src, dev, imitation=not a.init)
        print(f"{combo}: warm start from {src}", flush=True)
        t0 = time.time()
        cars = [{}] + random_cars(EVAL_CARS, 1000)
        actor, hist, best = dagger(track, actor, norm, dev, rounds=a.rounds, envs=a.envs, steps=a.steps, cars=cars, epochs=a.epochs, rand=not a.no_rand, kc=a.kc,
                                   log=lambda m: print(m, flush=True))
        torch.save(dict(actor=actor.state_dict(), norm=norm, d_in=d_in, env_kind="dynamic", source=str(src)), a.out / f"{combo}.bc.pt")
        (a.out / f"{combo}.bc.json").write_text(json.dumps(dict(combo=combo, source=str(src), teacher_scale=teacher_scale(track), history=hist, best=best,
                                                                 dyn=track.dyn.to_json(), train_seconds=round(time.time() - t0, 1)), indent=1))
        print(f"{combo}: best round {best['round']}: lap {best['lap_s']}, randomised finished {best['rand_finished']}/{best['rand_cars']}", flush=True)


if __name__ == "__main__":
    main()
