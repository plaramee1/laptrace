"""Reinforcement learning against the lap environment (#98 phase 3).

PPO, small: the actor starts as the phase-1 GRU (same inputs, same weights;
its raw outputs are the means of a Gaussian over steer z-score, throttle logit
and brake logit), a separate critic reads the current inputs plus where on the
lap the car is. Many cars (default 512) drive short stints from random points
of the driver's laps; the reward is metres of track gained per step, minus a
penalty for leaving the track or spinning — so the policy learns to cover the
lap in less time within the limits the environment enforces.

To keep it a driver and not noise, the critic is trained alone first
(`--warmup` updates) and a small pull toward the imitation's own inputs
(`--anchor`) stays in the actor's loss. Every `--eval-every` updates one
deterministic full lap is driven; the policy with the best completed lap is
kept. Half the stints (`--focus-offs`) start 50-300 m before the places
recent stints went off: a flat-out kink taken at the limit is a few percent
of a lap, and with uniform starts the policy rarely practises it.

sim2: `--kind dynamic` drives the bicycle car of dynamics.py (the default
when the dataset has `<combo>.dyn.json`), `--rand` randomises every stint's car
(grip, steering gain, input lag, telemetry noise; env.py), and `--focus-at M`
starts `--focus-share` of the stints 50-600 m before metre M of the line (the
Road America Kink curriculum). Each evaluation drives the nominal car plus
EVAL_CARS randomised ones in one batch; the policy kept is the best nominal lap
among those that also finish at least half of the randomised cars (or the best
nominal lap when none do).

sim3: `--init DIR` starts the actor (and the anchor it is pulled toward) from
DIR/<combo>.bc.pt -- bc.py's DAgger warm start -- instead of the imitation.
`--speed-start F` adds a speed curriculum: a governor cuts the gas above F x
simlap's speed at each metre, and each evaluation whose capped nominal lap
completes raises F by `--speed-step`, until
past 1.0 the governor is off. `--rand-start K` draws the randomisation ranges
at K of their width at first and widens them with the same steps. Model
selection always uses the uncapped evaluation.

GPU by name (default "3070"; the 5070 Ti runs ComfyUI and Laya and is never used).
"""

from __future__ import annotations

import argparse
import copy
import json
import time
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn

from . import grade
from . import simlap
from .data import REWARDS, train_settings
from .env import GAIN_RAND, GRIP_RAND, LAG_MAX, OFF_PENALTY, SEQ, LapEnv, Track, drive_lap, drive_laps
from .train import GRU, pick_device

FOCUS_BIN_M = 50.0
EVAL_CARS = 6


def random_cars(n: int, seed: int) -> list[dict]:
    """Randomised cars with the training ranges; a different seed from training's = held out."""
    rng = np.random.default_rng(seed)
    return [dict(grip=float(1 + GRIP_RAND * rng.uniform(-1, 1)), gain=float(1 + GAIN_RAND * rng.uniform(-1, 1)),
                 lag=int(rng.integers(0, LAG_MAX + 1)), noise=True) for _ in range(n)]


class Actor(nn.Module):
    """The phase-1 GRU with raw (pre-sigmoid) outputs as the action means, plus a learnt spread."""

    def __init__(self, gru: GRU, log_std=(-1.6, -0.7, -0.7)):
        super().__init__()
        self.gru = gru
        self.log_std = nn.Parameter(torch.tensor(log_std, dtype=torch.float32))

    def forward(self, x):  # (B, SEQ, d) -> raw means (B, 3)
        h, _ = self.gru.gru(x)
        return self.gru.out(torch.cat([h[:, -1], x[:, -1]], dim=1))

    def dist(self, x):
        mean = self(x)
        return torch.distributions.Normal(mean, self.log_std.exp().expand_as(mean)), mean


class Critic(nn.Module):
    def __init__(self, d_in, hidden=256):
        super().__init__()
        self.net = nn.Sequential(nn.Linear(d_in + 2, hidden), nn.Tanh(), nn.Linear(hidden, hidden), nn.Tanh(), nn.Linear(hidden, 1))

    def forward(self, obs, phase):
        return self.net(torch.cat([obs, torch.sin(phase)[:, None], torch.cos(phase)[:, None]], dim=1)).squeeze(1)


