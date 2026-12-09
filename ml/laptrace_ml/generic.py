"""One driver for several tracks (2026-12-08).

Every model before this learnt one track: Lime Rock's gen 7 goes off after 154 m
of Road America, a track it never saw. This trains one network on several
tracks at once, with the v2 inputs (data.py: the road's width, and the line's
curvature out to 500 m), so it learns to read a track rather than remember one.

Two stages, both in the sim's dynamic car of each track (its own dyn.json,
envelope and slope), all tracks in every batch:

- dagger: the TrackingDriver (env.py) teaches on every track, as bc.dagger does
  on one; the student starts from nothing, so the teacher drives the first rounds.
- ppo: from the DAgger student, PPO over all tracks at once, anchored to the student.

Every evaluation drives each track's nominal car and a few randomised ones,
including tracks held out of training (--hold-out): how well it drives a track
it never saw is the number this is about.

    python -m laptrace_ml.generic --db COPY.db --data DIR --out DIR [--combo C ...] [--hold-out C] [--stage dagger|ppo]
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

from .bc import LOGIT_MAX, teacher_scale
from .data import v2_norm
from .env import SEQ, LapEnv, TrackingDriver, drive_laps

EVAL_RAND = 4


def load_track(data: Path, combo: str, conn, log=print):
    from . import sysid as S

    t, _ = S.load_track(data, combo, conn)
    if t.dyn is None:
        raise SystemExit(f"{combo}: no dyn.json in {data} (run laptrace_ml.dynamics first)")
    return t


def make_norm(tracks) -> dict:
    """v2's fixed scales; the steering's scale from the driver's laps on every track."""
    st = np.concatenate([l["target"][:, 0] for t in tracks for l in t.laps.values() if l["meta"]["valid"] and "target" in l])
    return v2_norm(float(np.mean(st)), float(np.std(st)))


def evaluate(tracks, actor, norm, dev, rand=EVAL_RAND, seed=1000) -> dict:
    from .rl import random_cars

    actor.eval()
    out = {}
    with torch.no_grad():
        for t in tracks:
            res = drive_laps(t, norm, lambda x: actor(x), dev, [{}] + random_cars(rand, seed), kind="dynamic")
            reach = [float(r[0]["station"][-1]) for r in res]
            out[t.combo] = dict(lap_s=None if res[0][1] is None else round(res[0][1], 3), reached_m=round(reach[0]),
                                length_m=round(t.length), share=round(min(reach[0] / t.length, 1.0), 3),
                                rand_finished=sum(r[1] is not None for r in res[1:]), rand_cars=rand,
                                rand_share=round(float(np.mean([min(x / t.length, 1.0) for x in reach[1:]])), 3) if rand else None)
    actor.train()
    return out


def score(ev: dict, combos) -> tuple:
    """Higher is better: laps completed, then the share of each track driven (nominal and randomised)."""
    xs = [ev[c] for c in combos]
    return (sum(x["lap_s"] is not None for x in xs), sum(x["share"] + (x["rand_share"] or 0) for x in xs))


def line(ev: dict) -> str:
    return "; ".join(f"{c.split('-')[1]}: {'lap %.1f s' % e['lap_s'] if e['lap_s'] else '%d%%' % (100 * e['share'])}"
                     f" (rand {e['rand_finished']}/{e['rand_cars']}, {100 * (e['rand_share'] or 0):.0f}%)" for c, e in ev.items())


def eval_set(tracks, held):
    """What every evaluation drives: the real training tracks, the held-out ones and three made-up ones."""
    real = [t for t in tracks if not t.combo.startswith("synth-")]
    return real + held + [t for t in tracks if t.combo.startswith("synth-")][:3]