def load_imitation(path: Path, dev):
    ck = torch.load(path, map_location=dev, weights_only=False)
    assert ck["kind"] == "gru" and ck["seq"] == SEQ
    gru = GRU(ck["d_in"]).to(dev)
    gru.load_state_dict(ck["state"])
    gru.eval()
    return gru, ck["norm"], ck["d_in"]


def settings_norm(norm: dict, a) -> dict:
    """`norm` with the run's training settings (--gas-floor, --reward, --off-penalty; data.train_settings),
    to train with and to save with the model: the env and the live driver read them from there."""
    return train_settings(norm, getattr(a, "gas_floor", None), getattr(a, "reward", None), getattr(a, "off_penalty", None))


def ppo(track: Track, gru: GRU, norm: dict, d_in: int, dev, a, log=print, init_state=None, on_eval=None):
    actor = Actor(copy.deepcopy(gru)).to(dev).train()  # cuDNN's GRU backward needs train mode (no dropout here)
    anchor = Actor(copy.deepcopy(gru)).to(dev).eval()
    if init_state is not None:  # sim3: the DAgger warm start, for the actor and the anchor
        actor.load_state_dict(init_state)
        anchor.load_state_dict(init_state)
        with torch.no_grad():
            # A tighter spread: the warm start already laps. Kyalami's run used (-2.3, -1.2, -1.2); on Lime Rock's
            # MX5 that spread put ~300 stints a rollout off the road and PPO only lost ground, hence --init-std.
            actor.log_std.copy_(torch.tensor(a.init_std, device=dev))
    for p_ in anchor.parameters():
        p_.requires_grad_(False)
    critic = Critic(d_in).to(dev)
    part = getattr(a, "partial", None)
    resumed = None
    if part is not None and part.exists():
        # Resume an interrupted run (stopped because a game started): its best actor and critic so far.
        ck = torch.load(part, map_location=dev, weights_only=False)
        actor.load_state_dict(ck["actor"])
        critic.load_state_dict(ck["critic"])
        resumed = ck
        log(f"  resumed from {part} (update {ck['update']}, lap {ck['lap_s']})")
    opt_a = torch.optim.Adam(actor.parameters(), lr=a.lr)
    opt_c = torch.optim.Adam(critic.parameters(), lr=a.lr_critic)
    env = LapEnv(track, norm, a.envs, dev, max_steps=a.stint, seed=a.seed, kind=a.kind, rand=a.rand)
    kind = env.kind
    eval_cars = [{}] + (random_cars(EVAL_CARS, 1000 + a.seed) if a.rand else [])
    w_at = None
    if a.focus_at is not None:
        # Kink curriculum: a share of the stints start 50-600 m before metre focus_at.
        back = torch.remainder(a.focus_at - env.starts[:, 0], track.length)
        w_at = ((back >= 50) & (back <= 600)).float()
        log(f"  curriculum: {int(w_at.sum())} start points 50-600 m before {a.focus_at:.0f} m, {a.focus_share:.0%} of stints")
        w_at = w_at / w_at.sum().clamp(min=1)
        env.focus = (1 - a.focus_share) / len(w_at) + a.focus_share * w_at
    torch.manual_seed(a.seed)
    env.reset()
    # Stagger the stints so truncations do not all land on the same step.
    env.steps = torch.randint(0, a.stint, (a.envs,), device=dev)
    T, N = a.rollout, a.envs
    n_bins = int(np.ceil(track.length / FOCUS_BIN_M))
    offs_bin = torch.zeros(n_bins, device=dev)
    start_bin = (env.starts[:, 0] / FOCUS_BIN_M).long() % n_bins
    phase = lambda: env.s / track.length * 2 * np.pi
    hist = []
    best = dict(lap_s=None, state=copy.deepcopy(actor.state_dict()), update=0)
    if resumed is not None:
        a.warmup = 0
    # sim3 curriculum: speed governor and randomisation width.
    from .env import simlap_speed

    cap = getattr(a, "speed_start", None)
    if resumed is not None and resumed.get("cap") is not None:
        cap = resumed["cap"]
    rk = getattr(a, "rand_start", 1.0) if a.rand else 1.0
    if resumed is not None and resumed.get("rand_k") is not None:
        rk = resumed["rand_k"]
    vcap = torch.as_tensor(simlap_speed(track), dtype=torch.float32, device=dev) if cap is not None else None

    def set_curriculum():
        env.vcap, env.cap_scale = (vcap, cap) if cap is not None and cap <= 1.0 else (None, None)
        env.rand_k = rk

    set_curriculum()
    if cap is not None:
        log(f"  curriculum: governor at {cap:.2f} x simlap's speed, randomisation at {rk:.0%} of its ranges")

    def bind_cap(e):
        e.vcap, e.cap_scale = vcap, cap

    det = lambda x: actor(x)
    traj, lap_s = drive_lap(track, norm, det, dev, kind=kind)
    hist.append(dict(update=0, lap_s=lap_s, dist=float(traj["station"][-1]), steps=0))
    best["lap_s"], best["dist"], best["traj"] = lap_s, float(traj["station"][-1]), traj
    longest = dict(dist=best["dist"], traj=traj, update=0)  # the run that got furthest (a DNF ghost)
    log(f"  update 0: lap {lap_s if lap_s is None else round(lap_s, 3)} s (imitation), reached {traj['station'][-1]:.0f} m")
    t0 = time.time()
    frames = 0
    for upd in range(1, a.updates + 1):
        obs_b = torch.zeros(T, N, SEQ, d_in, device=dev)
        cobs_b = torch.zeros(T, N, d_in, device=dev)
        ph_b = torch.zeros(T, N, device=dev)
        act_b = torch.zeros(T, N, 3, device=dev)
        logp_b = torch.zeros(T, N, device=dev)
        rew_b = torch.zeros(T, N, device=dev)
        done_b = torch.zeros(T, N, device=dev)
        val_b = torch.zeros(T + 1, N, device=dev)
        boot_b = torch.zeros(T, N, device=dev)  # value of the truncated state, added to the reward
        with torch.no_grad():
            for t in range(T):
                obs = env.hist.clone()
                d, _ = actor.dist(obs)
                act = d.sample()
                obs_b[t], cobs_b[t], ph_b[t], act_b[t] = obs, obs[:, -1], phase(), act
                logp_b[t] = d.log_prob(act).sum(1)
                val_b[t] = critic(obs[:, -1], phase())
                r, done, trunc, info = env.step(act)
                if a.focus_offs > 0 and done.any():
                    b_ = (torch.remainder(env.s[done], track.length) / FOCUS_BIN_M).long() % n_bins
                    offs_bin.index_add_(0, b_, torch.ones_like(b_, dtype=torch.float32))
                if trunc.any():
                    boot_b[t] = torch.where(trunc, critic(env.hist[:, -1], phase()), torch.zeros_like(r))
                rew_b[t] = r
                done_b[t] = (done | trunc).float()
                env.reset(done | trunc)
            val_b[T] = critic(env.hist[:, -1], phase())
            frames += T * N
            # GAE; a truncated stint bootstraps from its last state's value.
            adv = torch.zeros(T, N, device=dev)
            last = torch.zeros(N, device=dev)
            for t in reversed(range(T)):
                nonterm = 1.0 - done_b[t]
                delta = rew_b[t] + a.gamma * (val_b[t + 1] * nonterm + boot_b[t]) - val_b[t]
                last = delta + a.gamma * a.lam * nonterm * last
                adv[t] = last
            ret = adv + val_b[:T]
        if a.focus_offs > 0:
            # Start weights: uniform, plus the recent offs 50-300 m ahead of each start point.
            offs_bin.mul_(0.9)
            ahead = sum(torch.roll(offs_bin, -k) for k in range(1, int(300 / FOCUS_BIN_M) + 1))
            w = ahead[start_bin]
            if w.sum() > 0:
                env.focus = (1 - a.focus_offs) / len(w) + a.focus_offs * w / w.sum()
                if w_at is not None:
                    env.focus = (1 - a.focus_share) * env.focus + a.focus_share * w_at
        flat = lambda x: x.reshape(T * N, *x.shape[2:])
        O, CO, PH, A_, LP, ADV, RET = map(flat, (obs_b, cobs_b, ph_b, act_b, logp_b, adv, ret))
        ADV = (ADV - ADV.mean()) / (ADV.std() + 1e-8)
        train_actor = upd > a.warmup
        for g in opt_a.param_groups:  # linear decay to 10 %
            g["lr"] = a.lr * (1 - 0.9 * upd / a.updates)
        for _ in range(a.epochs):
            perm = torch.randperm(T * N, device=dev)
            for i in range(0, T * N, a.minibatch):
                j = perm[i : i + a.minibatch]
                vloss = ((critic(CO[j], PH[j]) - RET[j]) ** 2).mean()
                opt_c.zero_grad()
                vloss.backward()
                nn.utils.clip_grad_norm_(critic.parameters(), 1.0)
                opt_c.step()
                if not train_actor:
                    continue
                d, mean = actor.dist(O[j])
                ratio = (d.log_prob(A_[j]).sum(1) - LP[j]).exp()
                pl = -torch.min(ratio * ADV[j], ratio.clamp(1 - a.clip, 1 + a.clip) * ADV[j]).mean()
                with torch.no_grad():
                    ref = anchor(O[j])
                bc = ((mean - ref) ** 2).mean()
                loss = pl + a.anchor * bc
                opt_a.zero_grad()
                loss.backward()
                nn.utils.clip_grad_norm_(actor.parameters(), 0.5)
                opt_a.step()
        rmean = float(rew_b.mean())
        offs = float((done_b * (rew_b < -1)).sum())
        if upd % a.eval_every == 0 or upd == a.updates:
            capped = None
            if cap is not None and cap <= 1.0:
                # The curriculum's own test: the same cars under the governor.
                # The nominal car only: waiting for the randomised cars too stalled the governor at 0.70
                # for 12 minutes on Kyalami, and a second batch evaluation cost ~75 s each time.
                rc = drive_laps(track, norm, det, dev, [{}], kind=kind, bind=bind_cap)
                capped = dict(cap=cap, rand_k=rk, lap_s=rc[0][1], dist=float(rc[0][0]["station"][-1]))
                if rc[0][1] is not None:
                    cap = round(cap + a.speed_step, 3)
                    rk = min(1.0, rk + (1.0 - a.rand_start) * a.speed_step / max(1.0 - a.speed_start, 1e-3)) if a.rand else rk
                    set_curriculum()
                    log(f"  curriculum: lap done at {capped['cap']:.2f}, governor now {'off' if cap > 1.0 else f'{cap:.2f}'}, randomisation {rk:.0%}")
            res = drive_laps(track, norm, det, dev, eval_cars, kind=kind)
            traj, lap_s = res[0]
            rob = [r[1] for r in res[1:]]
            fin = sum(x is not None for x in rob)
            h = dict(update=upd, lap_s=lap_s, dist=float(traj["station"][-1]), steps=frames, reward=rmean, offs=offs,
                     std=actor.log_std.exp().tolist(), secs=round(time.time() - t0, 1),
                     rand_finished=fin, rand_cars=len(rob), rand_laps=rob, capped=capped)
            hist.append(h)
            if on_eval is not None:  # experiment.Recorder.point: the page's Experiments card (#405)
                on_eval(h)
            robust = not rob or fin * 2 >= len(rob)
            best_robust = best.get("robust", True)
            # Keep the fastest completed lap (preferring policies that finish half the randomised cars);
            # until one completes, the policy that got furthest.
            better = (lap_s is not None and (best["lap_s"] is None or (robust and not best_robust) or (robust == best_robust and lap_s < best["lap_s"]))) or (
                lap_s is None and best["lap_s"] is None and h["dist"] > best["dist"])
            if better:
                best = dict(lap_s=lap_s, state=copy.deepcopy(actor.state_dict()), update=upd, dist=h["dist"], traj=traj, robust=robust)
                if part is not None:
                    torch.save(dict(actor=best["state"], critic=critic.state_dict(), update=upd, lap_s=lap_s, cap=cap, rand_k=rk), part)
            if h["dist"] > longest["dist"]:
                longest = dict(dist=h["dist"], traj=traj, update=upd)
            log(f"  update {upd}: lap {lap_s if lap_s is None else round(lap_s, 3)} s, reached {h['dist']:.0f} m, randomised cars finished {fin}/{len(rob)}, reward/step {rmean:.3f}, offs {offs:.0f}, std {[round(s, 3) for s in h['std']]}, {h['secs']} s")
        if a.minutes and time.time() - t0 > a.minutes * 60:
            log(f"  time limit after {upd} updates")
            break
    actor.load_state_dict(best["state"])
    best["longest"] = longest
    return actor, critic, hist, best


def save_traj(path: Path, traj: dict, update: int, lap_s, start: list):
    """The evaluated lap (drive_lap's per-step trajectory) beside the policy, so a
    ghost can be exported without re-driving (export_ghost.py)."""
    arrays = {k: np.asarray(v) for k, v in traj.items() if k != "off"}
    np.savez_compressed(path, **arrays, off=np.array(traj["off"]), update=np.array(update),
                        lap_s=np.array(np.nan if lap_s is None else lap_s), start=np.array(start))


def main():
    ap = argparse.ArgumentParser(description="PPO against the lap environment (see module doc)")
    ap.add_argument("--db", type=Path, required=True, help="a COPY of laptrace.db (for the envelope)")
    ap.add_argument("--data", type=Path, required=True)
    ap.add_argument("--imitation", type=Path, required=True, help="phase-1 run dir with <combo>.gru.pt")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--combo", action="append", help="only these combos (default: the dataset's)")
    ap.add_argument("--gpu", default="3070")
    ap.add_argument("--seed", type=int, default=0)
    ap.add_argument("--envs", type=int, default=512)
    ap.add_argument("--rollout", type=int, default=64)
    ap.add_argument("--stint", type=int, default=450, help="steps per stint before a truncation (15 s)")
    ap.add_argument("--updates", type=int, default=1000)
    ap.add_argument("--minutes", type=float, default=0, help="stop a combo after this many minutes (0: no limit)")
    ap.add_argument("--warmup", type=int, default=15)
    ap.add_argument("--epochs", type=int, default=4)
    ap.add_argument("--minibatch", type=int, default=4096)
    ap.add_argument("--lr", type=float, default=1e-4)
    ap.add_argument("--lr-critic", type=float, default=5e-4)
    ap.add_argument("--gamma", type=float, default=0.995)
    ap.add_argument("--lam", type=float, default=0.95)
    ap.add_argument("--clip", type=float, default=0.2)
    ap.add_argument("--anchor", type=float, default=0.02)
    ap.add_argument("--eval-every", type=int, default=20)
    ap.add_argument("--focus-offs", type=float, default=0.5, help="share of stints started where recent ones went off ahead")
    ap.add_argument("--kind", choices=["point", "dynamic"], help="the car: phase 3's point mass or sim2's bicycle (default: dynamic when fitted)")
    ap.add_argument("--rand", action="store_true", help="domain randomisation: grip, steering gain, input lag, telemetry noise per stint")
    ap.add_argument("--focus-at", action="append", default=[], metavar="COMBO=M", help="curriculum: start --focus-share of stints 50-600 m before metre M of COMBO's line")
    ap.add_argument("--focus-share", type=float, default=0.3)
    ap.add_argument("--resume", action="store_true", help="keep <combo>.partial.pt (best so far) and start from it if present")
    ap.add_argument("--init", type=Path, help="sim3: start the actor and the anchor from DIR/<combo>.bc.pt (bc.py)")
    ap.add_argument("--speed-start", type=float, help="sim3: speed governor at this share of simlap's speed, raised as laps complete")
    ap.add_argument("--speed-step", type=float, default=0.1)
    ap.add_argument("--init-std", type=float, nargs=3, default=(-3.0, -1.6, -1.6), help="sim3: log spread of steer, gas, brake at the warm start")
    ap.add_argument("--gas-floor", type=float, help="full gas when the policy asks for more than this and is not braking (stored with the model)")
    ap.add_argument("--reward", choices=REWARDS, help="progress (default) or ideal: progress beyond the sim's ideal lap (stored with the model)")
    ap.add_argument("--off-penalty", type=float, help=f"reward lost going off (default {OFF_PENALTY}; stored with the model)")
    ap.add_argument("--rand-start", type=float, default=1.0, help="sim3: share of the randomisation ranges at the start (widened with the governor)")
    a = ap.parse_args()
    a.focus_at_m = {c: float(m) for c, m in (x.split("=") for x in a.focus_at)}
    a.out.mkdir(parents=True, exist_ok=True)
    dev = pick_device(a.gpu)
    print("device:", dev, torch.cuda.get_device_name(dev) if dev.type == "cuda" else "")
    import sqlite3

    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    for combo in a.combo or json.loads((a.data / "manifest.json").read_text()):
        info = json.loads((a.data / f"{combo}.json").read_text())
        ep = a.data / f"{combo}.edges.json"
        edges = json.loads(ep.read_text()) if ep.exists() else None
        res = simlap.compute(conn, info["game"], info["track"], info["layout"], info["car"], edges["center"] if edges and not edges.get("approx") else None)
        track = Track(a.data, combo, res.env)
        grade.apply(track, conn)  # the slope (sim is flat without it)
        gru, norm, d_in = load_imitation(a.imitation / f"{combo}.gru.pt", dev)
        norm = settings_norm(norm, a)
        print(f"{combo}: fit {track.fit.to_json()}, edges ({track.edges_source}) check {track.width_check()}")
        t0 = time.time()
        sub = copy.copy(a)
        sub.focus_at = (a.focus_at_m.get(combo) if a.focus_at_m else None)
        sub.partial = a.out / f"{combo}.partial.pt" if a.resume else None
        init_state = None
        if a.init is not None:
            ck0 = torch.load(a.init / f"{combo}.bc.pt", map_location=dev, weights_only=False)
            init_state = ck0["actor"]
            print(f"{combo}: warm start {a.init / f'{combo}.bc.pt'}")
        actor, critic, hist, best = ppo(track, gru, norm, d_in, dev, sub, init_state=init_state)
        kind = a.kind or ("dynamic" if track.dyn is not None else "point")
        torch.save(dict(actor=actor.state_dict(), critic=critic.state_dict(), norm=norm, d_in=d_in, best_update=best["update"], env_kind=kind), a.out / f"{combo}.rl.pt")
        (a.out / f"{combo}.rl.json").write_text(json.dumps(dict(combo=combo, args={k: str(v) for k, v in vars(a).items()}, device_name=torch.cuda.get_device_name(dev) if dev.type == "cuda" else "cpu",
                                                                 env_kind=kind, rand=bool(a.rand), focus_at=sub.focus_at, dyn=track.dyn.to_json() if track.dyn else None, edges_source=track.edges_source,
                                                                 fit=track.fit.to_json(), edges=track.width_check(), envelope=res.env.to_json(), history=hist, best_update=best["update"], best_lap_s=best["lap_s"],
                                                                 train_seconds=round(time.time() - t0, 1)), indent=1))
        save_traj(a.out / f"{combo}.best_traj.npz", best["traj"], best["update"], best["lap_s"], track.eval_start())
        save_traj(a.out / f"{combo}.longest_traj.npz", best["longest"]["traj"], best["longest"]["update"], None, track.eval_start())
        print(f"{combo}: best lap {best['lap_s']} s at update {best['update']}")


if __name__ == "__main__":
    main()