def dagger(tracks, held, actor, norm, dev, rounds=14, envs=128, steps=450, buffer=600_000, epochs=3, batch=2048, lr=1e-3, every=3, log=print):
    """bc.dagger over several tracks: each round collects from every track (teacher share falling
    to 0), then fits the student on the pooled buffer. Returns the best student by the training
    tracks' score and the history."""
    envs_ = [LapEnv(t, norm, envs, dev, max_steps=steps, rand=True, kind="dynamic", seed=11 + i) for i, t in enumerate(tracks)]
    drvs = [TrackingDriver(t, norm, dev, speed_scale=teacher_scale(t)).bind(e) for t, e in zip(tracks, envs_)]
    opt = torch.optim.Adam(actor.parameters(), lr=lr)

    def label(d):
        a = d(None)
        a[:, 1:] = a[:, 1:].clamp(-LOGIT_MAX, LOGIT_MAX)
        return a

    def bc_loss(pred, y):
        st = (pred[:, 0] - y[:, 0]) ** 2
        pd = ((torch.sigmoid(pred[:, 1:]) - torch.sigmoid(y[:, 1:])) ** 2).sum(1)
        return st.mean() + 4.0 * pd.mean()

    X = Y = None
    hist, best = [], None
    t0 = time.time()
    train_c = [t.combo for t in eval_set(tracks, [])]
    for r in range(1, rounds + 1):
        share = 1.0 if r <= 3 else max(0.0, 1.0 - (r - 3) / max(rounds * 0.6, 1))
        for g in opt.param_groups:
            g["lr"] = lr * (0.2 + 0.8 * (1 - r / rounds))
        xs, ys = [], []
        actor.eval()
        with torch.no_grad():
            for env, drv in zip(envs_, drvs):
                env.reset()
                env.steps = torch.randint(0, steps, (envs,), device=dev)
                use_t = torch.rand(envs, device=dev) < share
                for k in range(steps):
                    y = label(drv)
                    if k % every == 0:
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
        n, tot = len(X), 0.0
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
        h = dict(round=r, loss=round(tot / (epochs * n), 5), teacher_share=round(share, 2), samples=n, secs=round(time.time() - t0))
        if r % 2 == 0 or r == rounds:
            ev = evaluate(eval_set(tracks, held), actor, norm, dev)
            h["eval"] = ev
            key = score(ev, train_c)
            if best is None or key > best[0]:
                best = (key, copy.deepcopy(actor.state_dict()), h)
            log(f"  dagger round {r}: loss {h['loss']}, teacher {share:.0%}, {h['secs']} s | {line(ev)}")
        else:
            log(f"  dagger round {r}: loss {h['loss']}, teacher {share:.0%}, {h['secs']} s")
        hist.append(h)
    actor.load_state_dict(best[1])
    return actor, hist, best[2]


def ppo(tracks, held, actor, norm, dev, a, log=print):
    """rl.ppo's update over several tracks at once (no curricula): each track runs a.envs cars;
    the rollouts are pooled. The critic sees the observation and the phase round its own track."""
    from .rl import Critic

    d_in = len(norm["mu"])
    anchor = copy.deepcopy(actor).eval()
    for p_ in anchor.parameters():
        p_.requires_grad_(False)
    with torch.no_grad():
        actor.log_std.copy_(torch.tensor(a.init_std, device=dev))
    critic = Critic(d_in).to(dev)
    opt_a = torch.optim.Adam(actor.parameters(), lr=a.lr)
    opt_c = torch.optim.Adam(critic.parameters(), lr=a.lr_critic)
    envs = [LapEnv(t, norm, a.envs, dev, max_steps=a.stint, seed=a.seed + i, kind="dynamic", rand=True) for i, t in enumerate(tracks)]
    for e in envs:
        e.reset()
        e.steps = torch.randint(0, a.stint, (a.envs,), device=dev)
    K, T, N = len(envs), a.rollout, a.envs
    train_c = [t.combo for t in eval_set(tracks, [])]
    ev = evaluate(eval_set(tracks, held), actor, norm, dev)
    best = (score(ev, train_c), copy.deepcopy(actor.state_dict()), dict(update=0, eval=ev))
    hist = [best[2]]
    log(f"  ppo update 0: {line(ev)}")
    t0 = time.time()
    for upd in range(1, a.updates + 1):
        obs_b = torch.zeros(T, K * N, SEQ, d_in, device=dev)
        cobs_b = torch.zeros(T, K * N, d_in, device=dev)
        ph_b = torch.zeros(T, K * N, device=dev)
        act_b = torch.zeros(T, K * N, 3, device=dev)
        logp_b, rew_b, done_b, boot_b = (torch.zeros(T, K * N, device=dev) for _ in range(4))
        val_b = torch.zeros(T + 1, K * N, device=dev)
        phase = lambda: torch.cat([e.s / e.L * 2 * np.pi for e in envs])
        with torch.no_grad():
            for t in range(T):
                obs = torch.cat([e.hist for e in envs])
                d, _ = actor.dist(obs)
                act = d.sample()
                ph = phase()
                obs_b[t], cobs_b[t], ph_b[t], act_b[t] = obs, obs[:, -1], ph, act
                logp_b[t] = d.log_prob(act).sum(1)
                val_b[t] = critic(obs[:, -1], ph)
                rs, dn, tr = [], [], []
                for i, e in enumerate(envs):
                    r, done, trunc, _ = e.step(act[i * N : (i + 1) * N])
                    rs.append(r), dn.append(done), tr.append(trunc)
                r, done, trunc = torch.cat(rs), torch.cat(dn), torch.cat(tr)
                if trunc.any():
                    nh = torch.cat([e.hist[:, -1] for e in envs])
                    boot_b[t] = torch.where(trunc, critic(nh, phase()), torch.zeros_like(r))
                rew_b[t], done_b[t] = r, (done | trunc).float()
                for i, e in enumerate(envs):
                    m = (done | trunc)[i * N : (i + 1) * N]
                    if m.any():
                        e.reset(m)
            val_b[T] = critic(torch.cat([e.hist[:, -1] for e in envs]), phase())
            adv = torch.zeros(T, K * N, device=dev)
            last = torch.zeros(K * N, device=dev)
            for t in reversed(range(T)):
                nonterm = 1.0 - done_b[t]
                delta = rew_b[t] + a.gamma * (val_b[t + 1] * nonterm + boot_b[t]) - val_b[t]
                last = delta + a.gamma * a.lam * nonterm * last
                adv[t] = last
            ret = adv + val_b[:T]
        flat = lambda x: x.reshape(T * K * N, *x.shape[2:])
        O, CO, PH, A_, LP, ADV, RET = map(flat, (obs_b, cobs_b, ph_b, act_b, logp_b, adv, ret))
        ADV = (ADV - ADV.mean()) / (ADV.std() + 1e-8)
        for g in opt_a.param_groups:
            g["lr"] = a.lr * (1 - 0.9 * upd / a.updates)
        for _ in range(a.epochs):
            perm = torch.randperm(len(O), device=dev)
            for i in range(0, len(O), a.minibatch):
                j = perm[i : i + a.minibatch]
                vloss = ((critic(CO[j], PH[j]) - RET[j]) ** 2).mean()
                opt_c.zero_grad()
                vloss.backward()
                nn.utils.clip_grad_norm_(critic.parameters(), 1.0)
                opt_c.step()
                if upd <= a.warmup:
                    continue
                d, mean = actor.dist(O[j])
                ratio = (d.log_prob(A_[j]).sum(1) - LP[j]).exp()
                pl = -torch.min(ratio * ADV[j], ratio.clamp(1 - a.clip, 1 + a.clip) * ADV[j]).mean()
                with torch.no_grad():
                    ref = anchor(O[j])
                loss = pl + a.anchor * ((mean - ref) ** 2).mean()
                opt_a.zero_grad()
                loss.backward()
                nn.utils.clip_grad_norm_(actor.parameters(), 0.5)
                opt_a.step()
        if upd % a.eval_every == 0 or upd == a.updates:
            ev = evaluate(eval_set(tracks, held), actor, norm, dev)
            h = dict(update=upd, reward=round(float(rew_b.mean()), 4), offs=int((done_b * (rew_b < -1)).sum()), secs=round(time.time() - t0), eval=ev)
            hist.append(h)
            key = score(ev, train_c)
            if key > best[0]:
                best = (key, copy.deepcopy(actor.state_dict()), h)
            log(f"  ppo update {upd}: reward/step {h['reward']}, offs {h['offs']}, {h['secs']} s | {line(ev)}")
        if a.minutes and time.time() - t0 > a.minutes * 60:
            log(f"  time limit after {upd} updates")
            break
    actor.load_state_dict(best[1])
    return actor, hist, best[2]


def save(path: Path, actor, norm, combos, held, stage, hist, best, fit=None):
    d_in = len(norm["mu"])
    torch.save(dict(actor=actor.state_dict(), norm=norm, d_in=d_in, generic=True, combos=combos, held_out=held, stage=stage, fit=fit), path)
    path.with_suffix(".json").write_text(json.dumps(dict(stage=stage, combos=combos, held_out=held, best=best, hist=hist), indent=1, default=str))


def main(argv=None):
    from .rl import Actor
    from .train import GRU, pick_device

    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db")
    ap.add_argument("--data", type=Path, required=True, help="a dataset dir with every combo (and its dyn.json)")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--combo", action="append", required=True, help="a training track (repeat)")
    ap.add_argument("--hold-out", action="append", default=[], help="evaluated, never trained on (repeat)")
    ap.add_argument("--synthetic", type=int, default=0, help="also train on this many made-up tracks (synth.py)")
    ap.add_argument("--stage", choices=("dagger", "ppo", "both"), default="both")
    ap.add_argument("--init", type=Path, help="start from this generic .pt (ppo stage)")
    ap.add_argument("--name", default="generic")
    ap.add_argument("--gpu", default="3070")
    ap.add_argument("--rounds", type=int, default=14)
    ap.add_argument("--dagger-envs", type=int, default=128)
    ap.add_argument("--envs", type=int, default=96, help="PPO cars per track")
    ap.add_argument("--updates", type=int, default=300)
    ap.add_argument("--minutes", type=float, default=0)
    ap.add_argument("--rollout", type=int, default=64)
    ap.add_argument("--stint", type=int, default=600)
    ap.add_argument("--epochs", type=int, default=4)
    ap.add_argument("--minibatch", type=int, default=4096)
    ap.add_argument("--lr", type=float, default=1e-4)
    ap.add_argument("--lr-critic", type=float, default=5e-4)
    ap.add_argument("--gamma", type=float, default=0.99)
    ap.add_argument("--lam", type=float, default=0.95)
    ap.add_argument("--clip", type=float, default=0.2)
    ap.add_argument("--anchor", type=float, default=0.02)
    ap.add_argument("--init-std", type=float, nargs=3, default=(-3.0, -1.6, -1.6))
    ap.add_argument("--warmup", type=int, default=5)
    ap.add_argument("--eval-every", type=int, default=10)
    ap.add_argument("--seed", type=int, default=0)
    a = ap.parse_args(argv)
    if "/.local/share/laptrace/" in str(a.db.resolve()):
        raise SystemExit("refusing to read the live database: copy it first")
    a.out.mkdir(parents=True, exist_ok=True)
    dev = pick_device(a.gpu)
    torch.manual_seed(a.seed)
    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    tracks = [load_track(a.data, c, conn) for c in a.combo]
    held = [load_track(a.data, c, conn) for c in a.hold_out]
    norm_tracks = list(tracks)
    if a.synthetic:
        from . import synth

        made = [synth.make(1 + i, tracks[0]) for i in range(a.synthetic)]
        log_ = lambda s: print(s, flush=True)
        log_(f"synthetic tracks: {[(t.combo, round(t.length)) for t in made]}")
        tracks += made
    log = lambda s: print(s, flush=True)
    log(f"train on {a.combo}; held out {a.hold_out}; device {dev}")
    if a.init:
        ck = torch.load(a.init, map_location=dev, weights_only=False)
        norm = ck["norm"]
        actor = Actor(GRU(ck["d_in"])).to(dev)
        actor.load_state_dict(ck["actor"])
    else:
        norm = make_norm(norm_tracks)
        actor = Actor(GRU(len(norm["mu"]))).to(dev)
    car_fit = dict(steer_rate=float(tracks[0].fit.steer_rate), steer_lock=float(tracks[0].fit.steer_lock))  # drive.py's rate and lock
    log(f"inputs: {len(norm['mu'])} (v2), steer scale {norm['steer_mu']:.4f} +- {norm['steer_sd']:.4f}")
    if a.stage in ("dagger", "both"):
        actor, hist, best = dagger(tracks, held, actor, norm, dev, rounds=a.rounds, envs=a.dagger_envs, log=log)
        save(a.out / f"{a.name}.dagger.pt", actor, norm, a.combo, a.hold_out, "dagger", hist, best, fit=car_fit)
        log(f"dagger best: round {best['round']} | {line(best['eval'])}")
    if a.stage in ("ppo", "both"):
        actor, hist, best = ppo(tracks, held, actor, norm, dev, a, log=log)
        save(a.out / f"{a.name}.ppo.pt", actor, norm, a.combo, a.hold_out, "ppo", hist, best, fit=car_fit)
        log(f"ppo best: update {best['update']} | {line(best['eval'])}")


if __name__ == "__main__":
    main()


def line_data(server: str, game: str, track: str, layout: str, car: str, out: Path) -> str:
    """A dataset entry with only the track's line and edges (no laps), so drive.py can run a
    generic model on a track the driver never lapped. Returns the combo id."""
    import numpy as np

    from .data import N_AHEAD, RATE_HZ, STEP_AHEAD_M, RefLine, combo_id, fetch_edges

    out.mkdir(parents=True, exist_ok=True)
    cid = combo_id(game, track, layout, car)
    edges = fetch_edges(server, game, track, layout)
    if not edges or len(edges.get("center", [])) < 50 or edges.get("approx"):
        raise SystemExit(f"{cid}: the server has no exact edges for this track (a generic model needs the road's width)")
    (out / f"{cid}.edges.json").write_text(json.dumps(edges))
    ref = RefLine(np.array(edges["center"]), "ai line")
    np.savez_compressed(out / f"{cid}.npz", ref_p=ref.p.astype(np.float32), ref_curv=ref.curv.astype(np.float32))
    (out / f"{cid}.json").write_text(json.dumps(dict(combo=cid, game=game, track=track, layout=layout, car=car, laps=[], ref_source=ref.source,
                                                     ref_length_m=ref.length, rate_hz=RATE_HZ, n_ahead=N_AHEAD, step_ahead_m=STEP_AHEAD_M)))
    return cid
